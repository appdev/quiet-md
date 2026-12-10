#![recursion_limit = "512"]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
// std calls that panic in a browser (clippy.toml); natively web_time is std, so only here.
#![cfg_attr(target_family = "wasm", deny(clippy::disallowed_methods))]

pub(crate) const APP_ID: &str = "com.s1dashu.quietmd";

mod app;
mod agent_connect;
#[cfg(unix)]
mod big_alloc;
mod board;
#[cfg(unix)]
#[global_allocator]
static ALLOC: big_alloc::Alloc = big_alloc::Alloc;
mod shared_store;
mod quick_note;
mod assets;
mod changelog;
mod guides;
mod clipboard;
mod cloud;
#[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
mod qingyu;
#[cfg(feature = "devtools")]
mod devtools;
/// Without the `devtools` feature (release builds) nothing reads FDL_SCRIPT;
/// only the built-in release self-test (`selftest.rs`) runs unattended.
#[cfg(not(feature = "devtools"))]
mod devtools {
    pub static RENDER_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    pub fn scripted() -> bool { crate::selftest::active() }
    pub fn start(_: &mut gpui::Window, _: &mut gpui::App) {}
    pub fn opened(_: &mut gpui::Window, _: &mut gpui::App) {}
    pub fn parked(options: gpui::WindowOptions, _: &gpui::App) -> gpui::WindowOptions { options }
    pub fn take_pick() -> Option<Vec<std::path::PathBuf>> { None }
    pub fn file_drag() -> bool { false }
    pub fn rows_begin(_: &gpui::Window) {}
    pub fn row_probe(_: impl Into<gpui::SharedString>) -> Option<gpui::AnyElement> { None }
    pub fn anchor_probe(_: impl Into<gpui::SharedString>) -> Option<gpui::AnyElement> { None }
    pub fn frame_begin() {}
    pub fn frame_probe() -> Option<gpui::AnyElement> { None }
    pub fn span(_: &'static str) -> Option<()> { None }
    pub fn parks() -> bool { false }
    pub fn hide_cursor(cx: &mut gpui::App) { cx.hide_cursor_until_mouse_moves(); }
    pub fn before_windows() {}
}
mod design;
mod disk_watch;
mod disk_poll;
mod docinfo;
mod docshare;
mod copy_path;
mod docmenu;
mod editor;
mod highlight;
mod history;
mod folder_page;
mod folder_table;
mod masonry;
mod html;
mod input;
mod logging;
mod modes;
mod spelling;
mod typewriter;
mod zoom;
mod import_sources;
mod nav_history;
#[cfg(target_os = "macos")]
mod native_header;
#[cfg(not(target_os = "macos"))]
#[path = "native_header_fallback.rs"]
mod native_header;
mod mermaid;
mod on_top;
mod focus;
mod regions;
mod reminders;
mod tree_keys;
mod page_keys;
mod printing;
mod search;
mod comments_page;
mod phone;
mod phone_nav;
mod siyuan;
#[cfg(not(target_family = "wasm"))]
mod selftest;
#[cfg(target_family = "wasm")]
mod selftest {
    pub fn active() -> bool { false }
    pub fn start(_: &mut gpui::Window, _: &mut gpui::App) {}
}
mod sidebar;
mod local_files;
mod loading;
mod local_folders;
#[cfg(any(windows, target_os = "linux", test))]
mod single_instance;
mod sidebar_drag;
mod sidebar_drop;
mod folder_card;
mod folders;
mod file_history;
mod pin_drag;
mod settings;
mod table;
mod tabs;
mod l10n;
mod themes;
mod fonts;
mod font_classes;
mod font_downloads;
#[cfg(target_os = "ios")]
mod url_session;
#[cfg(target_os = "android")]
mod android;
mod gallery;
mod shortcuts;
#[allow(dead_code, unused_imports)]
mod feishu_theme;
#[allow(dead_code, unused_imports)]
mod editor_theme;
#[allow(dead_code, unused_imports)]
mod editor_ui;
mod theme;
mod transfer;
mod timeline;
mod trash;
mod tree;
mod entries;
mod tree_writes;
mod ui;
mod update;
#[cfg(not(target_family = "wasm"))]
mod usage;
#[cfg(target_family = "wasm")]
mod usage {
    pub fn opened() {}
    pub fn forget() {}
    pub fn quitting() {}
    pub fn init(_: &mut gpui::App) {}
}
#[cfg(target_family = "wasm")]
mod web;
#[cfg(target_family = "wasm")]
mod web_state;

use fdl_core::{docxml, lang, markdown, model, palette, paste, store, time, whiteboard};

use gpui::*;

#[cfg(target_os = "macos")]
fn set_app_icon() {
    use objc::{class, msg_send, sel, sel_impl};
    use objc::runtime::Object;
    let Some(png) = crate::assets::get("branding/app-icon.png") else { return };
    unsafe {
        // A bundle with its own icon keeps it (the preview's has a dev ribbon);
        // only a bare binary (`cargo run`) borrows the app icon.
        let bundle: *mut Object = msg_send![class!(NSBundle), mainBundle];
        let key: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"CFBundleIconFile".as_ptr()];
        let own: *mut Object = msg_send![bundle, objectForInfoDictionaryKey: key];
        if !own.is_null() { return }
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes:png.as_ptr() length:png.len()];
        let image: *mut Object = msg_send![class!(NSImage), alloc];
        let image: *mut Object = msg_send![image, initWithData:data];
        if !image.is_null() {
            // AppKit draws the icon into a bitmap at the image's size in points
            // and keeps it: the 1024 px PNG reads as 1024 pt, 2048² px (32 MB)
            // on a Retina screen. The Dock shows at most 256 pt.
            let _: () = msg_send![image, setSize: core_graphics::geometry::CGSize::new(256., 256.)];
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, setApplicationIconImage:image];
            let _: () = msg_send![image, release];
        }
    }
}

