//! Workspace window: two panes — the document list on the left
//! (see `sidebar.rs`) and the editor on the right, with the
//! document header above the page.

use crate::design::Pointer;
use crate::docinfo::DocInfo;
use crate::docmenu::DocSub;
use crate::editor::view::{Editor, EditorEvent};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::display_title;
use crate::shared_store::SharedStore;
use crate::theme::{self, Theme, craft};
use crate::ui::{TipExt, TipSide, TitleBarExt, ToastKind, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

/// Autosave waits for this pause in editing, but never longer than
/// SAVE_MAX_DELAY after the oldest change not yet on disk.
const SAVE_DELAY: Duration = Duration::from_millis(500);
const SAVE_MAX_DELAY: Duration = Duration::from_secs(2);

actions!(workspace, [NewDoc, OpenFile, OpenFolder, ImportDoc, ImportFolder, ImportFromApps, ToggleSidebar, RevealInSidebar, FocusSearch, FindInDoc, ReplaceInDoc, OpenSettings, OpenAbout, CheckForUpdates, CloseWindow, Quit,
    HideApp, HideOthers, ShowAll, Minimize, Zoom, ToggleFullScreen, ToggleDarkMode]);
// A confirmation dialog's keys, in its own key context: ↩ is the action button, Esc 取消.
actions!(confirm, [ConfirmOk, ConfirmCancel]);

thread_local! {
    /// The menu bar is for a Markdown file: 插入 / 格式 leave out what it can't hold.
    static MENU_MARKDOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 撤销 / 重做 as the menu names them: what the folders' next step is while the keys are on the
    /// sidebar or a folder's page (「撤销移动「阅读清单」」, as macOS's own apps say); else plain.
    static MENU_UNDO: std::cell::RefCell<(Option<String>, Option<String>)> = const { std::cell::RefCell::new((None, None)) };
}

/// The menu bar follows the document in the window in front; rebuilt only
/// when that changes between a Markdown file and anything else, or 撤销 / 重做 name another step.
pub fn menus_follow(markdown: bool, undo: (Option<String>, Option<String>), cx: &mut App) {
    let new_undo = MENU_UNDO.with(|u| if *u.borrow() != undo { *u.borrow_mut() = undo; true } else { false });
    if (MENU_MARKDOWN.replace(markdown) != markdown) | new_undo { set_menus(cx); }
}

/// The menu bar, in the interface language.
pub fn set_menus(cx: &mut App) { cx.set_menus(menu_bar(MENU_MARKDOWN.get())); }

/// The menus; for a Markdown file without 提醒, 下划线 and 对齐, which it can't keep.
fn menu_bar(markdown: bool) -> Vec<Menu> {
    use crate::settings::tr;
    vec![
        Menu {
            name: crate::settings::app_name().into(),
            items: vec![
                MenuItem::action(tr("关于轻羽", "About QingYu"), OpenAbout),
                MenuItem::action(tr("检查更新…", "Check for Updates…"), CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action(tr("设置…", "Settings…"), OpenSettings),
                MenuItem::separator(),
                MenuItem::os_submenu(tr("服务", "Services"), SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action(tr("隐藏轻羽", "Hide QingYu"), HideApp),
                MenuItem::action(tr("隐藏其他", "Hide Others"), HideOthers),
                MenuItem::action(tr("全部显示", "Show All"), ShowAll),
                MenuItem::separator(),
                MenuItem::action(tr("退出轻羽", "Quit QingYu"), Quit),
            ],
            disabled: false,
        },
        Menu {
            name: tr("文件", "File").into(),
            items: vec![
                MenuItem::action(tr("新建文档", "New Document"), NewDoc),
                MenuItem::action(tr("新建笔记窗口", "New Note Window"), crate::quick_note::QuickNew),
                MenuItem::action(tr("打开 Markdown 文件…", "Open Markdown File…"), OpenFile),
                // 打开 uses things where they are; 导入 copies them in: two groups.
                MenuItem::separator(),
                MenuItem::action(tr("导入为文档…", "Import as Document…"), ImportDoc),
                MenuItem::action(tr("导入文件夹…", "Import Folder…"), ImportFolder),
                MenuItem::action(tr("从其他应用导入…", "Import from Another App…"), ImportFromApps),
                MenuItem::separator(),
                MenuItem::action(tr("新建标签页", "New Tab"), crate::tabs::NewTab),
                MenuItem::action(tr("重新打开关闭的标签页", "Reopen Closed Tab"), crate::tabs::ReopenClosedTab),
                MenuItem::separator(),
                MenuItem::action(tr("关闭标签页", "Close Tab"), crate::tabs::CloseTab),
                MenuItem::action(tr("关闭窗口", "Close Window"), CloseWindow),
            ],
            disabled: false,
        },
        // The standard Edit menu: its items act on the focused editor, and
        // macOS adds 听写 and 表情与符号 to it.
        Menu {
            name: tr("编辑", "Edit").into(),
            items: {
                use crate::editor::keymap as k;
                vec![
                    MenuItem::os_action(MENU_UNDO.with(|u| u.borrow().0.clone()).unwrap_or_else(|| tr("撤销", "Undo").into()), k::Undo, OsAction::Undo),
                    MenuItem::os_action(MENU_UNDO.with(|u| u.borrow().1.clone()).unwrap_or_else(|| tr("重做", "Redo").into()), k::Redo, OsAction::Redo),
                    MenuItem::separator(),
                    MenuItem::os_action(tr("剪切", "Cut"), k::Cut, OsAction::Cut),
                    MenuItem::os_action(tr("拷贝", "Copy"), k::Copy, OsAction::Copy),
                    MenuItem::action(tr("拷贝为 Markdown", "Copy as Markdown"), k::CopyMarkdown),
                    MenuItem::os_action(tr("粘贴", "Paste"), k::Paste, OsAction::Paste),
                    MenuItem::os_action(tr("全选", "Select All"), k::SelectAll, OsAction::SelectAll),
                    MenuItem::separator(),
                    MenuItem::action(tr("整理本文空格", "Add Spaces Between Chinese and English"), k::SpaceCjk),
                    MenuItem::action(tr("格式化 JSON", "Format JSON"), k::FormatJson),
                    MenuItem::action(tr("压缩 JSON", "Compact JSON"), k::CompactJson),
                ]
            },
            disabled: false,
        },
        // 插入 and 格式: the menu-bar home of everything the page's
        // right-click menu offers, so no action is reachable only by shortcut.
        Menu {
            name: tr("插入", "Insert").into(),
            items: {
                use crate::editor::keymap as k;
                let mut items = vec![
                    MenuItem::action(tr("链接", "Link"), k::Link),
                    MenuItem::action(tr("表格", "Table"), k::InsertTable),
                    MenuItem::action(tr("分隔线", "Divider"), k::InsertDivider),
                ];
                if !markdown { items.push(MenuItem::action(tr("提醒", "Reminder"), k::InsertReminder)); }
                items
            },
            disabled: false,
        },
        Menu {
            name: tr("格式", "Format").into(),
            items: {
                use crate::editor::keymap as k;
                let mut items = vec![MenuItem::action(tr("粗体", "Bold"), k::Bold), MenuItem::action(tr("斜体", "Italic"), k::Italic)];
                if !markdown { items.push(MenuItem::action(tr("下划线", "Underline"), k::Underline)); }
                items.extend([
                    MenuItem::action(tr("删除线", "Strikethrough"), k::Strike),
                    MenuItem::action(tr("行内代码", "Inline code"), k::InlineCode),
                    MenuItem::separator(),
                    MenuItem::submenu(Menu {
                        name: tr("转换为", "Turn into").into(),
                        items: vec![
                            MenuItem::action(tr("正文", "Text"), k::TurnText),
                            MenuItem::action(tr("一级标题", "Heading 1"), k::TurnH1),
                            MenuItem::action(tr("二级标题", "Heading 2"), k::TurnH2),
                            MenuItem::action(tr("三级标题", "Heading 3"), k::TurnH3),
                            MenuItem::action(tr("无序列表", "Bulleted list"), k::TurnBullet),
                            MenuItem::action(tr("有序列表", "Numbered list"), k::TurnOrdered),
                            MenuItem::action(tr("任务", "Task"), k::TurnTodo),
                            MenuItem::action(tr("引用", "Quote"), k::TurnQuote),
                            MenuItem::action(tr("代码块", "Code block"), k::TurnCode),
                        ],
                        disabled: false,
                    }),
                ]);
                if !markdown {
                    items.push(MenuItem::submenu(Menu {
                        name: tr("对齐", "Align").into(),
                        items: vec![
                            MenuItem::action(tr("左对齐", "Align left"), k::AlignLeft),
                            MenuItem::action(tr("居中对齐", "Align center"), k::AlignCenter),
                            MenuItem::action(tr("右对齐", "Align right"), k::AlignRight),
                        ],
                        disabled: false,
                    }));
                }
                items
            },
            disabled: false,
        },
        // 显示 (View). Its name per language, not through `tr`: the key 显示 is the verb
        // "show" in the tables (Mostrar, Afficher…); these are the system's View menus.
        Menu {
            name: {
                use crate::settings::Lang as L;
                match crate::settings::lang() { L::Zh => "显示", L::ZhTw => "顯示", L::En => "View", L::Ja => "表示", L::Ko => "보기", L::Fr => "Présentation", L::Es => "Visualización", L::Ar => "عرض", L::Tr => "Görüntü", L::Vi => "Xem" }.into()
            },
            items: vec![
                MenuItem::action(tr("放大", "Zoom In"), crate::zoom::ZoomInText),
                MenuItem::action(tr("缩小", "Zoom Out"), crate::zoom::ZoomOutText),
                MenuItem::action(tr("实际大小", "Actual Size"), crate::zoom::ResetTextZoom),
                MenuItem::separator(),
                MenuItem::action(tr("切换深色 / 浅色", "Toggle Dark Mode"), ToggleDarkMode),
                MenuItem::separator(),
                // Opening a page leaves the sidebar's folders as they are (#556); this unfolds them to it.
                MenuItem::action(tr("在侧栏中显示", "Reveal in Sidebar"), RevealInSidebar),
            ],
            disabled: false,
        },
        crate::nav_history::menu(),
        Menu {
            name: tr("窗口", "Window").into(),
            items: vec![
                MenuItem::action(tr("最小化", "Minimize"), Minimize),
                MenuItem::action(tr("缩放", "Zoom"), Zoom),
                MenuItem::separator(),
                MenuItem::action(tr("显示上一个标签页", "Show Previous Tab"), crate::tabs::PreviousTab),
                MenuItem::action(tr("显示下一个标签页", "Show Next Tab"), crate::tabs::NextTab),
                MenuItem::action(tr("向右分屏", "Split Right"), crate::tabs::SplitRight),
                MenuItem::action(tr("向下分屏", "Split Down"), crate::tabs::SplitDown),
                MenuItem::separator(),
                MenuItem::action(tr("进入 / 退出全屏幕", "Enter / Exit Full Screen"), ToggleFullScreen),
            ],
            disabled: false,
        },
    ]
}

pub fn bind_keys(cx: &mut App) {
    let mut keys = vec![
        KeyBinding::new("cmd-z", crate::editor::keymap::Undo, Some("Workspace")),
        KeyBinding::new("cmd-shift-z", crate::editor::keymap::Redo, Some("Workspace")),
        KeyBinding::new("cmd-y", crate::editor::keymap::Redo, Some("Workspace")),
        KeyBinding::new(crate::shortcuts::NEW_DOC, NewDoc, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-shift-i", ImportDoc, None),
        KeyBinding::new("cmd-o", OpenFile, None),
        KeyBinding::new("cmd-alt-b", ToggleSidebar, None),
        KeyBinding::new("cmd-\\", ToggleSidebar, None),
        KeyBinding::new("cmd-shift-b", RevealInSidebar, None),
        KeyBinding::new(crate::copy_path::KEYS[0], crate::copy_path::CopyPath, None),
        KeyBinding::new(crate::copy_path::KEYS[1], crate::copy_path::CopyRelativePath, None),
        KeyBinding::new("cmd-j", FocusSearch, None),
        KeyBinding::new("cmd-f", FindInDoc, None),
        KeyBinding::new("cmd-shift-h", ReplaceInDoc, None),
        // The dialog takes focus while it is up, so ↩ never reaches the document.
        KeyBinding::new("enter", ConfirmOk, Some("Confirm")),
        KeyBinding::new("escape", ConfirmCancel, Some("Confirm")),
    ];
    if !crate::local_folders::single_workspace() { keys.push(KeyBinding::new("cmd-shift-o", OpenFolder, None)); }
    // The web opens no file alone and copies no path (its paths are the browser's own): ⌘O stays the browser's.
    if cfg!(target_family = "wasm") { keys.retain(|b| !matches!(b.action().name(), "workspace::OpenFile" | "workspace::CopyPath" | "workspace::CopyRelativePath")); }
    cx.bind_keys(keys);
    // Windows of their own, and quitting: the browser's keys on the web (it keeps ⌘W, ⇧⌘N and ⌘Q for itself).
    #[cfg(not(target_family = "wasm"))]
    cx.bind_keys([
        KeyBinding::new("cmd-shift-n", crate::quick_note::QuickNew, None),
        // ⌘W closes the tab in front (the window with its last one), as a browser does
        KeyBinding::new("cmd-w", crate::tabs::CloseTab, None),
        KeyBinding::new("cmd-shift-w", CloseWindow, None),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
    // macOS app and window keys. ⌥⌘H (隐藏其他) stays with the editor's
    // 应用上次的颜色, the Feishu shortcut; 隐藏其他 is in the menu. On Windows
    // the system handles these (Win+↓, Alt+F4), and F11 is full screen.
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
        // ⌥⌘D is the system's Dock hiding; ⌃⌘D is free in the app (Cocoa's 查询 doesn't reach GPUI)
        KeyBinding::new("ctrl-cmd-d", ToggleDarkMode, None),
    ]);
    // Windows: F11 for full screen, and Ctrl+H for 查找和替换 as in Office
    // and Notepad (written cmd-h: `shortcuts::pc_binding` maps cmd to
    // ctrl and drops a literal ctrl-h, Cocoa's backspace).
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([KeyBinding::new("f11", ToggleFullScreen, None), KeyBinding::new("cmd-h", ReplaceInDoc, None)]);
    // Ctrl+Shift+D there (written cmd-shift-d, mapped by `pc_binding`): Ctrl+Alt reads as AltGr on Windows (#290).
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([KeyBinding::new("cmd-shift-d", ToggleDarkMode, None)]);
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &CloseWindow, cx| {
        if let Some(handle) = cx.active_window().and_then(|w| w.downcast::<Workspace>()) {
            // Key dispatch already borrows this window; close after it returns.
            cx.defer(move |cx| {
                if let Err(e) = handle.update(cx, |ws, window, cx| ws.close_window(window, cx)) { eprintln!("无法关闭笔记窗口：{e}"); }
            });
        }
    });
    cx.on_action(|_: &Quit, cx| cx.defer(quit));
    // 切换深色 / 浅色: the other of the two, kept as the 外观 preference; under 跟随系统
    // the look is the system's, so this is the opposite of the system's. After the
    // key's dispatch, which borrows the window.
    cx.on_action(|_: &ToggleDarkMode, cx| cx.defer(|cx| {
        let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<Workspace>()) else { return };
        let to = if crate::theme::dark() { "light" } else { "dark" };
        let _ = h.update(cx, |ws, _, cx| ws.set_pref(|p| p.appearance = to.into(), cx));
    }));
    crate::modes::bind_keys(cx);
    crate::typewriter::bind_keys(cx);
    crate::editor::vim::bind_keys(cx);
    crate::zoom::bind_keys(cx);
    crate::focus::bind_keys(cx);
    crate::nav_history::bind_keys(cx);
    crate::tabs::bind_keys(cx);
}

/// 退出: the open document is saved first; when that fails its dialog asks
/// (重试 / 放弃修改) and quits afterwards. Call it outside any window update
/// (`cx.defer`): a window on the update stack cannot be asked to save.
pub fn quit(cx: &mut App) {
    let ready = cx
        .windows()
        .into_iter()
        .filter_map(|w| w.downcast::<Workspace>())
        .map(|w| w.update(cx, |ws, _, cx| { ws.save_tabs(); ws.save_before(cx, |_, _, cx| cx.defer(quit)) }).unwrap_or(false))
        .fold(true, |ready, saved| ready & saved);
    if ready {
        crate::usage::quitting();
        cx.quit();
    }
}


#[derive(Clone, Debug, PartialEq)]
pub enum SaveStatus {
    /// Freshly opened, nothing saved this session: show the modification time.
    Idle,
    Saved,
    Saving,
    Failed(String),
}

/// Right-click / "…" menu on a sidebar row.
#[derive(Clone, Debug)]
pub struct RowMenu {
    pub id: String,
    pub pos: Point<Pixels>,
    /// Which corner of the menu sits at `pos`.
    pub corner: Anchor,
    /// 下载 submenu open.
    pub sub: bool,
    /// The 批量操作 menu for the checked rows.
    pub batch: bool,
    /// The "…" button it hangs from (`design::hang`), by its bounds' slot; None: a right-click, at the pointer.
    pub from: Option<String>,
}

/// What the main pane shows: the open document, a folder's page, 回收站 or 设置.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Doc,
    /// No page picked (a start, what was open went away): the default folder's page
    /// (`Workspace::default_folder`), or the empty state when no folder is open.
    Default,
    Folder,
    Trash,
    Settings,
}

/// A confirmation dialog and the pages it is about.
#[derive(Clone, Debug)]
pub enum Confirm {
    /// 删除 (to the 回收站); `batch` for the 批量操作 selection.
    Delete { ids: Vec<String>, batch: bool },
    /// 回收站 → 恢复.
    Restore(String),
    /// 回收站 → 彻底删除.
    Purge(String),
    /// 回收站 → 清空回收站: every trashed page, permanently.
    EmptyTrash,
    /// A folder's ⋯ (设置 › 同步) → 检查未使用资源: the folder and the sweep's file names and sizes (#237).
    RemoveUnused(std::path::PathBuf, Vec<(String, u64)>),
    /// 隐藏引用列表 (with 不再提示) / 显示引用列表.
    Refs { show: bool, no_ask: bool },
    /// The open document could not be written before it was to be replaced
    /// (another document, 新建, 退出): 重试 / 放弃修改, then carry on.
    SaveFailed,
    /// The library should move to real folders, and the user is asked first
    /// (it is synced, or used from another computer): 改用文件夹 / 稍后.
    Migrate(crate::store::ConsentReason),
    /// 从侧栏移除 a top-level folder (key, name): the folder and its files stay.
    RemoveFolder(String, String),
    /// 管理空间's 清空回收站 for one top-level folder (key, name, how many items), then 检查未使用资源 there.
    EmptyTrashOf(String, String, usize),
    /// 管理空间's 清除历史版本 for a folder in the cloud (library id, name, the bytes it frees).
    ClearHistory(String, String, u64),
    /// 管理空间's 永久删除 for a folder removed from the cloud (library id, name).
    PurgeLibrary(String, String),
    /// The web client's session ended (signed out elsewhere, run out, the account deleted) with
    /// these files not in the cloud: 重新登录 / 下载这些文件 / 清除 this browser's copies.
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    ClearBrowser(Vec<String>),
    /// Settings › Sync's 注销账号 (the account's email): everything in the cloud is deleted.
    DeleteAccount(String),
    /// 转换为 Markdown / 转换为 Quiet 文档 when the other format drops something.
    Convert { id: String, markdown: bool, losses: Vec<crate::markdown::Loss> },
    /// Dropped on the sidebar from outside: import it into the library there?
    Import { what: DropImport, target: crate::sidebar_drop::SidebarDropAt },
    /// 添加文件夹… on a very big folder: add it? The first one is asked about.
    AddFolder(Vec<(std::path::PathBuf, fdl_core::shown::Survey)>),
    /// 设置 › 版本历史's 保存本机历史版本 turned off (#611): what that means, then off.
    HistoryOff,
    /// 设置 › 版本历史's 清除本机历史版本: how many versions and bytes go.
    ClearLocalHistory(usize, u64),
    /// The web's 新建文件夹 (its 添加文件夹…): the name typed.
    NewFolder(Entity<crate::input::TextField>),
}

/// What a sidebar drop would import: files and folders from the Finder.
#[derive(Clone, Debug)]
pub enum DropImport { Files(Vec<std::path::PathBuf>) }

/// What to do once the open document is safely on disk (or its changes given up).
pub type AfterSave = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

#[derive(Default)]
/// One top-level folder's lists as a background writer left them (`SharedStore::merge_entries`).
struct ListedDocs { root: String, entries: crate::shared_store::Rows, trash: Vec<crate::store::TrashEntry>, warnings: Vec<String> }
struct DeletedDocs { deleted: Vec<String>, errors: Vec<String>, changes: Vec<crate::store::FileDelta> }

/// Inline 重命名 of a sidebar row.
pub struct Rename {
    pub id: String,
    pub field: Entity<TextField>,
    _subs: Vec<Subscription>,
}

pub struct Workspace {
    pub quick_note: bool,
    /// Whose size this window's frame is written down as.
    pub frame: crate::quick_note::Frame,
    /// The note this 快速笔记 window made, and the title it was given: closed
    /// as it was made, it goes to the 回收站 (设置 › 关闭时删除空白笔记).
    quick_made: Option<(String, String)>,
    pub shortcut_recording: Option<String>,
    pub shortcut_strokes: Vec<String>,
    /// The failed change: (action, message); an empty action is page-wide.
    pub shortcut_error: Option<(String, String)>,
    pub settings_page: crate::settings::Page,
    pub(crate) local_storage_usage: Option<std::io::Result<[u64; 3]>>,
    /// The page 设置 was opened from, where 返回 goes back to.
    pub settings_from: View,
    /// A phone's way back (「‹」 and the edge swipe).
    pub phone_nav: crate::phone_nav::PhoneNav,
    pub phone: crate::phone::Phone,
    /// A phone's 设置 shows its list of sections (iOS's Settings) until one is picked.
    pub settings_index: bool,
    /// 回收站 was opened from a phone's 设置 list, so its 返回 goes back there.
    pub trash_from_settings: bool,
    /// Whether 设置 was last drawn at a phone's width (its 返回 goes to the list first).
    pub settings_phone: std::cell::Cell<bool>,
    /// 版本历史: snapshots kept per document (1–30), cached for the settings page.
    pub history_limit: u32,
    /// 外观's theme dropdown while open: the theme its preview shows.
    pub theme_menu: Option<String>,
    /// Where the theme dropdown's button was drawn last frame.
    pub theme_anchor: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// 通用's language dropdown while open: the highlighted language.
    pub lang_menu: Option<crate::settings::Lang>,
    pub lang_anchor: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// 通用's other dropdowns (快捷新建, 网页搜索, 打开链接): the open one, and
    /// where each button was drawn last frame.
    pub pref_menu: Option<crate::settings::PrefMenu>,
    pub pref_anchors: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<SharedString, Bounds<Pixels>>>>,
    /// 外观's font list while open (its search field lives in here), and
    /// where each of its two buttons was drawn last frame.
    pub font_menu: Option<crate::settings::FontMenu>,
    pub font_anchors: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<&'static str, Bounds<Pixels>>>>,
    /// 快捷键's filter field.
    pub settings_filter: Entity<TextField>,
    /// 设置 › 快速笔记's 子文件夹 and 名称格式, saved as they are typed.
    pub quick_path_field: Entity<TextField>,
    pub quick_name_field: Entity<TextField>,
    /// 设置 › 网络与隐私 › 网络代理, saved as typed once it reads as a proxy's address.
    pub sync_proxy_field: Entity<TextField>,
    /// 设置 › 编辑 › 评论署名.
    pub comment_author_field: Entity<TextField>,
    native_sidebar: crate::native_header::NativeSidebar,
    pub store: SharedStore,
    /// Changed only through `set` / `edit` / `take`, which move its `generation` (entries.rs).
    pub entries: crate::entries::Entries,
    pub current: Option<String>,
    pub editor: Option<Entity<Editor>>,
    pub search: Entity<TextField>,
    /// Keyboard highlight inside search results.
    pub search_sel: Option<usize>,
    pub sidebar_open: bool,
    /// Dragged width (300 by default, 268 to min(800, window − 540)).
    pub sidebar_width: f32,
    /// The resize handle is being dragged.
    pub sidebar_drag: bool,
    /// The sidebar was open at the last render: opening it in a narrow window
    /// widens the window, narrowing the window below it hides it again.
    sidebar_was_open: bool,
    /// A phone's drawer: the document open when it opened (`sidebar::drawer_stays`).
    drawer_from: Option<(View, Option<String>)>,
    /// The window width before that widening, until the window takes the new size.
    widen_from: Option<f32>,
    /// The keyboard's height last frame (iOS): when it grows, the caret is scrolled back into view.
    keyboard_inset: f32,
    /// Narrowing the window hid the sidebar (not the user): widening it until
    /// the sidebar fits shows it again.
    pub(crate) sidebar_auto_hidden: bool,
    /// A main window opened unseen to take Markdown files from outside the library (#523): it closes
    /// once their own windows are up, and shows only for what belongs in it (`open_paths`).
    pub(crate) for_files: bool,
    /// A window for a Markdown file opened on its own (Finder's Open With, 打开文件…), as 轻羽's
    /// document window: its sidebar lists the files beside it (`render_folder_files`), and nothing
    /// that only a library page has shows (`docmenu::items`).
    pub(crate) alone: bool,
    /// The files beside the one open in an `alone` window: its folder, when they were read, the list.
    pub(crate) folder_files: Option<(std::path::PathBuf, Instant, Vec<std::path::PathBuf>)>,
    pub folder_current: Option<String>,
    /// The 新建 menu open: the folder it creates in, where it hangs, and the "+" it hangs from (its
    /// key), which shows open by that key rather than by matching where it now sits.
    pub create_menu: Option<(Option<String>, Point<Pixels>, SharedString)>,
    /// The 新建 menu's keyboard and 导入 submenu.
    pub create_nav: crate::folders::CreateNav,
    /// The account row's menu (web client, iOS), open: the row's bounds when it was pressed (`hang` places the menu).
    pub account_menu: Option<Bounds<Pixels>>,
    /// A breadcrumb's "…" open: the crumbs it folds, where its menu hangs.
    pub crumb_menu: Option<(Vec<crate::folders::Crumb>, Point<Pixels>, Anchor)>,
    pub folder_drag: crate::sidebar_drag::SidebarDrag,
    /// Moves and renames shown before they are on disk (`tree_writes.rs`).
    pub(crate) tree_writes: crate::tree_writes::TreeWrites,
    /// This window, for what comes back from the background and needs it.
    pub(crate) window: AnyWindowHandle,
    /// The search dialog (command-center style) is open.
    pub search_open: bool,
    /// The document being read off the main thread because it was still
    /// only in iCloud (#406); opened when it arrives unless another was.
    pub downloading: Option<String>,
    /// A big Markdown page being read and parsed off the main thread (`Store::markdown_load`),
    /// opened when it is ready unless another was opened, or another view shown, meanwhile;
    /// and what was read for it, taken by `try_open`.
    pub opening: Option<String>,
    pub(crate) preloaded: Option<(String, anyhow::Result<crate::store::ReadMarkdown>)>,
    /// The window's tabs and split panes (`tabs.rs`); this tab's fields are the ones above and below.
    pub(crate) tabs: crate::tabs::Layout,
    /// What the tab just brought forward still has to open (`tabs::came_forward`).
    pub(crate) tab_pending: Option<String>,
    pub status: SaveStatus,
    pub row_menu: Option<RowMenu>,
    /// Cloud sync: the sidebar's amber dot explaining itself (folder key, where it hangs).
    pub cloud_pop: Option<(String, Point<Pixels>)>,
    /// The document and its folder's count of conflict records the editor's bars were read for.
    pub conflicts_for: Option<(String, usize)>,
    pub rename: Option<Rename>,
    pub(crate) file_history: crate::file_history::FileHistory,
    /// 前往 › 后退 / 前进.
    pub(crate) nav: crate::nav_history::NavHistory,
    /// Last-frame bounds of each row's "…" button, to hang its menu from.
    pub more_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// Header "…" menu and its open submenu.
    pub doc_menu: bool,
    pub(crate) share_panel: Option<crate::docshare::SharePanel>,
    #[cfg(not(target_family = "wasm"))]
    pub(crate) share_import: Option<crate::docshare::ImportDialog>,
    #[cfg(not(target_family = "wasm"))]
    pub(crate) share_import_busy: bool,
    pub doc_sub: Option<DocSub>,
    /// 窗口保持在最前 (the "…" menu): this window floats above other apps'; not remembered.
    pub on_top: bool,
    /// 专注模式 (the 「…」 menu, ⌘.): the document alone in the window; not remembered.
    pub focus_mode: crate::focus::Focus,
    /// Last-frame bounds of the open submenu (clicks there keep the menu open).
    pub doc_sub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub doc_info: Option<DocInfo>,
    /// 所有评论 (`comments_page.rs`).
    pub comments_page: Option<crate::comments_page::CommentsPage>,
    /// 改动记录 (`timeline.rs`).
    pub timeline: crate::timeline::State,
    /// 用邮箱登录 under way (`cloud::ui::email`).
    pub email_login: Option<crate::cloud::ui::email::EmailLogin>,
    /// QingYu cloud sync dialogs (`qingyu::ui`).
    #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
    pub qingyu: crate::qingyu::ui::State,
    /// 版本历史 drawer, open for `HistoryView::id`.
    pub history: Option<crate::history::HistoryView>,
    /// A snapshot is on screen: the editor state to put back, and which one.
    pub preview: Option<crate::history::Preview>,
    /// 命名版本: the row's name being typed.
    pub version_rename: Option<crate::history::VersionRename>,
    pub(crate) synced_note_generation: u64,
    pub list_scroll: ScrollHandle,
    pub search_scroll: ScrollHandle,
    /// Lowercased titles and bodies and the last query's hits, see [`crate::search::SearchCache`].
    pub search_cache: std::cell::RefCell<crate::search::SearchCache>,
    /// Last-frame bounds of the row menu's 下载 submenu.
    pub row_sub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// 批量操作 mode: the checked docs of 我的文档, in check order.
    pub batch: Option<Vec<String>>,
    /// The top-level folder 批量管理 was entered from (its heading's "…"): only its rows check.
    /// None: every row (a folder page's 批量管理, Shift-click outside any).
    pub batch_top: Option<String>,
    /// The open confirmation dialog.
    pub confirm: Option<Confirm>,
    /// The dialog's focus while it is up, and where focus was before it
    /// opened (given back when it closes); `None` while no dialog has it.
    pub confirm_focus: FocusHandle,
    pub confirm_return: Option<Option<WeakFocusHandle>>,
    /// The keyboard while 导出 Markdown or 文档信息 dialog (the confirmation has its own, `confirm_focus`) is open.
    pub dialog_focus: crate::design::DialogFocus,
    /// The sidebar, the header and the page, for F6 and Esc (`regions.rs`).
    pub(crate) parts: crate::regions::Parts,
    /// The sidebar tree's keyboard cursor (`tree_keys`), and the row its ring is on this frame.
    pub(crate) tree_cursor: Option<String>,
    pub(crate) tree_lit: Option<String>,
    /// A folder page's items from the keyboard (`page_keys`).
    pub(crate) page_nav: crate::page_keys::PageNav,
    pub view: View,
    pub folder_page: crate::folder_page::FolderPage,
    pub settings_scroll: ScrollHandle,
    /// 回收站 rows, refreshed when the page opens or changes.
    pub trash: Vec<crate::store::TrashEntry>,
    /// A 回收站 row's menu: the page and where it opens.
    pub trash_menu: Option<(String, Point<Pixels>, Anchor)>,
    /// 回收站's 自动删除 dropdown is open.
    pub trash_days_menu: bool,
    /// Folded sidebar sections: 置顶, then two unused (我的文档 never folds, #421; 本机文件 is gone).
    pub folded: [bool; 3],
    /// Top-level folder folders folded shut in the sidebar, by key.
    pub folded_tops: std::collections::HashSet<String>,
    /// Expanded pages of the 我的文档 tree.
    pub expanded: HashSet<String>,
    /// The folded folder the sidebar marks for an open page hidden in it (`here_row`), worked out
    /// once a frame, and what it was worked out from.
    pub(crate) sidebar_here: Option<String>,
    pub(crate) here_from: Option<(View, Option<String>, Option<String>, u64, HashSet<String>)>,
    /// Where a drag from the Finder would land in the sidebar.
    pub sidebar_drop: Option<crate::sidebar_drop::SidebarDropAt>,
    pub move_dlg: Option<crate::tree::MoveDialog>,
    /// 导出 Markdown 设置.
    pub export_md: Option<crate::transfer::ExportMd>,
    /// 从其他应用导入… while open.
    pub import_apps: Option<crate::transfer::ImportApps>,
    /// 编辑 / 阅读 dropdown, and the mode button's last-frame bounds.
    pub mode_menu: bool,
    pub mode_btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The header "…" button, which the doc menu hangs from.
    pub more_btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The 快捷键 drawer, and the help button's menu (open while hovered).
    pub shortcuts: bool,
    pub(crate) focus: FocusHandle,
    pub(crate) save_task: Option<Task<()>>,
    /// Writes 最近打开 and 阅读位置 once switching documents stops (#324).
    view_state_task: Option<Task<()>>,
    /// When the oldest edit not yet on disk was made: a save waits for a
    /// pause in typing, but never longer than `SAVE_MAX_DELAY` after it.
    pub(crate) dirty_since: Option<Instant>,
    /// The open document has changes not yet on disk (cleared only by a
    /// successful save or by 放弃修改).
    pub(crate) unsaved: bool,
    /// Held back by a failed save: runs after 重试 succeeds or 放弃修改.
    pub(crate) after_save: Option<AfterSave>,
    pub(crate) editor_sub: Option<Subscription>,
    /// Opened while the first listing runs: the start document opens once it is done.
    start_later: bool,
    /// The loading layer covered the note area when the listing came back: it fades out there.
    load_cover: bool,
    _subs: Vec<Subscription>,
}


/// A macOS notification (only logged when scripted).
pub(crate) fn notify_system(title: &str, body: &str) {
    if crate::devtools::scripted() || cfg!(target_family = "wasm") {
        return eprintln!("notification: {title} / {body}");
    }
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("display notification \"{}\" with title \"{}\"", q(body), q(title));
    std::thread::spawn(move || std::process::Command::new("osascript").arg("-e").arg(script).status());
}

impl Workspace {
    /// Other active windows take the lists a background write left; `trash`
    /// only when that write touched it.
    pub(crate) fn sync_peers(&self, cx: &mut Context<Self>, entries: &crate::shared_store::Rows, trash: Option<&[crate::store::TrashEntry]>) {
        let me = cx.entity_id();
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()) {
            if !handle.is_active(cx).is_some_and(|yes| yes) || handle.entity(cx).is_ok_and(|e| e.entity_id() == me) { continue }
            let (entries, trash) = (entries.clone(), trash.map(<[_]>::to_vec));
            let _ = handle.update(cx, |ws, _, cx| {
                ws.entries.set(entries); if let Some(trash) = trash { ws.trash = trash; } ws.sort();
                cx.notify();
            });
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_window(false, window, cx)
    }

    pub fn new_window(quick: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        use crate::quick_note::Frame;
        Self::build_window(if quick { Frame::Quick } else { Frame::Main }, None, None, window, cx)
    }

    #[cfg(feature = "devtools")]
    pub fn new_document_window(document: Option<String>, opener: Option<crate::quick_note::Opener>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        use crate::quick_note::Frame;
        let frame = if document.is_some() { Frame::Document } else { Frame::Quick };
        Self::build_window(frame, document, opener, window, cx)
    }

    pub(crate) fn build_window(frame: crate::quick_note::Frame, document: Option<String>, opener: Option<crate::quick_note::Opener>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        use crate::quick_note::Frame;
        let quick = frame != Frame::Main;
        crate::settings::load();
        crate::settings::check_fonts(cx);
        // 文档字体's download list shows progress and what arrived.
        cx.observe_global::<crate::font_downloads::Tick>(|ws, cx| if ws.font_menu.is_some() { cx.notify() }).detach();
        cx.observe_global::<crate::font_downloads::Changed>(|_, cx| cx.notify()).detach();
        // cloud sync: Settings › Sync, the sidebar's marks and the conflict bars follow its status
        if cx.has_global::<crate::cloud::Cloud>() { cx.observe_global::<crate::cloud::Cloud>(|_, cx| cx.notify()).detach(); }
        if !cx.has_global::<SharedStore>() { cx.set_global(SharedStore::open()); }
        let mut store = cx.global::<SharedStore>().clone();
        // A big library's first listing goes on in the background (`loading`).
        let listed = crate::loading::begin(&mut store, cx);
        let start_later = listed.is_none();
        let entries = listed.unwrap_or_default();
        let search = cx.new(|cx| {
            let mut f = TextField::new("搜索", cx);
            f.placeholder_color = Theme::text_disabled();
            // Tab completes a tag being typed (`search_tab`)
            f.tab_events = true;
            f
        });
        let settings_filter = cx.new(|cx| {
            let mut f = TextField::new(crate::settings::tr("搜索快捷键", "Search shortcuts"), cx);
            f.placeholder_color = Theme::text_disabled();
            f
        });
        let quick_field = |placeholder: &'static str, text: &str, cx: &mut Context<Self>| cx.new(|cx| {
            let mut f = TextField::new(placeholder, cx);
            f.placeholder_color = Theme::text_disabled();
            f.set_text(text, cx);
            f
        });
        let p = crate::settings::prefs();
        let (quick_path_field, quick_name_field) = (quick_field("YYYY/MM", &p.quick_note_path, cx), quick_field("YYYYMMDD", &p.quick_note_name, cx));
        let sync_proxy_field = quick_field(crate::settings::tr("跟随系统", "System"), &p.sync_proxy, cx);
        let comment_author_field = quick_field(Box::leak(fdl_core::comments::system_author().into_boxed_str()), &p.comment_author, cx);
        // #497: the disk is looked at again at once when a window can be seen again (`disk_poll`).
        let subs = vec![
            cx.observe_window_visibility(window, |_, v, _, _| if v.is_visible() { crate::disk_poll::poke() }),
            cx.subscribe(&settings_filter, |_, _, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { cx.notify(); }),
            cx.subscribe(&quick_path_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { let t = f.read(cx).text.clone(); w.set_pref(|p| p.quick_note_path = t, cx); }),
            cx.subscribe(&quick_name_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { let t = f.read(cx).text.clone(); w.set_pref(|p| p.quick_note_name = t, cx); }),
            cx.subscribe(&comment_author_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { let t = f.read(cx).text.trim().to_string(); w.set_pref(|p| p.comment_author = t, cx) }),
            cx.subscribe(&sync_proxy_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { w.proxy_typed(f.read(cx).text.trim().to_string(), cx) }),
            // One opened unseen for files (`for_files`) has no frame of its own yet: Windows places a window only when it shows.
            cx.observe_window_bounds(window, |this, window, cx| if !this.for_files && !this.standalone() { crate::quick_note::remember(window, this.frame, cx) }),
            // What had the keys is gone (a menu closed under them): back to whoever had them before it,
            // else the nearest thing around it, else the window's own keys (`sidebar_keys`).
            cx.on_focus_lost(window, |this, window, cx| if !crate::design::focus::restore(window, cx) {
                let f = window.focus_lost_restore_target(cx).unwrap_or_else(|| this.focus.clone());
                window.focus(&f, cx);
            }),
            // The system switched between light and dark (or the app's own look changed).
            cx.observe_window_appearance(window, |this, _, cx| if crate::settings::sync_dark(cx) { crate::settings::refresh_all(this, cx); }),
            cx.observe_window_activation(window, |this, window, cx| {
                let _s = crate::devtools::span("activate");
                if window.is_window_active() {
                    if let Some(id) = &this.current { crate::quick_note::used(id, cx); }
                    // Several windows share one top-level folder in front: the one coming forward
                    // puts its own back (its pasted images, its look).
                    if let Some(id) = this.current.clone().or_else(|| this.folder_current.clone()) && this.store.set_active(&id) { cx.defer(crate::settings::top_switched); }
                    // A write of the tree on its way holds the library's lock, and lists it when it lands.
                    // Listed off the main thread, as the 2 s look lists (`relist`): listing here took 40 ms
                    // in a library of 15,000 notes, the first frames after coming forward dropped.
                    if !this.store.file_task_busy() && !this.store.loading() && !this.tree_writes_pending() {
                        let keys = this.store.top_keys_dirs().into_iter().map(|(k, _)| k).collect();
                        this.relist(keys, cx);
                        this.refresh_external(Some(window.window_handle().window_id()), cx);
                    }
                    // An attachment another program wrote meanwhile: its card says so.
                    if let Some(ed) = this.editor.clone() { ed.update(cx, |e, cx| e.files_changed(cx)); }
                    crate::update::check_if_stale(cx); crate::usage::opened(); crate::cloud::Cloud::focused(cx);
                    #[cfg(not(target_family = "wasm"))]
                    crate::qingyu::QingYu::focused(cx);
                    this.history_maybe_ask(cx); cx.notify();
                }
                else if !this.store.file_task_busy() { this.cancel_card_drag(cx); this.end_folder_drag(true, cx); this.cancel_shortcut_recording(cx); if !this.tree_writes_pending() { this.flush(cx); } }
            }),
            cx.subscribe_in(&search, window, |this, _, ev: &TextFieldEvent, window, cx| {
                match ev {
                    TextFieldEvent::Changed => {
                        this.search_sel = this.default_search_sel(cx);
                        this.search_scroll.set_offset(point(px(0.), px(0.)));
                    }
                    TextFieldEvent::Tab => this.search_tab(window, cx),
                    TextFieldEvent::Up => this.move_search_sel(-1, cx),
                    TextFieldEvent::Down => this.move_search_sel(1, cx),
                    TextFieldEvent::Submit => {
                        if let Some(ix) = this.search_sel {
                            this.pick_search(ix, window, cx)
                        }
                    }
                    TextFieldEvent::Cancel => this.close_search(window, cx),
                    _ => {}
                }
                cx.notify();
            }),
            // Last resort (the system logging out): ⌘Q and the close button
            // go through `save_before` and ask when the save fails.
            cx.on_app_quit(|this, cx| {
                crate::quick_note::persist(cx);
                this.flush_view_state();
                // A rename or move still on its way is made before the app goes.
                if !this.store.file_task_busy() { this.settle_tree_writes(cx); }
                if !this.store.file_task_busy() && !this.flush(cx) && let Some(ed) = &this.editor
                    && let Err(error) = this.store.recover_later(&ed.read(cx).core.doc) {
                    crate::logging::write(&format!("Could not preserve unsaved document: {error:#}"));
                }
                // What was written last stays a version, as when the page is left (#488).
                if !this.unsaved && let Some(id) = &this.current { this.store.forget_loaded(id); }
                async {}
            }),
        ];
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            crate::quick_note::persist(cx);
            this.update(cx, |w, cx| {
                w.cancel_shortcut_recording(cx); w.flush_view_state();
                let saved = w.save_before(cx, |w, window, cx| { w.drop_blank_quick_note(cx); w.forget_on_close(window, cx); window.remove_window() });
                if saved { w.drop_blank_quick_note(cx); w.forget_on_close(window, cx); }
                saved
            }).unwrap_or(true)
        });
        if !quick { crate::settings::watch_themes(cx); }
        // iOS: a tap on the status bar takes the page shown back to its top.
        #[cfg(target_os = "ios")]
        {
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
            let shake = tx.clone();
            gpui_ios::ios::on_status_bar_tap(move || { crate::phone::TO_TOP.store(true, std::sync::atomic::Ordering::Relaxed); tx.unbounded_send(()).ok(); });
            // And a shake undoes, as it does in every iOS text view.
            gpui_ios::ios::on_shake(move || { crate::phone::SHAKEN.store(true, std::sync::atomic::Ordering::Relaxed); shake.unbounded_send(()).ok(); });
            cx.spawn(async move |this, cx| {
                use futures::StreamExt;
                while rx.next().await.is_some() { if this.update(cx, |_, cx| cx.notify()).is_err() { break } }
            }).detach();
        }
        // Files written from outside: one look at the disk for all windows (`disk_poll`).
        crate::disk_poll::start(cx);
        // 日期提醒: one look for all windows, each reminder posted once.
        crate::reminders::start(cx);
        let settings = store.settings();
        let (sidebar_open, sidebar_width) = if quick { crate::quick_note::new_window_sidebar(opener, settings.sidebar_width.unwrap_or(theme::SIDEBAR_WIDTH)) } else { (!crate::settings::prefs().sidebar_closed, settings.sidebar_width.unwrap_or(theme::SIDEBAR_WIDTH)) };
        let alone = quick && document.as_deref().is_some_and(|id| store.local_path(id).is_some());
        // a file opened on its own starts with the page alone; the sidebar, opened by hand, lists the files beside it
        let sidebar_open = sidebar_open && !alone && frame != Frame::Standalone;
        let history_limit = store.history_limit();
        let mut ws = Workspace {
            quick_note: quick,
            frame,
            quick_made: None,
            shortcut_recording: None,
            shortcut_strokes: vec![],
            shortcut_error: None,
            settings_page: Default::default(),
            local_storage_usage: None,
            settings_from: View::Default,
            phone_nav: Default::default(),
            phone: Default::default(),
            settings_index: true,
            trash_from_settings: false,
            settings_phone: std::cell::Cell::new(false),
            history_limit,
            theme_menu: None,
            theme_anchor: Default::default(),
            lang_menu: None,
            lang_anchor: Default::default(),
            pref_menu: None,
            pref_anchors: Default::default(),
            font_menu: None,
            font_anchors: Default::default(),
            settings_filter,
            quick_path_field,
            quick_name_field,
            sync_proxy_field,
            comment_author_field,
            store,
            entries: entries.into(),
            current: None,
            editor: None,
            search,
            search_sel: None,
            // A phone starts on its page; the sidebar is a drawer it opens.
            sidebar_open: sidebar_open && !theme::compact(f32::from(window.viewport_size().width)),
            sidebar_width,
            // a sidebar taken from the main window is already there: too narrow, it hides rather than widening the window (`render`)
            sidebar_was_open: quick && sidebar_open,
            drawer_from: None,
            widen_from: None,
            keyboard_inset: 0.,
            sidebar_auto_hidden: false,
            for_files: false,
            alone,
            folder_files: None,
            sidebar_drag: false,
            folder_current: None,
            create_menu: None,
            create_nav: Default::default(),
            account_menu: None,
            crumb_menu: None,
            folder_drag: Default::default(),
            tree_writes: Default::default(),
            window: window.window_handle(),
            search_open: false,
            downloading: None,
            opening: None,
            preloaded: None,
            status: SaveStatus::Idle,
            row_menu: None,
            cloud_pop: None,
            conflicts_for: None,
            rename: None,
            file_history: Default::default(),
            nav: Default::default(),
            more_bounds: Default::default(),
            doc_menu: false,
            share_panel: None,
            #[cfg(not(target_family = "wasm"))]
            share_import: None,
            #[cfg(not(target_family = "wasm"))]
            share_import_busy: false,
            on_top: false,
            focus_mode: Default::default(),
            doc_sub: None,
            doc_sub_bounds: Rc::new(Cell::new(None)),
            doc_info: None,
            comments_page: None,
            timeline: Default::default(),
            email_login: None,
            #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
            qingyu: Default::default(),
            history: None,
            preview: None,
            version_rename: None,
            synced_note_generation: 0,
            list_scroll: ScrollHandle::new(),
            search_scroll: ScrollHandle::new(),
            search_cache: Default::default(),
            row_sub_bounds: Rc::new(Cell::new(None)),
            batch: None,
            batch_top: None,
            confirm: None,
            confirm_focus: cx.focus_handle(),
            confirm_return: None,
            dialog_focus: crate::design::DialogFocus::new(cx),
            parts: crate::regions::Parts::new(cx),
            tree_cursor: None,
            tree_lit: None,
            page_nav: crate::page_keys::PageNav::new(cx),
            view: View::Doc,
            folder_page: Default::default(),
            tabs: Default::default(),
            tab_pending: None,
            settings_scroll: ScrollHandle::new(),
            trash: vec![],
            trash_menu: None,
            trash_days_menu: false,
            mode_menu: false,
            mode_btn_bounds: Rc::new(Cell::new(None)),
            more_btn_bounds: Rc::new(Cell::new(None)),
            native_sidebar: Default::default(),
            shortcuts: false,
            folded: [false; 3],
            folded_tops: Default::default(),
            expanded: HashSet::new(),
            sidebar_here: None,
            here_from: None,
            sidebar_drop: None,
            move_dlg: None,
            export_md: None,
            import_apps: None,
            focus: cx.focus_handle(),
            save_task: None,
            view_state_task: None,
            dirty_since: None,
            unsaved: false,
            after_save: None,
            editor_sub: None,
            start_later: start_later && document.is_none() && !quick,
            load_cover: false,
            _subs: subs,
        };
        ws.sort();
        ws.load_page_view();
        // With no folder open the window shows the empty state; only a quick note
        // window starts a document of its own. The main window returns to the
        // document read last (#234), or the default folder's page when that is set; the
        // site's live demo always starts on the default folder, so visitors see the whole
        // notebook first.
        match document {
            Some(id) => { ws.reveal_in_tree(&id); ws.open(&id, window, cx); }
            None if quick => ws.new_quick_note(window, cx),
            // Still listing: the default page (under the loading layer) until it is done; the
            // window's keys work meanwhile (⌘N and search say it is still loading).
            None if ws.start_later => { ws.view = View::Default; window.focus(&ws.focus, cx); }
            None => ws.open_start(window, cx),
        }
        ws.show_warnings(cx);
        ws
    }

    /// Where the main window starts: the document read last (#234), or the default folder
    /// when that is set; the site's live demo always starts there, so
    /// visitors see the whole notebook first.
    fn open_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 文档文件夹: the folder's page (a phone's is `start_top`, picked as the window draws: its folders may still be coming).
        if crate::settings::prefs().start_folder || cfg!(target_family = "wasm") { self.view = View::Default; return }
        // the tabs and panes the window had when it closed (tabs.rs)
        if self.restore_tabs(window, cx) { return }
        // Nothing read yet (a first launch, the guides all at `opened == 0`): the default folder's
        // first document in the sidebar's order — the 欢迎使用 guide — opened and picked out in
        // the tree; else the document read last.
        let id = self.entries.iter().filter(|e| e.meta.opened > 0).max_by_key(|e| e.meta.opened).map(|e| e.id.clone())
            .or_else(|| self.default_folder().and_then(|row| self.level_entries(Some(&row)).iter().find(|e| e.meta.folder.is_none()).map(|e| e.id.clone())))
            .or_else(|| self.entries.iter().find(|e| e.meta.folder.is_none()).map(|e| e.id.clone()));
        match id {
            // The tree isn't kept between launches: the window starts with the way to its page unfolded.
            Some(id) => { self.reveal_in_tree(&id); self.open(&id, window, cx); }
            None => self.view = View::Default,
        }
    }

    /// Problems opening the libraries: kept in the top bar (not just a toast), the user should notice.
    fn show_warnings(&mut self, cx: &mut Context<Self>) {
        let warnings = self.store.take_warnings();
        if !warnings.is_empty() {
            let msg = warnings.iter().map(|s| crate::settings::diagnostic(s)).collect::<Vec<_>>().join(crate::settings::tr("；", "; "));
            self.show_toast_kind(ToastKind::Error, &msg, cx);
            self.status = SaveStatus::Failed(msg);
        }
    }

    /// The first listing came back (`loading`): the rows, and the document
    /// the window starts on unless one was opened meanwhile. The loading
    /// layer fades out over whatever the note area shows then.
    pub(crate) fn loaded(&mut self, entries: crate::shared_store::Rows, window: &mut Window, cx: &mut Context<Self>) {
        self.entries.set(entries);
        self.sort();
        self.load_page_view();
        self.load_cover = matches!(self.view, View::Default | View::Folder);
        if std::mem::take(&mut self.start_later) && self.current.is_none() && self.view == View::Default { self.open_start(window, cx); }
        self.show_warnings(cx);
        self.history_maybe_ask(cx);
        cx.notify();
    }

    /// Each top-level folder against the disk (`SharedStore::check_presence`): what was open in a
    /// folder that is gone closes unsaved-but-nothing-lost (it can't be written where it was), and
    /// the window shows the folders still there; a folder that came back is listed again.
    pub(crate) fn check_folders(&mut self, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.store.loading() || self.tree_writes_pending() { return }
        self.store.follow();
        self.tops_moved(cx);
        let (lost, back) = self.store.check_presence();
        if lost.is_empty() && back.is_empty() { return }
        // the store tells only the window asking: the others are told here
        self.presence_changed(&lost, &back, cx);
        for peer in Self::other_workspaces(cx) { peer.update(cx, |w, cx| w.presence_changed(&lost, &[], cx)); }
    }

    /// Top-level folders `lost` from the disk and `back` on it (`check_folders`): what was open in
    /// a lost one closes; a folder back is listed again here (the other windows take that list).
    fn presence_changed(&mut self, lost: &[String], back: &[String], cx: &mut Context<Self>) {
        let in_lost = |w: &Self, id: &Option<String>| id.as_deref().and_then(|id| w.store.top_of(id)).is_some_and(|k| lost.contains(&k));
        if !lost.is_empty() {
            if in_lost(self, &self.current) { self.current = None; self.editor = None; self.editor_sub = None; if self.view == View::Doc { self.view = View::Default; } }
            if in_lost(self, &self.folder_current) || self.folder_current.as_deref().and_then(crate::shared_store::top_of_row).is_some_and(|k| lost.iter().any(|l| l == k)) {
                self.folder_current = None;
                if self.view == View::Folder { self.view = View::Default; }
            }
            self.entries.set(self.store.listed_rows());
            self.sort();
            cx.defer(crate::settings::top_switched);
        }
        // back: listed as a folder just opened is (here when quick, else in the background)
        for k in back {
            if let Some(entries) = crate::loading::begin_added(&mut self.store, k, cx) { self.entries.set(entries); self.sort(); crate::entries::share_with_all(cx, self.entries.shared()); }
        }
        if !back.is_empty() { cx.defer(crate::settings::top_switched); }
        cx.notify();
    }

    /// Top-level folders `keys` listed again off the main thread (the 2 s look): each
    /// library takes over its writer when it wrote nothing meanwhile, else is listed
    /// here. False when another listing is still running (try again later).
    pub(crate) fn relist(&mut self, keys: Vec<String>, cx: &mut Context<Self>) -> bool {
        if keys.is_empty() { return true }
        let Some(writers) = self.store.begin_relist(&keys) else { return false };
        let task = cx.background_executor().spawn(async move {
            writers.into_iter().map(|(k, n, mut w)| { let e = w.list(); (k, n, w, e) }).collect::<Vec<_>>()
        });
        // end_relist runs even when this window is gone (换笔记库 replaces every root, a quick note closes):
        // left to the window it never ran, `relisting` stayed on and the library could not be changed again.
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let done = task.await;
            let entries = { let _s = crate::devtools::span("relist-adopt"); store.end_relist(done) };
            let _ = this.update(cx, |w, cx| {
                // Not mid-rename: the row under the field would be rebuilt; the next look brings it.
                if w.rename.is_some() || w.move_dlg.is_some() { return }
                w.entries.set(entries);
                w.sort();
                // one listing for every window (`disk_poll`)
                crate::entries::share_with_all(cx, w.entries.shared());
                cx.notify();
            });
        }).detach();
        true
    }

    /// While the first listing runs, what needs the whole library (search,
    /// 新建, imports) says so and does nothing.
    pub(crate) fn still_loading(&mut self, cx: &mut Context<Self>) -> bool {
        if !crate::loading::active(cx) { return false }
        self.show_toast_kind(ToastKind::Info, crate::settings::tr("文档库还在载入，稍后再试", "The library is still loading; try again in a moment"), cx);
        true
    }

    /// Most recently modified first.
    pub(crate) fn sort(&mut self) {
        let _s = crate::devtools::span("sort");
        self.reapply_pending_tree_writes();
        // The places sorted, then the entries moved once: sorting 15,000 entries in place moved
        // each (a few hundred bytes) a dozen times, 2-3 ms; a list already in order is left as is.
        let list = &self.entries;
        let mut at: Vec<u32> = (0..list.len() as u32).collect();
        at.sort_by(|&a, &b| crate::entries::newest_first(&list[a as usize], &list[b as usize]));
        if at.iter().enumerate().any(|(i, &j)| i as u32 != j) {
            let list = self.entries.edit();
            // at[dest] is the original slot to take. Walk each cycle once, marking settled slots.
            for start in 0..at.len() {
                let mut dest = start;
                loop {
                    let src = std::mem::replace(&mut at[dest], dest as u32) as usize;
                    if src == start { break }
                    list.swap(dest, src);
                    dest = src;
                }
            }
        }
        self.sync_note_rows();
    }

    pub fn query(&self, cx: &App) -> String {
        self.search.read(cx).text.trim().to_lowercase()
    }

    pub fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_here(id, window, cx);
    }

    /// `open` after an operation on the sidebar or a folder's page (创建副本, 删除): with the keys there
    /// (`sidebar_keys`), they stay, as in VS Code's Explorer: ⌘Z undoes that operation until the page is clicked.
    pub(crate) fn open_beside(&mut self, id: &str, sidebar_keys: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open(id, window, cx);
        if sidebar_keys { window.focus(&self.focus, cx); }
    }

    /// The keys are on the sidebar or a folder's page (the window itself), not in a page or a field.
    /// Under a confirmation (删除), where they were before it.
    pub(crate) fn sidebar_keys(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window)
            || (self.confirm_focus.contains_focused(window, cx) && matches!(&self.confirm_return, Some(Some(f)) if f.upgrade().is_some_and(|f| f == self.focus)))
    }

    /// Shows 正在从 iCloud 下载, reads `path` in the background (the system
    /// downloads it to answer) and opens `id` once it is here, unless another
    /// document was opened meanwhile. No retry when the read fails.
    fn download_then_open(&mut self, id: &str, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.downloading = Some(id.to_string());
        self.show_toast(crate::settings::tr("正在从 iCloud 下载…", "Downloading from iCloud…"), cx);
        let target = id.to_string();
        let read = cx.background_spawn(async move { std::fs::read(&path).map(|_| ()) });
        cx.spawn_in(window, async move |this, cx| {
            let r = read.await;
            let _ = this.update_in(cx, |w, window, cx| {
                if w.downloading.as_deref() != Some(target.as_str()) { return }
                w.downloading = None;
                match r {
                    // Listed by its name until now: its title and words come with it.
                    Ok(()) if w.store.cloud_only(&target).is_none() => { w.entries.set(w.store.list()); w.sort(); w.open(&target, window, cx); }
                    Ok(()) => w.show_toast_kind(ToastKind::Error, crate::settings::tr("这篇文档仍在从 iCloud 下载", "This document is still downloading from iCloud"), cx),
                    Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::settings::tr("从 iCloud 下载失败", "Downloading from iCloud failed")).description(e.to_string()), cx),
                }
                cx.notify();
            });
        }).detach();
    }

    /// Where the page goes while a big one is read and nothing is open yet (at launch): its title,
    /// quietly, so the window says what it is doing.
    fn opening_placeholder(&self, _cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.opening.as_deref()?;
        let title = self.entries.iter().find(|e| e.id == id).map(|e| e.title.to_string()).filter(|t| !t.is_empty()).unwrap_or_default();
        let g = crate::design::geo();
        let text = if title.is_empty() { crate::settings::tr("正在打开…", "Opening…").to_string() }
            else { format!("{} {title}…", crate::settings::tr("正在打开", "Opening")) };
        Some(div().absolute().inset_0().flex().items_center().justify_center()
            .text_size(px(g.text)).text_color(crate::design::color::muted_foreground()).child(text).into_any_element())
    }

    /// Read and parse a big Markdown page on another thread, then open it: the window (and
    /// what it shows now) stays responsive meanwhile. All that touches the library or the other
    /// windows happens in `try_open` once it is read, as for any page.
    fn load_then_open(&mut self, id: &str, job: crate::store::MarkdownLoad, window: &mut Window, cx: &mut Context<Self>) {
        self.opening = Some(id.to_string());
        let target = id.to_string();
        let read = cx.background_spawn(async move { job.run() });
        cx.spawn_in(window, async move |this, cx| {
            let r = read.await;
            let _ = this.update_in(cx, |w, window, cx| {
                if w.opening.as_deref() != Some(target.as_str()) { return }
                if w.view != View::Doc { w.opening = None; cx.notify(); return }
                w.preloaded = Some((target.clone(), r));
                w.open(&target, window, cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// An editor's word about the library, whichever tab it is in: a 数据库's 笔记 cells
    /// (`table::notes`) work on the library directly, and the lists follow.
    fn library_event(&mut self, ev: &EditorEvent, cx: &mut Context<Self>) {
        match ev {
            EditorEvent::LibraryChanged => {
                self.entries.set(self.store.list());
                self.sort();
                self.sync_sub_pages(cx);
                self.trash = self.store.list_trash();
                self.sync_peers(cx, &self.entries.shared(), Some(&self.trash));
            }
            EditorEvent::NoteSaved(n) => {
                if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == n.id) {
                    (e.title, e.icon, e.body) = (n.title.clone(), n.icon.clone(), n.body.clone());
                    e.meta = self.store.as_row(&n.id, n.meta.clone());
                }
                self.sort();
            }
            _ => return,
        }
        cx.notify();
    }

    /// Show `id`; false when it could not be opened (or the open document
    /// could not be saved first, see [`Self::save_before`]).
    pub fn try_open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let _s = crate::devtools::span("try-open");
        // Another page asked for while a big one is read (the one on screen included): that one
        // is not opened when it is ready.
        if self.opening.as_deref().is_some_and(|o| o != id) { self.opening = None; self.preloaded = None; cx.notify(); }
        // A snapshot is on screen: back to the live document before anything
        // else touches the editor.
        if self.history.is_some() { self.close_history(cx); }
        // 阅读位置: remember where the document being left was, before the
        // editor is swapped out.
        self.remember_scroll(cx);
        // A folder with a 正文 opens as that document (#357).
        if let Some(note) = self.entries.iter().find(|e| e.id == id).and_then(|e| e.note.clone()) { return self.try_open(&note, window, cx); }
        if self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some()) { return self.open_folder(id, window, cx); }
        if self.view != View::Doc {
            self.view = View::Doc;
            cx.notify();
        }
        if self.current.as_deref() == Some(id) {
            return true;
        }
        let target = id.to_string();
        // A rename or move on its way: a page it moves opens once it has landed (its file is
        // not where the library last saw it), and so does any page while this one has to be saved first.
        if (self.unsaved || self.awaits_tree_write(id)) && { let later = target.clone(); self.after_tree_writes(move |w, window, cx| w.open(&later, window, cx)) } { return false; }
        if !self.save_before(cx, move |w, window, cx| {
            w.open(&target, window, cx);
        }) {
            return false;
        }
        // 版本历史 of a 数据库 (written as it is edited): the file as it is left and as it is
        // opened is kept as a version; a file unchanged since the newest version adds nothing
        let table = |w: &Self, i: &str| w.entries.iter().any(|e| e.id == i && e.meta.kind == crate::store::DocKind::Table);
        if let Some(cur) = self.current.clone() && table(self, &cur) { let _ = self.store.snapshot_table(&cur, true); }
        if table(self, id) { let _ = self.store.snapshot_table(id, true); }
        // Still only in iCloud (#406): reading it downloads it, which can take
        // as long as the network does, so it is read off the main thread.
        if let Some(path) = self.store.cloud_only(id) {
            if self.downloading.as_deref() != Some(id) { self.download_then_open(id, path, window, cx); }
            return false;
        }
        self.downloading = None;
        // A big Markdown page is read and parsed off the main thread first, then opened here.
        let preloaded = self.preloaded.take().filter(|(i, _)| i == id).map(|(_, r)| r);
        if preloaded.is_none() && let Some(job) = self.store.markdown_load(id) {
            if self.opening.as_deref() != Some(id) { self.load_then_open(id, job, window, cx); }
            return false;
        }
        self.opening = None;
        // The baseline is the library's, by id: a twin through a nested top-level folder (another library) sets its own.
        let shared = cx.windows().into_iter().filter(|w| w.window_id() != window.window_handle().window_id()).filter_map(|w| w.downcast::<Workspace>())
            .any(|w| w.update(cx, |ws, _, _| ws.current.as_deref() == Some(id) || !ws.parked_editors(id).is_empty()).unwrap_or(false))
            || !self.parked_editors(id).is_empty()
            || !crate::table::note_editors(id, None).is_empty();
        let loaded = match preloaded { Some(r) => r.and_then(|read| self.store.finish_markdown_load(id, read, shared)), None => self.store.load_for_edit(id, shared) };
        let doc = match loaded {
            Ok(d) => d,
            Err(e) => {
                self.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::settings::tr("打开文档失败", "Opening the document failed")).description(crate::settings::diagnostic(&e.to_string())), cx);
                cx.notify();
                return false;
            }
        };
        let meta = self.entries.iter().find(|e| e.id == id).map(|e| e.meta.clone());
        let modified = meta.as_ref().map_or_else(crate::time::now, |m| m.modified);
        let width = meta.as_ref().and_then(|m| m.width);
        let pinned = meta.as_ref().is_some_and(|m| !m.catalogue_closed);
        let editor = cx.new(|cx| {
            let mut e = Editor::new(doc, modified, width, window, cx);
            e.cat_pinned = pinned;
            e.markdown = meta.as_ref().is_some_and(|m| m.markdown);
            e.core.markdown = e.markdown;
            e.board_file = meta.as_ref().is_some_and(|m| m.kind == crate::store::DocKind::Board);
            e.table_file = meta.as_ref().is_some_and(|m| m.kind == crate::store::DocKind::Table);
            if let Some(m) = &meta {
                e.created = m.created;
                e.info = m.info;
                if !e.board_file && !e.table_file { e.set_read_only(m.reading, cx); }
                // a build without 数据库 shows a table file's page as a placeholder, not to be edited
            }
            e
        });
        // Reuse the live state, including unsaved edits and undo history.
        if let Some(peer) = self.document_peers(id, window, cx).first() {
            let core = peer.read(cx).core.clone();
            editor.update(cx, |e, cx| e.receive_document(&core, cx));
        }
        // 阅读位置: back to where this document was left, on its first frame.
        let top = self.store.scroll_top(id);
        editor.update(cx, |e, _| e.restore_top = top);
        self.editor_sub = Some(cx.subscribe_in(&editor, window, |this, ed, ev: &EditorEvent, window, cx| match ev {
            // a tab behind (tabs.rs): only what touches the library is the window's
            EditorEvent::LibraryChanged | EditorEvent::NoteSaved(_) => this.library_event(ev, cx),
            _ if this.editor.as_ref() != Some(ed) => {}
            EditorEvent::Changed => {
                // 阅读模式 put the document back: nothing to save.
                let rejected = this.editor.clone().is_some_and(|ed| ed.update(cx, |e, cx| e.reject_read_only_edit(cx)));
                if !rejected {
                    this.sync_document(window, cx);
                    this.schedule_save(window, cx);
                }
            }
            EditorEvent::Mode(reading) => this.set_mode(*reading, window, cx),
            EditorEvent::Info(info) => this.set_info_row(*info),
            EditorEvent::Save => {
                if !this.flush(cx) { this.confirm = Some(Confirm::SaveFailed); cx.notify(); }
            }
            EditorEvent::Search(q) => {
                this.open_search(window, cx);
                this.search.update(cx, |s, cx| s.set_text(q, cx));
                this.search_sel = this.default_search_sel(cx);
            }
            EditorEvent::OpenRelative(url) => this.open_relative(url, window, cx),
            EditorEvent::OpenFile(path) => this.open_in_own_window(path, window, cx),
            EditorEvent::OpenDoc(id) => this.open(id, window, cx),
            EditorEvent::OpenDocAt(id, ordinal) => this.open_at(id, *ordinal, window, cx),
            EditorEvent::HideRefs => this.ask_refs(false, cx),
            // from inside the editor's own update: leave once that finishes
            EditorEvent::FocusEscape => cx.defer_in(window, |w, window, cx| w.leave_focus(window, cx)),
            EditorEvent::HistoryEscape => {
                // Arrives from inside the editor's own update: leave the
                // preview (then the drawer) once that finishes.
                let this = cx.entity();
                cx.defer(move |cx| {
                    this.update(cx, |w, cx| {
                        if w.preview.is_some() { w.exit_preview(cx) } else { w.close_history(cx) }
                    });
                });
            }
            EditorEvent::Duplicate => {
                if let Some(id) = this.current.clone() {
                    this.duplicate_doc(&id, window, cx);
                }
            }
            EditorEvent::CloudPick(record, keep) => { let (r, k) = (record.clone(), *keep); cx.defer_in(window, move |w, _, cx| w.resolve_conflict(r, k, cx)); }
            EditorEvent::Leave => cx.defer_in(window, |this, window, cx| this.leave_board(window, cx)),
            EditorEvent::Catalogue(pinned) => {
                if let Some(id) = this.current.clone() {
                    if let Some(e) = this.entries.edit().iter_mut().find(|e| e.id == id) {
                        e.meta.catalogue_closed = !pinned;
                    }
                    let _ = this.store.set_catalogue(&id, *pinned);
                }
            }
        }));
        // Opening a document puts the caret in it, unless the user is typing a search.
        // Not on iOS, where a focused editor brings up the keyboard: a tap in the text does.
        if !self.search_open && !cfg!(mobile) {
            { let f = editor.read(cx).focus.clone(); window.focus(&f, cx); }
        }
        // A 画板 opens straight into its board, over the whole window.
        editor.update(cx, |e, cx| { e.open_board_file(window, cx); e.open_table_file(window, cx); });
        self.hold_visit(id);
        if let Some(m) = self.store.touch(id) && self.entries.iter().any(|e| e.id == id) {
            self.edit_rows_everywhere(cx, |rows| if let Some(e) = rows.iter_mut().find(|e| e.id == id) { e.meta.opened = m.opened; });
        }
        self.schedule_view_state(cx);
        if let Some(previous) = &self.current
            && self.document_peers(previous, window, cx).is_empty() { self.store.forget_loaded(previous); }
        self.editor = Some(editor);
        self.current = Some(id.to_string());
        if self.standalone() && let Some(editor) = &self.editor {
            window.set_window_title(&display_title(&editor.read(cx).core.doc.title.text));
        }
        // The disk loop looks at the new document's file now (a page read off the main thread may have
        // been written meanwhile, its change reported while another was open), and follows its folder
        // if it is outside the top-level folders.
        crate::disk_watch::look_again();
        // Pasted images, 数据库 and 画板 belong to this document's top-level folder, and it has its own look.
        if self.store.set_active(id) { cx.defer(crate::settings::top_switched); }
        // Web images pasted earlier whose download landed after it closed (#220).
        if let Some(e) = self.editor.clone() { e.update(cx, |e, cx| e.adopt_remote(cx)); }
        crate::quick_note::used(id, cx);
        self.nav.visit(id);
        // The sidebar's folders stay as they are (#556): a hidden page marks its folded folder (`here_row`).
        self.sync_sub_pages(cx);
        self.status = SaveStatus::Idle;
        self.row_menu = None;
        self.doc_menu = false;
        self.share_panel = None;
        self.doc_sub = None;
        self.mode_menu = false;
        cx.notify();
        true
    }

    /// ⌘N / the 文件 menu: create the 快捷新建 type (a fixed one, or the last
    /// one made from the 新建 menu) in the current place.
    pub fn new_doc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parent = self.creation_parent();
        self.create_doc(self.quick_markdown(parent.as_deref()), parent, window, cx);
    }

    /// A 快速笔记 window's own note: in the top-level folder Settings › 文档库 picks (2.8),
    /// else the first open top-level folder; there in its 子文件夹, named by the 名称格式.
    fn new_quick_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = crate::settings::prefs();
        let now = crate::time::now();
        let top = self.store.quick_note_folder().map(|k| crate::shared_store::top_row(&k));
        let path: Vec<String> = p.quick_note_path.split(['/', '\\']).map(str::trim).filter(|s| !matches!(*s, "" | "." | "..")).map(|s| crate::time::expand_date(s, now)).collect();
        let parent = if path.is_empty() { top } else {
            self.store.folder_at(top.as_deref(), &path.iter().map(String::as_str).collect::<Vec<_>>()).unwrap_or_else(|e| {
                crate::logging::write(&format!("Could not make the quick note folder {}: {e:#}", p.quick_note_path));
                top
            })
        };
        let title = crate::time::expand_date(p.quick_note_name.trim(), now);
        self.create_titled(self.quick_markdown(parent.as_deref()), parent, title.clone(), window, cx);
        self.quick_made = self.current.clone().map(|id| (id, title));
    }

    /// ⌘W: the window goes once its note is saved (an empty 快速笔记 to the 回收站 first).
    pub(crate) fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::quick_note::persist(cx);
        self.save_tabs();
        if self.save_before(cx, |w, window, cx| { w.drop_blank_quick_note(cx); w.forget_on_close(window, cx); window.remove_window() }) { self.drop_blank_quick_note(cx); self.forget_on_close(window, cx); window.remove_window(); }
    }

    /// The window is going, saved: the text of its page as last read or written (kept to tell
    /// this app's writes from another program's) goes too, unless another window shows the
    /// page, as when a page is left. A window closed on a 100 MB file kept its 100 MB.
    fn forget_on_close(&mut self, window: &Window, cx: &mut Context<Self>) {
        // the tabs behind go first, so they don't count as other views of their pages (tabs.rs)
        let parked = self.tabs.parked_pages();
        self.tabs = Default::default();
        if !self.unsaved && let Some(id) = self.current.clone() && self.document_peers(&id, window, cx).is_empty() { self.store.forget_loaded(&id); }
        for id in parked { if self.document_peers(&id, window, cx).is_empty() { self.store.forget_loaded(&id); } }
    }

    /// The note this 快速笔记 window made, still as it was made, to the 回收站 (when
    /// that is set): the window is closing.
    fn drop_blank_quick_note(&mut self, cx: &mut Context<Self>) {
        if !crate::settings::prefs().quick_note_drop_empty { return }
        let Some((id, title)) = self.quick_made.take() else { return };
        let Some(ed) = self.editor.clone().filter(|_| self.current.as_ref() == Some(&id)) else { return };
        let mut doc = ed.read(cx).core.doc.clone();
        if doc.title.text == title { doc.title = Default::default(); }
        if !doc.is_blank() { return }
        match self.store.delete(&id) {
            Ok(()) => { self.editor = None; self.current = None; }
            Err(e) => crate::logging::write(&format!("Could not remove the empty quick note: {e:#}")),
        }
    }

    /// Ask before 删除: a confirmation, then the 回收站.
    pub fn ask_delete(&mut self, id: &str, cx: &mut Context<Self>) {
        crate::phone::haptic(crate::phone::Haptic::Warning);
        self.row_menu = None;
        self.doc_menu = false;
        self.doc_sub = None;
        // A document with children goes with them, folder and all.
        self.confirm = Some(Confirm::Delete { ids: vec![self.row_of(id)], batch: false });
        cx.notify();
    }

    /// Move documents to the trash; if the open one goes, open the next.
    pub fn delete_docs(&mut self, ids: &[String], window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy { return; }
        let later = ids.to_vec();
        if self.after_tree_writes(move |w, window, cx| w.delete_docs(&later, window, cx)) { return; }
        // A top-level folder's row is never deleted this way: it leaves the sidebar (从侧栏移除).
        let ids: Vec<String> = ids.iter().filter(|id| crate::shared_store::top_of_row(id).is_none()).cloned().collect();
        let ids = &ids[..];
        // A page goes with its child pages: each topmost page is
        // trashed as one item that carries its subtree.
        let tree = crate::tree::Tree::new(&self.entries);
        let mut all: Vec<(String, Option<String>)> = vec![];
        for id in &tree.outermost(ids) {
            for d in tree.subtree(id) {
                if !all.iter().any(|(x, _)| *x == d) {
                    let root = (d != *id).then(|| id.clone());
                    all.push((d, root));
                }
            }
        }
        let groups = all;
        let all: Vec<String> = groups.iter().map(|(d, _)| d.clone()).collect();
        // A folder that is (or holds) a top-level folder of its own takes it off the sidebar.
        let dirs: Vec<std::path::PathBuf> = all.iter().filter(|id| self.entries.iter().any(|e| e.id == **id && e.meta.folder.is_some())).filter_map(|id| self.store.folder_dir(Some(id))).collect();
        let inner: Vec<String> = self.store.tops_within(&dirs).into_iter().map(|(k, _)| k).collect();
        let going = |ws: &Workspace, id: &String| all.contains(id) || ws.store.top_of(id).is_some_and(|k| inner.contains(&k)) || all.iter().any(|a| ws.store.same_file(a, id));
        for handle in cx.windows().into_iter().filter(|w| w.window_id() != window.window_handle().window_id()) {
            if let Some(handle) = handle.downcast::<Workspace>()
                && handle.update(cx, |ws, _, _| ws.current.as_ref().is_some_and(|id| going(ws, id))).unwrap_or(false)
            {
                self.show_toast_kind(ToastKind::Error, crate::settings::text("请先关闭正在编辑这些文档的其他窗口，再删除"), cx);
                return;
            }
        }
        // The page in front going: its folder's page comes after, as when it is left by 返回.
        // (Or the view may have let it go already, its file gone: the folder's page all the same.)
        let back_to = self.current.as_ref().filter(|c| going(self, c)).map(|c| self.row_of(c))
            .and_then(|r| self.entries.iter().find(|e| e.id == r).and_then(|e| e.meta.parent.clone()).or_else(|| self.store.top_of(&r).map(|k| crate::shared_store::top_row(&k))));
        // The folder page in front going (or a folder holding it): the folder it is in comes after,
        // or its top-level folder's page, never another top-level folder's (the first row).
        let folder_back = self.folder_current.as_ref().filter(|f| going(self, f)).and_then(|f| {
            let mut up = self.entries.iter().find(|e| e.id == *f).and_then(|e| e.meta.parent.clone());
            while let Some(p) = up.clone().filter(|p| going(self, p)) { up = self.entries.iter().find(|e| e.id == p).and_then(|e| e.meta.parent.clone()) }
            up.or_else(|| self.store.top_of(f).map(|k| crate::shared_store::top_row(&k)))
        });
        if self.current.as_ref().is_some_and(|c| going(self, c)) {
            let retry = ids.to_vec();
            if !self.save_before(cx, move |w, window, cx| w.delete_docs(&retry, window, cx)) {
                return;
            }
        }
        let Some(task_guard) = self.store.begin_file_task() else { return };
        // Off the sidebar before its folder goes (nothing is written there afterwards); back with 撤销.
        let taken = if inner.is_empty() { vec![] } else { self.store.take_tops_within(&dirs) };
        if !taken.is_empty() {
            if self.current.as_ref().is_some_and(|c| self.store.top_of(c).is_none()) { self.save_task = None; self.unsaved = false; self.current = None; self.editor = None; self.editor_sub = None; }
            self.tops_changed(cx);
        }
        // A selection may span top-level folders: one writer, and one write, per top-level folder.
        let mut writers: Vec<(String, crate::store::Store, Vec<(String, Option<String>)>)> = vec![];
        for g in groups {
            let Some(key) = self.store.top_of(&g.0) else { continue };
            match writers.iter_mut().find(|(k, _, _)| *k == key) {
                Some((_, _, v)) => v.push(g),
                None => if let Some(w) = self.store.top_writer(&key) { writers.push((key, w, vec![g])); },
            }
        }
        let keys = self.sidebar_keys(window, cx);
        let task = cx.background_executor().spawn(async move {
            let (mut done, mut listed) = (DeletedDocs { deleted: vec![], errors: vec![], changes: vec![] }, vec![]);
            for (key, mut writer, groups) in writers {
                let journal = writer.track_file_changes();
                // One write for all of them: each index write waits for the disk.
                let (deleted, result) = writer.delete_many(&groups);
                done.deleted.extend(deleted);
                done.errors.extend(result.err().map(|e| crate::localized_format!("删除失败：{}", "Could not delete document: {}", crate::settings::diagnostic(&e.to_string()))));
                let warnings = writer.take_warnings();
                listed.push(ListedDocs { root: key, entries: writer.list().into(), trash: writer.list_trash(), warnings });
                done.changes.extend(journal.take());
            }
            (done, listed)
        });
        // The rows go now; the list read back when the files have moved
        // replaces this, bringing back anything that could not go.
        let all: std::collections::HashSet<String> = all.into_iter().collect();
        self.entries.edit().retain(|e| !all.contains(&e.id));
        self.batch = None;
        self.row_menu = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (done, lists) = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                let mut listed = ListedDocs { root: String::new(), entries: w.entries.shared(), trash: w.trash.clone(), warnings: vec![] };
                for l in lists {
                    listed.entries = w.store.merge_entries(&l.root, std::sync::Arc::unwrap_or_clone(l.entries));
                    listed.trash = w.store.merge_trash(&l.root, l.trash);
                    listed.warnings.extend(l.warnings);
                }
                if w.current.as_ref().is_some_and(|c| done.deleted.contains(c)) {
                    w.save_task = None;
                    w.unsaved = false;
                    w.current = None;
                    w.editor = None;
                    w.editor_sub = None;
                }
                w.sync_peers(cx, &listed.entries, Some(&listed.trash));
                w.entries.set(listed.entries); w.trash = listed.trash;
                let mut back_to = back_to;
                if w.folder_current.as_ref().is_some_and(|id| done.deleted.contains(id)) {
                    w.folder_current = None;
                    if w.view == View::Folder { w.view = View::Default; back_to = folder_back.or(back_to); }
                }
                w.row_menu = None;
                let folder_left = back_to.filter(|f| matches!(w.view, View::Doc | View::Default) && (w.entries.iter().any(|e| e.id == *f) || crate::shared_store::top_of_row(f).is_some_and(|k| w.store.top_path(k).is_some())));
                // Opening waits while a file task runs (`save_before`): this one is done.
                if w.current.is_none() && let Some(f) = folder_left { drop(task_guard); w.open_folder(&f, window, cx); }
                else if w.current.is_none() && w.view != View::Folder {
                    let view = w.view;
                    match w.entries.first().map(|e| e.id.clone()) {
                        Some(next) => { w.open_beside(&next, keys, window, cx); w.view = view; }
                        None => w.view = if view == View::Doc { View::Default } else { view },
                    }
                }
                let token = w.remember_file_changes(done.changes, crate::settings::tr("删除", "Delete"));
                // One whose folder could not go stays on the sidebar.
                let (stayed, taken): (Vec<_>, Vec<_>) = taken.into_iter().partition(|t| fdl_core::vfs::PathExt::fs_is_dir(t.path.as_path()));
                if !stayed.is_empty() { w.store.put_back(stayed); w.tops_changed(cx); }
                if !taken.is_empty() { w.file_change_took_tops(token, taken); }
                w.sync_sub_pages(cx);
                let mut errors = done.errors;
                errors.extend(listed.warnings.iter().map(|s| crate::settings::diagnostic(s)));
                if errors.is_empty() { w.show_toast(crate::settings::text("删除成功"), cx); }
                else {
                    let msg = errors.join("；");
                    w.show_toast_kind(ToastKind::Error, &msg, cx);
                    w.status = SaveStatus::Failed(msg);
                }
                cx.notify();
            });
        }).detach();
    }

    pub fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut on = false;
        // A new pin goes on top of 置顶 (`fdl_core::pins`).
        let key = fdl_core::pins::top_key(&fdl_core::pins::sorted(self.entries.iter()));
        if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id) {
            e.meta.pinned = !e.meta.pinned;
            on = e.meta.pinned;
            e.meta.pin_order = on.then_some(key);
            let _ = self.store.set_pin(id, on.then(|| e.meta.pin_order.clone()));
        }
        self.sort();
        self.row_menu = None;
        self.show_toast(if on { crate::settings::text("已添加到“置顶”") } else { crate::settings::text("已从“置顶”移除") }, cx);
        cx.notify();
    }

    /// 退出 on a standalone 画板: save it, close it, and show the folder it
    /// is in (the default page at the top).
    fn leave_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush(cx) { return; }
        let Some(id) = self.current.take() else { return };
        self.editor = None;
        self.editor_sub = None;
        if self.document_peers(&id, window, cx).is_empty() { self.store.forget_loaded(&id); }
        match self.entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.clone()) {
            Some(p) => { self.open_folder(&p, window, cx); }
            None => self.show_view(View::Default, cx),
        }
        cx.notify();
    }

    /// Switch the main pane to a page (the default one, 回收站, 设置) or back to the document.
    pub fn show_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.close_history(cx);
        // 阅读位置: leaving the document with ⌘H or 回收站 also counts.
        if view != View::Doc { self.remember_scroll(cx) }
        // 设置's 返回 goes back here. 回收站 sits in 设置's sidebar: going there and back keeps it.
        if matches!(view, View::Settings | View::Trash) && !matches!(self.view, View::Settings | View::Trash) { self.settings_from = self.view; self.settings_index = true; self.trash_from_settings = false; }
        if view == View::Trash {
            self.trash = self.store.list_trash();
        }
        self.view = view;
        self.row_menu = None;
        self.trash_menu = None;
        self.trash_days_menu = false;
        self.theme_menu = None;
        self.lang_menu = None;
        self.pref_menu = None;
        self.close_font_menu(cx);
        cx.notify();
    }

    /// A success toast (删除成功, 移动成功 …).
    pub fn show_toast(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.show_toast_kind(ToastKind::Success, msg, cx);
    }

    pub fn show_toast_kind(&mut self, kind: ToastKind, msg: &str, cx: &mut Context<Self>) {
        self.show_toast_with(crate::design::Toast::new(kind, msg.to_string()), cx);
    }

    /// The work an Info toast said was under way (正在导入…) is done: that toast goes.
    pub fn dismiss_progress(&mut self, title: &str, cx: &mut Context<Self>) {
        crate::design::toast::dismiss_where(self.window, |tone, t| tone == ToastKind::Info && t == title, cx);
    }

    /// A toast with a description, an action or a close button, in front of this window's stack.
    pub fn show_toast_with(&mut self, t: crate::design::Toast, cx: &mut Context<Self>) {
        crate::design::toast::show(self.window, t, cx);
    }

    /// 重命名: the row's title turns into an input; Enter or clicking away saves, Esc cancels.
    pub fn start_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A top-level folder's row renames its folder on disk (2.11), where that is allowed.
        if crate::shared_store::top_of_row(id).is_some_and(|k| !self.store.can_rename_folder_top(k)) { return; }
        let Some(title) = self.entries.iter().find(|e| e.id == id).map(|e| e.title.trim().to_string()) else { return };
        let field = cx.new(|cx| {
            let mut f = TextField::new(crate::model::UNTITLED, cx);
            f.set_text(&title, cx);
            f.select_all_text(cx);
            f
        });
        let focus = field.focus_handle(cx);
        window.focus(&focus, cx);
        let subs = vec![
            cx.subscribe_in(&field, window, |w, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => w.finish_rename(true, window, cx),
                TextFieldEvent::Cancel => w.finish_rename(false, window, cx),
                _ => {}
            }),
            cx.on_blur(&focus, window, |w, window, cx| w.finish_rename(true, window, cx)),
        ];
        self.rename = Some(Rename { id: id.to_string(), field, _subs: subs });
        // The row may be hidden: show it in the sidebar.
        self.sidebar_open = true;
        self.reveal_in_tree(id);
        self.row_menu = None;
        cx.notify();
    }

    fn finish_rename(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.rename.take() else { return };
        let refocus = r.field.read(cx).is_focused(window);
        let title = r.field.read(cx).text.trim().to_string();
        let old = self.entries.iter().find(|e| e.id == r.id).map(|e| e.title.trim().to_string());
        if let Some(key) = crate::shared_store::top_of_row(&r.id) {
            if commit && old.is_some_and(|o| o != title) { self.rename_folder_top(key, &title, window, cx); }
            cx.notify();
            return;
        }
        // A document with children is renamed through its 正文, which renames the folder too.
        let row = r.id.clone();
        let r = Rename { id: self.note_or(&r.id), ..r };
        if commit && old.is_some_and(|o| o != title) {
            if let Some(peer) = self.document_peers(&r.id, window, cx).first() {
                peer.update(cx, |e, cx| e.set_title(&title, cx));
            } else {
                // The open document's words are on disk before its file is written with the new title.
                if self.current.as_deref() == Some(r.id.as_str()) && !self.flush(cx) { return; }
                // Shown now, written off this thread (`tree_writes.rs`); a failure comes back to this field.
                self.rename_ahead(&row, &r.id, &title, cx);
            }
        }
        // the keys back to the sidebar, as VS Code's Explorer keeps them: ⌘Z right away undoes the rename
        if refocus { window.focus(&self.focus, cx); }
        self.sync_sub_pages(cx);
        cx.notify();
    }

    pub(crate) fn document_peers(&self, id: &str, window: &Window, cx: &mut Context<Self>) -> Vec<Entity<Editor>> {
        cx.windows().into_iter().filter(|w| w.window_id() != window.window_handle().window_id())
            .filter_map(|w| w.downcast::<Workspace>())
            .filter_map(|w| w.update(cx, |ws, _, _| {
                // The same file listed through two nested top-level folders is one document (workspaces.md 2.6).
                let front = ws.current.as_deref().is_some_and(|c| ws.preview.is_none() && ws.store.same_file(c, id)).then(|| ws.editor.clone()).flatten();
                Some(front.into_iter().chain(ws.parked_editors(id)).collect::<Vec<_>>())
            }).ok().flatten())
            .flatten()
            // this window's tabs behind, and its other panes (tabs.rs)
            .chain(self.parked_editors(id))
            // A 数据库's 记录详情 showing it as a note is one document with this page too (#488).
            .chain(crate::table::note_editors(id, None)).collect()
    }

    /// The windows (but one being updated now) whose page is `id`'s file, with their editors: a note
    /// open in a 数据库's 记录详情 is one document with them, as two windows on one page are (#488).
    pub(crate) fn showing(id: &str, cx: &mut App) -> Vec<(Entity<Self>, Entity<Editor>)> {
        cx.windows().into_iter().filter_map(|h| h.downcast::<Workspace>()).filter_map(|h| h.update(cx, |ws, _, cx| {
            let ed = ws.editor.clone().filter(|_| ws.preview.is_none() && ws.current.as_deref().is_some_and(|c| ws.store.same_file(c, id)))?;
            Some((cx.entity(), ed))
        }).ok().flatten()).collect()
    }

    /// A note edited in 记录详情: each window showing it as a page takes the edit, as from a
    /// sibling window (`sync_document`), and can save it if the note's panel closes first.
    pub(crate) fn mirror_note(id: &str, core: &crate::editor::core::Core, cx: &mut App) {
        for h in cx.windows().into_iter().filter_map(|h| h.downcast::<Workspace>()) {
            let parked = h.update(cx, |ws, _, _| { ws.parked_unsaved(id, &[], true); ws.parked_editors(id) }).unwrap_or_default();
            for ed in parked { ed.update(cx, |e, cx| e.receive_document(core, cx)); }
        }
        for (ws, ed) in Self::showing(id, cx) {
            ed.update(cx, |e, cx| e.receive_document(core, cx));
            ws.update(cx, |ws, cx| {
                for entry in ws.entries.edit().iter_mut().filter(|e| e.id == id) { entry.title = core.doc.title.text.clone(); entry.icon = core.doc.icon.clone(); }
                ws.unsaved = true;
                cx.notify();
            });
        }
    }

    /// 阅读位置: hand the open document's scroll offset to the library, so
    /// coming back to it lands where it was left.
    pub(crate) fn remember_scroll(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(editor)) = (self.current.clone(), self.editor.clone()) else { return };
        let top = editor.read(cx).scroll_top();
        self.store.remember_scroll(&id, top);
        self.schedule_view_state(cx);
    }

    /// 最近打开 and 阅读位置 go to disk once documents stop changing for a
    /// moment: each write syncs fully, which made quick switching stall (#324).
    pub(crate) fn schedule_view_state(&mut self, cx: &mut Context<Self>) {
        self.view_state_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(600)).await;
            let _ = this.update(cx, |w, _| w.flush_view_state());
        }));
    }

    pub(crate) fn flush_view_state(&mut self) {
        self.view_state_task = None;
        let _s = crate::devtools::span("view-state");
        if let Err(e) = self.store.flush_view_state() { crate::logging::write(&format!("Could not save the reading position: {e:#}")); }
    }

    pub(crate) fn sync_document(&mut self, window: &Window, cx: &mut Context<Self>) {
        // The previewed snapshot is not the live document: never hand it to a
        // sibling window.
        if self.preview.is_some() { return }
        let (Some(id), Some(editor)) = (self.current.clone(), self.editor.clone()) else { return };
        let peers = self.document_peers(&id, window, cx);
        if peers.is_empty() { return; }
        let core = editor.read(cx).core.clone();
        let twins = self.store.twin_ids(&id);
        for peer in peers { peer.update(cx, |e, cx| e.receive_document(&core, cx)); }
        for handle in cx.windows().into_iter().filter(|w| w.window_id() != window.window_handle().window_id()).filter_map(|w| w.downcast::<Workspace>()) {
            let _ = handle.update(cx, |ws, _, cx| {
                for entry in ws.entries.edit().iter_mut().filter(|e| e.id == id || twins.contains(&e.id)) {
                    entry.title = core.doc.title.text.clone();
                    entry.icon = core.doc.icon.clone();
                }
                // Every remaining view can save the latest state if its sibling closes.
                if ws.current.as_ref().is_some_and(|c| *c == id || twins.contains(c)) { ws.unsaved = true; }
                ws.parked_unsaved(&id, &twins, true);
                cx.notify();
            });
        }
        self.parked_unsaved(&id, &twins, true);
    }

    pub(crate) fn schedule_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview.is_some() { return }
        self.status = SaveStatus::Saving;
        if !self.unsaved || self.dirty_since.is_none() {
            self.dirty_since = Some(Instant::now());
        }
        self.unsaved = true;
        // Each edit replaces the timer (dropping a Task cancels it), so steady
        // typing would put the save off for as long as it lasts: the deadline
        // caps that at SAVE_MAX_DELAY after the oldest unsaved edit.
        let left = SAVE_MAX_DELAY.saturating_sub(self.dirty_since.map_or(Duration::ZERO, |t| t.elapsed()));
        let delay = SAVE_DELAY.min(left);
        // Keep the list title live while typing; the body/snippet updates on save.
        if let (Some(id), Some(ed)) = (&self.current, &self.editor) {
            let title = ed.read(cx).core.doc.title.text.clone();
            if let Some(e) = self.entries.edit().iter_mut().find(|e| &e.id == id) {
                e.title = title;
            }
        }
        self.save_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            Self::tree_writes_landed(&this, cx).await;
            let _ = this.update(cx, |w, cx| w.flush(cx));
        }));
        cx.notify();
    }

    /// When the soonest reminder after `from` is due, in `due_reminders`' terms.
    pub(crate) fn next_reminder(&self, from: i64, cx: &App) -> Option<i64> {
        let open = self.editor.as_ref().map(|e| e.read(cx).core.reminders());
        self.entries.iter().flat_map(|e| match &open {
            Some(rs) if self.current.as_deref() == Some(e.id.as_str()) => rs.iter().filter(|r| r.should_notify && r.notify > from).map(|r| r.notify).min(),
            _ => e.reminders.iter().filter(|r| r.should_notify && r.notify > from).map(|r| r.notify).min(),
        }).min()
    }

    /// What fell due after `from` up to `to`: each page's id, title, time and notification, for
    /// `reminders` to post once over all windows.
    pub(crate) fn due_reminders(&self, from: i64, to: i64, cx: &App) -> Vec<crate::reminders::Due> {
        // The open document's reminders are read live (unsaved edits too).
        let open = self.editor.as_ref().map(|e| e.read(cx).core.reminders());
        let mut due = vec![];
        for e in &self.entries {
            let rs = match &open {
                Some(rs) if self.current.as_deref() == Some(e.id.as_str()) => rs,
                _ => &e.reminders,
            };
            for r in rs.iter().filter(|r| r.should_notify && from < r.notify && r.notify <= to) {
                due.push((e.id.clone(), display_title(&e.title).to_string(), r.notify, crate::editor::reminder::notification(r)));
            }
        }
        due
    }

    /// The current window can already be in a GPUI input callback. update
    /// skips windows on the stack, whereas reading their top-level folder would panic.
    pub(crate) fn other_workspaces(cx: &mut Context<Self>) -> Vec<Entity<Self>> {
        let me = cx.entity_id();
        cx.windows().into_iter().filter_map(|h| h.update(cx, |root, _, _| root.downcast::<Self>().ok()).ok().flatten())
            .filter(|peer| peer.entity_id() != me).collect()
    }

    /// `on_stack`: the window being updated, if any (it can't be read now; it is this one).
    /// False when the file wasn't settled (unreadable or half written, a 画板
    /// mid-gesture): the 2 s poll looks again even if the file stays as it is.
    /// Edits here go first, as a save: one that finds the file changed refuses
    /// to write over it (保存失败: 重试, 另存副本, 重新载入), a document and a 画板 alike.
    pub(crate) fn refresh_external(&mut self, on_stack: Option<gpui::WindowId>, cx: &mut Context<Self>) -> bool {
        if self.preview.is_some() || self.store.file_task_busy() || self.tree_writes_pending() || matches!(self.confirm, Some(Confirm::SaveFailed)) { return false }
        let Some(id) = self.current.clone() else { return true };
        if !self.unsaved { self.follow_moved_links(cx); }
        if self.store.kind(&id) == crate::store::DocKind::Table { return true }
        if self.unsaved {
            self.flush(cx);
            return true
        }
        // A 画板 in the middle of a drag or a text: its file is looked at again once it ends.
        if self.editor.as_ref().is_some_and(|e| e.read(cx).board_busy(cx)) { return false }
        // A newly opened sibling can be clean while its source view still has a pending edit.
        if cx.windows().into_iter().filter(|h| Some(h.window_id()) != on_stack).filter_map(|h| h.downcast::<Workspace>()?.entity(cx).ok())
            .filter(|p| p.entity_id() != cx.entity_id())
            .any(|p| { let w = p.read(cx); w.unsaved && w.current.as_ref().is_some_and(|c| self.store.same_file(c, &id)) }) { return true }
        match self.store.with(Some(&id), |s| s.refresh_external(&id)) {
            Ok(Some(doc)) => { self.adopt_external(&id, doc, cx); true }
            Ok(None) => true,
            Err(_) => false,
        }
    }

    /// A move rewrote the open document's links to files on disk
    /// (`Store::follow_moved_links`): every window showing it follows, so no
    /// save writes the old paths back. Each link as it was → as it is now.
    pub(crate) fn follow_moved_links(&mut self, cx: &mut Context<Self>) -> Option<HashMap<String, String>> {
        let id = self.current.clone().filter(|_| self.preview.is_none())?;
        let map = self.store.with(Some(&id), |s| Ok(s.follow_moved_links(&id))).ok().flatten()?;
        let relink = |w: &mut Self, cx: &mut Context<Self>| if let Some(ed) = &w.editor {
            ed.update(cx, |e, cx| if e.core.relink_files(&|l| map.get(l).cloned()) { cx.notify(); });
        };
        relink(self, cx);
        for peer in Self::other_workspaces(cx) {
            if peer.read(cx).current.as_deref() == Some(id.as_str()) { peer.update(cx, |w, cx| relink(w, cx)); }
        }
        Some(map)
    }

    /// All live views share the store's save baseline, so install the accepted
    /// revision in each of them before a sibling's pending autosave can run.
    pub(crate) fn adopt_external(&mut self, id: &str, doc: crate::model::Document, cx: &mut Context<Self>) {
        let core = crate::editor::core::Core::new(doc);
        let install = |w: &mut Self, cx: &mut Context<Self>| {
            if let Some(p) = &mut w.preview { p.core = core.clone(); }
            else if let Some(ed) = &w.editor { ed.update(cx, |e, cx| e.receive_markdown(&core, cx)); }
            w.save_task = None;
            w.unsaved = false;
            w.dirty_since = None;
            w.status = SaveStatus::Saved;
            if let Some(entry) = w.entries.edit().iter_mut().find(|e| e.id == id) {
                entry.title = core.doc.title.text.clone();
                entry.body = core.doc.plain_text().into();
                entry.reminders = core.doc.reminders();
                entry.links = core.doc.doc_links();
                entry.tags = core.doc.tags();
                entry.aliases = core.doc.aliases();
            }
            cx.notify();
        };
        if self.current.as_deref().is_some_and(|current| self.store.same_file(current, id)) { install(self, cx); }
        for peer in Self::other_workspaces(cx) {
            if peer.read(cx).current.as_deref().is_some_and(|c| self.store.same_file(c, id)) {
                peer.update(cx, install);
            }
        }
        // tabs behind on it, here and in the other windows (tabs.rs)
        let mut parked = self.parked_editors(id);
        self.parked_unsaved(id, &[], false);
        for peer in Self::other_workspaces(cx) { parked.extend(peer.read(cx).parked_editors(id)); peer.update(cx, |w, _| w.parked_unsaved(id, &[], false)); }
        for ed in parked { ed.update(cx, |e, cx| e.receive_markdown(&core, cx)); }
        for ed in crate::table::note_editors(id, None) { ed.update(cx, |e, cx| e.receive_markdown(&core, cx)); }
    }

    /// Write the open document to disk if it has unsaved changes. False when
    /// that failed: the changes stay pending (a later save retries them) and
    /// the top bar shows the error.
    pub fn flush(&mut self, cx: &mut Context<Self>) -> bool {
        self.save_task = None;
        // 数据库 write their own files; a cell still being edited goes in first (leaving the page drops its view)
        if let Some(ed) = self.editor.clone() { ed.update(cx, |e, cx| e.commit_tables(cx)); }
        crate::table::flush_all(cx);
        // 版本历史 preview: the editor holds an older snapshot, so writing it
        // would overwrite the live document with history.
        if self.preview.is_some() { return true }
        if !self.unsaved {
            return true;
        }
        let (Some(id), Some(ed)) = (self.current.clone(), self.editor.clone()) else {
            self.unsaved = false;
            return true;
        };
        // A rename or move on its way lands first: this save then goes where the file is.
        self.settle_tree_writes(cx);
        self.follow_moved_links(cx);
        let doc = &ed.read(cx).core.doc;
        let (title, icon, body, reminders, links, tags, aliases) = (doc.title.text.clone(), doc.icon.clone(), doc.plain_text(), doc.reminders(), doc.doc_links(), doc.tags(), doc.aliases());
        // When the oldest unsaved edit was made: a change on disk from before it was never taken in.
        let since = self.dirty_since.and_then(|t| web_time::SystemTime::now().checked_sub(t.elapsed()));
        match self.store.with(Some(&id), |s| s.save_editor_naming_later_since(&id, doc, since)) {
            Ok((meta, name_due)) => {
                // The file's name follows the new title off this thread (links to it are rewritten, a 正文's folder moves).
                if name_due { self.queue_tree_write(crate::tree_writes::TreeWrite::Rename(crate::tree_writes::PendingRename { id: id.clone(), title: title.trim().to_string(), gesture: None }), cx); }
                if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id) {
                    e.title = title;
                    e.icon = icon;
                    e.body = body.into();
                    e.reminders = reminders;
                    e.links = links;
                    e.tags = tags;
                    e.aliases = aliases;
                    e.meta = self.store.as_row(&id, meta.clone());
                }
                // The same file through a nested top-level folder: what was written is its baseline too.
                self.store.saved(&id);
                crate::qingyu::QingYu::saved(cx);
                // A mirrored edit was saved by this window. A sibling must not
                // later write it a second time over a newer external edit.
                if meta.markdown || self.store.nests() {
                    for peer in Self::other_workspaces(cx) {
                        let w = peer.read(cx);
                        if w.unsaved && w.current.as_ref().is_some_and(|c| self.store.same_file(c, &id)) && w.preview.is_none()
                            && w.editor.as_ref().is_some_and(|e| e.read(cx).core.doc == ed.read(cx).core.doc) {
                            peer.update(cx, |w, cx| {
                                w.unsaved = false;
                                w.dirty_since = None;
                                w.save_task = None;
                                w.status = SaveStatus::Saved;
                                cx.notify();
                            });
                        }
                    }
                }
                // tabs behind on it, here and in the other windows, hold what was just written
                self.parked_unsaved(&id, &[], false);
                for peer in Self::other_workspaces(cx) { peer.update(cx, |w, _| w.parked_unsaved(&id, &[], false)); }
                self.sync_links(cx);
                // A 本机文件 may be an attachment of a page open in another window: its card follows (size, preview).
                if meta.local() {
                    for peer in Self::other_workspaces(cx) {
                        if let Some(ed) = peer.read(cx).editor.clone() { ed.update(cx, |e, cx| e.files_changed(cx)); }
                    }
                }
                // a renamed 数据库's file moved with its title
                let moved = (meta.kind == crate::store::DocKind::Table).then(|| self.store.file_path(&id)).flatten();
                ed.update(cx, |e, cx| {
                    e.modified = meta.modified;
                    if let Some(p) = &moved { e.table_file_at(p, cx); }
                    cx.notify();
                });
                self.status = SaveStatus::Saved;
                self.unsaved = false;
                self.sort();
                self.history_saved(&id, cx);
                #[cfg(not(target_family = "wasm"))]
                crate::docshare::queue_web_share_update(&self.store, &id, &ed.read(cx).core.doc, cx);
            }
            Err(e) => self.status = SaveStatus::Failed(crate::localized_format!("保存失败：{}", "Could not save: {}", crate::settings::diagnostic(&e.to_string()))),
        }
        // A failed save tries again SAVE_MAX_DELAY after this attempt, not on every keystroke.
        self.dirty_since = self.unsaved.then(Instant::now);
        cx.notify();
        !self.unsaved
    }

    /// Save the open document before something replaces it. When the save
    /// fails nothing is replaced: the 保存失败 dialog offers 重试 / 放弃修改
    /// and runs `then` after either.
    /// 改用文件夹: move the library to real folders, then reopen the main
    /// window on it at the same place (documents get new ids in the new layout).
    pub(crate) fn migrate_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.save_before(cx, |w, window, cx| w.migrate_library(window, cx)) { return }
        let root = crate::store::Store::active_dir();
        // Reopened under the same folder key: what this computer keeps about it stays.
        let key = self.store.with(None, |s| Ok(s.key().to_string())).unwrap_or_else(|_| crate::store::library_key(&root));
        let moved = crate::store::Store::migrate(&root).and_then(|r| Ok((r, crate::store::Store::open_at_as(root.clone(), &key)?)));
        match moved {
            Err(e) => self.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::settings::tr("改为真实文件夹失败", "Moving to real folders failed"))
                .description(crate::localized_format!("文档库保持原样：{}", "The library stays as it was: {}", crate::settings::diagnostic(&e.to_string()))), cx),
            Ok((report, store)) => {
                let _ = self.store.with(None, |s| { *s = store; Ok(()) });
                crate::changelog::migrated(&report);
                crate::open_main_window(crate::devtools::scripted(), Some(window.bounds()), cx);
                window.remove_window();
            }
        }
    }

    pub fn save_before(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> bool {
        if self.store.file_task_busy() { return false; }
        if self.flush(cx) {
            return true;
        }
        self.after_save = Some(Box::new(then));
        self.confirm = Some(Confirm::SaveFailed);
        cx.notify();
        false
    }

    /// The 保存失败 dialog's choices: `retry` saves again, otherwise the
    /// changes are given up. Either way the held-back action runs once the
    /// document no longer needs saving.
    pub(crate) fn resolve_save_failed(&mut self, retry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if retry {
            if !self.flush(cx) {
                self.confirm = Some(Confirm::SaveFailed);
                return;
            }
        } else {
            let Some(id) = self.current.clone() else { return };
            // The edits given up stay in 版本历史 (#488): the file changed elsewhere meanwhile, say.
            if self.unsaved && let Some(ed) = &self.editor { let _ = self.store.with(Some(&id), |s| { s.keep_unsaved(&id, &ed.read(cx).core.doc); Ok(()) }); }
            match self.store.load_for_edit(&id, false) {
                Ok(doc) => {
                    if self.store.is_markdown(&id) { self.adopt_external(&id, doc, cx); }
                    else {
                        if let Some(ed) = &self.editor {
                            ed.update(cx, |e, cx| e.receive_document(&crate::editor::core::Core::new(doc), cx));
                        }
                        self.sync_document(window, cx);
                    }
                    self.save_task = None;
                    self.unsaved = false;
                    self.status = SaveStatus::Idle;
                    self.dirty_since = None;
                    self.entries.set(self.store.list());
                    self.sort();
                }
                Err(e) => {
                    self.status = SaveStatus::Failed(e.to_string());
                    self.confirm = Some(Confirm::SaveFailed);
                    return;
                }
            }
        }
        if let Some(then) = self.after_save.take() {
            then(self, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn save_failed_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = &self.editor else { return };
        let mut doc = ed.read(cx).core.doc.clone();
        doc.title = crate::model::RichText::plain(format!("{}{}", doc.title.text, crate::settings::tr("（恢复副本）", " (recovered copy)")));
        match self.store.create_from(&doc) {
            Ok(_) => {
                self.entries.set(self.store.list());
                self.sort();
                self.confirm = None;
                self.resolve_save_failed(false, window, cx);
            }
            Err(e) => {
                self.status = SaveStatus::Failed(e.to_string());
                self.confirm = Some(Confirm::SaveFailed);
                cx.notify();
            }
        }
    }

    /// The error of the last failed save, for the 保存失败 dialog.
    pub(crate) fn save_error(&self) -> String {
        match &self.status {
            SaveStatus::Failed(e) => e.clone(),
            _ => crate::settings::text("保存失败").to_string(),
        }
    }

    /// Hand the open document the library's titles and the documents
    /// linking to it (双向链接).
    pub(crate) fn sync_links(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(ed)) = (self.current.clone(), self.editor.clone()) else { return };
        // A file in two nested top-level folders is offered once, as the open document's top-level folder has it.
        let twins = self.store.twins(&self.entries, &self.store.top_of(&id).unwrap_or_default());
        let docs = self
            .entries
            .iter()
            .zip(&twins)
            // A folder with a 正文 is mentioned as that document (#357).
            .filter(|(e, twin)| e.note.is_none() && !**twin)
            .map(|(e, _)| e)
            .map(|e| crate::editor::links::DocRef { id: e.id.clone(), title: e.title.clone(), icon: e.icon.clone(), folder: e.meta.folder.is_some(), glyph: e.meta.named_by_file().then(|| crate::search::file_glyph(&e.meta)), modified: e.meta.modified, opened: e.meta.opened, aliases: e.aliases.clone() })
            .collect();
        let backlinks = self
            .entries
            .iter()
            .filter(|e| e.id != id)
            .filter_map(|e| {
                let lines: Vec<_> = e.links.iter().filter(|l| l.target == id).cloned().collect();
                (!lines.is_empty()).then(|| crate::editor::links::Backlink { id: e.id.clone(), lines })
            })
            .collect();
        // 子文档: the pages under it, in the sidebar's order — only a folder's 正文 has any (#357).
        let children = if self.entries.iter().any(|e| e.note.as_deref() == Some(id.as_str())) {
            crate::tree::Tree::with_overrides(&self.entries, Some(self.folder_page.order()), Some(self.folder_page.overrides())).doc_children(&id).iter().map(|e| crate::tree::child_ref(e)).collect()
        } else { vec![] };
        let hidden = self.entries.iter().find(|e| e.id == id).is_some_and(|e| e.meta.refs_hidden);
        ed.update(cx, |e, cx| e.set_links(id, docs, backlinks, children, hidden, cx));
    }

    /// A 反向引用 line: open that document at its `ordinal`th block.
    fn open_at(&mut self, id: &str, ordinal: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.try_open(id, window, cx) {
            return;
        }
        let Some(ed) = self.editor.clone() else { return };
        ed.update(cx, |e, cx| {
            let mut n = 0;
            let mut target = None;
            e.core.doc.for_each_block(|b| {
                if n == ordinal {
                    target = Some(b.id);
                }
                n += 1;
            });
            if let Some(b) = target {
                e.scroll_to_block(b, cx);
            }
        });
    }

    /// 隐藏引用列表 / 显示引用列表: confirm first (hiding can skip it with 不再提示).
    pub(crate) fn ask_refs(&mut self, show: bool, cx: &mut Context<Self>) {
        if !show && self.store.settings().refs_hide_no_ask {
            return self.set_refs_hidden(true, cx);
        }
        self.confirm = Some(Confirm::Refs { show, no_ask: false });
        cx.notify();
    }

    pub(crate) fn set_refs_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else { return };
        if self.store.update_meta(&id, |m| m.refs_hidden = hidden).is_ok()
            && let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id)
        {
            e.meta.refs_hidden = hidden;
        }
        self.sync_links(cx);
        cx.notify();
    }

    /// `pane_w`: the width the header spans, to fold the breadcrumbs when narrow.
    fn top_bar(&self, pane_w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let standalone = self.standalone();
        let mut title = self
            .editor
            .as_ref()
            .map(|e| display_title(&e.read(cx).core.doc.title.text))
            .unwrap_or_default();
        // a 画板 block open in the document's place: the document becomes a
        // crumb back to it, and the board is the page
        let board_block = self.editor.as_ref().is_some_and(|e| e.read(cx).board_block_open());
        let table_block = self.editor.as_ref().is_some_and(|e| e.read(cx).table_block_open());
        let table_file = self.editor.as_ref().is_some_and(|e| e.read(cx).table_file);
        let save_error = match &self.status {
            SaveStatus::Failed(error) => Some(error.clone()),
            _ => None,
        };
        // Independent icon controls, with equal top and right insets.
        let seg = crate::ui::header_icon;
        let divider = || crate::design::Separator::new().vertical().h(px(18.));
        // Breadcrumbs: the parent pages, each linking to itself, with the
        // middle ones folded into "…" when the chain is long.
        let chain: Vec<(String, String, Option<String>)> = self
            .current
            .as_ref()
            .map(|id| self.ancestors(id).iter().filter(|e| crate::shared_store::top_of_row(&e.id).is_none()).map(|e| (e.id.clone(), display_title(&e.title), e.icon.clone())).collect())
            .unwrap_or_default();
        let mut crumbs: Vec<AnyElement> = vec![];
        let sep = || div().mx(px(3.)).flex_none().child(icon("chevron-right", 12., crate::ui::crumb_ink())).into_any_element();
        // Every path starts at the library, as a folder page's does; a file opened on its
        // own starts at the folder holding it on disk, which has no page here.
        let local = self.current.as_ref().and_then(|id| self.entries.iter().find(|e| &e.id == id)).is_some_and(|e| e.meta.local());
        let start = if local { self.current.as_deref().and_then(|id| self.store.local_path(id)).and_then(|p| p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned())).unwrap_or_default() } else {
            let root = self.current.as_ref().and_then(|id| self.entries.iter().find(|e| &e.id == id)).map(|e| e.top.clone()).unwrap_or_default();
            self.folder_name(&root)
        };
        let top_key = self.current.as_ref().and_then(|id| self.entries.iter().find(|e| &e.id == id)).map(|e| e.top.clone()).unwrap_or_default();
        let top_target = if local { None } else { self.top_crumb(&top_key) };
        let compact = theme::compact(pane_w);
        let stacked = !standalone && !compact && !board_block && !table_block && self.current.is_some();
        let folder = chain.last().map_or(start.as_str(), |(_, name, _)| name).to_string();
        if stacked {
            let target = chain.last().map(|(id, _, _)| id.clone()).or_else(|| top_target.clone());
            if let Some(target) = target {
                crumbs.push(seg("doc-back", "chevron-left").mr(px(6.)).relative().children(crate::devtools::anchor_probe("doc-back"))
                    .tip(crate::settings::tr("返回文件夹", "Back to folder"), None)
                    .on_click(cx.listener(move |w, _, window, cx| w.open(&target, window, cx)))
                    .into_any_element());
            }
        }
        // A path starts at its top-level folder.
        if !standalone && !stacked && self.current.is_some() {
            let target = top_target.clone();
            crumbs.push(crate::design::focus::focusable(div().id("crumb-library").no_drag().flex_none().px(px(4.)).rounded(px(4.))
                .whitespace_nowrap().text_color(crate::ui::crumb_ink())
                .when(!local, |d| d.cursor_control().hover(|s| s.text_color(crate::ui::crumb_page())).on_click(cx.listener(move |w, _, window, cx| match &target {
                    Some(t) => w.open(t, window, cx),
                    None => w.show_view(View::Default, cx),
                })))
                .child(ui_text(start.to_string()).optical()), 4.).disabled(local)
                .into_any_element());
            crumbs.push(sep());
        }
        for (i, (id, name, em)) in chain.iter().enumerate().filter(|_| !standalone && !stacked) {
            if chain.len() > 2 && i > 0 && i < chain.len() - 1 {
                if i == 1 {
                    let hidden: Vec<crate::folders::Crumb> = chain[1..chain.len() - 1].iter().map(|c| (c.1.clone(), Some(c.0.clone()))).collect();
                    crumbs.push(self.crumb_more("crumb-more", hidden, cx).into_any_element());
                    crumbs.push(sep());
                }
                continue;
            }
            let id = id.clone();
            crumbs.push(
                crate::design::focus::focusable(div()
                    .id(SharedString::from(format!("crumb-{id}")))
                    .no_drag()
                    .min_w(px(28.))
                    .max_w(px(200.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .cursor_control()
                    .text_color(crate::ui::crumb_ink())
                    .hover(|s| s.text_color(crate::ui::crumb_page()))
                    .when_some(em.clone(), |d, em| {
                        d.child(div().size(px(20.)).mr(px(4.)).flex_none().flex().items_center().justify_center().text_size(px(16.)).child(em))
                    })
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(name.clone()).optical()))
                    // Touch: a carried card held on a folder of the path goes back up there (`folder_card.rs`).
                    .when(crate::design::touch() && self.view == View::Folder && self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some() && e.note.is_none()), |d| d.relative()
                        .when(self.up_lit(&id), |d| d.bg(crate::design::color::accent()))
                        .child(self.up_target(&id))), 4.)
                    .on_click(cx.listener(move |w, _, window, cx| w.open(&id, window, cx)))
                    .into_any_element(),
            );
            crumbs.push(sep());
        }
        if board_block {
            crumbs.push(
                crate::design::focus::focusable(div().id("crumb-board-doc").no_drag().min_w(px(28.)).max_w(px(200.)).px(px(4.)).flex().items_center().rounded(px(4.)).cursor_control()
                    .text_color(crate::ui::crumb_ink()).hover(|s| s.text_color(crate::ui::crumb_page()))
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(title.clone()).optical())), 4.)
                    .on_click(cx.listener(|w, _, window, cx| if let Some(e) = w.editor.clone() { e.update(cx, |e, cx| e.close_open_board(window, cx)) }))
                    .into_any_element(),
            );
            crumbs.push(sep());
            title = crate::settings::tr("画板", "Board").to_string();
        }
        if table_block {
            crumbs.push(
                crate::design::focus::focusable(div().id("crumb-table-doc").no_drag().min_w(px(28.)).max_w(px(200.)).px(px(4.)).flex().items_center().rounded(px(4.)).cursor_control()
                    .text_color(crate::ui::crumb_ink()).hover(|s| s.text_color(crate::ui::crumb_page()))
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(title.clone()).optical())), 4.)
                    .on_click(cx.listener(|w, _, window, cx| if let Some(e) = w.editor.clone() { e.update(cx, |e, cx| e.close_open_table(window, cx)) }))
                    .into_any_element(),
            );
            crumbs.push(sep());
            title = crate::settings::tr("数据库", "Database").to_string();
        }
        // Too narrow for the path: it folds into one "…" (the path on hover),
        // and the title keeps the room. Left: the sidebar's buttons when it is
        // closed; right: the three actions.
        // The sidebar's update button (a downloaded update), by its button while it is hidden.
        let pill = if !self.tabs.corner.get() { None } else { crate::settings::update_pill(cx) };
        let left = if !self.tabs.corner.get() { 18. } else { theme::traffic_lights_w() + 4. + 28. + 4. + 28. + 25. + if pill.is_some() { HEADER_ACTIONS_GAP + HEADER_ACTIONS_H } else { 0. } };
        let share = self.current.is_some() && self.editor.is_some();
        let room = pane_w - left - crate::ui::header_right_inset() - (4. + if share { 1. } else { 0. }) * HEADER_ACTIONS_H - 8. - 16.;
        if !stacked && room < 360. && !crumbs.is_empty() {
            let path: Vec<crate::folders::Crumb> = [(start.clone(), top_target.clone())].into_iter()
                .chain(chain.iter().map(|c| (c.1.clone(), Some(c.0.clone())))).collect();
            crumbs = vec![self.crumb_more("crumb-more", path, cx).into_any_element(), sep()];
        }
        // A phone: no path, only the title, after the sidebar's button.
        if compact {
            crumbs = match self.phone_back(cx) {
                // A pushed page, as iOS 26 draws one: a glass 「‹」 and no title (the page has its own).
                Some(back) => { title = String::new(); vec![back] }
                // The drawer's way in from a document (the home page has its own).
                None => vec![
                    crate::design::mobile::GlassButton::new("open-sidebar", crate::sidebar::toggle_glyph(false))
                        .on_click(cx.listener(|w, _, _, cx| { w.sidebar_open = true; cx.notify(); }))
                        .into_any_element(),
                    div().w(px(6.)).flex_none().into_any_element(),
                ],
            };
        }
        let record_more = self.more_btn_bounds.clone();
        let doc_open = self.doc_menu;
        div()
            .id("top-bar").relative()
            // A phone: a tap on the bar puts the keyboard away, as a drag down the page does.
            .when(compact, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| {
                if let Some(e) = w.editor.clone() { e.update(cx, |e, cx| e.step_aside(window, cx)); }
                window.dismiss_virtual_keyboard();
            })))
            .h(px(HEADER_H))
            .flex_none()
            .flex()
            .items_center()
            .pr(px(if compact { crate::design::mobile::EDGE } else { crate::ui::header_right_inset() }))
            // Clear of the traffic lights, which sit over the note when the sidebar is closed.
            .pl(if compact { px(crate::design::mobile::EDGE) } else if !self.tabs.corner.get() { px(HEADER_INSET_L) } else { px(theme::traffic_lights_w()) })
            .title_bar()
            .when(self.tabs.corner.get() && !compact && !standalone, |d| {
                d.child(
                    crate::ui::sidebar_opener("open-sidebar")
                        .ml(px(4.))
                        .icon(crate::sidebar::toggle_glyph(false))
                        .tip(crate::settings::tr("展开侧栏", "Show sidebar"), Some(crate::shortcuts::hint("workspace::ToggleSidebar", "⌘ + ⌥ + B")))
                        .on_click(cx.listener(|w, _, _, cx| w.set_sidebar(true, cx))),
                )
                .when_some(pill, |d, p| d.child(div().ml(px(HEADER_ACTIONS_GAP)).flex().child(p)))
                .child(div().mx(px(12.)).child(divider()))
            })
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            // the clip leaves room for a crumb's focus ring, in where it stood
                            .h(px(if compact || stacked { HEADER_ACTIONS_H } else { 20. } + 2. * crate::design::focus::RING_W))
                            .m(px(-crate::design::focus::RING_W))
                            .p(px(crate::design::focus::RING_W))
                            .min_w_0()
                            // a phone's glass 「‹」 casts its shadow past the clip (the title clips itself)
                            .when(!compact, |d| d.overflow_hidden())
                            .flex()
                            .items_center()
                            .text_size(px(crate::ui::CRUMB_SIZE))
                            .line_height(px(20.))
                            .children(crumbs)
                            .child(div().min_w_0().flex().flex_col()
                                .child(div()
                                    .id("top-title")
                                    .min_w_0()
                                    .text_size(px(crate::ui::CRUMB_SIZE))
                                    .line_height(px(if stacked { 17. } else { 20. }))
                                    .when(stacked, |d| d.font_weight(FontWeight::SEMIBOLD))
                                    // the current page: `foreground`, the crumbs before it muted (`crate::ui::crumb_page`)
                                    .text_color(crate::ui::crumb_page())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(ui_text(title).optical())
                                    // a 数据库 file has no title in its page: double-click its name here to rename it
                                    .when(table_file, |d| d.no_drag().on_click(cx.listener(|w, ev: &ClickEvent, window, cx| if ev.click_count() >= 2 && let Some(id) = w.current.clone() { w.start_rename(&id, window, cx); }))))
                                .when(stacked && !folder.is_empty(), |d| d.child(div().truncate().text_size(px(12.)).line_height(px(15.))
                                    .text_color(crate::ui::crumb_ink()).child(ui_text(folder).optical()))),
                            ),

                    )
                    .when_some(save_error, |d, error| d.child(
                        div().id("save-status-error").when(self.unsaved, |d| d.cursor_control().on_click(cx.listener(|w, _, _, cx| { w.confirm = Some(Confirm::SaveFailed); cx.notify(); }))).min_w_0().max_w(px(220.)).text_size(px(12.)).line_height(px(18.))
                            .text_color(theme::c(craft::R400)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(error),
                    )),
            )
            .child(div().flex_1().min_w(px(16.)))
            .child(
                // + · 搜索 · …: "…" and 搜索 sit where a folder page's do, "+" first as there
                div().gap(px(HEADER_ACTIONS_GAP))
                    .h(px(HEADER_ACTIONS_H)).flex_none()
                    .flex()
                    .items_center()
                    // A phone: one glass capsule, as iOS 26 floats a page's buttons.
                    .when(compact, |d| d.h(px(crate::design::mobile::GLASS)).px(px(2.)).gap(px(0.)).rounded_full()
                        .bg(crate::design::mobile::tone::glass()).shadow(crate::design::mobile::glass_shadow()))
                    // A phone: the outline opens from here (the page has no margin for its button).
                    .when_some(compact.then(|| self.editor.as_ref().and_then(|e| e.read(cx).outline())).flatten(), |d, open| d.child(
                        seg("doc-outline", "catalogue-tree").selected(open)
                            .on_click(cx.listener(|w, _, window, cx| if let Some(e) = w.editor.clone() { e.update(cx, |e, cx| e.toggle_outline(window, cx)); })),
                    ))
                    // a phone makes documents from its pages' 新建; a file alone has no library to make them in
                    .when(!compact && !self.alone && !standalone, |d| { let open = self.create_menu.as_ref().is_some_and(|m| m.2 == "doc-new"); d.child(
                        // the 新建 menu a folder's "+" opens (and 新标签页 first), hung from this button's right edge
                        seg("doc-new", "plus").relative().has_popup().selected(open).child(self.folder_page.track("doc-new"))
                            .tip(crate::settings::tr("新建", "New"), None)
                            .on_click(cx.listener(move |w, _, window, cx| {
                                let Some(b) = w.folder_page.anchor("doc-new") else { return };
                                let pos = crate::design::hang(b, crate::design::Align::End, None).0;
                                let parent = w.creation_parent();
                                w.set_create_menu(if open { None } else { Some((parent, pos, "doc-new".into())) }, window, cx);
                            })),
                    ) })
                    .when(!self.alone && !standalone, |d| d.child(
                        seg("doc-search", "search").has_popup()
                            .tip_label(crate::shortcuts::keys(crate::settings::text("搜索(⌘ + J)")).into(), TipSide::Below)
                            // A phone opens it here, not through the action: with nothing focused (an app just opened on iOS) the action reaches no one.
                            .on_click(cx.listener(move |w, _, window, cx| if !compact { window.dispatch_action(Box::new(FocusSearch), cx) } else if w.search_open { w.close_search(window, cx); } else { w.open_search(window, cx); })),
                    ))
                    .when(share, |d| d.child(
                        seg("doc-share", "share").relative().has_popup().selected(self.share_open())
                            .child(self.folder_page.track("doc-share"))
                            .tip(crate::settings::tr("分享", "Share"), None)
                            .on_click(cx.listener(|w, _, window, cx| w.toggle_doc_share(window, cx))),
                    ))
                    // 评论 (comments.md 5): the column beside the page (a phone's sheet), with how many are open
                    .when_some(self.current.is_some().then(|| self.editor.as_ref().map(|e| { let e = e.read(cx); (e.open_comments(), e.comments_shown()) })).flatten(), |d, (n, shown)| d.child(
                        seg("doc-comments", "comment").selected(shown).when(n > 0, |b| b.label(n.to_string()).px(crate::ui::header_label_px()))
                            .tip(if shown { crate::settings::tr("收起评论", "Hide comments") } else if n > 0 { crate::settings::tr("展开评论", "Show comments") } else { crate::settings::tr("评论", "Comments") }, None)
                            .on_click(cx.listener(|w, _, window, cx| if let Some(e) = w.editor.clone() { e.update(cx, |e, cx| e.toggle_comments(window, cx)); })),
                    ))
                    .when(self.current.is_some(), |d| {
                        d.child(
                            // No tooltip while its dropdown is open; the menu hangs
                            // from this button's right edge.
                            seg("doc-more", "ellipsis")
                                .relative()
                                .has_popup().selected(self.doc_menu)
                                .when(!self.doc_menu, |d| d.tip(crate::settings::tr("更多", "More"), None))
                                .child(canvas(move |b, _, _| record_more.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                                // Toggle on mouse-down from the render-time state: the menu's outside-press
                                // handler has already cleared `doc_menu` by the time a click would fire.
                                .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, window, cx| {
                                    cx.stop_propagation();
                                    // A phone's sheet: the keyboard and the note's edit menu step aside.
                                    if compact && !doc_open && let Some(e) = w.editor.clone() { e.update(cx, |e, cx| e.step_aside(window, cx)); }
                                    w.doc_menu = !doc_open;
                                    w.doc_sub = None;
                                    cx.notify();
                                }))
                                // ↩ or space with the keyboard on it (Tab): the menu opens with its first row focused
                                .on_click(crate::design::focus::keyboard_click(cx.listener(move |w, _, _, cx| {
                                    w.doc_menu = !doc_open;
                                    w.doc_sub = None;
                                    cx.notify();
                                }))),
                        )
                    }).into_any_element()
            )
    }
}

