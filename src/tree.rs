//! 我的文档 as a page tree: parent links kept in the
//! index, the sidebar's expand state, 新建子页面, 移动到 and its dialog, and
//! the ancestor chain used by the header breadcrumbs.

use crate::app::Workspace;
use crate::settings::display_title;
use crate::editor::view::SubPage;
use crate::input::{TextField, TextFieldEvent};
use crate::store::Entry;
use crate::theme::{self, Theme};
use crate::design::{Button, Dialog, Field, FieldSize, Separator, scrim};
use crate::design::Pointer;
use crate::ui::{ROW_RADIUS, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::collections::{HashMap, HashSet};

/// Children of every page, keyed by parent (`None`: the top level, in list
/// order); siblings oldest first. A page whose parent is gone, or that sits
/// in a parent cycle, is shown at the top level.
pub(crate) struct Tree<'a> {
    roots: Vec<&'a Entry>,
    kids: HashMap<&'a str, Vec<&'a Entry>>,
    /// Folder → its 正文 (#357), shown as the folder's own row, not among its children.
    notes: HashMap<&'a str, &'a str>,
}

impl<'a> Tree<'a> {
    pub fn new(entries: &'a [Entry]) -> Self {
        Self::with_order(entries, None)
    }

    /// 我的文档 ordered by the page list's setting (`order`), or — when it is
    /// not given — by the arrangement the user dragged into place.
    pub fn with_order(entries: &'a [Entry], order: Option<crate::folder_page::Order>) -> Self {
        Self::with_overrides(entries, order, None)
    }

    /// `with_order`, with 文件夹级排序: what is under a folder that set its own sort —
    /// or under a folder inside one that did — sorts by that nearest folder's field and
    /// direction. The top level and folders following the global setting sort by
    /// `order` (and `None`: the hand order, under which overrides are not used).
    pub fn with_overrides(entries: &'a [Entry], order: Option<crate::folder_page::Order>, overrides: Option<&crate::folder_page::FolderSorts>) -> Self {
        // Only folders take children. Every step over all entries is one lookup in
        // this small table, not a set of every id: the tree is rebuilt each frame
        // the sidebar draws, and a vault of 15,000 notes made that 5 ms a frame.
        let mut fids: Vec<&str> = vec![];
        let mut folder: rustc_hash::FxHashMap<&str, usize> = Default::default();
        for e in entries.iter().filter(|e| e.meta.folder.is_some()) {
            folder.entry(e.id.as_str()).or_insert_with(|| { fids.push(e.id.as_str()); fids.len() - 1 });
        }
        let parent = |e: &'a Entry| e.meta.parent.as_deref().filter(|p| *p != e.id).and_then(|p| folder.get(p).copied());
        let notes: HashMap<&str, &str> = entries.iter().filter_map(|e| Some((e.id.as_str(), e.note.as_deref()?))).collect();
        let is_note: HashSet<&str> = notes.values().copied().collect();
        // 本机文件 are not in 我的文档: the sidebar lists them on their own.
        let shown = |e: &&'a Entry| !e.meta.local() && (is_note.is_empty() || !is_note.contains(e.id.as_str()));
        let mut roots: Vec<&Entry> = vec![];
        let mut kids: Vec<Vec<&Entry>> = vec![vec![]; fids.len()];
        let mut lifted: Vec<(&Entry, usize)> = vec![];
        for e in entries.iter().filter(shown) {
            match parent(e) {
                Some(p) => { kids[p].push(e); lifted.push((e, p)); }
                None => roots.push(e),
            }
        }
        // Lift pages unreachable from the top level (cycles), in list order.
        let mut seen = vec![false; fids.len()];
        let mut stack: Vec<usize> = roots.iter().filter_map(|e| folder.get(e.id.as_str()).copied()).collect();
        while let Some(f) = stack.pop() {
            if !std::mem::replace(&mut seen[f], true) {
                stack.extend(kids[f].iter().filter_map(|e| folder.get(e.id.as_str()).copied()));
            }
        }
        roots.extend(lifted.into_iter().filter(|(_, p)| !seen[*p]).map(|(e, _)| e));
        // `Meta::place`, then the id: the list is re-read often (each time the
        // window comes back) and must come out the same every time.
        let place = |a: &Entry, b: &Entry| (a.meta.place(), &a.id).cmp(&(b.meta.place(), &b.id));
        // `sort_by` hands out `&&Entry`; the comparisons take `&Entry`.
        let cmp = |a: &&Entry, b: &&Entry| match order {
            Some(o) => o.cmp(a, b),
            None => place(a, b),
        };
        // Each folder's order: its nearest folder that set one (the parent chain goes
        // through documents too, so a folder deep inside a set folder still follows it).
        let resolved: Option<Vec<Option<crate::folder_page::Order>>> = order
            .filter(|o| o.field != crate::folder_page::PageSort::Manual && overrides.is_some_and(|ov| !ov.is_empty()))
            .map(|base| {
                let up: HashMap<&str, &str> = entries.iter().filter_map(|e| Some((e.id.as_str(), e.meta.parent.as_deref()?))).collect();
                fids.iter().map(|id| {
                    let mut cur = Some(*id);
                    // A parent chain with a cycle ends at the cap; it is no folder's sort anyway.
                    for _ in 0..4096 {
                        let f = cur?;
                        if let Some(s) = overrides.and_then(|ov| ov.get(f)) {
                            return Some(crate::folder_page::Order { field: s.field, dir: s.dir, folders_first: base.folders_first });
                        }
                        cur = up.get(f).copied().filter(|p| *p != f);
                    }
                    None
                }).collect()
            });
        roots.sort_by(cmp);
        let kids = kids.into_iter().enumerate().filter(|(f, v)| seen[*f] && !v.is_empty())
            .map(|(f, mut v)| {
                let own = resolved.as_ref().and_then(|r| r[f]);
                v.sort_by(|a, b| match own { Some(o) => o.cmp(a, b), None => cmp(a, b) });
                (fids[f], v)
            }).collect();
        Tree { roots, kids, notes }
    }

