//! The server hosts this page's library. The editor still reads and writes the normal VFS.

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use fdl_core::{
    vfs::{self, PathExt},
    web_library::{Change, Contents, SNAPSHOT, Save, Saved, Snapshot, WRITE_HEADER, visible},
};
use std::{cell::RefCell, collections::BTreeSet, path::{Path, PathBuf}};
use wasm_bindgen::{JsValue, closure::Closure, prelude::wasm_bindgen};

#[wasm_bindgen(module = "/web/selfhost.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn drafts() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn keep(id: &str, body: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn forget(id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = saveStatus)]
    fn save_status(busy: bool, message: &str, recovery: bool);
    #[wasm_bindgen(js_name = guardExit)]
    fn guard_exit(flush: &js_sys::Function);
    #[wasm_bindgen(js_name = showLibraryUpdate)]
    pub(crate) fn show_library_update(revision: &str);
    #[wasm_bindgen(js_name = setLibraryRevision)]
    fn set_library_revision(revision: &str);
}

struct Library {
    root: PathBuf,
    revision: String,
    known: BTreeSet<String>,
    pending: Option<Save>,
    busy: bool,
    retry_at: f64,
    blocked: bool,
    recovery: bool,
}

thread_local! { static LIB: RefCell<Option<Library>> = const { RefCell::new(None) }; }

pub fn enabled() -> bool {
    web_sys::window().and_then(|w| js_sys::Reflect::get(&w, &"QUIET_SELFHOST".into()).ok()).is_some_and(|v| v.is_truthy())
}

pub fn start() {
    super::status("Loading library…");
    crate::web_state::restore();
    wasm_bindgen_futures::spawn_local(async {
        let (loaded, fonts) = futures::join!(open(), futures::future::join_all(FONTS.iter().map(|f| fetch_font(f))));
        if let Err(error) = loaded { super::status(&error); return }
        vfs::journal(true);
        super::status("");
        super::run(fonts.into_iter().flatten().map(Cow::Owned).collect());
    });
}

async fn open() -> Result<(), String> {
    let mut recovery = false;
    if let Ok(saved) = drafts().await {
        for body in js_sys::Array::from(&saved).iter().filter_map(|v| v.as_string()) {
            let Ok(batch) = serde_json::from_str::<Save>(&body) else { continue };
            match submit(&body).await {
                Ok(_) => { let _ = forget(&batch.id).await; }
                Err(_) => recovery = true,
            }
        }
    }
    let snapshot: Snapshot = serde_json::from_slice(&fetch(SNAPSHOT).await?).map_err(|e| format!("Invalid server library: {e}"))?;
    let root = store::Store::default_dir();
    vfs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let mut known = BTreeSet::new();
    for file in snapshot.files {
        if !visible(&file.path) { return Err("Invalid path in the server library".into()) }
        let path = root.join(&file.path);
        match file.value {
            Contents::Directory => vfs::create_dir_all(&path).map_err(|e| e.to_string())?,
            Contents::File(bytes) => vfs::seed(&path, STANDARD.decode(bytes).map_err(|e| e.to_string())?),
            Contents::Delete => return Err("Invalid entry in the server library".into()),
        }
        known.insert(file.path);
    }
    // A browser keeps one identity for the library's per-device metadata across reloads.
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let key = "quiet.selfhost.device";
        let id = storage.get_item(key).ok().flatten().and_then(|s| uuid::Uuid::parse_str(&s).ok()).unwrap_or_else(uuid::Uuid::new_v4);
        let _ = storage.set_item(key, &id.to_string());
        let bytes = serde_json::to_vec(&serde_json::json!({"id": id, "name": "Web", "platform": "web"})).map_err(|e| e.to_string())?;
        vfs::seed(&store::local_data_dir().join("device.json"), bytes);
    }
    set_library_revision(&snapshot.revision);
    LIB.with(|v| *v.borrow_mut() = Some(Library { root, revision: snapshot.revision, known, pending: None, busy: false, retry_at: 0., blocked: false, recovery }));
    if recovery { save_status(false, "An earlier edit could not be saved. Download it to recover your changes.", true); }
    Ok(())
}

pub fn install(cx: &mut App) {
    let cx = cx.to_async();
    let away = Closure::<dyn FnMut()>::new(move || {
        cx.update(|cx| {
            for window in cx.windows().into_iter().filter_map(|w| w.downcast::<app::Workspace>()) {
                let _ = window.update(cx, |w, _, cx| {
                    if !w.store.file_task_busy() && !w.tree_writes_pending() { w.flush(cx); }
                });
            }
            tick(cx);
            crate::web_state::save_now(cx);
        });
    });
    if let Some(w) = web_sys::window() {
        if let Some(d) = w.document() { let _ = d.add_event_listener_with_callback("visibilitychange", away.as_ref().unchecked_ref()); }
        let _ = w.add_event_listener_with_callback("pagehide", away.as_ref().unchecked_ref());
    }
    guard_exit(away.as_ref().unchecked_ref());
    away.forget();
}

