//! On desktop, choose the one local workspace in Settings › Sync (or open a folder in place).
//! Mobile and web manage their top-level folders through their own folder controls.

use crate::app::{RowMenu, View, Workspace};
use crate::theme::Theme;
use crate::settings::tr;
use crate::ui::ToastKind;
use fdl_core::top_folders::{AddError, RenameError};
use fdl_core::shown::Survey;
use gpui::{prelude::FluentBuilder, *};
use std::path::PathBuf;

pub(crate) const fn single_workspace() -> bool { true }

/// Whether this system can show a file where it lives: not the browser (files in memory), not
/// Android (the app's files are its own; no file manager sees them).
pub(crate) fn can_reveal() -> bool { !cfg!(any(target_family = "wasm", target_os = "android")) }

/// "在访达中显示", in the system's words.
pub(crate) fn show_in_files() -> &'static str {
    if cfg!(target_os = "ios") { tr("在“文件”中打开", "Open in Files") } else if cfg!(target_os = "macos") { tr("在访达中显示", "Show in Finder") } else if cfg!(target_os = "windows") { tr("在文件资源管理器中显示", "Show in File Explorer") } else { tr("在文件管理器中显示", "Show in File Manager") }
}

/// Folders to open: the system open panel, or a scripted answer.
fn pick(cx: &mut App) -> impl std::future::Future<Output = Option<Vec<PathBuf>>> + use<> {
    let picked = crate::devtools::take_pick();
    let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("选择笔记库", "Choose Note Library").into()), extensions: None }));
    async move {
        match prompt {
            Some(p) => p.await.ok().and_then(Result::ok).flatten(),
            None => picked,
        }
    }
}

