//! A Markdown file opened on its own (打开文件…, the Finder's Open With, the Dock):
//! edited where it is in a window of its own, never listed in the library's sidebar, which
//! holds top-level folders only (folders opened the same way are `local_folders.rs`). That
//! window's own sidebar lists the files beside it (`render_folder_files`).
//! The library keeps an id for it, for 最近浏览 and so it opens as the same page.

use fdl_core::vfs::PathExt as _;
use fdl_core::app_url::is_link;
use crate::app::Workspace;
use crate::settings::tr;
use crate::ui::ToastKind;
use gpui::{prelude::FluentBuilder, *};
use std::path::PathBuf;

/// What 打开文件… offers: Markdown, edited in place.
pub const MARKDOWN_EXTS: [&str; 4] = ["md", "markdown", "mdown", "mdx"];

pub fn is_markdown_path(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| MARKDOWN_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// A file Quiet edits where it is, by the one list of what it opens
/// (`shown::LIBRARY_FILES`): Markdown. `Store::open_local` keeps a 本机文件 as
/// Markdown only: a DocxXML page's file is named by its title and its links and
/// pictures are read from the library, a 数据库 is found by its place there, and a
/// 画板 keeps its pictures there, so those are not opened in place.
pub fn opens_here(p: &std::path::Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).and_then(fdl_core::shown::kind_of_name).is_some_and(|(kind, markdown)| kind.is_doc() && markdown)
}

/// Markdown files to open: the system open panel, or a scripted answer.
fn pick(cx: &mut App) -> impl std::future::Future<Output = Option<Vec<PathBuf>>> + use<> {
    let picked = crate::devtools::take_pick();
    let extensions = Some(MARKDOWN_EXTS.iter().map(|e| SharedString::from(*e)).collect());
    let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(tr("打开", "Open").into()), extensions }));
    async move {
        match prompt {
            Some(p) => p.await.ok().and_then(Result::ok).flatten(),
            None => picked,
        }
    }
}

/// The files Quiet opens beside `file` in its folder (`opens_here`), by name, hidden ones left
/// out: what an `alone` window's sidebar lists, as 轻羽's document window does. Not its subfolders.
pub(crate) fn files_beside(file: &std::path::Path) -> Vec<PathBuf> {
    let Some(dir) = file.parent() else { return vec![] };
    let mut files: Vec<PathBuf> = dir.fs_read_dir().map(|it| it.filter_map(Result::ok).map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.')) && opens_here(p) && p.fs_is_file())
        .collect()).unwrap_or_default();
    files.sort_by_cached_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    files
}

impl Workspace {
    /// A file's window takes the main window's size, and opens with its own sidebar (`alone`).
    fn local_opener(&self, window: &Window) -> Option<crate::quick_note::Opener> { self.opener(window) }

    /// The folder of the file open here, read again when it changes or a second has gone by:
    /// a file made or removed beside it shows the next time the window draws.
    fn folder_files(&mut self) -> Option<(PathBuf, Vec<PathBuf>)> {
        let file = self.current.as_deref().and_then(|id| self.store.local_path(id))?;
        let dir = file.parent()?.to_path_buf();
        let fresh = self.folder_files.as_ref().is_some_and(|(d, at, _)| *d == dir && at.elapsed() < std::time::Duration::from_secs(1));
        if !fresh { self.folder_files = Some((dir, web_time::Instant::now(), files_beside(&file))); }
        self.folder_files.as_ref().map(|(_, _, list)| (file, list.clone()))
    }

