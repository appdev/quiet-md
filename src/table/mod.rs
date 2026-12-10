//! 数据库 (多维表格) view, after 飞书's: tabs for the file's tables and the
//! table's views, a toolbar (字段配置 / 筛选 / 分组 / 排序 / 行高 / 填色), and
//! the view itself (`grid`, one 表格 per file), with 记录详情 beside it.
//! The engine is `fdl_core::table` (re-exported here); this module is the
//! GPUI side.
//!
//! `BaseState` is one open file: its `Doc` (data + undo), shared by every
//! view showing that file (a block in a page, the same table full-pane) and
//! saved a moment after each change. `TableView` is one view onto it, drawn
//! in a page's block or over the whole note pane (`full`), as the editor asks.
//!
//! Every change goes `TableView::edit` → `Doc` (ops, one undo step) →
//! `BaseState` notifies its views and schedules the file write.

pub mod style;

mod cell;
mod editors;
mod fields;
mod grid;
mod keys;
mod menus;
mod notes;
mod pages_ask;
mod panels;
mod record;
pub mod still;

pub use fdl_core::table::*;

/// A new file's one blank table, it and its columns named in the interface language.
pub fn blank_base() -> Base { Base::blank_named(field::now(), crate::settings::text("未命名数据库"), crate::settings::text("文本")) }
pub use fdl_core::table::View;
/// 记录详情's open notes, one document with the windows showing them as pages (#488).
pub(crate) use notes::editors as note_editors;

use crate::input::{TextField, TextFieldEvent};
use gpui::prelude::FluentBuilder;
use gpui::*;
#[cfg(all(target_family = "wasm", feature = "web-library"))]
use fdl_core::vfs::PathExt;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use style::*;

/// The open files, by path: views of one file share its state.
#[derive(Default)]
struct Hub(HashMap<PathBuf, WeakEntity<BaseState>>);
impl Global for Hub {}

pub struct BaseState {
    pub doc: Doc,
    pub path: PathBuf,
    /// The file could not be read (or written): shown in place of the table.
    pub error: Option<SharedString>,
    /// The file as we last read or wrote it (`sqlite::stamp`).
    stamp: Option<u64>,
    save: Option<Task<()>>,
    /// A 版本历史 snapshot: shown, never written (an edit changes a copy and is gone).
    pub read_only: bool,
    /// 文件夹表: the rows are the pages of a folder (`path`), not a file's (`folder.rs`).
    pub folder: Option<FolderSource>,
}

/// A folder table's source: where each row and column came from, what was asked of the library.
pub struct FolderSource {
    pub map: folder::Folder,
    /// The table's name (the folder's).
    name: String,
    /// Changes already handed to the library (`FolderEvent::Ops`), not to be asked again: new rows by
    /// record, renames and trashings by what they say.
    asked: HashSet<String>,
    /// The views as last handed out (`FolderEvent::Views`).
    views: String,
    /// What was read of each page, for the next look to read only what changed.
    cache: folder::Cache,
    /// Being read (in the background): pages read so far, of how many.
    loading: Option<(std::sync::Arc<std::sync::atomic::AtomicUsize>, usize)>,
    /// The library the pages are in: their properties are written through it (版本历史, an open editor).
    store: Option<crate::shared_store::SharedStore>,
}

/// What a folder table asks of the app around it.
pub enum FolderEvent {
    /// Pages to make, rename or put in the trash: the library's own doing, so they keep ids and history.
    Ops(Vec<folder::Change>),
    /// The views changed: kept with the folder's view settings.
    Views(String),
}
impl EventEmitter<FolderEvent> for BaseState {}

impl BaseState {
    /// The state of the file at `path`, read now if no view has it open.
    pub fn open(path: &Path, cx: &mut App) -> Entity<BaseState> {
        if let Some(s) = cx.default_global::<Hub>().0.get(path).and_then(|w| w.upgrade()) { return s; }
        let path = path.to_path_buf();
        let s = cx.new(|cx| {
            // a version kept under .quiet/history is history: look, don't touch
            let read_only = path.components().any(|c| c.as_os_str() == ".quiet") && path.components().any(|c| c.as_os_str() == "history");
            let mut s = BaseState { doc: Doc::default(), path: path.clone(), error: None, stamp: None, save: None, read_only, folder: None };
            s.read();
            cx.on_release(|s: &mut BaseState, _| s.write()).detach();
            s
        });
        let hub = cx.default_global::<Hub>();
        hub.0.retain(|_, w| w.upgrade().is_some());
        hub.0.insert(path, s.downgrade());
        s
    }

    /// Capture an embedded table without running the editor's save-on-open path.
    pub(crate) fn picture_snapshot(path: &Path, cx: &mut App) -> Entity<BaseState> {
        let live = cx.default_global::<Hub>().0.get(path).and_then(WeakEntity::upgrade);
        cx.new(|cx| {
            let mut snapshot = Self { doc: Doc::default(), path: path.into(), error: None, stamp: None, save: None, read_only: true, folder: None };
            if let Some(live) = live {
                let live = live.read(cx);
                snapshot.doc = live.doc.clone();
                snapshot.error = live.error.clone();
            } else {
                snapshot.read();
            }
            snapshot
        })
    }

    /// The 文件夹表 of folder `dir` (named `name`, its views as `views` kept them), read now if no view has it open.
    pub fn open_folder(dir: &Path, name: &str, views: Option<String>, cx: &mut App) -> Entity<BaseState> {
        if let Some(s) = cx.default_global::<Hub>().0.get(dir).and_then(|w| w.upgrade()) { return s; }
        let dir = dir.to_path_buf();
        let store = cx.try_global::<crate::shared_store::SharedStore>().cloned();
        let s = cx.new(|cx| {
            let src = FolderSource { map: Default::default(), name: name.to_string(), asked: HashSet::new(), views: views.unwrap_or_default(), cache: Default::default(), loading: None, store };
            let mut s = BaseState { doc: Doc::default(), path: dir.clone(), error: None, stamp: None, save: None, read_only: false, folder: Some(src) };
            s.read_folder(cx);
            cx.on_release(|s: &mut BaseState, _| s.write()).detach();
            s
        });
        let hub = cx.default_global::<Hub>();
        hub.0.retain(|_, w| w.upgrade().is_some());
        hub.0.insert(dir, s.downgrade());
        s
    }