/// Header and action group share an 8px top/right inset.
pub const HEADER_H: f32 = 48.;
/// 顶栏玻璃底边往下拖的那一截：模糊和洗色在这段里一起退回清晰，不留边。照轻羽的 14px。
pub(crate) const GLASS_FEATHER: f32 = 14.;
/// 顶栏里铺的纸色有多浓：照轻羽的 82%，底下滚过去的字只剩一点影子，不跟顶栏上的字抢。
const GLASS_WASH: f32 = 0.82;

/// 磨砂满强度那段占整块玻璃的比例：顶栏高 `h`，下面再拖 `feather`。
fn glass_solid(h: f32, feather: f32) -> f32 { h / (h + feather) }

/// 文档滚入顶栏时才向下展开渐隐，页面在顶端时标题完整露出。
fn glass(page: Hsla, h: f32, list: ListState) -> Canvas<()> {
    let tint = page.opacity(GLASS_WASH);
    canvas(|_, _, _| (), move |bounds, (), window, _| {
        let top = list.logical_scroll_top();
        let feather = if top.item_ix == 0 { f32::from(top.offset_in_item).clamp(0., GLASS_FEATHER) } else { GLASS_FEATHER };
        let b = Bounds::new(bounds.origin, size(bounds.size.width, px(h + feather)));
        window.paint_quad(fill(b, Background::backdrop_blur(tint, glass_solid(h, feather))));
    })
}

