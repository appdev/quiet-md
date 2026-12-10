//! Typed document themes shared by the editor, PDF export and the web reader.

use crate::color::{Hsla, Rgba};
use std::{collections::HashMap, sync::LazyLock};

#[macro_export]
macro_rules! document_tokens {
    ($consumer:ident) => {
        $consumer!(
    text, text_caption, text_placeholder, block_placeholder, text_disabled, text_code,
    link, link_hover, primary, primary_500, primary_fill_1, bg_body,
    bg_overlay, line_divider, line_border, fill_hover, fill_hover_strong, fill_pressed,
    fill_turninto_active, selection, block_hover, block_selected, handle_active, size_cell,
    size_cell_border, size_cell_active, size_cell_disabled, swatch_border, block_bg_area, todo_done,
    shadow, code_hover_ring, quote_bar, caret, pinned,
    table_header, table_line, table_bar_hover, table_bar_selected, danger_bar, danger_cell,
    danger, window, sidebar_text, sidebar_hover, sidebar_selected, sidebar_section,
    button_border, code_chip, code_chip_border, code_bg, code_gutter, code_gutter_line,
    code_border, code_line_number, caption, menu_highlight, popover_bg, separator_dots,
    todo_box, code_text, spelling, grammar, comment_bg, comment_bg_active, comment_line,
        );
    };
}
macro_rules! token_names {
    ($($n:ident),* $(,)?) => { pub const TOKENS: &[&str] = &[$(stringify!($n)),*]; };
}
document_tokens!(token_names);

pub struct BlockMetrics { pub size: f32, pub line_height: f32, pub mt: f32, pub mb: f32 }
pub const TITLE: BlockMetrics = BlockMetrics { size: 34., line_height: 55.25, mt: 0., mb: 0. };

pub fn heading_metrics(level: u8, feishu: bool) -> BlockMetrics {
    let (size, line_height, mt, mb) = match (feishu, level) {
        (false, 1) => (21., 27., 48., 16.),
        (false, 2) => (19., 25., 36., 16.),
        (false, 3) => (18., 24., 28., 12.),
        (false, 4) => (16., 25., 16., 16.),
        (false, _) => (15., 22., 13., 13.),
        (true, 1) => (26., 36.4, 26., 10.),
        (true, 2) => (22., 30.8, 22., 8.),
        (true, 3) => (20., 28., 20., 8.),
        (true, 4) => (18., 25.2, 18., 8.),
        (true, 5) => (16., 26., 18., 8.),
        (true, _) => (16., 26., 16., 8.),
    };
    BlockMetrics { size, line_height, mt, mb }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Len,
    Weight,
    Color,
    Font,
    /// `text-decoration`: underline / none.
    Underline,
    /// `text-decoration`: line-through / none.
    Strike,
    /// `display`: block / none.
    Display,
    /// `font-style`: italic / normal.
    Italic,
    /// `border-style`: dotted / solid / dashed.
    LineStyle,
}