    /// The folder's pages as they are on disk: their names, sizes and times (a 文件夹表's `stamp`).
    fn folder_stamp(dir: &Path) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        for n in folder::page_files(dir) { n.hash(&mut h); folder::file_stamp(&dir.join(&n)).hash(&mut h); }
        Some(h.finish())
    }

    /// Read the folder's pages in the background (a folder of thousands takes a while), showing
    /// how far along it is; the table comes when they are all in.
    fn read_folder(&mut self, cx: &mut Context<Self>) {
        let Some(src) = self.folder.as_mut() else { return };
        if src.loading.is_some() { return }
        let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        src.loading = Some((done.clone(), folder::page_files(&self.path).len()));
        let (dir, name, views, mut cache) = (self.path.clone(), src.name.clone(), src.views.clone(), std::mem::take(&mut src.cache));
        cx.spawn(async move |this, cx| {
            let read = cx.background_spawn(async move {
                let r = folder::load_with(&dir, &name, (!views.is_empty()).then_some(views.as_str()), &mut cache, &done);
                (r, cache)
            });
            // the count goes up while the pages come in
            let tick = cx.spawn({ let this = this.clone(); async move |cx| loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() { break }
            }});
            let (r, cache) = read.await;
            drop(tick);
            let _ = this.update(cx, |s, cx| { s.took(r, cache); cx.notify(); });
        }).detach();
    }

    /// The folder as read (`read_folder`, `follow_folder`).
    fn took(&mut self, r: std::io::Result<(Base, folder::Folder)>, cache: folder::Cache) {
        let Some(src) = self.folder.as_mut() else { return };
        (src.loading, src.cache) = (None, cache);
        match r {
            Ok((base, map)) => { self.doc.replace(base); self.doc.dirty = Dirty::default(); src.map = map; src.asked.clear(); self.error = None; self.stamp = Self::folder_stamp(&self.path); }
            Err(e) => self.error = Some(format!("{}：{e}", crate::settings::label("无法读取文件夹")).into()),
        }
    }

    /// What shows in place of the table: why it can't be read, or how far reading it is.
    pub fn notice(&self) -> Option<SharedString> {
        if let Some((done, of)) = self.folder.as_ref().and_then(|s| s.loading.as_ref()) {
            let n = done.load(std::sync::atomic::Ordering::Relaxed).min(*of);
            return Some(crate::localized_format!("正在读取文档 {}/{}…", "Reading documents {}/{}…", n, of).into());
        }
        self.error.clone()
    }

    /// The folder's files changed (the watch said so, `follow_folders`): read again what changed,
    /// unless changes of ours are still to be written.
    pub fn follow_folder(&mut self, cx: &mut Context<Self>) {
        let Some(src) = self.folder.as_mut() else { return };
        if src.loading.is_some() || !self.doc.dirty.is_clean() { return }
        let now = Self::folder_stamp(&self.path);
        if now == self.stamp { return }
        let mut cache = std::mem::take(&mut src.cache);
        let views = folder::views_json(&self.doc.base, src.map.table);
        src.views = views.clone();
        let r = folder::load_with(&self.path, &src.name, Some(&views), &mut cache, &Default::default());
        self.took(r, cache);
        cx.notify();
    }

    /// A page the library made for a new row (`folder::Change::Create`), as file `file` in the folder.
    pub fn folder_created(&mut self, rec: RecId, file: &str, title: &str, cx: &mut Context<Self>) {
        let Some(src) = self.folder.as_mut() else { return };
        src.map.rows.insert(rec, folder::Row { file: file.to_string(), title: title.trim().to_string(), props: HashMap::new() });
        // what was typed into the row since is written into the page next
        let t = src.map.table;
        self.doc.dirty.row(t, rec);
        self.stamp = Self::folder_stamp(&self.path);
        self.edit(cx, |_| {});
    }

    /// A deleted row put back by undo, its page back from the 回收站 as file `file`.
    pub fn folder_restored(&mut self, rec: RecId, file: &str, title: &str) {
        let Some(src) = self.folder.as_mut() else { return };
        src.map.adopt(&self.doc.base, rec, file, title);
        // asked about it before (made, put in the 回收站): it may be asked again
        let tag = format!("rec: {rec},");
        src.asked.retain(|k| *k != format!("+{rec}") && !k.contains(&tag));
        self.stamp = Self::folder_stamp(&self.path);
    }

    /// A row's page renamed by the library: from file `from` to `to`.
    pub fn folder_renamed(&mut self, from: &str, to: &str, title: &str) {
        let Some(src) = self.folder.as_mut() else { return };
        for r in src.map.rows.values_mut().filter(|r| r.file == from) { r.file = to.to_string(); r.title = title.trim().to_string(); }
        self.stamp = Self::folder_stamp(&self.path);
    }

    /// The library is done with what it was asked (or the folder moved on): look at the folder's files as they are now.
    pub fn folder_settled(&mut self) { self.stamp = Self::folder_stamp(&self.path); }

    /// The page a row is (a 文件夹表's), to open.
    pub fn folder_page(&self, rec: RecId) -> Option<PathBuf> {
        let src = self.folder.as_ref()?;
        src.map.rows.get(&rec).map(|r| self.path.join(&r.file))
    }

    #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
    fn read(&mut self) {
        match sqlite::load_marked(&self.path) {
            // what the file lacks (sort keys of a format 1 file, rows added elsewhere) is written now
            Ok((base, dirty)) => { self.doc.replace(base); self.doc.dirty = dirty; self.error = None; self.stamp = sqlite::stamp(&self.path); self.write(); }
            Err(e) => self.error = Some(format!("{}：{e}", crate::settings::label("无法读取数据库")).into()),
        }
    }
    #[cfg(all(target_family = "wasm", not(feature = "web-library")))]
    fn read(&mut self) { self.doc.replace(sample::demo(field::now())); }

    /// Write what changed, now.
    #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
    pub fn write(&mut self) {
        self.save = None;
        if self.read_only || self.doc.dirty.is_clean() || self.path.as_os_str().is_empty() { self.doc.dirty = Dirty::default(); return; }
        if let Some(src) = self.folder.as_mut() {
            // each page's properties, line by line; what only the library can do went out as it was asked
            for c in folder::plan(&src.map, &self.doc.base, &self.doc.dirty) {
                if let folder::Change::Props { file, renames, sets } = c && let Err(e) = write_props(src.store.as_ref(), &file, &renames, &sets) { log::error!("属性写入失败 {}: {e:#}", file.display()); }
            }
            src.map.settle(&self.doc.base, &[], &[]);
            self.doc.dirty = Dirty::default();
            self.stamp = Self::folder_stamp(&self.path);
            return;
        }
        // never write a new file where one was: it moved or was deleted under us
        #[cfg(target_family = "wasm")]
        let exists = self.path.fs_exists();
        #[cfg(not(target_family = "wasm"))]
        let exists = self.path.exists();
        if !exists { log::error!("数据库文件不在原处，未写入 {}", self.path.display()); return; }
        match sqlite::save(&self.path, &self.doc.base, &self.doc.dirty) {
            Ok(()) => { self.doc.dirty = Dirty::default(); self.stamp = sqlite::stamp(&self.path); }
            Err(e) => log::error!("数据库保存失败 {}: {e}", self.path.display()),
        }
    }
    #[cfg(all(target_family = "wasm", not(feature = "web-library")))]
    pub fn write(&mut self) { self.save = None; self.doc.dirty = Dirty::default(); }

    /// Change the base; views redraw and the file is written shortly after.
    pub fn edit<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Doc) -> R) -> R {
        if self.read_only { let mut scratch = self.doc.clone(); return f(&mut scratch); }
        let r = f(&mut self.doc);
        if let Some(src) = self.folder.as_mut() {
            // new, renamed and deleted rows go to the library now (a page appears as its row does)
            let ops: Vec<folder::Change> = folder::plan(&src.map, &self.doc.base, &self.doc.dirty).into_iter().filter(|c| {
                let key = match c { folder::Change::Props { .. } => return false, folder::Change::Create { rec, .. } => format!("+{rec}"), c => format!("{c:?}") };
                src.asked.insert(key)
            }).collect();
            if !ops.is_empty() { cx.emit(FolderEvent::Ops(ops)); }
            let views = folder::views_json(&self.doc.base, src.map.table);
            if views != src.views { src.views = views.clone(); cx.emit(FolderEvent::Views(views)); }
        }
        if !self.doc.dirty.is_clean() && self.save.is_none() {
            self.save = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                let _ = this.update(cx, |s, _| s.write());
            }));
        }
        cx.notify();
        r
    }

    /// Another program (or another copy of the app) wrote the file: read it
    /// again, unless we hold changes of our own.
    #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        // a folder follows the library's watch (`follow_folders`), not this look every couple of seconds
        if self.path.as_os_str().is_empty() || !self.doc.dirty.is_clean() || self.folder.is_some() { return; }
        let now = sqlite::stamp(&self.path);
        if now.is_some() && now != self.stamp { self.read(); cx.notify(); }
    }
    #[cfg(all(target_family = "wasm", not(feature = "web-library")))]
    pub fn refresh(&mut self, _cx: &mut Context<Self>) {}

    /// The file moved (its page was renamed): later writes follow it.
    pub fn moved(&mut self, to: &Path, cx: &mut App) {
        // a version being looked at is not the file, wherever the file goes
        if self.path == to || self.read_only { return; }
        let hub = cx.default_global::<Hub>();
        if let Some(w) = hub.0.remove(&self.path) { hub.0.insert(to.to_path_buf(), w); }
        self.path = to.to_path_buf();
    }
}

