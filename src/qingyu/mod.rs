//! 轻羽云同步的共享设置与平台入口：
//! - 与轻羽原 App 互通 `vault-v2/`（端到端加密，仅互通 Markdown 与图片）
//! - 轻羽云与自定义 S3 各有一个页签，桌面和手机同一套页面。

#[cfg(not(target_family = "wasm"))]
mod account;
#[cfg(not(target_family = "wasm"))]
mod flow;
#[cfg(mobile)]
mod mobile;
#[cfg(not(target_family = "wasm"))]
mod runtime;
#[cfg(not(target_family = "wasm"))]
pub(crate) use runtime::{queue_share_update, share_request};
#[cfg(not(target_family = "wasm"))]
mod s3_form;
pub mod ui;
#[cfg(target_family = "wasm")]
mod web;

#[cfg(not(target_family = "wasm"))]
use fdl_core::remote::qingyu::api::{ApiClient, Tokens};
use fdl_core::remote::qingyu::model::{KeyState, Profile, Subscription, Usage};
#[cfg(not(target_family = "wasm"))]
use fdl_core::remote::qingyu::model::SyncReport;
#[cfg(not(target_family = "wasm"))]
pub use fdl_core::remote::qingyu::sync::{ConflictAction, ConflictFile};
#[cfg(target_family = "wasm")]
use fdl_core::web_library::QingYuCommand;
use gpui::{AnyWindowHandle, App, Global};
use std::path::PathBuf;
#[cfg(not(target_family = "wasm"))]
use web_time::Instant;

#[cfg(target_os = "ios")]
type AccountHttp = crate::url_session::NsHttp;
#[cfg(not(any(target_os = "ios", target_family = "wasm")))]
type AccountHttp = fdl_core::remote::UreqHttp;