pub fn tick(cx: &mut App) {
    crate::web_state::tick(cx);
    let unsaved = cx.windows().into_iter().filter_map(|w| w.downcast::<app::Workspace>())
        .any(|w| w.read(cx).is_ok_and(|w| w.unsaved || w.tree_writes_pending()));
    let body = LIB.with(|lib| {
        let mut lib = lib.borrow_mut();
        let lib = lib.as_mut()?;
        if lib.blocked || lib.busy || super::now_ms() < lib.retry_at { return None }
        if lib.pending.is_none() {
            let changes = collect(lib);
            if changes.is_empty() {
                let message = if lib.recovery { "An earlier edit could not be saved. Download it to recover your changes." }
                    else if unsaved { "Saving to server…" } else { "Saved to server" };
                save_status(unsaved, message, lib.recovery);
                return None;
            }
            lib.pending = Some(Save { id: uuid::Uuid::new_v4().to_string(), revision: lib.revision.clone(), changes });
        }
        lib.busy = true;
        save_status(true, "Saving to server…", lib.recovery);
        let pending = lib.pending.as_ref()?;
        Some((pending.id.clone(), serde_json::to_string(pending).expect("save request encodes")))
    });
    if let Some((id, body)) = body {
        wasm_bindgen_futures::spawn_local(async move {
            let kept = keep(&id, &body).await.is_ok();
            let result = submit(&body).await;
            if result.is_ok() && kept { let _ = forget(&id).await; }
            LIB.with(|lib| {
                let mut lib = lib.borrow_mut();
                let Some(lib) = lib.as_mut() else { return };
                lib.busy = false;
                match result {
                    Ok(saved) => {
                        set_library_revision(&saved.revision);
                        lib.revision = saved.revision;
                        for change in lib.pending.take().expect("save in flight").changes {
                            if matches!(change.value, Contents::Delete) {
                                lib.known.retain(|p| !Path::new(p).starts_with(&change.path));
                            } else { lib.known.insert(change.path); }
                        }
                    }
                    Err(code) if matches!(code, 400 | 403 | 409 | 413 | 422) => {
                        lib.blocked = true;
                        let message = if code == 409 { "The server library changed. Copy later edits and download the pending save before reloading." }
                            else { "The server rejected this save. Copy later edits and download the pending save before reloading." };
                        save_status(true, message, kept || lib.recovery);
                    }
                    Err(_) => {
                        lib.retry_at = super::now_ms() + 3000.;
                        save_status(true, "Could not reach the library. Retrying…", kept || lib.recovery);
                    }
                }
            });
        });
    }
}

fn collect(lib: &Library) -> Vec<Change> {
    fn under(dir: &Path, all: &mut BTreeSet<PathBuf>) {
        for entry in vfs::read_dir(dir).into_iter().flatten().flatten() {
            let p = entry.path();
            let is_dir = p.fs_is_dir();
            if all.insert(p.clone()) && is_dir { under(&p, all); }
        }
    }
    let mut files: BTreeSet<_> = vfs::take_journal().into_iter()
        .filter(|p| p.strip_prefix(&lib.root).ok().and_then(Path::to_str).is_some_and(visible)).collect();
    for dir in files.iter().filter(|p| p.fs_is_dir()).cloned().collect::<Vec<_>>() { under(&dir, &mut files); }
    files.into_iter().filter_map(|p| {
        let path = p.strip_prefix(&lib.root).ok()?.to_str()?;
        if !visible(path) { return None }
        let value = if p.fs_is_dir() { Contents::Directory }
            else if let Ok(bytes) = vfs::read(&p) { Contents::File(STANDARD.encode(bytes)) }
            else if lib.known.contains(path) { Contents::Delete }
            else { return None };
        Some(Change { path: path.to_string(), value })
    }).collect()
}

async fn submit(body: &str) -> Result<Saved, u16> {
    let window = web_sys::window().ok_or(0u16)?;
    let options = web_sys::RequestInit::new();
    options.set_method("POST");
    options.set_body(&JsValue::from_str(body));
    let request = web_sys::Request::new_with_str_and_init(SNAPSHOT, &options).map_err(|_| 0u16)?;
    request.headers().set("Content-Type", "application/json").map_err(|_| 0u16)?;
    request.headers().set(WRITE_HEADER, "1").map_err(|_| 0u16)?;
    let reply: web_sys::Response = JsFuture::from(window.fetch_with_request(&request)).await.map_err(|_| 0u16)?.dyn_into().map_err(|_| 0u16)?;
    if !reply.ok() { return Err(reply.status()) }
    let text = JsFuture::from(reply.text().map_err(|_| 0u16)?).await.map_err(|_| 0u16)?.as_string().ok_or(0u16)?;
    serde_json::from_str(&text).map_err(|_| 0)
}
