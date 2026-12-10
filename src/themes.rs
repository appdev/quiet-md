//! Document themes are CSS. Each theme is one stylesheet: `:root` holds the
//! name, the base style (`--theme-base: craft | feishu`, which decides how
//! blocks are drawn) and the named colours; rules on `.page`, `h1`, `code`,
//! `blockquote` … set the rest (docs/THEMES.md). Built-in themes ship as
//! complete files (`assets/themes/*.css`); the user's own live in
//! `<library>/themes/*.css`, and one named after a built-in replaces it.

use fdl_core::vfs::PathExt as _;
use crate::editor_theme::TOKENS;
use gpui::Hsla;
#[cfg(test)]
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicPtr, AtomicU64, Ordering};
use std::sync::{LazyLock, RwLock};

pub use fdl_html::theme::{LineStyle, BUNDLED};
use fdl_html::theme::Def;
#[cfg(test)]
use fdl_html::theme::{Kind, PROPS, SYSTEM_MONO};
use fdl_html::theme::Meta;
pub const SYSTEM: &str = fdl_html::theme::SYSTEM;

#[derive(Clone, Debug)]
pub struct Style(fdl_html::theme::Style<&'static str>);

impl std::ops::Deref for Style {
    type Target = fdl_html::theme::Style<&'static str>;
    fn deref(&self) -> &Self::Target { &self.0 }
}

pub fn html_color(c: Hsla) -> fdl_html::color::Hsla { fdl_html::color::Hsla { h: c.h, s: c.s, l: c.l, a: c.a } }
pub fn ui_color(c: fdl_html::color::Hsla) -> Hsla { Hsla { h: c.h, s: c.s, l: c.l, a: c.a } }

impl Style {
    pub fn plain(feishu: bool) -> Self { Self(fdl_html::theme::Style::plain(feishu)) }
    pub fn font(&self, key: &str) -> &'static str {
        self.0.font_override(key).copied().unwrap_or_else(|| self.0.font_default(key))
    }
    /// A colour property: its own value, its token's, or `None` (inherit).
    pub fn color(&self, key: &str) -> Option<Hsla> {
        // a link and the list markers are coloured text on the page: lifted until they read in the
        // dark (`theme::lift`; 4.5:1 for the link, 3:1 for a marker and the checkbox edge)
        let min = match key { "a.color" => Some(4.5), "bullet.color" | "number.color" | "task.border" => Some(3.), _ => None };
        // the check mark sits on the checkbox's vivid fill, which keeps its lightness in the dark: it
        // stays the colour the theme gives (white), not mirrored to near-black (the folder page cards draw it white)
        if key == "task.check" {
            return match self.0.raw_color(key) {
                Some(c) => c.map(ui_color),
                _ => match self.def(key) { Def::Rgb(v) => Some(gpui::rgb(v).into()), _ => self.color_raw(key) },
            };
        }
        let c = self.color_raw(key);
        match min { Some(m) => c.map(|c| crate::theme::lift(c, m)), None => c }
    }
    fn color_raw(&self, key: &str) -> Option<Hsla> {
        match self.0.raw_color(key) {
            Some(c) => c.map(ui_color).map(crate::theme::adapt),
            _ => match self.def(key) {
                Def::Tok(t) => Some(self.token(t)),
                Def::Rgb(v) => Some(crate::theme::c(v)),
                Def::Like(t) => Some(self.token(t)),
                _ => None,
            },
        }
    }
    pub fn token(&self, name: &str) -> Hsla {
        let i = TOKENS.iter().position(|t| *t == name).unwrap_or(0);
        self.tokens[i].map(ui_color).map(crate::theme::adapt).unwrap_or_else(|| crate::editor_theme::base_color(i, self.feishu))
    }
    /// A named colour the theme sets (`kind` is color / background / callout / highlight / border).
    pub fn palette(&self, kind: &str, name: &str) -> Option<Hsla> {
        self.0.raw_palette(kind, name).map(ui_color).map(if kind == "highlight" { crate::theme::mark } else { crate::theme::adapt })
    }
    /// The named colour this style draws: its own, else its base's.
    pub fn named(&self, kind: &str, name: &str) -> Option<Hsla> { self.palette(kind, name).or_else(|| base_named(kind, name, self.feishu)) }
    /// A callout's border: the theme names it by hue alone (`--border-red` for `light-red` too), the base by the full name.
    pub fn callout_border(&self, name: &str) -> Option<Hsla> {
        let hue = name.strip_prefix("light-").or_else(|| name.strip_prefix("medium-")).unwrap_or(name);
        self.palette("border", hue).or_else(|| base_named("border", name, self.feishu))
    }
}

/// Tokens a rule sets (the rest are listed as `--token-*` in full files).
#[cfg(test)]
static RULE_TOKENS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    PROPS.iter().flat_map(|p| [p.craft, p.feishu]).filter_map(|d| if let Def::Tok(t) = d { Some(t) } else { None }).collect()
});

pub struct Theme {
    pub id: String,
    pub name: String,
    pub name_en: Option<String>,
    // Keep stylesheet metadata even though the picker only shows theme names.
    #[allow(dead_code)]
    pub author: Option<String>,
    #[allow(dead_code)]
    pub description: Option<String>,
    /// The file it was read from (`None`: the bundled copy).
    pub path: Option<PathBuf>,
    /// The bundled stylesheet of this id, if it is a built-in one.
    pub bundled: Option<&'static str>,
    css: String,
    pub style: &'static Style,
    /// Rules the app doesn't know (shown, not fatal).
    pub warnings: Vec<String>,
    /// A built-in theme whose file the user has changed.
    pub edited: bool,
}

