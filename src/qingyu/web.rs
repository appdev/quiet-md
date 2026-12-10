//! Adapt the server's library and account state to the shared QingYu settings.

use super::{BoundFolder, QingYu, SyncPhase, View};
use crate::settings::tr;
use fdl_core::remote::qingyu::model::{KeyState, Profile};
use fdl_core::web_library::{QINGYU, QingYuCommand, QingYuKey, QingYuStatus, WRITE_HEADER};
use gpui::App;
use std::time::Duration;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

pub(super) fn library_name() -> &'static str { tr("服务器笔记库", "Server library") }

pub(super) fn init(cx: &mut App) {
    send(cx, None);
    cx.spawn(async |cx| loop {
        cx.background_executor().timer(Duration::from_secs(10)).await;
        cx.update(|cx| send(cx, None));
    }).detach();
}

pub(super) fn send(cx: &mut App, command: Option<QingYuCommand>) {
    let action = command.is_some();
    let state = cx.global_mut::<QingYu>();
    if state.request.as_ref().is_some_and(|(is_action, _)| *is_action || !action) { return }
    // An action supersedes an outstanding status read.
    state.request = None;
    if action {
        let mut view = QingYu::view(cx).clone();
        view.busy = true;
        view.error = None;
        if matches!(command, Some(QingYuCommand::Sync)) { view.sync = SyncPhase::Syncing; }
        QingYu::set(cx, view);
    }
    let task = cx.spawn(async move |cx| {
        let result = request(command).await;
        let _ = cx.update(|cx| {
            let pending = cx.global_mut::<QingYu>().request.take();
            let mut view = match result {
                Ok(status) => {
                    if let Some(revision) = &status.revision { crate::web::show_library_update(revision); }
                    project(status)
                }
                Err(error) => {
                    let mut view = QingYu::view(cx).clone();
                    if let Some(error) = error {
                        if action && matches!(view.sync, SyncPhase::Syncing) { view.sync = SyncPhase::Error(error); }
                        else { view.error = Some(error); }
                    }
                    else if view.folder.is_some() { view.sync = SyncPhase::Syncing; }
                    view
                }
            };
            view.busy = false;
            QingYu::set(cx, view);
            drop(pending);
        });
    });
    cx.global_mut::<QingYu>().request = Some((action, task));
}

fn project(status: QingYuStatus) -> View {
    let (key_state, key_unlocked) = match status.key {
        QingYuKey::New => (Some(KeyState::New), false),
        QingYuKey::Locked => (Some(KeyState::Locked), false),
        QingYuKey::Missing => (Some(KeyState::MissingKey), false),
        QingYuKey::Ready => (None, true),
        QingYuKey::Unknown => (None, false),
    };
    let sync = match (status.error.as_ref(), status.last_sync.zip(status.result), status.bound) {
        (Some(error), _, true) => SyncPhase::Error(error.clone()),
        (_, Some((at, r)), true) => SyncPhase::Synced { at, uploaded: r.uploaded, downloaded: r.downloaded, conflicts: r.conflicts, skipped_non_md: r.skipped },
        _ => SyncPhase::Idle,
    };
    View {
        ready: true,
        profile: status.profile.or_else(|| status.account.map(|email| Profile { email, ..Default::default() })),
        subscription: status.subscription,
        usage: status.usage,
        key_state,
        key_unlocked,
        folder: status.bound.then(|| BoundFolder { key: String::new(), name: library_name().into(), path: Default::default() }),
        sync,
        error: if status.bound { None } else { status.error },
        ..Default::default()
    }
}

async fn request(command: Option<QingYuCommand>) -> Result<QingYuStatus, Option<String>> {
    let failed = || Some(tr("无法连接服务器上的轻羽同步服务。", "Could not reach QingYu sync on this server.").to_owned());
    let window = web_sys::window().ok_or_else(failed)?;
    let promise = if let Some(command) = command {
        let body = serde_json::to_string(&command).map_err(|_| failed())?;
        let options = web_sys::RequestInit::new();
        options.set_method("POST");
        options.set_body(&JsValue::from_str(&body));
        let req = web_sys::Request::new_with_str_and_init(QINGYU, &options).map_err(|_| failed())?;
        req.headers().set("Content-Type", "application/json").map_err(|_| failed())?;
        req.headers().set(WRITE_HEADER, "1").map_err(|_| failed())?;
        window.fetch_with_request(&req)
    } else {
        window.fetch_with_str(QINGYU)
    };
    let reply: web_sys::Response = JsFuture::from(promise).await.map_err(|_| failed())?.dyn_into().map_err(|_| failed())?;
    if reply.status() == 423 { return Err(None) }
    let text = JsFuture::from(reply.text().map_err(|_| failed())?).await.map_err(|_| failed())?.as_string().ok_or_else(failed)?;
    if reply.status() == 400 { return Err(Some(text)) }
    if !reply.ok() { return Err(failed()) }
    serde_json::from_str(&text).map_err(|_| failed())
}
