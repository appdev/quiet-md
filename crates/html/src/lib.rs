//! Document blocks and styles for printing and web sharing.
pub mod color;
pub mod highlight;
pub mod math;
pub mod theme;
mod web;

pub use web::reader;
use color::Hsla;
use fdl_document::{docxml, markdown, model::*, numbering, paste, table::TableRef, whiteboard::Board};
use theme::{Kind, LineStyle, PROPS};
use std::fmt::Write;

pub trait Appearance {
    fn feishu(&self) -> bool;
    fn num(&self, key: &str) -> f32;
    fn color(&self, key: &str) -> Option<Hsla>;
    fn font(&self, key: &str) -> &str;
    fn doc_font(&self, key: &str) -> &str;
    fn len(&self, value: f32) -> f32;
    fn flag(&self, key: &str) -> bool;
    fn line(&self, key: &str) -> LineStyle;
    fn named(&self, kind: &str, name: &str) -> Option<Hsla>;
    fn callout_border(&self, name: &str) -> Option<Hsla>;
    fn syntax(&self, key: &str) -> Hsla { self.color(key).unwrap_or_else(|| color::hex(0x8d9096)) }
}

/// The asset resolver accepts an image (empty name), a named attachment, or a link (no name).
pub type Link<'a> = dyn Fn(&str, Option<&str>) -> Option<String> + 'a;

/// Local assets that the application supplies for printing.
pub struct PrintAssets<'a> {
    pub table: &'a dyn Fn(&TableRef) -> Vec<Vec<String>>,
    pub board: &'a dyn Fn(&Board) -> String,
}

pub struct Labels<'a> {
    pub image: &'a str,
    pub image_unavailable: &'a str,
    pub countdown: [&'a str; 4],
}

pub struct Options<'a> {
    pub sub_pages: &'a [String],
    pub style: &'a dyn Appearance,
    pub base: &'a dyn Appearance,
    pub print_assets: Option<PrintAssets<'a>>,
    pub link: &'a Link<'a>,
    pub labels: Labels<'a>,
    pub now_ms: u64,
}