/// The main window's options: at `at`, else at the remembered spot on its own
/// display, clamped into the work area.
pub(crate) fn main_window_options(scripted: bool, at: Option<Bounds<Pixels>>, cx: &mut App) -> WindowOptions {
    // Scripted dev runs must not steal keyboard focus from whatever the
    // user is typing into.
    let (display_id, mut bounds) = match at { Some(at) => (None, at), None => quick_note::main_window_bounds(cx) };
    // A half-point origin (an odd leftover height) makes AppKit grow the
    // window by a point when it aligns the frame to pixels.
    bounds.origin = bounds.origin.map(|v| v.round());
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // The frame is measured from that display's own top-left corner, so the
        // window has to be opened on it: anywhere else that number means
        // somewhere on another screen (#253).
        display_id,
        window_background: crate::theme::window_background(),
        app_id: Some(crate::APP_ID.into()),
        window_decorations: if cfg!(target_os = "linux") { Some(WindowDecorations::Client) } else { None },
        titlebar: Some(TitlebarOptions {
            title: Some(crate::settings::app_name().into()),
            appears_transparent: cfg!(any(target_os = "macos", target_os = "windows")),
            traffic_light_position: Some(crate::focus::lights_at()),
        }),
        window_min_size: Some(size(px(app::DOC_MIN_W), px(480.))),
        // AppKit does not drag from the transparent title bar: the app marks its
        // own drag areas (ui::TitleBarExt) and moves the window itself.
        app_owns_titlebar_drag: true,
        focus: !scripted,
        ..Default::default()
    }
}

/// The main window, at `at` or else the remembered spot.
pub(crate) fn open_main_window(scripted: bool, at: Option<Bounds<Pixels>>, cx: &mut App) {
    let options = devtools::parked(main_window_options(scripted, at, cx), cx);
    cx.open_window(options, |window, cx| {
        devtools::start(window, cx);
        selftest::start(window, cx);
        cx.new(|cx| app::Workspace::new(window, cx))
    })
    .expect("open window");
}

/// A main window that isn't shown, to take Markdown files from outside the library: each opens in a
/// window of its own and this one closes, so opening a file from the Finder brings up that file
/// alone (#523).
pub(crate) fn open_main_window_for_files(scripted: bool, cx: &mut App) {
    let options = devtools::parked(WindowOptions { show: false, focus: false, ..main_window_options(scripted, None, cx) }, cx);
    // A script plays in the window that shows (`devtools::opened`, or this one once it does): this one may close unseen.
    cx.open_window(options, |window, cx| {
        cx.new(|cx| { let mut w = app::Workspace::new(window, cx); w.for_files = true; w })
    })
    .expect("open window");
}