impl Theme {
    pub fn name(&self) -> &str { if crate::settings::english() { self.name_en.as_deref().unwrap_or(&self.name) } else { &self.name } }
    /// A built-in theme the user has edited (their copy replaces it).
    pub fn customized(&self) -> bool { self.edited }
}

static THEMES: RwLock<Vec<Theme>> = RwLock::new(Vec::new());
static ERRORS: RwLock<Vec<String>> = RwLock::new(Vec::new());
static ACTIVE: AtomicPtr<Style> = AtomicPtr::new(std::ptr::null_mut());
static GENERATION: AtomicU64 = AtomicU64::new(0);
static PLAIN: LazyLock<Style> = LazyLock::new(|| Style::plain(false));

/// The theme being drawn.
pub fn active() -> &'static Style {
    #[cfg(test)]
    if let Some(st) = TEST_STYLE.with(|t| t.get()) { return st }
    let p = ACTIVE.load(Ordering::Relaxed);
    if p.is_null() { &PLAIN } else { unsafe { &*p } }
}
#[cfg(test)]
thread_local! { static TEST_STYLE: std::cell::Cell<Option<&'static Style>> = const { std::cell::Cell::new(None) }; }
/// Tests: draw with `st` on this thread only (its base too, `settings::feishu`), leaving the app's theme alone.
#[cfg(test)]
pub fn with_style<R>(st: &'static Style, f: impl FnOnce() -> R) -> R {
    let was = TEST_STYLE.with(|t| t.replace(Some(st)));
    let r = f();
    TEST_STYLE.with(|t| t.set(was));
    r
}
#[cfg(test)]
pub fn test_base() -> Option<bool> { TEST_STYLE.with(|t| t.get()).map(|st| st.feishu) }
pub fn color(i: usize) -> Option<Hsla> {
    let c = active().tokens.get(i).copied().flatten().map(ui_color).map(crate::theme::adapt)?;
    // a link is coloured text on the page: lifted until it reads in the dark, like `a.color`
    Some(if TOKENS[i].starts_with("link") { crate::theme::lift(c, 4.5) } else { c })
}

/// 设置 › 文档字体: a family every piece of body text and every heading is
/// drawn in, overriding the theme's `font-family` for them. `None` follows
/// the theme. (Code keeps `pre.font`: a family that reads well as prose is
/// rarely the one to read code in.)
static DOC_FONT: RwLock<Option<&'static str>> = RwLock::new(None);

pub fn set_doc_font(family: &str) { crate::fonts::store(&DOC_FONT, family) }

/// 外观 › 代码字体 (#495): code's family when the reader picked one.
static CODE_FONT: RwLock<Option<&'static str>> = RwLock::new(None);
pub fn set_code_font(family: &str) { crate::fonts::store(&CODE_FONT, family) }

/// The family `key` (`page.font`, `title.font`, `h1.font` …) is drawn in: the
/// reader's choice for the document's text, else the theme's.
pub fn doc_font(key: &str) -> &'static str { doc_font_in(active(), key) }

/// `doc_font` for a theme that need not be the active one (外观's sample).
pub fn doc_font_in(st: &Style, key: &str) -> &'static str {
    if key == "pre.font" { return CODE_FONT.read().unwrap().unwrap_or_else(|| st.font(key)) }
    pick_font(*DOC_FONT.read().unwrap(), st, key)
}

