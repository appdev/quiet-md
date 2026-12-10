//! 视频或文件 (`<figure><source/></figure>`): the file card, the preview
//! (the first page or frame from Quick Look's thumbnailer, the inline audio
//! player), its toolbar, and inserting picked or dropped files.

use fdl_core::vfs::{PathExt as _, KindExt as _};
use super::core::{DropPlace, Pos, Selection, TITLE};
use super::overlays::{Probe, at};
use super::render::{Env, R};
use super::view::{Editor, Menu};
use crate::store::image_path;
use crate::model::*;
use crate::store::Store;
use crate::editor_theme::{self as theme, Theme, craft};
use crate::editor_ui::{ROW_RADIUS, TipExt, icon};
use crate::design::toolbar::{TOOLBAR_H, toolbar_layout, w as tw};
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, Toggle, Toolbar};
use super::image::picture;
use gpui::{prelude::FluentBuilder, *};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use crate::design::Pointer;

/// `.docx-width-mode .preview-wrap:not(audio):not(video) { max-width: 818px }`.
const PREVIEW_MAX_W: f32 = 818.;
/// New attachments open as 预览视图 under these sizes (documents, video).
const DOC_PREVIEW_MAX: u64 = 10 << 20;
/// Cards in the page stay crisp: radius 5 with a 1pt hairline.
const RADIUS: f32 = 5.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Pdf,
    Word,
    Excel,
    Ppt,
    Video,
    Audio,
    Image,
    Zip,
    Text,
    Code,
    Other,
}

fn ext_of(name: &str) -> String {
    Path::new(name).extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase()
}

pub fn kind_of(name: &str) -> Kind {
    match ext_of(name).as_str() {
        "pdf" => Kind::Pdf,
        "doc" | "docx" | "rtf" | "pages" | "odt" | "wps" => Kind::Word,
        "xls" | "xlsx" | "csv" | "numbers" | "ods" | "et" => Kind::Excel,
        "ppt" | "pptx" | "key" | "odp" | "dps" => Kind::Ppt,
        "mp4" | "mov" | "m4v" | "avi" | "mkv" | "webm" | "wmv" | "flv" | "3gp" | "mpg" | "mpeg" => Kind::Video,
        "mp3" | "m4a" | "wav" | "aac" | "flac" | "aiff" | "aif" | "caf" | "ogg" | "opus" | "wma" | "amr" => Kind::Audio,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "tif" | "tiff" | "svg" => Kind::Image,
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" => Kind::Zip,
        "txt" | "md" | "markdown" | "log" => Kind::Text,
        "rs" | "js" | "ts" | "tsx" | "jsx" | "py" | "go" | "java" | "c" | "cc" | "cpp" | "h" | "hpp" | "json" | "html" | "css" | "sh" | "swift"
        | "kt" | "rb" | "php" | "xml" | "yaml" | "yml" | "toml" | "sql" => Kind::Code,
        _ => Kind::Other,
    }
}

/// What 预览视图 can show: a first page / frame, or the audio player for
/// the formats AVFoundation plays.
fn preview_of(name: &str) -> Option<Kind> {
    let k = kind_of(name);
    let ext = ext_of(name);
    match k {
        Kind::Zip | Kind::Other => None,
        Kind::Audio if !matches!(ext.as_str(), "mp3" | "m4a" | "wav" | "aac" | "flac" | "aiff" | "aif" | "caf") => None,
        Kind::Video if !matches!(ext.as_str(), "mp4" | "mov" | "m4v") => None,
        k => Some(k),
    }
}

pub fn previewable(name: &str) -> bool {
    preview_of(name).is_some()
}

/// The type's colour: the content palette (Tailwind v4 500 shades),
/// grey for plain text and unknown files.
fn kind_color(k: Kind) -> u32 {
    match k {
        Kind::Pdf => craft::R400,
        Kind::Word | Kind::Code => 0x2b7fff,
        Kind::Excel => 0x00bc7d,
        Kind::Ppt => craft::O400,
        Kind::Video => 0x8e51ff,
        Kind::Audio => 0x00b8db,
        Kind::Image => 0x00bba7,
        Kind::Zip => 0xfe9a00,
        Kind::Text | Kind::Other => 0x9ea4aa,
    }
}

fn glyph(k: Kind) -> &'static str {
    match k {
        Kind::Pdf => "editor-icons/file-g-pdf.svg",
        Kind::Word => "editor-icons/file-g-word.svg",
        Kind::Excel => "editor-icons/file-g-excel.svg",
        Kind::Ppt => "editor-icons/file-g-ppt.svg",
        Kind::Video => "editor-icons/file-g-video.svg",
        Kind::Audio => "editor-icons/file-g-audio.svg",
        Kind::Image => "editor-icons/file-g-image.svg",
        Kind::Zip => "editor-icons/file-g-zip.svg",
        Kind::Code => "editor-icons/file-g-code.svg",
        Kind::Text | Kind::Other => "editor-icons/file-g-text.svg",
    }
}

/// The file type icon: a page in the type's colour, its folded corner and
/// a white glyph.
pub fn type_icon(k: Kind, s: f32) -> Div {
    let layer = |path: &'static str, color: Hsla| svg().path(path).absolute().top_0().left_0().size(px(s)).text_color(color);
    div()
        .relative()
        .flex_none()
        .size(px(s))
        .child(layer("editor-icons/file-page.svg", theme::c(kind_color(k))))
        .child(layer("editor-icons/file-fold.svg", theme::rgbaf(255, 255, 255, 0.45)))
        .child(layer(glyph(k), gpui::white()))
}