    /// An `alone` window's sidebar: the folder's name, then each file in it Quiet opens; a click
    /// opens that file in this window (`quick_note::show_document`).
    pub(crate) fn render_folder_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use crate::sidebar::{ROW_H, ROW_GAP, ROW_ICON, ROW_R, SB_X};
        use crate::theme::{self, Theme};
        use crate::ui::{icon, ui_text};
        crate::devtools::rows_begin(window);
        let header = self.sidebar_header(None::<Div>, cx);
        let (file, files) = self.folder_files().unwrap_or_default();
        let name = file.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let drawer = self.drawer(window);
        let mut list = div().flex().flex_col().px(px(SB_X)).pb(px(8.))
            .child(div().h(px(crate::sidebar::SECTION_H)).pl(px(8.)).pt(px(crate::sidebar::SECTION_TOP)).flex().items_center()
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.))
                    .font_weight(FontWeight::SEMIBOLD).text_color(Theme::sidebar_section()).child(ui_text(name))));
        for (i, path) in files.into_iter().enumerate() {
            let on = path == file;
            let title = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            list = list.child(div().id(("folder-file", i)).h(px(ROW_H)).w_full().mb(px(ROW_GAP)).pl(px(6.)).rounded(px(ROW_R)).cursor_default()
                .flex().items_center()
                .when(on, |d| d.bg(Theme::sidebar_selected()))
                .when(!on, |d| d.hover(|s| s.bg(Theme::sidebar_hover())))
                .children(crate::devtools::row_probe(title.clone()))
                .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().child(icon("doc-md", ROW_ICON, Theme::icon())))
                .child(div().pl(px(9.)).flex_1().min_w_0().text_size(px(theme::ui_font())).line_height(px(ROW_H))
                    .overflow_hidden().whitespace_nowrap().text_ellipsis()
                    .text_color(if on { Theme::sidebar_text_on() } else { Theme::sidebar_text() })
                    .child(ui_text(title)))
                .on_click(cx.listener(move |w, _, window, cx| {
                    // a phone's drawer gets out of the way, as for a library row
                    if drawer { w.sidebar_open = false; }
                    if on { cx.notify(); return }
                    match w.store.open_local(&path) {
                        Ok(id) => {
                            w.entries.set(w.store.list());
                            w.sort();
                            // the window already showing it comes forward instead (`show_document`)
                            let elsewhere = cx.windows().iter().filter_map(|h| h.downcast::<Workspace>()).filter(|h| h.window_id() != window.window_handle().window_id())
                                .any(|h| h.read(cx).is_ok_and(|o| o.current.as_deref() == Some(id.as_str())));
                            if elsewhere { cx.defer(move |cx| crate::quick_note::show_document(id, None, cx)) } else { w.open(&id, window, cx) }
                        }
                        Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("打开文件失败", "Opening the file failed")).description(crate::settings::diagnostic(&e.to_string())), cx),
                    }
                })));
        }
        div().w(px(self.sidebar_w(window))).flex_none().h_full().flex().flex_col()
            .child(header)
            .child(div().id("folder-files").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.list_scroll).child(list)
                .child(crate::design::scroll::bar("folder-files", &self.list_scroll, 0.)))
            .into_any_element()
    }

    /// 打开文件…: pick Markdown files and open them in place.
    pub fn open_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        let paths = pick(cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = paths.await else { return };
            let _ = this.update_in(cx, |w, window, cx| w.open_paths(&paths, window, cx));
        })
        .detach();
    }

    /// Open Markdown files and folders where they are: a file outside the top-level
    /// folders in a window of its own, one inside them here; anything else is imported as before.
    pub fn open_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.iter().cloned().partition(|p| p.fs_is_dir());
        let (md, other): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|p| is_markdown_path(p));
        if !other.is_empty() { self.import_paths(&other, None, true, window, cx); }
        if !dirs.is_empty() { self.add_folders(&dirs, window, cx); }
        let (mut last, mut failed) = (None, false);
        for p in &md {
            match self.store.open_local(p) {
                Ok(id) => last = Some(id),
                Err(e) => {
                    failed = true;
                    self.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("打开文件失败", "Opening the file failed")).description(crate::settings::diagnostic(&e.to_string())), cx);
                }
            }
        }
        self.entries.set(self.store.list());
        self.sort();
        let outside = last.as_ref().is_some_and(|id| self.entries.iter().any(|e| e.id == *id && e.meta.local()));
        // Opened unseen for these files (#523): with nothing but files from outside the library it
        // closes once theirs is up; anything it should show (a library page, a folder, an import, a
        // failure's message) brings it into view.
        let unseen = std::mem::take(&mut self.for_files);
        let close = (unseen && outside && !failed && dirs.is_empty() && other.is_empty()).then(|| window.window_handle());
        if unseen && close.is_none() { if crate::devtools::scripted() { crate::devtools::start(window, cx) } else { window.activate_window(); } }
        if let Some(id) = last {
            if outside {
                // This window is being updated: the others are looked through once it is done.
                let mut opener = self.local_opener(window);
                // Never shown, this window has no size to lend (Windows places a window only when it
                // shows): the file's window takes the one such a window last had, else the main window's (#572).
                if unseen && let Some(o) = &mut opener { let s = crate::quick_note::document_window_size(cx); o.size = [f32::from(s.width), f32::from(s.height)]; }
                cx.defer(move |cx| {
                    // The unseen window may show this page itself (the last one read, reopened):
                    // it is going, so the page gets a window of its own regardless.
                    if close.is_some() { crate::quick_note::open_document(Some(id), opener, cx) } else { crate::quick_note::show_document(id, opener, cx) }
                    if let Some(h) = close { let _ = h.update(cx, |_, window, _| window.remove_window()); }
                });
            } else if self.alone {
                // a window for a file alone holds only that file: a page of the library gets its own
                cx.defer(move |cx| crate::quick_note::show_document(id, None, cx));
            } else {
                // a page of the library opens here: this window comes forward for it
                if !unseen && !crate::devtools::scripted() { window.activate_window(); }
                self.open(&id, window, cx);
            }
        }
        // a folder or an import shows here too
        if !unseen && !crate::devtools::scripted() && (!dirs.is_empty() || !other.is_empty() || failed) { window.activate_window(); }
        cx.notify();
    }

    /// An attachment Quiet edits (`opens_here`): opened where it is like
    /// 打开文件…, in a window of its own, or the window already showing it.
    pub(crate) fn open_in_own_window(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        match self.store.open_local(path) {
            Ok(id) => {
                self.entries.set(self.store.list());
                self.sort();
                // This window is being updated: the others are looked through once it is done.
                let opener = self.local_opener(window);
                cx.defer(move |cx| crate::quick_note::show_document(id, opener, cx));
            }
            Err(e) => self.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("打开文件失败", "Opening the file failed")).description(crate::settings::diagnostic(&e.to_string())), cx),
        }
        cx.notify();
    }

    /// A `qingyumd://` link another program handed over (`quiet open`): what it names is
    /// shown here, or a toast says why not. Device links go to the sync sign-in flow.
    pub(crate) fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        use fdl_core::app_url::Target;
        if !url.contains("qingyu-link") && !url.contains("code=") && !url.contains("share=") { crate::logging::write(&format!("link {url}")); }
        let missing = |w: &mut Self, msg: &str, cx: &mut Context<Self>| { w.show_toast_kind(ToastKind::Error, msg, cx); cx.notify(); };
        match Target::parse(url) {
            Err(e) => missing(self, &crate::localized_format!("无法打开链接：{}", "Could not open the link: {}", e), cx),
            Ok(Target::Doc { doc, block, comment, .. }) => {
                // By id, which is unique across the top-level folders (W14).
                if !self.entries.iter().any(|e| e.id == doc && e.meta.folder.is_none()) { return missing(self, tr("找不到这篇文档：它可能已被移走或删除，或者所在的文件夹不在侧栏里", "Document not found: it may have been moved or deleted, or its folder isn't in the sidebar"), cx) }
                if !self.try_open(&doc, window, cx) { return }
                // 评论's 复制链接: the thread picked in the pane, or 历史评论 opened on a solved one
                if let Some(c) = comment {
                    let found = self.editor.clone().is_some_and(|ed| ed.update(cx, |e, cx| e.show_comment_link(&c, cx)));
                    if !found { missing(self, tr("已打开文档，但找不到那条评论：它可能已被删除", "Opened the document, but the comment wasn't found: it may have been deleted"), cx) }
                    return;
                }
                let Some(block) = block else { return };
                let found = self.editor.clone().and_then(|ed| ed.update(cx, |e, cx| {
                    let id = fdl_core::block_ref::locate(&e.core.doc, &block)?;
                    e.scroll_to_block(id, cx);
                    e.core.select_block(id);
                    Some(())
                }));
                if found.is_none() { missing(self, tr("已打开文档，但找不到那个块：文档可能已经改过", "Opened the document, but the block wasn't found: the document may have changed"), cx) }
            }
            Ok(Target::Folder { top, folder }) => {
                if !self.store.shown_tops().iter().any(|r| r.0 == top) { return missing(self, tr("找不到这个文件夹：它不在侧栏里", "Folder not found: it isn't in the sidebar"), cx) }
                let id = match folder {
                    Some(id) if self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some() && e.top == top) => id,
                    Some(_) => return missing(self, tr("找不到这个文件夹：它可能已被移走或删除", "Folder not found: it may have been moved or deleted"), cx),
                    None => crate::shared_store::top_row(&top),
                };
                self.open_folder(&id, window, cx);
            }
            Ok(Target::Trash) => self.show_view(crate::app::View::Trash, cx),
            Ok(Target::QingYuLink { code }) => {
                // 只有 App 内扫码页扫到的才直接登录；网页、其他 App 或系统相机送来的先问一句
                #[cfg(target_os = "android")]
                let scanned = crate::android::take_scanned(url);
                #[cfg(target_os = "ios")]
                let scanned = false;
                #[cfg(mobile)]
                self.qy_accept_link(code, scanned, cx);
                #[cfg(not(mobile))]
                {
                    let _ = code;
                    self.show_toast_kind(ToastKind::Info, tr("这个码要用手机上的轻羽扫", "Scan this code with QingYu on your phone"), cx);
                }
            }
            Ok(Target::ImportShare { share }) => {
                #[cfg(not(target_family = "wasm"))]
                self.begin_share_import(share, window, cx);
                #[cfg(target_family = "wasm")]
                let _ = share;
            }
            // The system brought the app forward to hand it over: that was all.
            Ok(Target::App) => {}
        }
    }

    /// The file of a page in `vault` whose 属性 aliases include `name` (Obsidian's
    /// `[[别名]]` with no file of that name), letter case aside; the shortest path first.
    pub(crate) fn alias_file(&self, name: &str, vault: &std::path::Path) -> Option<std::path::PathBuf> {
        let name = name.trim().to_lowercase();
        if name.is_empty() { return None }
        self.entries.iter().filter(|e| e.aliases.iter().any(|a| a.to_lowercase() == name))
            .filter_map(|e| self.store.file_path(&e.id)).filter(|p| p.starts_with(vault))
            .min_by_key(|p| (p.components().count(), p.as_os_str().len()))
    }

    /// A relative link (`[周报](../工作/周报.md)`, `[报告](附件/报告.pdf)`,
    /// `[[page]]`): a document of the library, or a Markdown file, opens
    /// here; any other file opens in its app, and a folder, or a file that
    /// would run a program, shows in the Finder.
    pub(crate) fn open_relative(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.current.as_deref().and_then(|id| self.store.file_path(id)) else { return };
        // A move may have just rewritten the link on disk.
        let url = &self.follow_moved_links(cx).and_then(|m| m.get(url).cloned()).unwrap_or_else(|| url.to_string());
        let wiki = url.strip_prefix("quiet-wiki:");
        let (path, anchor) = match wiki {
            // `[[page]]`, looked up across the vault the way Obsidian does.
            Some(raw) => {
                let (name, anchor) = crate::markdown::wiki_parts(raw);
                let vault = crate::markdown::wiki_vault(&source, self.store.folder_dir(None).as_deref(), &self.store.top_dirs());
                let found = crate::markdown::resolve_wiki(name, &source, &vault).or_else(|| self.alias_file(name, &vault));
                (found.unwrap_or_default(), anchor.to_string())
            }
            None => {
                let (name, anchor) = url.split_once('#').unwrap_or((url, ""));
                let name = crate::markdown::percent_decode(name);
                let Some(dir) = source.parent() else { return };
                (if name.is_empty() { source.clone() } else { dir.join(&name) }, crate::markdown::percent_decode(anchor))
            }
        };
        let Some(path) = path.fs_canonicalize().ok().filter(|p| p.fs_exists()) else {
            self.show_toast_kind(ToastKind::Error, tr("文件已移走或删除", "The file was moved or deleted"), cx);
            return;
        };
        // A folder of the library (a Markdown page's `@` mention of one, #471) opens as its page.
        let folder = path.fs_is_dir().then(|| self.entries.iter().find(|e| e.meta.folder.is_some()
            && self.store.folder_dir(Some(&e.id)).and_then(|d| d.fs_canonicalize().ok()).is_some_and(|d| d == path)).map(|e| e.id.clone())).flatten();
        if let Some(id) = folder { self.open_folder(&id, window, cx); return; }
        let existing = self.entries.iter().find(|e| self.store.file_path(&e.id)
            .is_some_and(|p| p.file_name() == path.file_name() && p.fs_canonicalize().is_ok_and(|p| p == path))).map(|e| e.id.clone());
        if existing.is_none() && !(is_markdown_path(&path) && path.fs_is_file()) {
            if path.fs_is_file() && !runs_program(&path) { cx.open_with_system(&path); } else { cx.reveal_path(&path); }
            return;
        }
        let id = existing.or_else(|| self.store.open_local(&path).ok());
        let Some(id) = id else { return };
        self.entries.set(self.store.list());
        self.sort();
        if self.try_open(&id, window, cx) && !anchor.is_empty() && let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| {
                if let Some(id) = crate::markdown::find_heading(&e.core.doc, &anchor) { e.scroll_to_block(id, cx); }
            });
        }
    }

}