/// 文档以外的页面（文件夹、回收站、设置）：`h` 高的顶部 `top` 浮在内容上，内容从玻璃底下滚过去。
/// `body` 的滚动区自己在顶上留出 `h`，滚动条也从 `h` 往下才开始。
/// 顶栏下面那截渐隐跟着 `scroll` 滚出的距离长出来：没滚动时第一排内容整个露在外面，不被洗淡。
pub(crate) fn glass_page(top: impl IntoElement, h: f32, scroll: Option<ScrollHandle>, body: impl IntoElement) -> Div {
    glass_page_on(Theme::bg_body(), top, h, scroll, body)
}

/// `glass_page` over a page of colour `page`: the glass washes toward it (a phone's grouped lists are grey).
pub(crate) fn glass_page_on(page: Hsla, top: impl IntoElement, h: f32, scroll: Option<ScrollHandle>, body: impl IntoElement) -> Div {
    let tint = page.opacity(GLASS_WASH);
    let glass = canvas(|_, _, _| (), move |bounds, (), window, _| {
        let feather = scroll.as_ref().map_or(0., |s| f32::from(-s.offset().y).clamp(0., GLASS_FEATHER));
        let b = Bounds::new(bounds.origin, size(bounds.size.width, px(h + feather)));
        window.paint_quad(fill(b, Background::backdrop_blur(tint, glass_solid(h, feather))));
    });
    div().flex_1().min_w_0().min_h_0().h_full().relative().flex().flex_col().child(body)
        .child(div().absolute().top_0().left_0().right_0().flex().flex_col().block_mouse_except_scroll()
            .child(glass.absolute().top_0().left_0().right_0().bottom(px(-GLASS_FEATHER)))
            .child(top))
}

