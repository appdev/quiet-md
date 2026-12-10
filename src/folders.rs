use crate::app::{HEADER_H, View, Workspace};
use crate::design::Pointer;
use crate::settings::{display_title, tr};
use crate::ui::{TipExt, TitleBarExt, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};

/// What a 新建 row makes.
#[derive(Clone, Copy)]
enum Make { Doc, Markdown, Table, Board, Folder }

/// The 新建 menu's keyboard and its 导入 submenu (`render_create_menu`), afresh each time it opens.
#[derive(Default)]
pub(crate) struct CreateNav {
    /// 导入's submenu is open.
    sub: bool,
    /// The keyboard's row in the menu (the last is 导入), and in the submenu.
    sel: Option<usize>,
    sub_sel: Option<usize>,
    /// Where the 导入 row and the submenu were last painted.
    row: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    sub_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// The menu has the keys while it is open (Radix focuses `DropdownMenuContent`), then hands them back.
    focus: Option<FocusHandle>,
    back: Option<FocusHandle>,
}

impl Workspace {
    /// 新建文档/Markdown under `parent` (None = top level), opened and focused.
    /// `markdown` picks the on-disk format; the choice is remembered for ⌘N.
    pub(crate) fn create_doc(&mut self, markdown: bool, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.create_titled(markdown, parent, String::new(), window, cx);
    }