/// Opening it would run something (an app, a script, an installer): a link
/// in a note someone sent must not, so it only shows in the Finder.
pub(crate) fn runs_program(p: &std::path::Path) -> bool {
    const RUN: &[&str] = &["app", "command", "tool", "terminal", "sh", "bash", "zsh", "csh", "fish", "py", "pyw", "pl", "rb", "php", "js", "jse",
        "scpt", "applescript", "workflow", "action", "pkg", "mpkg", "dmg", "jar", "exe", "com", "bat", "cmd", "msi", "msix", "ps1", "vbs", "vbe",
        "wsf", "wsh", "scr", "pif", "hta", "cpl", "reg", "lnk", "desktop", "appimage", "run", "url", "webloc", "inetloc", "fileloc",
        "prefpane", "mobileconfig", "msp", "psm1", "appref-ms", "jnlp"];
    // No extension: it may be a program.
    if p.extension().and_then(|e| e.to_str()).is_none_or(|e| RUN.contains(&e.to_ascii_lowercase().as_str())) { return true }
    // Linux runs a file marked executable whatever its name.
    #[cfg(target_os = "linux")]
    { use std::os::unix::fs::PermissionsExt; if std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) { return true } }
    false
}

/// Files the system asked us to open (Finder's Open With, a double-click,
/// the command line), and `qingyumd://` links (`quiet open`), waiting for a main window.
#[derive(Clone, Default)]
pub struct Incoming(std::rc::Rc<std::cell::RefCell<(Vec<PathBuf>, Vec<String>)>>);