/// Everything that needs the library, then the main window.
/// `opening` hands over the top-level folders: the desktop's waits for its thread.
fn start(existed: bool, scripted: bool, opening: impl FnOnce() -> (fdl_core::top_folders::TopFolders, Option<String>), incoming: local_files::Incoming, cx: &mut App) {
    changelog::startup(existed);
    shortcuts::init(cx);
    // No top-level folder is fatal: one that can't be opened shows as such in the sidebar.
    let (tops, access_warning) = opening();
    cx.set_global(shared_store::SharedStore::with_top_folders(tops));
    let mut moved = vec![];
    cx.global::<shared_store::SharedStore>().each(|s| moved.extend(s.migrated.take()));
    for r in moved { changelog::migrated(&r); }
    // The top-level folder in front brings its own look (W21).
    settings::top_switched(cx);
    // The web build has no global shortcut to register; a scripted run takes ⌘⇧N but registers none.
    if !cfg!(target_family = "wasm") { quick_note::install(cx, !scripted); }
    app::set_menus(cx);
    update::init(cx);
    cloud::init(cx);
    #[cfg(not(target_family = "wasm"))]
    cx.background_spawn(async {
        use fdl_core::remote::cloud::local::Home;
        if let Err(e) = Home::new().remove_native_configuration() { logging::write(&format!("legacy cloud settings: {e}")); }
    }).detach();
    // Update checks and other requests share the proxy from Network & Privacy.
    #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
    {
        fdl_core::remote::proxy::set_override(Some(settings::prefs().sync_proxy.clone()));
        cx.background_spawn(async { fdl_core::remote::proxy::route() }).detach();
    }
    #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
    qingyu::init(cx);
    usage::init(cx);
    devtools::before_windows();
    // Started to open Markdown files: they may all be outside the library, each in a window of its own (#523).
    if incoming.only_markdown() { open_main_window_for_files(scripted, cx) } else { open_main_window(scripted, None, cx) }
    // A synced library (or one used elsewhere) moves to real folders only once the user agrees.
    if let store::MigrationState::NeedsConsent(r) = store::Store::migration_state(&store::Store::active_dir()) && settings::migrate_ask_due()
        && let Some(ws) = cx.windows().into_iter().find_map(|w| w.downcast::<app::Workspace>()) {
        let _ = ws.update(cx, |w, _, cx| { w.confirm = Some(app::Confirm::Migrate(r)); cx.notify(); });
    }
    if let Some(warn) = access_warning
        && let Some(ws) = cx.windows().into_iter().find_map(|w| w.downcast::<app::Workspace>()) {
        let _ = ws.update(cx, |w, _, cx| w.show_toast_kind(ui::ToastKind::Error, &warn, cx));
    }
    incoming.deliver(cx);
    local_folders::follow_folder_list(cx);
}

/// Fonts, keys, preferences and theme: the same for the desktop and the web build.
pub(crate) fn init_app(cx: &mut App) {
    // The editor and fields hide the pointer themselves while typing
    // (`pointer_hidden`); GPUI would also hide it for shortcuts.
    cx.set_cursor_hide_mode(CursorHideMode::Never);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    editor::emoji::load_font(cx);
    editor::math::load_fonts(cx);
    font_downloads::init(cx);
    board::fonts::load(cx);
    editor::image::init_pictures(cx);
    input::bind_keys(cx);
    editor::keymap::bind_keys(cx);
    editor::image::bind_keys(cx);
    board::bind_keys(cx);
    app::bind_keys(cx);
    regions::bind_keys(cx);
    settings::load();
    settings::apply_appearance(&settings::prefs().appearance);
    settings::sync_dark(cx);
    themes::load(&settings::prefs().theme_id(), false, || cx.text_system().all_font_names());
    settings::check_fonts(cx);
    cx.observe_global::<font_downloads::Changed>(settings::font_changed).detach();
}

#[cfg(target_os = "ios")]
fn ios_device_model() -> Option<String> {
    use objc2::{msg_send, runtime::{AnyClass, AnyObject}};
    use objc2_foundation::NSString;
    unsafe {
        let cls = AnyClass::get(c"UIDevice")?;
        let d: *mut AnyObject = msg_send![cls, currentDevice];
        if d.is_null() { return None }
        let m: *mut AnyObject = msg_send![d, model];
        let s = m.cast::<NSString>().as_ref()?.to_string();
        (!s.trim().is_empty()).then(|| s.trim().to_string())
    }
}

#[cfg(target_family = "wasm")]
fn main() { web::main() }