/// The same icon painted into `b` (the inline chip).
pub fn paint_type_icon(k: Kind, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    for (path, color) in [("editor-icons/file-page.svg", theme::c(kind_color(k))), ("editor-icons/file-fold.svg", theme::rgbaf(255, 255, 255, 0.45)), (glyph(k), gpui::white())] {
        let _ = window.paint_svg(b, path.into(), None, TransformationMatrix::unit(), color, cx);
    }
}

/// `512 B`, `1.50KB`, `12.30MB`.
pub fn format_size(n: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.;
    let mut i = 0;
    while v >= 1024. && i < UNITS.len() - 1 {
        v /= 1024.;
        i += 1;
    }
    format!("{v:.2}{}", UNITS[i])
}

fn clock(t: f64) -> String {
    let s = t.max(0.).round() as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// The file behind an attachment (cloud tokens have none).
pub fn local_path(f: &FileBlock) -> Option<PathBuf> {
    (f.src_kind != "token").then(|| image_path(&f.src)).flatten()
}

#[derive(Clone, PartialEq)]
enum Thumb {
    Pending,
    Ready(PathBuf),
    Failed,
}

pub(super) struct FileUi {
    thumbs: RefCell<HashMap<PathBuf, Thumb>>,
    queue: RefCell<Vec<PathBuf>>,
    sizes: RefCell<HashMap<PathBuf, Option<u64>>>,
    /// The first lines of text attachments, for their preview where there is no Quick Look (the web build).
    texts: RefCell<HashMap<PathBuf, Option<SharedString>>>,
    /// Box of every card / preview drawn this frame (window coordinates).
    pub(super) boxes: Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    /// Audio players by file, made when the player first shows.
    players: RefCell<HashMap<PathBuf, Option<Rc<player::Player>>>>,
    /// Progress bars of the audio players drawn this frame.
    bars: Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    muted: bool,
    ticking: bool,
    /// The attachment a click opened last, and when: the double click's second click opens it once.
    opened: std::cell::Cell<Option<(BlockId, web_time::Instant)>>,
}

impl FileUi {
    pub fn new() -> Self {
        FileUi {
            thumbs: RefCell::default(),
            queue: RefCell::default(),
            sizes: RefCell::default(),
            texts: RefCell::default(),
            boxes: Rc::default(),
            players: RefCell::default(),
            bars: Rc::default(),
            muted: false,
            ticking: false,
            opened: Default::default(),
        }
    }

    fn size(&self, p: &Path) -> Option<u64> {
        if let Some(s) = self.sizes.borrow().get(p) {
            return *s;
        }
        let s = fdl_core::vfs::metadata(p).ok().filter(|m| m.fs_is_file()).map(|m| m.len());
        self.sizes.borrow_mut().insert(p.to_path_buf(), s);
        s
    }

    /// The first lines of a text attachment (at most 16, from its first 4 KB), read once.
    fn text(&self, p: &Path) -> Option<SharedString> {
        if let Some(t) = self.texts.borrow().get(p) {
            return t.clone();
        }
        let t = fdl_core::vfs::read(p).ok().map(|b| {
            let head = String::from_utf8_lossy(&b[..b.len().min(4096)]).into_owned();
            SharedString::from(head.lines().take(16).collect::<Vec<_>>().join("\n"))
        });
        self.texts.borrow_mut().insert(p.to_path_buf(), t.clone());
        t
    }

    fn thumb(&self, p: &Path, k: Kind) -> Thumb {
        if k == Kind::Image {
            return Thumb::Ready(p.to_path_buf());
        }
        if let Some(t) = self.thumbs.borrow().get(p) {
            return t.clone();
        }
        let t = match first_png(&thumb_dir(p)) {
            Some(png) => Thumb::Ready(png),
            None => {
                self.queue.borrow_mut().push(p.to_path_buf());
                Thumb::Pending
            }
        };
        self.thumbs.borrow_mut().insert(p.to_path_buf(), t.clone());
        t
    }

    fn player(&self, p: &Path) -> Option<Rc<player::Player>> {
        if let Some(pl) = self.players.borrow().get(p) {
            return pl.clone();
        }
        let pl = player::Player::open(p).map(Rc::new);
        if let Some(pl) = &pl {
            pl.set_volume(if self.muted { 0. } else { 1. });
        }
        self.players.borrow_mut().insert(p.to_path_buf(), pl.clone());
        pl
    }

    fn any_playing(&self) -> bool {
        self.players.borrow().values().flatten().any(|p| p.playing())
    }
}

/// Where Quick Look's thumbnail of `p` goes (keyed by path, size and time).
fn thumb_dir(p: &Path) -> PathBuf {
    let mut h = rustc_hash::FxHasher::default();
    p.hash(&mut h);
    if let Ok(m) = fdl_core::vfs::metadata(p) {
        m.len().hash(&mut h);
        m.modified().ok().hash(&mut h);
    }
    Store::assets_dir().join("thumbs").join(format!("{:016x}", h.finish()))
}

fn first_png(dir: &Path) -> Option<PathBuf> {
    fdl_core::vfs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "png"))
}

/// Windows: the Shell's own thumbnail (a video's frame, a PDF's first page), as the Explorer shows it.
#[cfg(target_os = "windows")]
fn make_thumb(p: &Path) -> Option<PathBuf> {
    let dir = thumb_dir(p);
    let _ = fdl_core::vfs::create_dir_all(&dir);
    let out = dir.join("thumb.png");
    shell_thumb::save(p, &out, 1200).then_some(out)
}