/// A property's value in a base style.
#[derive(Clone, Copy, Debug)]
pub enum Def {
    N(f32),
    /// The colour token of that name (setting the property overrides it).
    Tok(&'static str),
    /// A colour of its own.
    Rgb(u32),
    /// The colour of that token, which the property only reads: setting the
    /// property leaves the token (and everything else drawn with it) alone.
    Like(&'static str),
    /// No colour of its own: the surrounding text colour.
    Inherit,
    Family(&'static str),
    B(bool),
    Line(LineStyle),
    /// That base's drawing doesn't use it.
    Unused,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LineStyle { Dotted, Solid, Dashed }

pub struct Prop {
    pub sel: &'static str,
    pub prop: &'static str,
    pub key: String,
    pub kind: Kind,
    pub craft: Def,
    pub feishu: Def,
}

/// The system families generic CSS names resolve to (the platform's own, not
/// the reader's 界面字体: the note's default must not follow the chrome's).
pub const SYSTEM: &str = if cfg!(target_family = "wasm") { "Inter" } else { ".SystemUIFont" };
#[cfg(not(any(target_os = "linux", target_family = "wasm")))]
pub const SYSTEM_MONO: &str = ".AppleSystemUIFontMonospaced";
#[cfg(any(target_os = "linux", target_family = "wasm"))]
pub const SYSTEM_MONO: &str = if cfg!(target_family = "wasm") { "JetBrains Mono" } else { "Noto Sans Mono" };

pub static PROPS: LazyLock<Vec<Prop>> = LazyLock::new(|| {
    use Def::*;
    use Kind::*;
    let p = |sel: &'static str, prop: &'static str, key: &str, kind: Kind, craft: Def, feishu: Def| Prop { sel, prop, key: key.to_string(), kind, craft, feishu };
    let mut v = vec![
        p(".page", "background-color", "page.bg", Color, Tok("bg_body"), Tok("bg_body")),
        p(".page", "color", "page.color", Color, Tok("text"), Tok("text")),
        p(".page", "font-family", "page.font", Font, Family(SYSTEM), Family(SYSTEM)),
        p(".page", "font-size", "page.size", Len, N(15.), N(16.)),
        p(".page", "line-height", "page.line", Len, N(22.), N(26.)),
        p(".page", "max-width", "page.width", Len, N(820.), N(820.)),
        p(".page", "caret-color", "page.caret", Color, Tok("caret"), Tok("caret")),
        p("::selection", "background-color", "selection", Color, Tok("selection"), Tok("selection")),
        p("p", "margin-bottom", "p.gap", Len, N(13.), N(8.)),
        p(".title", "font-family", "title.font", Font, Family(SYSTEM), Family(SYSTEM)),
        p(".title", "font-size", "title.size", Len, N(TITLE.size), N(TITLE.size)),
        p(".title", "line-height", "title.line", Len, N(TITLE.line_height), N(TITLE.line_height)),
        p(".title", "font-weight", "title.weight", Weight, N(700.), N(500.)),
        p(".title", "color", "title.color", Color, Inherit, Inherit),
    ];
    const H: [&str; 9] = ["h1", "h2", "h3", "h4", "h5", "h6", "h7", "h8", "h9"];
    for (i, h) in H.iter().enumerate() {
        let l = i as u8 + 1;
        let (c, f) = (heading_metrics(l, false), heading_metrics(l, true));
        v.extend([
            p(h, "font-family", &format!("{h}.font"), Font, Family(SYSTEM), Family(SYSTEM)),
            p(h, "font-size", &format!("{h}.size"), Len, N(c.size), N(f.size)),
            p(h, "line-height", &format!("{h}.line"), Len, N(c.line_height), N(f.line_height)),
            p(h, "font-weight", &format!("{h}.weight"), Weight, N(if l <= 2 { 700. } else { 600. }), N(500.)),
            p(h, "color", &format!("{h}.color"), Color, Inherit, Inherit),
            p(h, "margin-top", &format!("{h}.mt"), Len, N(c.mt), N(f.mt)),
            p(h, "margin-bottom", &format!("{h}.mb"), Len, N(c.mb), N(f.mb)),
        ]);
    }
    v.extend([
        p("strong", "font-weight", "strong.weight", Weight, N(700.), N(700.)),
        p("strong", "color", "strong.color", Color, Inherit, Inherit),
        p("em", "color", "em.color", Color, Inherit, Inherit),
        p("a", "color", "a.color", Color, Tok("link"), Tok("link")),
        p("a", "text-decoration", "a.underline", Underline, B(false), B(false)),
        p("a", "text-decoration-color", "a.underline-color", Color, Inherit, Inherit),
        p("a:hover", "color", "a.hover", Color, Tok("link_hover"), Tok("link_hover")),
        p("code", "color", "code.color", Color, Inherit, Inherit),
        p("code", "background-color", "code.bg", Color, Tok("code_chip"), Like("bg_overlay")),
        p("code", "border-color", "code.border", Color, Tok("code_chip_border"), Like("line_border")),
        p("code", "border-radius", "code.radius", Len, N(3.), N(4.)),
        p("code", "padding-left", "code.pad", Len, N(4.), N(2.)),
        p("pre", "font-family", "pre.font", Font, Family(SYSTEM_MONO), Family(if cfg!(any(target_os = "linux", target_family = "wasm")) { SYSTEM_MONO } else { "Menlo" })),
        p("pre", "font-size", "pre.size", Len, N(13.), N(14.)),
        p("pre", "line-height", "pre.line", Len, N(20.), N(22.)),
        p("pre", "color", "pre.color", Color, Tok("code_text"), Like("text_code")),
        p("pre", "background-color", "pre.bg", Color, Tok("code_bg"), Like("bg_overlay")),
        p("pre", "border-color", "pre.border", Color, Tok("code_border"), Like("line_border")),
        p("pre", "border-radius", "pre.radius", Len, N(6.), N(8.)),
        p(".line-numbers", "display", "pre.numbers", Display, B(true), B(true)),
        p(".line-numbers", "color", "pre.number-color", Color, Tok("code_line_number"), Like("text_caption")),
        p(".line-numbers", "background-color", "pre.gutter", Color, Tok("code_gutter"), Tok("code_gutter")),
        p("blockquote", "border-left-width", "quote.bar", Len, N(4.), N(2.)),
        p("blockquote", "border-left-color", "quote.bar-color", Color, Tok("quote_bar"), Tok("quote_bar")),
        p("blockquote", "padding-left", "quote.indent", Len, N(16.), N(14.)),
        p("blockquote", "color", "quote.color", Color, Inherit, Like("text_caption")),
        p("blockquote", "font-style", "quote.italic", Italic, B(false), B(false)),
        p("ul", "padding-left", "list.indent", Len, N(25.), N(25.)),
        p("ul li::marker", "color", "bullet.color", Color, Inherit, Like("primary")),
        p("ol li::marker", "color", "number.color", Color, Inherit, Like("primary")),
        p(".task", "width", "task.size", Len, N(17.), N(16.)),
        p(".task", "border-radius", "task.radius", Len, N(5.), N(4.)),
        p(".task", "border-color", "task.border", Color, Tok("todo_box"), Like("text")),
        p(".task:checked", "background-color", "task.checked", Color, Tok("primary"), Unused),
        p(".task:checked", "color", "task.check", Color, Rgb(0xffffff), Like("primary_500")),
        p(".task-done", "color", "done.color", Color, Tok("todo_done"), Tok("todo_done")),
        p(".task-done", "text-decoration", "done.strike", Strike, B(true), B(true)),
        p("hr", "border-top-style", "hr.style", LineStyle, Line(self::LineStyle::Dotted), Line(self::LineStyle::Solid)),
        p("hr", "border-top-width", "hr.width", Len, N(1.5), N(1.)),
        p("hr", "border-top-color", "hr.color", Color, Tok("separator_dots"), Like("line_divider")),
        p("table", "font-size", "table.size", Len, N(14.), N(14.)),
        p("table", "line-height", "table.line-height", Len, N(20.), N(22.)),
        p("table", "border-color", "table.line", Color, Tok("table_line"), Tok("table_line")),
        p("table", "border-radius", "table.radius", Len, N(0.), N(0.)),
        p("th", "background-color", "th.bg", Color, Tok("table_header"), Tok("table_header")),
        p(".callout", "border-radius", "callout.radius", Len, N(4.), N(8.)),
        p(".callout", "border-width", "callout.border", Len, N(1.), N(1.)),
        p(".callout", "padding-top", "callout.pad-y", Len, N(12.), N(16.)),
        p(".callout", "padding-left", "callout.pad-x", Len, N(14.), N(16.)),
    ]);
    // Code highlighting, in Prism's class names.
    for (sel, key, rgb) in [
        (".token.comment", "syntax.comment", 0x8d9096), (".token.keyword", "syntax.keyword", 0xb2565c), (".token.tag", "syntax.tag", 0xb2565c),
        (".token.string", "syntax.string", 0x89713a), (".token.number", "syntax.number", 0x9759b3), (".token.boolean", "syntax.literal", 0x9759b3),
        (".token.class-name", "syntax.type", 0x3878b1), (".token.attr-name", "syntax.attr", 0x3878b1), (".token.function", "syntax.function", 0x5f7e43),
    ] {
        v.push(p(sel, "color", key, Color, Rgb(rgb), Rgb(rgb)));
    }
    v
});

static BY_KEY: LazyLock<HashMap<&'static str, usize>> = LazyLock::new(|| PROPS.iter().enumerate().map(|(i, p)| (p.key.as_str(), i)).collect());

/// Values the feishu.css of 0.2.1 and earlier wrote for properties the feishu
/// base then ignored (it drew its own colours). A copy of that file made to edit
/// the theme still holds them: read as unset, so the copy keeps its look.
const FEISHU_UNDRAWN: &[(&str, &str)] = &[
    ("pre.color", "#4c4d50"), ("pre.bg", "#fbfbfb"), ("pre.border", "#eaebeb"), ("pre.number-color", "#c2c2c3"),
    ("task.border", "#00000038"), ("hr.color", "#1f222580"),
];

/// `--token-*` names the app no longer reads (`scrollbar_thumb`: every scrollbar is `design::scroll`'s).
const RETIRED: &[&str] = &["scrollbar_thumb"];

/// Selector spellings that mean the same element.
fn canon_sel(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    match s.as_str() {
        "body" | ".markdown" | ".editor" => ".page".into(),
        "b" => "strong".into(),
        "i" => "em".into(),
        ".inline-code" | "p code" | ":not(pre) > code" => "code".into(),
        ".code-block" | "pre code" => "pre".into(),
        ".quote" => "blockquote".into(),
        ".divider" => "hr".into(),
        "ul ::marker" | "ul li::marker" => "ul li::marker".into(),
        "ol ::marker" | "ol li::marker" => "ol li::marker".into(),
        "input[type=checkbox]" | "input[type=\"checkbox\"]" | ".todo" => ".task".into(),
        "input[type=checkbox]:checked" | "input[type=\"checkbox\"]:checked" | ".todo:checked" | ".task.checked" => ".task:checked".into(),
        ".todo-done" | ".task.done" => ".task-done".into(),
        "td" | "th, td" => "table".into(),
        _ => s,
    }
}

// ---- a parsed theme

#[derive(Clone, Debug)]
pub struct Style<F = String> {
    pub feishu: bool,
    pub tokens: Vec<Option<Hsla>>,
    values: HashMap<&'static str, Val<F>>,
    palette: HashMap<String, Hsla>,
}

#[derive(Clone, Debug)]
enum Val<F> { N(f32), C(Hsla), F(F), B(bool), Line(LineStyle), Inherit }

impl<F> Style<F> {
    pub fn plain(feishu: bool) -> Self { Self { feishu, tokens: vec![None; TOKENS.len()], values: HashMap::new(), palette: HashMap::new() } }
    pub fn def(&self, key: &str) -> Def {
        BY_KEY.get(key).map(|&i| if self.feishu { PROPS[i].feishu } else { PROPS[i].craft }).unwrap_or(Def::Unused)
    }
    pub fn num(&self, key: &str) -> f32 {
        match self.values.get(key) {
            Some(Val::N(n)) => *n,
            _ => match self.def(key) {
                Def::N(n) => n,
                // Unused by this base: fall back to the craft base's value.
                _ => BY_KEY.get(key).and_then(|&i| if let Def::N(n) = PROPS[i].craft { Some(n) } else { None }).unwrap_or(0.),
            },
        }
    }
    pub fn flag(&self, key: &str) -> bool {
        match self.values.get(key) {
            Some(Val::B(b)) => *b,
            _ => match self.def(key) { Def::B(b) => b, _ => BY_KEY.get(key).is_some_and(|&i| matches!(PROPS[i].craft, Def::B(true))) },
        }
    }
    pub fn font_override(&self, key: &str) -> Option<&F> {
        match self.values.get(key) {
            Some(Val::F(f)) => Some(f),
            _ => None,
        }
    }
    pub fn line(&self, key: &str) -> LineStyle {
        match self.values.get(key) {
            Some(Val::Line(l)) => *l,
            _ => match self.def(key) { Def::Line(l) => l, _ => LineStyle::Dotted },
        }
    }

    pub fn font_default(&self, key: &str) -> &'static str {
        match self.def(key) { Def::Family(f) => f, _ => SYSTEM }
    }

    pub fn raw_color(&self, key: &str) -> Option<Option<Hsla>> {
        match self.values.get(key) {
            Some(Val::C(c)) => Some(Some(*c)),
            Some(Val::Inherit) => Some(None),
            _ => None,
        }
    }

    pub fn raw_palette(&self, kind: &str, name: &str) -> Option<Hsla> {
        if self.palette.is_empty() { return None }
        self.palette.get(&format!("{kind}.{name}")).copied()
    }
}

impl Style {
    pub fn font(&self, key: &str) -> &str {
        self.font_override(key).map(String::as_str).unwrap_or_else(|| self.font_default(key))
    }
}

pub const BUNDLED: [(&str, &str); 4] = [
    ("craft", include_str!("../../../assets/themes/craft.css")),
    ("feishu", include_str!("../../../assets/themes/feishu.css")),
    ("notion", include_str!("../../../assets/themes/notion.css")),
    ("obsidian", include_str!("../../../assets/themes/obsidian.css")),
];

struct Rule { sels: Vec<String>, decls: Vec<(String, String)> }

/// `selectors { name: value; … }`, comments removed; at-rules skipped whole.
fn rules(css: &str) -> Vec<Rule> {
    let mut s = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        s.push_str(&rest[..i]);
        rest = rest[i + 2..].find("*/").map_or("", |j| &rest[i + 2 + j + 2..]);
    }
    s.push_str(rest);
    let chars: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let (mut i, mut start) = (0, 0);
    while i < chars.len() {
        if chars[i] != '{' { i += 1; continue }
        let sel: String = chars[start..i].iter().collect();
        let (mut depth, mut j) = (0, i);
        while j < chars.len() {
            match chars[j] { '{' => depth += 1, '}' => { depth -= 1; if depth == 0 { break } } _ => {} }
            j += 1;
        }
        let body: String = chars[i + 1..j.min(chars.len())].iter().collect();
        i = j + 1;
        start = i;
        let sel = sel.trim();
        if sel.starts_with('@') || body.contains('{') { continue }
        let mut decls = vec![];
        let (mut paren, mut quote, mut from) = (0, None::<char>, 0);
        for (k, ch) in body.char_indices() {
            match ch {
                '"' | '\'' if quote == Some(ch) => quote = None,
                '"' | '\'' if quote.is_none() => quote = Some(ch),
                '(' if quote.is_none() => paren += 1,
                ')' if quote.is_none() => paren -= 1,
                ';' if quote.is_none() && paren == 0 => { decls.push(&body[from..k]); from = k + 1; }
                _ => {}
            }
        }
        decls.push(&body[from..]);
        let decls = decls.into_iter().filter_map(|d| {
            let (n, v) = d.split_once(':')?;
            let v = v.trim().trim_end_matches("!important").trim();
            (!n.trim().is_empty() && !v.is_empty()).then(|| (n.trim().to_lowercase(), v.to_string()))
        }).collect();
        out.push(Rule { sels: sel.split(',').map(canon_sel).filter(|s| !s.is_empty()).collect(), decls });
    }
    out
}

/// `var(--x)` / `var(--x, fallback)`, recursively.
fn subst(v: &str, vars: &HashMap<String, String>, depth: u8) -> String {
    let Some(i) = v.find("var(") else { return v.to_string() };
    if depth > 8 || v.len() > 65536 { return String::new() }
    let open = i + 4;
    let (mut d, mut end) = (1, v.len());
    for (k, ch) in v[open..].char_indices() {
        match ch { '(' => d += 1, ')' => { d -= 1; if d == 0 { end = open + k; break } } _ => {} }
    }
    let inner = &v[open..end];
    let (name, fallback) = match inner.split_once(',') { Some((n, f)) => (n.trim(), Some(f.trim())), None => (inner.trim(), None) };
    let rep = vars.get(name).cloned().or(fallback.map(str::to_string)).unwrap_or_default();
    let rep = subst(&rep, vars, depth + 1);
    subst(&format!("{}{}{}", &v[..i], rep, &v[(end + 1).min(v.len())..]), vars, depth + 1)
}

fn unquote(s: &str) -> String { s.trim().trim_matches(|c| c == '"' || c == '\'').to_string() }

pub fn parse_color(v: &str) -> Option<Hsla> {
    let v = v.trim().to_lowercase();
    let rgba = |r: f32, g: f32, b: f32, a: f32| -> Hsla { Rgba { r: r / 255., g: g / 255., b: b / 255., a }.into() };
    match v.as_str() {
        "transparent" => return Some(rgba(0., 0., 0., 0.)),
        "white" => return Some(rgba(255., 255., 255., 1.)),
        "black" => return Some(rgba(0., 0., 0., 1.)),
        _ => {}
    }
    if let Some(h) = v.strip_prefix('#') {
        if !h.is_ascii() { return None }
        let x = |s: &str| u8::from_str_radix(s, 16).ok().map(f32::from);
        let c: Vec<char> = h.chars().collect();
        let d = |c: char| x(&c.to_string()).map(|n| n * 17.);
        return match c.len() {
            3 | 4 => Some(rgba(d(c[0])?, d(c[1])?, d(c[2])?, if c.len() == 4 { d(c[3])? / 255. } else { 1. })),
            6 | 8 => Some(rgba(x(&h[0..2])?, x(&h[2..4])?, x(&h[4..6])?, if c.len() == 8 { x(&h[6..8])? / 255. } else { 1. })),
            _ => None,
        };
    }
    let (f, inner) = v.split_once('(')?;
    let inner = inner.strip_suffix(')')?;
    let parts: Vec<&str> = inner.split([',', ' ', '/']).filter(|p| !p.is_empty()).collect();
    if parts.len() < 3 { return None }
    let alpha = |s: Option<&&str>| -> Option<f32> { match s { None => Some(1.), Some(s) => s.strip_suffix('%').map_or_else(|| s.parse().ok(), |p| p.parse::<f32>().ok().map(|n| n / 100.)) } };
    match f.trim() {
        "rgb" | "rgba" => {
            let ch = |s: &str| -> Option<f32> { s.strip_suffix('%').map_or_else(|| s.parse().ok(), |p| p.parse::<f32>().ok().map(|n| n * 2.55)) };
            Some(rgba(ch(parts[0])?, ch(parts[1])?, ch(parts[2])?, alpha(parts.get(3))?))
        }
        "hsl" | "hsla" => {
            let h: f32 = parts[0].trim_end_matches("deg").parse().ok()?;
            let s: f32 = parts[1].trim_end_matches('%').parse::<f32>().ok()? / 100.;
            let l: f32 = parts[2].trim_end_matches('%').parse::<f32>().ok()? / 100.;
            Some(Hsla { h: h.rem_euclid(360.) / 360., s: s.clamp(0., 1.), l: l.clamp(0., 1.), a: alpha(parts.get(3))?.clamp(0., 1.) })
        }
        _ => None,
    }
}

/// A length in pt: px / pt as written, `em` of `em`, `rem` of 16, `%` and
/// unitless numbers of `unitless` (line heights) when given.
fn parse_len(v: &str, em: f32, unitless: Option<f32>) -> Option<f32> {
    let v = v.trim().to_lowercase();
    let num = |s: &str| s.trim().parse::<f32>().ok();
    if let Some(n) = v.strip_suffix("px").or_else(|| v.strip_suffix("pt")) { return num(n) }
    if let Some(n) = v.strip_suffix("rem") { return num(n).map(|n| n * 16.) }
    if let Some(n) = v.strip_suffix("em") { return num(n).map(|n| n * em) }
    if let Some(n) = v.strip_suffix('%') { return num(n).map(|n| n / 100. * unitless.unwrap_or(em)) }
    if v == "0" { return Some(0.) }
    num(&v).and_then(|n| unitless.map(|u| n * u))
}

fn parse_weight(v: &str) -> Option<f32> {
    match v.trim() { "normal" => Some(400.), "bold" => Some(700.), n => n.parse().ok().filter(|n| (1. ..=1000.).contains(n)) }
}

/// The first usable family of a `font-family` list.
fn parse_font<'a>(v: &str, fonts: &mut dyn FnMut() -> &'a [String]) -> Option<String> {
    for f in v.split(',').map(unquote) {
        let alias = match f.to_lowercase().as_str() {
            "system-ui" | "-apple-system" | "blinkmacsystemfont" | "ui-sans-serif" | "sans-serif" => Some(SYSTEM),
            "ui-monospace" | "monospace" | "sfmono-regular" | "sf mono" => Some(SYSTEM_MONO),
            "ui-serif" | "serif" => Some("Times New Roman"),
            _ => None,
        };
        if let Some(a) = alias { return Some(a.to_owned()) }
        if f.starts_with('.') { return Some(f); }
        let fonts = fonts();
        if fonts.is_empty() || fonts.iter().any(|x| x.eq_ignore_ascii_case(&f)) {
            return Some(f);
        }
    }
    None
}

/// A border shorthand → (width, style, colour).
fn border(v: &str) -> (Option<String>, Option<&'static str>, Option<String>) {
    let (mut w, mut s, mut c) = (None, None, None);
    let mut parts = vec![];
    let (mut depth, mut cur) = (0, String::new());
    for ch in v.chars() {
        match ch {
            '(' => { depth += 1; cur.push(ch) }
            ')' => { depth -= 1; cur.push(ch) }
            ' ' if depth == 0 => { if !cur.is_empty() { parts.push(std::mem::take(&mut cur)) } }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() { parts.push(cur) }
    for p in parts {
        match p.as_str() {
            "solid" => s = Some("solid"),
            "dotted" => s = Some("dotted"),
            "dashed" => s = Some("dashed"),
            "none" => w = Some("0".into()),
            p if p.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.') => w = Some(p.to_string()),
            p => c = Some(p.to_string()),
        }
    }
    (w, s, c)
}

pub struct Meta { pub name: Option<String>, pub name_en: Option<String>, pub author: Option<String>, pub description: Option<String> }

pub fn palette_names(kind: &str) -> Vec<&'static str> {
    match kind {
        "color" | "border" => fdl_document::palette::HUES.to_vec(),
        "highlight" => fdl_document::palette::BG_COLORS.iter().flatten().copied().collect(),
        _ => fdl_document::palette::CALLOUT_BG_COLORS.iter().flatten().copied().collect(),
    }
}

/// Parse a stylesheet. Rules the app doesn't know become warnings; only an
/// unknown base fails.
pub fn parse(css: &str, fonts: &[String]) -> Result<(Style, Meta, Vec<String>), String> {
    parse_with_fonts(css, &mut || fonts, |font| font, ParseLabels {
        no_rules: "No theme rules found",
        dark_derived: "the dark look is worked out from the light colours; a theme can't set its own",
        base_unused: "unused by the feishu base",
    })
}

pub struct ParseLabels<'a> {
    pub no_rules: &'a str,
    pub dark_derived: &'a str,
    pub base_unused: &'a str,
}

pub fn parse_with_fonts<'a, F>(css: &str, fonts: &mut dyn FnMut() -> &'a [String], store_font: impl Fn(String) -> F, labels: ParseLabels<'_>) -> Result<(Style<F>, Meta, Vec<String>), String> {
    let rules = rules(css);
    if rules.is_empty() { return Err(labels.no_rules.into()) }
    let mut vars: HashMap<String, String> = HashMap::new();
    for r in rules.iter().filter(|r| r.sels.iter().any(|s| s == ":root")) {
        for (n, v) in &r.decls {
            if n.starts_with("--") { vars.insert(n.clone(), v.clone()); }
        }
    }
    let var = |n: &str| vars.get(n).map(|v| unquote(&subst(v, &vars, 0)));
    let feishu = match var("--theme-base").as_deref() { None | Some("craft") => false, Some("feishu") => true, Some(b) => return Err(format!("--theme-base: {b}")) };
    let meta = Meta { name: var("--theme-name"), name_en: var("--theme-name-en"), author: var("--theme-author"), description: var("--theme-description") };
    let mut st = Style::plain(feishu);
    let mut warn = vec![];
    // At-rules are skipped whole; a `@media (prefers-color-scheme: dark)` block is the one people
    // write, and it never applies: the dark look is worked out from the light colours. Say so.
    if css.contains("@media") {
        warn.push(format!("@media … — {}", labels.dark_derived));
    }
    for (n, v) in &vars {
        let v = subst(v, &vars, 0);
        for kind in ["color", "background", "callout", "highlight", "border"] {
            if let Some(name) = n.strip_prefix(&format!("--{kind}-")).filter(|name| palette_names(kind).contains(name)) {
                match parse_color(&v) { Some(c) => { st.palette.insert(format!("{kind}.{name}"), c); } None => warn.push(format!("{n}: {v}")) }
            }
        }
        if let Some(t) = n.strip_prefix("--token-") {
            let t = t.replace('-', "_");
            // tokens the app no longer reads: older files that set them load without a warning
            if RETIRED.contains(&t.as_str()) { continue }
            match (TOKENS.iter().position(|x| *x == t), parse_color(&v)) {
                (Some(i), Some(c)) => st.tokens[i] = Some(c),
                _ => warn.push(format!("{n}: {v}")),
            }
        }
    }
    // Declarations in order (later wins); lengths are resolved against the
    // element's font size once all sizes are known.
    let mut raw: Vec<(&'static Prop, String)> = vec![];
    for r in &rules {
        for sel in &r.sels {
            if sel == ":root" { continue }
            for (n, v) in &r.decls {
                let v = subst(v, &vars, 0);
                let mut set = |prop: &str, val: String| {
                    let targets: Vec<&str> = if sel == "li::marker" { vec!["ul li::marker", "ol li::marker"] } else { vec![sel.as_str()] };
                    let mut hit = false;
                    for t in targets {
                        if let Some(p) = PROPS.iter().find(|p| p.sel == t && p.prop == prop) { raw.push((p, val.clone())); hit = true; }
                    }
                    if !hit { warn.push(format!("{sel} {{ {prop} }}")) }
                };
                match n.as_str() {
                    "border-left" | "border-top" | "border" => {
                        let side = if n == "border" && sel == "hr" { "border-top" } else { n.as_str() };
                        let (w, s, c) = border(&v);
                        if let Some(w) = w { set(&format!("{side}-width"), w) }
                        if let Some(s) = s.filter(|_| side == "border-top") { set("border-top-style", s.into()) }
                        if let Some(c) = c { set(&format!("{side}-color"), c) }
                    }
                    "background" => set("background-color", v),
                    "padding" => {
                        let p: Vec<&str> = v.split_whitespace().collect();
                        if p.is_empty() { continue }
                        let (top, left) = match p.len() { 1 => (p[0], p[0]), 2 | 3 => (p[0], p[1]), _ => (p[0], p[3]) };
                        set("padding-top", top.into());
                        set("padding-left", left.into());
                    }
                    "height" if sel == ".task" => set("width", v),
                    "text-decoration" | "text-decoration-line" => {
                        let mut parts = v.split_whitespace();
                        let first = parts.next().unwrap_or("").to_string();
                        let rest: Vec<&str> = parts.collect();
                        set("text-decoration", first);
                        if !rest.is_empty() && sel == "a" { set("text-decoration-color", rest.join(" ")) }
                    }
                    "border-style" if sel == "hr" => set("border-top-style", v),
                    "border-width" if sel == "hr" => set("border-top-width", v),
                    "border-color" if sel == "hr" => set("border-top-color", v),
                    _ => set(n, v),
                }
            }
        }
    }
    let base = Style::<F>::plain(feishu);
    let last = |key: &str| raw.iter().rev().find(|(p, _)| p.key == key).map(|(_, v)| v.clone());
    let body = last("page.size").and_then(|v| parse_len(&v, 16., None)).unwrap_or_else(|| base.num("page.size"));
    let size_of = |el: &str| -> f32 {
        let key = format!("{el}.size");
        last(&key).and_then(|v| parse_len(&v, body, None)).unwrap_or_else(|| base.num(&key))
    };
    for (p, v) in &raw {
        let el = p.key.split('.').next().unwrap_or("");
        let em = match el { "page" | "p" | "list" | "quote" | "task" | "code" | "callout" | "hr" | "strong" | "em" | "a" | "done" | "bullet" | "number" | "selection" | "th" => body, e => size_of(e) };
        let unitless = (p.prop == "line-height").then_some(em);
        let val = match p.kind {
            Kind::Len => parse_len(v, if p.prop == "font-size" { body } else { em }, unitless).filter(|n| (0. ..2000.).contains(n)).map(Val::N),
            Kind::Weight => parse_weight(v).map(Val::N),
            Kind::Color if matches!(v.trim().to_lowercase().as_str(), "inherit" | "currentcolor") => Some(Val::Inherit),
            Kind::Color => parse_color(v).map(Val::C),
            Kind::Font => parse_font(v, fonts).map(&store_font).map(Val::F),
            Kind::Underline => match v.trim() { "underline" => Some(Val::B(true)), "none" => Some(Val::B(false)), _ => None },
            Kind::Strike => match v.trim() { "line-through" => Some(Val::B(true)), "none" => Some(Val::B(false)), _ => None },
            Kind::Display => match v.trim() { "none" => Some(Val::B(false)), "block" | "inline" | "flex" => Some(Val::B(true)), _ => None },
            Kind::Italic => match v.trim() { "italic" | "oblique" => Some(Val::B(true)), "normal" => Some(Val::B(false)), _ => None },
            Kind::LineStyle => match v.trim() { "dotted" => Some(Val::Line(LineStyle::Dotted)), "solid" => Some(Val::Line(LineStyle::Solid)), "dashed" => Some(Val::Line(LineStyle::Dashed)), _ => None },
        };
        let Some(val) = val else { warn.push(format!("{} {{ {}: {v} }}", p.sel, p.prop)); continue };
        let def = if feishu { p.feishu } else { p.craft };
        // A full copy of the older feishu.css carries these values, which that base never drew.
        if feishu && FEISHU_UNDRAWN.iter().any(|(k, old)| *k == p.key && v.trim().eq_ignore_ascii_case(old)) { continue }
        if matches!(def, Def::Unused) {
            warn.push(format!("{} {{ {} }} — {}", p.sel, p.prop, labels.base_unused));
            continue;
        }
        // A colour property backed by a token sets the token too.
        if let (Def::Tok(t), Val::C(c)) = (def, &val) {
            st.tokens[TOKENS.iter().position(|x| *x == t).unwrap()] = Some(*c);
        }
        st.values.insert(p.key.as_str(), val);
    }
    warn.sort();
    warn.dedup();
    Ok((st, meta, warn))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_themes_are_complete_and_clean() {
        for (id, css) in BUNDLED {
            let (_, m, warn) = parse(css, &[]).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(m.name.is_some(), "{id}: name");
            assert!(warn.is_empty(), "{id}: {warn:?}");
            let feishu = id == "feishu";
            let rules = rules(css);
            for p in PROPS.iter().filter(|p| !matches!(if feishu { p.feishu } else { p.craft }, Def::Unused)) {
                assert!(rules.iter().any(|r| r.sels.iter().any(|s| s == p.sel) && r.decls.iter().any(|(n, _)| n == p.prop)), "{id} lacks {} {{ {} }}", p.sel, p.prop);
            }
        }
    }

}