/// A page's properties changed as `folder::Change::Props` says: through the library when the page
/// is one of its documents (the text before stays in 版本历史, an open editor takes the change in),
/// else in the file itself.
fn write_props(store: Option<&crate::shared_store::SharedStore>, file: &Path, renames: &[(String, String)], sets: &[(String, Option<fdl_core::props::Value>)]) -> anyhow::Result<()> {
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let id = store.and_then(|st| {
        let key = st.folder_of_path(file)?;
        let rel = file.strip_prefix(st.top_path(&key)?).ok()?.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        st.listed(|tops| tops.iter().filter(|r| r.0 == key).flat_map(|r| &r.1).find(|e| e.meta.rel == rel && e.meta.folder.is_none()).map(|e| e.id.clone()))
    });
    match (store, id) {
        (Some(st), Some(id)) => { st.with(Some(&id), |s| s.rewrite_text(&id, |t| folder::edit_page(&name, t, renames, sets).ok().flatten()))?; }
        _ => { folder::apply(file, renames, sets)?; }
    }
    Ok(())
}

/// The library's watch saw files change (`paths`; None: it can't say which): the 文件夹表 open on a
/// folder they are in read their pages again. The paths they took are taken out of `paths`.
pub fn follow_folders(cx: &mut App, paths: &mut Option<Vec<PathBuf>>) {
    let open: Vec<Entity<BaseState>> = cx.default_global::<Hub>().0.values().filter_map(|w| w.upgrade()).collect();
    for s in open {
        let Some(dir) = s.read(cx).folder.as_ref().map(|_| s.read(cx).path.clone()) else { continue };
        // the watch writes paths as the system resolves them (/private/var for /var)
        let real = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        // a page in it, or the folder itself (the system may say only which folder)
        let ours = |p: &PathBuf| *p == dir || *p == real || p.parent().is_some_and(|d| d == dir || d == real);
        let hit = match paths.as_mut() { None => true, Some(v) => { let n = v.len(); v.retain(|p| !ours(p)); v.len() != n } };
        if hit { s.update(cx, |s, cx| s.follow_folder(cx)); }
    }
}

/// The file at `path` was replaced (a version restored): an open view reads it again.
pub fn reload(path: &Path, cx: &mut App) {
    if let Some(s) = cx.default_global::<Hub>().0.get(path).and_then(|w| w.upgrade()) { s.update(cx, |s, cx| s.refresh(cx)); }
}

