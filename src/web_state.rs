//! What the web client keeps of the person's own state across a reload, which the desktop keeps
//! on disk: the settings folder (`Store::settings_dir`: 偏好设置, shortcuts, emoji, the window's
//! settings, themes), which in the browser lives in memory outside the folders the sync worker
//! keeps, and the window as it was left (the folders open in the sidebar, the page, folder,
//! settings page or trash in front). Both go to localStorage a moment after they change, and as the page goes; the
//! settings come back before the app reads them, the window once its folders are listed.
use crate::app::{View, Workspace};
use crate::settings::Page;
use fdl_core::vfs::{self, PathExt};
use gpui::App;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

const SETTINGS: &str = "quiet.settings";
const WINDOW: &str = "quiet.window";
/// The settings folder's files kept (text, all of them), and its themes.
const NAMES: [&str; 4] = ["preferences.json", "shortcuts.json", "emoji.json", "settings.json"];
const THEMES: &str = "themes";
const PAGES: [Page; 8] = [Page::General, Page::Appearance, Page::Editing, Page::Shortcuts, Page::Sync, Page::Privacy, Page::Agents, Page::About];
/// localStorage holds a few MB per site: a settings folder past this isn't kept.
const MOST: usize = 1 << 20;

thread_local! {
    static SAVED: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static LAST_LOOK: Cell<f64> = const { Cell::new(0.) };
    /// The window as it was left, until it is put back (then the window is saved as it goes).
    static PENDING: RefCell<Option<Window>> = const { RefCell::new(None) };
    static RESTORED: Cell<bool> = const { Cell::new(false) };
    static OPEN_SERVER_SYNC: Cell<bool> = const { Cell::new(false) };
}

fn storage() -> Option<web_sys::Storage> { web_sys::window()?.local_storage().ok()? }
fn hash(s: &str) -> u64 { let mut h = std::hash::DefaultHasher::new(); s.hash(&mut h); h.finish() }

/// The settings folder as text files, by path under it.
fn settings_files() -> BTreeMap<String, String> {
    let dir = fdl_core::store::Store::settings_dir();
    let mut out = BTreeMap::new();
    for n in NAMES { if let Ok(s) = vfs::read_to_string(dir.join(n)) { out.insert(n.to_string(), s); } }
    for e in vfs::read_dir(dir.join(THEMES)).into_iter().flatten().flatten() {
        let p = e.path();
        if p.fs_is_file() && let (Some(name), Ok(s)) = (p.file_name(), vfs::read_to_string(&p)) { out.insert(format!("{THEMES}/{}", name.to_string_lossy()), s); }
    }
    out
}

/// The window as kept: folders open in the sidebar, what is in front.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Window {
    #[serde(default)] expanded: Vec<String>,
    #[serde(default)] folded_tops: Vec<String>,
    #[serde(default)] folded: [bool; 3],
    #[serde(default = "yes")] sidebar_open: bool,
    /// "doc" with `current`, "folder" with `folder`, "settings" (on `page`) or "trash" over `from`
    /// (what 返回 goes back to, "doc" or "folder"); anything else opens as a first visit does.
    #[serde(default)] view: String,
    #[serde(default)] page: String,
    #[serde(default)] from: String,
    #[serde(default)] current: Option<String>,
    #[serde(default)] folder: Option<String>,
}
fn yes() -> bool { true }

impl Window {
    fn of(w: &Workspace) -> Window {
        let mut expanded: Vec<String> = w.expanded.iter().cloned().collect();
        let mut folded_tops: Vec<String> = w.folded_tops.iter().cloned().collect();
        expanded.sort(); folded_tops.sort();
        let name = |v: View| match v { View::Doc => "doc", View::Folder => "folder", View::Settings => "settings", View::Trash => "trash", View::Default => "" }.to_string();
        let page = if w.view == View::Settings { format!("{:?}", w.settings_page) } else { String::new() };
        let from = if matches!(w.view, View::Settings | View::Trash) { name(w.settings_from) } else { String::new() };
        Window { expanded, folded_tops, folded: w.folded, sidebar_open: w.sidebar_open, view: name(w.view), page, from, current: w.current.clone(), folder: w.folder_current.clone() }
    }
}