    /// `create_doc` with `title` already written in (a 快速笔记's 名称格式).
    pub(crate) fn create_titled(&mut self, markdown: bool, parent: Option<String>, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.create_menu = None;
        // A 快速笔记 window's own note is written as always; it needs no list.
        if !self.quick_note && self.still_loading(cx) { return }
        let (m, p, t) = (markdown, parent.clone(), title.clone());
        if !self.save_before(cx, move |w, window, cx| w.create_titled(m, p.clone(), t.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        let doc = crate::model::Document { title: crate::model::RichText::plain(title), ..Default::default() };
        let made = if parent.is_some() {
            // In a folder: written into that folder's top-level folder at once.
            if markdown { self.store.create_markdown_in(&doc, "", parent.as_deref()) } else { self.store.create_from_in(&doc, parent.as_deref()) }
        } else if markdown {
            self.store.create_markdown(&doc, "").and_then(|id| {
                if let Some(p) = &parent { self.store.set_parent(&id, Some(p))?; }
                Ok(id)
            })
        } else {
            self.store.create_from(&doc).and_then(|id| {
                if let Some(p) = &parent { self.store.set_parent(&id, Some(p))?; }
                Ok(id)
            })
        };
        match made {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort();
                self.reveal_in_tree(&id);
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
                if let Some(ed) = &self.editor { { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); } }
            }
            Err(e) => self.status = crate::app::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::settings::diagnostic(&e.to_string()))),
        }
        self.set_pref(|p| p.last_new = if markdown { "markdown" } else { "doc" }.into(), cx);
        self.remember_files(file_before, crate::settings::tr(if markdown { "新建 Markdown" } else { "新建文档" }, if markdown { "New Markdown" } else { "New document" }));
        cx.notify();
    }

    /// 新建 › 画板: a standalone `.excalidraw` file in `parent`, opened at once.
    pub(crate) fn create_board(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.create_menu = None;
        let p = parent.clone();
        if !self.save_before(cx, move |w, window, cx| w.create_board(p.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        match self.store.create_board_in(crate::settings::text("未命名画板"), &crate::whiteboard::Board::default(), parent.as_deref()) {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort();
                self.reveal_in_tree(&id);
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
            }
            Err(e) => self.status = crate::app::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::settings::diagnostic(&e.to_string()))),
        }
        self.remember_files(file_before, tr("新建画板", "New board"));
        cx.notify();
    }

    /// 新建 › 数据库: a standalone `.sqlite` file in `parent`, opened at once.
    pub(crate) fn create_table(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.create_menu = None;
        let p = parent.clone();
        if !self.save_before(cx, move |w, window, cx| w.create_table(p.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        match self.store.create_table_in(crate::settings::text("未命名数据库"), &crate::table::blank_base(), parent.as_deref()) {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort();
                self.reveal_in_tree(&id);
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
            }
            Err(e) => self.status = crate::app::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::settings::diagnostic(&e.to_string()))),
        }
        self.remember_files(file_before, tr("新建数据库", "New database"));
        cx.notify();
    }

    /// The 快捷新建 type for a document made under `parent`: Markdown in a
    /// folder where it is at home (`markdown_by_default`), as Settings say otherwise.
    pub(crate) fn quick_markdown(&self, parent: Option<&str>) -> bool {
        let dir = match parent.map(|p| (p, crate::shared_store::top_of_row(p))) {
            Some((_, Some(key))) => self.store.top_path(key),
            Some((p, None)) => self.store.folder_dir(Some(p)),
            None => self.store.folder_dir(None),
        };
        let synced = |d: &std::path::Path| cfg!(mobile) && d.ancestors().any(|p| p.join(".quiet/qingyu-target").is_file());
        crate::settings::quick_new_markdown_in(dir.is_some_and(|d| synced(&d) || fdl_core::markdown::markdown_by_default(&d)))
    }

    pub(crate) fn creation_parent(&self) -> Option<String> {
        if self.view == View::Folder { self.folder_current.clone() }
        // Beside the open page; beside its folder when it is the folder's 正文 (#357).
        else if self.view == View::Doc { self.current.as_ref().map(|id| self.row_of(id)).and_then(|id| self.entries.iter().find(|e| e.id == id)).and_then(|e| e.meta.parent.clone()) }
        else { None }
    }

    pub(crate) fn open_folder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A folder with a 正文 has no page of its own: it is that document (#357).
        if let Some(note) = self.entries.iter().find(|e| e.id == id).and_then(|e| e.note.clone()) { return self.try_open(&note, window, cx); }
        let target = id.to_string();
        if !self.save_before(cx, move |w, window, cx| { w.open_folder(&target, window, cx); }) { return false; }
        // 从文档回到它所在的文件夹：宫格里那张卡片接住缩回来的纸页
        let back_from = self.current.clone().filter(|d| self.view == View::Doc && self.entries.iter().any(|e| &e.id == d && e.meta.parent.as_deref() == Some(id)));
        let col = self.editor.as_ref().and_then(|e| e.read(cx).column_max());
        self.editor = None;
        // Left as when another page opens: what was written last stays a version (#488).
        if let Some(previous) = self.current.take() && self.document_peers(&previous, window, cx).is_empty() { self.store.forget_loaded(&previous); }
        if self.folder_current.as_deref() != Some(id) { self.reset_folder_scroll(); }
        // Shown again: what was opened in it sorts by its latest visit; the folder itself holds its place.
        crate::folder_page::release_visits(Some(id));
        self.hold_visit(id);
        if let Some(meta) = { let _s = crate::devtools::span("folder-touch"); self.store.touch(id) } && self.entries.iter().any(|e| e.id == id) {
            self.edit_rows_everywhere(cx, |rows| if let Some(entry) = rows.iter_mut().find(|e| e.id == id) { entry.meta = meta; });
        }
        self.schedule_view_state(cx);
        if self.manual_page_sort() { let _s = crate::devtools::span("manual-order"); self.prepare_manual_order(false, cx); }
        self.folder_current = Some(id.to_string());
        self.view = View::Folder;
        self.folder_page.open_anim = None;
        let grid = back_from.is_some() && !self.phone_pages(window) && self.page_view(id, &self.level_entries(Some(id)), cx) == Some(crate::masonry::PageView::Grid);
        self.folder_page.close_anim = back_from.filter(|_| grid).map(|d| {
            let mut anim = crate::folder_page::CardOpenAnim::new(&d, Bounds::default());
            if let Some(col) = col { anim.col = col; }
            anim
        });
        self.row_menu = None;
        self.create_menu = None;
        self.doc_menu = false;
        // The sidebar's folders stay as they are (#556); only a folder row's chevron folds it (`sidebar_click`, #623).
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    pub(crate) fn new_folder(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.new_named_folder(parent, None, window, cx);
    }

    pub(crate) fn new_named_folder(&mut self, parent: Option<String>, name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) { return }
        let file_before = self.store.track_file_changes();
        self.create_menu = None;
        match self.store.create_folder(name.unwrap_or_else(|| tr("未命名文件夹", "Untitled folder")), parent.as_deref()) {
            Ok(id) => {
                self.entries.set(self.store.list()); self.sort();
                if let Some(p) = parent { self.expanded.insert(p); }
                // Select and open the new folder (like 新建文档), then focus its name
                // field. open_folder focuses the pane, so start_rename must follow it.
                if self.open_folder(&id, window, cx) && name.is_none() {
                    self.start_rename(&id, window, cx);
                }
            }
            Err(e) => self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx),
        }
        self.remember_files(file_before, crate::settings::tr("新建文件夹", "New folder"));
        cx.notify();
    }

    pub(crate) fn render_create_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::design::{MenuItem, Popover, menu_w};
        let nav = &self.create_nav;
        let Some((parent, pos, _)) = self.create_menu.clone() else {
            // closed by a click or a key: the keys go back where they were (Radix returns focus)
            if let (Some(f), Some(back)) = (&nav.focus, &nav.back) && f.is_focused(window) { window.focus(back, cx); }
            return None;
        };
        // A header "+" sits at the right edge, so its menu hangs by its right edge.
        let header_new = ["create-folder", "doc-new"].iter().any(|k| self.folder_page.anchor(k).is_some_and(|b| crate::design::hang(b, crate::design::Align::End, None).0 == pos));
        // A phone's 新建 sits at the bottom right: its menu rises from it.
        let phone_new = self.folder_page.anchor("phone-new").is_some_and(|b| point(b.right(), b.top() - px(8.)) == pos);
        let corner = if header_new { Anchor::TopRight } else if phone_new { Anchor::BottomRight } else { Anchor::TopLeft };
        // Only a folder's "+" opens this menu (the sidebar's opens a folder straight away), and a page's
        // header's, which makes beside the page (at the top level when it has no folder) and opens a tab.
        let doc_new = self.create_menu.as_ref().is_some_and(|m| m.2 == "doc-new");
        let tab_row = self.create_tab_row();
        let parent = if doc_new { parent } else { Some(parent?) };
        let o = tab_row as usize;
        let (sel, sub, n) = (nav.sel, nav.sub, Self::create_list().len());
        let made = self.create_rows(parent.clone(), cx);
        // hovering 导入 opens its submenu, any other row shuts it (on the way to it, after the grace)
        let hover_sub = |open: bool| crate::design::sub_hover(cx.listener(move |w: &mut Workspace, hovered: &bool, _, cx| {
            if *hovered && w.create_nav.sub != open { w.create_nav.sub = open; w.create_nav.sub_sel = None; cx.notify(); }
        }));
        let (row_at, sub_at) = (nav.row.clone(), nav.sub_bounds.clone());
        if !sub { sub_at.set(None); }
        // The kinds to make, then one 导入 row whose submenu holds the ways to bring things in, into
        // the same place: the same rows each time it opens, whichever "+" opened it.
        let import = MenuItem::new("create-import")
            // the glyph in an 18pt slot, so its label lines up with the kinds' 18pt marks above
            .leading(div().flex_none().w(px(18.)).flex().justify_center().child(icon("import", 16., crate::design::color::foreground()))).label(tr("导入", "Import")).submenu(true).open(sub).selected(sel == Some(n + o))
            .child(canvas(move |b, _, _| row_at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
            .on_hover(hover_sub(true))
            .on_click(cx.listener(|w, _, _, cx| { w.create_nav.sub = true; cx.notify(); }));
        let focus = nav.focus.clone();
        let menu = Popover::new("create-items").menu().fit(crate::design::room(pos, corner)).w(px(menu_w::SM))
            .when_some(focus, |d, f| d.track_focus(&f))
            .on_key_down(cx.listener(|w, ev: &KeyDownEvent, window, cx| if w.create_menu_key(&ev.keystroke.key, window, cx) { cx.stop_propagation(); }))
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                if sub_at.get().is_none_or(|b| !b.contains(&ev.position)) { w.create_menu = None; cx.notify(); }
            }))
            // 新标签页 first, set apart from the kinds (Chrome's menu opens with New Tab)
            .when(tab_row, |m| m.child(MenuItem::new("create-new-tab")
                .leading(div().flex_none().w(px(18.)).flex().justify_center().child(icon("plus", 16., crate::design::color::foreground())))
                .label(tr("新标签页", "New Tab")).shortcut(crate::shortcuts::hint("tabs::NewTab", "⌘ + T")).selected(sel == Some(0))
                .on_hover(hover_sub(false))
                .on_click(cx.listener(|w, _, window, cx| { w.create_menu = None; w.new_tab(None, true, window, cx); cx.notify(); })))
                .child(crate::design::MenuSeparator::new()))
            .children(made.into_iter().enumerate().map(|(i, r)| r.selected(sel == Some(i + o)).on_hover(hover_sub(false))))
            .child(crate::design::MenuSeparator::new()).child(import);
        let mut out = div().child(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(3));
        // `DropdownMenuSubContent`: beside the menu, its first row level with 导入; on the left where the right has no room
        if let (true, Some(row)) = (sub, nav.row.get()) {
            let record = nav.sub_bounds.clone();
            let sub_sel = nav.sub_sel;
            let rows = self.import_items(parent, cx).into_iter().enumerate().map(|(i, r)| r.selected(sub_sel == Some(i)));
            let menu = Bounds::new(point(row.left() - px(crate::design::menu::PAD), row.top() - px(crate::design::menu::PAD)), size(px(menu_w::SM), px(0.)));
            out = out.child(deferred(crate::design::beside(menu, 4., false).child(
                Popover::new("create-import-menu").menu().submenu().w(px(menu_w::MD))
                    .child(canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                    .children(rows)
            )).with_priority(3));
        }
        Some(out.into_any_element())
    }

    /// Opens the 新建 menu `menu` (None shuts it), its keys its own while it is open.
    pub(crate) fn set_create_menu(&mut self, menu: Option<(Option<String>, Point<Pixels>, SharedString)>, window: &mut Window, cx: &mut Context<Self>) {
        self.create_menu = menu;
        let nav = &mut self.create_nav;
        (nav.sub, nav.sel, nav.sub_sel) = (false, None, None);
        if self.create_menu.is_some() {
            let f = nav.focus.get_or_insert_with(|| cx.focus_handle()).clone();
            if !f.is_focused(window) { nav.back = window.focused(cx); }
            window.focus(&f, cx);
        }
        cx.notify();
    }

    /// Shuts a row's menu, or the 新建 menu unless it has the keys (its own Esc shuts its submenu
    /// first): whether one was open.
    pub(crate) fn close_list_menus(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let create = self.create_menu.is_some() && !self.create_nav.focus.as_ref().is_some_and(|f| f.is_focused(window));
        // a row's menu with the keys shuts itself on Esc and gives the focus back (`Popover::keyboard`)
        let row = self.row_menu.is_some() && !crate::design::menu_has_focus(window);
        if !row && !create { return false; }
        if row { self.row_menu = None; }
        if create { self.create_menu = None; }
        cx.notify();
        true
    }

    /// The 新建 menu's keys (Radix's DropdownMenu): ↑ ↓ Home End move, ↩ or Space picks, → opens 导入's
    /// submenu, ← and Esc shut it, then Esc (or Tab) the menu.
    fn create_menu_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((parent, _, _)) = self.create_menu.clone() else { return false };
        let o = self.create_tab_row() as usize;
        let (n, m) = (Self::create_list().len() + o, crate::transfer::import_list().len());
        let step = |at: Option<usize>, len: usize| match key {
            "down" => Some(at.map_or(0, |i| (i + 1).min(len - 1))),
            "up" => Some(at.map_or(len - 1, |i| i.saturating_sub(1))),
            "home" => Some(0),
            _ => Some(len - 1),
        };
        let nav = &mut self.create_nav;
        match key {
            "up" | "down" | "home" | "end" => if nav.sub { nav.sub_sel = step(nav.sub_sel, m) } else { nav.sel = step(nav.sel, n + 1) },
            "right" if !nav.sub && nav.sel == Some(n) => (nav.sub, nav.sub_sel) = (true, Some(0)),
            "left" | "escape" if nav.sub => (nav.sub, nav.sub_sel, nav.sel) = (false, None, Some(n)),
            "escape" | "tab" => self.create_menu = None,
            "enter" | "space" => match (nav.sub, nav.sub_sel, nav.sel) {
                (true, Some(i), _) => { let pick = crate::transfer::import_list()[i].4; self.run_import(pick, parent, window, cx); }
                (false, _, Some(i)) if i == n => (nav.sub, nav.sub_sel) = (true, Some(0)),
                (false, _, Some(i)) if i < o => { self.create_menu = None; self.new_tab(None, true, window, cx); }
                (false, _, Some(i)) => { let make = Self::create_list()[i - o].3; self.make(make, parent, window, cx); }
                _ => {}
            },
            "left" | "right" => {}
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The 新建 menu opened from a page's header "+" leads with 新标签页 (where tabs are: not on a phone).
    fn create_tab_row(&self) -> bool { self.create_menu.as_ref().is_some_and(|m| m.2 == "doc-new") && self.tabs_on() }

    /// The kinds the 新建 menu makes, in order: id, illustration, label, what it makes.
    fn create_list() -> Vec<(&'static str, &'static str, &'static str, Make)> {
        vec![
            ("create-document", "doc", tr("文档", "Document"), Make::Doc),
            ("create-markdown", "markdown", "Markdown", Make::Markdown),
            // 数据库 above 画板 (the maintainer, 2026-11-25: the more finished of the two first).
            ("create-table", "datatable", crate::settings::text("数据库"), Make::Table),
            ("create-board", "board", crate::settings::text("画板"), Make::Board),
            ("create-folder", "folder", tr("文件夹", "Folder"), Make::Folder),
        ]
    }

    /// Makes `make` in `parent` (from a click or the keyboard).
    fn make(&mut self, make: Make, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        (self.row_menu, self.create_menu) = (None, None);
        match make {
            Make::Doc => self.create_doc(false, parent, window, cx),
            Make::Markdown => self.create_doc(true, parent, window, cx),
            Make::Table => self.create_table(parent, window, cx),
            Make::Board => self.create_board(parent, window, cx),
            Make::Folder => self.new_folder(parent, window, cx),
        }
    }

    /// 新建's rows, making things in `parent`.
    pub(crate) fn create_rows(&self, parent: Option<String>, cx: &mut Context<Self>) -> Vec<crate::design::MenuItem> {
        // each kind its own solid, coloured mark (assets/illus/kinds), so a glance tells them apart
        Self::create_list().into_iter().map(|(id, kind, label, make)| {
            let parent = parent.clone();
            crate::design::MenuItem::new(id).leading(img(format!("illus/kinds/{kind}.svg")).flex_none().size(px(18.))).label(label)
                .on_click(cx.listener(move |w, _, window, cx| w.make(make, parent.clone(), window, cx)))
        }).collect()
    }

    /// A folder's path from its top-level folder, as its page's header shows it.
    pub(crate) fn folder_crumbs(&self, id: &str, fold: bool, cx: &mut Context<Self>) -> Div {
        let id = id.to_string();
        let title = self.entries.iter().find(|e| e.id == id).map(|e| display_title(&e.title)).unwrap_or_else(|| tr("文件夹", "Folder").to_string());
        // 我的文档 › … › parent › this folder; a long path folds its middle into "…".
        let sep = || div().mx(px(3.)).flex_none().child(icon("chevron-right", 12., crate::ui::crumb_ink()));
        // A top-level folder's own row (two or more top-level folders) is the first crumb, by name.
        let path: Vec<_> = self.ancestors(&id).into_iter().filter(|e| crate::shared_store::top_of_row(&e.id).is_none()).collect();
        // a long path folds its middle into a "…" that opens the folded crumbs
        // `fold` (a tight header): every crumb between the top-level folder and this one folds.
        let (from, to) = if fold { (0, path.len()) } else { (1, path.len().saturating_sub(1)) };
        let folds = if fold { !path.is_empty() } else { path.len() > 2 };
        let mut more = folds.then(|| {
            let hidden: Vec<Crumb> = path[from..to].iter().map(|e| (display_title(&e.title), Some(e.id.clone()))).collect();
            self.crumb_more("folder-crumb-more", hidden, cx)
        });
        let link = |key: String, label: String, target: Option<String>| {
            // the ring goes round the box, so the clipping is the label's own
            crate::design::focus::focusable(div().id(SharedString::from(format!("folder-crumb-{key}"))).no_drag().flex_none().max_w(px(220.)).px(px(4.)).rounded(px(6.))
                .cursor_control()
                .text_color(crate::ui::crumb_ink()).hover(|s| s.text_color(crate::ui::crumb_page()))
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(label).optical())), 6.)
                .on_click(cx.listener(move |w, _, window, cx| match &target { Some(t) => w.open(t, window, cx), None => w.show_view(View::Default, cx) }))
        };
        // The path starts at its top-level folder, by that folder's name (W5).
        let root = self.entries.iter().find(|e| e.id == id).map(|e| e.top.clone()).unwrap_or_default();
        // The path starts at its top-level folder (W5).
        let first = link("top".into(), self.folder_name(&root), self.top_crumb(&root)).into_any_element();
        // A top-level folder's own page is the top-level folder: its name is the page's title, not a crumb before it.
        let own = crate::shared_store::top_of_row(&id).is_some();
        let mut crumbs = div().min_w_0().overflow_hidden().flex().items_center().text_size(px(crate::ui::CRUMB_SIZE)).line_height(px(20.)).when(!own, |d| d.child(first));
        for (i, e) in path.iter().enumerate() {
            if folds && i >= from && i < to {
                if let Some(m) = more.take() { crumbs = crumbs.child(sep()).child(m); }
                continue;
            }
            crumbs = crumbs.child(sep()).child(link(e.id.clone(), display_title(&e.title), Some(e.id.clone())));
        }
        crumbs.when(!own, |d| d.child(sep())).child(div().min_w_0().px(px(4.)).overflow_hidden().whitespace_nowrap().text_ellipsis()
            .text_color(crate::ui::crumb_page()).child(ui_text(title).optical()))
    }

    /// The folder shown when no page is picked (`View::Default`): the documents folder, else the first top-level folder.
    /// iOS: the top-level folder the window opens on (there is no page above them): the one read in
    /// last, else the first that syncs, else the default folder (`default_folder`).
    pub(crate) fn start_top(&self, cx: &App) -> Option<String> {
        let tops = self.store.shown_tops();
        let synced = |k: &str| cx.try_global::<crate::cloud::Cloud>().is_some_and(|_| crate::cloud::Cloud::folder(k, cx).is_some());
        let last = self.entries.iter().filter(|e| e.meta.opened > 0 && tops.iter().any(|t| t.0 == e.top)).max_by_key(|e| e.meta.opened).map(|e| e.top.clone());
        last.or_else(|| tops.iter().find(|t| synced(&t.0)).map(|t| t.0.clone())).map(|k| crate::shared_store::top_row(&k)).or_else(|| self.default_folder())
    }

    pub(crate) fn default_folder(&self) -> Option<String> {
        let tops = self.store.shown_tops();
        let docs = crate::store::Store::legacy_dir();
        tops.iter().find(|r| r.2 == docs).or(tops.first()).map(|r| crate::shared_store::top_row(&r.0))
    }

    /// A folder's page: one header row (the path on the left, the actions on
    /// the right), then its contents in the view picked.
    pub(crate) fn render_folder(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let id = self.folder_current.clone().unwrap_or_default();
        let header = self.topbar(&id, window, cx);
        let children = self.level_entries(Some(&id));
        // 瀑布流 lists the pictures too; until they are read it shows nothing rather than the wrong view
        let view = self.page_view(&id, &children, cx);
        // a phone's page (in 批量管理 here) has no 瀑布流
        if !self.phone(window) && view.is_none_or(|v| v == crate::masonry::PageView::Masonry) {
            let body = self.render_masonry(&id, &children, window, cx).unwrap_or_else(|| div().flex_1().into_any_element());
            return crate::app::glass_page(header, HEADER_H, Some(self.folder_page.masonry.scroll.clone()), body).into_any_element();
        }
        // 表格: the folder's pages as a 数据表, a column per property (`folder_table.rs`)
        if !self.phone(window) && view == Some(crate::masonry::PageView::Table) {
            let body = self.render_folder_table(&id, window, cx);
            return div().size_full().flex().flex_col().child(header).child(body).into_any_element();
        }
        // the grid scrolls right up to the header: its 8 above the cards is inside the list (`render_page_grid`),
        // not a band between, where a scrolling row was cut off 8 under the header
        // a phone's 批量管理 keeps the cards its page had (`shows_grid`)
        let grid = if self.phone(window) { self.shows_grid(window) } else { view == Some(crate::masonry::PageView::Grid) } && !children.is_empty();
        let body = if children.is_empty() && self.first_downloading(&id, cx) {
            // its folder still coming down (a first download): the grid's skeleton cards, not 还是空的
            let avail = (self.pane_w(window) - 48.).max(1.);
            let n = (((avail + 16.) / (200. + 16.)).floor() as usize).clamp(1, 6);
            let col_w = (avail - 16. * (n - 1) as f32) / n as f32;
            div().pt(px(HEADER_H + 8.)).px(px(24.)).child(self.skeleton_cards(n * 2, 0, n, col_w, col_w * 6. / 5., 16., window)).into_any_element()
        } else if children.is_empty() {
            crate::trash::empty_state("illus/empty-list.svg", tr("这个文件夹还是空的", "This folder is empty")).pt(px(HEADER_H)).into_any_element()
        } else if grid {
            let items = self.render_page_grid(&children, window, cx);
            self.page_keys(items, children.iter().map(|e| e.id.clone()).collect(), window, cx)
        } else {
            // 列表的表头跟着顶栏一起浮在玻璃上，行从两者底下滚过
            let (head, rows) = self.render_page_list(&children, crate::folder_page::LIST_TOP, cx);
            let top = div().flex_none().flex().flex_col().child(header).child(div().h(px(8.)).flex_none()).child(head);
            let rows = self.page_keys(rows, children.iter().map(|e| e.id.clone()).collect(), window, cx);
            return crate::app::glass_page(top, crate::folder_page::LIST_TOP, Some(self.folder_page.folder_list_scroll.0.borrow().base_handle.clone()), rows).into_any_element();
        };
        crate::app::glass_page(header, HEADER_H, grid.then(|| self.folder_page.folder_grid_scroll.0.borrow().base_handle.clone()), body).into_any_element()
    }

    pub(crate) fn folder_row_menu(&self, m: crate::app::RowMenu, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (doc, folder, rename, dup, mv, del, win, cm) = (m.id.clone(), m.id.clone(), m.id.clone(), m.id.clone(), m.id.clone(), m.id.clone(), m.id.clone(), m.id.clone());
        let row = |id: &'static str, glyph: &'static str, label: &'static str| crate::design::MenuItem::new(id).icon(glyph).label(label);
        let pos = m.pos;
        // The row's "…" only manages the folder (新建 is the "+" beside it); a
        // right-click still creates straight from the menu. The folder page's header "…"
        // is this same menu, its "+" the same 新建 menu.
        let create = m.from.is_none();
        // the page header's "…" leads with 批量管理 over the page (the header has no button of its own), as a
        // top-level folder's "…" does
        let page = m.from.as_deref() == Some(crate::folder_page::header::TB_MORE);
        let sub = crate::folder_page::row_sort_sub();
        let room = if m.from.is_some() { crate::design::room(pos, m.corner) } else { crate::design::window_room() };
        let menu = crate::design::Popover::new("folder-row-menu").menu().fit(room).w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, ev: &MouseDownEvent, _, cx| { if crate::folder_page::in_sort_sub(ev.position) { return } w.row_menu = None; cx.notify(); }))
            .on_mouse_move(self.sort_sub_shut(sub.clone(), cx))
            .keyboard(crate::docmenu::on_ws(cx, |w, cx| { w.row_menu = None; cx.notify(); }))
            .when(page, |d| d.child(row("fr-batch", "batch", crate::settings::text("批量管理"))
                .on_click(cx.listener(|w, _, _, cx| { w.row_menu = None; w.batch = Some(vec![]); w.batch_top = None; w.folder_page.view_menu = false; cx.notify(); }))))
            .when(create, |d| d
                .child(row("fr-new-doc", "doc", tr("新建文档", "New document")).on_click(cx.listener(move |w, _, window, cx| { w.row_menu = None; w.new_child(&doc, window, cx); })))
                .child(row("fr-new-folder", "folder", tr("新建文件夹", "New folder")).on_click(cx.listener(move |w, _, window, cx| { w.row_menu = None; w.new_folder(Some(folder.clone()), window, cx); }))))
            // as a page's row menu has it (after 新建, before the rest): its page in a window of its own
            .child(row("fr-tab", "plus", tr("在新标签页中打开", "Open in New Tab")).on_click(cx.listener({ let id = win.clone(); move |w, _, window, cx| { w.row_menu = None; w.open_in_new_tab(&id, true, window, cx) } })))
            .child(row("fr-side", "page-width", tr("在右侧打开", "Open to the Side")).on_click(cx.listener({ let id = win.clone(); move |w, _, window, cx| { w.row_menu = None; w.open_to_side(&id, window, cx) } })))
            .when(!cfg!(any(target_family = "wasm", mobile)), |d| d.child(row("fr-window", "copy", crate::settings::text("在新窗口中打开")).on_click(cx.listener(move |w, _, window, cx| w.open_in_new_window(win.clone(), window, cx)))))
            // 所有评论 under it (comments.md 6)
            .child(row("fr-comments", "comment", tr("查看评论", "Comments")).on_click(cx.listener(move |w, _, window, cx| w.open_comments_page(Some(cm.clone()), window, cx))))
            .child(row("fr-rename", "pen-line", tr("重命名", "Rename")).on_click(cx.listener(move |w, _, window, cx| w.start_rename(&rename, window, cx))))
            // the folder with everything in it, in the background, as a document's 创建副本 is
            .child(row("fr-copy", "copy", tr("创建副本", "Duplicate")).on_click(cx.listener(move |w, _, window, cx| w.duplicate_doc(&dup, window, cx))))
            .child(row("fr-move", "folder-input", tr("移动到", "Move to")).on_click(cx.listener(move |w, _, window, cx| w.open_move(vec![mv.clone()], window, cx))))
            // 文件夹级排序: how this folder sorts what is in it
            .child(self.folder_sort_row("fr-sort", crate::settings::text("排序"), m.sub, sub.clone(), cx))
            .when_some(self.store.folder_dir(Some(&m.id)).filter(|_| crate::local_folders::can_reveal()), |d, dir| d.child(row("fr-reveal", "folder", crate::local_folders::show_in_files()).on_click(cx.listener(move |w, _, _, cx| { w.row_menu = None; cx.reveal_path(&dir); cx.notify(); }))))
            .children(crate::copy_path::items(&m.id, true, cx))
            .child(row("fr-delete", "bin", tr("删除", "Delete")).destructive(true).on_click(cx.listener(move |w, _, _, cx| w.ask_delete(&del, cx))));
        let mut out = vec![deferred(anchored().anchor(m.corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(2).into_any_element()];
        out.extend(self.folder_sort_sub(&m.id, m.sub, sub, cx));
        out
    }
}