/// Write every open file's pending changes (the app is closing or saving all).
pub fn flush_all(cx: &mut App) -> bool {
    let open: Vec<Entity<BaseState>> = cx.default_global::<Hub>().0.values().filter_map(|w| w.upgrade()).collect();
    let mut saved = true;
    for s in open { saved &= s.update(cx, |s, _| { s.write(); s.doc.dirty.is_clean() }); }
    saved
}

pub enum TableEvent {
    /// Leave the full-pane view (back to the page, or out of the file).
    Close,
    /// Open this view over the whole pane.
    Expand,
    /// The table or view shown changed: the block remembers which.
    Shown,
    /// 笔记: open this note over the whole pane (整页打开).
    OpenNote(String),
    /// 文件夹表: open this page (a row's).
    OpenPage(PathBuf),
    /// 笔记: a note was made, trashed or restored; the library's lists are stale.
    LibraryChanged,
    /// 笔记: the note in the record panel was saved.
    NoteSaved(Box<NoteSaved>),
    /// A short note for the page around it to show (a link that does not open).
    Toast(&'static str),
}

/// A note as its save left it, for the rows that list it.
#[derive(Clone)]
pub struct NoteSaved {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
    pub body: std::sync::Arc<str>,
    pub meta: crate::store::Meta,
}

/// A cell: record and field.
pub type CellId = (RecId, FieldId);

/// The selected range: from the cell first picked to the one last reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sel {
    pub anchor: CellId,
    pub head: CellId,
}

pub(crate) enum Drag {
    /// A column's right edge: pointer x and width at the start, the width now.
    ColWidth { field: FieldId, x0: f32, w0: f32, w: f32 },
    /// Extending the selection.
    Select,
    /// A picked header pressed, then (past a few pixels) dragged: `to` is the gap
    /// it would drop into, as a column index. Released unmoved, it was a click: on the one picked
    /// header (`rename`), its name is edited.
    ColMove { field: FieldId, x0: f32, x: f32, off: f32, to: Option<usize>, rename: bool },
    /// Pressed on a header not picked, then dragged along the headers: the columns from `from` to the one under the pointer are picked.
    ColSelect { from: FieldId },
    /// Row handles dragged (as a folder's rows in the sidebar): the rows ride the pointer, `off` above it
    /// in the list's own coordinates; a gap at place `to` of the rows left holds where they will land,
    /// the others closing up round it as it moves.
    RowMove { ids: Vec<RecId>, to: usize, y0: f32, y: f32, off: f32, moved: bool },
    /// A scroll thumb dragged: `across` the bottom one; the pointer and the scroll where it was pressed, scroll per point.
    Thumb { across: bool, p0: f32, s0: f32, per: f32 },
}

/// What floats over the view. One at a time, with at most one `Dropdown` on top of it.
pub(crate) enum Popup {
    FieldMenu(FieldId),
    FieldForm(fields::FieldForm),
    CellMenu(RecId),
    Select { rec: RecId, field: FieldId, editing: Option<OptId> },
    Date { rec: RecId, field: FieldId, year: i64, month: u32 },
    Links { rec: RecId, field: FieldId },
    Files { rec: RecId, field: FieldId },
    /// 指向已有笔记: the library's documents, searched; `new`: an empty cell opened, 新建笔记 first.
    NotePick { rec: RecId, field: FieldId, new: bool },
    Panel(panels::Panel),
    /// The 「…」 menu: export, copy as Markdown.
    More,
}

/// A plain list of choices on top of a popup (a form's select boxes).
pub(crate) struct Dropdown {
    pub pos: Point<Pixels>,
    pub corner: Anchor,
    pub width: f32,
    pub items: Vec<DropItem>,
    pub pick: Rc<dyn Fn(&mut TableView, usize, &mut Window, &mut Context<TableView>)>,
}

pub(crate) struct DropItem {
    pub label: SharedString,
    pub glyph: Option<&'static str>,
    pub on: bool,
    /// A coloured tag instead of plain text (select options).
    pub tag: Option<u8>,
}