impl Incoming {
    /// Markdown files, folders and links named on the command line (Windows and Linux
    /// "Open with", and a link the system starts the app with there; the Linux desktop
    /// entry's `%U` hands files over as `file://` links).
    pub fn from_args() -> Self {
        let me = Self::default();
        me.push_args(std::env::args_os().skip(1).filter_map(|a| a.into_string().ok()).collect());
        me
    }

    fn push_args(&self, args: Vec<String>) {
        let (links, paths): (Vec<String>, Vec<String>) = args.into_iter().partition(|a| is_link(a) || a.starts_with("file://"));
        self.push_urls(links);
        self.0.borrow_mut().0.extend(paths.into_iter().map(PathBuf::from).filter(|p| (is_markdown_path(p) && p.fs_is_file()) || p.fs_is_dir()));
    }

    /// What a copy running opens instead (`single_instance`): the files, by full paths (its
    /// working folder is another), and the links.
    #[cfg(any(windows, target_os = "linux"))]
    pub fn handoff(&self) -> Vec<String> {
        let q = self.0.borrow();
        q.0.iter().filter_map(|p| std::path::absolute(p).ok()?.into_os_string().into_string().ok()).chain(q.1.iter().cloned()).collect()
    }

    pub fn push_urls(&self, urls: Vec<String>) {
        // `deliver` hands over what a copy sent (often nothing) on each pass: only news wakes it.
        if urls.is_empty() { return }
        let (links, files): (Vec<String>, Vec<String>) = urls.into_iter().partition(|u| is_link(u));
        let paths = files.iter().filter_map(|u| u.strip_prefix("file://")).map(|p| PathBuf::from(crate::markdown::percent_decode(p.trim_end_matches('/'))));
        let mut q = self.0.borrow_mut();
        q.0.extend(paths.filter(|p| is_markdown_path(p) || p.fs_is_dir()));
        q.1.extend(links);
        drop(q);
        arrived();
    }