impl Workspace {
    /// On desktop, choose the current workspace; mobile and web name a new folder.
    pub fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        if self.still_loading(cx) { return }
        // The web has no folders to pick: 新建文件夹, named in a dialog.
        if cfg!(mobile) || cfg!(target_family = "wasm") { return self.new_folder_dialog(window, cx) }
        let paths = pick(cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = paths.await else { return };
            let _ = this.update_in(cx, |w, window, cx| w.add_folders(&paths, window, cx));
        })
        .detach();
    }

    /// The web's 新建文件夹: its name asked for in the confirmation dialog (↩ makes it, Esc cancels).
    fn new_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| crate::input::TextField::new(tr("文件夹名称", "Folder name"), cx));
        cx.subscribe_in(&field, window, |w, _, ev: &crate::input::TextFieldEvent, window, cx| match ev {
            crate::input::TextFieldEvent::Submit => w.confirm_ok(window, cx),
            crate::input::TextFieldEvent::Cancel => w.dismiss_confirm(cx),
            _ => {}
        }).detach();
        self.confirm = Some(crate::app::Confirm::NewFolder(field));
        cx.notify();
    }

    /// The dialog's 新建 for a phone or a self-hosted web library.
    pub(crate) fn make_top_folder(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(mobile)]
        if let Some(key) = self.make_mobile_folder(name, window, cx) {
            self.sidebar_open &= !self.drawer(window);
            window.blur(cx);
            self.open_folder(&crate::shared_store::top_row(&key), window, cx);
        }
        #[cfg(target_family = "wasm")]
        if crate::web::server_library() { self.new_named_folder(None, Some(name), window, cx); }
        #[cfg(not(any(mobile, target_family = "wasm")))]
        let _ = (name, window, cx);
    }

    #[cfg(mobile)]
    pub(crate) fn make_mobile_folder(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let root = crate::store::Store::legacy_dir();
        let dir = root.parent()?;
        let name = fdl_core::store::file_name_for(name);
        let result = std::fs::create_dir_all(dir).and_then(|()| {
            for path in std::iter::once(dir.join(&name)).chain((2..).map(|n| dir.join(format!("{name} ({n})")))) {
                match std::fs::create_dir(&path) {
                    Ok(()) => return Ok(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
            unreachable!()
        });
        match result {
            Ok(path) => match self.store.add_folder(&path) {
                Ok(key) => { self.folder_added(&key, window, cx); Some(key) }
                Err(e) => { let _ = std::fs::remove_dir(&path); self.add_failed(e, cx); None }
            },
            Err(e) => { self.show_toast_kind(ToastKind::Error, &e.to_string(), cx); None }
        }
    }

    /// The labels of 添加文件夹… where it makes a folder instead (the web: `new_folder_dialog`).
    pub(crate) fn add_folder_label() -> &'static str { if single_workspace() { tr("选择笔记库…", "Choose Note Library…") } else { tr("新建文件夹…", "New Folder…") } }

    /// Add `dirs` as top-level folders; the sidebar shows the last one. A folder
    /// added for the first time is looked at first, off the main thread: a very
    /// big one is added only once the user says so (`Confirm::AddFolder`).
    pub(crate) fn add_folders(&mut self, dirs: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        // A disk's top, the home folder or a system folder is refused before it is looked through (it would be asked about as a very big one).
        let mut refused = None;
        let limit = if single_workspace() { 1 } else { dirs.len() };
        let dirs: Vec<PathBuf> = dirs.iter().take(limit).filter(|d| match self.store.check_folder(d) { Err(e @ (AddError::TooBroad | AddError::System)) => { refused = Some(e); false } _ => true }).cloned().collect();
        if let Some(e) = refused { self.add_failed(e, cx); }
        let task = cx.background_executor().spawn(async move {
            dirs.into_iter().map(|d| { let s = if d.join(crate::store::INTERNAL).exists() { Survey::Plain } else { fdl_core::shown::survey(&d) }; (d, s) }).collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let looked = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                let (plain, ask): (Vec<_>, Vec<_>) = looked.into_iter().partition(|(_, s)| *s == Survey::Plain);
                w.add_folders_now(&plain.into_iter().map(|(d, _)| d).collect::<Vec<_>>(), window, cx);
                if !ask.is_empty() { w.confirm = Some(crate::app::Confirm::AddFolder(ask)); cx.notify(); }
            });
        }).detach();
    }

    /// 添加 in `Confirm::AddFolder`: the first folder asked about is added, then the next is asked about.
    pub(crate) fn add_asked_folder(&mut self, mut ask: Vec<(PathBuf, Survey)>, window: &mut Window, cx: &mut Context<Self>) {
        if ask.is_empty() { return }
        let (dir, _) = ask.remove(0);
        self.add_folders_now(&[dir], window, cx);
        if !ask.is_empty() { self.confirm = Some(crate::app::Confirm::AddFolder(ask)); }
    }

    fn add_folders_now(&mut self, dirs: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if single_workspace() {
            if let Some(dir) = dirs.first() { self.change_workspace(dir.clone(), window, cx); }
            return;
        }
        for d in dirs {
            match self.store.add_folder(d) {
                Ok(key) => {
                    self.folder_added(&key, window, cx);
                    // 打开 is not 导入: say that nothing was copied.
                    let msg = crate::localized_format!("已原位打开「{}」", "Opened “{}” in place", self.folder_name(&key));
                    self.show_toast(&msg, cx);
                }
                Err(e) => self.add_failed(e, cx),
            }
        }
    }

    /// A cloud folder being downloaded into `dir` (`Cloud::download`): added as it is, without
    /// the look-through (it is new and empty) or 已原位打开 (nothing was opened in place).
    pub(crate) fn add_download_folder(&mut self, dir: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        if single_workspace() { self.change_workspace(dir.to_path_buf(), window, cx); return; }
        match self.store.add_folder(dir) {
            Ok(key) => self.folder_added(&key, window, cx),
            Err(e) => self.add_failed(e, cx),
        }
    }

    fn change_workspace(&self, dir: PathBuf, window: &Window, cx: &mut Context<Self>) {
        let origin = window.window_handle().downcast::<Self>().expect("workspace window");
        cx.defer(move |cx| switch_workspace(dir, origin, cx));
    }

    fn folder_added(&mut self, key: &str, _window: &mut Window, cx: &mut Context<Self>) {
        self.folded_tops.remove(key);
        if self.store.set_active_top(key) { cx.defer(crate::settings::top_switched); }
        // Listed off the main thread, as a big library is at launch (`loading`): here at
        // once when quick, else every window takes it in when done (`Workspace::loaded`).
        if let Some(entries) = crate::loading::begin_added(&mut self.store, key, cx) {
            self.entries.set(entries);
            self.sort();
        }
        self.show_store_warnings_from(&self.store.take_warnings(), cx);
        cx.notify();
    }

    /// A folder that is already open: shown there instead.
    fn add_failed(&mut self, e: AddError, cx: &mut Context<Self>) {
        match e {
            AddError::Open(key) => { self.folded_tops.remove(&key); cx.notify(); }
            AddError::TooBroad => self.show_toast_kind(ToastKind::Error, tr("请分别添加文稿、桌面等文件夹", "Add Documents, Desktop and other folders one at a time"), cx),
            AddError::System => self.show_toast_kind(ToastKind::Error, tr("请添加存放笔记的文件夹", "Add the folder your notes are in"), cx),
            AddError::Other(e) => self.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("添加文件夹失败", "Adding the folder failed")).description(crate::settings::diagnostic(&e)), cx),
        }
    }

    /// What this window shows from top-level folder `key` closes, the open document saved
    /// first; false while that save waits (`then` runs once it is done).
    fn leave_folder(&mut self, key: &str, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> bool {
        let inside = |w: &Self, id: &Option<String>| id.as_deref().is_some_and(|id| w.store.top_of(id).as_deref() == Some(key));
        if inside(self, &self.current) {
            if !self.save_before(cx, then) { return false; }
            self.current = None;
            self.editor = None;
            self.editor_sub = None;
            if self.view == View::Doc { self.view = View::Default; }
        }
        if inside(self, &self.folder_current) {
            self.folder_current = None;
            if self.view == View::Folder { self.view = View::Default; }
        }
        cx.notify();
        true
    }

    /// 从侧栏移除: the top-level folder leaves the sidebar; its folder stays as it is.
    pub(crate) fn remove_folder(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let retry = key.to_string();
        if !self.leave_folder(key, cx, move |w, window, cx| w.remove_folder(&retry, window, cx)) { return; }
        let _ = window;
        if let Err(e) = self.store.remove_folder(key) { self.show_toast_kind(ToastKind::Error, &crate::settings::diagnostic(&e.to_string()), cx); }
        else {
            #[cfg(mobile)]
            if crate::qingyu::QingYu::view(cx).folder.as_ref().is_some_and(|f| f.key == key) { crate::qingyu::QingYu::unbind_folder(cx); }
        }
        cx.defer(crate::settings::top_switched);
        self.entries.set(self.store.list());
        self.trash = self.store.list_trash();
        self.sort();
        cx.notify();
    }

    /// The rows again after top-level folders came or went outside this window.
    fn folders_relisted(&mut self, entries: crate::shared_store::Rows, cx: &mut Context<Self>) {
        self.entries.set(entries);
        self.trash = self.store.list_trash();
        self.sort();
        cx.notify();
    }

    /// 重命名 a top-level folder: its folder on disk takes `name` (2.11). The open
    /// document is saved first; ids stay, so it stays open. That is one rename
    /// of one folder, made here: nothing inside is rewritten, and the library
    /// must not be reached at the old path meanwhile. Its rows take the name
    /// at once (paths inside are as they were); listing it again is left to
    /// the background. On failure the name stays as it was, a toast says why
    /// and the row is back in its field with what was typed.
    pub(crate) fn rename_folder_top(&mut self, key: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (k, n) = (key.to_string(), name.to_string());
        if !self.save_before(cx, move |w, window, cx| w.rename_folder_top(&k, &n, window, cx)) { return; }
        self.flush_view_state();
        // Queued moves and renames name pages by id, but are written under the folder's path.
        self.settle_tree_writes(cx);
        for peer in Self::other_workspaces(cx) { peer.update(cx, |w, cx| w.settle_tree_writes(cx)); }
        match self.store.rename_folder_top(key, name) {
            Ok(path) => {
                // A synced folder syncs on at its new place (its threads watched the old one).
                crate::cloud::Cloud::moved(key, &path, cx);
                self.top_renamed(key, cx);
                #[cfg(mobile)]
                if crate::qingyu::QingYu::view(cx).folder.as_ref().is_some_and(|f| f.key == key)
                    && let Some(path) = self.store.top_path(key)
                {
                    crate::qingyu::QingYu::bind_folder(key.to_string(), self.folder_name(key), path, cx);
                }
                // Every window shows the top-level folder by its new name.
                let me = window.window_handle().window_id();
                for h in cx.windows().into_iter().filter(|w| w.window_id() != me).filter_map(|w| w.downcast::<Workspace>()) {
                    let _ = h.update(cx, |ws, _, cx| ws.top_renamed(key, cx));
                }
            }
            Err(e) => {
                let msg = match e {
                    RenameError::Taken(n) => crate::localized_format!("已经有一个叫「{}」的文件夹", "There is already a folder named “{}”", n),
                    RenameError::Empty => tr("请输入文件夹名", "Enter a folder name").to_string(),
                    RenameError::Denied => tr("改名需要这个文件夹的写入权限", "Renaming needs write access to this folder").to_string(),
                    RenameError::Unavailable | RenameError::Fixed => tr("这个文件夹的名字是固定的", "This folder's name is fixed").to_string(),
                    RenameError::Other(e) => crate::localized_format!("文件夹改名失败：{}", "Renaming the folder failed: {}", crate::settings::diagnostic(&e)),
                };
                self.show_toast_kind(ToastKind::Error, &msg, cx);
                let row = crate::shared_store::top_row(key);
                if self.rename.is_none() && self.entries.iter().any(|e| e.id == row) {
                    self.start_rename(&row, window, cx);
                    if let Some(field) = self.rename.as_ref().map(|r| r.field.clone()) { field.update(cx, |f, cx| { f.set_text(name, cx); f.select_all_text(cx); }); }
                }
            }
        }
        cx.notify();
    }

    /// Top-level folder `key` has a new name on disk: its row says so now.
    /// Top-level folders taken off the sidebar or put back with a folder of another (deleted
    /// through the one holding them, 撤销): every window's rows again; one showing a page or
    /// folder of a top-level folder no longer open leaves it.
    pub(crate) fn tops_changed(&mut self, cx: &mut Context<Self>) {
        self.left_tops(cx);
        for peer in Self::other_workspaces(cx) { peer.update(cx, |w, cx| w.left_tops(cx)); }
        cx.defer(crate::settings::top_switched);
    }

    fn left_tops(&mut self, cx: &mut Context<Self>) {
        let gone = |w: &Self, id: &Option<String>| id.as_deref().is_some_and(|id| w.store.top_of(id).is_none_or(|k| w.store.top_path(&k).is_none()));
        if gone(self, &self.current) { self.current = None; self.editor = None; self.editor_sub = None; self.unsaved = false; self.save_task = None; if self.view == View::Doc { self.view = View::Default; } }
        if gone(self, &self.folder_current) { self.folder_current = None; if self.view == View::Folder { self.view = View::Default; } }
        self.entries.set(self.store.listed_rows());
        self.trash = self.store.list_trash();
        self.sort();
        cx.notify();
    }

    /// Top-level folders whose own folder was renamed or moved through the one holding them
    /// (`SharedStore::follow`): every window shows them by their new name.
    pub(crate) fn tops_moved(&mut self, cx: &mut Context<Self>) {
        for k in self.store.take_moved() {
            self.top_renamed(&k, cx);
            for peer in Self::other_workspaces(cx) { peer.update(cx, |w, cx| w.top_renamed(&k, cx)); }
        }
    }

    pub(crate) fn top_renamed(&mut self, key: &str, cx: &mut Context<Self>) {
        let row = crate::shared_store::top_row(key);
        if let Some(name) = self.store.top_folders().into_iter().find(|r| r.0 == key).map(|r| r.1) && let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == row) {
            e.meta.folder = Some(name.clone());
            e.title = name;
        }
        self.sort();
        if !self.store.file_task_busy() && !self.store.loading() { self.relist(vec![key.to_string()], cx); }
        cx.notify();
    }

    /// The "…" menu of a top-level folder's row (two or more top-level folders).
    pub(crate) fn top_row_menu(&self, key: &str, m: RowMenu, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let row = |id: &'static str, glyph: &'static str, label: &'static str| crate::design::MenuItem::new(id).icon(glyph).label(label);
        let pos = m.pos;
        let open = self.store.top_folders().into_iter().find(|r| r.0 == key);
        let (name, path, missing) = open.map(|r| (r.1, r.2, r.3.is_some())).unwrap_or_default();
        let (doc, folder, rename, k1, k2, k3, top_row, win, cm) = (m.id.clone(), m.id.clone(), m.id.clone(), key.to_string(), key.to_string(), key.to_string(), m.id.clone(), m.id.clone(), m.id.clone());
        // from its page's header "…": 批量管理 over that page, as its header's own button did
        let page = m.from.as_deref() == Some(crate::folder_page::header::TB_MORE);
        let sub = crate::folder_page::row_sort_sub();
        let mut menu = crate::design::Popover::new("top-row-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, ev: &MouseDownEvent, _, cx| { if crate::folder_page::in_sort_sub(ev.position) { return } w.row_menu = None; cx.notify(); }))
            .on_mouse_move(self.sort_sub_shut(sub.clone(), cx))
            .keyboard(crate::docmenu::on_ws(cx, |w, cx| { w.row_menu = None; cx.notify(); }));
        if missing {
            menu = menu.child(row("rr-retry", "folder", tr("重新查找", "Look again")).on_click(cx.listener(move |w, _, _, cx| {
                w.row_menu = None;
                w.store.retry_folder(&k1);
                w.entries.set(w.store.list());
                w.sort();
                cx.notify();
            })));
        } else {
            // As a folder's: its "…" (the sidebar row's, its page's) only manages it, 新建 is its "+"; a
            // right-click still creates straight from the menu, the 快捷新建 type as ⌘N does (a Markdown
            // default made 文档 here before, a report from 小红书, 2026-12-03).
            let create = m.from.is_none();
            menu = menu.when(create, |menu| menu
                .child(row("rr-new-doc", "doc", tr("新建文档", "New document")).on_click(cx.listener(move |w, _, window, cx| { w.row_menu = None; let md = w.quick_markdown(Some(&doc)); w.create_doc(md, Some(doc.clone()), window, cx); })))
                .child(row("rr-new-folder", "folder", tr("新建文件夹", "New folder")).on_click(cx.listener(move |w, _, window, cx| { w.row_menu = None; w.new_folder(Some(folder.clone()), window, cx); }))))
                // 批量管理 lives here, one top-level folder at a time: its rows check, the others don't.
                .child(row("rr-batch", "batch", crate::settings::text("批量管理")).on_click(cx.listener(move |w, _, _, cx| {
                    w.row_menu = None;
                    w.batch = Some(vec![]);
                    w.folder_page.view_menu = false;
                    if page { w.batch_top = None } else { w.batch_top = Some(k3.clone()); w.expanded.insert(top_row.clone()); }
                    cx.notify();
                })))
                // as a folder's: its page in a window of its own
                .when(!cfg!(any(target_family = "wasm", mobile)), |m| m.child(row("rr-window", "copy", crate::settings::text("在新窗口中打开")).on_click(cx.listener(move |w, _, window, cx| w.open_in_new_window(win.clone(), window, cx)))))
                // 所有评论 in it (comments.md 6)
                .child(row("rr-comments", "comment", tr("查看评论", "Comments")).on_click(cx.listener(move |w, _, window, cx| w.open_comments_page(Some(cm.clone()), window, cx))))
                // A top-level folder is the folder on disk, not a name for it (#561).
                .when(self.store.can_rename_folder_top(key), |m| m.child(row("rr-rename", "pen-line", tr("重命名", "Rename")).description(tr("改的是磁盘上的文件夹", "Renames the folder on disk")).on_click(cx.listener(move |w, _, window, cx| { w.row_menu = None; w.start_rename(&rename.clone(), window, cx); }))))
                // A folder the system names, or a preview's own: in sight, greyed, saying why.
                .when(self.store.folder_top_keeps_name(key), |m| m.child(row("rr-rename", "pen-line", tr("重命名", "Rename")).disabled(true).description(tr("这个文件夹保持原名", "This folder keeps its name"))))
                // 文件夹级排序: how its top level sorts, as a folder's row has it
                .child(self.folder_sort_row("rr-sort", crate::settings::text("排序"), m.sub && !missing, sub.clone(), cx))
                .when(can_reveal(), |m| m.child(row("rr-reveal", "folder", show_in_files()).on_click(cx.listener(move |w, _, _, cx| { w.row_menu = None; cx.reveal_path(&path); cx.notify(); }))))
                // the top-level folder itself: no path from it to copy
                .children(crate::copy_path::items(&m.id, false, cx))
                .child(crate::design::MenuSeparator::new());

        }
        // 移动端已绑定轻羽云的文件夹在菜单里提供「解绑轻羽云」
        #[cfg(mobile)]
        if crate::qingyu::QingYu::view(cx).folder.as_ref().is_some_and(|f| f.key == key) {
            menu = menu.child(row("rr-qy-unbind", "cloud-slash", tr("解绑轻羽云", "Unbind QingYu Cloud")).on_click(cx.listener(|w, _, _, cx| {
                w.row_menu = None;
                crate::qingyu::QingYu::unbind_folder(cx);
                cx.notify();
            })));
        }
        // In single-workspace mode the only library stays in the sidebar (changed in Settings › Storage);
        // a phone's synced folder leaves only by 从云端删除 (above).
        let held = single_workspace() || (crate::cloud::sync_first() && cx.try_global::<crate::cloud::Cloud>().is_some_and(|_| crate::cloud::Cloud::folder(key, cx).is_some()));
        menu = menu.when(!held, |menu| menu.child(row("rr-remove", "x", tr("从侧栏移除", "Remove from sidebar")).on_click(cx.listener(move |w, _, _, cx| {
            w.row_menu = None;
            w.confirm = Some(crate::app::Confirm::RemoveFolder(k2.clone(), name.clone()));
            cx.notify();
        }))));
        let room = if m.from.is_some() { crate::design::room(pos, m.corner) } else { crate::design::window_room() };
        let mut out = vec![deferred(anchored().anchor(m.corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu.fit(room))).with_priority(2).into_any_element()];
        out.extend(self.folder_sort_sub(&m.id, m.sub && !missing, sub, cx));
        out
    }

    /// The sidebar with no top-level folder open: a way to open one (a new one is made in the open panel).
    pub(crate) fn empty_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, label: &'static str| crate::design::MenuItem::new(id).label(label);
        // iOS holds the account's cloud folders: they come down by themselves, not from a folder picked here.
        if crate::cloud::sync_first() {
            return div().flex().flex_col().gap(px(2.)).px(px(4.)).pt(px(12.))
                .child(div().px(px(8.)).pb(px(6.)).text_size(px(crate::theme::ui_font())).line_height(px(crate::theme::ui_font() + 7.)).text_color(Theme::text_caption())
                    .child({
                        // None anywhere (the account answered, nothing in the cloud either): make the first one here.
                        let s = crate::cloud::Cloud::status(cx);
                        if s.usage.is_some() && s.elsewhere.is_empty() { tr("新建一个文件夹开始写。它会同步到云端，在电脑上的轻羽里也能打开。", "Make a folder to start writing. It syncs to the cloud, and opens in QingYu on your computer too.") }
                        else { tr("你的文件夹会自动同步到这台设备，到了就出现在这里。", "Your folders sync to this device by themselves and show up here once they arrive.") }
                    }))
                .child(button("empty-cloud-new", tr("新建文件夹", "New Folder")).on_click(cx.listener(|w, _, window, cx| { w.sidebar_open = false; w.new_cloud_folder(window, cx); })));
        }
        div().flex().flex_col().gap(px(2.)).px(px(4.)).pt(px(12.))
            .child(div().px(px(8.)).pb(px(6.)).text_size(px(crate::theme::ui_font())).line_height(px(crate::theme::ui_font() + 7.)).text_color(Theme::text_caption())
                .child(tr("还没有打开任何文件夹。笔记就是文件夹里的文件。", "No folder is open yet. Your notes are the files in a folder.")))
            .child(button("empty-open", Self::add_folder_label()).on_click(cx.listener(|w, _, window, cx| w.open_folder_dialog(window, cx))))
    }

    /// The main area with no top-level folder open (2.8), centred: what to do first.
    pub(crate) fn empty_main(&self, cx: &mut Context<Self>) -> Div {
        div().flex_1().flex().flex_col().items_center().justify_center().pb(px(64.))
            .child(img(crate::trash::illus_for("illus/empty-list.svg")).size(px(120.)))
            .child(div().mt(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(Theme::text_caption()).child(tr("还没有打开任何文件夹。笔记就是文件夹里的文件。", "No folder is open yet. Your notes are the files in a folder.")))
            .child(div().mt(px(20.)).flex().gap(px(8.))
                .child(crate::design::Button::primary("empty-main-open").label(Self::add_folder_label()).on_click(cx.listener(|w, _, window, cx| w.open_folder_dialog(window, cx)))))
    }

    /// What the top of the tree is called where nothing names a top-level folder: the
    /// one top-level folder's folder name, else the top-level folder in front's.
    pub(crate) fn front_top_name(&self) -> String {
        let tops = self.store.top_folders();
        let key = if tops.len() == 1 { Some(tops[0].0.clone()) } else { self.store.active_top() };
        key.and_then(|k| tops.into_iter().find(|r| r.0 == k)).map(|r| r.1).unwrap_or_else(|| tr("我的文档", "My documents").to_string())
    }

    /// What top-level folder `key` is called: its folder's name.
    pub(crate) fn folder_name(&self, key: &str) -> String {
        self.store.top_folders().into_iter().find(|r| r.0 == key).map(|r| r.1).unwrap_or_default()
    }

}

