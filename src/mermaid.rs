//! Mermaid diagrams (#23). A code block whose language is Mermaid shows its
//! diagram unless switched to its code (`show_code`, saved as `view="code"`).
//! pele-rs (vendor/pele-rs: pure Rust, following Obsidian's Pele 1.13, no
//! dependencies) parses, lays out and writes the SVG on a background thread,
//! coloured from the Theme tokens and in the interface font; text is measured
//! by GPUI's SVG renderer, the resvg that then draws it (`img()`), so labels
//! fit their boxes. In a browser (no system fonts for resvg, none bundled for
//! CJK) the browser measures (canvas `measureText`) and draws it (the SVG as
//! an `<img>`) in the system's own fonts, CJK included, as with the rest of
//! the page's CJK text (gpui_web's canvas fallback). A diagram that runs across turns to run down when the
//! text column is too narrow for it. Nothing goes over the network; every
//! platform draws. Results are kept in memory by source, look and width.

use gpui::*;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;

/// The code block language (`lang::LANGS`) drawn as a diagram.
pub const LANG: &str = "Mermaid";
/// The renderer: part of the cache key, so an upgrade draws anew.
const VERSION: &str = "pele-rs 0.6.0 06674734";
/// Cached diagrams before the oldest half is dropped.
const MEMORY: usize = 256;
/// Label size in points (Pele's own default is 16; the old renderer drew 14).
const FONT_SIZE: f64 = 14.;
/// The text column's width is rounded down to this step before it reaches
/// the layout, so a window being resized doesn't draw at every pixel.
const WIDTH_STEP: f32 = 40.;

/// A drawn diagram: the SVG sized in pixels (`pixels`; GPUI rasterizes an
/// SVG `Image` once at that size, however small it shows) and its size in
/// points.
#[derive(Clone)]
pub struct Diagram {
    pub image: Arc<Image>,
    pub size: (f32, f32),
    /// The web: `image` as the browser drew it (`browser::raster`).
    #[cfg(target_family = "wasm")]
    pub raster: Option<Arc<RenderImage>>,
}

impl Diagram {
    /// What `img()` shows.
    pub fn source(&self) -> ImageSource {
        #[cfg(target_family = "wasm")]
        if let Some(r) = &self.raster { return ImageSource::Render(r.clone()); }
        ImageSource::Image(self.image.clone())
    }
}

/// What a block shows: the diagram, or while drawing / after an error, the
/// last diagram that block drew (if any).
#[derive(Clone)]
pub enum Look {
    Ready(Diagram),
    Pending(Option<Diagram>),
    Failed(String, Option<Diagram>),
}

/// How diagrams look now, made on the main thread (the Theme tokens follow
/// its light / dark state): Pele's colours written out as plain values
/// (resvg reads no CSS variables) and the fonts resvg finds.
#[derive(Clone, PartialEq, Debug)]
pub struct Style {
    pub palette: pele_rs::Palette,
    /// The series as pastels, for the fills Pele takes from Mermaid's theme
    /// variables (pie slices, mindmap and timeline sections).
    pub fills: [String; 8],
    pub font: String,
    pub mono: String,
}

impl Style {
    /// What the cache key takes from the look.
    fn config(&self) -> String {
        let p = &self.palette;
        let mut s = format!("{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}", p.bg, p.fg, p.muted, p.line, p.surface, p.surface_alt, p.border, p.accent, p.critical, self.font, self.mono, FONT_SIZE);
        for c in p.series.iter().chain(&self.fills) { s.push('|'); s.push_str(c); }
        s
    }
}

/// What one drawing asks for besides the source.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Frame {
    /// The text column's width in points, rounded down to `WIDTH_STEP`.
    pub width: f32,
    /// Today, 00:00 UTC, in ms since 1970 (a gantt chart's today marker):
    /// fixed for the day so the same note draws the same.
    pub today: f64,
}

impl Frame {
    pub fn new(width: f32) -> Frame {
        let ms = fdl_core::time::now_ms() as f64;
        Frame { width: (width / WIDTH_STEP).floor().max(1.) * WIDTH_STEP, today: (ms / 86_400_000.).floor() * 86_400_000. }
    }
}

/// The cache key of `source` drawn with `style` in `frame`.
pub fn key(source: &str, style: &Style, frame: Frame) -> u64 {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for part in [VERSION.as_bytes(), style.config().as_bytes(), &frame.width.to_bits().to_le_bytes(), &frame.today.to_bits().to_le_bytes(), source.as_bytes()] {
        h.update(part);
        h.update([0]);
    }
    u64::from_le_bytes(h.finalize()[..8].try_into().unwrap())
}

/// Pixels a diagram is rasterized at, at most (64 MB of RGBA).
const PIXELS: f64 = 4096. * 4096.;

/// Pixels per point for a `w` × `h` diagram in a column `width` wide: two
/// (sharp on Retina) at the size it shows, which is shrunk to the column,
/// and fewer for one so big it would pass `PIXELS`. A 1000-node flowchart
/// was rasterized at twice its own 52908 pt width: 2.5 GB.
fn pixel_scale((w, h): (f64, f64), width: f64) -> f64 {
    (2. * (width / w).min(1.)).min((PIXELS / (w * h)).sqrt())
}

/// Pele's root carries its size as `width` / `height` plus a responsive
/// `max-width:100%;height:auto` style; here it is sized at `scale` times
/// that and names its fonts as an attribute too (usvg resolves the root's
/// own `font-family` from it when the style's shorthand confuses it).
fn sized(svg: &str, (w, h): (f64, f64), scale: f64, font: &str) -> Option<String> {
    let start = svg.find("<svg")?;
    let end = start + svg[start..].find('>')?;
    let root = &svg[start..end];
    let attr = |name: &str| -> Option<(usize, usize)> {
        let i = root.find(&format!(" {name}=\""))?;
        let close = i + name.len() + 3 + root[i + name.len() + 3..].find('"')?;
        Some((i, close + 1))
    };
    let mut cut: Vec<(usize, usize)> = ["width", "height", "font-family"].iter().filter_map(|n| attr(n)).collect();
    cut.sort();
    let mut out = String::with_capacity(svg.len() + 80);
    out.push_str(&svg[..start]);
    let mut at = 0;
    for (a, b) in cut {
        out.push_str(&root[at..a]);
        at = b;
    }
    let root = &root[at..];
    out.push_str(root.strip_suffix('/').unwrap_or(root));
    out.push_str(&format!(" width=\"{}\" height=\"{}\" font-family=\"{}\"", scale * w, scale * h, font.replace('&', "&amp;").replace('"', "&quot;")));
    if root.ends_with('/') { out.push('/'); }
    out.push_str(&svg[end..]);
    Some(out)
}