impl DropItem {
    pub fn new(label: impl Into<SharedString>) -> Self { DropItem { label: label.into(), glyph: None, on: false, tag: None } }
    pub fn on(mut self, on: bool) -> Self { self.on = on; self }
    pub fn glyph(mut self, g: &'static str) -> Self { self.glyph = Some(g); self }
    pub fn tag(mut self, slot: u8) -> Self { self.tag = Some(slot); self }
}

/// Renaming in place: a view tab, a table tab.
pub(crate) enum Rename { Table(TableId), Field(FieldId) }

/// `TableView::slide`: the springs, and the last frame's time for their step.
#[derive(Default)]
pub(crate) struct SlideFx { pub rows: HashMap<RecId, crate::sidebar_drag::Spring<1>>, pub cols: HashMap<FieldId, crate::sidebar_drag::Spring<1>>, pub gap: Option<crate::sidebar_drag::Spring<1>>, pub last: Option<web_time::Instant> }

pub struct TableView {
    pub state: Entity<BaseState>,
    pub(crate) focus: FocusHandle,
    pub table: TableId,
    pub view: ViewId,
    /// Over the whole note pane (not a block in a page).
    pub full: bool,
    /// A table file's own view: there is no page to go back to.
    pub standalone: bool,
    /// The block's height in a page.
    pub height: f32,
    /// The view's rows, computed against `Doc::rev`.
    pub(crate) result: Rc<query::ViewResult>,
    /// Top of each row of `result.rows`, and the total height.
    pub(crate) tops: Rc<Vec<f32>>,
    /// Each shown record's place in `result.records`, and that place's row in `result.rows` (`usize::MAX`: folded away).
    pub(crate) order: Rc<HashMap<RecId, usize>>,
    pub(crate) row_of: Rc<Vec<usize>>,
    result_key: (u64, TableId, ViewId, i64, u64),
    pub(crate) sel: Option<Sel>,
    pub(crate) rows_sel: HashSet<RecId>,
    /// Selected columns (header clicks; ⇧ extends, ⌘ adds or takes away), in the order picked.
    pub(crate) col_sel: Vec<FieldId>,
    pub(crate) editing: Option<CellId>,
    pub(crate) input: Entity<TextField>,
    /// A second field for popups: option search, renames.
    pub(crate) aux: Entity<TextField>,
    pub(crate) scroll: Point<f32>,
    /// The grid body's bounds in the window, as last painted.
    pub(crate) body: Rc<Cell<Bounds<Pixels>>>,
    /// The scroll lanes the grid keeps clear of cells (right, bottom): `design::scroll::room_for(0)`
    /// along a side whose way the rows or columns overflow, as last laid out.
    pub(crate) lanes: Cell<(f32, f32)>,
    pub(crate) drag: Option<Drag>,
    pub(crate) popup: Option<(Point<Pixels>, Popup)>,
    pub(crate) dropdown: Option<Dropdown>,
    pub(crate) rename: Option<Rename>,
    /// 记录详情.
    pub(crate) expanded: Option<RecId>,
    pub(crate) record: record::RecordUi,
    /// 笔记 cells: the library's documents they point at, the note open in the record panel.
    pub(crate) notes: notes::NotesUi,
    /// 表内搜索: the text, its matches, the current one.
    pub(crate) find: Option<Find>,
    pub(crate) find_input: Entity<TextField>,
    /// The column whose right edge is under the pointer (its width can be dragged there).
    pub(crate) grip_hover: Option<FieldId>,
    /// Rows on their way to their places (dragged rows' neighbours making room, the dropped ones going
    /// in), each a spring on its top in the list's coordinates, as the sidebar's rows; and the gap's.
    pub(crate) slide: std::cell::RefCell<SlideFx>,
    /// 适应内容: each cell's lines as last measured, by its text and its column's width (`grid::fit_heights`).
    pub(crate) fit_lines: HashMap<CellId, (u64, u32, u8)>,
    /// The buttons a menu hangs from, as last laid out (`anchor`), and the open popup's corner at its
    /// point when it hangs from one (`hang_popup`); a popup opened at the pointer has none.
    pub(crate) anchors: Rc<std::cell::RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    pub(crate) popup_corner: Option<Anchor>,
    /// The button the open popup hangs from (`hang_popup`), so pressing it again shuts it.
    pub(crate) popup_from: Option<String>,
    /// The grid's scroll thumbs, down and across (`design::scroll::Thumb`).
    pub(crate) bar_thumbs: [Rc<crate::design::scroll::Thumb>; 2],
    /// 文件夹表: a change to a column that rewrites pages, asked about (`pages_ask`).
    pub(crate) pages_ask: Option<pages_ask::PagesAsk>,
    _refresh: Task<()>,
    _subs: Vec<Subscription>,
}

pub(crate) struct Find {
    pub hits: Vec<CellId>,
    pub at: usize,
}

impl EventEmitter<TableEvent> for TableView {}

impl Focusable for TableView {
    fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() }
}