    pub fn children(&self, id: Option<&str>) -> &[&'a Entry] {
        match id {
            None => &self.roots,
            Some(id) => self.kids.get(id).map_or(&[], |v| v.as_slice()),
        }
    }

    /// Count each folder's documents once, including the notes in collapsed subfolders.
    pub(crate) fn doc_counts(&self) -> rustc_hash::FxHashMap<String, usize> {
        let mut counts = rustc_hash::FxHashMap::default();
        for (e, _) in self.rows(|_| true).into_iter().rev().filter(|(e, _)| e.meta.folder.is_some()) {
            let n = self.children(Some(&e.id)).iter().map(|child| {
                if child.meta.folder.is_none() { 1 }
                else { counts.get(&child.id).copied().unwrap_or(0) + usize::from(self.notes.contains_key(child.id.as_str())) }
            }).sum::<usize>();
            counts.insert(e.id.clone(), n);
        }
        counts
    }

    /// The pages under document `id`: those of the folder it is the 正文 of (#357), as the sidebar lists them.
    pub fn doc_children(&self, id: &str) -> &[&'a Entry] {
        self.notes.iter().find(|(_, n)| **n == id).map_or(&[], |(f, _)| self.children(Some(f)))
    }

    /// Pre-order rows with their depth, descending into pages `open` says yes to.
    pub fn rows(&self, open: impl Fn(&str) -> bool) -> Vec<(&'a Entry, usize)> {
        let mut out = vec![];
        let mut stack: Vec<(&Entry, usize)> = self.children(None).iter().rev().map(|e| (*e, 0)).collect();
        while let Some((e, d)) = stack.pop() {
            out.push((e, d));
            if open(&e.id) {
                stack.extend(self.children(Some(&e.id)).iter().rev().map(|c| (*c, d + 1)));
            }
        }
        out
    }

    /// Of `ids`, those none of the others holds, in their order (上层优先): a folder
    /// picked with something in it is moved, copied or deleted once, as a whole.
    pub fn outermost(&self, ids: &[String]) -> Vec<String> {
        let inner: HashSet<String> = ids.iter().flat_map(|id| self.subtree(id).into_iter().skip(1)).collect();
        let mut out: Vec<String> = vec![];
        for id in ids { if !inner.contains(id) && !out.contains(id) { out.push(id.clone()); } }
        out
    }

    /// How many documents the rows `ids` hold under them (删除's 「包括其中的 M 篇文档」):
    /// each page inside, a folder with a 正文 counting as its document; not the rows themselves.
    pub fn docs_inside(&self, ids: &[String]) -> usize {
        let mut stack: Vec<&Entry> = self.outermost(ids).iter().flat_map(|id| self.children(Some(id)).iter().copied()).collect();
        let mut n = 0;
        while let Some(e) = stack.pop() {
            if e.meta.folder.is_none() || self.notes.contains_key(e.id.as_str()) { n += 1; }
            stack.extend(self.children(Some(&e.id)).iter().copied());
        }
        n
    }

    /// `id` and every page under it, folders' 正文 included.
    pub fn subtree(&self, id: &str) -> Vec<String> {
        let mut out = vec![id.to_string()];
        let mut i = 0;
        while i < out.len() {
            let mut kids: Vec<String> = self.notes.get(out[i].as_str()).map(|n| n.to_string()).into_iter().collect();
            kids.extend(self.children(Some(&out[i])).iter().map(|e| e.id.clone()));
            out.extend(kids);
            i += 1;
        }
        out
    }
}

/// What a sidebar row or a folder page's card shows of `e`: its links, reminders and body stay behind.
/// The folders whose row shows another title or icon than their 正文 (`Entry::note`): each one's
/// place in `entries` and the 正文's title and icon, for `sync_note_rows`.
pub(crate) fn note_faces(entries: &[Entry]) -> Vec<(usize, String, Option<String>)> {
    let notes: HashMap<&str, usize> = entries.iter().enumerate().filter_map(|(i, e)| Some((e.note.as_deref()?, i))).collect();
    if notes.is_empty() { return vec![]; }
    entries.iter().filter_map(|e| notes.get(e.id.as_str()).map(|&f| (f, e))).filter(|(f, e)| entries[*f].title != e.title || entries[*f].icon != e.icon)
        .map(|(f, e)| (f, e.title.clone(), e.icon.clone())).collect()
}

pub(crate) fn face(e: &Entry) -> Entry {
    Entry { id: e.id.clone(), meta: e.meta.clone(), title: e.title.clone(), icon: e.icon.clone(), body: Default::default(),
        reminders: vec![], links: vec![], note: e.note.clone(), top: e.top.clone(), tags: vec![], aliases: vec![] }
}