/// `c` as an opaque `#rrggbb`, laid over `under` when translucent.
fn hex(c: Hsla, under: Hsla) -> String {
    let (c, u) = (Rgba::from(c), Rgba::from(under));
    let ch = |x: f32, y: f32| ((x * c.a + y * (1. - c.a)).clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", ch(c.r, u.r), ch(c.g, u.g), ch(c.b, u.b))
}

/// A font list resvg finds: the interface font (the platform's own sans is
/// a name only the system text stack knows) and a CJK sans for fallback.
/// The web: the system's sans whatever the system, then its CJK, as the
/// browser finds them (an SVG drawn as an image sees none of the page's fonts).
fn font() -> String {
    if cfg!(target_family = "wasm") { return WEB_FONT.into(); }
    let ui = crate::theme::ui_family();
    let own = if cfg!(target_os = "macos") { "\"Helvetica Neue\", \"PingFang SC\"" } else if cfg!(target_os = "windows") { "\"Segoe UI\", \"Microsoft YaHei\"" } else { "\"Noto Sans\", \"Noto Sans CJK SC\"" };
    if ui == crate::theme::SYSTEM_FONT || ui.starts_with('.') { format!("{own}, sans-serif") } else { format!("\"{}\", {own}, sans-serif", ui.replace('"', "")) }
}

fn mono() -> String {
    if cfg!(target_family = "wasm") { return WEB_MONO.into(); }
    let own = if cfg!(target_os = "macos") { "Menlo, \"PingFang SC\"" } else if cfg!(target_os = "windows") { "Consolas, \"Microsoft YaHei\"" } else { "\"Noto Sans Mono\", \"Noto Sans CJK SC\"" };
    format!("{own}, monospace")
}

const WEB_FONT: &str = "system-ui, -apple-system, BlinkMacSystemFont, \"Segoe UI\", \"PingFang SC\", \"Hiragino Sans\", \"Microsoft YaHei\", \"Noto Sans\", \"Noto Sans CJK SC\", sans-serif";
const WEB_MONO: &str = "ui-monospace, Menlo, Consolas, \"PingFang SC\", \"Microsoft YaHei\", \"Noto Sans Mono\", \"Noto Sans CJK SC\", monospace";

pub fn style() -> Style {
    use crate::theme::Theme;
    let page = Theme::code_bg();
    let x = |c: Hsla| hex(c, page);
    let accent = Theme::primary();
    let caption = x(Theme::text_caption());
    // Fills (pie slices, mindmap and timeline sections): the callout
    // borders, whose text Pele picks black or white for from the colour
    // itself. Gray's own
    // border all but vanishes on the page (#e0e0e0 on #fbfbfb, #313131 on
    // #1f1f1f), so a half caption gray stands in; the eighth is blue and
    // green mixed, as a ninth slice comes round to blue again.
    let hue = |h: &str| crate::theme::callout_border(h).unwrap_or(accent);
    let mix = |a: Hsla, b: Hsla| { let (a, b) = (Rgba::from(a), Rgba::from(b)); Hsla::from(Rgba { r: (a.r + b.r) / 2., g: (a.g + b.g) / 2., b: (a.b + b.b) / 2., a: 1. }) };
    let series = [hue("blue"), hue("green"), hue("orange"), hue("purple"), hue("red"), hue("yellow"), Theme::text_caption().opacity(0.5), mix(hue("blue"), hue("green"))];
    // Everything else in those pastels nearly vanishes: lines (git
    // branches, chart lines), quadrant points (#bedbff on #fbfbfb, #2d4563
    // on #1f1f1f); Pele's own series is a mid tone too. Each is mixed with
    // its swatch for that.
    let swatch = |h: &str| crate::theme::callout_border_swatch(h).unwrap_or(accent);
    let strong = |h: &str| mix(hue(h), swatch(h));
    let lines = [strong("blue"), strong("green"), strong("orange"), strong("purple"), strong("red"), strong("yellow"), Theme::text_caption(), mix(strong("blue"), strong("green"))].map(x);
    let fills = series.map(x);
    Style {
        palette: pele_rs::Palette {
            bg: x(page),
            fg: x(Theme::text()),
            muted: caption.clone(),
            line: caption,
            surface: x(accent.opacity(0.08)),
            surface_alt: x(Theme::bg_overlay()),
            border: x(accent.opacity(0.5)),
            accent: x(accent),
            critical: x(Theme::danger()),
            series: lines,
        },
        fills,
        font: font(),
        mono: mono(),
    }
}

enum Done {
    Ready(Diagram),
    Failed(String),
}

#[derive(Default)]
struct State {
    done: FxHashMap<u64, Done>,
    /// Insertion order of `done`, to drop the oldest.
    order: VecDeque<u64>,
    /// The last diagram each block drew, kept while a new one draws or fails.
    last: FxHashMap<u64, Diagram>,
    /// The key each block is drawing now: typing asks again per keystroke,
    /// a newer source only starts once the one in flight is back.
    drawing: FxHashMap<u64, u64>,
    waiters: FxHashMap<u64, Vec<futures::channel::oneshot::Sender<()>>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Changes whenever a drawing finishes: rows with diagrams measure again.
pub fn generation() -> u64 { GENERATION.load(std::sync::atomic::Ordering::Relaxed) }

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub fn wake_when_ready(block: u64, waiter: futures::channel::oneshot::Sender<()>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.drawing.contains_key(&block) {
            let waiters = s.waiters.entry(block).or_default();
            waiters.retain(|waiter| !waiter.is_canceled());
            waiters.push(waiter);
        }
    });
}

impl State {
    fn insert(&mut self, key: u64, d: Done) {
        if self.done.insert(key, d).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > MEMORY {
            for k in self.order.drain(..MEMORY / 2) {
                self.done.remove(&k);
            }
        }
    }
}