fn pick_font(chosen: Option<&'static str>, st: &Style, key: &str) -> &'static str {
    match chosen {
        // The note's own text; code keeps `pre.font`, which is the theme's.
        Some(family) if key.ends_with(".font") && key != "pre.font" => family,
        _ => st.font(key),
    }
}

/// 设置 › 正文字号: how many px the body text moves from the theme's
/// `page.size` (0 follows the theme). Headings, the title, tables and code go
/// by the same ratio, so a theme keeps its proportions. Callers scale through
/// `doc_len`; `Style::num` stays the theme's own value (it is also what a
/// duplicated theme writes out).
static DOC_STEP: AtomicI32 = AtomicI32::new(0);

/// The `Preferences::doc_size` choices and their step: 小 / 标准 / 大 / 特大,
/// like 界面字号's −1 / +2 with one more step up.
pub fn doc_step(pref: &str) -> i32 { match pref { "small" => -1, "large" => 2, "xlarge" => 4, _ => 0 } }
/// The presets in 外观's order (小 / 标准 / 大 / 特大) as `doc_size` stores them.
pub const DOC_PRESETS: [&str; 4] = ["small", "", "large", "xlarge"];
/// A custom 正文字号's range, in pt.
pub const DOC_MIN: f32 = 12.;
pub const DOC_MAX: f32 = 28.;
/// 放大 / 缩小 (⌘+ / ⌘−): the 正文字号 a step up or down from `pt`, 1pt at a time up to
/// 18pt and 2pt above, the theme's own `body` a stop too, within `DOC_MIN..=DOC_MAX`.
pub fn doc_zoom_step(pt: f32, body: f32, up: bool) -> f32 {
    let mut stops: Vec<f32> = (12..=18).map(|n| n as f32).chain([20., 22., 24., 26., 28.]).collect();
    if (DOC_MIN..=DOC_MAX).contains(&body) && !stops.contains(&body) { stops.push(body); stops.sort_by(f32::total_cmp); }
    match up {
        true => stops.iter().copied().find(|&s| s > pt + 0.01).unwrap_or(pt.max(DOC_MAX)),
        false => stops.iter().rev().copied().find(|&s| s < pt - 0.01).unwrap_or(pt.min(DOC_MIN)),
    }
}
/// How `doc_size` stores the body size `pt`: a preset's name when one gives it (外观 lights
/// that preset), else the size.
pub fn doc_pref_for(pt: f32, body: f32) -> String {
    DOC_PRESETS.iter().find(|n| doc_size_pt(n, body) == pt).map_or_else(|| format!("{pt}"), |n| n.to_string())
}
/// A custom 正文字号 (自定义): `doc_size` holds the size in pt ("17") where a preset holds its name.
/// An older version reads the number as no preset, 标准, and carries on.
pub fn custom_size(pref: &str) -> Option<f32> { pref.trim().parse::<f32>().ok().filter(|n| (DOC_MIN..=DOC_MAX).contains(n)).map(f32::round) }
/// A custom 正文字号 in force, in pt (0: a preset, `DOC_STEP`).
static DOC_ABS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn set_doc_size(pref: &str) {
    let abs = custom_size(pref).unwrap_or(0.).to_bits();
    let step = DOC_STEP.swap(doc_step(pref), Ordering::Relaxed) != doc_step(pref);
    if step | (DOC_ABS.swap(abs, Ordering::Relaxed) != abs) { touch(); }
}
/// The body size `pref` gives in a theme whose own is `body`: a preset's step from it, or the custom size.
pub fn doc_size_pt(pref: &str, body: f32) -> f32 { custom_size(pref).unwrap_or(body + doc_step(pref) as f32) }

/// A type metric of the note (font size or line height) at the reader's
/// 正文字号, for the active theme.
pub fn doc_len(n: f32) -> f32 {
    // 放大 / 缩小 on its way: the size this frame draws at, still in whole pixels
    let (live, body) = (f32::from_bits(DOC_LIVE.load(Ordering::Relaxed)), active().num("page.size"));
    if live > 0. && body > 0. && live_ms() < DOC_LIVE_UNTIL.load(Ordering::Relaxed) { return (n * live / body).round() }
    doc_len_in(active(), n)
}
/// The body size in pt 放大 / 缩小 is passing through (`Editor::zoom_anim`), 0 when none: the
/// note glides there over a few frames, and `doc_size` already holds where it ends.
/// A note that stops drawing mid-glide (another page opened) can't leave it behind: it lapses
/// half a second after the frame that set it.
static DOC_LIVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static DOC_LIVE_UNTIL: AtomicU64 = AtomicU64::new(0);
fn live_ms() -> u64 {
    static T0: LazyLock<web_time::Instant> = LazyLock::new(web_time::Instant::now);
    T0.elapsed().as_millis() as u64
}
pub fn set_doc_live(pt: f32) {
    DOC_LIVE_UNTIL.store(live_ms() + 500, Ordering::Relaxed);
    if DOC_LIVE.swap(pt.to_bits(), Ordering::Relaxed) != pt.to_bits() { touch(); }
}

/// `doc_len` for a theme that need not be the active one (外观's sample).
// iOS: the reader's Dynamic Type size on top of it.
pub fn doc_len_in(st: &Style, n: f32) -> f32 {
    let body = st.num("page.size");
    // a custom size is absolute: its step is from this theme's body, so every theme lands on it
    let abs = f32::from_bits(DOC_ABS.load(Ordering::Relaxed));
    let step = if abs > 0. { (abs - body).round() as i32 } else { DOC_STEP.load(Ordering::Relaxed) };
    crate::phone::text(scale_len(n, body, step))
}

/// Whole pixels keep baselines crisp; step 0 returns `n` untouched.
fn scale_len(n: f32, body: f32, step: i32) -> f32 {
    if step == 0 || body <= 0. { return n }
    (n * (body + step as f32).max(1.) / body).round()
}
/// Bumped whenever what is drawn may change (the editor re-measures its rows).
pub fn generation() -> u64 { GENERATION.load(Ordering::Relaxed) }
/// Something every theme draws changed (light / dark).
pub fn touch() { GENERATION.fetch_add(1, Ordering::Relaxed); }
pub fn themes() -> std::sync::RwLockReadGuard<'static, Vec<Theme>> { THEMES.read().unwrap() }
/// Files that could not be read at all, from the last load.
pub fn errors() -> Vec<String> { ERRORS.read().unwrap().clone() }
/// The themes folder: the top-level folder in front's (W21), else this computer's.
pub fn dir() -> PathBuf {
    let root = crate::store::Store::active_dir();
    if root.join(crate::store::INTERNAL).exists() { crate::store::Store::themes_dir_of(&root) } else { crate::store::Store::settings_dir().join("themes") }
}

// ---- CSS

pub fn parse(css: &str, fonts: &[String]) -> Result<(Style, Meta, Vec<String>), String> {
    parse_with_fonts(css, &mut || fonts)
}

fn parse_with_fonts<'a>(css: &str, fonts: &mut dyn FnMut() -> &'a [String]) -> Result<(Style, Meta, Vec<String>), String> {
    use crate::settings::tr;
    let labels = fdl_html::theme::ParseLabels {
        no_rules: tr("找不到主题规则", "No theme rules found"),
        dark_derived: tr("深色效果由浅色配色推算，主题不能单独写深色值", "the dark look is worked out from the light colours; a theme can't set its own"),
        base_unused: tr("飞书基础样式不使用", "unused by the feishu base"),
    };
    fdl_html::theme::parse_with_fonts(css, fonts, |font| &*Box::leak(font.into_boxed_str()), labels)
        .map(|(style, meta, warnings)| (Style(style), meta, warnings))
}