/// Where a breadcrumb goes: the default page (None), or a page or folder by id.
pub(crate) type Crumb = (String, Option<String>);

impl Workspace {
    /// A breadcrumb's "…" for the crumbs it folds (shadcn's BreadcrumbEllipsis): a click opens them
    /// as a menu hung from it; hovering shows the path.
    pub(crate) fn crumb_more(&self, key: &'static str, hidden: Vec<Crumb>, cx: &mut Context<Self>) -> crate::design::focus::Focusable {
        let path = hidden.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" / ");
        let open = self.crumb_menu.is_some();
        crate::design::focus::focusable(div().id(key).no_drag().relative().flex_none().size(px(20.)).flex().items_center().justify_center().rounded(px(4.)).cursor_control()
            .text_color(crate::ui::crumb_ink()).hover(|s| s.text_color(crate::ui::crumb_page())).when(open, |d| d.text_color(crate::ui::crumb_page()))
            .child(self.folder_page.track(key)).child("…")
            .when(!open, |d| d.tip(&path, None)), 4.)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |w, _: &ClickEvent, _, cx| {
                // hung from the measured "…", never the pointer
                let Some(b) = w.folder_page.anchor(key) else { return };
                let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, None);
                w.crumb_menu = if w.crumb_menu.is_some() { None } else { Some((hidden.clone(), pos, corner)) };
                cx.notify();
            }))
    }

    /// The menu of a breadcrumb's folded crumbs.
    pub(crate) fn render_crumb_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (items, pos, corner) = self.crumb_menu.clone()?;
        let menu = crate::design::Popover::new("crumb-menu").menu().fit(crate::design::room(pos, corner)).w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| { w.crumb_menu = None; cx.notify(); }))
            .keyboard(crate::docmenu::on_ws(cx, |w, cx| { w.crumb_menu = None; cx.notify(); }))
            .children(items.into_iter().enumerate().map(|(i, (label, target))| crate::design::MenuItem::new(("crumb-item", i)).label(label)
                .on_click(cx.listener(move |w, _, window, cx| {
                    w.crumb_menu = None;
                    match &target { Some(t) => { w.open(t, window, cx); } None => w.show_view(View::Default, cx) }
                    cx.notify();
                }))));
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(3).into_any_element())
    }

    /// Where a path's top-level folder crumb goes: its own page when it has one, else the default page.
    pub(crate) fn top_crumb(&self, key: &str) -> Option<String> {
        let row = crate::shared_store::top_row(key);
        self.entries.iter().any(|e| e.id == row).then_some(row)
    }
}