impl TableView {
    pub fn new(state: Entity<BaseState>, shown: &TableRef, full: bool, standalone: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |hint: &str, cx: &mut Context<Self>| cx.new(|cx| { let mut t = TextField::new(crate::settings::label(hint), cx); t.size = text_sm(); t });
        let input = field("", cx);
        input.update(cx, |t, _| t.tab_events = true);
        let aux = field("", cx);
        let find_input = field("查找", cx);
        let mut subs = vec![
            cx.observe(&state, |v, s, cx| {
                // a 文件夹表 read in the background: its table and view once they are in
                let base = &s.read(cx).doc.base;
                if base.table(v.table).is_none() && let Some(t) = base.tables.first() { v.table = t.id; v.view = t.views.first().map_or(0, |x| x.id); }
                cx.notify()
            }),
            cx.subscribe_in(&input, window, |v, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => { v.commit_edit(true, window, cx); v.step(1, 0, false, window, cx); }
                TextFieldEvent::Tab => { v.commit_edit(true, window, cx); v.step(0, 1, false, window, cx); }
                TextFieldEvent::ShiftTab => { v.commit_edit(true, window, cx); v.step(0, -1, false, window, cx); }
                TextFieldEvent::Cancel => v.commit_edit(false, window, cx),
                _ => {}
            }),
            cx.subscribe_in(&aux, window, |v, _, ev: &TextFieldEvent, window, cx| v.aux_event(*ev, window, cx)),
            cx.subscribe_in(&find_input, window, |v, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Changed => v.run_find(cx),
                TextFieldEvent::Submit | TextFieldEvent::Down => v.find_step(1, cx),
                TextFieldEvent::ShiftSubmit | TextFieldEvent::Up => v.find_step(-1, cx),
                TextFieldEvent::Cancel => v.close_find(window, cx),
                _ => {}
            }),
        ];
        subs.push(cx.on_focus_out(&input.focus_handle(cx), window, |v, _, window, cx| if v.editing.is_some() { v.commit_edit(true, window, cx); }));
        // a click away from the rename box keeps the name, as Finder does
        subs.push(cx.on_focus_out(&aux.focus_handle(cx), window, |v, _, _, cx| v.finish_rename(true, cx)));
        // another program may write the file: look again every couple of seconds while shown
        let refresh = cx.spawn(async move |this, cx| loop {
            // (笔记 cells know their notes from the first frame on)
            if this.update(cx, |v, cx| if v.notes.unseen() { notes::refresh(v, cx) }).is_err() { break; }
            cx.background_executor().timer(Duration::from_secs(2)).await;
            if this.update(cx, |v, cx| { v.state.update(cx, |s, cx| s.refresh(cx)); notes::refresh(v, cx); }).is_err() { break; }
        });
        let (table, view) = {
            let base = &state.read(cx).doc.base;
            fdl_core::table::shown(base, shown).map(|(t, v)| (t.id, v.id)).unwrap_or((0, 0))
        };
        TableView {
            state, focus: cx.focus_handle(), table, view, full, standalone, height: shown.height,
            result: Default::default(), tops: Default::default(), order: Default::default(), row_of: Default::default(), result_key: (u64::MAX, 0, 0, 0, 0),
            sel: None, rows_sel: HashSet::new(), col_sel: vec![], editing: None, input, aux, scroll: point(0., 0.),
            body: Rc::new(Cell::new(Bounds::default())), lanes: Cell::new((0., 0.)), drag: None, popup: None, dropdown: None, rename: None,
            expanded: None, record: Default::default(), notes: Default::default(), find: None, find_input,
            grip_hover: None, slide: Default::default(), fit_lines: HashMap::new(), anchors: Default::default(), popup_corner: None, popup_from: None, bar_thumbs: Default::default(), pages_ask: None, _refresh: refresh, _subs: subs,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) { window.focus(&self.focus, cx); }


    /// The names of the table and view shown (what the block saves).
    pub fn shown(&self, cx: &App) -> (Option<String>, Option<String>) {
        let base = &self.state.read(cx).doc.base;
        let t = base.table(self.table);
        (t.map(|t| t.name.clone()), t.and_then(|t| t.view(self.view)).map(|v| v.name.clone()))
    }

    /// Run an edit on the document (one undo step per `Doc` call inside `f`).
    pub(crate) fn edit<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Doc) -> R) -> R {
        self.state.update(cx, |s, cx| s.edit(cx, f))
    }

    /// Change the shown view's settings.
    pub(crate) fn edit_view(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut View)) {
        let (t, v) = (self.table, self.view);
        self.edit(cx, |d| d.edit_view(t, v, f));
    }

    /// The table and view shown still exist (a table deleted elsewhere, a
    /// file read again): fall back to the first, and bring the cached rows
    /// up to date.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let state = self.state.clone();
        let st = state.read(cx);
        let base = &st.doc.base;
        let before = (self.table, self.view);
        if base.table(self.table).is_none() { self.table = base.tables.first().map_or(0, |t| t.id); }
        let Some(t) = base.table(self.table) else { return };
        if t.view(self.view).is_none() { self.view = t.views.first().map_or(0, |v| v.id); }
        let Some(v) = t.view(self.view) else { return };
        let today = field::today();
        // 适应内容: the rows are laid out again when a column's width changes too (as saved: not while dragged)
        let fit = v.opts.row_height == RowHeight::Fit;
        let widths = if fit { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); for f in t.visible_fields(v) { f.id.hash(&mut h); t.width(v, f.id).to_bits().hash(&mut h); } h.finish() | 1 } else { 0 };
        let key = (st.doc.rev, self.table, self.view, today, widths);
        if key != self.result_key {
            let result = query::run(base, t, v);
            let mut tops = Vec::with_capacity(result.rows.len() + 1);
            let (mut y, h) = (0., row_px(v.opts.row_height));
            let fitted = fit.then(|| grid::fit_heights(&mut self.fit_lines, base, t, v, &result, cx));
            for (ri, r) in result.rows.iter().enumerate() {
                tops.push(y);
                y += match r { query::Row::Group(_) => group_h(), query::Row::Record(_) => fitted.as_ref().map_or(h, |f| f[ri]) };
            }
            tops.push(y);
            let order: HashMap<RecId, usize> = result.records.iter().enumerate().map(|(p, i)| (t.records[*i].id, p)).collect();
            let mut row_of = vec![usize::MAX; result.records.len()];
            for (ri, r) in result.rows.iter().enumerate() { if let query::Row::Record(i) = r && let Some(p) = order.get(&t.records[*i].id) { row_of[*p] = ri; } }
            self.order = Rc::new(order);
            self.row_of = Rc::new(row_of);
            self.result = Rc::new(result);
            self.tops = Rc::new(tops);
            self.result_key = key;
            // what is selected may be gone
            let alive = |c: &CellId| t.record(c.0).is_some() && t.field(c.1).is_some();
            if self.sel.is_some_and(|s| !alive(&s.anchor) || !alive(&s.head)) { self.sel = None; }
            self.rows_sel.retain(|r| t.record(*r).is_some());
            self.col_sel.retain(|f| t.field(*f).is_some());
            if self.expanded.is_some_and(|r| t.record(r).is_none()) { self.expanded = None; }
        }
        if before != (self.table, self.view) { cx.emit(TableEvent::Shown); }
    }

    /// `sync` outside a frame (after an edit whose result is needed at once).
    pub(crate) fn sync_now(&mut self, cx: &mut Context<Self>) { self.sync(cx); }

    pub(crate) fn clear_selection(&mut self) {
        self.sel = None;
        self.rows_sel.clear();
        self.col_sel.clear();
        self.editing = None;
    }

    pub(crate) fn open_popup(&mut self, pos: Point<Pixels>, popup: Popup, cx: &mut Context<Self>) {
        self.dropdown = None;
        self.popup = Some((pos, popup));
        (self.popup_corner, self.popup_from) = (None, None);
        cx.notify();
    }

    /// A button's menu or panel, hung from the button as last laid out (`design::hang`), never the
    /// pointer; a button not laid out yet opens nothing. `open` opens it at the point given.
    /// A popup in the place of the one open, hanging the same way (a menu's row opening a form there).
    pub(crate) fn swap_popup(&mut self, pos: Point<Pixels>, popup: Popup, cx: &mut Context<Self>) {
        let corner = self.popup_corner;
        self.open_popup(pos, popup, cx);
        self.popup_corner = corner;
    }

    pub(crate) fn hang_popup(&mut self, key: &str, align: crate::design::Align, open: impl FnOnce(&mut Self, Point<Pixels>)) {
        let Some(b) = self.anchors.borrow().get(key).copied() else { return };
        let (pos, corner) = crate::design::hang(b, align, None);
        open(self, pos);
        self.popup_corner = Some(corner);
        if self.popup.is_some() { self.popup_from = Some(key.to_string()); }
    }

    /// The popup hung from the button `key` is open (read as the button draws: by the click, the
    /// press outside the popup has already shut it).
    pub(crate) fn popup_open_from(&self, key: &str) -> bool { self.popup.is_some() && self.popup_from.as_deref() == Some(key) }

    /// The open popup's room to the window's edge, for its `Popover::fit` (`design::room`).
    pub(crate) fn popup_room(&self) -> f32 {
        self.popup.as_ref().map_or(600., |(pos, _)| match self.popup_corner {
            Some(corner) => crate::design::room(*pos, corner),
            None => crate::design::window_room(),
        })
    }

    /// Records where the box it is laid over is, for a list it opens (`open_dropdown`).
    pub(crate) fn mark() -> (AnyElement, Rc<Cell<Bounds<Pixels>>>) {
        let b = Rc::new(Cell::new(Bounds::default()));
        let set = b.clone();
        (canvas(move |bounds, _, _| set.set(bounds), |_, _, _, _| {}).absolute().inset_0().into_any_element(), b)
    }

    /// Records where the button it is laid over is, for `hang_popup` (`key` its id).
    pub(crate) fn anchor(&self, key: impl Into<SharedString>) -> AnyElement {
        let (record, key) = (self.anchors.clone(), key.into());
        canvas(move |b, _, _| { record.borrow_mut().insert(key.clone(), b); }, |_, _, _, _| {}).absolute().inset_0().into_any_element()
    }

    pub(crate) fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        panels::closing(self, cx);
        if self.popup.take().is_some() || self.dropdown.take().is_some() {
            if !self.input.read(cx).is_focused(window) { window.focus(&self.focus, cx); }
            cx.notify();
        }
    }

    /// A list of choices hung from the box that opens it (`from`, as `mark` records it), as wide as
    /// the box or `width`, whichever is more (the shared `hang`: under it, or over it when there is no room).
    pub(crate) fn open_dropdown(&mut self, from: Bounds<Pixels>, width: f32, items: Vec<DropItem>, pick: impl Fn(&mut TableView, usize, &mut Window, &mut Context<TableView>) + 'static, cx: &mut Context<Self>) {
        let (pos, corner) = crate::design::hang(from, crate::design::Align::Start, None);
        self.dropdown = Some(Dropdown { pos, corner, width: width.max(f32::from(from.size.width)), items, pick: Rc::new(pick) });
        cx.notify();
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) { let before = notes::pointed(self, cx); self.edit(cx, |d| d.undo()); notes::after_history(self, before, cx); }
    pub(crate) fn redo(&mut self, cx: &mut Context<Self>) { let before = notes::pointed(self, cx); self.edit(cx, |d| d.redo()); notes::after_history(self, before, cx); }

    /// Keep a cell being edited and a name being typed, without a window at hand: the page is about
    /// to be left or saved, and the view may be dropped with no focus change to commit them.
    pub fn commit_pending(&mut self, cx: &mut Context<Self>) {
        notes::save(self, cx);
        if let Some(cell) = self.editing.take() {
            let text = self.input.read(cx).text.clone();
            let tid = self.table;
            self.edit(cx, |d| {
                let Some(f) = d.base.table(tid).and_then(|t| t.field(cell.1)) else { return };
                let v = field::parse(f, &text);
                d.set_cells(tid, vec![(cell.0, cell.1, v)]);
            });
        }
        self.finish_rename(true, cx);
    }

    /// Finish what is in progress and write the file (the page is closing).
    pub fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(true, window, cx);
        self.state.update(cx, |s, _| s.write());
    }

    // ---- 表内搜索 ----

    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() { self.find = Some(Find { hits: vec![], at: 0 }); }
        self.find_input.update(cx, |t, cx| t.select_all_text(cx));
        window.focus(&self.find_input.focus_handle(cx), cx);
        self.run_find(cx);
    }

    pub(crate) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn run_find(&mut self, cx: &mut Context<Self>) {
        if self.find.is_none() { return; }
        let needle = self.find_input.read(cx).text.clone();
        let hits: Vec<CellId> = {
            let base = &self.state.read(cx).doc.base;
            let Some(t) = base.table(self.table) else { return };
            let Some(v) = t.view(self.view) else { return };
            let fields: Vec<FieldId> = t.visible_fields(v).iter().map(|f| f.id).collect();
            if needle.is_empty() { vec![] } else { query::find(base, t, &self.result.records, &fields, &needle).into_iter().map(|(i, f)| (t.records[i].id, f)).collect() }
        };
        let at = self.find.as_ref().map_or(0, |f| f.at).min(hits.len().saturating_sub(1));
        self.find = Some(Find { hits, at });
        self.find_step(0, cx);
    }

    pub(crate) fn find_step(&mut self, by: i32, cx: &mut Context<Self>) {
        let Some(f) = self.find.as_mut() else { return };
        if !f.hits.is_empty() {
            f.at = (f.at as i32 + by).rem_euclid(f.hits.len() as i32) as usize;
            let c = f.hits[f.at];
            self.sel = Some(Sel { anchor: c, head: c });
            self.reveal(c, cx);
        }
        cx.notify();
    }

    fn aux_event(&mut self, ev: TextFieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.rename.is_some() {
            match ev {
                TextFieldEvent::Submit => { self.finish_rename(true, cx); window.focus(&self.focus, cx); }
                TextFieldEvent::Cancel => { self.finish_rename(false, cx); window.focus(&self.focus, cx); }
                _ => {}
            }
            cx.notify();
            return;
        }
        editors::aux_event(self, ev, window, cx);
    }

    /// End renaming: keep the name typed (unless it is blank) or drop it.
    pub(crate) fn finish_rename(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(r) = self.rename.take() else { return };
        let name = self.aux.read(cx).text.trim().to_string();
        if save && !name.is_empty() {
            match r {
                Rename::Table(t) => { self.edit(cx, |d| d.rename_table(t, &name)); }
                Rename::Field(f) => {
                    let tid = self.table;
                    let field = self.state.read(cx).doc.base.table(tid).and_then(|t| t.field(f)).cloned();
                    if let Some(mut field) = field.filter(|x| x.name != name) { field.name = name; self.edit_pages(crate::settings::tr("修改列名", "Rename column"), false, cx, move |d| { d.change_field(tid, field.clone()); }); }
                }
            }
            cx.emit(TableEvent::Shown);
        }
        cx.notify();
    }

    /// 「+」 in the header: a 文本 column at the end, picked, its name in its box to type over;
    /// scrolled into sight.
    pub(crate) fn add_text_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(true, window, cx);
        let tid = self.table;
        let Some(fid) = self.edit(cx, |d| d.add_field(tid, None, "", FieldType::Text, field::default_opts(FieldType::Text))) else { return };
        self.col_sel = vec![fid];
        self.sel = None;
        self.rows_sel.clear();
        self.scroll.x = f32::MAX;
        let state = self.state.clone();
        if let Some(t) = state.read(cx).doc.base.table(tid) && let Some(view) = t.view(self.view) {
            let cols = self.cols(t, view);
            self.clamp_scroll(&cols, row_px(view.opts.row_height));
        }
        self.begin_rename(Rename::Field(fid), window, cx);
    }

    pub(crate) fn begin_rename(&mut self, r: Rename, window: &mut Window, cx: &mut Context<Self>) {
        let name = {
            let base = &self.state.read(cx).doc.base;
            match r {
                Rename::Table(t) => base.table(t).map(|t| t.name.clone()),
                Rename::Field(f) => base.table(self.table).and_then(|t| t.field(f)).map(|f| f.name.clone()),
            }
        };
        let Some(name) = name else { return };
        self.popup = None;
        // the name at the size it shows in, all of it selected
        // a column's name at the header's own size (it is edited in place), a table's at 14
        let size = if matches!(r, Rename::Field(_)) { text_sm() } else { 14. };
        self.aux.update(cx, |t, cx| { t.size = size; t.font = matches!(r, Rename::Field(_)).then_some(crate::theme::DOC_UI_FONT); t.line_height = 20.; t.set_placeholder("", cx); t.set_text(&name, cx); t.select_all_text(cx); });
        window.focus(&self.aux.focus_handle(cx), cx);
        self.rename = Some(r);
        cx.notify();
    }
}

