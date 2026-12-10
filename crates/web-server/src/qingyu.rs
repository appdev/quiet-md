//! The server is a QingYu device. The browser only configures its binding and reads status.

use crate::library::{Library, atomic, read_json};
use anyhow::Result;
use fdl_core::remote::{
    UreqHttp,
    qingyu::{
        api::{API_ORIGIN, ApiClient, Profile, Subscription, Tokens, Usage, now_secs},
        crypto::{KEY_FILE_PATH, KeyEnvelope, SyncKey, decode_cached_key, encode_cached_key, parse_key_envelope},
        s3::{CloudV2Store, ObjectStore},
        sync::{KeyState, check_key_state, unlock_with_password},
    },
};
use fdl_core::web_library::{QingYuCommand as Command, QingYuKey, QingYuReport, QingYuStatus};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_secs(180);
const RETRY: Duration = Duration::from_secs(300);
const CONNECT_FAILED: &str = "无法连接轻羽云。请检查账号会话、订阅和服务器网络。";
const STORAGE_CHANGED: &str = "轻羽的云仓库已变更。请退出后重新连接，再确认绑定。";

#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    origin: String,
    account: String,
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    subscription: Option<Subscription>,
    #[serde(default)]
    usage: Option<Usage>,
    tokens: Tokens,
    repository: String,
    bound: bool,
    key: Option<String>,
}

struct Session {
    file: PathBuf,
    stored: Arc<Mutex<Stored>>,
    api: Arc<ApiClient<UreqHttp>>,
}

impl Session {
    fn new(file: PathBuf, stored: Stored) -> Self {
        let api = ApiClient::new(UreqHttp::new(None), Some(stored.tokens.clone()));
        let stored = Arc::new(Mutex::new(stored));
        let save_to = file.clone();
        let state = stored.clone();
        let api = api.with_token_hook(move |tokens| {
            let mut state = state.lock().unwrap();
            state.tokens = tokens.clone();
            if write_session(&save_to, &state).is_err() { eprintln!("could not persist rotated QingYu tokens"); }
        });
        Self { file, stored, api: Arc::new(api) }
    }

    fn change(&self, amend: impl FnOnce(&mut Stored)) -> Result<()> {
        let mut state = self.stored.lock().unwrap();
        let mut next = state.clone();
        amend(&mut next);
        write_session(&self.file, &next)?;
        *state = next;
        Ok(())
    }
}

fn write_session(file: &Path, state: &Stored) -> Result<()> {
    // The temporary file makes the replacement atomic and is private to the server user.
    atomic(file, |out| Ok(serde_json::to_writer(out, state)?))
}

pub struct QingYu {
    file: PathBuf,
    session: Option<Session>,
    store: Option<Box<dyn ObjectStore>>,
    key: Option<SyncKey>,
    key_state: Option<KeyState>,
    last: Option<(u64, QingYuReport)>,
    last_error: Option<&'static str>,
    next: Instant,
}

impl QingYu {
    pub fn open(directory: &Path) -> Self {
        let file = directory.join("qingyu-session.json");
        let (session, last_error) = match read_json::<Stored>(&file) {
            Ok(Some(state)) if state.origin == API_ORIGIN => (Some(Session::new(file.clone(), state)), None),
            Ok(None) => (None, None),
            _ => (None, Some("无法读取服务端轻羽会话。请重新登录轻羽。")),
        };
        Self { file, session, store: None, key: None, key_state: None, last: None, last_error, next: Instant::now() }
    }

    pub fn status(&self) -> QingYuStatus {
        let (account, profile, subscription, usage, bound, cached) = self.session.as_ref().map_or_else(Default::default, |s| {
            let state = s.stored.lock().unwrap();
            (Some(state.account.clone()), state.profile.clone(), state.subscription.clone(), state.usage.clone(), state.bound, state.key.is_some())
        });
        let key = if self.key.is_some() || cached && self.key_state.is_none() { QingYuKey::Ready } else {
            match self.key_state {
                Some(KeyState::New) => QingYuKey::New,
                Some(KeyState::Locked) => QingYuKey::Locked,
                Some(KeyState::MissingKey) => QingYuKey::Missing,
                _ => QingYuKey::Unknown,
            }
        };
        QingYuStatus { account, profile, subscription, usage, bound, key, last_sync: self.last.as_ref().map(|(time, _)| *time),
            result: self.last.as_ref().map(|(_, r)| r.clone()), error: self.last_error.map(str::to_owned), revision: None }
    }