// ---- loading

fn theme_of(id: String, css: &str, path: Option<PathBuf>, bundled: Option<&'static str>, parsed: (Style, Meta, Vec<String>)) -> Theme {
    let (mut st, m, w) = parsed;
    let edited = bundled.is_some_and(|b| b != css);
    // Untouched, the bundled craft.css / feishu.css are the code's own values
    // written out: draw those from the code, so they match it exactly (no rounding).
    if !edited && matches!(id.as_str(), "craft" | "feishu") {
        st = Style::plain(st.feishu);
    }
    Theme { name: m.name.unwrap_or_else(|| id.clone()), id, name_en: m.name_en, author: m.author, description: m.description, path, bundled, css: css.into(), style: Box::leak(Box::new(st)), warnings: w, edited }
}

static ALL_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn all_loaded() -> bool { ALL_LOADED.load(Ordering::Relaxed) }

/// Startup reads only the selected theme. The picker requests the full catalog.
/// Enumerate installed fonts only if a user stylesheet names a concrete family.
pub fn load(selected: &str, all: bool, font_source: impl FnOnce() -> Vec<String>) {
    let fonts = std::cell::OnceCell::new();
    let mut source = Some(font_source);
    let mut resolve_fonts = || fonts.get_or_init(|| source.take().unwrap()()).as_slice();
    let mut list: Vec<Theme> = vec![];
    for (id, css) in BUNDLED.iter().copied().filter(|(id, _)| all || *id == selected) {
        match parse(css, &[]) {
            Ok(p) => list.push(theme_of(id.into(), css, None, Some(css), p)),
            Err(e) => eprintln!("bundled theme {id}: {e}"),
        }
    }
    let mut errors = vec![];
    let mut files: Vec<PathBuf> = if all {
        fdl_core::vfs::read_dir(dir()).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "css")).collect()).unwrap_or_default()
    } else if !selected.is_empty() && std::path::Path::new(selected).file_name().is_some_and(|n| n == selected) {
        vec![dir().join(format!("{selected}.css"))]
    } else { vec![] };
    files.sort();
    for p in files {
        if !all && !p.fs_exists() { continue; }
        let id = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let file = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        match fdl_core::vfs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| parse_with_fonts(&t, &mut resolve_fonts).map(|parsed| (t, parsed))) {
            Ok((text, parsed)) => {
                let bundled = BUNDLED.iter().find(|(b, _)| *b == id).map(|(_, css)| *css);
                let t = theme_of(id.clone(), &text, Some(p), bundled, parsed);
                // The user's copy of a built-in theme takes its place.
                match list.iter().position(|x| x.id == id) { Some(i) => list[i] = t, None => list.push(t) }
            }
            Err(e) => errors.push(format!("{file}: {e}")),
        }
    }
    list.sort_by_key(|t| t.id != "feishu");
    if list.is_empty() {
        let (id, css) = BUNDLED[0];
        if let Ok(p) = parse(css, &[]) { list.push(theme_of(id.into(), css, None, Some(css), p)); }
        // Preserve the user's craft.css override when the selected theme disappeared.
        let p = dir().join("craft.css");
        if selected != "craft" && p.fs_exists() {
            match fdl_core::vfs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| parse_with_fonts(&t, &mut resolve_fonts).map(|parsed| (t, parsed))) {
                Ok((text, parsed)) => list[0] = theme_of(id.into(), &text, Some(p), Some(css), parsed),
                Err(e) => errors.push(format!("craft.css: {e}")),
            }
        }
    }
    ALL_LOADED.store(all, Ordering::Relaxed);
    *THEMES.write().unwrap() = list;
    *ERRORS.write().unwrap() = errors;
    select(selected);
}

/// Draw with theme `id` (Craft when it is gone); returns the id in use.
pub fn select(id: &str) -> String {
    let list = THEMES.read().unwrap();
    let Some(t) = list.iter().find(|t| t.id == id).or_else(|| list.first()) else { return "craft".into() };
    ACTIVE.store(t.style as *const Style as *mut Style, Ordering::Relaxed);
    GENERATION.fetch_add(1, Ordering::Relaxed);
    crate::settings::set_base(t.style.feishu);
    t.id.clone()
}

/// Modification stamps of the user's theme files (live reload compares them).
pub fn stamp() -> Vec<(PathBuf, web_time::SystemTime, u64)> {
    let mut v: Vec<_> = fdl_core::vfs::read_dir(dir()).map(|rd| rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "css"))
        .filter_map(|e| { let m = e.metadata().ok()?; Some((e.path(), m.modified().ok()?, m.len())) }).collect()).unwrap_or_default();
    v.sort();
    v
}