#[cfg(not(target_os = "windows"))]
fn make_thumb(p: &Path) -> Option<PathBuf> {
    let dir = thumb_dir(p);
    let _ = fdl_core::vfs::create_dir_all(&dir);
    let _ = std::process::Command::new("qlmanage")
        .args(["-t", "-s", "1200", "-o"])
        .arg(&dir)
        .arg(p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    first_png(&dir)
}

/// The Shell's thumbnail of a file (`IShellItemImageFactory`, thumbnails only, never the type's
/// icon), written as a PNG.
#[cfg(target_os = "windows")]
mod shell_thumb {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HGDIOBJ, ReleaseDC};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY};
    use windows::core::PCWSTR;

    pub fn save(p: &Path, out: &Path, max: i32) -> bool {
        let Some((w, h, px)) = (unsafe { pixels(p, max) }) else { return false };
        image::save_buffer(out, &px, w, h, image::ExtendedColorType::Rgba8).is_ok()
    }

    unsafe fn pixels(p: &Path, max: i32) -> Option<(u32, u32, Vec<u8>)> {
        unsafe {
            // This thread's apartment (a background thread's first COM call); already set is fine.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wide: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
            let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
            let bmp = factory.GetImage(SIZE { cx: max, cy: max }, SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY).ok()?;
            let obj: HGDIOBJ = bmp.into();
            let mut info = BITMAP::default();
            let got = GetObjectW(obj, std::mem::size_of::<BITMAP>() as i32, Some(&mut info as *mut BITMAP as *mut _));
            let (w, h) = (info.bmWidth, info.bmHeight.abs());
            let mut px = vec![0u8; (w.max(0) as usize) * (h.max(0) as usize) * 4];
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let dc = GetDC(None);
            let lines = if got == 0 || w <= 0 || h <= 0 { 0 } else { GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS) };
            ReleaseDC(None, dc);
            let _ = DeleteObject(obj);
            if lines == 0 { return None }
            // BGRA, its alpha often left 0 for an opaque frame.
            let opaque = px.as_chunks::<4>().0.iter().all(|c| c[3] == 0);
            for c in px.as_chunks_mut::<4>().0 {
                c.swap(0, 2);
                if opaque { c[3] = 255 }
            }
            Some((w as u32, h as u32, px))
        }
    }
}

/// Opens the file in Quick Look (scripted runs only log it).
pub fn quick_look(p: &Path) {
    // The web build: the browser shows it in a tab of its own (PDFs in its viewer).
    #[cfg(target_family = "wasm")]
    if !crate::devtools::scripted() { return crate::web::show_file(p, None) }
    if crate::devtools::scripted() || cfg!(target_family = "wasm") {
        eprintln!("quicklook {}", p.display());
        return;
    }
    let mut cmd = std::process::Command::new("qlmanage");
    cmd.arg("-p").arg(p).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    std::thread::spawn(move || {
        let _ = cmd.status();
    });
}

/// A new attachment for `p`, copied into `assets/files/<uuid>/<name>`.
fn file_block_from_path(p: &Path) -> Option<Block> {
    let name = p.file_name()?.to_string_lossy().to_string();
    let size = fdl_core::vfs::metadata(p).ok().filter(|m| m.fs_is_file())?.len();
    let dir = Store::assets_dir().join("files").join(uuid::Uuid::new_v4().to_string());
    fdl_core::vfs::create_dir_all(&dir).ok()?;
    let dest = dir.join(&name);
    fdl_core::vfs::copy(p, &dest).ok()?;
    let view = match preview_of(&name) {
        Some(Kind::Audio) => FileView::Preview,
        Some(Kind::Video) => FileView::Preview,
        Some(Kind::Pdf | Kind::Word | Kind::Excel | Kind::Ppt) if size < DOC_PREVIEW_MAX => FileView::Preview,
        _ => FileView::Card,
    };
    let f = FileBlock { src_kind: "path".into(), src: dest.to_string_lossy().to_string(), name, view };
    Some(Block::new(BlockKind::File(f), RichText::default()))
}

/// What a video's play does, on its button: Quick Look on the Mac, the system's player elsewhere.
fn play_hint() -> &'static str {
    if cfg!(target_os = "macos") { crate::settings::tr("点击播放（快速查看）", "Click to play (Quick Look)") }
    else { crate::settings::tr("点击用系统播放器播放", "Click to play in your video player") }
}

/// Previews the attachment right away (the card's 预览, the video's play).
fn open_listener(p: Option<PathBuf>, cx: &mut Context<Editor>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        window.prevent_default();
        e.preview_file(p.as_deref(), cx);
    })
}

/// A floating toolbar's icon button.
/// A toolbar action (design::toolbar): a ghost `icon-sm` button.
fn tool_btn(id: impl Into<ElementId>) -> Button { Button::ghost(id).sized(ButtonSize::Sm) }

/// The audio player's buttons (in the page).
fn shell_btn(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ROW_RADIUS))
        .cursor_control()
        .hover(|s| s.bg(Theme::fill_hover_strong()))
}