/// Of row `id` under the folders `above` (top level first), the row that shows it: the
/// outermost of them `open` says is folded, else `id` itself.
/// A page as its sidebar row shows it, for the reference list's 子文档 (`sidebar_drag::row_face`).
pub(crate) fn child_ref(e: &Entry) -> crate::editor::links::Child {
    use crate::editor::links::Glyph;
    let glyph = match &e.icon {
        _ if e.meta.folder.is_some() && e.note.is_none() => Glyph::Folder,
        _ if e.meta.named_by_file() => Glyph::File(crate::search::file_glyph(&e.meta)),
        Some(em) => Glyph::Emoji(em.clone()),
        None => Glyph::Doc,
    };
    crate::editor::links::Child { id: e.id.clone(), title: e.title.clone(), glyph }
}

pub(crate) fn shown_row<'s>(above: &[&'s str], id: &'s str, open: impl Fn(&str) -> bool) -> &'s str {
    above.iter().copied().find(|f| !open(f)).unwrap_or(id)
}

/// The one top-level folder of all `keys` (`None` for one not known, or none at all).
fn one_top(mut keys: impl Iterator<Item = Option<String>>) -> Option<String> {
    let first = keys.next()??;
    keys.all(|k| k.as_deref() == Some(first.as_str())).then_some(first)
}