/// What block `block` (its id) shows for `source` in the current theme and
/// a text column `width` points wide; starts drawing it in the background
/// when nothing is known yet.
pub fn look(block: u64, source: &str, width: f32, draw_if_missing: bool, cx: &mut App) -> Look {
    let style = style();
    let frame = Frame::new(width);
    let key = key(source, &style, frame);
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let last = s.last.get(&block).cloned();
        match s.done.get(&key) {
            Some(Done::Ready(d)) => {
                let d = d.clone();
                s.last.insert(block, d.clone());
                return Err(Look::Ready(d));
            }
            Some(Done::Failed(m)) => return Err(Look::Failed(m.clone(), last)),
            None => {}
        }
        // One drawing per block at a time; the row asks again when it lands.
        if !draw_if_missing || s.drawing.contains_key(&block) {
            return Err(Look::Pending(last));
        }
        s.drawing.insert(block, key);
        Ok(last)
    });
    match start {
        Err(look) => look,
        Ok(last) => {
            let (source, renderer) = (source.to_string(), cx.svg_renderer());
            let task = cx.background_executor().spawn(async move { draw(&source, &style, frame, &renderer) });
            cx.spawn(async move |cx| {
                let done = match task.await {
                    #[cfg(target_family = "wasm")]
                    Ok(mut d) => {
                        // resvg's picture stays for when the browser can't draw it
                        d.raster = browser::raster(&d.image.bytes).await.map_err(|e| log::warn!("mermaid: {e}")).ok();
                        Done::Ready(d)
                    }
                    #[cfg(not(target_family = "wasm"))]
                    Ok(d) => Done::Ready(d),
                    Err(m) => Done::Failed(m),
                };
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.drawing.remove(&block);
                    if let Done::Ready(d) = &done {
                        s.last.insert(block, d.clone());
                    }
                    s.insert(key, done);
                    drop(s.waiters.remove(&block));
                });
                GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                cx.update(|cx| cx.refresh_windows());
            })
            .detach();
            Look::Pending(last)
        }
    }
}

/// Text measured per diagram, in bytes, before it gives up (a pasted novel).
const TEXT_BUDGET: usize = 1 << 20;

/// Pele's text measured by the resvg that draws it, in the same fonts.
struct Measurer {
    renderer: SvgRenderer,
    font: String,
    mono: String,
    spent: std::rc::Rc<std::cell::Cell<usize>>,
}

impl pele_rs::TextMeasurer for Measurer {
    fn width(&self, text: &str, size: f64, style: pele_rs::Style) -> f64 {
        use pele_rs::Style as S;
        let spent = self.spent.get() + 64 + text.len();
        self.spent.set(spent);
        if spent > TEXT_BUDGET || text.is_empty() { return 0.; }
        let font = SvgTextFont {
            family: if style.has(S::MONO) { &self.mono } else { &self.font },
            size: size as f32,
            weight: if style.has(S::BOLD) { "bold" } else { "normal" },
            style: if style.has(S::ITALIC) { "italic" } else { "normal" },
        };
        #[cfg(target_family = "wasm")]
        if let Some(w) = browser::width(text, &font) { return w; }
        self.renderer.measure_text_width(text, &font).map(f64::from).unwrap_or(0.)
    }
}

/// `source` as a diagram (any thread).
pub fn draw(source: &str, style: &Style, frame: Frame, renderer: &SvgRenderer) -> Result<Diagram, String> {
    let spent = std::rc::Rc::new(std::cell::Cell::new(0));
    let measurer = pele_rs::CachingMeasurer::new(Measurer { renderer: renderer.clone(), font: style.font.clone(), mono: style.mono.clone(), spent: spent.clone() }, 4096);
    let mut options = pele_rs::RenderOptions {
        font_family: Some(style.font.clone()),
        font_family_mono: Some(style.mono.clone()),
        font_size: Some(FONT_SIZE),
        max_width: Some(frame.width as f64),
        // Links would open nothing (the picture is an image); no images
        // are fetched either.
        links: false,
        images: false,
        now: Some(frame.today),
        palette: Some(style.palette.clone()),
        config: Some(series_config(&style.fills, &style.palette.series)),
        measurer: Some(Box::new(measurer)),
        ..Default::default()
    };
    // (a browser draws emoji sequences as one glyph)
    let source = if cfg!(target_family = "wasm") { source.into() } else { one_glyph_emoji(source) };
    let parsed = pele_rs::parse(&source, &pele_rs::ParseOptions { limits: options.limits, config: options.config.clone() });
    // A header alone would draw an empty frame (or fail on the end of text).
    if !matches!(&parsed, Err(e) if e.code == pele_rs::ErrorCode::Unsupported) && only_header(&source) { return Err(crate::settings::tr("图表还是空的", "The diagram is empty").into()); }
    let parsed = parsed.map_err(message)?;
    let mut r = parsed.render(&options).map_err(message)?;
    // Pele turns a flowchart, class diagram or git graph that runs across to
    // run down only below a 640 pt column; Quiet's column is wider than that,
    // so turn whenever across would shrink its text under 80 %.
    if r.width > 1.25 * frame.width as f64 && matches!(parsed.kind(), pele_rs::DiagramKind::Flowchart | pele_rs::DiagramKind::Class | pele_rs::DiagramKind::GitGraph) {
        options.direction_breakpoint = Some(f64::MAX);
        if let Ok(down) = parsed.render(&options) && down.width < r.width { r = down; }
    }
    if spent.get() > TEXT_BUDGET { return Err(crate::settings::tr("图表文字太多", "The diagram has too much text").into()); }
    let no_size = || crate::settings::tr("图表没有尺寸", "The diagram has no size").to_string();
    if !(r.width.is_finite() && r.height.is_finite() && r.width > 0. && r.height > 0.) { return Err(no_size()); }
    let svg = sized(&r.svg, (r.width, r.height), pixel_scale((r.width, r.height), frame.width as f64), &style.font).ok_or_else(no_size)?;
    Ok(Diagram {
        image: Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())),
        size: (r.width as f32, r.height as f32),
        #[cfg(target_family = "wasm")]
        raster: None,
    })
}

/// The browser's text stack, for a diagram's text in the system's fonts: the
/// page's own text gets CJK the same way (gpui_web's canvas fallback).
#[cfg(target_family = "wasm")]
mod browser {
    use gpui::{RenderImage, SvgTextFont};
    use std::sync::Arc;
    use wasm_bindgen::JsCast;
    use web_sys::{OffscreenCanvas, OffscreenCanvasRenderingContext2d};

    fn context(w: u32, h: u32) -> Option<OffscreenCanvasRenderingContext2d> {
        OffscreenCanvas::new(w, h).ok()?.get_context("2d").ok()??.dyn_into().ok()
    }

    thread_local! {
        static MEASURE: Option<OffscreenCanvasRenderingContext2d> = context(1, 1);
    }