    pub fn due(&self) -> bool {
        if Instant::now() < self.next { return false }
        self.session.as_ref().is_some_and(|s| {
            let state = s.stored.lock().unwrap();
            state.bound && (state.key.is_some() || self.key.is_some())
        })
    }

    pub fn command(&mut self, command: Command) -> Result<(), &'static str> {
        match command {
            Command::Login { email, password } => {
                if email.trim().is_empty() || password.is_empty() { return Err("请输入账号和密码。") }
                self.login(|api| api.login(&email, &password))
            }
            Command::DeviceLink { code } => {
                let code = code.trim();
                if code.len() != 43 || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) { return Err("轻羽设备码无效。") }
                self.login(|api| api.redeem_device_link(code, "QingYu Web"))
            }
            Command::Unlock { password } => {
                if password.is_empty() { return Err("请输入仓库密钥密码。") }
                self.connect()?;
                let store = self.store.as_ref().expect("connected");
                if self.key_state == Some(KeyState::MissingKey) { return Err("云仓库已有数据，但缺少密钥文件。") }
                let key = unlock_with_password(store.as_ref(), &password).map_err(|_| "无法解锁仓库。请检查仓库密码或轻羽云的连接。")?;
                self.cache_key(key)?;
                self.next = Instant::now();
                Ok(())
            }
            Command::Bind | Command::Unbind => {
                let bind = matches!(command, Command::Bind);
                let session = self.session.as_ref().ok_or("请先登录轻羽。")?;
                if bind && self.key.is_none() && session.stored.lock().unwrap().key.is_none() { return Err("请先解锁云仓库。") }
                session.change(|s| s.bound = bind).map_err(|_| "保存绑定状态失败。")?;
                self.next = Instant::now();
                Ok(())
            }
            Command::Refresh => self.refresh_account(),
            Command::Logout => self.logout(),
            Command::Sync => unreachable!("sync runs with the library locked"),
        }.inspect(|_| self.last_error = None)
    }

    fn login(&mut self, login: impl FnOnce(&ApiClient<UreqHttp>) -> Result<Tokens, fdl_core::remote::qingyu::api::ApiError>) -> Result<(), &'static str> {
        if self.session.is_some() { return Err("切换账号前请先退出当前轻羽账号。") }
        let api = ApiClient::new(UreqHttp::new(None), None);
        login(&api).map_err(|e| if e.status == 401 { "轻羽账号、密码或设备码无效。" } else { CONNECT_FAILED })?;
        let api = Arc::new(api);
        let result = (|| {
            let profile = api.me().map_err(|_| CONNECT_FAILED)?;
            let store = CloudV2Store::connect(api.clone()).map_err(|_| CONNECT_FAILED)?;
            let key_state = check_key_state(&store).map_err(|_| CONNECT_FAILED)?;
            let key = if key_state == KeyState::V1Ready { Some(unlock_with_password(&store, "").map_err(|_| CONNECT_FAILED)?) } else { None };
            let account = [&profile.email, &profile.name, &profile.id].into_iter().find(|value| !value.is_empty()).ok_or(CONNECT_FAILED)?.clone();
            let state = Stored { origin: API_ORIGIN.into(), account, profile: Some(profile),
                subscription: api.subscription().ok(), usage: api.usage().ok(), tokens: api.current_tokens().ok_or(CONNECT_FAILED)?,
                repository: store.repository().to_string(), bound: false, key: key.as_ref().map(|key| encode_cached_key(key.raw())) };
            write_session(&self.file, &state).map_err(|_| "无法保存服务端轻羽会话。")?;
            self.session = Some(Session::new(self.file.clone(), state));
            self.key = key;
            self.key_state = Some(key_state);
            Ok(())
        })();
        if result.is_err() { let _ = api.logout(); }
        result
    }

    fn refresh_account(&mut self) -> Result<(), &'static str> {
        let session = self.session.as_ref().ok_or("请先登录轻羽。")?;
        let profile = session.api.me().map_err(|_| CONNECT_FAILED)?;
        let subscription = session.api.subscription().ok();
        let usage = session.api.usage().ok();
        session.change(|s| { s.profile = Some(profile); s.subscription = subscription; s.usage = usage; })
            .map_err(|_| "无法保存轻羽账号状态。")?;
        self.store = None;
        self.connect()
    }

    fn logout(&mut self) -> Result<(), &'static str> {
        match std::fs::remove_file(&self.file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("无法清理服务端轻羽会话。"),
        }
        if let Some(session) = self.session.take() {
            // Use an API without a rotation hook so a refresh during logout cannot recreate the file.
            let api = ApiClient::new(UreqHttp::new(None), session.api.current_tokens());
            let _ = api.logout();
        }
        self.store = None;
        self.key = None;
        self.key_state = None;
        self.last = None;
        Ok(())
    }

    fn connect(&mut self) -> Result<(), &'static str> {
        if self.store.is_some() { return Ok(()) }
        let session = self.session.as_ref().ok_or("请先登录轻羽。")?;
        let store = CloudV2Store::connect(session.api.clone()).map_err(|_| CONNECT_FAILED)?;
        let cached = {
            let state = session.stored.lock().unwrap();
            if state.repository != store.repository() { return Err(STORAGE_CHANGED) }
            state.key.clone()
        };
        let state = check_key_state(&store).map_err(|_| CONNECT_FAILED)?;
        let key = match state {
            KeyState::V1Ready => Some(unlock_with_password(&store, "").map_err(|_| CONNECT_FAILED)?),
            KeyState::Locked => {
                if let Some(cached) = cached {
                    let bytes = store.get(KEY_FILE_PATH).map_err(|_| CONNECT_FAILED)?.ok_or(CONNECT_FAILED)?;
                    let key_id = match parse_key_envelope(&bytes).map_err(|_| CONNECT_FAILED)? {
                        KeyEnvelope::V2Password { key_id, .. } => key_id,
                        KeyEnvelope::V1Bucket { .. } => return Err(CONNECT_FAILED),
                    };
                    let key = decode_cached_key(&cached).ok().and_then(|raw| SyncKey::from_raw(raw).ok())
                        .filter(|key| key.key_id() == key_id);
                    if key.is_none() { session.change(|s| s.key = None).map_err(|_| "无法清理过期仓库密钥。")?; }
                    key
                } else { None }
            }
            _ => None,
        };
        self.key_state = Some(state);
        self.key = key;
        self.store = Some(Box::new(store));
        Ok(())
    }

    fn cache_key(&mut self, key: SyncKey) -> Result<(), &'static str> {
        self.session.as_ref().ok_or("请先登录轻羽。")?
            .change(|s| s.key = Some(encode_cached_key(key.raw()))).map_err(|_| "保存服务端仓库密钥失败。")?;
        self.key = Some(key);
        Ok(())
    }

    pub fn sync(&mut self, library: &mut Library) -> Result<(), &'static str> {
        let result = self.sync_inner(library);
        self.next = Instant::now() + if result.is_ok() { INTERVAL } else { RETRY };
        self.last_error = result.as_ref().err().copied();
        result
    }

    fn sync_inner(&mut self, library: &mut Library) -> Result<(), &'static str> {
        if !self.session.as_ref().is_some_and(|s| s.stored.lock().unwrap().bound) { return Err("请先绑定服务器笔记库。") }
        self.connect()?;
        let (Some(store), Some(key)) = (&self.store, &self.key) else { return Err("请先解锁云仓库。") };
        let result = library.sync_qingyu(store.as_ref(), key);
        let report = match result {
            Ok(r) => r,
            Err(_) => {
                self.store = None;
                return Err("轻羽同步失败。请检查云仓库连接和仓库密码后重试。");
            }
        };
        self.last = Some((now_secs(), report.into()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use fdl_core::{
        remote::qingyu::{s3::GetResult, sync::sync_folder},
        web_library::{Change, Contents, Save},
    };
    use std::collections::BTreeMap;

    fn session(bound: bool) -> Stored {
        Stored {
            origin: API_ORIGIN.into(), account: "user@example.test".into(), repository: "repository".into(), bound,
            profile: None, subscription: None, usage: None,
            tokens: Tokens { access_token: "test-access-value".into(), refresh_token: "test-refresh-value".into(), expires_at: 5, session_expires_at: 10 },
            key: Some(encode_cached_key(&[7; 32])),
        }
    }

    #[test]
    fn restores_binding_without_exposing_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("qingyu-session.json");
        write_session(&file, &session(true)).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let mut sync = QingYu::open(temp.path());
        assert!(sync.due());
        let status = serde_json::to_value(sync.status()).unwrap();
        assert_eq!(status["account"], "user@example.test");
        assert_eq!(status["bound"], true);
        assert_eq!(status["key"], "ready");
        for value in ["test-access-value", "test-refresh-value", &encode_cached_key(&[7; 32])] {
            assert!(!status.to_string().contains(value));
        }
        sync.command(Command::Unbind).unwrap();
        assert!(!QingYu::open(temp.path()).due());
    }

    #[derive(Clone, Default)]
    struct Vault(Arc<Mutex<BTreeMap<String, Vec<u8>>>>);

    impl ObjectStore for Vault {
        fn repository(&self) -> &str { "repository" }
        fn get(&self, path: &str) -> Result<Option<Vec<u8>>, String> { Ok(self.0.lock().unwrap().get(path).cloned()) }
        fn get_if_changed(&self, path: &str, etag: Option<&str>) -> Result<GetResult, String> {
            let Some(body) = self.get(path)? else { return Ok(GetResult::Absent) };
            let tag = fdl_core::remote::qingyu::crypto::sha256_hex(&body);
            Ok(if Some(tag.as_str()) == etag { GetResult::Unchanged } else { GetResult::Found { body, etag: Some(tag) } })
        }
        fn put(&self, path: &str, bytes: Vec<u8>) -> Result<(), String> { self.0.lock().unwrap().insert(path.into(), bytes); Ok(()) }
        fn put_if_absent(&self, path: &str, bytes: Vec<u8>) -> Result<bool, String> {
            if self.exists(path)? { return Ok(false) }
            self.put(path, bytes)?;
            Ok(true)
        }
        fn put_if_match(&self, path: &str, bytes: Vec<u8>, etag: Option<&str>) -> Result<bool, String> {
            if etag.is_some() && !matches!(self.get_if_changed(path, etag)?, GetResult::Unchanged) { return Ok(false) }
            self.put(path, bytes)?;
            Ok(true)
        }
        fn exists(&self, path: &str) -> Result<bool, String> { Ok(self.0.lock().unwrap().contains_key(path)) }
        fn delete(&self, path: &str) -> Result<(), String> { self.0.lock().unwrap().remove(path); Ok(()) }
    }

    #[test]
    fn server_library_syncs_both_ways_and_keeps_its_checkpoint_private() {
        let local = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        let vault = Vault::default();
        let key = SyncKey::from_raw([7; 32]).unwrap();
        std::fs::write(remote.path().join("From QingYu.md"), "remote content").unwrap();
        sync_folder(remote.path(), &vault, &key).unwrap();

        let mut library = Library::open(local.path()).unwrap();
        let revision = library.snapshot().unwrap().revision;
        let body = "browser content";
        let saved = library.save(Save { id: "7d8b859a-e603-46df-a139-180124781409".into(), revision, changes: vec![
            Change { path: "From Web.md".into(), value: Contents::File(STANDARD.encode(body)) },
        ] }).unwrap();
        let mut sync = QingYu::open(library.state_dir());
        sync.session = Some(Session::new(sync.file.clone(), session(true)));
        sync.store = Some(Box::new(vault.clone()));
        sync.key = Some(key.clone());
        sync.sync(&mut library).unwrap();

        let snapshot = library.snapshot().unwrap();
        assert_ne!(snapshot.revision, saved.revision);
        assert!(snapshot.files.iter().any(|item| item.path == "From QingYu.md"));
        assert!(!snapshot.files.iter().any(|item| item.path.contains("qingyu-sync.json")));
        sync_folder(remote.path(), &vault, &key).unwrap();
        assert_eq!(std::fs::read_to_string(remote.path().join("From Web.md")).unwrap(), body);
        sync.sync(&mut library).unwrap();
        assert_eq!(library.revision().unwrap(), snapshot.revision);
    }
}