/// Before the app starts (src/web.rs): the settings folder as this browser last had it, and the
/// window to put back.
pub fn restore() {
    let Some(s) = storage() else { return };
    if let Some(files) = s.get_item(SETTINGS).ok().flatten().and_then(|j| serde_json::from_str::<BTreeMap<String, String>>(&j).ok()) {
        let dir = fdl_core::store::Store::settings_dir();
        for (rel, text) in &files {
            // Only the names written here: nothing that climbs out of the folder.
            if !(NAMES.contains(&rel.as_str()) || rel.strip_prefix("themes/").is_some_and(|n| !n.is_empty() && !n.contains(['/', '\\']) && n != "..")) { continue }
            let p = dir.join(rel);
            if let Some(d) = p.parent() { let _ = vfs::create_dir_all(d); }
            let _ = vfs::write(&p, text);
        }
        SAVED.with(|c| c.set((hash(&serde_json::to_string(&files).unwrap_or_default()), c.get().1)));
    }
    let mut w = s.get_item(WINDOW).ok().flatten().and_then(|j| serde_json::from_str::<Window>(&j).ok());
    // Opened to Settings › Sync (`/?settings=sync`, where the account page's old addresses go): that
    // goes in front, over the page as it was left, rather than the page itself.
    let sync = web_sys::window().and_then(|w| w.location().search().ok()).and_then(|q| web_sys::UrlSearchParams::new_with_str(&q).ok()).and_then(|p| p.get("settings")).is_some_and(|v| v == "sync");
    if sync && crate::web::server_library() { OPEN_SERVER_SYNC.with(|open| open.set(true)); }
    if sync && let Some(w) = &mut w {
        if !matches!(w.view.as_str(), "settings" | "trash") { w.from = std::mem::take(&mut w.view) }
        w.view = "settings".into();
        w.page = format!("{:?}", Page::Sync);
    }
    PENDING.with(|p| *p.borrow_mut() = w);
}

/// What changed kept now, not at the next look (the page is going: a reload right after folding
/// a folder lost the fold).
pub fn save_now(cx: &mut App) {
    LAST_LOOK.with(|l| l.set(0.));
    tick(cx);
}

/// Every tick (src/web.rs), at most once a second: the window put back once its folders are
/// listed, then what changed kept.
pub fn tick(cx: &mut App) {
    let now = js_sys::Date::now();
    // Signing out cleared what is kept here: nothing goes back.
    if now - LAST_LOOK.with(|l| l.get()) < 1000. { return }
    LAST_LOOK.with(|l| l.set(now));
    let Some(s) = storage() else { return };
    let files = serde_json::to_string(&settings_files()).unwrap_or_default();
    let h = hash(&files);
    if h != SAVED.with(|c| c.get().0) && files.len() <= MOST && s.set_item(SETTINGS, &files).is_ok() { SAVED.with(|c| c.set((h, c.get().1))); }
    let Some(handle) = cx.windows().into_iter().find_map(|w| w.downcast::<Workspace>()) else { return };
    if !RESTORED.with(|r| r.get()) {
        let open_sync = OPEN_SERVER_SYNC.with(Cell::get);
        let ready = handle.read(cx).is_ok_and(|w| !w.store.loading() && (open_sync || !w.entries.is_empty()));
        if !ready { return }
        RESTORED.with(|r| r.set(true));
        if let Some(saved) = PENDING.with(|p| p.borrow_mut().take()) {
            let _ = handle.update(cx, |w, window, cx| {
                // as they were left, folded ones too: the first page shown (the default folder's)
                // unfolded its folder before this came back
                w.expanded = saved.expanded.into_iter().collect();
                w.folded_tops = saved.folded_tops.into_iter().collect();
                w.folded = saved.folded;
                w.sidebar_open = saved.sidebar_open;
                // the tabs and panes as they were left (tabs.rs; in the settings kept above): they hold the pages in front
                if w.restore_tabs(window, cx) { cx.notify(); return }
                let has = |id: &str| w.entries.iter().any(|e| e.id == id);
                let over = matches!(saved.view.as_str(), "settings" | "trash");
                // Settings and the trash open over the page 返回 goes back to.
                match (if over { saved.from.as_str() } else { saved.view.as_str() }, saved.current, saved.folder) {
                    ("doc", Some(id), _) if has(&id) && w.current.as_deref() != Some(&id) => { w.try_open(&id, window, cx); }
                    ("folder", _, Some(id)) if has(&id) && w.folder_current.as_deref() != Some(&id) => { w.open_folder(&id, window, cx); }
                    _ => {}
                }
                match saved.view.as_str() {
                    "settings" => w.open_settings(PAGES.iter().copied().find(|p| format!("{p:?}") == saved.page).unwrap_or_default(), cx),
                    "trash" => w.show_view(View::Trash, cx),
                    _ => {}
                }
                cx.notify();
            });
        }
        if open_sync {
            let _ = handle.update(cx, |w, _, cx| {
                if w.view != View::Settings || w.settings_page != Page::Sync { w.open_settings(Page::Sync, cx); }
            });
        }
        return
    }
    let Ok(now) = handle.read(cx).map(Window::of) else { return };
    let j = serde_json::to_string(&now).unwrap_or_default();
    let h = hash(&j);
    if h != SAVED.with(|c| c.get().1) && s.set_item(WINDOW, &j).is_ok() { SAVED.with(|c| c.set((c.get().0, h))); }
}