    /// `text`'s advance as the browser lays it out (the SVG image draws it alike).
    pub fn width(text: &str, f: &SvgTextFont<'_>) -> Option<f64> {
        MEASURE.with(|c| {
            let c = c.as_ref()?;
            c.set_font(&format!("{} {} {}px {}", f.style, f.weight, f.size, f.family));
            c.measure_text(text).ok().map(|m| m.width())
        })
    }

    /// The SVG drawn by the browser at its own pixel size, as GPUI's BGRA.
    pub async fn raster(svg: &[u8]) -> Result<Arc<RenderImage>, String> {
        let e = |e: wasm_bindgen::JsValue| format!("{e:?}");
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(svg));
        let opts = web_sys::BlobPropertyBag::new();
        opts.set_type("image/svg+xml");
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts).map_err(e)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(e)?;
        let img = web_sys::HtmlImageElement::new().map_err(e)?;
        img.set_src(&url);
        let decoded = wasm_bindgen_futures::JsFuture::from(img.decode()).await;
        let _ = web_sys::Url::revoke_object_url(&url);
        decoded.map_err(e)?;
        let (w, h) = (img.natural_width(), img.natural_height());
        if w == 0 || h == 0 { return Err("no size".into()); }
        let c = context(w, h).ok_or("no canvas")?;
        c.draw_image_with_html_image_element(&img, 0., 0.).map_err(e)?;
        let mut px = c.get_image_data(0., 0., w as f64, h as f64).map_err(e)?.data().0;
        for p in px.as_chunks_mut::<4>().0 { p.swap(0, 2); }
        let buf = image::RgbaImage::from_raw(w, h, px).ok_or("bad size")?;
        Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
    }
}

/// Nothing but the diagram's type line (`flowchart TD`, `pie showData`),
/// past front matter, directives and comments.
fn only_header(source: &str) -> bool {
    let mut lines = source.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("%%")).peekable();
    if lines.peek() == Some(&"---") {
        lines.next();
        for l in lines.by_ref() { if l == "---" { break; } }
    }
    let rest: Vec<&str> = lines.collect();
    rest.len() <= 1 && rest.first().is_none_or(|l| !l.contains(';') && l.split_whitespace().count() <= 2)
}

/// Emoji sequences that a colour emoji font draws as one glyph, taken
/// apart: resvg's font fallback gives up on the rest of a line when the
/// fallback font makes fewer glyphs than the code points it replaces, so
/// `🖥️ 服务器` drew as five boxes. Variation selectors, skin tones, keycaps
/// and tags go, a ZWJ family shows its people side by side and a flag its
/// two letters (🇨🇳 → CN). Nothing else changes.
fn one_glyph_emoji(source: &str) -> std::borrow::Cow<'_, str> {
    let joined = |c: char| matches!(c, '\u{FE0E}' | '\u{FE0F}' | '\u{200D}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}' | '\u{1F1E6}'..='\u{1F1FF}');
    if !source.chars().any(joined) { return source.into(); }
    let mut out = String::with_capacity(source.len());
    let mut prev = ' ';
    for c in source.chars() {
        match c {
            '\u{1F1E6}'..='\u{1F1FF}' => out.push((b'A' + (c as u32 - 0x1F1E6) as u8) as char),
            // A ZWJ only between pictographs: Indic scripts use it in words.
            '\u{200D}' if !pictograph(prev) => out.push(c),
            '\u{20E3}' if !matches!(prev, '0'..='9' | '#' | '*') => out.push(c),
            c if joined(c) => {}
            c => out.push(c),
        }
        if !matches!(c, '\u{FE0E}' | '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}') { prev = c; }
    }
    out.into()
}

/// Pictographs as emoji sequences build on them (roughly Extended_Pictographic).
fn pictograph(c: char) -> bool { matches!(c, '\u{2190}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}' | '\u{00A9}' | '\u{00AE}' | '\u{203C}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{3030}' | '\u{303D}' | '\u{3297}' | '\u{3299}') }

/// The series colours once more as Mermaid's theme variables: only for
/// colours named there does Pele pick black or white text from the colour
/// (pie slices, timeline sections, git branch labels); git graphs and xy
/// charts take the mid tones.
fn series_config(series: &[String; 8], lines: &[String; 8]) -> String {
    let mut vars = serde_json::Map::new();
    for (i, (c, l)) in series.iter().zip(lines).enumerate() {
        vars.insert(format!("pie{}", i + 1), c.as_str().into());
        vars.insert(format!("git{i}"), l.as_str().into());
        vars.insert(format!("cScale{i}"), c.as_str().into());
    }
    vars.insert("xyChart".into(), serde_json::json!({ "plotColorPalette": lines.join(",") }));
    serde_json::json!({ "themeVariables": vars }).to_string()
}

/// A Pele error as the block shows it: where (line:column), what, and the line with a
/// caret under the spot.
fn message(e: pele_rs::Error) -> String {
    // The first line is all an unknown type has to point at.
    let what = match e.code {
        pele_rs::ErrorCode::Unsupported if e.kind.is_some() => return crate::settings::tr("暂不支持这种图表", "This kind of diagram isn't supported yet").to_string(),
        pele_rs::ErrorCode::Unsupported => return crate::settings::tr("不是 Mermaid 图表", "Not a Mermaid diagram").to_string(),
        pele_rs::ErrorCode::Syntax => plain_syntax(&e),
        _ => e.message.clone(),
    };
    let mut m = if e.line > 0 { format!("{}:{}: {what}", e.line, e.column) } else { what };
    if !e.snippet.is_empty() {
        m.push('\n');
        m.push_str(&e.snippet);
    }
    m
}