#[cfg(not(target_family = "wasm"))]
fn account_api(tokens: Option<Tokens>) -> ApiClient<AccountHttp> {
    #[cfg(target_os = "ios")]
    let http = AccountHttp::new();
    #[cfg(not(target_os = "ios"))]
    let http = AccountHttp::new(None);
    ApiClient::new(http, tokens)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncPhase {
    #[default]
    Idle,
    Syncing,
    Paused,
    Synced {
        at: u64,
        uploaded: usize,
        downloaded: usize,
        conflicts: usize,
        skipped_non_md: usize,
    },
    Error(String),
}

#[cfg(not(target_family = "wasm"))]
impl SyncPhase {
    pub fn from_report(at: u64, r: &SyncReport) -> Self {
        Self::Synced {
            at,
            uploaded: r.uploaded,
            downloaded: r.downloaded,
            conflicts: r.conflicts,
            skipped_non_md: r.skipped_non_md,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundFolder {
    pub key: String,
    pub name: String,
    pub path: PathBuf,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCode {
    pub(super) url: String,
    pub(super) deadline: Instant,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DeviceLinkFailure {
    pub(super) message: &'static str,
    pub(super) retry_at: Option<Instant>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub ready: bool,
    pub busy: bool,
    pub profile: Option<Profile>,
    pub bucket: Option<(String, String)>,
    pub conditional_writes: bool,
    #[cfg(not(target_family = "wasm"))]
    pub(super) device_link: Option<Result<DeviceCode, DeviceLinkFailure>>,
    pub target: Option<String>,
    pub subscription: Option<Subscription>,
    pub usage: Option<Usage>,
    pub key_state: Option<KeyState>,
    pub key_unlocked: bool,
    pub folder: Option<BoundFolder>,
    pub paused: bool,
    pub sync: SyncPhase,
    #[cfg(not(target_family = "wasm"))]
    pub conflicts: Vec<ConflictFile>,
    #[cfg(not(target_family = "wasm"))]
    pub(crate) share_errors: std::collections::BTreeMap<String, String>,
    pub error: Option<String>,
    pub notice: Option<String>,
}

impl View {
    #[cfg(not(target_family = "wasm"))]
    #[cfg_attr(mobile, allow(dead_code))]
    fn device_link_refresh_due(&self, now: Instant) -> bool {
        !self.busy && self.profile.is_some() && match &self.device_link {
            Some(Ok(code)) => code.deadline <= now,
            Some(Err(failure)) => failure.retry_at.is_some_and(|retry| retry <= now),
            None => false,
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn connected(&self) -> bool { self.profile.is_some() || self.bucket.is_some() }
}

pub struct QingYu {
    view: View,
    #[cfg(target_family = "wasm")]
    request: Option<(bool, gpui::Task<()>)>,
}

impl Global for QingYu {}

pub fn init(cx: &mut App) {
    #[cfg(target_family = "wasm")]
    if !crate::web::server_library() { return }
    cx.set_global(QingYu { view: View::default(), #[cfg(target_family = "wasm")] request: None });
    #[cfg(not(target_family = "wasm"))]
    runtime::init(cx);
    #[cfg(target_family = "wasm")]
    web::init(cx);
}

impl QingYu {
    #[cfg(not(target_family = "wasm"))]
    #[cfg_attr(mobile, allow(dead_code))]
    pub fn create_device_link(cx: &mut App) {
        runtime::create_device_link(cx);
    }

    pub fn view(cx: &App) -> &View {
        static NONE: std::sync::OnceLock<View> = std::sync::OnceLock::new();
        if cx.has_global::<QingYu>() {
            &cx.global::<QingYu>().view
        } else {
            NONE.get_or_init(View::default)
        }
    }

    pub(crate) fn set(cx: &mut App, view: View) {
        if cx.global::<QingYu>().view != view {
            cx.global_mut::<QingYu>().view = view;
            cx.refresh_windows();
        }
    }

    pub fn login(email: String, password: String, window: AnyWindowHandle, cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        runtime::login(email, password, window, cx);
        #[cfg(target_family = "wasm")]
        { let _ = window; web::send(cx, Some(QingYuCommand::Login { email, password })); }
    }

    pub fn logout(window: AnyWindowHandle, cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        runtime::logout(window, cx);
        #[cfg(target_family = "wasm")]
        { let _ = window; web::send(cx, Some(QingYuCommand::Logout)); }
    }

    pub fn unlock(password: String, cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        runtime::unlock(password, cx);
        #[cfg(target_family = "wasm")]
        web::send(cx, Some(QingYuCommand::Unlock { password }));
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn redeem(code: String, cx: &mut App) { runtime::redeem(code, cx); }

    #[cfg(target_family = "wasm")]
    pub fn link_device(code: String, cx: &mut App) { web::send(cx, Some(QingYuCommand::DeviceLink { code })); }

    #[cfg(target_family = "wasm")]
    pub fn bind_server_library(cx: &mut App) { web::send(cx, Some(QingYuCommand::Bind)); }

    pub fn refresh_account(cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        runtime::refresh_account(cx);
        #[cfg(target_family = "wasm")]
        {
            let command = Self::view(cx).profile.is_some().then_some(QingYuCommand::Refresh);
            web::send(cx, command);
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn bind_folder(key: String, name: String, path: PathBuf, cx: &mut App) { runtime::bind_folder(key, name, path, cx); }

    #[cfg(not(target_family = "wasm"))]
    pub fn set_workspace(key: String, name: String, path: PathBuf, cx: &mut App) { runtime::set_workspace(key, name, path, cx); }

    #[cfg(not(target_family = "wasm"))]
    pub fn focused(cx: &mut App) { runtime::focused(cx); }

    /// 编辑器保存文档或本地清理文件后通知同步线程，经短防抖立即推送（不再等 180 秒轮询）。
    pub fn saved(cx: &App) {
        #[cfg(not(target_family = "wasm"))]
        runtime::saved(cx);
        #[cfg(target_family = "wasm")]
        let _ = cx;
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn resolve_conflict(conflict_rel: String, action: ConflictAction, cx: &mut App) {
        runtime::resolve_conflict(conflict_rel, action, cx);
    }

    #[cfg(target_os = "android")]
    pub fn online(cx: &mut App) { runtime::online(cx); }

    #[cfg(not(target_family = "wasm"))]
    pub fn pause(paused: bool, cx: &mut App) { runtime::pause(paused, cx); }

    #[cfg(mobile)]
    pub fn unbind_folder(cx: &mut App) { runtime::unbind_folder(cx); }

    pub fn sync_now(cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        runtime::sync_now(cx);
        #[cfg(target_family = "wasm")]
        web::send(cx, Some(QingYuCommand::Sync));
    }

    pub fn dismiss_message(cx: &mut App) {
        let mut v = Self::view(cx).clone();
        v.error = None;
        v.notice = None;
        Self::set(cx, v);
    }
}