/// The stylesheet of theme `id` as a file the user can edit: their own file,
/// or for a built-in theme a full copy of it (written now) that replaces it.
pub fn editable_file(id: &str) -> std::io::Result<PathBuf> {
    let list = THEMES.read().unwrap();
    let t = list.iter().find(|t| t.id == id).ok_or_else(|| std::io::Error::other("no such theme"))?;
    if let Some(p) = &t.path { return Ok(p.clone()) }
    let d = dir();
    fdl_core::vfs::create_dir_all(&d)?;
    let p = d.join(format!("{id}.css"));
    fdl_core::vfs::write(&p, t.bundled.unwrap_or_default())?;
    Ok(p)
}

/// A new theme file copied from `id`, under a new id and name.
pub fn duplicate(id: &str) -> std::io::Result<(String, PathBuf)> {
    let list = THEMES.read().unwrap();
    let t = list.iter().find(|t| t.id == id).ok_or_else(|| std::io::Error::other("no such theme"))?;
    let src = match &t.path { Some(p) => fdl_core::vfs::read_to_string(p)?, None => t.bundled.unwrap_or_default().to_string() };
    let d = dir();
    fdl_core::vfs::create_dir_all(&d)?;
    let (new_id, p) = (1..).map(|n| { let s = if n == 1 { format!("{id}-copy") } else { format!("{id}-copy-{n}") }; let p = d.join(format!("{s}.css")); (s, p) })
        .find(|(s, p)| !p.fs_exists() && !BUNDLED.iter().any(|(b, _)| b == s)).unwrap();
    let name = format!("{} {}", t.name, crate::settings::tr("副本", "copy"));
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let l = line.trim_start();
        if l.starts_with("--theme-name:") { out.push_str(&format!("  --theme-name: \"{name}\";\n")); continue }
        if l.starts_with("--theme-name-en:") { continue }
        out.push_str(line);
        out.push('\n');
    }
    fdl_core::vfs::write(&p, out)?;
    Ok((new_id, p))
}

/// Drop the user's copy of a built-in theme (or delete a theme of their own).
pub fn remove(id: &str) -> std::io::Result<()> {
    let p = THEMES.read().unwrap().iter().find(|t| t.id == id).and_then(|t| t.path.clone());
    match p { Some(p) => fdl_core::vfs::remove_file(p), None => Ok(()) }
}

// ---- writing a complete stylesheet

#[cfg(test)]
fn css_color(c: Hsla) -> String {
    let c = gpui::Rgba::from(c);
    let b = |v: f32| (v * 255.).round() as u8;
    if b(c.a) == 255 { format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b)) } else { format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a)) }
}

#[cfg(test)]
fn css_font(f: &str) -> String {
    match f { SYSTEM => "system-ui".into(), SYSTEM_MONO => "ui-monospace".into(), f if f.contains(' ') => format!("\"{f}\""), f => f.into() }
}

#[cfg(test)]
fn css_num(n: f32) -> String { if n.fract() == 0. { format!("{n:.0}") } else { format!("{}", (n * 100.).round() / 100.) } }

/// The base style's named colour.
fn base_named(kind: &str, name: &str, feishu: bool) -> Option<Hsla> {
    match (kind, feishu) {
        ("color", false) => crate::theme::text_color(name),
        ("color", true) => crate::feishu_theme::text_color(name),
        ("background", false) => crate::theme::block_bg(name),
        ("background", true) => crate::feishu_theme::block_bg(name),
        ("callout", false) => crate::theme::callout_bg(name),
        ("callout", true) => crate::feishu_theme::callout_bg(name),
        ("highlight", false) => crate::theme::bg_color(name),
        ("highlight", true) => crate::feishu_theme::bg_color(name),
        ("border", false) => crate::theme::callout_border(name),
        ("border", true) => crate::feishu_theme::callout_border(name),
        _ => None,
    }
}

/// Every property of a base style at its value, as a stylesheet. The bundled
/// craft.css / feishu.css are exactly this (a test keeps them so).
#[cfg(test)]
fn base_css(feishu: bool, name: &str, name_en: &str, description: &str) -> String {
    let st = Style::plain(feishu);
    let mut out = format!("/*\n * QingYu document theme: {name_en}\n *\n * Each property shows its current value. Save edits to see them immediately.\n * See docs/THEMES.md for selectors and properties.\n */\n\n:root {{\n");
    out += &format!("  --theme-name: \"{name}\";\n  --theme-name-en: \"{name_en}\";\n  --theme-author: \"quiet.md\";\n  --theme-description: \"{description}\";\n  /* Block rendering style: craft or feishu */\n  --theme-base: {};\n", if feishu { "feishu" } else { "craft" });
    for (kind, title) in [("color", "Text colors"), ("highlight", "Text highlights"), ("background", "Block backgrounds"), ("callout", "Callout fills"), ("border", "Callout borders")] {
        out += &format!("\n  /* {title} */\n");
        for n in fdl_html::theme::palette_names(kind) {
            if let Some(c) = base_named(kind, n, feishu) { out += &format!("  --{kind}-{n}: {};\n", css_color(c)); }
        }
    }
    out += "\n  /* Other document UI details (selection, hover, table tools, etc.) */\n";
    for (i, t) in TOKENS.iter().enumerate() {
        // Window material depends on the running OS, not the document theme.
        if *t != "window" && !RULE_TOKENS.contains(t) { out += &format!("  --token-{}: {};\n", t.replace('_', "-"), css_color(crate::editor_theme::base_color(i, feishu))); }
    }
    out += "}\n";
    let mut sel = "";
    for p in PROPS.iter() {
        let def = if feishu { p.feishu } else { p.craft };
        if matches!(def, Def::Unused) { continue }
        if p.sel != sel {
            if !sel.is_empty() { out += "}\n" }
            out += &format!("\n{} {{\n", p.sel);
            sel = p.sel;
        }
        let v = match p.kind {
            Kind::Len => format!("{}px", css_num(st.num(&p.key))),
            Kind::Weight => css_num(st.num(&p.key)),
            Kind::Color => st.color(&p.key).map_or_else(|| "inherit".into(), css_color),
            // Keep bundled CSS portable and stable; Linux resolves the Feishu monospace default separately.
            Kind::Font if feishu && p.key == "pre.font" => "Menlo".into(),
            Kind::Font => css_font(st.font(&p.key)),
            Kind::Underline => if st.flag(&p.key) { "underline" } else { "none" }.into(),
            Kind::Strike => if st.flag(&p.key) { "line-through" } else { "none" }.into(),
            Kind::Display => if st.flag(&p.key) { "block" } else { "none" }.into(),
            Kind::Italic => if st.flag(&p.key) { "italic" } else { "normal" }.into(),
            Kind::LineStyle => match st.line(&p.key) { LineStyle::Dotted => "dotted", LineStyle::Solid => "solid", LineStyle::Dashed => "dashed" }.into(),
        };
        out += &format!("  {}: {v};\n", p.prop);
    }
    out += "}\n";
    out
}