/// A parser's token talk (`Expecting 'end', got '$end'`, `… got 'SQS'`) in
/// plain words: what is missing at the end, or the text it stopped at.
/// Anything else stays as Pele put it.
fn plain_syntax(e: &pele_rs::Error) -> String {
    let m = e.message.as_str();
    let (wanted, got) = if let Some((w, g)) = m.strip_prefix("Expecting ").and_then(|r| r.rsplit_once(", got ")) {
        (w, g.trim_matches('\''))
    } else if let Some((w, g)) = m.strip_prefix("Expecting token of type ").and_then(|r| r.split_once(" but found ")) {
        (w, g.trim_matches('`').trim())
    } else if m.contains("Unrecognized text") {
        ("", "")
    } else {
        return e.message.clone();
    };
    let at: String = e.snippet.lines().next().unwrap_or("").chars().skip(e.column.saturating_sub(1) as usize).skip_while(|c| c.is_whitespace()).enumerate().take_while(|&(i, c)| !c.is_whitespace() && (i == 0 || !matches!(c, ',' | ';' | ':' | '[' | ']' | '(' | ')' | '{' | '}' | '"'))).map(|(_, c)| c).take(16).collect();
    let ended = matches!(got, "EOF" | "$end" | "EOF_IN_STRUCT" | "NEWLINE" | "NL" | "SPACELINE") || (got.is_empty() && !wanted.is_empty()) || at.is_empty();
    use crate::settings::tr;
    if ended && wanted.contains("'STRUCT_STOP'") { tr("缺少 }", "Missing }").into() }
    else if ended && wanted.contains("'end'") { tr("缺少 end", "Missing end").into() }
    else if ended { tr("这一行没写完", "This line is unfinished").into() }
    else { crate::localized_format!("看不懂「{}」", "Unexpected “{}”", at) }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in gpui's own `test` attribute.
    use super::{Frame, key, pixel_scale, sized};

    fn renderer() -> gpui::SvgRenderer { gpui::SvgRenderer::new(std::sync::Arc::new(crate::assets::Assets)) }
    fn frame() -> Frame { Frame { width: 680., today: 1_780_000_000_000. } }

    #[test]
    fn keys_follow_source_look_and_frame() {
        let (light, dark) = (crate::theme::with_dark(false, super::style), crate::theme::with_dark(true, super::style));
        let src = "flowchart LR\n  A --> B";
        let f = frame();
        assert_eq!(key(src, &light, f), key(src, &light, f));
        assert_ne!(key(src, &light, f), key(src, &dark, f), "light and dark draw differently");
        assert_ne!(key(src, &light, f), key("flowchart LR\n  A --> C", &light, f));
        assert_ne!(key(src, &light, f), key(src, &light, Frame { width: 400., ..f }), "a narrower column may lay out anew");
        assert_ne!(key(src, &light, f), key(src, &light, Frame { today: f.today + 86_400_000., ..f }), "gantt's today moves");
        // Widths within one step share a drawing; days share theirs.
        assert_eq!(Frame::new(681.).width, Frame::new(719.).width);
        assert_eq!(Frame::new(681.).width, 680.);
        assert_eq!(Frame::new(3.).width, 40.);
        assert_eq!(Frame::new(500.).today % 86_400_000., 0.);
    }

    #[test]
    fn roots_are_sized_in_pixels() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" class="pele" viewBox="0 0 180.5 87" width="180.5" height="87" style="max-width:100%"><g/></svg>"#;
        let d = sized(svg, (180.5, 87.), 2., "\"Helvetica Neue\", sans-serif").unwrap();
        assert_eq!(d, r#"<svg xmlns="http://www.w3.org/2000/svg" class="pele" viewBox="0 0 180.5 87" style="max-width:100%" width="361" height="174" font-family="&quot;Helvetica Neue&quot;, sans-serif"><g/></svg>"#);
        assert_eq!(sized("not svg", (1., 1.), 2., "x"), None);
        // Twice the size it shows: shrunk to the column, and within PIXELS.
        assert_eq!(pixel_scale((400., 300.), 680.), 2.);
        assert_eq!(pixel_scale((1360., 300.), 680.), 1.);
        let s = pixel_scale((568., 43924.), 680.);
        assert!(s < 1. && (568. * s) * (43924. * s) <= super::PIXELS + 1., "{s}");
    }

    /// One of each supported type: parsed, laid out, drawable by resvg, in both looks.
    #[test]
    fn every_type_draws() {
        let r = renderer();
        for (name, src) in SAMPLES {
            for dark in [false, true] {
                let style = crate::theme::with_dark(dark, super::style);
                let d = super::draw(src, &style, frame(), &r).unwrap_or_else(|e| panic!("{name}: {e}"));
                let svg = std::str::from_utf8(&d.image.bytes).unwrap();
                assert!(!svg.contains("var("), "{name}: resvg reads no CSS variables");
                assert!(!svg.contains("<foreignObject"), "{name}: resvg can't draw HTML labels");
                assert!(svg.contains(&style.palette.fg) || svg.contains(&style.palette.line), "{name}: Theme colours");
                assert!(d.size.0 > 20. && d.size.1 > 20., "{name}: {:?}", d.size);
                r.parse_svg(svg.as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}"));
            }
        }
    }

    /// Every sample cut at each line and with a line dropped: an error or a
    /// drawing, never a panic (the app aborts on one).
    #[test]
    fn broken_sources_never_panic() {
        let r = renderer();
        let style = super::style();
        let noise = ["-->", "[", "{{", "%%{init: {}}%%", "\u{2028}", ":::", "\"", "((", "|x|", "end"];
        for (_, src) in SAMPLES {
            let lines: Vec<&str> = src.lines().collect();
            for n in 0..=lines.len() {
                let _ = super::draw(&lines[..n].join("\n"), &style, frame(), &r);
                let mut skip = lines.clone();
                if n < skip.len() { skip.remove(n); }
                let _ = super::draw(&skip.join("\n"), &style, frame(), &r);
                for z in noise {
                    let mut l = lines.clone();
                    l.insert(n.min(l.len()), z);
                    let _ = super::draw(&l.join("\n"), &style, frame(), &r);
                }
            }
        }
    }

    /// Colours come from the Theme tokens, so light and dark differ.
    #[test]
    fn styles_follow_the_theme() {
        let (light, dark) = (crate::theme::with_dark(false, super::style), crate::theme::with_dark(true, super::style));
        assert_ne!(light, dark);
        assert_ne!(light.palette.bg, dark.palette.bg);
        let r = renderer();
        let src = SAMPLES[0].1;
        let (a, b) = (super::draw(src, &light, frame(), &r).unwrap(), super::draw(src, &dark, frame(), &r).unwrap());
        assert_ne!(a.image.bytes, b.image.bytes);
        let svg = std::str::from_utf8(&b.image.bytes).unwrap();
        assert!(svg.contains(&dark.palette.fg), "dark text colour is written out");
    }

    /// A flowchart running across turns to run down in a narrow column.
    #[test]
    fn narrow_columns_turn_wide_flowcharts() {
        let r = renderer();
        let style = super::style();
        let src = "flowchart LR\n  A[One step] --> B[Another step] --> C[A third step] --> D[And the last step]";
        let wide = super::draw(src, &style, Frame { width: 1200., ..frame() }, &r).unwrap();
        let narrow = super::draw(src, &style, Frame { width: 320., ..frame() }, &r).unwrap();
        assert!(wide.size.0 > wide.size.1, "{:?}", wide.size);
        assert!(narrow.size.1 > narrow.size.0, "{:?}", narrow.size);
        // Quiet's usual column is over Pele's 640 pt breakpoint: a chain far
        // too wide for it turns too, one a little too wide only shrinks.
        let long = "flowchart LR\n  a[rect] --> b(round) --> c([stadium]) --> d[[subroutine]] --> e[(database)] --> f((circle)) --> g>asymmetric] --> h{rhombus} --> i{{hexagon}} --> j[/parallelogram/]";
        let d = super::draw(long, &style, Frame { width: 680., ..frame() }, &r).unwrap();
        assert!(d.size.1 > d.size.0, "{:?}", d.size);
        let d = super::draw("flowchart LR\n  A[One step] --> B[Another step] --> C[A third step] --> D[And the last step]", &style, Frame { width: 680., ..frame() }, &r).unwrap();
        assert!(d.size.0 > d.size.1, "{:?}", d.size);
    }

    #[test]
    fn emoji_sequences_come_apart() {
        use super::one_glyph_emoji as o;
        assert!(matches!(o("flowchart LR\n  A[服务器] --> B"), std::borrow::Cow::Borrowed(_)));
        assert_eq!(o("🖥️ 服务器 ❤️"), "🖥 服务器 ❤");
        assert_eq!(o("👨‍👩‍👧 家庭 👍🏽 1️⃣ #️⃣"), "👨👩👧 家庭 👍 1 #");
        assert_eq!(o("🇨🇳 中国 🏴󠁧󠁢󠁳󠁣󠁴󠁿"), "CN 中国 🏴");
        // A ZWJ in a Devanagari word and a lone combining keycap stay.
        assert_eq!(o("क्‍ष a⃣"), "क्‍ष a⃣");
    }

    #[test]
    fn syntax_errors_say_where() {
        let r = renderer();
        let style = super::style();
        let e = super::draw("flowchart TD\n  A --> B[[[ oops\n", &style, frame(), &r).err().unwrap();
        assert!(e.starts_with("2:"), "{e}");
        assert!(e.contains('^'), "{e}");
        assert_eq!(super::draw("hello there", &style, frame(), &r).err().unwrap(), "Not a Mermaid diagram");
        assert_eq!(super::draw("sankey-beta\n  A,B,10", &style, frame(), &r).err().unwrap(), "This kind of diagram isn't supported yet");
        assert!(super::draw("sequenceDiagram\n  A->>", &style, frame(), &r).is_err());
        // Token names become plain words.
        let first = |s: &str| super::draw(s, &style, frame(), &r).err().unwrap().lines().next().unwrap().to_string();
        assert_eq!(first("flowchart TD\n  A --> B[[[ oops\n"), "2:12: Unexpected “[”");
        assert_eq!(first("flowchart LR\n  subgraph one\n    A --> B"), "3:12: Missing end");
        assert_eq!(first("stateDiagram-v2\n  state A {\n    [*] --> B"), "3:14: Missing }");
        assert_eq!(first("sequenceDiagram\n  A->>"), "2:7: This line is unfinished");
        assert_eq!(first("pie\n  \"A\" :"), "2:8: This line is unfinished");
        assert_eq!(first("flowchart SIDEWAYS\n  A --> B"), "1:10: Unexpected “SIDEWAYS”");
        // Readable messages stay; a header alone is empty, not an error in the grammar.
        assert!(first("gitGraph\n  commit\n  checkout nowhere").contains("not yet created"), "kept");
        for s in ["flowchart TD", "classDiagram\n", "%% note\nsequenceDiagram", "---\ntitle: x\n---\nmindmap", "xychart-beta"] {
            assert_eq!(super::draw(s, &style, frame(), &r).err().unwrap(), "The diagram is empty", "{s}");
        }
        assert!(super::draw("graph TD;A-->B", &style, frame(), &r).is_ok());
        assert!(super::draw("pie title Only a title", &style, frame(), &r).is_ok());
    }

    /// `FDL_MERMAID_DUMP=<dir> cargo test --release mermaid::tests::dump -- --ignored`:
    /// every sample and fixture in both looks as PNG, drawn by resvg at 2× as
    /// `img()` does (a fixture that fails leaves its message as .txt).
    #[test]
    #[ignore]
    fn dump() {
        let Some(dir) = std::env::var_os("FDL_MERMAID_DUMP") else { return };
        let dir = std::path::PathBuf::from(dir);
        let r = renderer();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mermaid");
        let mut cases: Vec<(String, String)> = SAMPLES.iter().chain([("flow20", FLOW20)].iter()).enumerate().map(|(i, (n, s))| (format!("{i:02}-{n}"), s.to_string())).collect();
        for k in std::fs::read_dir(&fixtures).unwrap().map(|k| k.unwrap().path()).filter(|k| k.is_dir()) {
            for f in std::fs::read_dir(k).unwrap() {
                let p = f.unwrap().path();
                cases.push((format!("{}__{}", p.parent().unwrap().file_name().unwrap().to_string_lossy(), p.file_stem().unwrap().to_string_lossy()), std::fs::read_to_string(&p).unwrap()));
            }
        }
        for dark in [false, true] {
            let style = crate::theme::with_dark(dark, super::style);
            let look = if dark { "dark" } else { "light" };
            for (name, src) in &cases {
                let d = match super::draw(src, &style, frame(), &r) {
                    Ok(d) => d,
                    Err(e) => { std::fs::write(dir.join(format!("{look}-{name}.txt")), e).unwrap(); continue; }
                };
                // GPUI's own renderer, with the app's font fallback (CJK, emoji).
                let (w, h) = ((2. * d.size.0).ceil() as u32, (2. * d.size.1).ceil() as u32);
                let pic = r.render_parsed(&r.parse_svg(&d.image.bytes).unwrap(), gpui::SvgSize::ExactSize(gpui::size(gpui::DevicePixels(w as i32), gpui::DevicePixels(h as i32)))).unwrap();
                let (px, sz) = (pic.as_bytes(0).unwrap(), pic.size(0));
                let (pw, ph) = (sz.width.0 as u32, sz.height.0 as u32);
                let bg = gpui::Rgba::from(crate::theme::with_dark(dark, crate::theme::Theme::code_bg));
                let bg = [bg.r, bg.g, bg.b].map(|c| c * 255.);
                let mut out = image::RgbImage::from_pixel(pw + 48, ph + 48, image::Rgb(bg.map(|c| c as u8)));
                for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
                    // Straight-alpha BGRA over the page colour.
                    let a = p[3] as f32 / 255.;
                    let mix = |c: u8, b: f32| (c as f32 * a + b * (1. - a)).round().min(255.) as u8;
                    out.put_pixel(24 + i as u32 % pw, 24 + i as u32 / pw, image::Rgb([mix(p[2], bg[0]), mix(p[1], bg[1]), mix(p[0], bg[2])]));
                }
                out.save(dir.join(format!("{look}-{name}.png"))).unwrap();
                std::fs::write(dir.join(format!("{look}-{name}.svg")), &d.image.bytes).unwrap();
            }
        }
    }

    /// tests/fixtures/mermaid/<type>/*.mmd, 15–30 per type: those named
    /// `error-*` (mermaid.js 12.2 rejects them) must fail with a message,
    /// the rest draw in both looks; none may panic or take over 5 s.
    /// `FDL_MERMAID_REPORT=<file>` writes one row per case and look.
    #[test]
    fn fixtures_conform() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mermaid");
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|k| k.unwrap().path()).filter(|k| k.is_dir()).flat_map(|k| std::fs::read_dir(k).unwrap()).map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "mmd")).collect();
        files.sort();
        assert!(files.len() > 13 * 15, "{}", files.len());
        let mut bad = Vec::new();
        let mut rows = String::from("case\tlook\tresult\tms\twidth\theight\tnote\n");
        for dark in [false, true] {
            let style = crate::theme::with_dark(dark, super::style);
            for f in &files {
                let name = format!("{}/{}", f.parent().unwrap().file_name().unwrap().to_string_lossy(), f.file_stem().unwrap().to_string_lossy());
                let src = std::fs::read_to_string(f).unwrap();
                let (r, ms) = draw_guarded(&src, &style, frame());
                let look = if dark { "dark" } else { "light" };
                let (result, note) = match &r {
                    Err(e) if e.starts_with("PANIC") || e.starts_with("TIMEOUT") => (e.split(':').next().unwrap(), e.clone()),
                    Err(e) => ("error", e.lines().next().unwrap_or("").to_string()),
                    Ok(d) => ("ok", check_svg(&d.image.bytes).err().unwrap_or_default()),
                };
                rows.push_str(&format!("{name}\t{look}\t{result}\t{ms}\t{}\t{}\t{}\n", r.as_ref().map_or(0., |d| d.size.0), r.as_ref().map_or(0., |d| d.size.1), note.replace(['\t', '\n'], " ")));
                // An empty diagram may draw nothing or say why it can't.
                let (want_error, either) = (name.contains("-error-"), name.ends_with("-empty-body"));
                let fine = match &r {
                    Ok(_) => (either || !want_error) && note.is_empty(),
                    Err(e) => (either || want_error) && !e.starts_with("PANIC") && !e.starts_with("TIMEOUT") && !e.trim().is_empty(),
                };
                if !fine || ms > 5000 { bad.push(format!("{name} ({look}): {result} {ms} ms {note}")); }
            }
        }
        if let Some(p) = std::env::var_os("FDL_MERMAID_REPORT") { std::fs::write(p, rows).unwrap(); }
        assert!(bad.is_empty(), "{} of {} cases:\n{}", bad.len(), files.len() * 2, bad.join("\n"));
    }

    /// `draw` on its own thread: a panic or a hang becomes an `Err`.
    fn draw_guarded(src: &str, style: &super::Style, frame: Frame) -> (Result<super::Diagram, String>, u128) {
        let (src, style, r) = (src.to_string(), style.clone(), renderer());
        let (tx, rx) = std::sync::mpsc::channel();
        let t = web_time::Instant::now();
        std::thread::spawn(move || {
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::draw(&src, &style, frame, &r)));
            let _ = tx.send(out.unwrap_or_else(|p| Err(format!("PANIC: {}", p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()))));
        });
        let r = rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap_or_else(|_| Err("TIMEOUT: over 20 s".into()));
        (r, t.elapsed().as_millis())
    }

    /// What a drawable SVG must be: no CSS variables or HTML for resvg to
    /// miss, and parsed by resvg.
    fn check_svg(svg: &[u8]) -> Result<(), String> {
        let text = std::str::from_utf8(svg).map_err(|e| e.to_string())?;
        if text.contains("var(") { return Err("var() in SVG".into()); }
        if text.contains("<foreignObject") { return Err("foreignObject in SVG".into()); }
        renderer().parse_svg(svg).map_err(|e| format!("resvg: {e}"))?;
        Ok(())
    }

    /// A diagram of type `kind` with about `n` parts (nodes, messages, tasks…).
    fn big(kind: &str, n: usize) -> String {
        let mut s = String::new();
        let mut line = |l: String| { s.push_str("  "); s.push_str(&l); s.push('\n'); };
        let head = match kind {
            "flowchart" => { for i in 1..n { line(format!("N{i}[Step {i}] --> N{}", i / 2)); if i % 5 == 0 { line(format!("N{i} --> N{}", i - 3)); } } "flowchart TD" }
            "sequence" => { for i in 0..n { line(format!("P{}->>P{}: message {i}", i % 10, (i * 3 + 1) % 10)); } "sequenceDiagram" }
            "class" => { for i in 1..n { line(format!("C{} <|-- C{i}", i / 3)); } "classDiagram" }
            "state" => { line("[*] --> S0".into()); for i in 1..n { line(format!("S{} --> S{i} : go {i}", i / 2)); } "stateDiagram-v2" }
            "er" => { for i in 1..n { line(format!("E{} ||--o{{ E{i} : has", i / 2)); } "erDiagram" }
            "gantt" => { line("dateFormat YYYY-MM-DD".into()); for i in 0..n { if i % 20 == 0 { line(format!("section S{i}")); } line(if i == 0 { "t0 : t0, 2026-01-01, 2d".into() } else { format!("t{i} : t{i}, after t{}, 1d", i - 1) }); } "gantt" }
            "gitGraph" => { for i in 0..n { if i % 20 == 10 { line(format!("branch b{i}")); } line("commit".into()); if i % 20 == 19 { line("checkout main".into()); line(format!("merge b{}", i - 9)); } } "gitGraph" }
            "mindmap" => { line("root".into()); for i in 0..n { line(format!("{}n{i}", " ".repeat(2 + 2 * (1 + (i % 3 != 0) as usize)))); } "mindmap" }
            "pie" => { for i in 0..n { line(format!("\"s{i}\" : {}", 1 + i % 7)); } "pie" }
            "timeline" => { for i in 0..n { line(format!("{} : event {i}", 1900 + i)); } "timeline" }
            "journey" => { line("section S".into()); for i in 0..n { line(format!("Task {i}: {}: Me", 1 + i % 5)); } "journey" }
            "quadrant" => { for i in 0..n { line(format!("p{i}: [{:.2}, {:.2}]", (i * 37 % 100) as f64 / 100., (i * 61 % 100) as f64 / 100.)); } "quadrantChart" }
            "xychart" => { line(format!("line [{}]", (0..n).map(|i| (i * 7 % 50).to_string()).collect::<Vec<_>>().join(", "))); "xychart-beta" }
            _ => unreachable!(),
        };
        format!("{head}\n{s}")
    }

    /// Big diagrams (a few hundred parts each type) draw, in reasonable time.
    /// `FDL_MERMAID_BIG=<kind>:<n>` draws just that one and prints its time
    /// (run under `/usr/bin/time -l` for memory).
    #[test]
    fn big_diagrams_draw() {
        let style = super::style();
        let one = std::env::var("FDL_MERMAID_BIG").ok();
        let cases: Vec<(String, usize)> = match &one {
            Some(k) => { let (k, n) = k.split_once(':').unwrap(); vec![(k.to_string(), n.parse().unwrap())] }
            None => ["flowchart", "sequence", "class", "state", "er", "gantt", "gitGraph", "mindmap", "pie", "timeline", "journey", "quadrant", "xychart"].iter().map(|k| (k.to_string(), 200)).collect(),
        };
        for (kind, n) in cases {
            let src = big(&kind, n);
            let (d, ms) = draw_guarded(&src, &style, frame());
            let d = d.unwrap_or_else(|e| panic!("{kind} {n}: {e}"));
            let px = resvg::usvg::Tree::from_data(&d.image.bytes, &resvg::usvg::Options::default()).unwrap().size();
            if one.is_some() { println!("{kind} {n}: {ms} ms, {} bytes of SVG, {:?} pt, {}×{} px", d.image.bytes.len(), d.size, px.width(), px.height()); }
            assert!((px.width() * px.height()) as f64 <= super::PIXELS * 1.01 && px.width() <= 2. * 680. + 1., "{kind} {n}: {px:?}");
            // Generous for a debug-ish CI box; release draws these in well under a second.
            assert!(ms < 15_000, "{kind} {n}: {ms} ms");
        }
    }

    /// `FDL_MERMAID_TIMES=1 cargo test --release mermaid::tests::timing -- --nocapture`
    #[test]
    fn timing() {
        let r = renderer();
        let style = super::style();
        let t = web_time::Instant::now();
        super::draw(FLOW20, &style, frame(), &r).unwrap();
        let first = t.elapsed();
        let t = web_time::Instant::now();
        for _ in 0..10 { super::draw(FLOW20, &style, frame(), &r).unwrap(); }
        let warm = t.elapsed() / 10;
        if std::env::var_os("FDL_MERMAID_TIMES").is_some() {
            println!("20-node flowchart: first {first:?}, then {warm:?}");
            for (name, src) in SAMPLES {
                let t = web_time::Instant::now();
                super::draw(src, &style, frame(), &r).unwrap();
                println!("{name}: {:?}", t.elapsed());
            }
        }
    }

    const FLOW20: &str = "flowchart TD
  A[开始] --> B{已登录?}
  B -- 是 --> C[读取文档库]
  B -- 否 --> D[登录页]
  D --> E[输入账号] --> F{校验}
  F -- 失败 --> D
  F -- 成功 --> C
  C --> G[加载侧栏]
  C --> H[加载最近文档]
  G --> I[(索引)]
  H --> I
  I --> J[渲染列表]
  J --> K{有更新?}
  K -- 有 --> L[同步]
  L --> M[合并冲突]
  M --> N[写回磁盘]
  K -- 无 --> O[空闲]
  N --> O
  O --> P((结束))
  E --> Q[忘记密码]
  Q --> R[发送邮件] --> S[重置] --> D
  J --> T[预览]";

    pub(super) const SAMPLES: &[(&str, &str)] = &[
        ("flowchart", "flowchart LR\n  A[开始] --> B{检查}\n  B -- 是 --> C[完成]\n  B -- 否 --> D[重试] --> B"),
        ("sequence", "sequenceDiagram\n  participant U as 用户\n  U->>App: 打开\n  alt 命中\n    App-->>U: 304\n  else\n    App-->>U: 200\n  end\n  Note over U,App: 同步\n  loop 每 30 秒\n    App->>App: 心跳\n  end"),
        ("class", "classDiagram\n  class Animal {\n    +String name\n    +eat() void\n  }\n  Animal <|-- Dog\n  Animal <|-- Cat"),
        ("state", "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Running : start\n  Running --> Idle : stop\n  Running --> [*]"),
        ("er", "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  CUSTOMER {\n    string name\n  }"),
        ("gantt", "gantt\n  title 计划\n  dateFormat YYYY-MM-DD\n  section 开发\n  解析 :a1, 2026-01-01, 7d\n  布局 :after a1, 10d"),
        ("pie", "pie title 时间\n  \"写作\" : 45\n  \"阅读\" : 30\n  \"整理\" : 25"),
        ("mindmap", "mindmap\n  root((Quiet))\n    编辑\n      块\n    导出\n      PDF"),
        ("journey", "journey\n  title 写笔记\n  section 开始\n    打开应用: 5: 我\n    输入: 3: 我"),
        ("timeline", "timeline\n  title 历史\n  2024 : 原型\n  2025 : 公测 : 插件"),
        ("gitGraph", "gitGraph\n  commit\n  branch dev\n  commit\n  checkout main\n  merge dev"),
        ("quadrantChart", "quadrantChart\n  title Reach\n  x-axis Low --> High\n  y-axis Low --> High\n  A: [0.3, 0.6]\n  B: [0.45, 0.23]"),
        ("xychart", "xychart-beta\n  title \"Sales\"\n  x-axis [jan, feb, mar]\n  y-axis \"Revenue\" 0 --> 100\n  bar [30, 60, 90]\n  line [20, 50, 80]"),
    ];
}