fn switch_workspace(dir: PathBuf, origin: WindowHandle<Workspace>, cx: &mut App) {
    let store = cx.global::<crate::shared_store::SharedStore>().clone();
    let tell = |message: &str, cx: &mut App| {
        let _ = origin.update(cx, |w, _, cx| w.show_toast_kind(ToastKind::Error, message, cx));
    };
    if store.workspace_busy() {
        tell(tr("笔记库正在处理文件，请稍后再试", "The library is processing files. Try again shortly."), cx);
        return;
    }
    let dir = match store.check_folder(&dir) {
        Ok(dir) => dir,
        Err(AddError::Open(_)) => return,
        Err(e) => { let _ = origin.update(cx, |w, _, cx| w.add_failed(e, cx)); return; }
    };
    let windows: Vec<_> = cx.windows().into_iter().filter_map(|h| h.downcast::<Workspace>()).collect();
    let mut saved = true;
    for h in &windows {
        saved &= h.update(cx, |w, _, cx| {
            if !w.save_before(cx, |_, _, _| {}) { return false; }
            w.settle_tree_writes(cx);
            let view = w.view.clone();
            if w.view == View::Settings { w.view = w.settings_from.clone(); }
            w.save_tabs();
            w.view = view;
            w.flush_view_state();
            if let Some(id) = &w.current { w.store.forget_loaded(id); }
            for id in w.tabs.parked_pages() { w.store.forget_loaded(&id); }
            true
        }).unwrap_or(true);
    }
    if !saved { return; }
    if !crate::table::flush_all(cx) {
        tell(tr("有数据库尚未保存，无法切换笔记库", "A database could not be saved. The library was not changed."), cx);
        return;
    }
    if let Err(e) = store.switch_workspace(&dir) {
        tell(&crate::localized_format!("无法切换笔记库：{}", "Could not change the note library: {}", crate::settings::diagnostic(&e.to_string())), cx);
        return;
    }
    #[cfg(not(target_family = "wasm"))]
    if let Some((key, name, path, _)) = store.top_folders().into_iter().find(|(_, _, _, err)| err.is_none()) {
        crate::qingyu::QingYu::set_workspace(key, name, path, cx);
    }

    // Discard old editors before any new window opens a note. Workspaces can contain the same IDs.
    for h in &windows {
        let _ = h.update(cx, |w, _, _| { w.current = None; w.editor = None; w.editor_sub = None; w.tabs = Default::default(); });
    }
    if cx.has_global::<crate::loading::Load>() { cx.remove_global::<crate::loading::Load>(); }
    crate::settings::top_switched(cx);
    for h in windows {
        let _ = h.update(cx, |w, window, cx| {
            let requested = h.window_id() == origin.window_id();
            if !requested && w.frame != crate::quick_note::Frame::Main { window.remove_window(); return; }
            let sync = w.view == View::Settings && w.settings_page == crate::settings::Page::Sync;
            #[cfg(not(target_family = "wasm"))]
            let sync_tab = w.qingyu.tab;
            window.replace_root(cx, |window, cx| {
                let mut next = Workspace::new(window, cx);
                #[cfg(not(target_family = "wasm"))]
                {
                    next.qingyu.tab = sync_tab;
                    if sync_tab == Some(crate::qingyu::ui::SyncTab::CustomS3) { next.open_s3_tab(cx); }
                }
                if sync { next.open_settings(crate::settings::Page::Sync, cx); }
                next
            });
        });
    }
}