#[cfg(test)]
const CRAFT_DESCRIPTION: &str = "Craft for macOS 的文档样式：SF Pro 15 / 22，虚点分隔线，蓝色强调。";
#[cfg(test)]
const FEISHU_DESCRIPTION: &str = "飞书文档的正文样式：16 / 26，标题 Medium，蓝色链接。";

#[cfg(test)]
mod tests {
    #[test]
    fn doc_zoom_steps() {
        use super::{doc_pref_for, doc_zoom_step as z};
        assert_eq!(z(16., 16., true), 17.);
        assert_eq!(z(18., 16., true), 20.);
        assert_eq!(z(20., 16., false), 18.);
        assert_eq!(z(28., 16., true), 28.);
        assert_eq!(z(12., 16., false), 12.);
        // a custom size between the stops goes to the next one
        assert_eq!(z(19., 16., true), 20.);
        // a theme whose body is no stop still lands on it
        assert_eq!(z(15., 15.5, true), 15.5);
        assert_eq!(doc_pref_for(16., 16.), "");
        assert_eq!(doc_pref_for(18., 16.), "large");
        assert_eq!(doc_pref_for(22., 16.), "22");
    }

    #[test]
    fn doc_size_presets_and_custom() {
        // the presets keep their names (and an older library's values); a number is a custom size
        for (pref, pt) in [("small", 15.), ("", 16.), ("large", 18.), ("xlarge", 20.), ("17", 17.), ("12", 12.), ("24", 24.)] {
            assert_eq!(super::doc_size_pt(pref, 16.), pt, "{pref:?}");
        }
        assert_eq!(super::custom_size("small"), None);
        assert_eq!(super::custom_size("30"), None);
        assert_eq!(super::custom_size(" 18 "), Some(18.));
    }

    #[test]
    fn document_size_scales_by_the_body_step() {
        // Empty (and anything unknown) is the theme's size, untouched.
        assert_eq!((doc_step(""), doc_step("huge")), (0, 0));
        assert_eq!(scale_len(55.25, 16., 0), 55.25);
        // craft: 15 → 14 / 17 / 19; headings and lines keep the ratio, in whole px.
        assert_eq!([doc_step("small"), doc_step("large"), doc_step("xlarge")].map(|s| scale_len(15., 15., s)), [14., 17., 19.]);
        assert_eq!(scale_len(22., 15., doc_step("large")), 25.);
        assert_eq!(scale_len(28., 15., doc_step("xlarge")), 35.);
        assert_eq!(scale_len(13., 16., doc_step("small")), 12.);
    }

    #[test]
    fn document_font_covers_prose_not_code() {
        let st = Style::plain(true);
        for key in ["page.font", "title.font", "h1.font", "h6.font", "h9.font"] {
            assert_eq!(pick_font(Some("Georgia"), &st, key), "Georgia", "{key}");
            assert_eq!(pick_font(None, &st, key), st.font(key), "{key}");
        }
        assert_eq!(pick_font(Some("Georgia"), &st, "pre.font"), st.font("pre.font"));
        assert_ne!(st.font("pre.font"), "Georgia");
    }

    use super::*;

    #[test]
    fn base_files_match_the_code() {
        for (i, feishu, name, name_en, description) in [(0, false, "Craft", "Craft", CRAFT_DESCRIPTION), (1, true, "飞书", "Feishu", FEISHU_DESCRIPTION)] {
            let expected = base_css(feishu, name, name_en, description);
            let actual: Vec<_> = BUNDLED[i].1.lines().collect();
            let generated: Vec<_> = expected.lines().collect();
            for line in 0..actual.len().max(generated.len()) {
                assert_eq!(actual.get(line), generated.get(line), "{} theme line {} differs; regenerate with cargo test --release write_base_css -- --ignored", BUNDLED[i].0, line + 1);
            }
        }
    }