    /// Only Markdown files wait (no folder, link or other file): they may need no main window (#523).
    pub fn only_markdown(&self) -> bool {
        let q = self.0.borrow();
        !q.0.is_empty() && q.1.is_empty() && q.0.iter().all(|p| is_markdown_path(p) && !p.fs_is_dir())
    }

    /// Hand waiting files and links to the front main window, now and whenever more arrive.
    /// A link waits until the window has listed its folders: what it names may be in one.
    pub fn deliver(self, cx: &mut App) {
        cx.spawn(async move |cx| loop {
            #[cfg(any(windows, target_os = "linux"))]
            self.push_args(crate::single_instance::take());
            let waiting = { let q = self.0.borrow(); !q.0.is_empty() || !q.1.is_empty() };
            if waiting {
                cx.update(|cx| {
                    // the window in front, unless it holds a file alone (`alone`): a folder or a library page belongs in another
                    let alone = |w: &WindowHandle<Workspace>, cx: &App| w.read(cx).is_ok_and(|w| w.alone);
                    let all: Vec<_> = cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()).collect();
                    let front = cx.active_window().and_then(|w| w.downcast::<Workspace>());
                    let target = front.filter(|w| !alone(w, cx)).or_else(|| all.iter().find(|w| !alone(w, cx)).copied())
                        .or(front).or_else(|| all.first().copied());
                    // No window at all (each closed, the app still running): Markdown files get an
                    // unseen one to go through, anything else the main window (#523).
                    let Some(target) = target else {
                        if self.only_markdown() { crate::open_main_window_for_files(crate::devtools::scripted(), cx) } else { crate::open_main_window(false, None, cx) }
                        return;
                    };
                    // Markdown files alone may all be outside the library: each comes up in a window of
                    // its own and this one stays where it is (`open_paths` brings it forward if needed).
                    let markdown = self.only_markdown();
                    let paths = std::mem::take(&mut self.0.borrow_mut().0);
                    let _ = target.update(cx, |w, window, cx| {
                        // a script never takes the keyboard or the front
                        if !w.for_files && !markdown && !crate::devtools::scripted() { window.activate_window(); }
                        if !paths.is_empty() { w.open_paths(&paths, window, cx); }
                        if w.store.loading() { return }
                        for link in std::mem::take(&mut self.0.borrow_mut().1) { w.open_link(&link, window, cx); }
                    });
                });
            }
            // Still waiting (no window yet, or its folders still being listed): look again
            // shortly. Otherwise sleep until something arrives (#497: no timer at rest).
            let waiting = { let q = self.0.borrow(); !q.0.is_empty() || !q.1.is_empty() };
            if waiting { cx.background_executor().timer(std::time::Duration::from_millis(250)).await; } else { next_arrival().await; }
        })
        .detach();
    }
}