#[cfg(not(target_family = "wasm"))]
fn main() {
    // `--self-test`: runs the built-in release checks in launches of its own.
    if let Some(code) = selftest::command() { std::process::exit(code) }
    logging::init();
    // the design system's 组件库 panel alone: no library, no main window (src/gallery)
    if gallery::wanted() { return gallery::run(); }
    let scripted = devtools::scripted();
    // Markdown files opened from the Finder or the command line are edited in place.
    let incoming = local_files::Incoming::from_args();
    // Windows and Linux start a copy for each file opened: the one running takes them (#436).
    #[cfg(any(windows, target_os = "linux"))]
    if !scripted {
        if single_instance::hand_over(&incoming.handoff()) { return }
        single_instance::listen();
    }
    // No single-instance guard: copies may share a library (builds tested
    // side by side; only files opened go to one running, `single_instance`).
    // `Store` rereads an index another copy rewrote before writing its own,
    // and `guides` seeds a new library only once.
    // The store asks the system whether a library is in iCloud through this.
    #[cfg(target_os = "macos")]
    store::set_ubiquity_probe(import_sources::ubiquitous);
    // Other devices' conflict notes name this one "iPhone" / "iPad", not "iOS 15df".
    #[cfg(target_os = "ios")]
    if let Some(m) = ios_device_model() { store::set_device_name(&m) }
    let root = store::Store::legacy_dir();
    let fixed = std::env::var_os("QUIET_MD_HOME").is_some();
    logging::write(&format!("library {}", root.display()));
    // The top-level folders: a folders.json (even an empty one: every folder removed) or the
    // library builds before it used means this computer has been here
    // before, and can show 更新日志.
    let existed = (!fixed && fdl_core::vfs::PathExt::fs_exists(fdl_core::top_folders::TopFolders::list_file().as_path())) || guides::seeded(&root).unwrap_or(false);
    // A first launch goes straight in: the default library (an old `Quiet.md`
    // is kept, `Store::default_in`) gets the guides and becomes a top-level
    // folder; the window opens on its first guide (`open_start`). That and
    // opening the top-level folders (the guides come in the current format,
    // so a new library has nothing to upgrade) run beside GPUI's own
    // start-up, which takes longer; `start` waits for them.
    let seed = (fixed || !existed) && (!scripted || selftest::active());
    let first = !existed && !scripted && !fixed;
    let guide_language = guides::language(settings::prefs().lang());
    let opening = std::thread::spawn(move || {
        let mut access_warning: Option<String> = None;
        let root_ok = if !scripted {
            match fdl_core::remote::qingyu::probe_startup_access(&root) {
                Ok(()) => true,
                Err(err) => {
                    logging::write(&format!("library access probe failed: {err}"));
                    if access_warning.is_none() {
                        access_warning = Some(err);
                    }
                    false
                }
            }
        } else {
            true
        };
        if seed && root_ok && let Err(err) = guides::initialize(&root, guide_language) {
            logging::fatal(&format!("无法初始化文档库 / Could not set up the library at {}", root.display()), &err);
        }
        let mut tops = if local_folders::single_workspace() { fdl_core::top_folders::TopFolders::load_workspace() } else { fdl_core::top_folders::TopFolders::load() };
        // First launch's library is a top-level folder even beside a list older builds left.
        if first && root_ok { let _ = tops.add(&root); }
        (tops, access_warning)
    });
    let app = platform_application().with_assets(assets::Assets);
    let urls = incoming.clone();
    app.on_open_urls(move |u| urls.push_urls(u));
    // macOS keeps running after ⌘W closes the last window (quick notes stay
    // available); clicking the Dock icon then brings the main window back.
    // A file opened from the Finder may come with the reopen: a moment later it has its window (#523).
    app.on_reopen(|cx| {
        cx.spawn(async |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            cx.update(|cx| if cx.windows().is_empty() { open_main_window(false, None, cx) });
        }).detach();
    });
    let launch = move |cx: &mut App| {
        #[cfg(target_os = "macos")]
        set_app_icon();
        init_app(cx);
        #[cfg(target_os = "android")]
        android::install_back();
        let quick_enabled = !scripted;
        start(existed, scripted, move || opening.join().unwrap_or_else(|e| std::panic::resume_unwind(e)), incoming, cx);
        cx.on_window_closed(move |cx, _| {
            if (!quick_enabled || !cfg!(target_os = "macos")) && cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if !scripted {
            cx.activate(true);
        }
    };
    // Android's Activity owns the run loop: the app is kept and entered on each frame (src/android.rs).
    #[cfg(target_os = "android")]
    gpui_android::run_with(app, launch);
    #[cfg(not(target_os = "android"))]
    app.run(launch);
}

/// This system's GPUI application.
pub(crate) fn platform_application() -> Application {
    #[cfg(target_os = "android")]
    return gpui_android::application();
    #[cfg(not(target_os = "android"))]
    gpui_platform::application()
}