/// The 移动到 dialog.
pub struct MoveDialog {
    /// Pages being moved (each with its subtree).
    pub ids: Vec<String>,
    /// Chosen destination: a folder, or a top-level folder's row (`top_row`, its top level).
    /// Never `Some(None)`: there is no 我的文档 above the top-level folders to move to.
    pub target: Option<Option<String>>,
    pub expanded: HashSet<String>,
    pub search: Entity<TextField>,
    pub scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl Workspace {
    /// Ancestors of `id`, top level first.
    pub(crate) fn ancestors(&self, id: &str) -> Vec<&Entry> {
        let mut out: Vec<&Entry> = vec![];
        let mut cur = self.entries.iter().find(|e| e.id == id);
        while let Some(p) = cur.and_then(|e| e.meta.parent.as_deref()).and_then(|p| self.entries.iter().find(|e| e.id == p)) {
            if p.id == id || out.iter().any(|e| e.id == p.id) {
                break;
            }
            out.push(p);
            cur = Some(p);
        }
        // A folder's 正文 is the folder's row: the folder is not above it.
        if out.first().is_some_and(|f| f.note.as_deref() == Some(id)) { out.remove(0); }
        out.reverse();
        out
    }

    /// The row document `id` is shown as: its folder when it is the folder's
    /// 正文 (#357), so 删除, 移动 and 重命名 take the whole folder.
    pub(crate) fn row_of(&self, id: &str) -> String {
        self.entries.iter().find(|e| e.note.as_deref() == Some(id)).map_or_else(|| id.to_string(), |f| f.id.clone())
    }

    /// The document row `id` opens: a folder's 正文, or itself.
    pub(crate) fn note_or(&self, id: &str) -> String {
        self.entries.iter().find(|e| e.id == id).and_then(|e| e.note.clone()).unwrap_or_else(|| id.to_string())
    }

    /// Whether 新建子文档 is offered on `id`'s row: a document of the library, or one with children.
    pub(crate) fn takes_children(&self, id: &str) -> bool {
        self.entries.iter().find(|e| e.id == id).is_some_and(|e| match e.meta.folder {
            // a folder with a 正文 page takes pages under it; one a 数据库 lives in (with its 笔记) doesn't
            Some(_) => e.note.as_ref().is_some_and(|n| self.entries.iter().find(|x| &x.id == n).is_none_or(|x| x.meta.kind.is_doc())),
            None => !e.meta.local() && e.meta.kind.is_doc() && !e.meta.markdown && self.store.can_have_children(id),
        })
    }

    /// The folder rows show their 正文's title and icon, also while it is typed.
    pub(crate) fn sync_note_rows(&mut self) {
        let generation = self.entries.generation();
        if generation == self.synced_note_generation { return; }
        self.synced_note_generation = generation;
        // Only when one differs: this runs on every list, a change rebuilds the rows, and the
        // rows the windows share come with them already (`SharedStore::rows`).
        let picks = note_faces(&self.entries);
        if picks.is_empty() { return; }
        let entries = self.entries.edit();
        for (f, title, icon) in picks { let e = &mut entries[f]; e.title = title; e.icon = icon; }
    }

    /// Expand the sidebar down to `id`. Only where the row was just made or changed (renamed,
    /// imported, created) and for 在侧栏中显示: opening a page leaves the folders as they are (#556).
    pub(crate) fn reveal_in_tree(&mut self, id: &str) {
        let ids: Vec<String> = self.ancestors(id).iter().map(|e| e.id.clone()).collect();
        self.expanded.extend(ids);
    }

    /// The row the sidebar marks for the open page (the document, else the folder page): its own,
    /// or, inside folded folders, the outermost folded one holding it (#556).
    pub(crate) fn here_row(&self) -> Option<String> {
        let id = match self.view {
            crate::app::View::Doc => self.row_of(self.current.as_deref()?),
            crate::app::View::Folder => self.folder_current.clone()?,
            _ => return None,
        };
        let above: Vec<&str> = self.ancestors(&id).iter().map(|e| e.id.as_str()).collect();
        Some(shown_row(&above, &id, |f| self.expanded.contains(f)).to_string())
    }

    /// `here_row` for this frame's sidebar, worked out again only when what it reads changed.
    pub(crate) fn update_sidebar_here(&mut self) {
        let from = (self.view, self.current.clone(), self.folder_current.clone(), self.entries.generation(), self.expanded.clone());
        if self.here_from.as_ref() == Some(&from) { return; }
        self.sidebar_here = self.here_row();
        self.here_from = Some(from);
    }

    /// 在侧栏中显示: the open page's row, its folders unfolded, the sidebar shown and
    /// scrolled to it (after the next layout, which places the rows that just appeared).
    pub(crate) fn reveal_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = match self.view {
            crate::app::View::Doc => self.current.as_deref().map(|c| self.row_of(c)),
            crate::app::View::Folder => self.folder_current.clone(),
            _ => None,
        };
        let Some(id) = id else { return };
        if self.focus_mode.on() { self.leave_focus(window, cx); }
        self.set_sidebar(true, cx);
        self.reveal_in_tree(&id);
        // Two frames: the first lays out the unfolded rows, the second has measured them.
        let this = cx.entity().downgrade();
        window.on_next_frame(move |window, _| window.on_next_frame(move |_, cx| {
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.tree_rows().iter().position(|(r, _)| *r == id) { w.tree_reveal(i); cx.notify(); }
            });
        }));
        cx.notify();
    }

    /// Hand the open document its child pages (for 子页面列表 blocks).
    pub(crate) fn sync_sub_pages(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(ed)) = (self.current.clone(), self.editor.clone()) else { return };
        let pages = Tree::new(&self.entries)
            .children(self.entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.as_deref()))
            .iter()
            .filter(|e| e.id != id)
            .map(|e| SubPage { id: e.id.clone(), title: e.title.clone(), icon: e.icon.clone() })
            .collect();
        ed.update(cx, |e, cx| e.set_sub_pages(pages, cx));
        self.sync_links(cx);
    }

    /// A new page under `parent`, opened: in a folder (the folder's "+" →
    /// 文档), or 新建子文档 under a document or a document with children (#357),
    /// which puts a document without children in a folder of its name first.
    pub fn new_child(&mut self, parent: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.entries.iter().find(|e| e.id == parent) else { return };
        let plain_folder = e.meta.folder.is_some() && e.note.is_none();
        if !plain_folder && !self.takes_children(parent) { return; }
        let p = parent.to_string();
        if !self.save_before(cx, move |w, window, cx| w.new_child(&p, window, cx)) {
            return;
        }
        let file_before = self.store.track_file_changes();
        let made = if plain_folder { self.store.create().and_then(|(id, _)| self.store.set_parent(&id, Some(parent)).map(|_| id)) }
            else { self.store.create_child(parent, &crate::model::Document::default()) };
        match made {
            Ok(id) => {
                self.entries.set(self.store.list());
                self.sort();
                if let Some(folder) = self.entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.clone()) {
                    self.expanded.insert(folder.clone());
                    self.reveal_in_tree(&folder);
                }
                self.open(&id, window, cx);
                if let Some(ed) = &self.editor { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
            }
            Err(e) => self.status = crate::app::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::settings::diagnostic(&e.to_string()))),
        }
        self.remember_files(file_before, if plain_folder { crate::settings::tr("新建文档", "New document") } else { crate::settings::tr("新建子文档", "New subdocument") });
        cx.notify();
    }

    pub(crate) fn open_move(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        let ids: Vec<String> = ids.iter().map(|id| self.row_of(id)).collect();
        let search = cx.new(|cx| {
            let mut f = TextField::new("搜索目标位置", cx);
            f.placeholder_color = Theme::text_placeholder();
            f
        });
        let subs = vec![cx.subscribe_in(&search, window, |w, _, ev: &TextFieldEvent, window, cx| {
            if let TextFieldEvent::Cancel = ev {
                w.close_move(window, cx);
            }
            cx.notify();
        })];
        window.focus(&search.focus_handle(cx), cx);
        // the top-level folder the pages are from starts open, as its tree was under 我的文档
        let expanded = self.move_source(&ids).map(|k| crate::shared_store::top_row(&k)).into_iter().collect();
        self.move_dlg = Some(MoveDialog { ids, target: None, expanded, search, scroll: ScrollHandle::new(), _subs: subs });
        cx.notify();
    }

    fn close_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.move_dlg = None;
        // The keys back to the window, not the page: ⌘Z right away undoes the move (`capture_file_history`).
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// 移动到: hang each page under `target` (`None`: top level), skipping
    /// moves into its own subtree.
    /// Shown at once and written off the window's thread, as a drop in the
    /// sidebar is (`tree_writes.rs`): moving a folder rewrites the links across
    /// its edge. One that fails goes back where it was, with a toast saying why.
    pub(crate) fn move_docs(&mut self, ids: &[String], target: Option<String>, cx: &mut Context<Self>) {
        use crate::tree_writes::{PendingMove, TreeWrite};
        let ids: Vec<String> = ids.iter().map(|id| self.row_of(id)).collect();
        let tree = Tree::new(&self.entries);
        // 上层优先: what a moved folder holds goes with it, not out of it.
        let picked = tree.outermost(&ids);
        let ids: Vec<String> = picked.iter().filter(|id| !target.as_ref().is_some_and(|t| tree.subtree(id).contains(t))).cloned().collect();
        if ids.is_empty() {
            // The dialog hides the picked folders; this is its safety net.
            if !picked.is_empty() { self.show_toast_kind(crate::ui::ToastKind::Error, crate::settings::tr("请选所选文件夹以外的位置", "Pick a place outside the selected folders"), cx); }
            return;
        }
        let file_before = self.entries.to_vec();
        let mut moves: Vec<PendingMove> = ids.iter().map(|id| PendingMove { id: id.clone(), parent: target.clone(), before: None, history: 0, joined: ids.len() > 1 }).collect();
        for m in &moves { self.apply_tree_move(m); }
        // One step of the file history for all of them.
        let history = self.remember_tree_move(file_before, crate::settings::tr("移动", "Move"));
        for mut m in moves.drain(..) { m.history = history; self.queue_tree_write(TreeWrite::Move(m), cx); }
        if let Some(t) = &target {
            self.expanded.insert(t.clone());
            self.reveal_in_tree(&t.clone());
        }
        self.sync_sub_pages(cx);
        self.sort();
        self.show_toast(crate::settings::text("移动成功"), cx);
        cx.notify();
    }

    /// The top-level folder the pages `ids` are all in; `None` when they are in several.
    pub(crate) fn move_source(&self, ids: &[String]) -> Option<String> { one_top(ids.iter().map(|id| self.store.top_of(id))) }

    /// The 移动到 dialog: where the pages are from on the left, the top-level folders' trees
    /// on the right (no 我的文档 above them: each top-level folder is a place of its own).
    /// Quiet selection fills, a 30pt search field, the modal buttons.
    pub(crate) fn render_move_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dlg = self.move_dlg.as_ref()?;
        let tree = Tree::new(&self.entries);
        let from = self.move_source(&dlg.ids).map(|k| self.folder_name(&k));
        let hidden: HashSet<String> = dlg.ids.iter().flat_map(|id| tree.subtree(id)).collect();
        let q = dlg.search.read(cx).query().trim().to_lowercase();
        let border = crate::design::color::border();

        let single = crate::local_folders::single_workspace();
        let search = Field::new("move-search")
            .sized(FieldSize::Sm)
            .mt(px(12.))
            .mx(px(if single { 12. } else { 8. }))
            .mb(px(10.))
            .child(crate::design::icon("search", 16., crate::design::color::muted_foreground()))
            .child(div().flex_1().min_w_0().flex().child(dlg.search.clone()));
        // The location column reads like a sidebar: a grey surface and
        // a quiet pill for the selected location (only needed with multiple libraries).
        let (top_search, left) = if single {
            (Some(search), None)
        } else {
            let left = div()
                .w(px(240.))
                .flex_none()
                .flex()
                .flex_col()
                .bg(Theme::bg_overlay())
                .rounded_l(px(9.))
                .child(search)
                .children(from.clone().map(|name|
                    div()
                        .mx(px(8.))
                        .h(px(30.))
                        .pl(px(10.))
                        .pr(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(9.))
                        .bg(Theme::fill_hover_strong())
                        .child(icon("folder", 15., Theme::icon()))
                        .child(div().ml(px(8.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).child(ui_text(name)))));
            (None, Some(left))
        };

        let row = |key: String, selected: bool| {
            div()
                .id(SharedString::from(key))
                .h(px(30.))
                .mb(px(2.))
                .pr(px(5.))
                .flex()
                .items_center()
                .rounded(px(ROW_RADIUS))
                .cursor_default()
                .when(selected, |d| d.bg(Theme::fill_hover_strong()))
                .when(!selected, |d| d.hover(|s| s.bg(Theme::fill_hover())))
        };
        let title = |t: String| div().ml(px(9.)).flex_1().min_w_0().text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(t));
        let page_icon = |e: &Entry| match &e.icon {
            _ if e.meta.folder.is_some() && e.note.is_none() => icon("folder", 16., Theme::icon()).into_any_element(),
            Some(em) => div().size(px(16.)).flex_none().flex().items_center().justify_center().text_size(px(14.)).child(em.clone()).into_any_element(),
            None => icon(crate::search::file_glyph(&e.meta), 16., Theme::icon()).into_any_element(),
        };
        // rows 8 from the side: while the tree scrolls it makes room for the shared scrollbar's lane
        let mut list = crate::design::scroll::make_room(div().id("move-tree").flex_1().min_w_0().px(px(8.)).py(px(12.)).overflow_y_scroll().track_scroll(&dlg.scroll), "move-tree", 8.);
        if q.is_empty() {
            // The top-level folders' rows (`top_row`) are the tree's first level.
            for (e, depth) in tree.rows(|id| dlg.expanded.contains(id)) {
                if hidden.contains(&e.id) || e.meta.folder.is_none() {
                    continue;
                }
                let kids = tree.children(Some(&e.id)).iter().any(|c| !hidden.contains(&c.id));
                let open = dlg.expanded.contains(&e.id);
                let (pick, toggle) = (e.id.clone(), e.id.clone());
                list = list.child(
                    row(format!("move-{}", e.id), dlg.target.as_ref().is_some_and(|t| t.as_deref() == Some(e.id.as_str())))
                        .pl(px(16. + 20. * depth as f32))
                        .child(
                            div()
                                .id(SharedString::from(format!("move-arrow-{}", e.id)))
                                .size(px(20.))
                                .p(px(5.))
                                .mr(px(8.))
                                .flex_none()
                                .rounded(px(5.))
                                .when(kids, |d| {
                                    d.cursor_control().hover(|s| s.bg(Theme::fill_hover_strong()))
                                        .child(icon("tree-triangle", 10., Theme::icon_muted()).when(open, |s| s.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2)))))
                                        .on_click(cx.listener(move |w, _, _, cx| {
                                            cx.stop_propagation();
                                            if let Some(d) = w.move_dlg.as_mut()
                                                && !d.expanded.remove(&toggle) {
                                                    d.expanded.insert(toggle.clone());
                                                }
                                            cx.notify();
                                        }))
                                }),
                        )
                        .child(page_icon(e))
                        .child(title(display_title(&e.title)))
                        .relative().children(crate::devtools::anchor_probe(format!("move:{}", display_title(&e.title))))
                        .on_click(cx.listener(move |w, _, _, cx| {
                            if let Some(d) = w.move_dlg.as_mut() {
                                d.target = Some(Some(pick.clone()));
                            }
                            cx.notify();
                        })),
                );
            }
        } else {
            let hits: Vec<&Entry> = self.entries.iter().filter(|e| e.meta.folder.is_some() && !hidden.contains(&e.id) && { let t = display_title(&e.title); t.to_lowercase().contains(&q) || fdl_core::spell::matches(&t, &q) }).collect();
            if hits.is_empty() {
                list = list.child(div().pt(px(80.)).flex().justify_center().text_size(px(theme::ui_font())).text_color(Theme::text_caption()).child(crate::settings::text("无搜索结果")));
            }
            for e in hits {
                let pick = e.id.clone();
                list = list.child(
                    row(format!("move-hit-{}", e.id), dlg.target.as_ref().is_some_and(|t| t.as_deref() == Some(e.id.as_str())))
                        .pl(px(16.))
                        .child(page_icon(e))
                        .child(title(display_title(&e.title)))
                        .relative().children(crate::devtools::anchor_probe(format!("move:{}", display_title(&e.title))))
                        .on_click(cx.listener(move |w, _, _, cx| {
                            if let Some(d) = w.move_dlg.as_mut() {
                                d.target = Some(Some(pick.clone()));
                            }
                            cx.notify();
                        })),
                );
            }
        }

        let ready = dlg.target.is_some();
        // 确定 waits for a target.
        let ok = Button::primary("move-ok").label(crate::settings::text("确定")).disabled(!ready).relative().children(crate::devtools::anchor_probe("move-ok"));
        let tree_box = list.child(crate::design::scroll::bar("move-tree", &dlg.scroll, crate::design::geo().button_r));
        let body = if let Some(left) = left {
            div()
                .h(px(512.))
                .flex()
                .border_1()
                .border_color(border)
                .rounded(px(crate::design::geo().button_r))
                .overflow_hidden()
                .child(left)
                .child(Separator::new().vertical())
                .child(tree_box)
        } else {
            div()
                .h(px(460.))
                .flex()
                .flex_col()
                .border_1()
                .border_color(border)
                .rounded(px(crate::design::geo().button_r))
                .overflow_hidden()
                .children(top_search)
                .child(Separator::new())
                .child(tree_box)
        };
        let dialog = Dialog::new("move-dialog")
            .relative()
            .w(px(if single { 480. } else { 828. }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(match &from {
                Some(_) if single => crate::settings::text("移动到…").to_string(),
                Some(name) => crate::localized_format!("从「{}」移动到", "Move from {} to", name),
                None => crate::settings::text("移动到…").to_string(),
            })
            .closable(cx.listener(|w, _, window, cx| w.close_move(window, cx)))
            .child(body)
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::outline("move-cancel").label(crate::settings::text("取消")).on_click(cx.listener(|w, _, window, cx| w.close_move(window, cx))))
                    .child(ok.on_click(cx.listener(|w, _, window, cx| {
                        let Some(d) = w.move_dlg.as_ref() else { return };
                        let Some(target) = d.target.clone() else { return };
                        let ids = d.ids.clone();
                        w.batch = None;
                        w.move_docs(&ids, target, cx);
                        w.close_move(window, cx);
                    }))),
            );
        Some(
            deferred(
                scrim()
                    .id("move-mask")
                    .on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| w.close_move(window, cx)))
                    .child(dialog),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Tree;

    #[test]
    fn hidden_page_marks_its_outermost_folded_folder() {
        let open = |set: &'static [&'static str]| move |f: &str| set.contains(&f);
        let above = ["top", "a", "b"];
        // every folder above open: the page's own row
        assert_eq!(super::shown_row(&above, "doc", open(&["top", "a", "b"])), "doc");
        // b folded: b's row; a folded too: a's, the outermost (b's row isn't shown)
        assert_eq!(super::shown_row(&above, "doc", open(&["top", "a"])), "b");
        assert_eq!(super::shown_row(&above, "doc", open(&["top", "b"])), "a");
        assert_eq!(super::shown_row(&above, "doc", open(&[])), "top");
        assert_eq!(super::shown_row(&[], "doc", open(&[])), "doc");
    }

    #[test]
    fn move_source_is_one_top_folder() {
        let k = |v: &[Option<&str>]| super::one_top(v.iter().map(|k| k.map(str::to_string)));
        assert_eq!(k(&[Some("a"), Some("a")]).as_deref(), Some("a"));
        // from several top-level folders, or one not known: the title names none
        assert_eq!(k(&[Some("a"), Some("b")]), None);
        assert_eq!(k(&[Some("a"), None]), None);
        assert_eq!(k(&[None]), None);
        assert_eq!(k(&[]), None);
    }

    #[test]
    fn move_title_names_the_folder_in_every_language() {
        use crate::settings::{localized, Lang};
        for l in Lang::ALL {
            let t = localized(l, "从「{}」移动到", || format!("从「{}」移动到", "Obsidian Vault"), || format!("Move from {} to", "Obsidian Vault"));
            assert!(t.contains("Obsidian Vault") && !t.contains("{}"), "{l:?}: {t}");
            if l != Lang::En { assert_ne!(t, "Move from Obsidian Vault to", "{l:?} falls back to English"); }
            assert!(!crate::settings::translate("移动到…", l).is_empty());
        }
        assert_eq!(crate::settings::translate("移动到…", Lang::En), "Move to…");
    }
    use std::collections::{HashMap, HashSet};
    use crate::store::Entry;
    use crate::folder_page::{PageSort, Order, SortDir};
    use crate::store::Meta;

    // The tree as it was built before #big-library-perf, to hold the faster one to.
    impl<'a> Tree<'a> {
    fn old(entries: &'a [Entry], order: Option<crate::folder_page::Order>) -> Self {
        let ids: HashSet<&str> = entries.iter().filter(|e| e.meta.folder.is_some()).map(|e| e.id.as_str()).collect();
        let parent = |e: &'a Entry| e.meta.parent.as_deref().filter(|p| ids.contains(p) && *p != e.id);
        let notes: HashMap<&str, &str> = entries.iter().filter_map(|e| Some((e.id.as_str(), e.note.as_deref()?))).collect();
        let is_note: HashSet<&str> = notes.values().copied().collect();
        let mut roots: Vec<&Entry> = vec![];
        let mut kids: HashMap<&str, Vec<&Entry>> = HashMap::new();
        // 本机文件 are not in 我的文档: the sidebar lists them on their own.
        for e in entries.iter().filter(|e| !e.meta.local() && !is_note.contains(e.id.as_str())) {
            match parent(e) {
                Some(p) => kids.entry(p).or_default().push(e),
                None => roots.push(e),
            }
        }
        // Lift pages unreachable from the top level (cycles).
        let mut seen: HashSet<&str> = HashSet::new();
        let mut stack: Vec<&str> = roots.iter().map(|e| e.id.as_str()).collect();
        while let Some(id) = stack.pop() {
            if seen.insert(id) {
                stack.extend(kids.get(id).map_or(vec![], |v| v.iter().map(|e| e.id.as_str()).collect()));
            }
        }
        for e in entries.iter().filter(|e| !e.meta.local() && !is_note.contains(e.id.as_str())) {
            if !seen.contains(e.id.as_str()) {
                seen.insert(&e.id);
                if let Some(v) = parent(e).and_then(|p| kids.get_mut(p)) {
                    v.retain(|x| x.id != e.id);
                }
                roots.push(e);
            }
        }
        // `Meta::place`, then the id: the list is re-read often (each time the
        // window comes back) and must come out the same every time.
        let place = |a: &Entry, b: &Entry| (a.meta.place(), &a.id).cmp(&(b.meta.place(), &b.id));
        // `sort_by` hands out `&&Entry`; the comparisons take `&Entry`.
        let cmp = |a: &&Entry, b: &&Entry| match order {
            Some(o) => o.cmp(a, b),
            None => place(a, b),
        };
        roots.sort_by(cmp);
        for v in kids.values_mut() {
            v.sort_by(cmp);
        }
        Tree { roots, kids, notes }
    }
    }

    fn entry(id: String, folder: bool, parent: Option<String>, place: u64) -> Entry {
        let meta = Meta { folder: folder.then(|| id.clone()), parent, top_order: Some(place % 7), modified: place, created: place / 3, ..Meta::default() };
        Entry { id, meta, title: format!("t{}", place % 5), icon: None, body: "".into(), reminders: vec![], links: vec![], note: None, top: String::new(), tags: vec![], aliases: vec![] }
    }

    fn shape<'a>(t: &Tree<'a>, entries: &[Entry]) -> (Vec<(String, usize)>, Vec<(String, Vec<String>)>) {
        let rows = t.rows(|_| true).into_iter().map(|(e, d)| (e.id.clone(), d)).collect();
        let kids = entries.iter().map(|e| (e.id.clone(), t.children(Some(&e.id)).iter().map(|c| c.id.clone()).collect())).collect();
        (rows, kids)
    }

    /// 批量管理 with folders: a page inside a picked folder is not acted on
    /// twice (上层优先); 删除 counts the documents the picked folders hold; a
    /// folder's subtree is where 移动到 must not put it.
    #[test]
    fn picked_folders_take_what_they_hold() {
        let e = |id: &str, folder: bool, parent: Option<&str>| entry(id.into(), folder, parent.map(str::to_string), 0);
        // a/{x, b/{y, n(正文 of b), c/{}}}, z
        let mut entries = vec![e("a", true, None), e("x", false, Some("a")), e("b", true, Some("a")), e("y", false, Some("b")),
            e("n", false, Some("b")), e("c", true, Some("b")), e("z", false, None)];
        entries[2].note = Some("n".into());
        let t = Tree::new(&entries);
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(t.outermost(&ids(&["y", "a", "z", "b", "a"])), ids(&["a", "z"]));
        assert_eq!(t.outermost(&ids(&["n", "b"])), ids(&["b"]), "a 正文 is its folder's");
        // x, b (a document with children), y; not the empty folder c, nor the rows themselves.
        assert_eq!(t.docs_inside(&ids(&["a", "y"])), 3);
        assert_eq!(t.docs_inside(&ids(&["b"])), 1);
        assert_eq!(t.docs_inside(&ids(&["c", "z"])), 0);
        let counts = t.doc_counts();
        assert_eq!((counts["a"], counts["b"], counts["c"]), (3, 1, 0));
        assert!(t.subtree("a").contains(&"c".to_string()) && !t.subtree("b").contains(&"a".to_string()));
    }

    /// 子文档: a document with child pages lists its folder's pages in the sidebar's order, not
    /// grandchildren; a document without any lists none.
    #[test]
    fn doc_children_are_its_folders_pages() {
        let e = |id: &str, folder: bool, parent: Option<&str>, place: u64| entry(id.into(), folder, parent.map(str::to_string), place);
        // b (正文 n)/{y, c/{g}, x}
        let mut entries = vec![e("b", true, None, 0), e("n", false, Some("b"), 0), e("y", false, Some("b"), 2), e("c", true, Some("b"), 1),
            e("g", false, Some("c"), 0), e("x", false, Some("b"), 3)];
        entries[0].note = Some("n".into());
        entries[2].icon = Some("🍎".into());
        let t = Tree::new(&entries);
        let ids: Vec<&str> = t.doc_children("n").iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, t.children(Some("b")).iter().map(|e| e.id.as_str()).collect::<Vec<_>>());
        assert_eq!({ let mut v = ids.clone(); v.sort(); v }, ["c", "x", "y"]);
        assert!(t.doc_children("y").is_empty() && t.doc_children("g").is_empty());
        use crate::editor::links::Glyph;
        let glyphs: Vec<Glyph> = t.doc_children("n").iter().map(|e| super::child_ref(e).glyph).collect();
        for (id, g) in ids.iter().zip(&glyphs) {
            assert_eq!(*g, match *id { "c" => Glyph::Folder, "y" => Glyph::Emoji("🍎".into()), _ => Glyph::Doc });
        }
    }

    /// #479: in every sort (each field, both directions, folders first or not, a visit held),
    /// a folder's page lists its level in the order the sidebar shows it.
    #[test]
    fn folder_page_and_sidebar_agree() {
        let mut seed = 11u64;
        let mut next = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % n };
        let fields = [PageSort::Manual, PageSort::Visited, PageSort::Modified, PageSort::Created, PageSort::Title];
        for round in 0..200 {
            let n = 1 + next(40) as usize;
            let mut entries: Vec<Entry> = (0..n).map(|i| {
                let parent = if i > 0 && next(2) == 0 { Some(format!("e{}", next(i as u64))) } else { None };
                let mut e = entry(format!("e{i}"), next(3) == 0, parent, next(9));
                e.meta.opened = next(4) * next(30);
                e
            }).collect();
            // Only folders take children: a page under a page sits at the top level in both.
            let folders: HashSet<String> = entries.iter().filter(|e| e.meta.folder.is_some()).map(|e| e.id.clone()).collect();
            for e in &mut entries { if e.meta.parent.as_ref().is_some_and(|p| !folders.contains(p)) { e.meta.parent = None; } }
            if n > 2 { crate::folder_page::hold(&entries[next(n as u64) as usize]); }
            for field in fields { for dir in [SortDir::Asc, SortDir::Desc] { for folders_first in [false, true] {
                let order = Order { field, dir, folders_first };
                let tree = Tree::with_order(&entries, Some(order));
                for level in std::iter::once(None).chain(folders.iter().map(|f| Some(f.as_str()))) {
                    let side: Vec<&str> = tree.children(level).iter().map(|e| e.id.as_str()).collect();
                    let page: Vec<String> = crate::folder_page::level_of(&entries, level, order).into_iter().map(|e| e.id).collect();
                    assert_eq!(side, page, "round {round}, {order:?}, level {level:?}");
                }
            } } }
            crate::folder_page::release_visits(None);
        }
    }

    /// Same rows, depths and children as the old build, on random libraries
    /// with cycles, pages that are their own parent, 本机文件 and folders' 正文.
    #[test]
    fn same_tree_as_before() {
        let mut seed = 7u64;
        let mut next = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % n };
        let orders = [None, Some(Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: true }),
            Some(Order { field: PageSort::Kind, dir: SortDir::Desc, folders_first: false }),
            Some(Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false })];
        for round in 0..300 {
            let n = 1 + next(60) as usize;
            let mut entries: Vec<Entry> = (0..n).map(|i| {
                let parent = match next(5) { 0 | 1 => None, 2 => Some(format!("e{}", next(n as u64 + 3))), _ => Some(format!("e{}", next(n as u64))) };
                entry(format!("e{i}"), next(3) == 0, parent, next(40))
            }).collect();
            for _ in 0..next(3) { let i = next(n as u64) as usize; entries[i].meta.path = Some("/x".into()); }
            for _ in 0..next(3) {
                let (f, d) = (next(n as u64) as usize, next(n as u64) as usize);
                if entries[f].meta.folder.is_some() && f != d { entries[f].note = Some(entries[d].id.clone()); }
            }
            for order in orders {
                let (a, b) = (Tree::with_order(&entries, order), Tree::old(&entries, order));
                assert_eq!(shape(&a, &entries), shape(&b, &entries), "round {round}");
            }
        }
    }
}