impl R<'_> {
    pub(super) fn file(&self, b: &Block, f: &FileBlock, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let ed = self.ed;
        let id = b.id;
        let container = if env.width > 0. { env.width } else { ed.content_width() };
        let active = !self.ghost && ed.active_file(self.focused) == Some(id);
        let selected = active
            || self.selected.contains(&id)
            || !self.ghost && !ed.core.sel.is_collapsed() && !ed.core.in_block_mode() && ed.core.atomic_selected(id, &self.units);
        let hovered = !self.ghost && !selected && ed.handle_block() == Some(id);
        // `hovered` covers the pointer over the block and its open handle
        // menu; only the menu gets the accent-tinted ring (as code blocks do).
        let menu_on = hovered && matches!(&ed.menu, Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) if *block == id);
        let path = local_path(f);
        let size = path.as_ref().and_then(|p| ed.file.size(p));
        let kind = kind_of(&f.name);
        let preview = (f.view == FileView::Preview && size.is_some()).then(|| preview_of(&f.name)).flatten();
        // The card rim: a hairline, a step darker under the pointer, the
        // accent once selected.
        let border = if selected {
            Theme::primary()
        } else if menu_on {
            Theme::code_hover_ring()
        } else if hovered {
            theme::c(craft::N400)
        } else {
            Theme::button_border()
        };
        let ring = || div().absolute().top(px(-2.)).left(px(-2.)).right(px(-2.)).bottom(px(-2.)).border_1().border_color(Theme::code_hover_ring());
        let boxes = ed.file.boxes.clone();
        let recorder = (!self.ghost).then(|| {
            canvas(move |bounds, _, _| { boxes.borrow_mut().insert(id, bounds); }, |_, _, _, _| {})
                .absolute()
                .inset_0()
        });
        // A click on the selected attachment (any click when reading) opens it, and so does the
        // second click of a double click (the first selected it), unless the first one opened it.
        let open_on_click = {
            let p = path.clone();
            cx.listener(move |e: &mut Editor, ev: &MouseDownEvent, window, cx| {
                let again = ev.click_count == 2 && e.file.opened.get().is_some_and(|(b, t)| b == id && t.elapsed() < Duration::from_millis(800));
                if matches!(ev.click_count, 1 | 2) && !again && !ev.modifiers.shift && (e.read_only || e.active_file(e.focus.is_focused(window)) == Some(id)) {
                    cx.stop_propagation();
                    window.prevent_default();
                    e.file.opened.set(Some((id, web_time::Instant::now())));
                    e.open_file(p.as_deref(), cx);
                }
            })
        };
        let body: AnyElement = match (preview, &path) {
            (Some(Kind::Audio), Some(p)) => {
                let pl = ed.file.player(p);
                let (t, d) = pl.as_ref().map_or((0., 0.), |pl| (pl.time(), pl.duration()));
                let playing = pl.as_ref().is_some_and(|pl| pl.playing());
                let frac = if d > 0. { (t / d).clamp(0., 1.) as f32 } else { 0. };
                let bars = ed.file.bars.clone();
                let bar_rec = (!self.ghost).then(|| {
                    canvas(move |bounds, _, _| { bars.borrow_mut().insert(id, bounds); }, |_, _, _, _| {})
                        .absolute()
                        .inset_0()
                });
                let ok = pl.is_some();
                let title = div()
                    .min_h(px(30.))
                    .mb(px(2.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::text()).text_ellipsis().whitespace_nowrap().overflow_hidden().child(f.name.clone()))
                    .child(div().ml(px(8.)).flex_none().text_size(px(12.)).text_color(Theme::text_caption()).child(if ok { format!("{} / {}", clock(t), clock(d)) } else { crate::settings::text("无法播放").into() }));
                let icon_c = if ok { Theme::icon() } else { Theme::text_disabled() };
                let play = shell_btn((if playing { "file-pause" } else { "file-play" }, id.0))
                    .tip_above(if playing { crate::settings::text("暂停") } else { crate::settings::text("播放") }, None)
                    .child(icon(if playing { "pause-filled" } else { "play-filled" }, 18., icon_c))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            e.toggle_audio(id, cx);
                        }),
                    );
                let muted = ed.file.muted;
                let volume = shell_btn((if muted { "file-unmute" } else { "file-mute" }, id.0))
                    .tip_above(if muted { crate::settings::text("取消静音") } else { crate::settings::text("静音") }, None)
                    .child(icon(if muted { "volume-x" } else { "volume-2" }, 18., icon_c))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            e.toggle_mute(cx);
                        }),
                    );
                let progress = div()
                    .id(("file-progress", id.0))
                    .relative()
                    .flex_1()
                    .h(px(12.))
                    .flex()
                    .items_center()
                    .cursor_control()
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(Theme::line_border())
                            .child(div().absolute().left_0().top_0().bottom_0().w(relative(frac)).rounded(px(2.)).bg(Theme::primary())),
                    )
                    .children(bar_rec)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            e.seek_audio(id, ev.position.x, cx);
                        }),
                    );
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(title)
                    .child(
                        div()
                            .id(("file-audio", id.0))
                            .relative()
                            .px(px(18.))
                            .py(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            // The player bar: a quiet fill in the card rim.
                            .rounded(px(RADIUS))
                            .bg(Theme::bg_overlay())
                            .border_1()
                            .border_color(border)
                            .child(play)
                            .child(progress)
                            .child(volume)
                            .children(recorder),
                    )
                    .into_any_element()
            }
            (Some(k), Some(p)) => {
                let video = k == Kind::Video;
                let w = if video { container } else { container.min(PREVIEW_MAX_W) };
                let iw = (w - 2.).max(0.);
                // The web build has no Quick Look: a text attachment shows its first lines.
                let text = (cfg!(target_family = "wasm") && matches!(k, Kind::Text | Kind::Code)).then(|| ed.file.text(p)).flatten();
                let thumb = if text.is_some() { Thumb::Failed } else { ed.file.thumb(p, k) };
                let content: AnyElement = match &thumb {
                    _ if let Some(t) = text => div()
                        .w(px(iw))
                        .h(px(220.))
                        .overflow_hidden()
                        .px(px(16.))
                        .py(px(12.))
                        .bg(Theme::bg_body())
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(Theme::text())
                        .when(k == Kind::Code, |d| d.font_family(crate::theme::MONO_FONT))
                        .child(t)
                        .into_any_element(),
                    Thumb::Ready(t) => {
                        let (tw, th) = ed.img.dims(t).unwrap_or((16., 9.));
                        let full = iw * th / tw.max(1.);
                        let h = full.clamp(if video { 160. } else { 120. }, 600.);
                        let pic = picture(t, iw.max(full)).object_fit(if video { ObjectFit::Contain } else { ObjectFit::Fill }).id(("file-thumb", id.0));
                        let pic = if video { pic.size_full() } else { pic.absolute().top_0().left_0().w(px(iw)).h(px(full)) };
                        div()
                            .relative()
                            .w(px(iw))
                            .h(px(h))
                            .overflow_hidden()
                            .bg(if video { gpui::black() } else { Theme::bg_body() })
                            .child(pic)
                            .into_any_element()
                    }
                    // A video whose first frame isn't there (yet): the dark frame, the play button over it.
                    _ if video => div().w(px(iw)).h(px(220.)).bg(gpui::black()).into_any_element(),
                    t => div()
                        .w(px(iw))
                        .h(px(220.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(Theme::bg_overlay())
                        .child(if *t == Thumb::Pending {
                            super::image::spinning("file-thumb-loading", 32., theme::c(craft::N400), 2.)
                        } else {
                            type_icon(k, 64.).into_any_element()
                        })
                        .into_any_element(),
                };
                // A video always has its play button, cover or not, and says where it plays.
                let content: AnyElement = if video {
                    let l = open_listener(path.clone(), cx);
                    div()
                        .relative()
                        .child(content)
                        .child(
                            div().absolute().inset_0().flex().items_center().justify_center().child(
                                div()
                                    .id(("file-play-video", id.0))
                                    .size(px(56.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(theme::rgbaf(0, 0, 0, 0.5))
                                    .cursor_control()
                                    .hover(|s| s.bg(theme::rgbaf(0, 0, 0, 0.65)))
                                    .tip_above(play_hint(), None)
                                    .child(icon("play-filled", 24., gpui::white()))
                                    .on_mouse_down(MouseButton::Left, l),
                            ),
                        )
                        .into_any_element()
                } else {
                    content
                };
                let footer = div()
                    .h(px(42.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .bg(if video { Theme::bg_body() } else { Theme::bg_overlay() })
                    .border_t_1()
                    .border_color(Theme::line_divider())
                    .child(type_icon(kind, 20.))
                    .child(div().ml(px(8.)).flex_1().min_w_0().text_size(px(13.)).text_color(Theme::text()).text_ellipsis().whitespace_nowrap().overflow_hidden().child(f.name.clone()))
                    .when(video, |d| d.child(div().ml(px(12.)).flex_none().text_size(px(12.)).text_color(Theme::text_caption()).child(play_hint())));
                // A crisp card: hairline, radius 5, the button drop.
                div()
                    .id(("file-preview", id.0))
                    .relative()
                    .w(px(w))
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(border)
                    .shadow(crate::design::shadow::rest())
                    .cursor_control()
                    .when(menu_on, |d| d.child(ring().rounded(px(RADIUS + 2.))))
                    .child(div().rounded(px(RADIUS - 1.)).overflow_hidden().child(content).child(footer))
                    .children(recorder)
                    .on_mouse_down(MouseButton::Left, open_on_click)
                    .into_any_element()
            }
            _ => {
                let missing = size.is_none();
                let desc = match size {
                    Some(n) => format_size(n),
                    None => crate::settings::text("文件不存在").into(),
                };
                let av = matches!(kind, Kind::Video | Kind::Audio);
                let l = open_listener(path.clone(), cx);
                let btn = div()
                    .id(("file-open", id.0))
                    .size(px(34.))
                    .mx(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS))
                    .cursor_control()
                    .hover(|s| s.bg(Theme::fill_hover()))
                    .tip_above(if kind == Kind::Video { play_hint() } else if av { crate::settings::text("播放") } else { crate::settings::text("预览") }, None)
                    .child(icon(if av { "circle-play" } else { "eye-open" }, 20., if missing { Theme::text_disabled() } else { Theme::icon() }))
                    .on_mouse_down(MouseButton::Left, l);
                // The file card: white, hairline, crisp radius 5, the button drop.
                div()
                    .id(("file-card", id.0))
                    .relative()
                    .flex()
                    .w(px(400.))
                    .max_w_full()
                    .min_w(px(200.))
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(border)
                    .bg(crate::theme::raised(Theme::bg_body()))
                    .shadow(crate::design::shadow::rest())
                    .cursor_control()
                    .when(menu_on, |d| d.child(ring().rounded(px(RADIUS + 2.))))
                    .child(div().flex_none().size(px(48.)).mt(px(8.)).mb(px(8.)).ml(px(8.)).mr(px(12.)).child(type_icon(kind, 48.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(64.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .child(div().max_h(px(42.)).text_size(px(15.)).line_height(px(21.)).text_color(Theme::text()).line_clamp(2).overflow_hidden().child(f.name.clone()))
                            .child(
                                div()
                                    .h(px(17.))
                                    .text_size(px(12.))
                                    .line_height(px(17.))
                                    .text_color(if missing { Theme::danger() } else { Theme::text_caption() })
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(desc),
                            ),
                    )
                    .child(div().flex_none().pr(px(4.)).mt(px(8.)).h(px(48.)).flex().items_center().child(btn))
                    .children(recorder)
                    .on_mouse_down(MouseButton::Left, open_on_click)
                    .into_any_element()
            }
        };
        div()
            .w_full()
            .flex()
            .font_family(theme::DOC_UI_FONT)
            .map(|d| match b.align {
                Align::Left | Align::Justify => d.justify_start(),
                Align::Center => d.justify_center(),
                Align::Right => d.justify_end(),
            })
            .child(body)
            .into_any_element()
    }
}

impl Editor {
    /// The attachment showing as selected (toolbar, accent rim).
    pub(super) fn active_file(&self, focused: bool) -> Option<BlockId> {
        let h = self.core.sel.head.block;
        (focused
            && !self.core.in_block_mode()
            && self.core.cell_sel.is_none()
            && self.core.sel.is_collapsed()
            && matches!(self.core.kind_of(h), Some(BlockKind::File(_))))
        .then_some(h)
    }

    /// 打开: a file Quiet edits (`local_files::opens_here`) in a window of
    /// its own, where it is; any other as `preview_file`.
    pub(super) fn open_file(&mut self, p: Option<&Path>, cx: &mut Context<Self>) {
        match p.filter(|p| p.fs_is_file()) {
            Some(p) if crate::local_files::opens_here(p) => cx.emit(super::view::EditorEvent::OpenFile(p.to_path_buf())),
            _ => self.preview_file(p, cx),
        }
    }

    /// 预览 (the eye, 全屏, a video's play): Quick Look, whatever the file is.
    pub(super) fn preview_file(&mut self, p: Option<&Path>, cx: &mut Context<Self>) {
        // (a picture the web build hasn't read yet counts: it is read as it opens)
        match p.filter(|p| p.fs_is_file() || fdl_core::vfs::lazy(p)) {
            // Quick Look is the Mac's (`qlmanage`); elsewhere the system's own app for the file, or
            // the file shown in its folder when opening it would run a program
            Some(p) if cfg!(target_os = "macos") || crate::devtools::scripted() || cfg!(target_family = "wasm") => quick_look(p),
            Some(p) if crate::local_files::runs_program(p) => cx.reveal_path(p),
            Some(p) => cx.open_with_system(p),
            None => self.toast(crate::settings::tr("文件已移走或删除", "The file was moved or deleted"), cx),
        }
    }

    /// Attachments changed on disk (one was edited in its own window, the
    /// window came forward): sizes and previews are read again.
    pub(crate) fn files_changed(&mut self, cx: &mut Context<Self>) {
        self.file.sizes.borrow_mut().clear();
        self.file.texts.borrow_mut().clear();
        // One still being made stays queued; a preview is kept by the file's size and time (`thumb_dir`).
        self.file.thumbs.borrow_mut().retain(|_, t| *t == Thumb::Pending);
        self.img.generation += 1;
        cx.notify();
    }

    /// 下载: a copy where the save panel says (Downloads first).
    pub(super) fn download_file(&mut self, f: &FileBlock, cx: &mut Context<Self>) {
        let Some(src) = local_path(f).filter(|p| p.fs_is_file() || fdl_core::vfs::lazy(p)) else { return self.toast(crate::settings::tr("文件已移走或删除", "The file was moved or deleted"), cx) };
        // The web build: the browser saves it (to its downloads, or where it asks).
        #[cfg(target_family = "wasm")]
        if !crate::devtools::scripted() { return crate::web::show_file(&src, Some(&f.name)) }
        let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let rx = picked.is_none().then(|| cx.prompt_for_new_path(&dir, Some(&f.name)));
        let bg = cx.background_executor().clone();
        cx.spawn(async move |_, _| {
            let dest = match rx {
                Some(rx) => rx.await.ok().and_then(Result::ok).flatten(),
                None => picked,
            };
            let Some(dest) = dest else { return };
            bg.spawn(async move {
                let _ = fdl_core::vfs::copy(&src, &dest);
            })
            .await;
        })
        .detach();
    }

    // ---- audio

    fn audio_player(&self, id: BlockId) -> Option<Rc<player::Player>> {
        let Some(BlockKind::File(f)) = self.core.kind_of(id) else { return None };
        self.file.player(&local_path(f)?)
    }

    fn toggle_audio(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(pl) = self.audio_player(id) else { return self.toast(crate::settings::tr("播放音频失败", "Playing the audio failed"), cx) };
        if pl.playing() {
            pl.pause();
        } else {
            // One at a time.
            for other in self.file.players.borrow().values().flatten() {
                if other.playing() {
                    other.pause();
                }
            }
            pl.play();
            self.tick_audio(cx);
        }
        cx.notify();
    }

    fn seek_audio(&mut self, id: BlockId, x: Pixels, cx: &mut Context<Self>) {
        let Some(pl) = self.audio_player(id) else { return };
        let Some(b) = self.file.bars.borrow().get(&id).copied() else { return };
        let k = ((x - b.left()) / b.size.width.max(px(1.))).clamp(0., 1.) as f64;
        pl.seek(k * pl.duration());
        cx.notify();
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.file.muted = !self.file.muted;
        let v = if self.file.muted { 0. } else { 1. };
        for pl in self.file.players.borrow().values().flatten() {
            pl.set_volume(v);
        }
        cx.notify();
    }

    /// Redraws the time and progress while something plays.
    fn tick_audio(&mut self, cx: &mut Context<Self>) {
        if self.file.ticking {
            return;
        }
        self.file.ticking = true;
        cx.spawn(async |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let go = this
                    .update(cx, |e, cx| {
                        cx.notify();
                        let go = e.file.any_playing();
                        e.file.ticking = go;
                        go
                    })
                    .unwrap_or(false);
                if !go {
                    break;
                }
            }
        })
        .detach();
    }

    // ---- thumbnails

    /// Makes queued Quick Look thumbnails off the main thread.
    pub(super) fn start_thumbs(&mut self, cx: &mut Context<Self>) {
        let queued: Vec<PathBuf> = self.file.queue.borrow_mut().drain(..).collect();
        for p in queued {
            let q = p.clone();
            let task = cx.background_executor().spawn(async move { make_thumb(&q) });
            cx.spawn(async move |this, cx| {
                let t = task.await;
                let _ = this.update(cx, |e, cx| {
                    e.file.thumbs.borrow_mut().insert(p, t.map_or(Thumb::Failed, Thumb::Ready));
                    e.img.generation += 1;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    // ---- toolbar

    /// 全屏 · 下载 | 文本视图 · 卡片视图 · 预览视图 above the selected attachment.
    pub(super) fn file_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.active_file(self.focus.is_focused(window))?;
        if self.read_only || self.menu.is_some() || self.slash.is_some() || self.dragging || self.block_drag.is_some() {
            return None;
        }
        let rect = self.probed(Probe::File(id))?;
        let viewport = self.list.viewport_bounds();
        if !rect.intersects(&viewport) {
            return None;
        }
        let Some(BlockKind::File(f)) = self.core.kind_of(id) else { return None };
        let preview = preview_of(&f.name);
        let view = f.view;
        let path = local_path(f);
        let act = |f: fn(&mut Editor, BlockId, &mut Window, &mut Context<Editor>)| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                f(e, id, window, cx);
            })
        };
        let sep = ButtonGroupSeparator::new;
        let mut bar = Toolbar::new("file-toolbar").on_mouse_down(MouseButton::Left, |_, window, cx| {
            cx.stop_propagation();
            window.prevent_default();
        });
        let mut widths = vec![];
        if preview.is_some_and(|k| k != Kind::Audio) {
            let p = path.clone();
            bar = bar.child(
                tool_btn("ftb-full").editor_icon("maximize").tip_above(crate::settings::text("全屏"), None).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        e.preview_file(p.as_deref(), cx);
                    }),
                ),
            );
            widths.push(tw::BUTTON);
        }
        bar = bar
            .child(tool_btn("ftb-download").editor_icon("download").tip_above(crate::settings::text("下载"), None).on_mouse_down(
                MouseButton::Left,
                act(|e, id, _, cx| {
                    if let Some(BlockKind::File(f)) = e.core.kind_of(id).cloned() {
                        e.download_file(&f, cx);
                    }
                }),
            ))
            .child(sep())
            .child(tool_btn("ftb-text").editor_icon("view-text").tip_above(crate::settings::text("文本视图"), None).on_mouse_down(
                MouseButton::Left,
                act(|e, id, window, cx| {
                    e.core.file_to_inline(id);
                    e.changed(window, cx);
                }),
            ));
        widths.extend([tw::BUTTON, tw::SEPARATOR, tw::BUTTON]);
        let views: &[(&'static str, &'static str, &'static str, FileView)] = if preview.is_some() {
            &[("ftb-card", "view-card", "卡片视图", FileView::Card), ("ftb-preview", "view-preview", "预览视图", FileView::Preview)]
        } else {
            &[("ftb-card", "view-card", "卡片视图", FileView::Card)]
        };
        for &(key, ic, tip, v) in views {
            let on = view == v || preview.is_none();
            bar = bar.child(
                Toggle::new(key)
                    .editor_icon(ic)
                    .pressed(on)
                    .tip_above(tip, None)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            e.core.set_file_view(id, v);
                            e.changed_preserving_viewport(window, cx);
                        }),
                    ),
            );
            widths.push(tw::TOGGLE);
        }
        let (_, w) = toolbar_layout(&widths);
        let x = (f32::from(rect.center().x) - w / 2.).clamp(f32::from(viewport.left()) + 8., (f32::from(viewport.right()) - w - 8.).max(f32::from(viewport.left()) + 8.));
        let above = f32::from(rect.top()) - 8. - TOOLBAR_H;
        let y = if above >= f32::from(viewport.top()) { above } else { f32::from(rect.bottom()) + 8. };
        Some(at(self.rel(point(px(x), px(y))), Anchor::TopLeft, bar))
    }

    /// The hover card of an inline attachment: 下载 | 文本视图 · 卡片视图 ·
    /// 预览视图, centred 4px above it.
    pub(super) fn file_card(&self, p: Pos, f: &FileBlock, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.probed(Probe::Button(p))?;
        let preview = previewable(&f.name);
        // 下载 | 文本视图 卡片视图 (预览视图): the views are toggles, this one pressed
        let n = if preview { 3 } else { 2 };
        let (_, w) = toolbar_layout(&[&[tw::BUTTON, tw::SEPARATOR][..], &vec![tw::TOGGLE; n]].concat());
        let file = f.clone();
        let sep = ButtonGroupSeparator::new();
        let mut bar = Toolbar::new("file-card-pop")
            .child(tool_btn("fcard-download").editor_icon("download").tip_above(crate::settings::text("下载"), None).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    e.hide_button_card(cx);
                    e.download_file(&file, cx);
                }),
            ))
            .child(sep)
            .child(Toggle::new("fcard-text").editor_icon("view-text").pressed(true).tip_above(crate::settings::text("文本视图"), None));
        let views: &[(&'static str, &'static str, &'static str, FileView)] = if preview {
            &[("fcard-card", "view-card", "卡片视图", FileView::Card), ("fcard-preview", "view-preview", "预览视图", FileView::Preview)]
        } else {
            &[("fcard-card", "view-card", "卡片视图", FileView::Card)]
        };
        for &(key, ic, tip, v) in views {
            bar = bar.child(Toggle::new(key).editor_icon(ic).tip_above(tip, None).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    if e.core.inline_to_file(p, v).is_some() {
                        e.hide_button_card(cx);
                        window.focus(&e.focus, cx);
                        e.changed(window, cx);
                    }
                }),
            ));
        }
        let el = bar
            .on_hover(cx.listener(|e, h: &bool, _, cx| {
                e.btn.card_over = *h;
                e.sync_button_card(cx);
            }))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
            });
        Some(at(self.rel(point(r.center().x - px(w / 2.), r.top() - px(4.))), Anchor::BottomLeft, el))
    }

    // ---- inserting

    /// 视频或文件: the picked files become attachments at the caret.
    pub(super) fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = crate::devtools::take_pick();
        let rx = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(crate::settings::text("插入视频或文件").into()), extensions: None }));
        cx.spawn_in(window, async move |this, cx| {
            let paths = match rx {
                Some(rx) => rx.await.ok().and_then(Result::ok).flatten(),
                None => picked,
            };
            let Some(paths) = paths.filter(|p| !p.is_empty()) else { return };
            let _ = this.update_in(cx, |e, window, cx| e.import_files(paths, None, window, cx));
        })
        .detach();
    }

    /// Copies `paths` into the library off the main thread, then inserts
    /// them at `target` (or the caret).
    pub(super) fn import_files(&mut self, paths: Vec<PathBuf>, target: Option<(BlockId, DropPlace)>, window: &mut Window, cx: &mut Context<Self>) {
        // A Markdown file keeps no attachments (dropped images still come in as images).
        if self.markdown { return; }
        let task = cx.background_executor().spawn(async move { paths.iter().map(|p| file_block_from_path(p)).collect::<Vec<_>>() });
        cx.spawn_in(window, async move |this, cx| {
            let blocks = task.await;
            let _ = this.update_in(cx, |e, window, cx| {
                let failed = blocks.iter().any(Option::is_none);
                let blocks: Vec<Block> = blocks.into_iter().flatten().collect();
                if failed {
                    e.toast(crate::settings::text("文件读取失败"), cx);
                }
                let Some(last) = blocks.last().map(|b| b.id) else { return };
                e.core.clear_block_sel();
                e.core.cell_sel = None;
                match target.filter(|(t, _)| e.core.block(*t).is_some()) {
                    Some((t, place)) => {
                        e.core.insert_blocks_at(blocks, t, place);
                        e.core.sel = Selection::caret(Pos::new(last, 0));
                    }
                    None => {
                        if e.core.sel.head.block == TITLE
                            && let Some(first) = e.core.doc.blocks.first().map(|b| b.id)
                        {
                            e.core.insert_blocks_at(blocks, first, DropPlace::Before);
                        } else {
                            e.core.insert_blocks(blocks);
                        }
                        let p = e.core.ensure_paragraph_after(last);
                        e.core.sel = Selection::caret(Pos::new(p, 0));
                    }
                }
                window.focus(&e.focus, cx);
                e.changed(window, cx);
            });
        })
        .detach();
    }
}