/// The sidebar follows `folders.json`: a top-level folder another program (`quiet folders
/// add` / `remove`) put on the list or took off it comes into every window or leaves it
/// within a couple of seconds, as if added or removed here. The list is read off the main
/// thread; a test run's fixed list (`QUIET_MD_HOME`) follows nothing.
pub(crate) fn follow_folder_list(cx: &mut App) {
    if single_workspace() { return }
    if cfg!(target_family = "wasm") && !fdl_core::top_folders::web_listed() { return }
    // #497: read when the system says its folder changed (`disk_watch`); where it can't say, every
    // couple of seconds as before. A look put off (a write on its way) is retried as soon.
    let mut watch = crate::disk_watch::Watch::default();
    let mut retry = false;
    cx.spawn(async move |cx| loop {
        if let Some(dir) = fdl_core::top_folders::TopFolders::list_file().parent() { watch.follow(vec![crate::disk_watch::Target { path: dir.to_path_buf(), deep: false }]); }
        watch.wait((retry || !watch.covers()).then_some(std::time::Duration::from_secs(2)), cx.background_executor()).await;
        retry = false;
        let Some(now) = cx.background_executor().spawn(async { fdl_core::top_folders::TopFolders::listed_now() }).await else { continue };
        cx.update(|cx| {
            let _s = crate::devtools::span("folders-json");
            let mut store = cx.global::<crate::shared_store::SharedStore>().clone();
            if store.file_task_busy() || store.loading() { retry = true; return }
            let (added, removed) = store.changed_elsewhere(&now);
            if added.is_empty() && removed.is_empty() { return }
            let windows: Vec<WindowHandle<Workspace>> = cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()).collect();
            crate::logging::write(&format!("folders.json changed elsewhere: {} added, {} removed", added.len(), removed.len()));
            // Added first: taking one off writes the list, which must still hold them.
            let added = store.adopt_folders(added);
            let mut gone = false;
            for k in &removed {
                // Every window lets go of what it shows from there (saved first; the next look retries meanwhile).
                let left: Vec<bool> = windows.iter().map(|h| h.update(cx, |w, _, cx| w.leave_folder(k, cx, |_, _, _| {})).unwrap_or(true)).collect();
                if !left.iter().all(|l| *l) { crate::logging::write(&format!("folders.json: {k} waits for a window ({left:?})")); retry = true; continue }
                if let Err(e) = store.remove_folder(k) { crate::logging::write(&format!("folders.json: could not remove {k}: {e:#}")); }
                gone = true;
            }
            if gone {
                let entries = store.list();
                for h in &windows { let _ = h.update(cx, |w, _, cx| w.folders_relisted(entries.clone(), cx)); }
            }
            // Listed as a folder added here is: at once when quick, else every window takes it when done.
            for k in added {
                if let Some(entries) = crate::loading::begin_added(&mut store, &k, cx) {
                    for h in &windows { let _ = h.update(cx, |w, _, cx| w.folders_relisted(entries.clone(), cx)); }
                }
            }
            crate::settings::top_switched(cx);
        });
    }).detach();
}

#[cfg(test)]
mod tests {
    /// What `Confirm::AddFolder` says, by its Chinese key.
    const TEXTS: [&str; 4] = ["添加「{}」？", "这个文件夹里有 {} 多个文件。", "轻羽只显示其中的 Markdown 文件和轻羽文档，不进入依赖、构建产物和 .gitignore 忽略的文件夹；添加后，文件夹里会多一个隐藏的 .quiet 文件夹。", "添加"];

    #[test]
    fn every_language_asks_before_adding_a_big_folder() {
        for l in crate::settings::Lang::ALL.into_iter().filter(|l| !matches!(l, crate::settings::Lang::Zh | crate::settings::Lang::En)) {
            for k in TEXTS { assert!(crate::l10n::get(l, k).is_some(), "{l:?}: {k}"); }
        }
    }
}