/// The narrowest the main pane (document, folder page, settings) gets and the
/// window's minimum width: a narrower window hides the sidebar.
pub const DOC_MIN_W: f32 = 480.;
/// 44pt on touch (the HIG's smallest target).
pub(crate) const HEADER_ACTIONS_H: f32 = if crate::design::touch() { 44. } else { 32. };
/// The header's left inset beside the sidebar: where the breadcrumbs start, and the board's chrome under them (#526).
pub(crate) const HEADER_INSET_L: f32 = 18.;
/// Between the icon buttons of a header row: a folder page's (搜索 … "+") and the sidebar's
/// (添加文件夹, the toggle). 2, the folder header's spacing since #421.
pub(crate) const HEADER_ACTIONS_GAP: f32 = 2.;

impl Workspace {
    /// No page picked: the default folder's page; with no folder open, the empty state.
    pub(crate) fn settle_default(&mut self, cx: &mut Context<Self>) {
        if self.view == View::Default && let Some(row) = if crate::cloud::sync_first() { self.start_top(cx) } else { self.default_folder() } {
            self.folder_current = Some(row.clone());
            self.view = View::Folder;
            self.expanded.insert(row);
        }
    }

    /// Whether the document in front floats its top bar (and tab strip) over the scrolling editor
    /// with a shared frosted backdrop blur.
    pub(crate) fn doc_floating(&self, cx: &App) -> bool {
        self.view == View::Doc && !self.focus_mode.on() && self.preview.is_none()
            && self.editor.as_ref().is_some_and(|e| {
                let e = e.read(cx);
                !e.board_open() && !e.table_open() && e.find.is_none() && !e.viewer_open()
            })
    }