    /// `cargo test --release write_base_css -- --ignored` rewrites the two base files.
    #[test]
    #[ignore]
    fn write_base_css() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/themes");
        fdl_core::vfs::write(format!("{dir}/craft.css"), base_css(false, "Craft", "Craft", CRAFT_DESCRIPTION)).unwrap();
        fdl_core::vfs::write(format!("{dir}/feishu.css"), base_css(true, "飞书", "Feishu", FEISHU_DESCRIPTION)).unwrap();
    }

    /// #255: text colours work on the feishu base too; left out, nothing changes.
    #[test]
    fn text_colors_on_either_base() {
        for base in ["craft", "feishu"] {
            let plain = parse(&format!(":root {{ --theme-base: {base}; }}"), &[]).unwrap().0;
            assert!(["h1.color", "h6.color", "strong.color", "em.color", "code.color"].iter().all(|k| plain.color(k).is_none()), "{base}");
            let css = format!(":root {{ --theme-base: {base}; }} h1 {{ color: #c00; }} h3 {{ color: #0c0; }} b {{ color: #00c; }} i {{ color: #c0c; }} code {{ color: #cc0; padding-left: 6px; border-radius: 2px; }}");
            let (st, _, warn) = parse(&css, &[]).unwrap();
            assert!(warn.is_empty(), "{base}: {warn:?}");
            for (k, v) in [("h1.color", 0xcc0000), ("h3.color", 0x00cc00), ("strong.color", 0x0000cc), ("em.color", 0xcc00cc), ("code.color", 0xcccc00)] {
                assert_eq!(st.color(k), Some(crate::theme::adapt(crate::theme::c(v))), "{base} {k}");
            }
            assert!(st.color("h2.color").is_none());
            assert_eq!((st.num("code.pad"), st.num("code.radius")), (6., 2.));
        }
        // The feishu chip keeps its own default padding and radius.
        assert_eq!((Style::plain(true).num("code.pad"), Style::plain(true).num("code.radius")), (2., 4.));
    }

    /// The feishu base only supplies defaults: a theme's callout fills and borders, callout
    /// shape, list markers, quote, code block and divider win over it, as on craft.
    #[test]
    fn feishu_base_takes_the_themes_values() {
        let css = r#"
            :root { --theme-base: feishu; --callout-light-green: #eef6f8; --callout-light-blue: #f1f3f9; --border-green: #7fa7b5; --border-blue: #8a96c4; --token-primary: #4f6d8a; }
            .callout { border-radius: 3px; border-width: 2px; padding: 10px 12px; }
            li::marker { color: #6b7f99; }
            blockquote { border-left: 3px solid #999; color: #555; font-style: italic; }
            pre { background: #fafafa; border-radius: 4px; font-size: 13px; }
            .line-numbers { display: none; }
            hr { border-top: 2px dashed #aaa; }
            .task { width: 18px; border-radius: 2px; }
            table { border-radius: 6px; }
            strong { font-weight: 600; }
        "#;
        let (st, _, warn) = parse(css, &[]).unwrap();
        assert!(st.feishu);
        assert!(warn.is_empty(), "{warn:?}");
        let c = |v| Some(crate::theme::adapt(crate::theme::c(v)));
        for (kind, name, v) in [("callout", "light-green", 0xeef6f8), ("callout", "light-blue", 0xf1f3f9), ("border", "green", 0x7fa7b5), ("border", "blue", 0x8a96c4)] {
            assert_eq!(st.palette(kind, name), c(v), "{kind}.{name}");
            assert_eq!(st.named(kind, name), c(v), "{kind}.{name}");
        }
        assert_eq!(st.color("bullet.color"), c(0x6b7f99).map(|x| crate::theme::lift(x, 3.)));
        assert_eq!(st.color("number.color"), st.color("bullet.color"));
        assert_eq!([st.num("callout.radius"), st.num("callout.border"), st.num("callout.pad-y"), st.num("callout.pad-x")], [3., 2., 10., 12.]);
        assert_eq!((st.num("quote.bar"), st.color("quote.color"), st.flag("quote.italic")), (3., c(0x555555), true));
        assert_eq!((st.color("pre.bg"), st.num("pre.radius"), st.num("pre.size"), st.flag("pre.numbers")), (c(0xfafafa), 4., 13., false));
        assert_eq!((st.line("hr.style"), st.num("hr.width"), st.color("hr.color")), (LineStyle::Dashed, 2., c(0xaaaaaa)));
        assert_eq!((st.num("task.size"), st.num("task.radius"), st.num("table.radius"), st.num("strong.weight")), (18., 2., 6., 600.));
        // the marker colour is the marker's own: the accent token everything else uses stays the theme's
        assert_eq!(st.token("primary"), crate::theme::adapt(crate::theme::c(0x4f6d8a)));
        // Left out, each is what the feishu base has always drawn.
        let plain = Style::plain(true);
        assert_eq!(plain.named("callout", "light-orange"), crate::feishu_theme::callout_bg("light-orange"));
        assert_eq!(plain.color("bullet.color"), Some(crate::theme::lift(plain.token("primary"), 3.)));
        assert_eq!([plain.num("callout.radius"), plain.num("callout.border"), plain.num("callout.pad-y"), plain.num("callout.pad-x")], [8., 1., 16., 16.]);
        assert_eq!((plain.num("quote.bar"), plain.num("quote.indent"), plain.color("quote.color")), (2., 14., Some(plain.token("text_caption"))));
        assert_eq!((plain.line("hr.style"), plain.num("hr.width"), plain.color("hr.color")), (LineStyle::Solid, 1., Some(plain.token("line_divider"))));
        assert_eq!((plain.color("pre.bg"), plain.color("pre.border"), plain.num("pre.radius")), (Some(plain.token("bg_overlay")), Some(plain.token("line_border")), 8.));
        assert_eq!((plain.num("task.size"), plain.num("task.radius"), plain.color("task.check")), (16., 4., Some(plain.token("primary_500"))));
    }

    /// A copy of the older feishu.css (written when the theme was opened for editing) keeps
    /// drawing as before: the colours it lists for properties that base ignored stay unset.
    #[test]
    fn older_feishu_copies_keep_their_look() {
        // the rules of 0.2.1's feishu.css whose values it then ignored
        let old = ":root { --theme-base: feishu; }\npre { font-family: Menlo; color: #4c4d50; background-color: #fbfbfb; border-color: #eaebeb; }\n.line-numbers { color: #c2c2c3; background-color: #f8f8f8; }\nblockquote { border-left-color: #bbbfc4; }\n.task { border-color: #00000038; }\nhr { border-top-color: #1f222580; }\n";
        let (st, _, warn) = parse(old, &[]).unwrap();
        assert!(warn.iter().all(|w| !w.contains("pre") && !w.contains("hr") && !w.contains(".task")), "{warn:?}");
        let plain = Style::plain(true);
        for key in ["pre.color", "pre.bg", "pre.border", "pre.number-color", "task.border", "hr.color", "bullet.color", "quote.color"] {
            assert_eq!(st.color(key), plain.color(key), "{key}");
        }
        // a value of the user's own still counts
        let mine = old.replacen("background-color: #fbfbfb", "background-color: #fdfdfd", 1);
        assert_eq!(parse(&mine, &[]).unwrap().0.color("pre.bg"), Some(crate::theme::adapt(crate::theme::c(0xfdfdfd))));
    }

    #[test]
    fn css_values() {
        let css = r#"
            /* comment */
            :root { --theme-name: "T"; --accent: hsl(254, 80%, 68%); --color-red: #d44c47; --token-block-hover: rgba(0,0,0,.05); --token-scrollbar-thumb: #00000038; --token-no-such: red; --mine: 1px; }
            .page, body { font-size: 16px; line-height: 1.5; font-family: "No Such", -apple-system, sans-serif; }
            h1 { font-size: 1.875em; line-height: 1.3; margin-top: 2em; font-weight: 600; }
            blockquote { border-left: 3px solid var(--accent); }
            a { text-decoration: underline rgba(55, 53, 47, .4); }
            hr { border-top: 1px solid #e0e0e0; }
            .callout { padding: 16px 16px 16px 12px; }
            @media (prefers-color-scheme: dark) { .page { color: white; } }
            .made-up { color: red; }
        "#;
        let (st, m, warn) = parse(css, &["Inter".into()]).unwrap();
        assert_eq!(m.name.as_deref(), Some("T"));
        assert_eq!(st.num("page.line"), 24.);
        assert_eq!(st.font("page.font"), SYSTEM);
        assert_eq!((st.num("h1.size"), st.num("h1.line"), st.num("h1.mt")), (30., 39., 60.));
        assert_eq!(st.num("quote.bar"), 3.);
        assert!(st.color("quote.bar-color").is_some());
        assert!(st.flag("a.underline") && st.color("a.underline-color").is_some());
        assert_eq!(st.line("hr.style"), LineStyle::Solid);
        assert_eq!((st.num("callout.pad-y"), st.num("callout.pad-x")), (16., 12.));
        assert!(st.palette("color", "red").is_some());
        assert!(st.tokens[TOKENS.iter().position(|t| *t == "block_hover").unwrap()].is_some());
        // a retired token loads quietly; an unknown one is listed
        assert_eq!(warn.len(), 3, "{warn:?}");
        assert!(warn.iter().any(|w| w.starts_with("--token-no-such")), "{warn:?}");
        assert!(warn.iter().any(|w| w.starts_with("@media")), "{warn:?}");
        assert!(warn.iter().any(|w| w == ".made-up { color }"), "{warn:?}");
    }

    #[test]
    fn copies_keep_their_values() {
        let (a, ..) = parse(BUNDLED[2].1, &[]).unwrap();
        let renamed = BUNDLED[2].1.replacen("--theme-name: \"Notion\"", "--theme-name: \"X\"", 1);
        let (b, m, _) = parse(&renamed, &[]).unwrap();
        assert_eq!(m.name.as_deref(), Some("X"));
        assert_eq!(a.num("h1.size"), b.num("h1.size"));
    }
}


#[cfg(not(target_family = "wasm"))]
pub fn share_theme() -> Option<fdl_core::share_theme::ShareTheme> {
    use fdl_core::share_theme::ShareTheme;
    let prefs = crate::settings::prefs();
    let style = active();
    let css = THEMES.read().unwrap().iter().find(|theme| std::ptr::eq(theme.style, style))
        .map(|theme| theme.css.clone()).unwrap_or_else(|| BUNDLED[usize::from(style.feishu)].1.into());
    let font = |name: &str| (!name.trim().is_empty()).then(|| name.to_owned());
    let theme = ShareTheme { css, doc_font: font(&prefs.doc_family), code_font: font(&prefs.code_family), body_size: doc_size_pt(&prefs.doc_size, style.num("page.size")).clamp(DOC_MIN, DOC_MAX) };
    theme.valid().then_some(theme)
}
