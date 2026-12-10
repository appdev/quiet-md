//! 文件夹表 (`显示 › 表格`): a folder page as a 数据表 of its pages, a column per property
//! (`fdl_core::table::folder`). The table is the 数据表's own view over a `BaseState` whose rows
//! are the folder's pages; what only the library can do (a new page, a rename, the trash) comes
//! back here as `FolderEvent::Ops` and goes the way the sidebar's own gestures go.

use crate::app::Workspace;
use crate::table::{BaseState, FolderEvent, TableEvent, TableRef, TableView};
use fdl_core::table::folder::Change;
use gpui::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The folder tables open, by folder page.
#[derive(Default)]
pub(crate) struct FolderTables(std::cell::RefCell<HashMap<String, Open>>);

struct Open {
    dir: PathBuf,
    view: Entity<TableView>,
    /// Rows deleted, their pages in the 回收站 by id: an undo that puts a row back brings its page back.
    trashed: HashMap<u64, String>,
    _subs: Vec<Subscription>,
}

impl Workspace {
    /// A 文件夹表 has the keyboard: ⌘Z is its own (its cells, a column taken out of every page).
    pub(crate) fn folder_table_focused(&self, window: &Window, cx: &App) -> bool {
        self.folder_page.tables.0.borrow().values().any(|o| o.view.read(cx).focus.contains_focused(window, cx))
    }

    /// The folder on disk behind folder page `folder`: a folder's own, or a top-level folder's.
    fn table_dir(&self, folder: &str) -> Option<PathBuf> {
        match crate::shared_store::top_of_row(folder) { Some(k) => self.store.top_path(k), None => self.store.folder_dir(Some(folder)) }
    }

    /// Folder page `folder` as a table: its view, made the first time (a frame later: it needs the window).
    pub(crate) fn render_folder_table(&self, folder: &str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let dir = self.table_dir(folder);
        let open = self.folder_page.tables.0.borrow().get(folder).filter(|o| Some(&o.dir) == dir.as_ref()).map(|o| o.view.clone());
        match open {
            Some(v) => div().flex_1().min_h_0().flex().flex_col().child(v).into_any_element(),
            None => {
                let f = folder.to_string();
                cx.defer_in(window, move |w, window, cx| { w.open_folder_table(&f, window, cx); cx.notify(); });
                div().flex_1().into_any_element()
            }
        }
    }

    fn open_folder_table(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.table_dir(folder) else { return };
        if self.folder_page.tables.0.borrow().get(folder).is_some_and(|o| o.dir == dir) { return }
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let state = BaseState::open_folder(&dir, &name, self.folder_page.masonry.table_views(folder), cx);
        let view = cx.new(|cx| TableView::new(state.clone(), &TableRef::new(""), true, true, window, cx));
        let (f1, f2) = (folder.to_string(), folder.to_string());
        let subs = vec![
            cx.subscribe_in(&state, window, move |w, state, ev: &FolderEvent, window, cx| match ev {
                FolderEvent::Views(j) => w.folder_page.masonry.set_table_views(&f1, j),
                FolderEvent::Ops(ops) => w.folder_table_ops(&f1, state, ops.clone(), window, cx),
            }),
            cx.subscribe_in(&view, window, move |w, _, ev: &TableEvent, window, cx| match ev {
                TableEvent::OpenPage(path) => if let Some(id) = w.table_row_doc(&f2, path) { w.open(&id, window, cx) },
                TableEvent::Toast(msg) => w.show_toast(msg, cx),
                _ => {}
            }),
        ];
        self.folder_page.tables.0.borrow_mut().insert(folder.to_string(), Open { dir, view, trashed: HashMap::new(), _subs: subs });
    }

    /// The document in folder page `folder` that is file `path`.
    fn table_row_doc(&self, folder: &str, path: &Path) -> Option<String> {
        self.level_entries(Some(folder)).iter().find(|e| self.store.file_path(&e.id).as_deref() == Some(path)).map(|e| e.id.clone())
    }

    /// New, renamed and deleted rows: pages made, renamed and put in the trash as the sidebar does.
    fn folder_table_ops(&mut self, folder: &str, state: &Entity<BaseState>, ops: Vec<Change>, window: &mut Window, cx: &mut Context<Self>) {
        // what the rows say of the pages already there is in their files before anything moves
        state.update(cx, |s, _| s.write());
        let mut trash = vec![];
        for op in ops {
            match op {
                Change::Create { rec, title, .. } if self.folder_page.tables.0.borrow().get(folder).is_some_and(|o| o.trashed.contains_key(&rec)) => {
                    let id = self.folder_page.tables.0.borrow_mut().get_mut(folder).and_then(|o| o.trashed.remove(&rec)).unwrap_or_default();
                    match self.store.restore(&id) {
                        Ok(_) => {
                            let file = self.store.file_path(&id).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
                            state.update(cx, |s, _| s.folder_restored(rec, &file, &title));
                        }
                        Err(e) => self.status = crate::app::SaveStatus::Failed(crate::localized_format!("恢复失败：{}", "Could not restore: {}", crate::settings::diagnostic(&e.to_string()))),
                    }
                }
                Change::Create { rec, title, sets } => {
                    let doc = crate::model::Document { title: crate::model::RichText::plain(title.clone()), ..Default::default() };
                    let front = fdl_core::table::folder::new_page(&sets);
                    match self.store.create_markdown_in(&doc, &front, Some(folder)) {
                        Ok(id) => {
                            let file = self.store.file_path(&id).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
                            state.update(cx, |s, cx| s.folder_created(rec, &file, &title, cx));
                        }
                        Err(e) => self.status = crate::app::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::settings::diagnostic(&e.to_string()))),
                    }
                }
                Change::Rename { file, title } => {
                    let Some(id) = self.table_row_doc(folder, &file) else { continue };
                    self.rename_ahead(&id, &id, &title, cx);
                    self.settle_tree_writes(cx);
                    let from = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let to = self.store.file_path(&id).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
                    state.update(cx, |s, _| s.folder_renamed(&from, &to, &title));
                }
                Change::Trash { rec, file } => if let Some(id) = self.table_row_doc(folder, &file) {
                    if let Some(o) = self.folder_page.tables.0.borrow_mut().get_mut(folder) { o.trashed.insert(rec, id.clone()); }
                    trash.push(id)
                },
                Change::Props { .. } => {}
            }
        }
        if !trash.is_empty() { self.delete_docs(&trash, window, cx); }
        self.entries.set(self.store.list());
        self.sort();
        state.update(cx, |s, _| s.folder_settled());
        cx.notify();
    }
}