    /// The page the tab in front shows (a pane behind has its state swapped in for it, `tabs.rs`).
    pub(crate) fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.view {
            View::Doc => {
                let history = self.render_history_banner(cx);
                let floating = history.is_none() && self.doc_floating(cx);
                let safe_top = if self.phone(window) { window.insets().safe_area.top } else { px(0.) };
                let toolbar_top = safe_top + if floating && self.tabs.strip() { px(crate::tabs::STRIP_H) } else { px(0.) };
                let inset = if floating { toolbar_top + px(HEADER_H) } else { px(0.) };
                if let Some(e) = &self.editor && e.read(cx).header_overlap != inset {
                    e.update(cx, |e, _| { e.header_overlap = inset; e.list.remeasure_items(0..1); });
                }
                let mut header = crate::regions::part(div().flex_none(), &self.parts.header, &self.focus);
                if let Some(editor) = self.editor.as_ref().filter(|_| floating) {
                    // 状态栏或标签栏与顶栏共用玻璃，按钮留在安全区内。
                    header = header.absolute().top(toolbar_top).left_0().right_0().block_mouse_except_scroll()
                        .child(glass(crate::editor_theme::Theme::bg_body(), f32::from(inset), editor.read(cx).list.clone()).absolute().top(-toolbar_top).left_0().right_0().bottom(px(-GLASS_FEATHER)));
                }
                let mut header = Some(if self.focus_mode.on() { self.focus_bar(cx) } else { header.child(self.top_bar(self.pane_w(window), cx)).into_any_element() });
                let doc_el = div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .flex()
                    .flex_col()
                    .when(!floating, |d| d.pt(safe_top))
                    .children(if floating { None } else { header.take() })
                    .children(history)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .children(self.editor.clone())
                                    .children(self.editor.is_none().then(|| self.opening_placeholder(cx)).flatten()),
                            )
                            .children(self.render_shortcuts(cx)),
                    )
                    .children(header)
                    .into_any_element();