/// Wakes `Incoming::deliver` when files or links arrive (from any thread).
static ARRIVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WAITER: std::sync::Mutex<Option<std::task::Waker>> = std::sync::Mutex::new(None);
pub(crate) fn arrived() {
    ARRIVED.store(true, std::sync::atomic::Ordering::Release);
    if let Some(w) = WAITER.lock().ok().and_then(|mut w| w.take()) { w.wake(); }
}
fn next_arrival() -> impl std::future::Future<Output = ()> {
    use std::sync::atomic::Ordering;
    std::future::poll_fn(|cx| {
        if ARRIVED.swap(false, Ordering::AcqRel) { return std::task::Poll::Ready(()) }
        if let Ok(mut w) = WAITER.lock() { *w = Some(cx.waker().clone()); }
        // one that arrived while the waker was being stored
        if ARRIVED.swap(false, Ordering::AcqRel) { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    })
}

#[cfg(test)]
mod tests {
    /// #523: started for Markdown files alone, the main window can stay unseen; a folder, a link or
    /// another file needs it.
    #[test]
    fn only_markdown_files_need_no_main_window() {
        let dir = std::env::temp_dir().join(format!("incoming-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let q = |paths: &[&str], links: &[&str]| {
            let i = super::Incoming::default();
            i.0.borrow_mut().0.extend(paths.iter().map(|p| if p.is_empty() { dir.clone() } else { std::path::PathBuf::from(p) }));
            i.0.borrow_mut().1.extend(links.iter().map(|l| l.to_string()));
            i.only_markdown()
        };
        assert!(q(&["/notes/a.md", "/notes/b.markdown"], &[]));
        assert!(!q(&[], &[]));
        assert!(!q(&["/notes/a.md", ""], &[]), "a folder goes to the main window");
        assert!(!q(&["/notes/a.md"], &["qingyumd://open?path=x"]));
        assert!(!q(&["/notes/a.pdf"], &[]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn programs_only_show() {
        for p in ["a/报告.pdf", "幻灯片.PPTX", "页.html", "表.xlsx"] { assert!(!super::runs_program(std::path::Path::new(p)), "{p}"); }
        for p in ["安装.pkg", "x.command", "run.SH", "a.app", "setup.exe", "无扩展名"] { assert!(super::runs_program(std::path::Path::new(p)), "{p}"); }
    }

    /// What `open_link` says, by its Chinese key.
    #[test]
    fn every_language_says_why_a_link_did_not_open() {
        const TEXTS: [&str; 5] = ["无法打开链接：{}", "找不到这篇文档：它可能已被移走或删除，或者所在的文件夹不在侧栏里", "已打开文档，但找不到那个块：文档可能已经改过", "找不到这个文件夹：它不在侧栏里", "找不到这个文件夹：它可能已被移走或删除"];
        for l in crate::settings::Lang::ALL.into_iter().filter(|l| !matches!(l, crate::settings::Lang::Zh | crate::settings::Lang::En)) {
            for k in TEXTS { assert!(crate::l10n::get(l, k).is_some(), "{l:?}: {k}"); }
        }
    }

    /// Only Markdown is edited where it is; the list is `shown::LIBRARY_FILES`.
    #[test]
    fn markdown_opens_here() {
        for p in ["a/会议记录.md", ".assets/files/x/notes.MD", "b.markdown", "c.mdown"] { assert!(super::opens_here(std::path::Path::new(p)), "{p}"); }
        for p in ["报告.pdf", "页.xml", "图.excalidraw", "表.sqlite", "幻灯片.pptx", "a.txt", ".md", "无扩展名"] { assert!(!super::opens_here(std::path::Path::new(p)), "{p}"); }
        for (ext, _, markdown) in fdl_core::shown::LIBRARY_FILES { assert_eq!(super::opens_here(std::path::Path::new(&format!("x.{ext}"))), markdown, "{ext}"); }
    }
}