impl Render for TableView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(cx);
        let state = self.state.clone();
        let st = state.read(cx);
        let root = div().id("table-view").key_context("Table").track_focus(&self.focus).relative().w_full().when(self.full, |d| d.h_full()).flex().flex_col()
            .bg(Theme::bg_body()).font_family(crate::theme::DOC_UI_FONT).text_size(px(text_sm())).text_color(Theme::text())
            .on_key_down(cx.listener(keys::key_down))
            // a selected cell takes typed text (keys.rs, EntityInputHandler)
            .when(self.sel.is_some() && self.editing.is_none() && self.focus.is_focused(window), |d| {
                let (focus, entity) = (self.focus.clone(), cx.entity());
                d.child(canvas(|_, _, _| {}, move |bounds, _, window, cx| window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx)).absolute().size_0())
            })
            // a gesture in progress follows the pointer wherever it goes in the window
            .when(self.drag.is_some(), |d| {
                let (a, b) = (cx.weak_entity(), cx.weak_entity());
                d.child(canvas(|_, _, _| {}, move |_, _, window, _| {
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| if phase == DispatchPhase::Capture { let _ = a.update(cx, |v, cx| grid::mouse_move(v, ev, window, cx)); });
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| if phase == DispatchPhase::Capture { let _ = b.update(cx, |v, cx| grid::mouse_up(v, ev, window, cx)); });
                }).absolute().size_full())
            });
        if let Some(e) = st.notice() {
            return root.items_center().justify_center().child(div().text_color(Theme::text_caption()).child(e)).into_any_element();
        }
        let base = &st.doc.base;
        let (Some(t), Some(v)) = (base.table(self.table), base.table(self.table).and_then(|t| t.view(self.view))) else {
            return root.into_any_element();
        };
        // In a page the block is as tall as its rows (up to a cap): no scroll beyond what overflows the cap.
        // A row added (and revealed) while the block was still the old height left the rows scrolled up,
        // a blank under them, once the block grew.
        if !self.full {
            let rows = self.tops.last().copied().unwrap_or(0.) + add_row_h();
            self.scroll.y = self.scroll.y.min((rows - rows.min(INLINE_MAX_ROWS_H)).max(0.));
        }
        // one view, a 表格 (a file's old 看板 or other kinds show as one too)
        let main = grid::render(self, base, t, v, window, cx);
        let side = self.expanded.and_then(|r| t.record(r)).map(|r| record::render(self, base, t, v, r, window, cx));
        let body = div().flex_1().min_h_0().flex()
            .child(div().relative().flex_1().min_w_0().h_full().flex().flex_col().child(main).children(menus::find_bar(self, cx)).children(menus::selection_bar(self, t, cx)))
            .children(side)
            .children(notes::ask(self, window, cx))
            .children(pages_ask::render(self, window, cx));
        // In a page, as 飞书 docx embeds a base: one quiet header line (the table's
        // name; its tools only while the pointer is over the table), no frame
        // around the block, and as tall as its rows. Full pane: the whole chrome.
        let root = if self.full {
            // a sheet of its own under the page's header: squircle corners and a 0.5pt hairline
            // (as a folder page's cards), set in from the pane's edges by the header's own margin round
            // its buttons (8pt): below them on top, so the sheet starts at the header's foot
            const GAP: f32 = crate::design::PAGE_INSET;
            const RADIUS: f32 = SHEET_R;
            // A folder page's document cards' shadow (`design::shadow::sheet`), not cast down but all round
            let around: Vec<BoxShadow> = crate::design::shadow::sheet().into_iter().map(|mut s| { s.offset = point(px(0.), px(0.)); s }).collect();
            root.px(px(GAP)).pb(px(GAP)).child(div().relative().flex_1().min_h_0()
                .child(div().absolute().inset_0().rounded(px(RADIUS)).shadow(around))
                .child(crate::ui::squircle_surface(RADIUS, Theme::bg_body()).absolute().inset_0())
                .child(div().absolute().inset_0().rounded(px(RADIUS)).overflow_hidden().flex().flex_col().child(menus::bar(self, t, v, cx)).child(body))
                .child(crate::ui::squircle_outline(RADIUS, 0.5, crate::theme::Theme::line_sheet())))
        } else {
            let rows = self.tops.last().copied().unwrap_or(0.) + add_row_h();
            let h = INLINE_HEAD_H + header_h() + rows.min(INLINE_MAX_ROWS_H) + 2. + self.lanes.get().1;
            self.height = h;
            root.group("tb-block").h(px(h))
                .child(menus::inline_header(self, t, v, cx))
                .child(body)
        };
        root
            .children(menus::popup(self, base, t, v, window, cx))
            .children(menus::dropdown(self, cx))
            .into_any_element()
    }
}