                // 宫格点开文档卡片：卡片整个拉近，铺满窗格时换成真正的文档，背后的宫格跟着淡出（轻羽的开合）。
                // 文档按最终尺寸排一次版，只在最后一段淡入，长文档也不会每帧重排。
                // 宫格只在这二三百毫秒里多画一层，淡没了就不再画。
                let mut grow = None;
                if let Some(anim) = self.folder_page.open_anim.as_mut() {
                    let step = anim.tick().filter(|_| self.current.as_deref() == Some(anim.id.as_str()));
                    match step { Some(t) => grow = Some((t, anim.from, anim.id.clone())), None => self.folder_page.open_anim = None }
                }
                let Some((t, from, id)) = grow else { return doc_el };
                window.request_animation_frame();

                let (pane_left, pane_w, pane_h) = self.pane_box(window);
                let card = (f32::from(from.origin.x) - pane_left, f32::from(from.origin.y), f32::from(from.size.width), f32::from(from.size.height));
                let col = self.editor.as_ref().and_then(|e| e.read(cx).column_max()).unwrap_or(690.);
                // 弹簧略欠阻尼，位置可能冲过一点点；透明度、阴影这些只认 0–1
                let u = t.clamp(0., 1.);
                // 最后一段换成真正的文档。缩略图和文档的版式对不齐（文档标题下还多一行日期），
                // 两层字同时半透明就是重影，所以先让缩略图的字淡掉，纸页留白一瞬，文档再淡入。
                let smooth = |a: f32, b: f32| { let x = ((u - a) / (b - a)).clamp(0., 1.); x * x * (3. - 2. * x) };
                let (thumb_a, doc_a) = (1. - smooth(0.68, 0.82), smooth(0.82, 1.));
                let shadow = crate::design::shadow::toast().into_iter().map(|mut s| { s.color.a *= 1. - u; s }).collect::<Vec<_>>();
                // 宫格比纸页先走：纸页铺到六七成时它已经看不见了
                let backdrop = self.folder_current.is_some().then(|| self.render_folder(window, cx)).filter(|_| u < 0.7);
                let sheet = self.card_sheet(&id, card, (pane_w, pane_h), col, t, thumb_a).shadow(shadow);

                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(Theme::window())
                    .overflow_hidden()
                    .children(backdrop.map(|b| {
                        div().absolute().inset_0().flex().opacity((1. - u / 0.7).max(0.)).child(b)
                            // 淡出中的宫格不接鼠标，免得卡片跟着指针亮起来
                            .child(div().absolute().inset_0().occlude())
                    }))
                    .child(sheet)
                    .child(div().absolute().left_0().top_0().w(px(pane_w)).h(px(pane_h)).flex().flex_col().opacity(doc_a).child(doc_el))
                    .into_any_element()
            }
            View::Default => self.render_empty(cx),
            View::Folder if self.phone_pages(window) => self.render_phone_list(window, cx),
            View::Folder => self.render_folder_back(window, cx),
            View::Trash => self.render_trash(window, cx),
            View::Settings => self.render_settings(window, cx),
        }
    }

    /// 文件夹页；刚从文档返回时，整页像被推远一样缩回那张卡片，落定时和卡片一模一样（轻羽的开合）。
    fn render_folder_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page = self.render_folder(window, cx);
        let Some(anim) = self.folder_page.close_anim.as_mut() else { return page };
        // 卡片的位置取上一帧画出来的。刚切回来时可能还没画过，等一帧；还没有就是卡片不在可见范围，不做了。
        // `from` 在收起时用不上，借它记一下等过没有。
        let Some(card) = self.folder_page.folders.card_bounds(&anim.id) else {
            if anim.from.size.width > px(0.) { self.folder_page.close_anim = None; } else { anim.from.size.width = px(1.); window.request_animation_frame(); }
            return page;
        };
        let Some(t) = anim.tick() else { self.folder_page.close_anim = None; return page };
        let (id, col) = (anim.id.clone(), anim.col);
        window.request_animation_frame();

        let (pane_left, pane_w, pane_h) = self.pane_box(window);
        let card = (f32::from(card.origin.x) - pane_left, f32::from(card.origin.y), f32::from(card.size.width), f32::from(card.size.height));
        let u = t.clamp(0., 1.);
        let shadow = crate::design::shadow::toast().into_iter().map(|mut s| { s.color.a *= u.min(1. - u) * 2.; s }).collect::<Vec<_>>();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(page)
            .child(self.card_sheet(&id, card, (pane_w, pane_h), col, 1. - t, 1.).shadow(shadow).occlude())
            .into_any_element()
    }

    /// 笔记窗格在窗口里的左边、宽和高。
    fn pane_box(&self, window: &Window) -> (f32, f32, f32) {
        let left = if self.sidebar_open && !self.drawer(window) { self.sidebar_w(window) } else { 0. };
        (left, self.pane_w(window).max(1.), f32::from(window.viewport_size().height).max(1.))
    }

    /// 宫格开合动画里的纸页：`t` 为 0 时和卡片 `card`（窗格内的 x、y、宽、高）一模一样，为 1 时铺满窗格。
    /// 纸页上画的是卡片缩略图，正文栏从卡片里的位置一路放大、平移到文档正文栏（`col` 宽、居中）的位置，
    /// 就像把卡片整个拉近。`ink`：缩略图内容的透明度，换成真正的文档时淡掉。
    fn card_sheet(&self, id: &str, card: (f32, f32, f32, f32), pane: (f32, f32), col: f32, t: f32, ink: f32) -> Div {
        // 卡片上正文栏离四边 18；文档里正文栏居中，标题大约在窗格顶下 96
        const PAD: f32 = 18.;
        const DOC_TOP: f32 = 96.;
        let (cx0, cy0, cw, ch) = card;
        let (pw, ph) = pane;
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        let (x, y, w, h) = (lerp(cx0, 0.), lerp(cy0, 0.), lerp(cw, pw).max(1.), lerp(ch, ph).max(1.));
        let card_col = (cw - 2. * PAD).max(1.);
        let doc_col = col.min(pw - 80.).max(card_col);
        let col_w = lerp(card_col, doc_col).max(1.);
        // 缩略图的字随正文栏一起放大，到原大为止
        let k = (crate::folder_page::THUMB_SCALE * col_w / card_col).min(1.);
        let (left, top) = (lerp(PAD, (pw - doc_col) / 2.), lerp(PAD, DOC_TOP));
        let inner_h = (h - top).max(1.);
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .rounded(px(lerp(24., 0.).max(0.)))
            .bg(Theme::bg_body())
            .overflow_hidden()
            .children(self.zoom_page(id, k, inner_h).filter(|_| ink > 0.01).map(|c| {
                div().absolute().left(px(left)).top(px(top)).w(px(col_w)).h(px(inner_h)).opacity(ink).child(c)
            }))
    }

    /// The page's colour: a document sits on its theme's.
    pub(crate) fn page_color(&self) -> Hsla { if self.view == View::Doc { crate::editor_theme::Theme::bg_body() } else { Theme::bg_body() } }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::devtools::frame_begin();
        if !cfg!(mobile) && let Some(gate) = self.sign_in_gate(cx) && (gate || !crate::cloud::Cloud::ready(cx)) {
            return div().size_full().bg(crate::design::color::background()).child(self.render_sign_in(gate, window, cx)).into_any_element();
        }
        // No page picked: the default folder's page (iOS: the top-level folder read in last, `start_top`);
        // with no folder open, the empty state. There is no page above the top-level folders.
        self.settle_default(cx);
        crate::design::menu::set_viewport(window);
        self.sync_note_rows();
        self.phone_tick(window);
        if crate::phone::TO_TOP.swap(false, std::sync::atomic::Ordering::Relaxed) { self.scroll_to_top(window, cx); }
        if crate::phone::SHAKEN.swap(false, std::sync::atomic::Ordering::Relaxed) && self.view == View::Doc {
            crate::phone::haptic(crate::phone::Haptic::Light);
            window.dispatch_action(Box::new(crate::editor::keymap::Undo), cx);
        }
        // iOS: the status bar's text is light over the dark look, dark over the light one.
        #[cfg(target_os = "ios")]
        {
            use std::sync::atomic::{AtomicU8, Ordering};
            static SHOWN: AtomicU8 = AtomicU8::new(u8::MAX);
            // The image viewer is a black room whatever the look.
            let dark = (theme::dark() || self.view == View::Doc && self.editor.as_ref().is_some_and(|e| e.read(cx).viewer_open())) as u8;
            if SHOWN.swap(dark, Ordering::Relaxed) != dark {
                gpui_ios::ios::set_status_bar_style(if dark == 1 { gpui_ios::StatusBarContentStyle::Light } else { gpui_ios::StatusBarContentStyle::Dark });
            }
        }
        // Android: the same for the status and navigation bars' icons.
        #[cfg(target_os = "android")]
        {
            use std::sync::atomic::{AtomicU8, Ordering};
            static SHOWN: AtomicU8 = AtomicU8::new(u8::MAX);
            let dark = (theme::dark() || self.view == View::Doc && self.editor.as_ref().is_some_and(|e| e.read(cx).viewer_open())) as u8;
            if SHOWN.swap(dark, Ordering::Relaxed) != dark { gpui_android::set_system_bars_light(dark == 0); }
        }
        // The menu bar is the front window's: a Markdown file's 插入 / 格式 leave out what it can't hold.
        if window.is_window_active() {
            let markdown = self.view == View::Doc && self.editor.as_ref().is_some_and(|e| e.read(cx).markdown);
            let undo = self.undo_menu_names(window, cx);
            cx.defer(move |cx| menus_follow(markdown, undo, cx));
        }
        // Clicks no longer take focus from the editor (see the root's mouse
        // down), so leaving the document hands it back to the window's keys.
        if self.view != View::Doc && self.editor.as_ref().is_some_and(|e| e.read(cx).focus.is_focused(window)) { window.focus(&self.focus, cx); }
        self.sync_confirm_focus(window, cx);
        crate::editor::image::frame_drawn(window, cx);
        // a 数据库 file renamed or moved (the sidebar, 移动到): its view writes where the file now is
        if let (Some(id), Some(ed)) = (&self.current, &self.editor) && ed.read(cx).table_file && let Some(p) = self.store.file_path(id) { ed.update(cx, |e, cx| e.table_file_at(&p, cx)); }
        // Full screen: the sidebar is solid (`Theme::window`) and the native glass stays hidden.
        crate::theme::set_fullscreen(window.is_fullscreen());
        self.native_sidebar.sync(if self.sidebar_open && !crate::theme::fullscreen() { self.sidebar_w(window) } else { 0. }, window);
        // The pane keeps its minimum beside the sidebar: opening the sidebar in
        // a narrow window widens the window rather than squeezing the note, and
        // narrowing the window below that (half-screen snapping) hides the
        // sidebar instead of being refused. The window's own minimum is DOC_MIN_W.
        let vs = window.viewport_size();
        let vw = f32::from(vs.width);
        // iOS: the status bar, the home indicator and the keyboard cover the window's
        // edges (zero elsewhere). The window shrinks above the keyboard; the sidebar
        // and the note's contents keep clear of the bars while the note's page runs
        // under them. A taller keyboard scrolls the caret back above it.
        #[cfg(mobile)]
        if !crate::settings::prefs().welcomed {
            return div().relative().size_full().child(self.render_qy_welcome(window, cx))
                .children(self.render_pref_menu(window, cx)).into_any_element();
        }
        let insets = window.insets();
        let (inset_top, inset_bottom) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom));
        let keyboard = f32::from(insets.ime.bottom);
        if keyboard > self.keyboard_inset + 0.5 && let Some(ed) = &self.editor { ed.update(cx, |e, cx| { e.autoscroll = true; cx.notify(); }); }
        self.keyboard_inset = keyboard;
        if self.widen_from.is_some_and(|w| (w - vw).abs() > 0.5) { self.widen_from = None; }
        if self.standalone() && self.view == View::Doc {
            self.sidebar_open = false;
            self.sidebar_auto_hidden = false;
        }
        // The web build's window is the page: never resized from here.
        // Opened by hand: no longer waiting to come back by itself.
        if self.sidebar_open { self.sidebar_auto_hidden = false; }
        if !window.is_fullscreen() && !cfg!(target_family = "wasm") {
            let need = DOC_MIN_W + self.sidebar_w(window);
            if self.sidebar_open && vw < need - 0.5 {
                if !self.sidebar_was_open { window.resize(size(px(need), vs.height)); self.widen_from = Some(vw); }
                else if self.widen_from.is_none() { self.sidebar_open = false; self.sidebar_auto_hidden = true; }
            } else if self.sidebar_auto_hidden && vw >= need - 0.5 {
                self.sidebar_open = true;
                self.sidebar_auto_hidden = false;
            }
        }
        self.sidebar_was_open = self.sidebar_open;
        self.sync_focus(window, cx);
        let drawer = self.drawer(window);
        // The drawer opening (it remembers nothing yet): the note's keyboard and edit menu step aside.
        if drawer && self.sidebar_open && self.drawer_from.is_none() && let Some(e) = self.editor.clone() { e.update(cx, |e, cx| e.step_aside(window, cx)); }
        if !crate::sidebar::drawer_stays(&mut self.drawer_from, drawer && self.sidebar_open, &(self.view, self.current.clone())) && drawer { self.sidebar_open = false; }
        // A phone's drawer is always the documents': 设置 lists its sections on its own page.
        let sidebar = if self.sidebar_open { Some(if matches!(self.view, View::Settings | View::Trash) && !drawer { self.render_settings_sidebar(window, cx) } else if self.alone { self.render_folder_files(window, cx) } else { self.render_sidebar(window, cx) }) } else { None };
        let sidebar = sidebar.map(|s| if inset_top + inset_bottom > 0. { div().flex_none().h_full().pt(px(inset_top)).pb(px(if keyboard > 0. { 0. } else { inset_bottom })).child(s).into_any_element() } else { s });
        // A phone: over the note instead of beside it.
        let (sidebar, drawer_el) = if drawer { (None, sidebar.map(|s| self.render_drawer(s, window, cx))) } else { (sidebar, None) };
        let mut row_menu = self.render_row_menu(window, cx);
        row_menu.extend(self.render_cloud_pop(cx));
        #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
        row_menu.extend(self.render_qingyu(window, cx));
        if cx.has_global::<crate::cloud::Cloud>() { self.sync_conflicts(cx); }
        let phone_held = self.render_phone_held(window, cx);
        let resize = (self.sidebar_open && !drawer).then(|| self.render_resize_handle(window, cx));
        let resize_overlay = self.render_resize_overlay(cx);
        let folder_drag_overlay = self.render_folder_drag_overlay(cx);
        let card_drag_overlay = self.render_card_drag_overlay(window, cx);
        let file_drop = self.render_file_drop(window, cx);
        let create_menu = self.render_create_menu(window, cx);
        let crumb_menu = self.render_crumb_menu(cx);
        let search = self.render_search(window, cx);
        let doc_menu = self.render_doc_menu(window, cx);
        let doc_share = self.render_doc_share(window, cx);
        #[cfg(not(target_family = "wasm"))]
        let share_import = self.render_share_import(cx);
        #[cfg(target_family = "wasm")]
        let share_import: Option<AnyElement> = None;
        let doc_info = self.render_doc_info(cx);
        let comments_page = self.render_comments_page(window, cx);
        let history_ask = self.render_history_ask(cx);
        let email_login = self.render_email_login(window, cx);
        let history = self.render_history(cx);
        // The mouse's back / forward side buttons (and on a Mac the system's swipe between pages,
        // which GPUI reports as the same buttons): the same 后退 / 前进 as the 前往 menu and ⌘[ / ⌘].
        // A window listener rather than a mouse handler on the root, whose `is_hovered` a child over
        // the pointer (the board's canvas, a toolbar) would hide; its own hitbox, drawn over the page
        // and under the menus and dialogs, is hidden only by a layer that takes the pointer (a
        // dialog's scrim, a menu), so a press there leaves the page behind alone, as does any press
        // while a layer holds the keys (`layer_open`: that one only closes a menu). A fixed input,
        // as in a browser: the keys stay customizable in Settings.
        let nav_mouse = canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), {
            let view = cx.entity().downgrade();
            move |_, hitbox: Hitbox, window, _| {
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && hitbox.is_hovered(window)
                        && let Some(dir) = crate::nav_history::dir_for(ev.button) {
                        // taken whole: the press would otherwise go on to focus the page it
                        // was over, which `go` just replaced, leaving the keys with nobody
                        let _ = view.update(cx, |w, cx| if !w.layer_open(window) { w.go(dir, window, cx); window.prevent_default(); cx.stop_propagation(); });
                    }
                });
            }
        }).absolute().inset_0();
        // a dialog holds the keyboard while open (Esc and ↩ go to it, not to the editor behind)
        let dialog_open = self.export_md.is_some() || self.doc_info.is_some() || self.import_apps.is_some() || self.comments_page.is_some() || self.timeline.ask.is_some();
        #[cfg(not(target_family = "wasm"))]
        let dialog_open = dialog_open || self.share_import.is_some() || self.web_share_confirmation_open(cx) || matches!(self.qingyu.dialog, Some(crate::qingyu::ui::QingYuDialog::Account(_)));
        self.dialog_focus.sync(dialog_open, window, cx);
        let confirm = self.render_confirm(window, cx);
        let trash_menu = self.render_trash_menu(cx);
        let page_menus = self.render_page_menus(window, cx);
        let theme_menu = self.render_theme_menu(window, cx);
        let lang_menu = self.render_lang_menu(window, cx);
        let pref_menu = self.render_pref_menu(window, cx);
        let font_menu = self.render_font_menu(window, cx);
        let toast = crate::design::toast::toaster(window, cx);
        let forced_update = crate::update::prompt(window, cx);
        let mode_menu = self.render_mode_menu(cx);
        let tab_menu = self.render_tab_menu(cx);
        let divider_drag = self.render_divider_overlay(cx);
        // the tabs and panes (tabs.rs): the panes behind are drawn first, with their own pages
        let tiled = !drawer && !self.focus_mode.on() && !self.standalone();
        let behind = self.begin_panes(tiled, window, cx);
        let main = self.render_main(window, cx);
        let main = self.end_panes(main, behind, window, cx);
        let move_dlg = self.render_move_dialog(cx);
        let export_md = self.render_export_md(cx);
        let import_apps = self.render_import_apps(cx);
        // Only the note stands out: a white plane flush with the window's top,
        // right and bottom edges. The sidebar sits sunken on the window
        // surface beside it; a faint shade along the plane's left edge parts
        // the two (no gutter, radius or border).
        // A document sits on its theme's page colour; a phone's folder page on the grouped ground, under the status bar too.
        let page = if self.view == View::Doc { crate::editor_theme::Theme::bg_body() }
            else if (self.view == View::Folder && self.phone_pages(window)) || (matches!(self.view, View::Settings | View::Trash) && self.phone(window)) { crate::design::mobile::tone::grouped() } else { Theme::bg_body() };
        // Under the keyboard, whose top corners are round: the note's colour, not the window's.
        let under_keyboard = (keyboard > 0.).then(|| div().absolute().bottom_0().right_0().left(px(self.sidebar_room(window))).h(px(keyboard)).bg(page));
        // A phone's keyboard has no key to put it away: as in iOS's own apps,
        // dragging the page down does (before anything under the finger
        // scrolls, so every page and list behaves alike).
        // A keyboard left up with nothing to type into (the note's caret went
        // with its page, as on 设置): put away.
        #[cfg(mobile)]
        if keyboard > 0. {
            let stale = self.view != View::Doc && self.editor.as_ref().is_some_and(|e| e.read(cx).focus.is_focused(window));
            if stale || window.focused(cx).is_none() {
                cx.defer_in(window, move |_, window, cx| { if stale { window.blur(cx); } window.dismiss_virtual_keyboard(); });
            }
        }
        let note_editor = self.editor.clone();
        let swipe_down = (cfg!(mobile) && keyboard > 0.).then(|| canvas(|_, _, _| {}, move |_, _, window, _| {
            window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && ev.source == ScrollSource::Touch && f32::from(ev.delta.pixel_delta(px(20.)).y) > 6. {
                    // The note's block handle and edit menu go with its caret.
                    if let Some(e) = &note_editor { e.update(cx, |e, cx| e.step_aside(window, cx)); }
                    window.dismiss_virtual_keyboard();
                    window.blur(cx);
                }
            });
        }).absolute().size_0());
        // A phone's back swipe: the page slides off to the right over the one it goes back to.
        let swipe = if drawer { self.track_place(); self.swipe_progress(window, cx) } else { None };
        let back_layer = swipe.filter(|p| *p > 0.).and_then(|p| self.render_back_layer(p, inset_top, window, cx));
        let can_swipe = drawer && matches!(self.view, View::Doc | View::Folder) && self.back_target().is_some();
        let vw_now = f32::from(window.viewport_size().width);
        // The first listing still running, or fading out (`loading`): its layer over the page.
        crate::loading::drawn(cx);
        // The web page's skeleton goes once the sidebar is drawn as it will stay (not its loading rows).
        #[cfg(target_family = "wasm")]
        if !crate::loading::phase(cx).moving() || crate::loading::remote(cx) { crate::web::drawn(); }
        let load = crate::loading::phase(cx);
        if load.moving() { window.request_animation_frame(); }
        let cover = crate::loading::cover(cx);
        let covers = cover > 0. && if load.loading() { matches!(self.view, View::Default | View::Folder) } else { self.load_cover && load.moving() };
        let load_layer = covers.then(|| {
            let (counts, line) = cx.try_global::<crate::loading::Load>().map(|l| (l.counts(), l.line())).unwrap_or_default();
            // A Markdown file let go here opens where it is, as from the Finder.
            crate::loading::note_layer(load, cover, crate::loading::t(cx), counts, line)
                .on_drop(cx.listener(|w, paths: &ExternalPaths, window, cx| w.file_drop_paths(paths.paths().to_vec(), window, cx)))
        });
        // A phone's pages run under the status bar, their glass bar over it (`mobile::page`; a document its own).
        let note_top = if drawer && (self.view == View::Doc || self.view == View::Folder && self.phone_pages(window)) || self.phone(window) && matches!(self.view, View::Settings | View::Trash) { 0. } else { inset_top };
        let note = crate::regions::part(div().id("note"), &self.parts.page, &self.focus).relative().flex_1().min_w_0().h_full().pt(px(note_top)).flex().bg(page).shadow(crate::design::shadow::plane()).child(main)
            .when_some(swipe, |d, p| d.left(px(p * vw_now)))
            // A click on the page, the keys on the sidebar and nothing in the page taking them itself (its
            // margins, the backlinks): the page has them again, its caret where it was (VS Code's editor
            // group, clicked after the Explorer).
            .on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| {
                if w.view == View::Doc && w.sidebar_keys(window, cx) && let Some(ed) = &w.editor { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
            }))
            // Files from the Finder dropped on a folder's page are imported there.
            .when(matches!(self.view, View::Default | View::Folder), |d| d
                .on_drag_move(cx.listener(|w, ev: &DragMoveEvent<ExternalPaths>, _, cx| w.file_drag_move(ev, cx)))
                .on_drop(cx.listener(|w, paths: &ExternalPaths, window, cx| w.file_dropped(paths, window, cx))))
            .children(file_drop)
            .children(load_layer)
            .children(history);
        // Tab / ⇧Tab walk the window's controls; a key shows the focused one's ring, a click hides it
        crate::design::focus::root(div()
            .id("workspace")
            // iOS's Bold Text: text that names no weight of its own is a step heavier.
            .when(crate::phone::system().bold, |d| d.font_weight(FontWeight::MEDIUM))
            .key_context("Workspace"))
            .capture_action(cx.listener(|w, _: &crate::editor::keymap::Undo, window, cx| w.capture_file_history(false, window, cx)))
            .capture_action(cx.listener(|w, _: &crate::editor::keymap::Redo, window, cx| w.capture_file_history(true, window, cx)))
            .track_focus(&self.focus)
            // A click on what takes no input (title bar, page margins, the
            // sidebar's blank space) leaves the caret in the document, also
            // the click that brings the window back (#59). Runs before the
            // root takes focus; anything inside that takes focus did so first.
            .on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| {
                if w.view == View::Doc && w.editor.as_ref().is_some_and(|e| e.read(cx).focus.is_focused(window)) { window.prevent_default(); }
            }))
            .relative()
            .size_full()
            .pb(px(keyboard))
            .flex()
            .bg(Theme::window())
            .font_family(theme::ui_family())
            .text_color(Theme::text())
            // Window keys act on the window they were pressed in, not on
            // whichever window macOS considers active.
            .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, window, cx| w.track_sidebar_press(ev, window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|w, _, window, cx| { if w.tabs.drop.take().is_some() { cx.notify(); } w.finish_sidebar_click(window, cx) }))
            .on_action(cx.listener(|w, _: &CloseWindow, window, cx| w.close_window(window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::CloseTab, window, cx| w.close_front_tab(window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::NewTab, window, cx| { w.new_tab(None, true, window, cx); }))
            .on_action(cx.listener(|w, _: &crate::tabs::ReopenClosedTab, window, cx| w.reopen_closed_tab(window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::NextTab, window, cx| w.step_tab(true, window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::PreviousTab, window, cx| w.step_tab(false, window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectTab1, window, cx| w.select_tab(Some(0), window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectTab2, window, cx| w.select_tab(Some(1), window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectTab3, window, cx| w.select_tab(Some(2), window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectTab4, window, cx| w.select_tab(Some(3), window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectTab5, window, cx| w.select_tab(Some(4), window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectTab6, window, cx| w.select_tab(Some(5), window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectTab7, window, cx| w.select_tab(Some(6), window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectTab8, window, cx| w.select_tab(Some(7), window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::SelectLastTab, window, cx| w.select_tab(None, window, cx)))
            .on_action(cx.listener(|w, _: &crate::tabs::CloseOtherTabs, window, cx| { let t = w.tabs.front(); w.close_tabs_but(t, false, window, cx) }))
            .on_action(cx.listener(|w, _: &crate::tabs::SplitRight, window, cx| { let p = w.tabs.focus; w.split_pane(p, crate::tabs::Zone::Right, None, window, cx) }))
            .on_action(cx.listener(|w, _: &crate::tabs::SplitDown, window, cx| { let p = w.tabs.focus; w.split_pane(p, crate::tabs::Zone::Bottom, None, window, cx) }))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_action(cx.listener(|w, _: &OpenSettings, _, cx| w.show_view(View::Settings, cx)))
            .on_action(cx.listener(|w, _: &OpenAbout, _, cx| w.open_settings(crate::settings::Page::About, cx)))
            .on_action(cx.listener(|w, _: &CheckForUpdates, _, cx| { w.open_settings(crate::settings::Page::About, cx); crate::update::check(true, cx); }))
            .on_action(cx.listener(|w, _: &crate::nav_history::GoBack, window, cx| w.go(crate::nav_history::Dir::Back, window, cx)))
            .on_action(cx.listener(|w, _: &crate::nav_history::GoForward, window, cx| w.go(crate::nav_history::Dir::Forward, window, cx)))
            // a window for a file alone has no library to add to: a new note comes up in a window of its own
            .on_action(cx.listener(|w, _: &NewDoc, window, cx| if w.alone || w.standalone() { crate::quick_note::open(cx) } else { w.new_doc(window, cx) }))
            .on_action(cx.listener(|w, _: &ImportDoc, window, cx| w.open_import(window, cx)))
            .on_action(cx.listener(|w, _: &OpenFile, window, cx| w.open_file_dialog(window, cx)))
            .on_action(cx.listener(|w, _: &OpenFolder, window, cx| w.open_folder_dialog(window, cx)))
            .on_action(cx.listener(|w, _: &ImportFolder, window, cx| w.open_import_folder(window, cx)))
            .on_action(cx.listener(|w, _: &ImportFromApps, window, cx| w.open_import_apps(None, window, cx)))
            .on_action(cx.listener(|w, _: &crate::focus::ToggleFocus, window, cx| w.toggle_focus(window, cx)))
            .on_action(cx.listener(|w, _: &crate::regions::FocusNextPart, window, cx| w.focus_part(true, window, cx)))
            .on_action(cx.listener(|w, _: &crate::regions::FocusPrevPart, window, cx| w.focus_part(false, window, cx)))
            .on_action(cx.listener(|w, _: &ToggleSidebar, window, cx| {
                // 专注模式 has no sidebar: asking for it leaves, with the sidebar shown
                if w.focus_mode.on() { w.leave_focus(window, cx); w.set_sidebar(true, cx); return; }
                let open = !w.sidebar_open;
                w.set_sidebar(open, cx);
            }))
            .on_action(cx.listener(|w, _: &RevealInSidebar, window, cx| if !w.alone && !w.standalone() { w.reveal_current(window, cx) }))
            .on_action(cx.listener(|w, _: &crate::copy_path::CopyPath, _, cx| w.copy_current_path(false, cx)))
            .on_action(cx.listener(|w, _: &crate::copy_path::CopyRelativePath, _, cx| w.copy_current_path(true, cx)))
            .on_action(cx.listener(|w, _: &FindInDoc, window, cx| w.find_in_doc(false, window, cx)))
            .on_action(cx.listener(|w, _: &ReplaceInDoc, window, cx| {
                let replace = !w.reading();
                w.find_in_doc(replace, window, cx)
            }))
            .on_action(cx.listener(|w, _: &crate::modes::EditMode, window, cx| w.set_mode(false, window, cx)))
            .on_action(cx.listener(|w, _: &crate::modes::ReadMode, window, cx| w.set_mode(true, window, cx)))
            .on_action(cx.listener(|w, _: &crate::typewriter::ToggleTypewriter, _, cx| w.set_typewriter(!crate::settings::typewriter(), true, cx)))
            .on_action(cx.listener(|w, _: &crate::editor::vim::ToggleVim, _, cx| w.toggle_vim(cx)))
            .on_action(cx.listener(|w, _: &crate::zoom::ZoomInText, _, cx| w.zoom_text(Some(true), cx)))
            .on_action(cx.listener(|w, _: &crate::zoom::ZoomOutText, _, cx| w.zoom_text(Some(false), cx)))
            .on_action(cx.listener(|w, _: &crate::zoom::ResetTextZoom, _, cx| w.zoom_text(None, cx)))
            .on_action(cx.listener(|w, _: &crate::typewriter::ToggleParagraphFocus, _, cx| w.set_paragraph_focus(!crate::settings::paragraph_focus(), true, cx)))
            .on_action(cx.listener(|w, _: &crate::modes::ToggleShortcuts, _, cx| {
                w.shortcuts = !w.shortcuts;
                cx.notify();
            }))
            .on_key_down(cx.listener(|w, ev: &KeyDownEvent, window, cx| {
                // The theme dropdown: ↑ ↓ preview, ↩ applies, Esc closes it (not 设置).
                if (w.theme_menu.is_some() && w.theme_menu_key(&ev.keystroke.key, cx)) || (w.lang_menu.is_some() && w.lang_menu_key(&ev.keystroke.key, cx))
                    || (w.pref_menu.is_some() && w.pref_menu_key(&ev.keystroke.key, cx)) {
                    // ↩ picked a row: its release doesn't click the focused trigger open again
                    crate::design::focus::eat_key_up();
                    cx.stop_propagation();
                    return;
                }
                // the keys on the sidebar: its tree's cursor (`tree_keys`)
                if w.view != View::Settings && w.focus.is_focused(window) && w.tree_key(&ev.keystroke, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                // Esc leaves 设置 (unless its filter field has the caret).
                if ev.keystroke.key == "escape" && w.view == View::Settings && !w.settings_filter.read(cx).is_focused(window) {
                    w.close_settings(cx);
                    cx.stop_propagation();
                    return;
                }
                // Esc in the sidebar or the header (nothing there took it): back to the document
                if ev.keystroke.key == "escape" && !w.doc_menu && !w.mode_menu && w.doc_info.is_none() && w.history.is_none() && w.escape_to_page(window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key == "escape" && (w.doc_info.is_some() || w.history.is_some() || w.doc_menu || w.mode_menu) {
                    w.doc_info = None;
                    if w.history.is_some() { w.close_history(cx); }
                    w.mode_menu = false;
                    w.doc_menu = false;
                    w.doc_sub = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            // Esc leaves 批量操作 (closing its menu or confirmation first), even from the editor.
            // Esc closes the document's menus first (Radix's DropdownMenu). The editor binds Esc to its
            // own action, which runs before any key listener, and spends it selecting the block: take
            // the action on its way down while a menu is open (a switch row keeps the menu open, so
            // Esc is how it goes).
            .capture_action(cx.listener(|w, _: &crate::editor::keymap::Escape, window, cx| {
                // a row's menu (sidebar, folder page, right-click) or the 新建 menu: Esc shuts it first
                if w.close_list_menus(window, cx) { cx.stop_propagation(); return; }
                if w.doc_menu || w.mode_menu {
                    w.mode_menu = false;
                    w.doc_menu = false;
                    w.doc_sub = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(|w, ev: &KeyDownEvent, window, cx| {
                // A required update waits for 立即重启更新 (↩): no key reaches the window beneath.
                if crate::update::blocking(cx) {
                    if ev.keystroke.key == "enter" { crate::update::install(cx); }
                    cx.stop_propagation();
                    return;
                }
                let undo = ev.keystroke.modifiers.secondary(cx) && matches!(ev.keystroke.key.as_str(), "z" | "y");
                if w.store.file_task_busy() || (w.file_history.busy && !undo) { cx.stop_propagation(); return; }
                #[cfg(not(target_family = "wasm"))]
                if ev.keystroke.key == "escape" && (w.share_import.is_some() || w.web_share_confirmation_open(cx)) { return; }
                if ev.keystroke.key == "escape" && w.share_open() {
                    w.close_doc_share(cx);
                    cx.stop_propagation();
                    return;
                }
                // 版本历史: the editor keeps the caret, so Esc has to be taken
                // before it reaches the read-only key handler.
                if ev.keystroke.key == "escape" && w.preview.is_some() {
                    w.exit_preview(cx); cx.stop_propagation(); return;
                }
                if ev.keystroke.key == "escape" && w.history.is_some() {
                    w.close_history(cx); cx.stop_propagation(); return;
                }
                if ev.keystroke.key == "escape" && w.has_card_drag() {
                    w.cancel_card_drag(cx); cx.stop_propagation(); return;
                }
                if ev.keystroke.key == "escape" && (w.folder_drag.active.is_some() || w.folder_drag.pins.active.is_some()) {
                    w.end_folder_drag(true, cx); cx.stop_propagation(); return;
                }
                if w.record_shortcut(ev, cx) { return; }
                // Esc cancels a confirmation dialog or an open QingYu dialog (without leaving Settings).
                if ev.keystroke.key == "escape" && w.qingyu.dialog.is_some() {
                    #[cfg(not(target_family = "wasm"))]
                    w.qy_flow_back(window, cx);
                    #[cfg(target_family = "wasm")]
                    { w.qingyu.dialog = None; cx.notify(); }
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key == "escape" && (w.confirm.is_some() || w.export_md.is_some() || w.import_apps.is_some()) {
                    w.confirm = None;
                    w.after_save = None;
                    w.export_md = None;
                    w.import_apps = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // 专注模式: Esc leaves (the editor, when it has the caret, after its own uses of Esc)
                if ev.keystroke.key == "escape" && w.focus_mode.on() && !w.search_open && !w.editor.as_ref().is_some_and(|e| e.read(cx).focus.is_focused(window)) {
                    w.leave_focus(window, cx); cx.stop_propagation(); return;
                }
                // Esc shuts a row's menu or the 新建 menu (Radix's DropdownMenu), in 批量操作 or not
                if ev.keystroke.key == "escape" && !w.search_open && w.rename.is_none() && w.close_list_menus(window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key != "escape" || w.batch.is_none() || w.search_open || w.rename.is_some() {
                    return;
                }
                w.batch = None;
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|w, _: &FocusSearch, window, cx| {
                // searching is the library's: a file alone has nothing to search through
                if w.alone || w.standalone() { return }
                if w.search_open { w.close_search(window, cx); } else { w.open_search(window, cx); }
                cx.stop_propagation();
            }))
            // On the window, which stays put: the gesture is delivered where it started.
            .when(can_swipe, |d| d.on_back_gesture(cx.listener(|w, ev: &BackGestureEvent, window, cx| w.back_gesture(ev, window, cx))))
            .children(under_keyboard)
            .children(swipe_down)
            .children(sidebar.map(|s| crate::regions::part(div().flex_none().h_full(), &self.parts.sidebar, &self.focus).child(s)))
            .children(back_layer)
            .child(note)
            .child(nav_mouse)
            .children(drawer_el)
            .children(resize)
            // 专注模式: the caption buttons come and go with the top strip
            .children(crate::ui::window_controls(window).and_then(|c| if !self.focus_mode.on() { Some(c) } else { let o = self.focus_mode.opacity(); (o > 0.).then(|| c.opacity(o)) }))
            .children(row_menu)
            .children(phone_held)
            .children(doc_menu)
            .children(doc_share)
            .children(share_import)
            .children(mode_menu)
            .children(tab_menu)
            .children(divider_drag)
            .child(self.tab_drag_watch())
            .children(doc_info)
            .children(comments_page)
            .children(history_ask)
            .children(email_login)
            .children(trash_menu)
            .children(page_menus)
            .children(theme_menu)
            .children(lang_menu)
            .children(pref_menu)
            .children(font_menu)
            .children(confirm)
            .children(move_dlg)
            .children(export_md)
            .children(import_apps)
            .children(search)
            .children(resize_overlay)
            .children(folder_drag_overlay)
            .when(self.file_history.busy || self.store.file_task_busy(), |d| d.child(deferred(div().id("file-history-pending").absolute().inset_0().occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())).with_priority(20)))
            .children(card_drag_overlay)
            .children(create_menu)
            .children(crumb_menu)
            .children(forced_update)
            .children(toast)
            .children(crate::devtools::frame_probe())
            .into_any_element()
    }
}

/// Fault injection against real window/save code, available only in the harness build.
#[cfg(feature = "devtools")]
#[derive(Clone)]
struct SaveSafetyQa(Vec<(WindowHandle<Workspace>, String)>);
#[cfg(feature = "devtools")]
impl Global for SaveSafetyQa {}

#[cfg(feature = "devtools")]
pub(crate) fn check_save_safety(phase: &str, cx: &mut App) {
    use crate::model::{Document, RichText};
    let doc = |title: &str| Document { title: RichText::plain(title), ..Default::default() };
    if phase == "setup" {
        let mut store = cx.global::<SharedStore>().clone();
        let mut windows = vec![];
        for name in ["A", "B", "C"] {
            let id = store.create_from(&doc(name)).unwrap();
            let open_id = id.clone();
            let handle = cx.open_window(crate::devtools::parked(WindowOptions { focus: false, ..Default::default() }, cx), |window, cx| {
                cx.new(|cx| Workspace::new_document_window(Some(open_id), None, window, cx))
            }).unwrap();
            handle.update(cx, |ws, _, cx| {
                ws.editor.as_ref().unwrap().update(cx, |e, cx| e.receive_document(&crate::editor::core::Core::new(doc(&format!("local-{name}"))), cx));
                ws.unsaved = true;
            }).unwrap();
            if name != "C" {
                fdl_core::vfs::write(store.file_path(&id).unwrap(), crate::docxml::serialize(&doc(&format!("disk-{name}")))).unwrap();
            }
            windows.push((handle, id));
        }
        quit(cx);
        for (handle, _) in &windows[..2] {
            handle.update(cx, |ws, _, _| assert!(ws.unsaved && matches!(ws.confirm, Some(Confirm::SaveFailed)))).unwrap();
        }
        assert_eq!(store.load(&windows[2].1).unwrap().title.text, "local-C");
        windows[0].0.update(cx, |ws, window, cx| {
            ws.resolve_save_failed(true, window, cx);
            assert!(ws.unsaved);
            ws.confirm = None;
            ws.resolve_save_failed(false, window, cx);
            assert!(!ws.unsaved);
            assert_eq!(ws.editor.as_ref().unwrap().read(cx).core.doc.title.text, "disk-A");
        }).unwrap();
        cx.set_global(SaveSafetyQa(windows));
        eprintln!("save-safety: all windows checked; successful sibling saved; retry and reload checked");
    } else {
        let windows = cx.global::<SaveSafetyQa>().0.clone();
        windows[1].0.update(cx, |ws, window, cx| {
            assert!(ws.unsaved && matches!(ws.confirm, Some(Confirm::SaveFailed)));
            ws.after_save = None;
            ws.save_failed_copy(window, cx);
            assert!(!ws.unsaved);
            assert_eq!(ws.editor.as_ref().unwrap().read(cx).core.doc.title.text, "disk-B");
            assert!(ws.store.list().iter().any(|e| e.title.starts_with("local-B")));
        }).unwrap();
        windows[0].0.update(cx, |ws, _, cx| {
            ws.editor.as_ref().unwrap().update(cx, |e, cx| e.receive_document(&crate::editor::core::Core::new(doc("after-reload")), cx));
            ws.unsaved = true;
            assert!(ws.flush(cx));
            assert_eq!(ws.store.load(ws.current.as_ref().unwrap()).unwrap().title.text, "after-reload");
        }).unwrap();
        eprintln!("save-safety: PASS; remaining conflict blocked quit; copy preserved; edit after reload saved cleanly");
        for (handle, _) in windows { handle.update(cx, |_, window, _| window.remove_window()).unwrap(); }
    }
}

#[cfg(test)]
mod menu_tests {
    use super::{Menu, MenuItem, menu_bar};
    use crate::settings::tr;

    fn names(menus: &[Menu]) -> Vec<String> {
        fn walk(items: &[MenuItem], out: &mut Vec<String>) {
            for i in items {
                match i {
                    MenuItem::Action { name, .. } => out.push(name.to_string()),
                    MenuItem::Submenu(m) => { out.push(m.name.to_string()); walk(&m.items, out); }
                    _ => {}
                }
            }
        }
        let mut out = vec![];
        for m in menus { out.push(m.name.to_string()); walk(&m.items, &mut out); }
        out
    }

    /// 文件's import group has what the in-window 导入 menus have: 从其他应用导入… (思源笔记,
    /// Obsidian, Typora…) next to 导入文件夹.
    #[test]
    fn the_file_menu_imports_from_other_apps() {
        let file = names(&menu_bar(false));
        let at = |n: &str| file.iter().position(|d| d == n).unwrap_or_else(|| panic!("{n}"));
        assert_eq!(at(tr("从其他应用导入…", "Import from Another App…")), at(tr("导入文件夹…", "Import Folder…")) + 1);
        assert!(!file.iter().any(|d| d == "导入思源笔记…" || d == "Import from SiYuan…"), "思源笔记 is one of the apps now");
        assert_eq!(at(tr("导入文件夹…", "Import Folder…")), at(tr("导入为文档…", "Import as Document…")) + 1);
    }

    #[test]
    fn markdown_menus_leave_out_what_markdown_cannot_keep() {
        let (doc, md) = (names(&menu_bar(false)), names(&menu_bar(true)));
        let gone = [tr("提醒", "Reminder"), tr("下划线", "Underline"), tr("对齐", "Align"), tr("左对齐", "Align left"), tr("居中对齐", "Align center"), tr("右对齐", "Align right")];
        for n in gone { assert!(doc.iter().any(|d| d == n) && !md.iter().any(|d| d == n), "{n}"); }
        // Everything else stays, in the same order.
        assert_eq!(doc.into_iter().filter(|d| !gone.contains(&d.as_str())).collect::<Vec<_>>(), md);
    }
}