/// `AVAudioPlayer` for the inline audio player.
#[cfg(target_os = "macos")]
mod player {
    use objc::runtime::{BOOL, Object, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use std::path::Path;

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    pub struct Player(*mut Object);

    impl Player {
        pub fn open(path: &Path) -> Option<Self> {
            let s = path.to_str()?;
            unsafe {
                let ns: *mut Object = msg_send![class!(NSString), alloc];
                let ns: *mut Object = msg_send![ns, initWithBytes: s.as_ptr() as *const std::ffi::c_void length: s.len() encoding: 4usize];
                if ns.is_null() {
                    return None;
                }
                let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns];
                let _: () = msg_send![ns, release];
                if url.is_null() {
                    return None;
                }
                let p: *mut Object = msg_send![class!(AVAudioPlayer), alloc];
                let p: *mut Object = msg_send![p, initWithContentsOfURL: url error: std::ptr::null_mut::<*mut Object>()];
                if p.is_null() {
                    return None;
                }
                let _: BOOL = msg_send![p, prepareToPlay];
                Some(Player(p))
            }
        }

        pub fn play(&self) {
            unsafe {
                let _: BOOL = msg_send![self.0, play];
            }
        }

        pub fn pause(&self) {
            unsafe {
                let _: () = msg_send![self.0, pause];
            }
        }

        pub fn playing(&self) -> bool {
            unsafe {
                let b: BOOL = msg_send![self.0, isPlaying];
                b == YES
            }
        }

        pub fn time(&self) -> f64 {
            unsafe { msg_send![self.0, currentTime] }
        }

        pub fn seek(&self, t: f64) {
            unsafe {
                let _: () = msg_send![self.0, setCurrentTime: t];
            }
        }

        pub fn duration(&self) -> f64 {
            unsafe { msg_send![self.0, duration] }
        }

        pub fn set_volume(&self, v: f32) {
            unsafe {
                let _: () = msg_send![self.0, setVolume: v];
            }
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            unsafe {
                let _: () = msg_send![self.0, stop];
                let _: () = msg_send![self.0, release];
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod player {
    use std::path::Path;

    pub struct Player;

    impl Player {
        pub fn open(_: &Path) -> Option<Self> {
            None
        }
        pub fn play(&self) {}
        pub fn pause(&self) {}
        pub fn playing(&self) -> bool {
            false
        }
        pub fn time(&self) -> f64 {
            0.
        }
        pub fn seek(&self, _: f64) {}
        pub fn duration(&self) -> f64 {
            0.
        }
        pub fn set_volume(&self, _: f32) {}
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, clock, format_size, kind_of, previewable};

    #[test]
    fn sizes_and_kinds() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.50KB");
        assert_eq!(format_size(5 << 20), "5.00MB");
        assert_eq!(kind_of("报告.DOCX"), Kind::Word);
        assert_eq!(kind_of("a.tar.gz"), Kind::Zip);
        assert!(previewable("录音.m4a"));
        assert!(!previewable("clip.ogg"));
        assert!(!previewable("archive.zip"));
        assert_eq!(clock(75.4), "01:15");
    }
}
