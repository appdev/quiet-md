//! 轻羽云同步桌面后台运行时：
//! - 单后台工作线程处理认证、令牌轮换、密钥解锁、存储 v2 连接与定时增量同步
//! - 本地状态与凭据保存在 `<app_data>/qingyu/`（凭据文件权限 0600）
//! - 主线程通过轻量定时 pump 将状态变化同步到全局 [`QingYu`]

use super::{AccountHttp, BoundFolder, DeviceCode, DeviceLinkFailure, QingYu, SyncPhase, View, account_api};
use crate::design::{toast, Toast, ToastTone};
use crate::settings::{diagnostic, tr};
use fdl_core::remote::qingyu::api::{
    now_secs, ApiClient, ApiError, DeviceLink, Profile, Tokens, API_ORIGIN,
};
use fdl_core::remote::qingyu::crypto::{decode_cached_key, encode_cached_key, sha256_hex, SyncKey};
use fdl_core::remote::qingyu::s3::{CloudV2Store, CustomS3Config, CustomS3Store, ObjectStore};
use fdl_core::remote::qingyu::share;
use fdl_core::remote::qingyu::sync::{
    key_status, resolve_conflict as resolve_conflict_file, scan_conflicts, sync_folder,
    unlock_password_protected, unlock_with_password, ConflictAction, KeyState, LEGACY_PASSWORDLESS,
};
use gpui::{AnyWindowHandle, App, Global, Task};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const AUTO_SYNC_INTERVAL: Duration = Duration::from_secs(180);
const SAVE_SYNC_DEBOUNCE: Duration = Duration::from_secs(2);
const ERROR_BACKOFF: Duration = Duration::from_secs(300);
const FOCUS_SYNC_THROTTLE: Duration = Duration::from_secs(30);
const QUIT_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Backend { #[default] Official, CustomS3 }

#[cfg(mobile)]
fn target(profile: Option<&Profile>, config: Option<&CustomS3Config>) -> Option<String> {
    let scope = if let Some(c) = config {
        serde_json::json!(["s3", c.endpoint, c.bucket, c.prefix])
    } else {
        serde_json::json!([API_ORIGIN, profile?.id])
    };
    Some(fdl_core::remote::qingyu::crypto::sha256_hex(scope.to_string().as_bytes()))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedState {
    #[serde(default)]
    backend: Backend,
    /// Identifies the server that issued the saved session.
    #[serde(default)]
    api_origin: String,
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    folder_key: Option<String>,
    #[serde(default)]
    folder_name: Option<String>,
    #[serde(default)]
    folder_path: Option<PathBuf>,
    #[serde(default)]
    paused: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedSecrets {
    #[serde(default)]
    s3: Option<CustomS3Config>,
    #[serde(default)]
    tokens: Option<Tokens>,
    /// 按 repository 缓存已解锁的 32 字节同步密钥（Base64）
    #[serde(default)]
    cached_key_repo: Option<String>,
    #[serde(default)]
    cached_key_b64: Option<String>,
}

fn home_dir() -> PathBuf {
    if cfg!(mobile) || std::env::var_os("QUIET_MD_HOME").is_some() {
        return fdl_core::store::local_data_dir().join("qingyu");
    }
    let base = dirs::data_local_dir()
        .or_else(dirs::config_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Quiet").join("qingyu")
}

fn state_path() -> PathBuf {
    home_dir().join("state.json")
}

fn secrets_path() -> PathBuf {
    home_dir().join("secrets.json")
}

fn load_state() -> SavedState {
    fs::read(state_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_state(s: &SavedState) {
    let _ = write_state(s);
}

fn write_state(s: &SavedState) -> anyhow::Result<()> {
    let p = state_path();
    if let Some(dir) = p.parent() { fs::create_dir_all(dir)?; }
    let tmp = p.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
    fs::rename(tmp, p)?;
    Ok(())
}

fn load_secrets() -> SavedSecrets {
    fs::read(secrets_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_secrets(s: &SavedSecrets) -> anyhow::Result<()> {
    let p = secrets_path();
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir)?;
    }
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    let tmp = p.with_extension("tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(s)?)?;
    file.sync_all()?;
    fs::rename(tmp, p)?;
    Ok(())
}

fn clear_secrets() {
    let _ = fs::remove_file(secrets_path());
}

enum Cmd {
    Login { email: String, password: String, window: AnyWindowHandle },
    #[cfg_attr(mobile, allow(dead_code))]
    LinkDevice,
    #[cfg(mobile)]
    RedeemLink { code: String, window: AnyWindowHandle },
    ConnectS3(CustomS3Config),
    Logout { window: AnyWindowHandle },
    Unlock { password: String },
    Redeem { code: String },
    RefreshAccount,
    Share { account: String, source: String, action: Box<share::Action>, control: Arc<share::Control>, reply: Sender<anyhow::Result<share::State>> },
    ShareSaved { account: String, source: String, note: Arc<share::SavedNote>, control: Arc<share::Control> },
    ShareRevoked { account: String, source: String },
    BindFolder(BoundFolder),
    SetWorkspace(BoundFolder),
    #[cfg(mobile)]
    UnbindFolder,
    SyncNow,
    Saved,
    ResolveConflict { conflict_rel: String, action: ConflictAction },
    Focused,
    #[cfg(target_os = "android")]
    Online,
    Pause(bool),
    Quit(Sender<()>),
}

struct Update {
    view: View,
    share_api: Option<Arc<ApiClient<AccountHttp>>>,
    toast: Option<(AnyWindowHandle, &'static str)>,
}

struct Runtime {
    tx: Sender<Cmd>,
    share_api: RefCell<Option<Arc<ApiClient<AccountHttp>>>>,
    shares: RefCell<BTreeMap<(String, String), Weak<share::Control>>>,
    _pump: Task<()>,
}

impl Global for Runtime {}

impl Runtime {
    fn share_control(&self, account: &str, source: &str) -> Arc<share::Control> {
        let mut shares = self.shares.borrow_mut();
        shares.retain(|_, control| control.strong_count() != 0);
        let entry = shares.entry((account.into(), source.into())).or_default();
        if let Some(control) = entry.upgrade() { return control; }
        let control = Arc::new(share::Control::default());
        *entry = Arc::downgrade(&control);
        control
    }
}

fn current_workspace(cx: &App) -> Option<BoundFolder> {
    if !crate::local_folders::single_workspace() { return None; }
    let store = cx.try_global::<crate::shared_store::SharedStore>()?;
    store.top_folders().into_iter().find(|(_, _, _, err)| err.is_none())
        .map(|(key, name, path, _)| BoundFolder { key, name, path })
}

pub fn init(cx: &mut App) {
    let (cmd_tx, cmd_rx) = channel::<Cmd>();
    let (view_tx, view_rx) = channel::<Update>();
    let initial_ws = current_workspace(cx);

    let _ = std::thread::Builder::new()
        .name("qingyu-sync".into())
        .spawn(move || worker_loop(cmd_rx, view_tx, initial_ws));

    let pump = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            #[cfg(target_os = "android")]
            if crate::android::take_online() { cx.update(QingYu::online); }
            let mut latest = None;
            let mut toasts = Vec::new();
            while let Ok(update) = view_rx.try_recv() {
                latest = Some((update.view, update.share_api));
                toasts.extend(update.toast);
            }
            if let Some((v, api)) = latest {
                cx.update(|cx| {
                    cx.global::<Runtime>().share_api.replace(api);
                    let prev = QingYu::view(cx);
                    if (matches!(v.sync, SyncPhase::Synced { downloaded: 1.., .. }) && prev.sync != v.sync)
                        || prev.conflicts != v.conflicts
                    {
                        crate::disk_poll::poke();
                    }
                    if v.bucket.is_some() && QingYu::view(cx).bucket.is_none() {
                        for window in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
                            let _ = window.update(cx, |w, _, _| { w.qingyu.s3_form = None; });
                        }
                    }
                    QingYu::set(cx, v);
                    #[cfg(mobile)]
                    for window in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
                        let _ = window.update(cx, |w, window, cx| w.qy_mobile_update(window, cx));
                    }
                    for (window, message) in toasts {
                        toast::show(window, Toast::new(ToastTone::Success, message), cx);
                    }
                });
            }
        }
    });

    cx.set_global(Runtime { tx: cmd_tx, share_api: RefCell::default(), shares: RefCell::default(), _pump: pump });
    cx.on_app_quit(|cx| { quit(cx); async {} }).detach();
}

fn send(cmd: Cmd, cx: &App) {
    if cx.has_global::<Runtime>() {
        let _ = cx.global::<Runtime>().tx.send(cmd);
    }
}

pub(crate) fn share_request(account: String, source: String, action: share::Action, cx: &App)
    -> (Receiver<anyhow::Result<share::State>>, Arc<share::Control>) {
    let (reply, rx) = channel();
    let Some(runtime) = cx.try_global::<Runtime>() else { return (rx, Arc::default()); };
    let control = runtime.share_control(&account, &source);
    let revoke = matches!(action, share::Action::Revoke(_));
    if revoke || matches!(action, share::Action::Inspect) && control.uploading().is_some() {
        let api = runtime.share_api.borrow().clone().filter(|_| QingYu::view(cx).profile.as_ref().is_some_and(|p| p.id == account));
        let tx = runtime.tx.clone();
        let control = control.clone();
        let _ = std::thread::Builder::new().name("qingyu-share-status".into()).spawn(move || {
            let result = match api {
                Some(api) => share::run(api.as_ref(), &home_dir(), &account, &source, action, &control),
                None => Err(ApiError::new(401, "invalid_token", "尚未登录轻羽账号").into()),
            };
            if revoke && result.is_ok() { let _ = tx.send(Cmd::ShareRevoked { account, source }); }
            let _ = reply.send(result);
        });
    } else {
        let _ = runtime.tx.send(Cmd::Share { account, source, action: Box::new(action), control: control.clone(), reply });
    }
    (rx, control)
}

pub(crate) fn queue_share_update(account: String, source: String, note: share::SavedNote, cx: &App) {
    let Some(runtime) = cx.try_global::<Runtime>() else { return; };
    let control = runtime.share_control(&account, &source);
    let _ = runtime.tx.send(Cmd::ShareSaved { account, source, note: Arc::new(note), control });
}

pub fn login(email: String, password: String, window: AnyWindowHandle, cx: &mut App) {
    pending(cx);
    send(Cmd::Login { email, password, window }, cx);
}

fn pending(cx: &mut App) {
    let mut view = QingYu::view(cx).clone();
    view.busy = true;
    view.error = None;
    view.notice = None;
    QingYu::set(cx, view);
}

#[cfg_attr(mobile, allow(dead_code))]
pub fn create_device_link(cx: &mut App) {
    let mut view = QingYu::view(cx).clone();
    if view.busy || view.profile.is_none() { return; }
    view.busy = true;
    view.device_link = None;
    if cx.global::<Runtime>().tx.send(Cmd::LinkDevice).is_err() {
        view.busy = false;
        view.device_link = Some(Err(device_link_error(None, Instant::now())));
    }
    QingYu::set(cx, view);
}

#[cfg(mobile)]
pub fn redeem_link(code: String, window: AnyWindowHandle, cx: &mut App) {
    pending(cx);
    send(Cmd::RedeemLink { code, window }, cx);
}

pub fn connect_s3(config: CustomS3Config, cx: &mut App) {
    pending(cx);
    send(Cmd::ConnectS3(config), cx);
}

pub fn logout(window: AnyWindowHandle, cx: &mut App) {
    send(Cmd::Logout { window }, cx);
}

pub fn unlock(password: String, cx: &mut App) {
    pending(cx);
    send(Cmd::Unlock { password }, cx);
}

pub fn redeem(code: String, cx: &mut App) {
    send(Cmd::Redeem { code }, cx);
}

pub fn refresh_account(cx: &mut App) {
    send(Cmd::RefreshAccount, cx);
}

pub fn bind_folder(key: String, name: String, path: PathBuf, cx: &mut App) {
    send(Cmd::BindFolder(BoundFolder { key, name, path }), cx);
}

pub fn set_workspace(key: String, name: String, path: PathBuf, cx: &mut App) {
    send(Cmd::SetWorkspace(BoundFolder { key, name, path }), cx);
}

pub fn focused(cx: &mut App) {
    send(Cmd::Focused, cx);
}

#[cfg(target_os = "android")]
pub fn online(cx: &mut App) {
    send(Cmd::Online, cx);
}

pub fn pause(paused: bool, cx: &mut App) {
    send(Cmd::Pause(paused), cx);
}

fn quit(cx: &App) {
    if !cx.has_global::<Runtime>() { return; }
    let (tx, rx) = channel();
    if cx.global::<Runtime>().tx.send(Cmd::Quit(tx)).is_ok() {
        let _ = rx.recv_timeout(QUIT_WAIT);
    }
}

#[cfg(mobile)]
pub fn unbind_folder(cx: &mut App) {
    send(Cmd::UnbindFolder, cx);
}

pub fn sync_now(cx: &mut App) {
    send(Cmd::SyncNow, cx);
}

pub fn saved(cx: &App) {
    send(Cmd::Saved, cx);
}

pub fn resolve_conflict(conflict_rel: String, action: ConflictAction, cx: &App) {
    send(Cmd::ResolveConflict { conflict_rel, action }, cx);
}

// ---------- 后台线程状态机 ----------

struct QueuedShare { note: Arc<share::SavedNote>, control: Arc<share::Control>, due: Instant }

struct Worker {
    state: SavedState,
    secrets: SavedSecrets,
    api: Option<Arc<ApiClient<AccountHttp>>>,
    store: Option<Box<dyn ObjectStore>>,
    sync_key: Option<SyncKey>,
    workspace: Option<BoundFolder>,
    paused: bool,
    view: View,
    tx: Sender<Update>,
    last_sync_attempt: Instant,
    last_focus_sync: Option<Instant>,
    pending_save_at: Option<Instant>,
    share_updates: BTreeMap<(String, String), QueuedShare>,
}

impl Worker {
    fn new(tx: Sender<Update>, workspace: Option<BoundFolder>) -> Self {
        let mut w = Self::restore(load_state(), load_secrets(), tx);
        w.workspace = workspace;
        w
    }

    fn restore(state: SavedState, secrets: SavedSecrets, tx: Sender<Update>) -> Self {
        // A session from another server or of unknown origin cannot be used on QingYu Cloud.
        let (state, secrets) = if state.backend == Backend::Official && state.api_origin == API_ORIGIN && secrets.s3.is_none()
            || state.backend == Backend::CustomS3 && secrets.s3.is_some() {
            (state, secrets)
        } else {
            (SavedState::default(), SavedSecrets::default())
        };
        let folder = match (&state.folder_key, &state.folder_name, &state.folder_path) {
            (Some(k), Some(n), Some(p)) => Some(BoundFolder {
                key: k.clone(),
                name: n.clone(),
                path: p.clone(),
            }),
            _ => None,
        };
        let view = View {
            ready: false,
            busy: false,
            profile: state.profile.clone(),
            bucket: secrets.s3.as_ref().map(|c| (c.bucket.clone(), c.endpoint.clone())),
            conditional_writes: true,
            device_link: None,
            #[cfg(mobile)]
            target: target(state.profile.as_ref(), secrets.s3.as_ref()),
            #[cfg(not(mobile))]
            target: None,
            subscription: None,
            usage: None,
            key_state: None,
            key_unlocked: false,
            folder,
            paused: state.paused,
            sync: if state.paused { SyncPhase::Paused } else { SyncPhase::Idle },
            conflicts: Vec::new(),
            share_errors: BTreeMap::new(),
            error: None,
            notice: None,
        };
        let paused = state.paused;
        Self {
            state,
            secrets,
            api: None,
            store: None,
            sync_key: None,
            workspace: None,
            paused,
            view,
            tx,
            last_sync_attempt: Instant::now(),
            last_focus_sync: None,
            pending_save_at: None,
            share_updates: BTreeMap::new(),
        }
    }

    fn emit(&self) {
        self.emit_update(None);
    }

    fn emit_update(&self, toast: Option<(AnyWindowHandle, &'static str)>) {
        let share_api = self.api.clone().filter(|_| self.view.profile.is_some());
        let _ = self.tx.send(Update { view: self.view.clone(), share_api, toast });
    }

    fn session_api(api: ApiClient<AccountHttp>) -> Arc<ApiClient<AccountHttp>> {
        Arc::new(api.with_token_hook(|tok| {
            let mut sec = load_secrets();
            sec.tokens = Some(tok.clone());
            let _ = save_secrets(&sec);
        }))
    }

    fn ensure_workspace_bound(&mut self) -> bool {
        if !crate::local_folders::single_workspace() || !self.view.connected() {
            return false;
        }
        let Some(ws) = self.workspace.clone() else { return false; };
        if self.view.folder.as_ref() == Some(&ws) {
            return false;
        }
        self.state.folder_key = Some(ws.key.clone());
        self.state.folder_name = Some(ws.name.clone());
        self.state.folder_path = Some(ws.path.clone());
        save_state(&self.state);
        self.view.folder = Some(ws);
        true
    }

    fn boot(&mut self) {
        if self.state.backend == Backend::CustomS3 {
            self.connect_store_and_key();
        } else if let Some(tokens) = self.secrets.tokens.clone() {
            self.api = Some(Self::session_api(account_api(Some(tokens))));
            self.refresh_account_inner(false);
        }
        self.ensure_workspace_bound();
        self.refresh_conflicts();
        self.view.ready = true;
        self.emit();
        if !self.paused && self.sync_key.is_some() && self.view.folder.is_some() {
            self.handle_sync();
        }
    }

    fn refresh_account_inner(&mut self, clear_msg: bool) {
        if self.state.backend == Backend::CustomS3 {
            self.view.busy = true;
            self.view.error = None;
            self.emit();
            self.connect_store_and_key();
            self.view.busy = false;
            self.emit();
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.view.busy = true;
        if clear_msg {
            self.view.error = None;
            self.view.notice = None;
        }
        self.emit();

        match api.me() {
            Ok(profile) => {
                #[cfg(mobile)]
                { self.view.target = target(Some(&profile), None); }
                self.state.profile = Some(profile.clone());
                save_state(&self.state);
                self.view.profile = Some(profile);
                self.view.subscription = api.subscription().ok();
                self.view.usage = api.usage().ok();
                self.connect_store_and_key();
            }
            Err(e) => {
                if e.is_auth_expired() {
                    self.view.error = Some(tr("登录已过期，请重新登录轻羽账号。", "Your session expired. Sign in to QingYu again.").into());
                    self.view.profile = None;
                    self.view.key_unlocked = false;
                    self.store = None;
                    self.sync_key = None;
                } else {
                    self.view.error = Some(crate::localized_format!("获取轻羽账号信息失败：{}", "Couldn’t load your QingYu account: {}", e));
                }
            }
        }
        self.view.busy = false;
        self.emit();
    }

    fn connect_store_and_key(&mut self) {
        let store: Result<Box<dyn ObjectStore>, String> = if self.state.backend == Backend::CustomS3 {
            let Some(config) = self.secrets.s3.clone() else { return };
            CustomS3Store::connect(config).map(|s| Box::new(s) as _)
        } else {
            let Some(api) = self.api.clone() else { return };
            CloudV2Store::connect(api).map(|s| Box::new(s) as _)
        };
        match store {
            Ok(store) => {
                let status = key_status(&*store);
                self.check_store(store, status);
            }
            Err(e) => self.view.error = Some(diagnostic(&e)),
        }
    }

    fn check_store(&mut self, store: Box<dyn ObjectStore>, status: Result<(KeyState, Option<String>), String>) {
        let repo = store.repository();
        self.view.key_state = None;
        self.view.key_unlocked = false;
        self.sync_key = None;
        match status {
            Ok((ks, key_id)) => {
                if ks == KeyState::Locked && self.secrets.cached_key_repo.as_deref() == Some(repo)
                    && let Some(ref b64) = self.secrets.cached_key_b64
                    && let Ok(raw) = decode_cached_key(b64)
                    && key_id.as_deref() == Some(sha256_hex(&raw).as_str())
                {
                    self.sync_key = SyncKey::from_raw(raw).ok();
                }
                if ks == KeyState::V1Ready {
                    if self.state.backend == Backend::CustomS3 { self.view.error = Some(diagnostic(LEGACY_PASSWORDLESS)); }
                    else { self.sync_key = unlock_with_password(&*store, "").ok(); }
                }
                self.view.key_state = Some(ks);
                self.view.key_unlocked = self.sync_key.is_some();
            }
            Err(e) => self.view.error = Some(crate::localized_format!("检查远端密钥失败：{}", "Couldn’t check the vault key: {}", diagnostic(&e))),
        }
        self.store = Some(store);
    }

    fn handle_login(&mut self, window: AnyWindowHandle, link: bool, authorize: impl FnOnce(&ApiClient<AccountHttp>) -> Result<Tokens, ApiError>) {
        if self.state.backend == Backend::CustomS3 {
            self.view.busy = false;
            self.view.error = Some(tr("请先断开自定义 S3。", "Disconnect your custom S3 server first.").into());
            self.emit();
            return;
        }
        self.view.busy = true;
        self.view.error = None;
        self.view.notice = None;
        self.emit();

        let api = account_api(None);
        // 只记步骤和状态码，令牌、设备码都不进日志
        let failed = |step: &str, e: &ApiError| {
            crate::logging::write(&format!("qingyu sign-in failed at {step}: HTTP {} {}", e.status, e.code));
            sign_in_error(e, link && step == "authorize")
        };
        let session = authorize(&api).map_err(|e| failed("authorize", &e)).and_then(|tokens| {
            let profile = api.me().map_err(|e| failed("me", &e))?;
            let secrets = SavedSecrets { tokens: Some(tokens), ..SavedSecrets::default() };
            save_secrets(&secrets).map_err(|e| crate::localized_format!("无法保存轻羽会话：{}", "Couldn’t save the QingYu session: {}", e))?;
            Ok((secrets, profile))
        });
        match session {
            Ok((secrets, profile)) => {
                if self.state.profile.as_ref().map(|p| &p.id) != Some(&profile.id) {
                    self.state = SavedState::default();
                    self.view.folder = None;
                    self.view.sync = SyncPhase::Idle;
                    self.share_updates.clear();
                    self.view.share_errors.clear();
                }
                self.state.profile = Some(profile.clone());
                self.view.profile = Some(profile);
                // Replace the credentials before recording their issuer.
                self.state.api_origin = API_ORIGIN.to_string();
                self.state.backend = Backend::Official;
                self.view.bucket = None;
                save_state(&self.state);
                self.secrets = secrets;
                self.api = Some(Self::session_api(api));
                self.store = None;
                self.sync_key = None;
                self.refresh_account_inner(false);
                self.ensure_workspace_bound();
                if self.view.error.is_none() {
                    self.emit_update(Some((window, tr("已登录轻羽账号。", "Signed in to QingYu."))));
                }
                if !self.paused && self.sync_key.is_some() && self.view.folder.is_some() {
                    self.handle_sync();
                }
            }
            Err(e) => {
                self.view.busy = false;
                self.view.error = Some(e);
                self.emit();
            }
        }
    }

    fn handle_connect_s3(&mut self, config: CustomS3Config) {
        if self.view.connected() {
            self.view.busy = false;
            self.view.error = Some(tr("请先退出轻羽账号或断开已有的 S3 连接。", "Sign out of QingYu or disconnect the existing S3 connection first.").into());
            self.emit();
            return;
        }
        self.view.busy = true;
        self.view.error = None;
        self.emit();
        let state = SavedState { backend: Backend::CustomS3, ..SavedState::default() };
        match CustomS3Store::connect(config.clone()).and_then(|store| {
            let status = key_status(&store)?;
            if status.0 == KeyState::V1Ready { return Err(LEGACY_PASSWORDLESS.into()); }
            if status.0 == KeyState::MissingKey { return Err("远端同步密钥缺失，已停止以保护已有笔记".into()); }
            let secrets = SavedSecrets { s3: Some(config.clone()), ..SavedSecrets::default() };
            save_secrets(&secrets).map_err(|e| e.to_string())?;
            if let Err(e) = write_state(&state) {
                let _ = save_secrets(&self.secrets);
                return Err(e.to_string());
            }
            Ok((store, secrets, status))
        }) {
            Ok((store, secrets, status)) => {
                self.state = state;
                self.secrets = secrets;
                self.api = None;
                self.sync_key = None;
                self.view = View { ready: true, bucket: Some((config.bucket, config.endpoint)), conditional_writes: true, ..View::default() };
                #[cfg(mobile)]
                { self.view.target = target(None, self.secrets.s3.as_ref()); }
                self.check_store(Box::new(store), Ok(status));
                self.ensure_workspace_bound();
            }
            Err(e) => self.view.error = Some(diagnostic(&e)),
        }
        self.view.busy = false;
        self.emit();
        if !self.paused && self.sync_key.is_some() && self.view.folder.is_some() {
            self.handle_sync();
        }
    }

    fn handle_device_link(&mut self) {
        self.view.busy = true;
        self.view.device_link = None;
        self.emit();
        self.view.device_link = Some(match (&self.api, &self.view.profile) {
            (Some(api), Some(_)) => match api.create_device_link() {
                Ok(link) => {
                    let now = Instant::now();
                    let code = device_code(link, now, now_secs);
                    // An already expired response must not trigger an issuance every tick.
                    if code.deadline > now { Ok(code) } else {
                        Err(DeviceLinkFailure { message: device_link_unavailable(), retry_at: Some(now + Duration::from_secs(60)) })
                    }
                }
                Err(e) => Err(device_link_error(Some(&e), Instant::now())),
            },
            _ => Err(DeviceLinkFailure { message: device_link_auth_expired(), retry_at: None }),
        });
        self.view.busy = false;
        self.emit();
    }

    fn handle_logout(&mut self, window: AnyWindowHandle) {
        self.share_updates.clear();
        self.view.share_errors.clear();
        let custom_s3 = self.state.backend == Backend::CustomS3;
        if let Some(ref api) = self.api {
            let _ = api.logout();
        }
        self.api = None;
        self.store = None;
        self.sync_key = None;
        self.state.profile = None;
        self.state.backend = Backend::Official;
        self.state.folder_key = None;
        self.state.folder_name = None;
        self.state.folder_path = None;
        self.state.paused = false;
        self.paused = false;
        self.last_focus_sync = None;
        save_state(&self.state);
        clear_secrets();
        self.secrets = SavedSecrets::default();

        self.view.profile = None;
        self.view.bucket = None;
        self.view.device_link = None;
        self.view.conditional_writes = true;
        self.view.target = None;
        self.view.subscription = None;
        self.view.usage = None;
        self.view.key_state = None;
        self.view.key_unlocked = false;
        self.view.folder = None;
        self.view.conflicts.clear();
        self.view.paused = false;
        self.pending_save_at = None;
        self.view.sync = SyncPhase::Idle;
        self.view.error = None;
        self.view.notice = None;
        let message = if custom_s3 { tr("已断开自定义 S3。", "Disconnected from custom S3.") }
            else { tr("已退出轻羽账号，本机文件保留。", "Signed out of QingYu. Your local files were kept.") };
        self.emit_update(Some((window, message)));
    }

    fn handle_unlock(&mut self, password: String) {
        self.view.busy = true;
        self.view.error = None;
        self.view.notice = None;
        self.emit();

        if self.store.is_none() {
            self.connect_store_and_key();
        }
        let Some(ref store) = self.store else {
            self.view.busy = false;
            self.emit();
            return;
        };
        let result = if self.state.backend == Backend::CustomS3 { unlock_password_protected(&**store, &password) }
            else { unlock_with_password(&**store, &password) };
        self.view.conditional_writes = store.conditional_writes();
        match result {
            Ok(sk) => {
                self.secrets.cached_key_repo = Some(store.repository().to_string());
                self.secrets.cached_key_b64 = Some(encode_cached_key(sk.raw()));
                if self.state.backend == Backend::Official { self.secrets.tokens = load_secrets().tokens; }
                let _ = save_secrets(&self.secrets);
                self.sync_key = Some(sk);
                self.view.key_unlocked = true;
                self.view.key_state = Some(KeyState::Locked);
                self.view.notice = Some(tr("数据仓库密钥已解锁。", "Vault key unlocked.").into());
                self.view.busy = false;
                self.ensure_workspace_bound();
                self.emit();
                if !self.paused && self.view.folder.is_some() {
                    self.handle_sync();
                }
            }
            Err(e) => {
                self.view.busy = false;
                self.view.error = Some(diagnostic(&e));
                self.emit();
            }
        }
    }

    fn handle_redeem(&mut self, code: String) {
        let Some(api) = self.api.clone() else { return };
        self.view.busy = true;
        self.view.error = None;
        self.view.notice = None;
        self.emit();
        match api.redeem(&code) {
            Ok(res) => {
                let gb = res.quota_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                let dur = res
                    .duration_days
                    .map(|d| crate::localized_format!("{} 天", "{} days", d))
                    .or_else(|| res.years.map(|y| crate::localized_format!("{} 年", "{} years", y)))
                    .unwrap_or_default();
                self.view.notice = Some(crate::localized_format!("激活码兑换成功：{} GB {}", "Code redeemed: {} GB {}", format!("{gb:.2}"), dur));
                self.refresh_account_inner(false);
            }
            Err(e) => {
                self.view.busy = false;
                self.view.error = Some(crate::localized_format!("兑换失败：{}", "Couldn’t redeem the code: {}", e));
                self.emit();
            }
        }
    }

    fn handle_bind(&mut self, folder: BoundFolder) {
        if self.state.backend == Backend::CustomS3 && self.sync_key.is_none() {
            self.view.error = Some(tr("请先解锁数据仓库密钥", "Unlock the vault key first").into());
            self.emit();
            return;
        }
        #[cfg(mobile)]
        if let Some(target) = &self.view.target {
            let marker = folder.path.join(super::mobile::TARGET_FILE);
            if let Err(e) = std::fs::create_dir_all(marker.parent().unwrap()).and_then(|()| std::fs::write(marker, target)) {
                self.view.error = Some(e.to_string());
                self.emit();
                return;
            }
        }
        self.state.folder_key = Some(folder.key.clone());
        self.state.folder_name = Some(folder.name.clone());
        self.state.folder_path = Some(folder.path.clone());
        save_state(&self.state);
        self.view.folder = Some(folder);
        self.refresh_conflicts();
        self.view.error = None;
        self.emit();
        if !self.paused && self.sync_key.is_some() {
            self.handle_sync();
        }
    }

    fn handle_set_workspace(&mut self, ws: BoundFolder) {
        self.workspace = Some(ws);
        if self.ensure_workspace_bound() {
            self.emit();
            if !self.paused && self.sync_key.is_some() {
                self.handle_sync();
            }
        }
    }

    fn handle_focused(&mut self) {
        self.ensure_workspace_bound();
        let now = Instant::now();
        if self.should_focus_sync(now) {
            self.last_focus_sync = Some(now);
            self.handle_sync();
        }
    }

    #[cfg(target_os = "android")]
    fn handle_online(&mut self) {
        self.ensure_workspace_bound();
        if !self.paused && self.sync_key.is_some() && self.view.folder.is_some() {
            self.handle_sync();
        }
    }

    fn handle_pause(&mut self, paused: bool) {
        self.paused = paused;
        self.state.paused = paused;
        save_state(&self.state);
        self.view.paused = paused;
        if paused {
            self.pending_save_at = None;
            self.view.sync = SyncPhase::Paused;
            self.emit();
        } else {
            self.view.sync = SyncPhase::Idle;
            self.ensure_workspace_bound();
            self.emit();
            if self.sync_key.is_some() && self.view.folder.is_some() {
                self.handle_sync();
            }
        }
    }

    fn handle_sync_now(&mut self) {
        if self.paused {
            self.paused = false;
            self.state.paused = false;
            save_state(&self.state);
            self.view.paused = false;
        }
        self.ensure_workspace_bound();
        self.handle_sync();
    }

    fn handle_quit(&mut self, done: Sender<()>) {
        for ((account, source), job) in std::mem::take(&mut self.share_updates) {
            if job.due <= Instant::now() + SAVE_SYNC_DEBOUNCE && self.view.profile.as_ref().is_some_and(|p| p.id == account) {
                let _ = self.run_share(&account, &source, share::Action::Sync(job.note), &job.control);
            }
        }
        self.ensure_workspace_bound();
        if !self.paused && self.sync_key.is_some() && self.view.folder.is_some() {
            self.handle_sync();
        }
        let _ = done.send(());
    }

    #[cfg(mobile)]
    fn handle_unbind(&mut self) {
        self.state.folder_key = None;
        self.state.folder_name = None;
        self.state.folder_path = None;
        self.state.paused = false;
        self.paused = false;
        self.last_focus_sync = None;
        save_state(&self.state);
        self.view.folder = None;
        self.view.conflicts.clear();
        self.view.paused = false;
        self.pending_save_at = None;
        self.view.sync = SyncPhase::Idle;
        self.view.notice = Some(tr("已解除同步文件夹绑定，本机文件保留。", "The folder no longer syncs. Its files stay on this device.").into());
        self.emit();
    }

    fn refresh_conflicts(&mut self) {
        self.view.conflicts = self.view.folder.as_ref()
            .map(|f| scan_conflicts(&f.path))
            .unwrap_or_default();
    }

    fn handle_saved(&mut self, now: Instant) {
        self.ensure_workspace_bound();
        if self.paused || self.view.folder.is_none() || self.sync_key.is_none() {
            return;
        }
        self.pending_save_at = Some(now + SAVE_SYNC_DEBOUNCE);
    }

    fn pending_save_due(&self, now: Instant) -> bool {
        self.pending_save_at.is_some_and(|deadline| now >= deadline)
    }

    fn next_timeout(&self, now: Instant) -> Duration {
        self.share_updates.values().map(|job| job.due).chain(self.pending_save_at)
            .min().map_or(Duration::from_secs(5), |due| due.saturating_duration_since(now).min(Duration::from_secs(5)))
    }

    fn run_share(&mut self, account: &str, source: &str, action: share::Action, control: &share::Control) -> anyhow::Result<share::State> {
        let result = match (&self.api, &self.view.profile) {
            (Some(api), Some(profile)) if profile.id == account => share::run(api.as_ref(), &home_dir(), account, source, action, control),
            _ => Err(ApiError::new(401, "invalid_token", "尚未登录轻羽账号").into()),
        };
        if result.as_ref().is_err_and(share::auth_error) && self.view.profile.as_ref().is_some_and(|p| p.id == account) {
            self.view.profile = None;
            self.view.key_unlocked = false;
            self.sync_key = None;
            self.store = None;
            self.share_updates.clear();
            self.view.share_errors.clear();
            self.emit();
        }
        result
    }

    fn update_saved_share(&mut self, now: Instant) {
        let Some(key) = self.share_updates.iter().filter(|(_, job)| job.due <= now)
            .min_by_key(|(_, job)| job.due).map(|(key, _)| key.clone()) else { return };
        let mut job = self.share_updates.remove(&key).unwrap();
        let (account, source) = &key;
        if !self.view.profile.as_ref().is_some_and(|p| p.id == *account) { return; }
        match self.run_share(account, source, share::Action::Sync(job.note.clone()), &job.control) {
            Ok(_) => { if self.view.share_errors.remove(source).is_some() { self.emit(); } }
            Err(error) if !share::auth_error(&error) && !share::upload_revoked(&error) => {
                let retry = error.downcast_ref::<ApiError>().is_some_and(|e| e.status == 0 || e.status == 429 || e.status >= 500 || e.code == "version_conflict");
                let message = if retry {
                    tr("网页更新暂未完成，稍后会自动重试。", "The public page update is pending and will retry automatically.")
                } else {
                    tr("网页更新失败。请检查正文和附件，修改并保存后会再次更新。", "Could not update the public page. Check the note and its attachments, then save an edit to try again.")
                };
                self.view.share_errors.insert(source.clone(), message.into());
                self.emit();
                if retry {
                    job.due = Instant::now() + FOCUS_SYNC_THROTTLE;
                    self.share_updates.insert(key, job);
                }
            }
            Err(_) => {}
        }
    }

    fn handle_resolve_conflict(&mut self, conflict_rel: String, action: ConflictAction) {
        let Some(folder) = self.view.folder.clone() else { return };
        match resolve_conflict_file(&folder.path, &conflict_rel, action) {
            Ok(_) => {
                self.refresh_conflicts();
                self.view.error = None;
                self.view.notice = Some(match action {
                    ConflictAction::KeepLocal => tr("已保留本机版本并删除冲突副本。", "Kept local version and removed conflict copy.").into(),
                    ConflictAction::KeepRemote => tr("已用云端版本覆盖原文件。", "Replaced the file with the cloud version.").into(),
                });
                self.emit();
                self.handle_saved(Instant::now());
            }
            Err(e) => {
                self.view.error = Some(e);
                self.emit();
            }
        }
    }

    fn handle_sync(&mut self) {
        self.pending_save_at = None;
        self.last_sync_attempt = Instant::now();
        let Some(folder) = self.view.folder.clone() else { return };
        if !folder.path.is_dir() {
            self.view.sync = SyncPhase::Error(tr("找不到同步文件夹", "Sync folder is unavailable").into());
            self.emit();
            return;
        }
        if self.store.is_none() {
            self.connect_store_and_key();
        }
        let (Some(store), Some(key)) = (&self.store, &self.sync_key) else {
            self.view.sync = SyncPhase::Error(tr("请先解锁数据仓库密钥", "Unlock the vault key first").into());
            self.emit();
            return;
        };

        self.view.sync = SyncPhase::Syncing;
        self.view.error = None;
        self.emit();

        let result = sync_folder(&folder.path, &**store, key);
        self.view.conditional_writes = store.conditional_writes();
        match result {
            Ok(report) => {
                self.refresh_conflicts();
                self.view.sync = SyncPhase::from_report(now_secs(), &report);
                if let Some(ref api) = self.api
                    && (self.view.usage.is_none() || report.uploaded > 0 || report.downloaded > 0)
                {
                    self.view.usage = api.usage().ok();
                }
                self.emit();
            }
            Err(e) => {
                // 若存储配置发生变更，重置 store 以便下次重新协商
                if e.contains("storage_config_changed") {
                    self.store = None;
                }
                self.refresh_conflicts();
                self.view.sync = SyncPhase::Error(sync_error_message(&e));
                self.emit();
            }
        }
    }

    fn should_focus_sync(&self, now: Instant) -> bool {
        if self.paused || self.view.folder.is_none() || self.sync_key.is_none() {
            return false;
        }
        self.last_focus_sync.is_none_or(|t| now.saturating_duration_since(t) >= FOCUS_SYNC_THROTTLE)
    }

    fn should_auto_sync(&self, now: Instant) -> bool {
        if self.paused || self.view.folder.is_none() || self.sync_key.is_none() {
            return false;
        }
        let wait = if matches!(self.view.sync, SyncPhase::Error(_)) {
            ERROR_BACKOFF
        } else {
            AUTO_SYNC_INTERVAL
        };
        now.saturating_duration_since(self.last_sync_attempt) >= wait
    }

    fn maybe_auto_sync(&mut self) {
        self.ensure_workspace_bound();
        if self.should_auto_sync(Instant::now()) {
            self.handle_sync();
        }
    }
}

fn device_code(link: DeviceLink, received: Instant, unix_secs: impl FnOnce() -> u64) -> DeviceCode {
    let secs = link.expires_in.unwrap_or_else(|| link.expires_at.saturating_sub(unix_secs()));
    let deadline = received.checked_add(Duration::from_secs(secs)).unwrap_or(received);
    let url = fdl_core::app_url::Target::QingYuLink { code: link.code }.to_url();
    DeviceCode { url, deadline }
}

/// 登录失败时给人看的一句话：扫码兑换失败多半是码过期或已用过，单独说清楚。
fn sign_in_error(e: &ApiError, redeeming: bool) -> String {
    match e {
        e if e.code == "network" => tr("连不上轻羽云，请检查网络。", "Couldn’t reach QingYu Cloud. Check your network connection.").into(),
        e if e.status == 429 => tr("尝试太频繁，请一分钟后再试。", "Too many attempts. Try again in a minute.").into(),
        e if redeeming && e.status == 401 => tr("二维码已失效或已经用过。请在电脑上重新打开「添加设备」，再扫新的码。",
            "This QR code has expired or was already used. Reopen Add Device on your computer and scan the new code.").into(),
        e => crate::localized_format!("登录失败：{}", "Sign-in failed: {}", diagnostic(&e.to_string())),
    }
}

fn device_link_auth_expired() -> &'static str {
    tr("登录已过期，请重新登录轻羽账号", "Your session expired. Sign in to QingYu again.")
}

fn device_link_unavailable() -> &'static str {
    tr("无法生成设备码", "Could not generate a device code.")
}

fn device_link_error(error: Option<&ApiError>, now: Instant) -> DeviceLinkFailure {
    let message = match error {
        Some(e) if e.status == 429 => tr("生成太频繁，一分钟后自动重试", "Too many codes requested. Retrying in one minute."),
        Some(e) if e.is_auth_expired() => device_link_auth_expired(),
        Some(e) if e.code == "network" => tr("连不上轻羽云，请检查网络", "Could not reach QingYu Cloud. Check your network connection."),
        Some(e) if e.status == 404 => tr("当前轻羽云服务暂不支持扫码登录", "This QingYu Cloud server does not support QR sign-in yet."),
        _ => device_link_unavailable(),
    };
    let retry_at = error.filter(|e| e.status == 429 || e.status >= 500 || e.code == "network")
        .map(|_| now + Duration::from_secs(60));
    DeviceLinkFailure { message, retry_at }
}

/// 同步报错给人看的一句话：原始错误记进日志，界面只展示明确原因和建议动作。
fn sync_error_message(raw: &str) -> String {
    crate::logging::write(&format!("qingyu sync failed: {raw}"));
    let lower = raw.to_ascii_lowercase();
    if lower.contains("storage_config_changed") {
        tr("云端存储配置已变更，正在重新连接，请稍后重试。", "Cloud storage configuration changed. Reconnecting — try again shortly.").into()
    } else if lower.contains("quota") || lower.contains("insufficientstorage") || lower.contains("http 507") || lower.contains("http 402") {
        tr("云端空间已满，请清理无用资源或升级空间。", "Cloud storage is full. Free up space or upgrade your plan.").into()
    } else if lower.contains("401") || lower.contains("403") || lower.contains("invalidaccesskeyid") || lower.contains("signaturedoesnotmatch") || lower.contains("accessdenied") || lower.contains("unauthorized") {
        tr("认证失效或权限不足，请重新登录或检查 S3 密钥。", "Authentication failed or access denied. Sign in again or check your S3 credentials.").into()
    } else if lower.contains("429") || lower.contains("too many") || lower.contains("slowdown") {
        tr("同步请求过于频繁，稍后会自动重试。", "Too many sync requests. Will retry automatically.").into()
    } else if lower.contains("timed out") || lower.contains("timeout") || lower.contains("dns") || lower.contains("connection refused") || lower.contains("network") || lower.contains("failed to connect") || lower.contains("broken pipe") {
        tr("连不上同步服务器，请检查网络。", "Couldn’t reach the sync server. Check your network connection.").into()
    } else {
        diagnostic(raw)
    }
}

fn worker_loop(rx: Receiver<Cmd>, tx: Sender<Update>, initial_ws: Option<BoundFolder>) {
    let mut w = Worker::new(tx, initial_ws);
    w.boot();
    loop {
        w.update_saved_share(Instant::now());
        let timeout = w.next_timeout(Instant::now());
        match rx.recv_timeout(timeout) {
            Ok(Cmd::Login { email, password, window }) => w.handle_login(window, false, |api| api.login(&email, &password)),
            Ok(Cmd::LinkDevice) => w.handle_device_link(),
            #[cfg(mobile)]
            Ok(Cmd::RedeemLink { code, window }) => w.handle_login(window, true, |api| api.redeem_device_link(&code, &fdl_core::store::device().name)),
            Ok(Cmd::ConnectS3(config)) => w.handle_connect_s3(config),
            Ok(Cmd::Logout { window }) => w.handle_logout(window),
            Ok(Cmd::Unlock { password }) => w.handle_unlock(password),
            Ok(Cmd::Redeem { code }) => w.handle_redeem(code),
            Ok(Cmd::RefreshAccount) => w.refresh_account_inner(true),
            Ok(Cmd::Share { account, source, action, control, reply }) => {
                let key = (account.clone(), source.clone());
                let publish = matches!(&*action, share::Action::Publish { .. });
                if publish { w.share_updates.remove(&key); }
                let result = w.run_share(&account, &source, *action, &control);
                if publish && result.is_ok() {
                    if w.view.share_errors.remove(&source).is_some() { w.emit(); }
                    w.share_updates.remove(&key);
                }
                let _ = reply.send(result);
            }
            Ok(Cmd::ShareSaved { account, source, note, control }) => {
                if w.view.profile.as_ref().is_some_and(|p| p.id == account) {
                    w.share_updates.insert((account, source), QueuedShare { note, control, due: Instant::now() + SAVE_SYNC_DEBOUNCE });
                }
            }
            Ok(Cmd::ShareRevoked { account, source }) => {
                w.share_updates.remove(&(account.clone(), source.clone()));
                if w.view.profile.as_ref().is_some_and(|p| p.id == account) && w.view.share_errors.remove(&source).is_some() { w.emit(); }
            }
            Ok(Cmd::BindFolder(f)) => w.handle_bind(f),
            Ok(Cmd::SetWorkspace(ws)) => w.handle_set_workspace(ws),
            #[cfg(mobile)]
            Ok(Cmd::UnbindFolder) => w.handle_unbind(),
            Ok(Cmd::SyncNow) => w.handle_sync_now(),
            Ok(Cmd::Saved) => w.handle_saved(Instant::now()),
            Ok(Cmd::ResolveConflict { conflict_rel, action }) => w.handle_resolve_conflict(conflict_rel, action),
            Ok(Cmd::Focused) => w.handle_focused(),
            #[cfg(target_os = "android")]
            Ok(Cmd::Online) => w.handle_online(),
            Ok(Cmd::Pause(p)) => w.handle_pause(p),
            Ok(Cmd::Quit(done)) => { w.handle_quit(done); break; }
            Err(RecvTimeoutError::Timeout) => {
                if w.pending_save_due(Instant::now()) {
                    w.handle_sync();
                } else {
                    w.maybe_auto_sync();
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_link_renews_at_expiry_and_backs_off_on_temporary_errors() {
        let now = Instant::now();
        let profile = serde_json::from_value(serde_json::json!({ "id": "test", "email": "test@example.com" })).unwrap();
        let mut view = View {
            profile: Some(profile),
            device_link: Some(Ok(DeviceCode { url: String::new(), deadline: now + Duration::from_secs(2) })),
            ..View::default()
        };
        assert!(!view.device_link_refresh_due(now));
        assert!(view.device_link_refresh_due(now + Duration::from_secs(2)));
        view.busy = true;
        assert!(!view.device_link_refresh_due(now + Duration::from_secs(2)));
        view.busy = false;
        for (status, code) in [(429, "rate_limited"), (0, "network"), (503, "unavailable")] {
            view.device_link = Some(Err(device_link_error(Some(&ApiError::new(status, code, "")), now)));
            assert!(!view.device_link_refresh_due(now + Duration::from_secs(59)));
            assert!(view.device_link_refresh_due(now + Duration::from_secs(60)));
        }
        for (status, code) in [(401, "invalid_token"), (404, "not_found")] {
            view.device_link = Some(Err(device_link_error(Some(&ApiError::new(status, code, "")), now)));
            assert!(!view.device_link_refresh_due(now + Duration::from_secs(60)));
        }
    }

    #[test]
    fn device_code_uses_the_relative_expiry_and_falls_back_for_older_servers() {
        let received = Instant::now();
        let link = |expires_in| DeviceLink { code: "x".repeat(43), expires_at: 1_300, expires_in };
        assert_eq!(device_code(link(Some(300)), received, || panic!("relative expiry reads the wall clock")).deadline,
            received + Duration::from_secs(300));
        assert_eq!(device_code(link(None), received, || 1_200).deadline, received + Duration::from_secs(100));
        assert_eq!(device_code(link(None), received, || 1_600).deadline, received);
    }

    #[test]
    fn restores_only_sessions_issued_by_the_official_server() {
        let secrets: SavedSecrets = serde_json::from_value(serde_json::json!({
            "tokens": {"accessToken": "test-access", "refreshToken": "test-refresh", "expiresAt": 100, "sessionExpiresAt": 200},
            "cachedKeyRepo": "old-repository",
            "cachedKeyB64": "test-key"
        })).unwrap();
        for origin in [Some(API_ORIGIN), Some("https://custom.example"), None] {
            let mut json = serde_json::json!({
                "profile": {"id": "test-profile"},
                "folderKey": "test-folder",
                "folderName": "Notes",
                "folderPath": "/notes"
            });
            if let Some(origin) = origin { json["apiOrigin"] = origin.into(); }
            let worker = Worker::restore(serde_json::from_value(json).unwrap(), secrets.clone(), channel().0);
            let trusted = origin == Some(API_ORIGIN);
            assert_eq!(worker.secrets.tokens.is_some(), trusted);
            assert_eq!(worker.secrets.cached_key_b64.is_some(), trusted);
            assert_eq!(worker.view.profile.is_some(), trusted);
            assert_eq!(worker.view.folder.is_some(), trusted);
        }
    }

    #[test]
    fn sync_triggers_respect_intervals_throttle_and_pause() {
        let now = Instant::now();
        let mut worker = Worker::restore(SavedState::default(), SavedSecrets::default(), channel().0);
        worker.view.folder = Some(BoundFolder { key: "k".into(), name: "Notes".into(), path: PathBuf::from("/notes") });
        worker.sync_key = Some(SyncKey::from_raw([7u8; 32]).unwrap());
        worker.last_sync_attempt = now;

        // 定时全量扫描兜底：180s 正常间隔，出错后 300s 退避
        assert!(!worker.should_auto_sync(now + Duration::from_secs(179)));
        assert!(worker.should_auto_sync(now + Duration::from_secs(180)));
        worker.view.sync = SyncPhase::Error("boom".into());
        assert!(!worker.should_auto_sync(now + Duration::from_secs(299)));
        assert!(worker.should_auto_sync(now + Duration::from_secs(300)));

        // 窗口切回前台：首次立即触发，之后 30s 节流
        assert!(worker.should_focus_sync(now));
        worker.last_focus_sync = Some(now);
        assert!(!worker.should_focus_sync(now + Duration::from_secs(29)));
        assert!(worker.should_focus_sync(now + Duration::from_secs(30)));

        // 暂停后禁用自动同步与前台触发
        worker.paused = true;
        assert!(!worker.should_auto_sync(now + Duration::from_secs(600)));
        assert!(!worker.should_focus_sync(now + Duration::from_secs(600)));
        worker.handle_saved(now);
        assert!(worker.pending_save_at.is_none());

        // 保存即触发：2s 防抖，连续保存向后顺延
        worker.paused = false;
        worker.handle_saved(now);
        assert!(!worker.pending_save_due(now + Duration::from_millis(1999)));
        assert!(worker.pending_save_due(now + Duration::from_secs(2)));
        assert!(worker.next_timeout(now) <= SAVE_SYNC_DEBOUNCE);
        worker.handle_saved(now + Duration::from_secs(1));
        assert!(!worker.pending_save_due(now + Duration::from_secs(2)));
        assert!(worker.pending_save_due(now + Duration::from_secs(3)));
    }

    #[test]
    fn sync_error_messages_are_human_readable() {
        assert!(!sync_error_message("HTTP 401 Unauthorized").contains("HTTP 401"));
        assert!(!sync_error_message("storage_quota_exceeded").contains("storage_quota_exceeded"));
        assert!(!sync_error_message("dns error: failed to lookup").contains("dns error"));
        assert!(!sync_error_message("HTTP 429 Too Many Requests").contains("429"));
    }
}