/// The page's look, drawn from the craft base. `$key:value$` is a value a theme
/// sets (`themes::PROPS` keys; `key|fallback` names what stands in when the theme
/// leaves it unset): it stays as written while the theme and 文档字体 / 正文字号
/// give what craft gives, so a craft document exports as it always has.
#[doc(hidden)]
pub const CSS: &str = r#"
* { box-sizing: border-box; }
html { -webkit-print-color-adjust: exact; print-color-adjust: exact; }
body { margin: 0; color: $page.color:#1f2225$; font: $page.size:15px$/$page.line:22px$ $page.font:-apple-system, "SF Pro Text", "PingFang SC", sans-serif$; word-wrap: break-word; }
.cover { height: 200px; margin-bottom: 24px; background-size: cover; background-position: center; border-radius: 12px; }
.icon { font-size: 48px; line-height: 56px; margin-bottom: 8px; }
h1.title { font-size: $title.size:21px$; line-height: $title.line:27px$; font-weight: $title.weight:700$; margin: 0 0 16px; padding-bottom: 16px; border-bottom: 1px solid rgba(0,0,0,0.045); }
.b { margin: $p.gap:13px$ 0; min-height: $page.line:22px$; }
.h { font-weight: 600; }
.h1 { font-size: $h1.size:21px$; line-height: $h1.line:27px$; font-weight: $h1.weight:700$; margin-top: $h1.mt:48px$; margin-bottom: $h1.mb:16px$; }
.h2 { font-size: $h2.size:19px$; line-height: $h2.line:25px$; font-weight: $h2.weight:700$; margin-top: $h2.mt:36px$; margin-bottom: $h2.mb:16px$; }
.h3 { font-size: $h3.size:18px$; line-height: $h3.line:24px$; margin-top: $h3.mt:28px$; margin-bottom: $h3.mb:12px$; }
.h4 { font-size: $h4.size:16px$; line-height: $h4.line:25px$; margin-top: $h4.mt:16px$; margin-bottom: $h4.mb:16px$; }
.h5, .h6, .h7, .h8, .h9 { font-size: $h5.size:15px$; margin-top: $h5.mt:13px$; }
.hn { margin-right: 6px; color: #737477; }
.li { display: flex; margin: $p.gap:13px$ 0; }
.mk { flex: none; min-width: 18px; margin-right: 6px; color: $number.color|inherit:#1f2225$; white-space: nowrap; }
.dot { flex: none; width: 24px; display: flex; padding-left: 5px; align-items: center; height: $page.line:22px$; }
.dot i { display: block; width: 5px; height: 5px; border-radius: 50%; background: $bullet.color|page.color:#1f2225$; }
.dot i.d1 { background: none; border: 1px solid $bullet.color|page.color:#1f2225$; }
.dot i.d2 { border-radius: 1px; width: 4.5px; height: 4.5px; }
.box { flex: none; width: $task.size:17px$; height: $task.size:17px$; margin: 2.5px 8px 0 0; border: 1px solid $task.border|page.color:rgba(0,0,0,0.22)$; border-radius: $task.radius:5px$; }
.box.on { background: $task.checked|transparent:#3a85f7$; border-color: $task.checked|task.border:#3a85f7$; position: relative; }
.box.on::after { content: ""; position: absolute; left: 5px; top: 2px; width: 4px; height: 8px; border: solid $task.check|currentColor:#fff$; border-width: 0 2px 2px 0; transform: rotate(45deg); }
.done { color: $done.color|inherit:rgba(31,34,37,0.5)$; text-decoration: $done.strike:line-through$; }
.lb { flex: 1; min-width: 0; }
.lb > .li:first-child, .lb > .b:first-child { margin-top: 0; }
.kids { padding-left: $list.indent:25px$; }
.quote { border-left: $quote.bar:4px$ solid $quote.bar-color|page.color:rgba(31,34,37,0.82)$; padding-left: $quote.indent:12px$; margin: $p.gap:13px$ 0; }
.callout { display: flex; border: $callout.border:1px$ solid; border-radius: $callout.radius:4px$; padding: $callout.pad-y:12px$ $callout.pad-x:14px$; margin: 16px 0; }
.callout .em { flex: none; width: 22px; margin-right: 10px; font-size: 18px; }
.callout .cb { flex: 1; min-width: 0; }
.callout .cb > :first-child { margin-top: 0; } .callout .cb > :last-child { margin-bottom: 0; }
pre { margin: 16px 0; padding: 12px 16px; background: $pre.bg|transparent:#fbfbfb$; border: 1px solid $pre.border|transparent:#eaebeb$; border-radius: $pre.radius:6px$; font: $pre.size:13px$/$pre.line:20px$ $pre.font:ui-monospace, "SF Mono", Menlo, monospace$; color: $pre.color|inherit:#4c4d50$; white-space: pre-wrap; word-break: break-all; }
.cap { margin-top: -8px; margin-bottom: $p.gap:13px$; font-size: 13px; line-height: 20px; font-weight: 300; color: #7e8287; text-align: center; }
.lang { font-size: 12px; color: #737477; margin-bottom: 6px; font-family: -apple-system, "PingFang SC", sans-serif; }
hr { border: none; height: 2px; margin: 11px 0; background: radial-gradient(circle, rgba(31,34,37,0.5) 0.75px, transparent 1px) 0 0 / 5px 2px repeat-x; }
.img { margin: $p.gap:13px$ 0; }
.board { margin: $p.gap:13px$ 0; text-align: center; } .board svg { max-width: 100%; height: auto; vertical-align: top; }
.img img { max-width: 100%; vertical-align: top; border-radius: 5px; }
.img .cap { margin-top: 6px; }
.crop { display: inline-block; overflow: hidden; max-width: 100%; vertical-align: top; border-radius: 5px; }
.crop img { max-width: none; border-radius: 0; }
table { border-collapse: separate; border-spacing: 0; margin: 16px 0; table-layout: fixed; max-width: 100%; }
td, th { border-right: 1px solid $table.line|page.color:rgba(0,0,0,0.09)$; border-bottom: 1px solid $table.line|page.color:rgba(0,0,0,0.09)$; padding: 9px 10px; font-size: $table.size:14px$; line-height: $table.line-height:20px$; vertical-align: top; text-align: left; font-weight: normal; }
tr:first-child > * { border-top: 1px solid $table.line|page.color:rgba(0,0,0,0.09)$; }
tr > :first-child { border-left: 1px solid $table.line|page.color:rgba(0,0,0,0.09)$; }
tr:first-child > :first-child { border-top-left-radius: 5px; } tr:first-child > :last-child { border-top-right-radius: 5px; }
tr:last-child > :first-child { border-bottom-left-radius: 5px; } tr:last-child > :last-child { border-bottom-right-radius: 5px; }
td > .b, th > .b, td > .li, th > .li { margin: 0; min-height: $table.line-height:20px$; }
th { background: $th.bg|transparent:#f8f8f8$; }
.grid { display: flex; gap: 16px; margin: $p.gap:13px$ 0; }
.col { min-width: 0; }
.subpages { border: 1px solid rgba(0,0,0,0.08); border-radius: 5px; padding: 4px; margin: $p.gap:13px$ 0; }
.subpages div { padding: 4px 8px; font-size: 14px; line-height: 22px; }
.countdown { display: flex; justify-content: center; align-items: flex-start; padding: 20px 0 16px; margin: $p.gap:13px$ 0; border: 1px solid rgba(0,0,0,0.08); border-radius: 5px; color: var(--cd); }
.countdown span { display: flex; flex-direction: column; align-items: center; }
.countdown span b { min-width: 40px; padding: 0 6px; height: 52px; line-height: 52px; border-radius: 8px; background: var(--cd); color: #fff; font-size: 26px; text-align: center; }
.countdown span i { margin-top: 4px; font-style: normal; font-size: 13px; line-height: 20px; }
.countdown .sep { width: 16px; height: 54px; line-height: 46px; font-size: 28px; text-align: center; }
.raw { margin: $p.gap:13px$ 0; padding: 8px 12px; background: #f7f7f7; border-radius: 5px; color: #737477; font-size: 13px; }
code { font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 0.875em; background: $code.bg|transparent:#f8f8f8$; border: 1px solid $code.border|transparent:#e2e3e3$; border-radius: $code.radius:3px$; padding: 0 $code.pad:3.5px$; }
a { color: $a.color|inherit:#0f5492$; text-decoration: $a.underline:underline$; text-underline-offset: 2px; }
.mathb { margin: $p.gap:13px$ 0; text-align: center; }
.bgb { border-radius: 3px; margin: 0 -7px; padding: 9px 7px; }
"#;

pub fn page(doc: &Document, opts: &Options) -> String {
    let title = display_title(&doc.title.text);
    let sheet = sheet(opts.style, opts.base);
    let mut out = String::new();
    let _ = write!(out, "<!DOCTYPE html>\n<html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'; base-uri 'none'\"><title>{}</title><style>{sheet}</style></head><body>", esc(&title));
    if let Some(c) = &doc.cover
        && let Some(uri) = (opts.link)(&c.src, Some(""))
    {
        let _ = write!(out, "<div class=\"cover\" style=\"background-image:url('{uri}')\"></div>");
    }
    if let Some(i) = &doc.icon {
        let _ = write!(out, "<div class=\"icon\">{}</div>", esc(i));
    }
    let _ = write!(out, "<h1 class=\"title\">{}</h1>", esc(&title));
    let w = Writer::new(doc, opts);
    w.blocks(&doc.blocks, 0, &mut out);
    out.push_str("</body></html>\n");
    out
}

pub fn body(doc: &Document, opts: &Options<'_>) -> String {
    let mut out = String::from("<div class=\"qd\">");
    Writer::new(doc, opts).blocks(&doc.blocks, 0, &mut out);
    out.push_str("</div>");
    out
}

/// `sheet`'s rules inside `.qd`, what it gives the page (`body`) on `.qd` itself.
fn scoped(sheet: &str) -> String {
    let mut out = String::with_capacity(sheet.len() * 5 / 4);
    for rule in sheet.split_inclusive('}') {
        let Some((sel, body)) = rule.split_once('{') else { continue };
        let sel: Vec<String> = sel.split(',').map(str::trim).filter(|s| *s != "html")
            .map(|s| match s { "body" => ".qd".into(), "*" => ".qd *".into(), s => format!(".qd {s}") }).collect();
        if sel.is_empty() { continue }
        let _ = write!(out, "{}{{{}", sel.join(","), body.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    out
}

/// The stylesheet for theme `st` at the reader's 文档字体 and 正文字号: `CSS` with each
/// value the theme changes from craft's filled in, then what `CSS` doesn't set.
pub fn sheet(st: &dyn Appearance, base: &dyn Appearance) -> String {
    let v = Values { st, base };
    let mut out = String::with_capacity(CSS.len() + 512);
    let mut rest = CSS;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let (slot, after) = rest[i + 1..].split_once('$').unwrap_or((&rest[i + 1..], ""));
        let (key, literal) = slot.split_once(':').unwrap_or((slot, ""));
        out.push_str(&v.slot(key, literal).unwrap_or_else(|| literal.to_string()));
        rest = after;
    }
    out.push_str(rest);
    v.extra(&mut out);
    out
}

struct Values<'a> { st: &'a dyn Appearance, base: &'a dyn Appearance }

impl Values<'_> {
    /// What slot `key` (`key|fallback`) holds for this theme, `None` while it gives what craft gives.
    fn slot(&self, key: &str, literal: &str) -> Option<String> {
        let (key, fallback) = key.split_once('|').unwrap_or((key, "inherit"));
        let (st, base) = (self.st, self.base);
        let kind = PROPS.iter().find(|p| p.key == key).map(|p| p.kind)?;
        match kind {
            Kind::Color => {
                let c = st.color(key);
                if rgba8(c) == rgba8(base.color(key)) { return None }
                Some(match c { Some(c) => css(c), None => match fallback.contains('.') { true => st.color(fallback).map_or_else(|| "inherit".into(), css), false => fallback.into() } })
            }
            Kind::Font => {
                let f = if key == "pre.font" { st.font(key) } else { st.doc_font(key) };
                (f != base.font(key)).then(|| font_stack(f, key == "pre.font"))
            }
            Kind::Len | Kind::Weight => {
                // the title and headings are one scale: a theme that sizes any of them gives all of their metrics (feishu's
                // title is craft's 34, its h1 its own 26, and the page's 21px title came out smaller than the h1)
                let scale = key.starts_with("title.") || key.starts_with('h') && key[1..].starts_with(|c: char| c.is_ascii_digit());
                let own = st.num(key) != base.num(key) || scale && ["title.size", "h1.size", "h2.size", "h3.size", "h4.size", "h5.size"].iter().any(|k| st.num(k) != base.num(k));
                let lit = literal.strip_suffix("px").and_then(|n| n.parse::<f32>().ok());
                // a type metric keeps the page's own size until the theme changes it, and follows 正文字号 like the note
                let n = match lit {
                    Some(lit) if scaled(key) => st.len(if own { st.num(key) } else { lit }),
                    _ if own => st.num(key),
                    _ => return None,
                };
                if !own && Some(n) == lit { return None }
                Some(if literal.ends_with("px") { format!("{}px", css_num(n)) } else { css_num(n) })
            }
            Kind::Strike => (st.flag(key) != base.flag(key)).then(|| if st.flag(key) { "line-through" } else { "none" }.into()),
            Kind::Underline => (st.flag(key) != base.flag(key)).then(|| if st.flag(key) { "underline" } else { "none" }.into()),
            _ => None,
        }
    }

    /// Values `CSS` leaves to the browser (or sets once for every level), written out where the theme or the reader's settings differ from craft's.
    fn extra(&self, out: &mut String) {
        let (st, base) = (self.st, self.base);
        let len = |k: &str| st.len(st.num(k));
        let body = st.doc_font("page.font");
        if rgba8(st.color("page.bg")) != rgba8(base.color("page.bg")) && let Some(c) = st.color("page.bg") {
            let _ = write!(out, "body{{background:{}}}", css(c));
        }
        let mut rule = |sel: &str, decls: Vec<(&str, Option<String>)>| {
            let decls: Vec<_> = decls.into_iter().filter_map(|(p, v)| v.map(|v| format!("{p}:{v}"))).collect();
            if !decls.is_empty() { let _ = write!(out, "{sel}{{{}}}", decls.join(";")); }
        };
        let font = |k: &str| { let f = st.doc_font(k); (f != body).then(|| font_stack(f, false)) };
        let color = |k: &str| st.color(k).filter(|c| rgba8(Some(*c)) != rgba8(base.color(k))).map(css);
        rule("h1.title", vec![("font-family", font("title.font")), ("color", color("title.color"))]);
        for l in 1..=9 {
            let h = |p: &str| format!("h{l}.{p}");
            // `.h5` sets h5 … h9 together, and h3 … h9 take `.h`'s weight: a level that differs is written on its own
            let differs = |p: &str, n: f32| (l > 5 && st.num(&h(p)) != st.num(&format!("h5.{p}"))).then(|| format!("{}px", css_num(n)));
            let weight = (l > 2 && st.num(&h("weight")) != base.num(&h("weight"))).then(|| css_num(st.num(&h("weight"))));
            let line = (l >= 5 && len(&h("line")) != len("page.line")).then(|| format!("{}px", css_num(len(&h("line")))));
            rule(&format!(".h{l}"), vec![
                ("font-family", font(&h("font"))), ("color", color(&h("color"))), ("font-weight", weight), ("line-height", line),
                ("font-size", differs("size", len(&h("size")))), ("margin-top", differs("mt", st.num(&h("mt")))),
                ("margin-bottom", (l >= 5 && st.num(&h("mb")) != st.num("p.gap")).then(|| format!("{}px", css_num(st.num(&h("mb")))))),
            ]);
        }
        rule("strong", vec![("font-weight", (st.num("strong.weight") != 700.).then(|| css_num(st.num("strong.weight")))), ("color", color("strong.color"))]);
        rule("em", vec![("color", color("em.color"))]);
        rule("code", vec![("color", color("code.color"))]);
        rule("a", vec![("text-decoration-color", color("a.underline-color"))]);
        rule(".quote", vec![("color", color("quote.color")), ("font-style", st.flag("quote.italic").then(|| "italic".into()))]);
        let hr = |s: &dyn Appearance| (s.line("hr.style"), s.num("hr.width"), rgba8(s.color("hr.color")));
        if hr(st) != hr(base) {
            let style = match st.line("hr.style") { LineStyle::Dotted => "dotted", LineStyle::Solid => "solid", LineStyle::Dashed => "dashed" };
            let c = st.color("hr.color").or(st.color("page.color")).map(css).unwrap_or_default();
            let _ = write!(out, "hr{{height:0;background:none;border-top:{}px {style} {c}}}", css_num(st.num("hr.width")));
        }
    }
}

/// A colour as a theme file writes it (8 bits a channel), to compare.
fn rgba8(c: Option<Hsla>) -> Option<[u8; 4]> { c.map(|c| { let c = c.to_rgb(); [c.r, c.g, c.b, c.a].map(|v| (v * 255.).round() as u8) }) }

/// Type metrics, which 正文字号 scales.
fn scaled(key: &str) -> bool { key.ends_with(".size") && key != "task.size" || key.ends_with(".line") || key == "table.line-height" }

/// Family `f` with fallbacks for what it lacks (CJK, or a monospace face).
fn font_stack(f: &str, mono: bool) -> String {
    let fallback = if mono { "ui-monospace, Menlo, monospace" } else { "-apple-system, \"PingFang SC\", sans-serif" };
    match f {
        theme::SYSTEM => fallback.into(),
        ".AppleSystemUIFontMonospaced" => "ui-monospace, \"SF Mono\", Menlo, monospace".into(),
        _ => format!("{}, {fallback}", css_font(f)),
    }
}

struct Writer<'a> {
    opts: &'a Options<'a>,
    headings: rustc_hash::FxHashMap<BlockId, String>,
    anchors: rustc_hash::FxHashMap<BlockId, String>,
    legacy_anchors: rustc_hash::FxHashMap<BlockId, String>,
}

impl<'a> Writer<'a> {
    fn new(doc: &Document, opts: &'a Options<'a>) -> Self {
        let headings = if opts.print_assets.is_none() { markdown::heading_anchors(doc) } else { Vec::new() };
        let mut taken: std::collections::HashSet<_> = headings.iter().map(|(_, _, slug)| slug.clone()).collect();
        let mut legacy_anchors = rustc_hash::FxHashMap::default();
        for (id, text, _) in &headings {
            // Links from the first reader separated punctuation with hyphens.
            let slug = text.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|word| !word.is_empty()).collect::<Vec<_>>().join("-");
            if !slug.is_empty() && taken.insert(slug.clone()) { legacy_anchors.insert(*id, slug); }
        }
        let anchors = headings.into_iter().filter(|(_, _, slug)| !slug.is_empty()).map(|(id, _, slug)| (id, slug)).collect();
        Self { opts, headings: numbering::heading_orders(&doc.blocks), anchors, legacy_anchors }
    }

    fn sharing(&self) -> bool { self.opts.print_assets.is_none() }

    fn blocks(&self, list: &[Block], depth: usize, out: &mut String) {
        for (i, b) in list.iter().enumerate() {
            self.block(b, list, i, depth, out);
        }
    }

    fn block(&self, b: &Block, siblings: &[Block], idx: usize, depth: usize, out: &mut String) {
        // A block background wraps the block and its children.
        match b.bg.as_ref().filter(|_| b.kind.takes_bg()).and_then(|c| self.opts.style.named("background", &c.0).map(|fill| (&c.0, fill))) {
            Some((name, fill)) => {
                if self.sharing() { let _ = write!(out, "<div class=\"bgb bg-{}\">", esc(name)); }
                else { let _ = write!(out, "<div class=\"bgb\" style=\"background:{}\">", css(fill)); }
                self.block_body(b, siblings, idx, depth, out);
                out.push_str("</div>");
            }
            None => self.block_body(b, siblings, idx, depth, out),
        }
    }

    fn block_body(&self, b: &Block, siblings: &[Block], idx: usize, depth: usize, out: &mut String) {
        let align = match b.align {
            Align::Left => "",
            Align::Center => " style=\"text-align:center\"",
            Align::Right => " style=\"text-align:right\"",
            Align::Justify => " style=\"text-align:justify\"",
        };
        match &b.kind {
            BlockKind::Text => {
                // A paragraph holding just a display equation.
                if let Some(src) = lone_equation(&b.text)
                    && math::is_block(&src)
                {
                    let _ = write!(out, "<div class=\"mathb\">{}</div>", math(&src));
                } else {
                    let _ = write!(out, "<div class=\"b\"{align}>{}</div>", self.inline(&b.text));
                }
                self.kids(b, depth, out);
            }
            BlockKind::Heading { level, .. } => {
                let n = self.headings.get(&b.id).map(|n| format!("<span class=\"hn\">{}</span>", esc(n))).unwrap_or_default();
                let id = self.anchors.get(&b.id).map(|id| format!(" id=\"{}\"", esc(id))).unwrap_or_default();
                if let Some(legacy) = self.legacy_anchors.get(&b.id) { let _ = write!(out, "<span id=\"{}\"></span>", esc(legacy)); }
                let _ = write!(out, "<div class=\"b h h{}\"{id}{align}>{n}{}</div>", level.clamp(&1, &9), self.inline(&b.text));
                self.kids(b, depth, out);
            }
            BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => {
                let (marker, body_class) = match b.kind {
                    BlockKind::Bullet => (format!("<span class=\"dot\"><i class=\"d{}\"></i></span>", depth % 3), ""),
                    BlockKind::Ordered { .. } => (
                        format!(
                            "<span class=\"mk\">{}</span>",
                            numbering::ordered_marker(numbering::ordered_number(siblings, idx), depth)
                        ),
                        "",
                    ),
                    BlockKind::Todo { done } => (format!("<span class=\"box{}\"></span>", if done { " on" } else { "" }), if done { " done" } else { "" }),
                    _ => unreachable!(),
                };
                let _ = write!(out, "<div class=\"li\">{marker}<div class=\"lb\"><div class=\"{}\"{align}>{}</div>", body_class.trim(), self.inline(&b.text));
                if !b.children.is_empty() {
                    out.push_str("<div>");
                    self.blocks(&b.children, depth + 1, out);
                    out.push_str("</div>");
                }
                out.push_str("</div></div>");
            }
            BlockKind::Code { lang, caption, .. } => {
                out.push_str("<pre>");
                if lang != "Plain Text" {
                    let _ = write!(out, "<div class=\"lang\">{}</div>", esc(lang));
                }
                out.push_str(&code(lang, &b.text.text, self.opts.style, self.sharing()));
                out.push_str("</pre>");
                if let Some(c) = caption.as_ref().filter(|c| !c.is_empty()) {
                    let _ = write!(out, "<div class=\"cap\">{}</div>", esc(c));
                }
            }
            BlockKind::Quote => {
                out.push_str("<div class=\"quote\">");
                self.blocks(&b.children, depth, out);
                out.push_str("</div>");
            }
            BlockKind::Callout { emoji, bg, border, text_color, .. } => {
                // no colour of its own: what the editor draws, the feishu base's light orange or craft's
                let st = self.opts.style;
                if self.sharing() {
                    let fill = bg.as_ref().filter(|c| st.named("callout", &c.0).is_some()).map_or("default", |c| c.0.as_str());
                    let edge = border.as_ref().filter(|c| st.callout_border(&c.0).is_some()).map_or("default", |c| c.0.as_str());
                    let edge = edge.strip_prefix("light-").or_else(|| edge.strip_prefix("medium-")).unwrap_or(edge);
                    let ink = text_color.as_ref().filter(|c| st.named("color", &c.0).is_some()).map_or(String::new(), |c| format!(" c-{}", esc(&c.0)));
                    let _ = write!(out, "<div class=\"callout co-{} cb-{}{ink}\"><span class=\"em\">{}</span><div class=\"cb\">", esc(fill), esc(edge), esc(emoji));
                } else {
                let (fill, line) = if st.feishu() { (st.named("callout", "light-orange"), st.callout_border("orange")) } else { (None, None) };
                let fill = bg.as_ref().and_then(|c| st.named("callout", &c.0)).or(fill).unwrap_or(color::hex(crate::color::craft::O50));
                let line = border.as_ref().and_then(|c| st.callout_border(&c.0)).or(line).unwrap_or(color::hex(crate::color::craft::O200));
                let color = text_color.as_ref().and_then(|c| self.opts.style.named("color", &c.0)).map(|c| format!("color:{};", css(c))).unwrap_or_default();
                let _ = write!(
                    out,
                    "<div class=\"callout\" style=\"background:{};border-color:{};{color}\"><span class=\"em\">{}</span><div class=\"cb\">",
                    css(fill),
                    css(line),
                    esc(emoji)
                );
                }
                self.blocks(&b.children, depth, out);
                out.push_str("</div></div>");
            }
            BlockKind::Divider => out.push_str("<hr>"),
            BlockKind::Image { src, width, height, caption, crop, .. } => {
                if self.sharing() && paste::link_ok(src) {
                    // the page loads nothing from elsewhere: a picture on the web stays a link to it
                    let label = caption.as_deref().filter(|c| !c.is_empty()).unwrap_or(self.opts.labels.image);
                    let _ = write!(out, "<div class=\"b\"{align}><a href=\"{}\">{}</a></div>", esc(src), esc(label));
                    return;
                }
                let _ = write!(out, "<div class=\"img\"{align}>");
                let uri = (self.opts.link)(src, Some(""));
                match uri {
                    Some(uri) => {
                        let attrs = if self.sharing() { format!(" alt=\"{}\" loading=\"lazy\"", esc(caption.as_deref().unwrap_or(""))) } else { String::new() };
                        out.push_str(&image(&uri, *width, *height, *crop, &attrs));
                    }
                    None => {
                        let _ = write!(out, "<div class=\"raw\">{}</div>", esc(self.opts.labels.image_unavailable));
                    }
                }
                if let Some(c) = caption.as_ref().filter(|c| !c.is_empty()) {
                    let _ = write!(out, "<div class=\"cap\">{}</div>", esc(c));
                }
                out.push_str("</div>");
            }
            BlockKind::Table(t) => self.table(t, out),
            BlockKind::Grid => {
                out.push_str("<div class=\"grid\">");
                let total: f32 = b.children.iter().map(|c| if let BlockKind::Column { ratio } = c.kind { ratio } else { 1. }).sum::<f32>().max(0.01);
                for col in &b.children {
                    let ratio = if let BlockKind::Column { ratio } = col.kind { ratio } else { 1. };
                    let _ = write!(out, "<div class=\"col\" style=\"flex:{:.4} 1 0\">", ratio / total);
                    self.blocks(&col.children, depth, out);
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            BlockKind::Column { .. } => self.blocks(&b.children, depth, out),
            BlockKind::File(f) => {
                let _ = write!(out, "<div class=\"b\"{align}>{}</div>", self.file(f));
            }
            // A 数据库 as a plain table of the view it shows.
            BlockKind::DataTable(t) => {
                let Some(assets) = &self.opts.print_assets else { return };
                let grid = (assets.table)(t);
                if !grid.is_empty() {
                    out.push_str("<table>");
                    for (i, row) in grid.iter().enumerate() {
                        out.push_str("<tr>");
                        for cell in row { let _ = write!(out, "<{0}>{1}</{0}>", if i == 0 { "th" } else { "td" }, esc(cell)); }
                        out.push_str("</tr>");
                    }
                    out.push_str("</table>");
                }
            }
            // A 画板 as an inline SVG of its scene (images inlined).
            BlockKind::Board(bd) => {
                if let Some(assets) = &self.opts.print_assets && !bd.elements.is_empty() {
                    let _ = write!(out, "<div class=\"board\">{}</div>", (assets.board)(bd));
                }
            }
            BlockKind::Countdown(c) => {
                // The add-on's face as of the export.
                let left = c.remaining(self.opts.now_ms);
                let parts = [(left / 86_400, self.opts.labels.countdown[0]), (left / 3600 % 24, self.opts.labels.countdown[1]), (left / 60 % 60, self.opts.labels.countdown[2]), (left % 60, self.opts.labels.countdown[3])];
                let _ = write!(out, "<div class=\"countdown\" style=\"--cd:{}\">", esc(&if self.sharing() { theme::parse_color(&c.color).map(css).unwrap_or_else(|| "currentColor".into()) } else { c.color.clone() }));
                for (i, (v, unit)) in parts.iter().enumerate() {
                    if i > 0 {
                        out.push_str("<b class=\"sep\">:</b>");
                    }
                    let _ = write!(out, "<span><b>{v:02}</b><i>{unit}</i></span>");
                }
                out.push_str("</div>");
            }
            BlockKind::SubPageList => {
                out.push_str("<div class=\"subpages\">");
                for t in self.opts.sub_pages {
                    let _ = write!(out, "<div>📄 {}</div>", esc(&display_title(t)));
                }
                out.push_str("</div>");
            }
            BlockKind::Raw { xml, .. } => match docxml::raw_summary(xml) {
                (text, Some(link)) if paste::link_ok(&link) => {
                    let label = if text.is_empty() { &link } else { &text };
                    let _ = write!(out, "<div class=\"raw\"><a href=\"{}\">{}</a></div>", esc(&link), esc(label));
                }
                (text, _) if !text.is_empty() => {
                    let _ = write!(out, "<div class=\"raw\">{}</div>", esc(&text).replace('\n', "<br>"));
                }
                _ => {}
            },
        }
    }

    fn kids(&self, b: &Block, depth: usize, out: &mut String) {
        if b.children.is_empty() {
            return;
        }
        out.push_str("<div class=\"kids\">");
        self.blocks(&b.children, depth + 1, out);
        out.push_str("</div>");
    }

    fn table(&self, t: &Table, out: &mut String) {
        let total: f32 = t.col_widths.iter().sum();
        if self.sharing() {
            if let Some(caption) = &t.caption { let _ = write!(out, "<div class=\"cap\">{}</div>", esc(caption)); }
            out.push_str("<div class=\"table-scroll\">");
        }
        // a table nobody sized fills the page (`Table::fits`), its columns shared equally
        if t.fits() {
            let _ = write!(out, "<table style=\"width:100%\"><colgroup>");
            for _ in &t.col_widths {
                let _ = write!(out, "<col style=\"width:{:.4}%\">", 100. / t.ncols() as f32);
            }
        } else {
            let _ = write!(out, "<table style=\"width:{total:.0}px\"><colgroup>");
            for w in &t.col_widths {
                let _ = write!(out, "<col style=\"width:{w:.0}px\">");
            }
        }
        out.push_str("</colgroup>");
        for (r, row) in t.rows.iter().enumerate() {
            out.push_str("<tr>");
            for (c, cell) in row.iter().enumerate() {
                if cell.is_covered() {
                    continue;
                }
                let head = r < t.header_rows || (t.header_col && c == 0);
                let tag = if head { "th" } else { "td" };
                let mut style = String::new();
                let bg = cell.bg.as_ref().and_then(|b| self.opts.style.named("background", &b.0).map(|color| (&b.0, color)));
                if !self.sharing() && let Some((_, color)) = bg { let _ = write!(style, "background:{};", css(color)); }
                if let Some(v) = cell.valign.as_ref().filter(|v| matches!(v.as_str(), "top" | "center" | "middle" | "bottom")) {
                    let _ = write!(style, "vertical-align:{};", if v == "center" { "middle" } else { v.as_str() });
                }
                let _ = write!(out, "<{tag}");
                if self.sharing() && let Some((name, _)) = bg { let _ = write!(out, " class=\"bg-{}\"", esc(name)); }
                if cell.rowspan > 1 {
                    let _ = write!(out, " rowspan=\"{}\"", cell.rowspan);
                }
                if cell.colspan > 1 {
                    let _ = write!(out, " colspan=\"{}\"", cell.colspan);
                }
                if !style.is_empty() {
                    let _ = write!(out, " style=\"{style}\"");
                }
                out.push('>');
                self.blocks(&cell.blocks, 0, out);
                let _ = write!(out, "</{tag}>");
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>");
        if self.sharing() { out.push_str("</div>"); }
    }
}

fn image(uri: &str, width: Option<f32>, height: Option<f32>, crop: Option<[f32; 4]>, attrs: &str) -> String {
    let uri = esc(uri);
    match (crop, width, height) {
        (Some([l, t, r, b]), Some(w), Some(h)) if r > l && b > t => {
            let (fw, fh) = (w / (r - l), h / (b - t));
            format!(
                "<span class=\"crop\" style=\"width:{w:.0}px;height:{h:.0}px\"><img src=\"{uri}\"{attrs} style=\"width:{fw:.1}px;height:{fh:.1}px;margin-left:{:.1}px;margin-top:{:.1}px\"></span>",
                -l * fw,
                -t * fh
            )
        }
        _ => {
            let size = width.map(|w| format!(" style=\"width:{w:.0}px\"")).unwrap_or_default();
            format!("<img src=\"{uri}\"{attrs}{size}>")
        }
    }
}

fn code(lang: &str, text: &str, style: &dyn Appearance, sharing: bool) -> String {
    if lang == "Plain Text" {
        return esc(text);
    }
    let mut out = String::new();
    let mut at = 0;
    for (r, token) in highlight::spans(lang, text) {
        let key = highlight::key(token);
        let italic = token == highlight::Tok::Comment;
        if r.start < at || r.end > text.len() {
            continue;
        }
        out.push_str(&esc(&text[at..r.start]));
        if sharing {
            let _ = write!(out, "<span class=\"tk-{}\">{}</span>", &key[7..], esc(&text[r.clone()]));
        } else {
            let _ = write!(out, "<span style=\"color:{}{}\">{}</span>", css(style.syntax(key)), if italic { ";font-style:italic" } else { "" }, esc(&text[r.clone()]));
        }
        at = r.end;
    }
    out.push_str(&esc(&text[at..]));
    out
}

fn lone_equation(t: &RichText) -> Option<String> {
    match t.runs.as_slice() {
        [run] if t.text == "\u{fffc}" => run.marks.inline.as_ref().and_then(Inline::equation).map(str::to_string),
        _ => None,
    }
}

fn math(src: &str) -> String {
    math::mathml(src).unwrap_or_else(|| format!("<code>{}</code>", esc(src)))
}

impl Writer<'_> {
    fn inline(&self, t: &RichText) -> String { inline(t, self.opts.style, self.opts.link, self.sharing()) }

    /// A file's name, a link to it on a web share.
    fn file(&self, f: &FileBlock) -> String { file(f, self.opts.link) }
}

fn file(f: &FileBlock, link: &Link<'_>) -> String {
    let src = if f.src_kind == "path" { f.src.as_str() } else { "" };
    match link(src, Some(&f.name)) {
        Some(url) => format!("<a href=\"{}\">{}</a>", esc(&url), esc(&f.name)),
        None => esc(&f.name),
    }
}

pub fn inline(t: &RichText, theme_style: &dyn Appearance, link: &Link<'_>, sharing: bool) -> String {
    let mut out = String::new();
    for (r, m) in t.spans() {
        let s = &t.text[r];
        let mut x = match &m.inline {
            Some(Inline { kind: InlineKind::File(f), .. }) => s.chars().map(|_| file(f, link)).collect(),
            Some(Inline { kind: InlineKind::Footnote(id), .. }) => s.chars().map(|_| format!("<sup>{}</sup>", esc(id))).collect(),
            Some(obj) => match obj.equation() {
                Some(src) => s.chars().map(|_| math(src)).collect(),
                None => {
                    let (text, link) = docxml::raw_summary(&obj.xml);
                    let x = match link.filter(|l| matches!(obj.kind, InlineKind::Button(_)) && paste::link_ok(l)) {
                        Some(l) => format!("<a href=\"{}\">{}</a>", esc(&l), esc(&text)),
                        None => esc(&text),
                    };
                    s.chars().map(|_| x.clone()).collect()
                }
            },
            None => esc(s).replace('\n', "<br>"),
        };
        if x.is_empty() {
            continue;
        }
        if m.code {
            x = format!("<code>{x}</code>");
        }
        let mut style = String::new();
        for (name, kind, class, prop) in [
            (&m.text_color, "color", "c", "color"),
            (&m.bg_color, "highlight", "hl", "background"),
        ] {
            if let Some(name) = name && let Some(color) = theme_style.named(kind, &name.0) {
                if sharing { let _ = write!(style, " {class}-{}", esc(&name.0)); }
                else { let _ = write!(style, "{prop}:{};", css(color)); }
            }
        }
        if !style.is_empty() {
            let (attr, value) = if sharing { ("class", style.trim_start()) } else { ("style", style.as_str()) };
            x = format!("<span {attr}=\"{value}\">{x}</span>");
        }
        if m.underline {
            x = format!("<u>{x}</u>");
        }
        if m.strike {
            x = format!("<s>{x}</s>");
        }
        if m.italic {
            x = format!("<i>{x}</i>");
        }
        if m.bold {
            x = format!("<b>{x}</b>");
        }
        let url = m.link.as_deref().and_then(|url| link(url, None));
        if let Some(url) = url {
            x = format!("<a href=\"{}\">{x}</a>", esc(&url));
        }
        out.push_str(&x);
    }
    if out.is_empty() { "<br>".into() } else { out }
}

pub(crate) fn css(c: Hsla) -> String {
    let c = c.to_rgb();
    let (r, g, b) = ((c.r * 255.).round() as u8, (c.g * 255.).round() as u8, (c.b * 255.).round() as u8);
    if c.a >= 0.999 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("rgba({r},{g},{b},{:.3})", c.a) }
}

fn css_num(n: f32) -> String { format!("{}", (n * 100.).round() / 100.) }

fn css_font(f: &str) -> String {
    match f {
        ".SystemUIFont" => "system-ui, -apple-system, sans-serif".into(),
        ".AppleSystemUIFontMonospaced" => "ui-monospace, SFMono-Regular, Menlo, monospace".into(),
        _ => {
            let mut out = String::from("\"");
            for c in f.chars() {
                match c {
                    '\\' | '"' => { out.push('\\'); out.push(c); }
                    '<' => out.push_str("\\3c "),
                    c if c.is_control() || matches!(c, '{' | '}' | ';') => { let _ = write!(out, "\\{:x} ", c as u32); }
                    _ => out.push(c),
                }
            }
            out.push('"');
            out
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;").replace('`', "&#96;")
}
