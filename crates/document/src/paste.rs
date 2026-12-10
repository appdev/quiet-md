//! Clipboard import: HTML (other apps, web pages) and Markdown to DocxXML
//! blocks. Reading the pasteboard itself is `clipboard.rs`.

use crate::model::*;
use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};

pub fn html_to_blocks(html: &str) -> Vec<Block> {
    let Ok(dom) = html5ever::parse_document(RcDom::default(), Default::default()).from_utf8().read_from(&mut html.as_bytes()) else {
        return vec![];
    };
    let root = find(&dom.document, "body").unwrap_or_else(|| dom.document.clone());
    let mut out = vec![];
    container(&root, &Ctx::default(), &mut out);
    // Markdown typed into another app's rich text still converts (inline).
    if !has_class(&dom.document, "lark-doc") {
        reparse_markdown(&mut out);
    }
    out
}

fn has_class(n: &Handle, class: &str) -> bool {
    has_own_class(n, class) || n.children.borrow().iter().any(|c| has_class(c, class))
}

fn has_own_class(n: &Handle, class: &str) -> bool {
    attr(n, "class").is_some_and(|c| c.split_whitespace().any(|c| c == class))
}

/// A callout: colours snap to the nearest swatch, the emoji id
/// (`data-emoji-id`) to its character.
fn callout(n: &Handle, ctx: &Ctx) -> Block {
    let st = style(n);
    let get = |k: &str| st.iter().find(|(p, _)| p == k).and_then(|(_, v)| parse_color(v));
    let near = |c: (u8, u8, u8, f32), names: &mut dyn Iterator<Item = &str>, f: fn(&str) -> Option<crate::palette::Rgba>| {
        names
            .filter_map(|n| Some((n, f(n)?)))
            .min_by_key(|(_, p)| {
                let d = |a: u8, b: u8| (a as i32 - b as i32).pow(2);
                d(c.0, p.r) + d(c.1, p.g) + d(c.2, p.b)
            })
            .map(|(n, _)| ColorName(n.into()))
    };
    let bg = get("background-color").and_then(|c| near(c, &mut crate::palette::CALLOUT_BG_COLORS.iter().flatten().copied(), crate::palette::callout_bg));
    let border = get("border-color").and_then(|c| near(c, &mut crate::palette::HUES.iter().copied(), crate::palette::callout_border));
    let emoji = n
        .parent
        .take()
        .and_then(|w| {
            let p = w.upgrade();
            n.parent.set(Some(w));
            p
        })
        .and_then(|p| attr(&p, "data-emoji-id"))
        .and_then(|id| crate::emoji::by_id(&id))
        .unwrap_or("💡");
    let mut kids = vec![];
    container(n, ctx, &mut kids);
    if kids.is_empty() {
        kids.push(Block::text(""));
    }
    Block::new(BlockKind::Callout { emoji: emoji.into(), bg, border, text_color: None, md: None }, RichText::default()).with_children(kids)
}

/// Unmarked runs of text blocks are read as inline Markdown.
fn reparse_markdown(blocks: &mut [Block]) {
    for b in blocks {
        reparse_markdown(&mut b.children);
        if let BlockKind::Table(t) = &mut b.kind {
            for cell in t.rows.iter_mut().flatten() {
                reparse_markdown(&mut cell.blocks);
            }
        }
        if !b.kind.has_text() || matches!(b.kind, BlockKind::Code { .. }) {
            continue;
        }
        let mut out = RichText::default();
        for (r, m) in b.text.spans() {
            if *m == Marks::default() {
                out.append(&md_inline(&b.text.text[r]));
            } else {
                out.append(&b.text.slice(r));
            }
        }
        b.text = out;
    }
}

/// Content that never becomes document text.
const SKIP: &[&str] = &[
    "head", "title", "meta", "link", "style", "script", "noscript", "template", "iframe", "object", "embed", "video", "audio",
    "canvas", "svg", "math", "button", "select", "option", "textarea", "input", "map", "area", "source", "track",
];

/// Elements that break the inline flow (their content forms new paragraphs).
const BLOCK: &[&str] = &[
    "p", "div", "section", "article", "header", "footer", "main", "aside", "nav", "figure", "figcaption", "center", "address",
    "dl", "dt", "dd", "form", "fieldset", "legend", "details", "summary", "hgroup", "html", "body", "tbody", "thead", "tfoot", "tr",
    "td", "th", "caption",
];

#[derive(Clone, Default)]
struct Ctx {
    marks: Marks,
    align: Option<Align>,
}

fn tag(n: &Handle) -> Option<String> {
    match &n.data {
        NodeData::Element { name, .. } => Some(name.local.to_string().to_ascii_lowercase()),
        _ => None,
    }
}

fn attr(n: &Handle, key: &str) -> Option<String> {
    match &n.data {
        NodeData::Element { attrs, .. } => attrs.borrow().iter().find(|a| &*a.name.local == key).map(|a| a.value.to_string()),
        _ => None,
    }
}

fn find(n: &Handle, name: &str) -> Option<Handle> {
    if tag(n).as_deref() == Some(name) {
        return Some(n.clone());
    }
    n.children.borrow().iter().find_map(|c| find(c, name))
}

/// Whether all the text in `n` (white space aside) is inside a `<code>`.
fn all_in_code(n: &Handle) -> bool {
    let mut code = false;
    fn walk(n: &Handle, code: &mut bool) -> bool {
        n.children.borrow().iter().all(|c| match &c.data {
            NodeData::Text { contents } => contents.borrow().trim().is_empty(),
            NodeData::Element { .. } if tag(c).as_deref() == Some("code") => { *code = true; true }
            NodeData::Element { .. } => walk(c, code),
            _ => true,
        })
    }
    walk(n, &mut code) && code
}

/// The box a code editor puts its copy in: `white-space: pre` in a monospace face.
fn editor_code(st: &[(String, String)]) -> bool {
    let get = |k: &str| st.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let mono = get("font-family").is_some_and(|f| ["monospace", "menlo", "consolas", "monaco", "courier", "sf mono", "jetbrains mono", "fira code"].iter().any(|m| f.contains(m)));
    get("white-space") == Some("pre") && mono
}

/// Declarations of the inline `style` attribute, lowercased.
fn style(n: &Handle) -> Vec<(String, String)> {
    attr(n, "style")
        .unwrap_or_default()
        .split(';')
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            Some((k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase()))
        })
        .collect()
}

fn font_px(st: &[(String, String)]) -> Option<f32> {
    let v = &st.iter().find(|(k, _)| k == "font-size")?.1;
    if let Some(n) = v.strip_suffix("px") {
        return n.trim().parse().ok();
    }
    v.strip_suffix("pt").and_then(|n| n.trim().parse::<f32>().ok()).map(|pt| pt * 4. / 3.)
}

fn hidden(st: &[(String, String)]) -> bool {
    // `mso-list:Ignore`: Word's list marker, which the item kind stands for.
    st.iter().any(|(k, v)| (k == "display" && v.starts_with("none")) || (k == "visibility" && v == "hidden") || (k == "mso-list" && v == "ignore"))
}

/// Word's list paragraph (`mso-list:l0 level2 lfo1`): its level, from 1.
fn word_list_level(st: &[(String, String)]) -> Option<usize> {
    let v = &st.iter().find(|(k, _)| k == "mso-list")?.1;
    v.split_whitespace().find_map(|w| w.strip_prefix("level")?.parse().ok()).filter(|&l| l >= 1)
}

/// The text of Word's list marker (`1.`, `a)`, `一、`, `·`, `o`).
fn word_marker(n: &Handle) -> Option<String> {
    if style(n).iter().any(|(k, v)| k == "mso-list" && v == "ignore") {
        let mut s = String::new();
        raw_text(n, &mut s);
        return Some(s.trim().to_string());
    }
    n.children.borrow().iter().find_map(word_marker)
}

fn align_of(n: &Handle, st: &[(String, String)]) -> Option<Align> {
    let v = st.iter().find(|(k, _)| k == "text-align").map(|(_, v)| v.clone()).or_else(|| attr(n, "align"))?;
    match v.trim().to_ascii_lowercase().as_str() {
        "center" | "-webkit-center" => Some(Align::Center),
        "right" | "end" | "-webkit-right" => Some(Align::Right),
        "left" | "start" | "justify" => Some(Align::Left),
        _ => None,
    }
}

/// `ctx` with the marks an inline element and its style add.
fn inline_ctx(n: &Handle, t: &str, st: &[(String, String)], ctx: &Ctx) -> Ctx {
    let mut c = ctx.clone();
    let m = &mut c.marks;
    match t {
        "b" | "strong" => m.bold = true,
        "i" | "em" | "cite" | "dfn" | "var" => m.italic = true,
        "u" | "ins" => m.underline = true,
        "s" | "strike" | "del" => m.strike = true,
        "code" | "kbd" | "samp" | "tt" => m.code = true,
        "a" => {
            if let Some(h) = attr(n, "href").map(|h| h.trim().to_string()).filter(|h| link_ok(h)) {
                m.link = Some(h);
            }
        }
        _ => {}
    }
    for (k, v) in st {
        match k.as_str() {
            "font-weight" => {
                m.bold = match v.as_str() {
                    "bold" | "bolder" => true,
                    "normal" | "lighter" => false,
                    n => n.parse::<u32>().map_or(m.bold, |w| w >= 700),
                }
            }
            "font-style" => m.italic = v.starts_with("italic") || v.starts_with("oblique"),
            "text-decoration" | "text-decoration-line" => {
                m.underline |= v.contains("underline");
                m.strike |= v.contains("line-through");
            }
            // Only colors of the palette survive.
            "color" => {
                if let Some(n) = parse_color(v).and_then(palette_text) {
                    m.text_color = n;
                }
            }
            "background-color" | "background" => {
                if let Some(n) = parse_color(v).and_then(palette_bg) {
                    m.bg_color = n;
                }
            }
            _ => {}
        }
    }
    c
}

/// `#rgb`, `#rrggbb`, `rgb(…)` / `rgba(…)` → (r, g, b, alpha).
fn parse_color(v: &str) -> Option<(u8, u8, u8, f32)> {
    let v = v.trim().trim_end_matches("!important").trim();
    if let Some(h) = v.strip_prefix('#') {
        let x = |s: &str| u8::from_str_radix(s, 16).ok();
        return match h.len() {
            3 => {
                let d: Vec<u8> = h.chars().map(|c| x(&c.to_string()).map(|n| n * 17)).collect::<Option<_>>()?;
                Some((d[0], d[1], d[2], 1.))
            }
            6 => Some((x(&h[0..2])?, x(&h[2..4])?, x(&h[4..6])?, 1.)),
            _ => None,
        };
    }
    let inner = v.strip_prefix("rgba(").or_else(|| v.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<&str> = inner.split([',', ' ', '/']).filter(|p| !p.is_empty()).collect();
    let n = |i: usize| parts.get(i)?.trim().parse::<f32>().ok();
    Some((n(0)? as u8, n(1)? as u8, n(2)? as u8, parts.get(3).map_or(Some(1.), |_| n(3))?))
}

fn same(a: (u8, u8, u8, f32), b: (u8, u8, u8, f32)) -> bool {
    a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && (a.3 - b.3).abs() < 0.02
}

/// Some(None) is the default text color.
fn palette_text(c: (u8, u8, u8, f32)) -> Option<Option<ColorName>> {
    crate::palette::FONT_COLORS
        .iter()
        .find(|(_, v)| same(c, ((v >> 16) as u8, (v >> 8) as u8, *v as u8, 1.)))
        .map(|(n, _)| n.map(|n| ColorName(n.into())))
}

fn palette_bg(c: (u8, u8, u8, f32)) -> Option<Option<ColorName>> {
    if c.3 == 0. {
        return Some(None);
    }
    crate::palette::BG_COLORS
        .iter()
        .flatten()
        .find(|n| crate::palette::bg_color(n).is_some_and(|p| same(c, (p.r, p.g, p.b, p.a))))
        .map(|n| Some(ColorName(n.to_string())))
}

pub fn link_ok(h: &str) -> bool {
    let l = h.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "ftp://"].iter().any(|p| l.starts_with(p))
}

/// Relative Markdown file references, including fragments on the current page.
pub fn relative_link(s: &str) -> bool {
    !s.is_empty() && !s.contains([':', '\\']) && !s.starts_with('/') && !s.chars().any(char::is_control)
        && (s.starts_with(['.', '#']) || s.contains('/') || s.split('#').next().and_then(|p| std::path::Path::new(p).extension()).is_some())
}

thread_local! { static SHARE_DEPTH: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) }; }

struct ShareDepth(Option<u8>);
impl ShareDepth {
    fn enter() -> Option<Self> {
        SHARE_DEPTH.with(|current| match current.get() {
            Some(48..) => None,
            Some(n) => Some(Self(current.replace(Some(n + 1)))),
            None => Some(Self(None)),
        })
    }
    fn active() -> bool { SHARE_DEPTH.with(|depth| depth.get().is_some()) }
}
impl Drop for ShareDepth {
    fn drop(&mut self) { SHARE_DEPTH.with(|depth| depth.set(self.0)); }
}

pub(crate) fn with_share_attachments<T>(read: impl FnOnce() -> T) -> T {
    let _restore = ShareDepth(SHARE_DEPTH.with(|depth| depth.replace(Some(0))));
    read()
}

fn container(n: &Handle, ctx: &Ctx, out: &mut Vec<Block>) {
    let mut para = RichText::default();
    for c in n.children.borrow().iter() {
        node(c, ctx, out, &mut para);
    }
    flush(&mut para, ctx, out);
}

fn node(n: &Handle, ctx: &Ctx, out: &mut Vec<Block>, para: &mut RichText) {
    match &n.data {
        NodeData::Text { contents } => push_text(para, &contents.borrow(), &ctx.marks),
        NodeData::Element { .. } => {
            let t = tag(n).unwrap_or_default();
            let st = style(n);
            if SKIP.contains(&t.as_str()) || hidden(&st) {
                return;
            }
            let mut bctx = ctx.clone();
            if let Some(a) = align_of(n, &st) {
                bctx.align = Some(a);
            }
            match t.as_str() {
                "br" => {
                    trim_end_spaces(para);
                    para.push("\n", ctx.marks.clone());
                }
                // Superscript / subscript text is wrapped in parentheses.
                "sup" | "sub" => {
                    let c = inline_ctx(n, &t, &st, ctx);
                    para.push("(", c.marks.clone());
                    for ch in n.children.borrow().iter() {
                        node(ch, &c, out, para);
                    }
                    para.push(")", c.marks.clone());
                }
                "img" => {
                    flush(para, ctx, out);
                    out.extend(image(n));
                }
                "hr" => {
                    flush(para, ctx, out);
                    out.push(Block::new(BlockKind::Divider, RichText::default()));
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    flush(para, ctx, out);
                    let level = t[1..].parse().unwrap_or(1);
                    let mut kids = vec![];
                    container(n, &bctx, &mut kids);
                    let mut text = RichText::default();
                    for (i, k) in kids.iter().filter(|k| k.kind.has_text()).enumerate() {
                        if i > 0 {
                            text.push("\n", Marks::default());
                        }
                        text.append(&k.text);
                    }
                    if !text.is_empty() {
                        let mut b = Block::new(BlockKind::Heading { level, seq_auto: false }, text);
                        b.align = bctx.align.unwrap_or_default();
                        out.push(b);
                    }
                    out.extend(kids.into_iter().filter(|k| !k.kind.has_text()));
                }
                "ul" | "ol" | "menu" => {
                    flush(para, ctx, out);
                    list(n, &bctx, out, t == "ol");
                }
                "li" => {
                    flush(para, ctx, out);
                    out.push(item(n, &bctx, false, None));
                }
                "blockquote" => {
                    flush(para, ctx, out);
                    let mut kids = vec![];
                    container(n, &bctx, &mut kids);
                    if !kids.is_empty() {
                        out.push(Block::new(BlockKind::Quote, RichText::default()).with_children(kids));
                    }
                }
                // Code only when it says so (#619): a language, or all its text in `<code>`; a word
                // marked as code in a preformatted note doesn't make the note code.
                "pre" if code_lang(n).is_some() || all_in_code(n) => {
                    flush(para, ctx, out);
                    out.push(code(n));
                }
                // A `<pre>` that isn't code is text with its line breaks.
                "pre" => {
                    flush(para, ctx, out);
                    let mut text = String::new();
                    raw_text(n, &mut text);
                    for line in text.replace("\r\n", "\n").trim_end_matches('\n').split('\n') {
                        let mut b = Block::new(BlockKind::Text, RichText::default());
                        b.text.push(&line.replace('\t', " "), ctx.marks.clone());
                        b.align = bctx.align.unwrap_or_default();
                        out.push(b);
                    }
                }
                // A code editor's copy (VS Code, Cursor): one box in a monospace face keeping its
                // white space, a line in each `<div>`.
                "div" if editor_code(&st) => {
                    flush(para, ctx, out);
                    out.push(code(n));
                }
                "table" => {
                    flush(para, ctx, out);
                    out.extend(table(n, &bctx));
                }
                // Word's lists are paragraphs with a level; deeper ones go
                // under the item before them.
                _ if t == "p" && word_list_level(&st).is_some() => {
                    flush(para, ctx, out);
                    let ordered = word_marker(n).is_some_and(|m| m.ends_with(['.', ')', '、', '）']));
                    let b = item(n, &bctx, ordered, None);
                    let (mut depth, mut list) = (0, &*out);
                    while depth + 1 < word_list_level(&st).unwrap_or(1)
                        && let Some(l) = list.last().filter(|l| matches!(l.kind, BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. }))
                    {
                        (depth, list) = (depth + 1, &l.children);
                    }
                    let mut list = &mut *out;
                    for _ in 0..depth {
                        list = &mut list.last_mut().unwrap().children;
                    }
                    list.push(b);
                }
                // 高亮块: `.callout-block` carries the colours, the container
                // above it the emoji id.
                _ if has_own_class(n, "callout-block") => {
                    flush(para, ctx, out);
                    out.push(callout(n, &bctx));
                }
                _ if BLOCK.contains(&t.as_str()) => {
                    flush(para, ctx, out);
                    let before = out.len();
                    container(n, &bctx, out);
                    // Big text (a styled title) reads as a heading 1.
                    if font_px(&st).is_some_and(|px| px >= 20.) {
                        for b in &mut out[before..] {
                            if matches!(b.kind, BlockKind::Text) && b.children.is_empty() {
                                b.kind = BlockKind::Heading { level: 1, seq_auto: false };
                            }
                        }
                    }
                    // An empty paragraph is a blank line.
                    if out.len() == before && t == "p" {
                        let mut b = Block::text("");
                        b.align = bctx.align.unwrap_or_default();
                        out.push(b);
                    }
                }
                _ => {
                    let c = inline_ctx(n, &t, &st, ctx);
                    for ch in n.children.borrow().iter() {
                        node(ch, &c, out, para);
                    }
                }
            }
        }
        _ => {
            for ch in n.children.borrow().iter() {
                node(ch, ctx, out, para);
            }
        }
    }
}

/// HTML whitespace collapsing: runs become one space, none at line start.
fn push_text(para: &mut RichText, s: &str, marks: &Marks) {
    let mut t = String::with_capacity(s.len());
    let mut space = para.text.is_empty() || para.text.ends_with([' ', '\n']);
    for c in s.chars() {
        if c.is_ascii_whitespace() {
            if !space {
                t.push(' ');
                space = true;
            }
        } else {
            t.push(if c == '\u{a0}' { ' ' } else { c });
            space = false;
        }
    }
    if !t.is_empty() {
        para.push(&t, marks.clone());
    }
}

fn trim_end_spaces(t: &mut RichText) {
    let end = t.text.trim_end_matches(' ').len();
    if end < t.text.len() {
        *t = t.slice(0..end);
    }
}

fn flush(para: &mut RichText, ctx: &Ctx, out: &mut Vec<Block>) {
    let t = std::mem::take(para);
    let start = t.text.len() - t.text.trim_start_matches([' ', '\n']).len();
    let end = t.text.trim_end_matches([' ', '\n']).len();
    if end <= start {
        return;
    }
    // A `<br>` starts a new block.
    let t = t.slice(start..end);
    let mut at = 0;
    for line in t.text.split('\n') {
        let mut b = Block::new(BlockKind::Text, t.slice(at..at + line.len()));
        b.align = ctx.align.unwrap_or_default();
        out.push(b);
        at += line.len() + 1;
    }
}

fn list(n: &Handle, ctx: &Ctx, out: &mut Vec<Block>, ordered: bool) {
    let start: Option<u32> = attr(n, "start").and_then(|s| s.trim().parse().ok()).filter(|&s| s != 1);
    let mut items: Vec<Block> = vec![];
    for c in n.children.borrow().iter() {
        match tag(c).as_deref() {
            Some("li") => {
                let seq = if items.is_empty() { start } else { None };
                items.push(item(c, ctx, ordered, seq));
            }
            // A list nested straight in a list belongs to the item before it.
            Some(t @ ("ul" | "ol")) => {
                let mut kids = vec![];
                list(c, ctx, &mut kids, t == "ol");
                match items.last_mut() {
                    Some(last) => last.children.extend(kids),
                    None => items.extend(kids),
                }
            }
            Some(_) => {
                let mut kids = vec![];
                container(c, ctx, &mut kids);
                items.extend(kids);
            }
            None => {}
        }
    }
    out.extend(items);
}

/// One `<li>`: its first paragraph is the item's text, the rest children.
fn item(li: &Handle, ctx: &Ctx, ordered: bool, seq: Option<u32>) -> Block {
    let kind = match checkbox(li) {
        Some(done) => BlockKind::Todo { done },
        None if ordered => BlockKind::Ordered { seq: attr(li, "value").and_then(|v| v.trim().parse().ok()).or(seq) },
        None => BlockKind::Bullet,
    };
    let mut kids = vec![];
    container(li, ctx, &mut kids);
    // An item that is a heading (Feishu's numbered heading, `<li><h3>…</h3></li>`, #594): the
    // heading itself, numbered in an ordered list, not an empty item over it.
    if let Some(BlockKind::Heading { level, .. }) = kids.first().map(|b| b.kind.clone()) && !matches!(kind, BlockKind::Todo { .. }) {
        let mut h = kids.remove(0);
        h.kind = BlockKind::Heading { level, seq_auto: ordered };
        h.children.extend(kids);
        return h;
    }
    let text = match kids.first() {
        Some(b) if matches!(b.kind, BlockKind::Text) && b.children.is_empty() => kids.remove(0).text,
        _ => RichText::default(),
    };
    Block::new(kind, text).with_children(kids)
}

/// `Some(checked)` when the item carries a checkbox of its own (GFM task lists).
fn checkbox(li: &Handle) -> Option<bool> {
    // `<li data-list="done">` (checked) / `"check"` (inferred, unchecked).
    match attr(li, "data-list").as_deref() {
        Some("done") => return Some(true),
        Some("check" | "undone" | "todo") => return Some(false),
        _ => {}
    }
    fn walk(n: &Handle) -> Option<bool> {
        for c in n.children.borrow().iter() {
            match tag(c).as_deref() {
                Some("ul" | "ol") => {}
                Some("input") if attr(c, "type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox")) => {
                    return Some(attr(c, "checked").is_some());
                }
                Some(_) => {
                    if let Some(v) = walk(c) {
                        return Some(v);
                    }
                }
                None => {}
            }
        }
        None
    }
    walk(li)
}

fn raw_text(n: &Handle, out: &mut String) {
    match &n.data {
        NodeData::Text { contents } => out.push_str(&contents.borrow().replace('\u{a0}', " ")),
        NodeData::Element { .. } => match tag(n).as_deref() {
            Some("br") => out.push('\n'),
            Some(t) if SKIP.contains(&t) => {}
            Some(t) => {
                let block = matches!(t, "div" | "p" | "li" | "tr");
                if block && !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                for c in n.children.borrow().iter() {
                    raw_text(c, out);
                }
            }
            None => {}
        },
        _ => {
            for c in n.children.borrow().iter() {
                raw_text(c, out);
            }
        }
    }
}

fn code(pre: &Handle) -> Block {
    let mut text = String::new();
    raw_text(pre, &mut text);
    let text = text.replace("\r\n", "\n");
    let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
    let lang = code_lang(pre).map_or(crate::lang::from_token(""), |l| crate::lang::resolve(&l).to_string());
    Block::new(BlockKind::Code { lang, caption: None, wrap: false, show_code: false, raw: false }, RichText::plain(text))
}

/// Language from `language-x` / `lang-x` / `highlight-source-x` classes or a
/// `lang` attribute on the `<pre>`, its `<code>` or a wrapping element.
fn code_lang(pre: &Handle) -> Option<String> {
    let mut nodes = vec![pre.clone()];
    nodes.extend(pre.children.borrow().iter().filter(|c| tag(c).as_deref() == Some("code")).cloned());
    if let Some(p) = pre.parent.take() {
        if let Some(p) = p.upgrade() {
            nodes.push(p);
        }
        pre.parent.set(Some(p));
    }
    for n in &nodes {
        for key in ["data-lark-language", "data-lang", "data-language"] {
            if let Some(v) = attr(n, key).filter(|v| !v.trim().is_empty()) {
                return Some(v);
            }
        }
        let classes = attr(n, "class").unwrap_or_default();
        let classes: Vec<&str> = classes.split_whitespace().collect();
        if classes.contains(&"hljs")
            && let Some(l) = classes.iter().find(|c| **c != "hljs" && !c.starts_with("hljs-"))
        {
            return Some(l.to_string());
        }
        for c in classes {
            for p in ["language-", "lang-", "highlight-source-", "data-lark-language-"] {
                if let Some(l) = c.strip_prefix(p).filter(|l| !l.is_empty()) {
                    return Some(l.to_string());
                }
            }
        }
    }
    None
}

/// Where a lazy-loading page (公众号, 知乎, most blogs) keeps a picture's address until it scrolls
/// into view, `src` being a placeholder meanwhile (#607: the pictures below the fold came in broken).
const LAZY_SRC: [&str; 8] = ["data-src", "data-original", "data-actualsrc", "data-original-src", "data-lazy-src", "data-lazyload", "data-url", "data-echo"];

/// A web address as written in a page: protocol-relative ones are https.
fn web_url(s: &str) -> Option<String> {
    let s = s.trim();
    let s = match s.strip_prefix("//") { Some(r) => format!("https://{r}"), None => s.to_string() };
    let l = s.to_ascii_lowercase();
    (l.starts_with("http://") || l.starts_with("https://")).then_some(s)
}

/// The picture an `<img>` shows once loaded: its lazy address first, then `src` unless that's a
/// placeholder (an inline SVG or GIF, or nothing), then the largest of `srcset`.
fn image_src(n: &Handle) -> Option<String> {
    if let Some(u) = LAZY_SRC.iter().find_map(|k| attr(n, k).and_then(|v| web_url(&v))) { return Some(u) }
    let src = attr(n, "src").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let placeholder = src.as_deref().is_none_or(|s| { let l = s.to_ascii_lowercase(); l.starts_with("data:image/svg") || l.starts_with("data:image/gif") });
    let set = || attr(n, "srcset").or_else(|| attr(n, "data-srcset")).and_then(|v| {
        // "a.jpg 1x, b.jpg 2x" / "a.jpg 400w, b.jpg 800w": the last is the largest.
        v.split(',').filter_map(|c| c.split_whitespace().next().and_then(web_url)).next_back()
    });
    match src {
        Some(_) if placeholder => set().or(src),
        Some(s) => Some(web_url(&s).unwrap_or(s)),
        None => set(),
    }
}

fn image(n: &Handle) -> Option<Block> {
    let src = image_src(n)?;
    let l = src.to_ascii_lowercase();
    let src = if l.starts_with("http://") || l.starts_with("https://") || l.starts_with("data:image/") {
        src
    } else {
        let p = src.strip_prefix("file://")?;
        percent_decode(p)
    };
    let mut b = Block::new(
        BlockKind::Image { src_kind: "src".into(), src, width: None, height: None, caption: None, crop: None },
        RichText::default(),
    );
    b.align = Align::Center;
    Some(b)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && s.is_char_boundary(i + 3)
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn width_px(n: &Handle) -> Option<f32> {
    let st = style(n);
    let v = st.iter().find(|(k, _)| k == "width").map(|(_, v)| v.clone()).or_else(|| attr(n, "width"))?;
    let v = v.trim();
    v.strip_suffix("px").unwrap_or(v).trim().parse::<f32>().ok().filter(|w| *w > 0.)
}

/// Column widths from `<col>`s, else the first row's single-column cells.
fn col_widths(table: &Handle, trs: &[(Handle, bool)], ncols: usize) -> Vec<f32> {
    let mut w: Vec<Option<f32>> = vec![None; ncols];
    let mut cols = vec![];
    for c in table.children.borrow().iter() {
        match tag(c).as_deref() {
            Some("colgroup") => cols.extend(c.children.borrow().iter().filter(|x| tag(x).as_deref() == Some("col")).cloned()),
            Some("col") => cols.push(c.clone()),
            _ => {}
        }
    }
    let mut i = 0;
    for col in &cols {
        let span: usize = attr(col, "span").and_then(|s| s.parse().ok()).unwrap_or(1);
        for _ in 0..span {
            if let Some(x) = w.get_mut(i) {
                *x = width_px(col);
            }
            i += 1;
        }
    }
    if let Some((tr, _)) = trs.first() {
        let mut c = 0;
        for td in tr.children.borrow().iter().filter(|x| matches!(tag(x).as_deref(), Some("td" | "th"))) {
            let span: usize = attr(td, "colspan").and_then(|s| s.trim().parse().ok()).unwrap_or(1).max(1);
            if span == 1
                && let Some(x) = w.get_mut(c)
                && x.is_none()
            {
                *x = width_px(td);
            }
            c += span;
        }
    }
    w.into_iter().map(|x| x.map_or(Table::DEFAULT_WIDTH, |x| x.round().max(Table::MIN_WIDTH))).collect()
}

fn table(n: &Handle, ctx: &Ctx) -> Option<Block> {
    fn rows_of(n: &Handle, out: &mut Vec<(Handle, bool)>, head: bool) {
        for c in n.children.borrow().iter() {
            match tag(c).as_deref() {
                Some("thead") => rows_of(c, out, true),
                Some("tbody" | "tfoot") => rows_of(c, out, head),
                Some("tr") => out.push((c.clone(), head)),
                _ => {}
            }
        }
    }
    let mut trs = vec![];
    rows_of(n, &mut trs, false);
    let mut rows: Vec<Vec<TableCell>> = vec![];
    let mut taken: Vec<Vec<bool>> = vec![];
    let mut all_th = vec![];
    for (r, (tr, _)) in trs.iter().enumerate() {
        if rows.len() <= r {
            rows.resize_with(r + 1, Vec::new);
            taken.resize_with(r + 1, Vec::new);
        }
        let mut c = 0;
        let mut th = true;
        for td in tr.children.borrow().iter() {
            let t = tag(td).unwrap_or_default();
            if t != "td" && t != "th" {
                continue;
            }
            th &= t == "th";
            while taken[r].get(c).copied().unwrap_or(false) {
                c += 1;
            }
            let colspan: usize = attr(td, "colspan").and_then(|v| v.trim().parse().ok()).unwrap_or(1).clamp(1, 64);
            let rowspan: usize = attr(td, "rowspan").and_then(|v| v.trim().parse().ok()).unwrap_or(1).clamp(1, trs.len() - r);
            for rr in r..r + rowspan {
                if rows.len() <= rr {
                    rows.resize_with(rr + 1, Vec::new);
                    taken.resize_with(rr + 1, Vec::new);
                }
                if taken[rr].len() < c + colspan {
                    taken[rr].resize(c + colspan, false);
                }
                if rows[rr].len() < c + colspan {
                    rows[rr].resize_with(c + colspan, TableCell::covered);
                }
                for cc in c..c + colspan {
                    taken[rr][cc] = true;
                }
            }
            let mut blocks = vec![];
            container(td, &Ctx { align: align_of(td, &style(td)).or(ctx.align), ..Ctx::default() }, &mut blocks);
            // Cells hold no nested tables.
            blocks.retain(|b| !matches!(b.kind, BlockKind::Table(_)));
            if blocks.is_empty() {
                blocks.push(Block::text(""));
            }
            rows[r][c] = TableCell { blocks, colspan: colspan as u32, rowspan: rowspan as u32, ..TableCell::empty() };
            c += colspan;
        }
        all_th.push(th && c > 0);
    }
    let ncols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if ncols == 0 {
        return None;
    }
    for (r, row) in rows.iter_mut().enumerate() {
        row.resize_with(ncols, TableCell::covered);
        for (c, cell) in row.iter_mut().enumerate() {
            if cell.is_covered() && !taken[r].get(c).copied().unwrap_or(false) {
                *cell = TableCell::empty();
            }
        }
    }
    let head = trs.iter().take_while(|(_, h)| *h).count();
    let header_rows = if head > 0 { head } else { usize::from(all_th.first().copied().unwrap_or(false)) };
    let mut t = Table { col_widths: col_widths(n, &trs, ncols), header_rows, header_col: false, caption: None, rows, nowrap: vec![] };
    t.repair();
    Some(Block::new(BlockKind::Table(t), RichText::default()))
}

// ---- Markdown (plain-text paste, behavior-spec §2.5)

/// Parses Markdown into blocks with the same rules as the live shortcuts plus
/// fences, nesting by indentation, pipe tables, images and links.
pub fn markdown_to_blocks(text: &str, off: Off) -> Vec<Block> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    let _file = FileRules::set(off.file);
    let _refs = Refs::set(defs_with_outer(&lines));
    md_blocks(&lines, off, None)
}

thread_local! { static REFS: std::cell::RefCell<std::collections::HashMap<String, String>> = std::cell::RefCell::new(Default::default()); }
/// The link reference definitions (`[label]: url "title"`) of the text being
/// read, which `[text][label]`, `[text][]` and `[label]` link to (#598).
/// Restores the previous ones when dropped.
struct Refs(std::collections::HashMap<String, String>);
impl Refs {
    fn set(defs: std::collections::HashMap<String, String>) -> Self { Refs(REFS.with(|r| r.replace(defs))) }
}
impl Drop for Refs { fn drop(&mut self) { REFS.with(|r| *r.borrow_mut() = std::mem::take(&mut self.0)) } }

/// `lines`' own definitions, and those of `with_refs` around the read for labels it lacks.
fn defs_with_outer(lines: &[&str]) -> std::collections::HashMap<String, String> {
    let mut defs = link_defs(lines);
    REFS.with(|r| for (k, v) in r.borrow().iter() { defs.entry(k.clone()).or_insert_with(|| v.clone()); });
    defs
}

/// `f` with `defs` in force: a piece of a file read alone (one edited block) links as it does in
/// the whole file.
pub fn with_refs<T>(defs: &std::collections::HashMap<String, String>, f: impl FnOnce() -> T) -> T {
    let _refs = Refs::set(defs.clone());
    f()
}

/// The reference links in `s` (one block as written), each as written, its text and its
/// address, by the definitions in force (`with_refs`).
pub fn ref_links(s: &str) -> Vec<(String, String, String)> {
    let mut out = vec![];
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with('`') { i = code_span_end(s.as_bytes(), i).max(i + 1); continue }
        if rest.starts_with('[') && !escaped(s.as_bytes(), i) {
            if let Some((_, _, used)) = link_at(rest) { i += used; continue }
            if let Some((text, url, used)) = ref_link_at(rest) { out.push((rest[..used].to_string(), text.to_string(), url)); i += used; continue }
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// The definition lines of `lines` outside fenced code: each label (as
/// `ref_label` matches it) and address. The first of a label holds (CommonMark).
pub fn link_defs(lines: &[&str]) -> std::collections::HashMap<String, String> {
    let mut defs = std::collections::HashMap::new();
    for l in unfenced(lines) {
        if let Some((label, url)) = link_def(l) { defs.entry(label).or_insert_with(|| url.to_string()); }
    }
    defs
}

/// The lines of `lines` outside fenced code.
pub fn unfenced<'a>(lines: &'a [&'a str]) -> impl Iterator<Item = &'a str> + 'a {
    let mut fenced: Option<(char, usize)> = None;
    lines.iter().copied().filter(move |l| match (fenced, fence(l)) {
        (None, Some((c, n, _))) => { fenced = Some((c, n)); false }
        (Some((c, n)), Some((c2, n2, rest))) if c == c2 && n2 >= n && rest.is_empty() => { fenced = None; false }
        (Some(_), _) => false,
        _ => true,
    })
}

/// A link label as references match it: case and runs of spaces don't count (CommonMark).
pub fn ref_label(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The label in brackets `s` starts with (`[label]`): its words and the bytes used. No
/// bracket inside unless escaped, not empty, not a footnote's `[^id]` (CommonMark, GFM).
fn ref_label_at(s: &str) -> Option<(&str, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'[') { return None }
    let mut k = 1;
    while k < b.len() {
        match b[k] {
            b'\\' => k += 1,
            b'[' => return None,
            b']' => break,
            _ => {}
        }
        k += 1;
    }
    let label = s.get(1..k).filter(|_| k < b.len())?;
    (!label.trim().is_empty() && !label.starts_with('^') && label.len() < 1000).then_some((label, k + 1))
}

/// `[label]: url "title"` (up to three spaces in, the address maybe in `<…>`, a title in
/// `"…"`, `'…'` or `(…)`): the label as `ref_label` matches it, and the address. Only an
/// address a link may have, as `link_at` takes it.
pub fn link_def(line: &str) -> Option<(String, &str)> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 { return None }
    let (label, n) = ref_label_at(t)?;
    let rest = t[n..].strip_prefix(':')?.trim_start();
    let (url, after) = match rest.strip_prefix('<') {
        Some(r) => { let e = r.find('>')?; (&r[..e], &r[e + 1..]) }
        None => { let e = rest.find(char::is_whitespace).unwrap_or(rest.len()); (&rest[..e], &rest[e..]) }
    };
    let title = after.trim();
    let titled = title.is_empty() || (after.starts_with(char::is_whitespace) && title.len() >= 2
        && [('"', '"'), ('\'', '\''), ('(', ')')].iter().any(|&(a, b)| title.starts_with(a) && title.ends_with(b)));
    (titled && !url.is_empty() && (link_ok(url) || relative_link(url) || url.starts_with("www."))).then(|| (ref_label(label), url))
}

/// A reference link at the start of `s` to a definition of the text being read:
/// `[text][label]`, `[text][]` or `[label]`. Its text, address and the bytes used.
fn ref_link_at(s: &str) -> Option<(&str, String, usize)> {
    if REFS.with(|r| r.borrow().is_empty()) { return None }
    let find = |label: &str| REFS.with(|r| r.borrow().get(&ref_label(label)).cloned());
    // `[text][label]`: the text may hold brackets in pairs, as a link's does.
    let b = s.as_bytes();
    let (mut depth, mut k, mut close) = (0, 0, None);
    while k < b.len() {
        let c = b[k];
        k += 1;
        match c {
            b'[' | b']' if escaped(b, k - 1) => {}
            b'`' if !escaped(b, k - 1) => k = code_span_end(b, k - 1),
            b'[' => depth += 1,
            b']' => { depth -= 1; if depth == 0 { close = Some(k - 1); break } }
            _ => {}
        }
    }
    let close = close?;
    let text = &s[1..close];
    let after = &s[close + 1..];
    if let Some((label, n)) = ref_label_at(after) {
        return find(label).map(|url| (text, url, close + 1 + n));
    }
    // `[text][]` and `[label]`: the text is the label (and holds no bracket).
    let (label, n) = ref_label_at(s).filter(|(_, n)| *n == close + 1)?;
    let n = if after.starts_with("[]") { n + 2 } else { n };
    find(label).map(|url| (label, url, n))
}

thread_local! { static FILE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// While a whole file is read (`Off::file`), its own rules: `~x~` is the text
/// itself (Obsidian, Typora and GitHub never read it as an underline, which a
/// paste from Feishu means by it). Restores the previous setting when dropped.
struct FileRules(bool);
impl FileRules {
    fn set(on: bool) -> Self { FileRules(FILE.with(|f| f.replace(on))) }
}
impl Drop for FileRules { fn drop(&mut self) { FILE.with(|f| f.set(self.0)) } }

/// `markdown_to_blocks`, and the lines (`[start, end)` of `text` split at
/// `\n`, CRs removed) each top-level block was read from.
pub fn markdown_to_blocks_with_lines(text: &str, off: Off) -> (Vec<Block>, Vec<(usize, usize)>) {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    let mut spans = vec![];
    let _file = FileRules::set(off.file);
    let _refs = Refs::set(defs_with_outer(&lines));
    let blocks = md_blocks(&lines, off, Some(&mut spans));
    (blocks, spans)
}

/// Inline rules only (pasting into a non-empty block): one block per line,
/// except a display equation, which becomes its own block.
pub fn markdown_inline_lines(text: &str) -> Vec<Block> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        if let Some((b, n)) = display_math(&lines[i..]) {
            if i == 0 {
                out.push(Block::text(""));
            }
            out.push(b);
            i += n;
        } else {
            out.push(Block::new(BlockKind::Text, md_inline(&tabs(lines[i]))));
            i += 1;
        }
    }
    out
}

pub fn has_math(text: &str) -> bool {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    let mut in_fence = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some((open, n, _)) = in_fence {
            if let Some((close, n2, rest)) = fence(line) && close == open && n2 >= n && rest.is_empty() {
                in_fence = None;
            }
            continue;
        }
        if let Some((open, n, _)) = fence(line) {
            in_fence = Some((open, n, ""));
            continue;
        }
        let math = (line.trim_start().starts_with("$$") && display_math(&lines[i..]).is_some())
            || md_inline(&tabs(line)).runs.iter().any(|r| r.marks.inline.is_some());
        if math {
            return true;
        }
    }
    false
}

/// Runs of tabs become one space.
fn tabs(s: &str) -> String {
    if !s.contains('\t') { return s.to_string() }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c != '\t' {
            out.push(c);
        } else if !out.ends_with('\t') {
            out.push('\t');
        }
    }
    out.replace('\t', " ")
}

/// Rules switched off by the paste target (a list item doesn't re-detect its
/// own kind, a quote no quotes, a callout no code or dividers).
#[derive(Clone, Copy, Default)]
pub struct Off {
    pub bullet: bool,
    pub ordered: bool,
    pub todo: bool,
    pub quote: bool,
    pub code_divider: bool,
    /// Importing a whole file: blank lines only separate blocks, and a line
    /// holding just `![alt](src)` is an image.
    pub file: bool,
    /// A Markdown file edited as itself: an image keeps its alt text (as its caption).
    pub alt: bool,
}

fn indent_of(line: &str) -> usize {
    let mut n = 0;
    for c in line.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4 - n % 4,
            _ => break,
        }
    }
    n
}

/// `line` without its first `n` columns of indentation.
fn dedent(line: &str, n: usize) -> &str {
    let mut col = 0;
    for (i, c) in line.char_indices() {
        if col >= n {
            return &line[i..];
        }
        match c {
            ' ' => col += 1,
            '\t' => col += 4 - col % 4,
            _ => return &line[i..],
        }
    }
    ""
}

enum Marker {
    Bullet,
    Ordered(u32),
}

/// A list item line: (marker, content column, content).
fn list_item(line: &str) -> Option<(Marker, usize, &str)> {
    let ind = indent_of(line);
    let rest = line.trim_start_matches([' ', '\t']);
    let skip = line.len() - rest.len();
    // Full-width as typed with a Chinese input method: `－ ` / `＊ ` bullets, `1．` like `1。`.
    let (marker, mlen, tight) = if let Some(c) = rest.chars().next().filter(|c| matches!(c, '-' | '*' | '+' | '－' | '＊')) {
        (Marker::Bullet, c.len_utf8(), false)
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        let tail = &rest[digits..];
        let d = tail.chars().next().filter(|c| matches!(c, '.' | ')' | '。' | '．'))?;
        // `1。有序` needs no space, but `2024。` or `3．14` starts no list.
        let next = tail[d.len_utf8()..].chars().next();
        let tight = matches!(d, '。' | '．') && digits <= 2 && next.is_some_and(|c| !c.is_whitespace() && !c.is_ascii_digit());
        (Marker::Ordered(rest[..digits].parse().ok()?), digits + d.len_utf8(), tight)
    };
    let after = &rest[mlen..];
    let content = if tight { after } else { after.strip_prefix([' ', '\t'])? };
    // `***` / `- - -` style rules are dividers, not items.
    if divider(rest) {
        return None;
    }
    let _ = skip;
    Some((marker, ind + mlen + usize::from(!tight), content))
}

/// `-`, `*`, `+`, `1.` or `1)` alone on its line: an empty item, as `list_item` gives one.
fn empty_item(line: &str) -> Option<(Marker, usize, &str)> {
    let rest = line.trim_start_matches([' ', '\t']);
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let marker = match rest.trim_end() {
        "-" | "*" | "+" => Marker::Bullet,
        m if (1..=9).contains(&digits) && matches!(&m[digits..], "." | ")") => Marker::Ordered(m[..digits].parse().ok()?),
        _ => return None,
    };
    Some((marker, indent_of(line) + rest.trim_end().len() + 1, ""))
}

/// `---`, `***` or `___`, or four or five `-`, spaces anywhere. Asked of every line, so it
/// looks without building a string.
fn divider(line: &str) -> bool {
    let mut chars = line.trim().chars().filter(|c| *c != ' ');
    let Some(first) = chars.next() else { return false };
    if !matches!(first, '-' | '*' | '_') { return false }
    let mut n = 1;
    for c in chars {
        if c != first || n == 5 { return false }
        n += 1;
    }
    n == 3 || (first == '-' && n > 3)
}

fn fence(line: &str) -> Option<(char, usize, &str)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|&x| x == c).count();
    // (a backtick fence's info string has none: ``` ``x ``` is inline code, CommonMark)
    (n >= 3 && !(c == '`' && t[n..].contains('`'))).then(|| (c, n, t[n..].trim()))
}

fn display_math(lines: &[&str]) -> Option<(Block, usize)> {
    let first = lines.first()?.trim();
    if !first.starts_with("$$") {
        return None;
    }
    let single = first.len() > 4 && first.ends_with("$$");
    // (`$$y$$ words`, `$$a$$ b $$c$$`: equations in a line of words, no lines of one)
    if first[2..first.len() - if single { 2 } else { 0 }].contains("$$") { return None }
    let (mut src, end) = if single {
        (first[2..first.len() - 2].to_string(), 1)
    } else {
        let first = first[2..].to_string();
        let end = lines.iter().skip(1).position(|l| {
            let l = l.trim();
            l == "$$" || (l.len() > 4 && l.ends_with("$$"))
        })? + 1;
        let mut parts = vec![first];
        parts.extend(lines[1..end].iter().map(|l| tabs(l)));
        let closing = lines[end - 1].trim();
        let last = if closing == "$$" { String::new() } else { closing.strip_suffix("$$").unwrap_or(closing).to_string() };
        *parts.last_mut().unwrap() = last;
        (parts.join("\n"), end + 1)
    };
    src = markdown_equation_source(src.trim());
    if src.is_empty() {
        return None;
    }
    let mut text = RichText::default();
    text.push(crate::model::EQUATION, Marks { inline: Some(crate::docxml::to_inline(InlineKind::Equation(src.to_string()))), ..Marks::default() });
    let mut b = Block::new(BlockKind::Text, text);
    b.align = Align::Center;
    Some((b, end))
}

fn todo_prefix(s: &str) -> Option<(bool, &str)> {
    for (p, done) in [("[ ] ", false), ("[] ", false), ("【】 ", false), ("[x] ", true), ("[X] ", true), ("【x】 ", true)] {
        if let Some(r) = s.strip_prefix(p) {
            return Some((done, r));
        }
    }
    None
}

/// `todo_prefix` of a list item's words, which may also be an empty task (`- [ ]` and its line ends).
fn item_todo(s: &str) -> Option<(bool, &str)> {
    todo_prefix(s).or_else(|| match s.trim_end() { "[ ]" => Some((false, "")), "[x]" | "[X]" => Some((true, "")), _ => None })
}

fn md_blocks(lines: &[&str], off: Off, mut spans: Option<&mut Vec<(usize, usize)>>) -> Vec<Block> {
    let Some(_depth) = ShareDepth::enter() else { return lines.iter().map(|line| Block::text(line)).collect() };
    let mut out: Vec<Block> = vec![];
    let mut i = 0;
    // Ordered items continue the previous item's numbering.
    let mut last_list = false;
    // Each pass adds at most one block: (blocks, line) when the pass began.
    let mut mark = (0, 0);
    loop {
        if let Some(s) = spans.as_deref_mut() && out.len() > mark.0 { s.push((mark.1, i)); }
        mark = (out.len(), i);
        if i >= lines.len() { break; }
        let line = lines[i];
        // Blank lines are empty paragraphs (none before the first block).
        if line.trim().is_empty() {
            if !out.is_empty() && !off.file {
                out.push(Block::text(""));
            }
            last_list = false;
            i += 1;
            continue;
        }
        let ind = indent_of(line);
        let body = line.trim();
        // An empty paragraph, as Markdown files are written (`markdown::BLANK`).
        if body == crate::markdown::BLANK {
            out.push(Block::text(""));
            last_list = false;
            i += 1;
            continue;
        }
        // A link's definition shows nothing (`ref_link_at`).
        if let Some((label, _)) = link_def(line) && REFS.with(|r| r.borrow().contains_key(&label)) {
            last_list = false;
            i += 1;
            continue;
        }
        if let Some((b, n)) = display_math(&lines[i..]) {
            out.push(b);
            i += n;
            last_list = false;
            continue;
        }
        // Fenced code: closed, or in a file running to the end. Pasted text
        // needs its closing fence (#619): a stray ``` line in copied prose
        // would turn everything after it into code.
        let closes = |fc: char, n: usize| lines[i + 1..].iter().any(|l| fence(l).is_some_and(|(c2, n2, rest)| c2 == fc && n2 >= n && rest.is_empty()));
        if let Some((fc, n, info)) = fence(line).filter(|&(fc, n, _)| !off.code_divider && (off.file || closes(fc, n))) {
            let mut code = vec![];
            let mut j = i + 1;
            while j < lines.len() {
                if let Some((c2, n2, rest)) = fence(lines[j])
                    && c2 == fc
                    && n2 >= n
                    && rest.is_empty()
                {
                    break;
                }
                code.push(dedent(lines[j], ind));
                j += 1;
            }
            // A file's fence keeps its label as written when it names no language we know
            // (`dataview`, `query`, a plugin's): guessing one would rewrite it on the next save.
            let word = info.split_whitespace().next().unwrap_or("");
            let lang = if off.file { crate::lang::from_token(word) } else { crate::lang::resolve(word).to_string() };
            out.push(Block::new(BlockKind::Code { lang, caption: None, wrap: false, show_code: false, raw: false }, RichText::plain(code.join("\n"))));
            i = j + 1;
            last_list = false;
            continue;
        }
        // An HTML block (`<div align="center">`, `<details>`, a comment), or MDX's JSX
        // (`<Note>`) and `import` / `export` lines: its lines as they are, written back so.
        // (a picture alone on its line stays the picture it is read as below)
        let para = i > 0 && !lines[i - 1].trim().is_empty() && !lines[i - 1].trim_start().starts_with('#');
        if off.file && let Some(n) = html_block_len(&lines[i..], para).filter(|&n| !(n == 1 && html_image_line(body).is_some())) {
            let lang = if esm_line(body) { "JavaScript" } else { "HTML" };
            let text = lines[i..i + n].join("\n");
            out.push(Block::new(BlockKind::Code { lang: lang.into(), caption: None, wrap: false, show_code: false, raw: true }, RichText::plain(text)));
            i += n;
            last_list = false;
            continue;
        }
        // An item's marker alone is an empty item (where a file ends, nothing follows it), though
        // not right under a paragraph's line, which it can't interrupt (CommonMark).
        // (an item's own lines before it, its children, are no paragraph of this list's)
        let after_block = i == 0 || last_list || lines[i - 1].trim().is_empty() || list_item(lines[i - 1]).is_some() || empty_item(lines[i - 1]).is_some();
        if let Some((marker, col, content)) = list_item(line).or_else(|| empty_item(line).filter(|_| after_block)).filter(|(m, _, c)| {
            let todo = item_todo(c).is_some();
            !(todo && off.todo || !todo && matches!(m, Marker::Bullet) && off.bullet || !todo && matches!(m, Marker::Ordered(_)) && off.ordered)
        }) {
            // The item's own lines: anything indented past its marker.
            let mut j = i + 1;
            let mut sub: Vec<&str> = vec![];
            while j < lines.len() {
                let l = lines[j];
                if l.trim().is_empty() {
                    // Blank lines end the item unless content indented to its words follows them
                    // (a code block in it may hold several in a row; CommonMark).
                    if lines[j..].iter().find(|n| !n.trim().is_empty()).is_some_and(|n| indent_of(n) > ind && indent_of(n) >= col.min(ind + 4)) {
                        sub.push(l);
                        j += 1;
                        continue;
                    }
                    break;
                }
                if indent_of(l) <= ind {
                    break;
                }
                sub.push(l);
                j += 1;
            }
            // Set back by the least indented of them, not the marker's width: a child written four
            // spaces in (as the writer does, and Obsidian under `- `) is not words starting with spaces.
            let base = sub.iter().filter(|l| !l.trim().is_empty()).map(|l| indent_of(l)).min().unwrap_or(col).min(col.max(4));
            let sub: Vec<&str> = sub.into_iter().map(|l| dedent(l, base)).collect();
            let (kind, text) = match item_todo(content) {
                Some((done, rest)) => (BlockKind::Todo { done }, rest),
                None => match marker {
                    Marker::Bullet => (BlockKind::Bullet, content),
                    Marker::Ordered(n) => {
                        let after = matches!(out.last().map(|b| &b.kind), Some(BlockKind::Ordered { .. }));
                        let cont = last_list && after;
                        // A list set apart from the one before it starts again, at 1 too: left
                        // to count on, it would go on from the other (`3.` written back).
                        (BlockKind::Ordered { seq: (!cont && (n != 1 || after)).then_some(n) }, content)
                    }
                },
            };
            out.push(Block::new(kind, md_inline(text.trim())).with_children(md_blocks(&sub, off, None)));
            last_list = true;
            i = j;
            continue;
        }
        last_list = false;
        if let Some((done, rest)) = todo_prefix(body).filter(|_| !off.todo) {
            out.push(Block::new(BlockKind::Todo { done }, md_inline(rest.trim())));
            i += 1;
            continue;
        }
        // `＃` as typed with a Chinese input method counts too.
        let hashes = body.chars().take_while(|&c| c == '#' || c == '＃').count();
        let hlen: usize = body.chars().take(hashes).map(char::len_utf8).sum();
        // A file's headings go to six levels, as anywhere Markdown is read: `####### x` is words there.
        // `###` alone is an empty heading (CommonMark; how an empty one is written).
        let empty = body.len() == hashes && !body.contains('＃');
        if (1..=if off.file { 6 } else { 9 }).contains(&hashes) && (body[hlen..].starts_with([' ', '\t']) || empty) {
            // Its closing `#`s come after a space (CommonMark): `C#`'s and an escaped one are words.
            let t = body[hlen..].trim();
            let words = t.trim_end_matches(['#', '＃']);
            let t = if words.len() < t.len() && (words.is_empty() || words.ends_with([' ', '\t'])) { words.trim_end() } else { t };
            out.push(Block::new(BlockKind::Heading { level: hashes as u8, seq_auto: false }, md_inline(t)));
            i += 1;
            continue;
        }
        if divider(body) && !off.code_divider {
            out.push(Block::new(BlockKind::Divider, RichText::default()));
            i += 1;
            continue;
        }
        if quote_line(body).is_some() && !off.quote {
            let mut sub = vec![];
            while i < lines.len() {
                let Some(r) = quote_line(lines[i].trim()) else {
                    // In a file, a line going on from a quote's words without `>` is still the quote's (CommonMark's lazy line).
                    let l = lines[i];
                    let lazy = off.file && sub.last().is_some_and(|s: &&str| !s.trim().is_empty()) && !l.trim().is_empty() && list_item(l).is_none()
                        && fence(l).is_none() && !divider(l) && !l.trim_start().starts_with(['#', '|']) && indent_of(l) < 4;
                    if !lazy { break }
                    sub.push(l.trim());
                    i += 1;
                    continue;
                };
                sub.push(r);
                i += 1;
            }
            // In a Markdown file edited as itself too: the callout keeps its `[!type]` (`md`) to be written back.
            if let Some(b) = md_callout(&sub, off) { out.push(b); continue; }
            // A file's `> >` is a quote in the quote (a paste's stays words).
            let kids = md_blocks(&sub, Off { quote: !off.file, ..off }, None);
            if !kids.is_empty() {
                out.push(Block::new(BlockKind::Quote, RichText::default()).with_children(kids));
            }
            continue;
        }
        if let Some((t, n)) = pipe_table(&lines[i..]) {
            out.push(t);
            i += n;
            continue;
        }
        if off.file && let Some((alt, src, width)) = image_line(body).map(|(a, s)| { let (a, w) = alt_width(a); (md_inline(a).text, s.to_string(), w) }).or_else(|| html_image_line(body)).or_else(|| ref_image_line(body)) {
            let caption = (off.alt && !alt.is_empty()).then_some(alt);
            let mut b = Block::new(
                BlockKind::Image { src_kind: "src".into(), src, width, height: None, caption, crop: None },
                RichText::default(),
            );
            b.align = crate::model::Align::Center;
            out.push(b);
            i += 1;
            continue;
        }
        // Leading spaces stay literal; so do a file's tabs (a paste's runs of them are one space).
        let line = line.trim_end();
        out.push(Block::new(BlockKind::Text, md_inline(&if off.file { line.to_string() } else { tabs(line) })));
        i += 1;
    }
    out
}

/// How an HTML block a line opens ends: at the first line holding this (CommonMark's kinds 1–5),
/// or before a blank line (kinds 6 and 7, MDX's JSX and `import` / `export` lines).
#[derive(Clone, Copy, PartialEq, Debug)]
enum HtmlEnd { At(&'static str), Blank }

/// CommonMark's block-level tags (kind 6).
const HTML_BLOCK_TAGS: &[&str] = &["address", "article", "aside", "base", "basefont", "blockquote", "body", "caption", "center", "col", "colgroup", "dd",
    "details", "dialog", "dir", "div", "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "frame", "frameset", "h1", "h2", "h3", "h4",
    "h5", "h6", "head", "header", "hr", "html", "iframe", "legend", "li", "link", "main", "menu", "menuitem", "nav", "noframes", "ol", "optgroup",
    "option", "p", "param", "search", "section", "summary", "table", "tbody", "td", "tfoot", "th", "thead", "title", "tr", "track", "ul"];

/// The HTML block `line` opens, if it does (CommonMark 4.6, and MDX's JSX components and
/// `import` / `export` lines); `para`: the line goes on from a paragraph, which only kinds 1–6
/// interrupt.
fn html_block_start(line: &str, para: bool) -> Option<HtmlEnd> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 { return None }
    let lower = t.get(..t.len().min(12)).map(str::to_ascii_lowercase).unwrap_or_default();
    // (MDX: what a line at the left edge imports or exports, whole)
    if line.len() == t.len() && esm_line(t) { return Some(HtmlEnd::Blank) }
    if !t.starts_with('<') { return None }
    let after = |n: usize| t[n..].chars().next().is_none_or(|c| c.is_whitespace() || c == '>');
    for (open, close) in [("<script", "</script>"), ("<pre", "</pre>"), ("<style", "</style>"), ("<textarea", "</textarea>")] {
        if lower.starts_with(open) && after(open.len()) { return Some(HtmlEnd::At(close)) }
    }
    if t.starts_with("<!--") { return Some(HtmlEnd::At("-->")) }
    if t.starts_with("<?") { return Some(HtmlEnd::At("?>")) }
    if t.starts_with("<![CDATA[") { return Some(HtmlEnd::At("]]>")) }
    if t.starts_with("<!") && t[2..].starts_with(|c: char| c.is_ascii_alphabetic()) { return Some(HtmlEnd::At(">")) }
    let name_at = if t.starts_with("</") { 2 } else { 1 };
    let name: String = t[name_at..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let ends = |rest: &str| rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace()) || rest.starts_with('>') || rest.starts_with("/>");
    if !name.is_empty() && HTML_BLOCK_TAGS.contains(&name.to_ascii_lowercase().as_str()) && ends(&t[name_at + name.len()..]) { return Some(HtmlEnd::Blank) }
    // A JSX component (`<Note>`, `<CardGroup cols={2}>`, `</Tabs>`) or fragment (`<>`), as MDX reads one.
    if t[name_at..].starts_with(|c: char| c.is_ascii_uppercase()) || t.starts_with("<>") || t.starts_with("</>") { return Some(HtmlEnd::Blank) }
    // Kind 7: any other whole tag alone on its line, but not going on from a paragraph.
    let n = inline_html(t).filter(|_| !para && !t.starts_with("<!"))?;
    let raw = ["script", "style", "pre", "textarea"].contains(&name.to_ascii_lowercase().as_str());
    (t[n..].trim().is_empty() && !raw).then_some(HtmlEnd::Blank)
}

/// MDX's ESM: `import … from '…'` / `import '…'`, `export const …`, `export default …`.
fn esm_line(t: &str) -> bool {
    static ESM: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(
        r#"^(?:import\s+(?:[\w$*{},\s]+?\s+from\s+)?(?:'[^'
]+'|"[^"
]+")\s*;?\s*$|export\s+(?:default|const|let|var|function|class|async)|export\s*[{*])"#).unwrap());
    ESM.is_match(t)
}

/// How many of `lines` the HTML block the first opens takes, if it opens one; `para` as for
/// `html_block_start`.
fn html_block_len(lines: &[&str], para: bool) -> Option<usize> {
    match html_block_start(lines.first()?, para)? {
        HtmlEnd::At(end) => {
            let found = lines.iter().position(|l| l.to_ascii_lowercase().contains(end));
            Some(found.map_or(lines.len(), |k| k + 1))
        }
        HtmlEnd::Blank => Some(lines.iter().position(|l| l.trim().is_empty()).unwrap_or(lines.len())),
    }
}

/// `text` (a code block's) reads back from a Markdown file as one HTML block holding all of
/// it, as `Code { raw }` writes it: the reader takes it so again.
pub fn reads_as_html_block(text: &str) -> bool {
    let lines: Vec<&str> = text.split('\n').collect();
    !text.trim().is_empty() && html_block_len(&lines, false) == Some(lines.len()) && !(lines.len() == 1 && html_image_line(text.trim()).is_some())
}

/// A line of a paragraph that would open an HTML block (or be a picture) when read: its first
/// `<` is escaped, or an `import` / `export` line's first letter written as a character reference.
pub fn hold_html_start(line: &str) -> Option<String> {
    let t = line.trim_start_matches(' ');
    let lead = line.len() - t.len();
    if html_block_start(line, false).is_none() && html_image_line(t.trim_end()).is_none() { return None }
    if t.starts_with('<') { return Some(format!("{}\\{t}", &line[..lead])) }
    let c = t.chars().next()?;
    Some(format!("{}&#{};{}", &line[..lead], c as u32, &t[c.len_utf8()..]))
}

/// The raw HTML `s` starts with, as it may sit among words (CommonMark 6.6): an open tag
/// with its attributes, a closing tag or a comment. Its length.
pub fn inline_html(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.first() != Some(&b'<') { return None }
    if let Some(r) = s.strip_prefix("<!--") { return r.find("-->").map(|k| 4 + k + 3).filter(|_| !r.starts_with('>') && !r.starts_with("->")) }
    let name = |k: usize| -> usize {
        if !b.get(k).is_some_and(u8::is_ascii_alphabetic) { return 0 }
        b[k..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'-').count()
    };
    if s.starts_with("</") {
        let n = name(2);
        if n == 0 { return None }
        let mut k = 2 + n;
        while b.get(k).is_some_and(u8::is_ascii_whitespace) { k += 1 }
        return (b.get(k) == Some(&b'>')).then_some(k + 1);
    }
    let n = name(1);
    if n == 0 { return None }
    let mut k = 1 + n;
    loop {
        let ws = b[k..].iter().take_while(|c| c.is_ascii_whitespace()).count();
        let at = k + ws;
        match b.get(at) {
            Some(b'>') => return Some(at + 1),
            Some(b'/') if b.get(at + 1) == Some(&b'>') => return Some(at + 2),
            Some(c) if ws > 0 && (c.is_ascii_alphabetic() || *c == b'_' || *c == b':') => {
                k = at + b[at..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-')).count();
                // `= value`, unquoted or in quotes.
                let ws2 = b[k..].iter().take_while(|c| c.is_ascii_whitespace()).count();
                if b.get(k + ws2) == Some(&b'=') {
                    k += ws2 + 1;
                    k += b[k..].iter().take_while(|c| c.is_ascii_whitespace()).count();
                    match b.get(k) {
                        Some(&q @ (b'"' | b'\'')) => k += 1 + b[k + 1..].iter().position(|&c| c == q)? + 1,
                        Some(_) => {
                            let v = b[k..].iter().take_while(|c| !c.is_ascii_whitespace() && !matches!(c, b'"' | b'\'' | b'=' | b'<' | b'>' | b'`')).count();
                            if v == 0 { return None }
                            k += v;
                        }
                        None => return None,
                    }
                }
            }
            _ => return None,
        }
    }
}

/// `![alt][label]` (or `![alt][]`, `![alt]`) filling the whole line, to a definition of the
/// text being read: its alt, src and width, as `image_line`'s.
fn ref_image_line(s: &str) -> Option<(String, String, Option<f32>)> {
    let r = s.strip_prefix('!')?;
    let (alt, src, _) = ref_link_at(r).filter(|l| l.2 == r.len())?;
    let (alt, width) = alt_width(alt);
    Some((md_inline(alt).text, src, width))
}

/// `![alt](src "title")` filling the whole line: its alt and src.
fn image_line(s: &str) -> Option<(&str, &str)> {
    let rest = s.strip_prefix("![")?;
    // (the first `](` not escaped: `\]` is the alt's own bracket, as the writer escapes it)
    let at = rest.match_indices("](").map(|(k, _)| k).find(|&k| !escaped(rest.as_bytes(), k))?;
    let (alt, tail) = (&rest[..at], &rest[at + 2..]);
    let inner = tail.strip_suffix(')')?;
    let src = inner.split_once([' ', '\t']).map_or(inner, |(a, _)| a);
    let src = src.trim_start_matches('<').trim_end_matches('>');
    (!src.is_empty() && !inner.contains(')')).then_some((alt, src))
}

/// Obsidian's `![alt|300](…)` / `![alt|300x200](…)`: the alt without its size, and the width.
pub fn alt_width(alt: &str) -> (&str, Option<f32>) {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let Some((a, size)) = alt.rsplit_once('|') else { return (alt, None) };
    let (w, h) = size.split_once('x').map_or((size, None), |(w, h)| (w, Some(h)));
    if !digits(w) || h.is_some_and(|h| !digits(h)) { return (alt, None) }
    (a.trim_end(), w.parse::<f32>().ok().filter(|w| *w > 0.))
}

/// `<img src="…" alt="…" width="…">` filling the whole line, as GitHub
/// READMEs and some editors write a picture: its alt, src and width in px
/// (`auto`, percentages and the height are left to the picture itself).
fn html_image_line(s: &str) -> Option<(String, String, Option<f32>)> {
    if !s.get(..4)?.eq_ignore_ascii_case("<img") || !s.ends_with('>') { return None; }
    let dom = html5ever::parse_document(RcDom::default(), Default::default()).from_utf8().read_from(&mut s.as_bytes()).ok()?;
    let body = find(&dom.document, "body")?;
    let kids = body.children.borrow();
    let [img] = &kids[..] else { return None };
    if tag(img).as_deref() != Some("img") { return None; }
    let src = attr(img, "src")?.trim().to_string();
    (!src.is_empty()).then(|| (attr(img, "alt").unwrap_or_default().trim().to_string(), src, width_px(img)))
}

/// A quote that is really a callout: GitHub's / Obsidian's `[!NOTE] Title`
/// first line, or the `💡 text` our own Markdown export writes. Unknown
/// `[!TYPE]`s still become a callout, with 💡. The type as written and its
/// folding sign (`+` / `-`) are kept (`md`), the title is a bold first paragraph.
fn md_callout(lines: &[&str], off: Off) -> Option<Block> {
    let first = lines.first()?.trim_start();
    let (emoji, hue, title, rest, md) = if let Some(r) = first.strip_prefix("[!") {
        let (ty, after) = r.split_once(']')?;
        // Ending in `-` it could not be told from a folding sign when written back.
        if ty.is_empty() || ty.ends_with('-') || !ty.chars().all(|c| c.is_ascii_alphabetic() || c == '-') { return None; }
        let (emoji, hue) = match ty.to_ascii_lowercase().as_str() {
            "note" | "info" | "todo" => ("ℹ️", "blue"),
            "abstract" | "summary" | "tldr" | "example" => ("📝", "purple"),
            "tip" | "hint" => ("💡", "green"),
            "success" | "check" | "done" => ("✅", "green"),
            "important" => ("❗", "purple"),
            "question" | "help" | "faq" => ("❓", "yellow"),
            "warning" | "attention" => ("⚠️", "yellow"),
            "caution" | "danger" | "error" | "failure" | "fail" | "missing" | "bug" => ("🚫", "red"),
            "quote" | "cite" => ("💬", "gray"),
            _ => ("💡", "orange"),
        };
        let fold = after.chars().next().filter(|c| matches!(c, '+' | '-'));
        let title = after[fold.map_or(0, char::len_utf8)..].trim();
        (emoji.to_string(), hue, (!title.is_empty()).then(|| title.to_string()), lines[1..].to_vec(), Some(format!("{ty}{}", fold.map(String::from).unwrap_or_default())))
    } else {
        // Our export: `> 💡 body`, first line only. Colours aren't exported: a new callout's.
        let (e, body) = first.split_once(' ')?;
        if !crate::emoji::is_emoji(e) { return None; }
        let mut rest = lines.to_vec();
        rest[0] = body;
        (e.to_string(), "orange", None, rest, None)
    };
    let mut kids = md_blocks(&rest, Off { quote: !off.file, ..off }, None);
    if let Some(t) = title {
        let mut t = md_inline(&t);
        let n = t.len();
        t.update_marks(0..n, |m| m.bold = true);
        kids.insert(0, Block::new(BlockKind::Text, t));
    }
    if kids.is_empty() { kids.push(Block::text("")); }
    let kind = BlockKind::Callout { emoji, bg: Some(ColorName(format!("light-{hue}"))), border: Some(ColorName(hue.into())), text_color: None, md };
    Some(Block::new(kind, RichText::default()).with_children(kids))
}

fn quote_line(s: &str) -> Option<&str> {
    if s == ">" {
        return Some("");
    }
    if let Some(r) = s.strip_prefix(['>', '\u{ff1e}']) {
        return Some(r.strip_prefix(' ').unwrap_or(r));
    }
    s.strip_prefix("》 ")
}

fn table_cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix(['|', '\u{ff5c}']).unwrap_or(t);
    let t = t.strip_suffix(['|', '\u{ff5c}']).filter(|x| !x.ends_with('\\')).unwrap_or(t);
    let mut cells = vec![];
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') || chars.peek() == Some(&'\u{ff5c}') => {
                cur.push('|');
                chars.next();
            }
            '|' | '\u{ff5c}' => cells.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

/// GFM pipe table at the start of `lines`: (table, lines used).
fn pipe_table(lines: &[&str]) -> Option<(Block, usize)> {
    let head = lines.first()?;
    let sep = lines.get(1)?;
    if !head.contains(['|', '\u{ff5c}']) {
        return None;
    }
    let seps = table_cells(sep);
    let ok = |c: &String| {
        let c = c.trim_matches([':', '\u{ff1a}']);
        !c.is_empty() && c.chars().all(|x| x == '-' || x == '\u{ff0d}')
    };
    if !seps.iter().all(ok) || !sep.contains(['-', '\u{ff0d}']) {
        return None;
    }
    let header = table_cells(head);
    let ncols = header.len();
    if ncols != seps.len() || ShareDepth::active() && ncols > 128 {
        return None;
    }
    let aligns: Vec<Align> = seps
        .iter()
        .map(|c| match (c.starts_with([':', '\u{ff1a}']), c.ends_with([':', '\u{ff1a}'])) {
            (true, true) => Align::Center,
            (false, true) => Align::Right,
            _ => Align::Left,
        })
        .collect();
    let mut n = 2;
    let mut rows = vec![header];
    while let Some(l) = lines.get(n) {
        if l.trim().is_empty() || !l.contains(['|', '\u{ff5c}']) {
            break;
        }
        if ShareDepth::active() && (rows.len() + 1) * ncols > 4096 { return None }
        rows.push(table_cells(l));
        n += 1;
    }
    let rows: Vec<Vec<TableCell>> = rows
        .into_iter()
        .map(|r| {
            (0..ncols)
                .map(|c| {
                    let mut b = Block::new(BlockKind::Text, md_inline(r.get(c).map_or("", String::as_str)));
                    b.align = aligns[c];
                    TableCell { blocks: vec![b], ..TableCell::empty() }
                })
                .collect()
        })
        .collect();
    let col_widths = pipe_table_widths(&rows, ncols);
    let mut t = Table { col_widths, header_rows: 1, header_col: false, caption: None, rows, nowrap: vec![] };
    t.repair();
    Some((Block::new(BlockKind::Table(t), RichText::default()), n))
}

/// What another app's copy pastes as, `html` its HTML read as blocks: those blocks, unless they are
/// only the picture beside them (a picture copied from a web page pastes as the picture). A
/// spreadsheet's copy (WPS, Excel, Numbers) also holds a picture of its cells; when its HTML gives
/// nothing better, the tab-separated text is the table, not the picture (飞书's). `None`: the
/// picture, or the text, pastes instead.
pub fn rich_paste(html: Option<Vec<Block>>, text: Option<&str>, has_image: bool) -> Option<Vec<Block>> {
    let pictures = |b: &[Block]| b.iter().all(|b| matches!(b.kind, BlockKind::Image { .. }));
    match html {
        Some(b) if !b.is_empty() && !(has_image && pictures(&b)) => Some(b),
        _ if has_image => text.and_then(tsv_table).map(|t| vec![t]),
        _ => None,
    }
}

/// Cells copied from a spreadsheet: rows on lines, cells split by tabs, a cell with a line break or
/// a quote in `"…"` (`""` a quote), as Excel and WPS write them. At least two columns.
pub fn tsv_table(text: &str) -> Option<Block> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.strip_suffix('\n').unwrap_or(&text);
    if !text.contains('\t') {
        return None;
    }
    let (mut rows, mut row, mut cell) = (vec![], vec![], String::new());
    let mut chars = text.chars().peekable();
    let mut start = true;
    while let Some(c) = chars.next() {
        match c {
            '"' if start => {
                // A quoted cell, up to its closing quote.
                while let Some(c) = chars.next() {
                    match c {
                        '"' if chars.peek() == Some(&'"') => { chars.next(); cell.push('"'); }
                        '"' => break,
                        c => cell.push(c),
                    }
                }
                start = false;
            }
            '\t' => { row.push(std::mem::take(&mut cell)); start = true; }
            '\n' => { row.push(std::mem::take(&mut cell)); rows.push(std::mem::take(&mut row)); start = true; }
            c => { cell.push(c); start = false; }
        }
    }
    row.push(cell);
    rows.push(row);
    let ncols = rows.iter().map(Vec::len).max()?;
    if ncols < 2 {
        return None;
    }
    let rows: Vec<Vec<TableCell>> = rows
        .into_iter()
        .map(|r| (0..ncols).map(|c| {
            let lines = r.get(c).map_or("", String::as_str).split('\n').map(|l| Block::new(BlockKind::Text, RichText::plain(l))).collect();
            TableCell { blocks: lines, ..TableCell::empty() }
        }).collect())
        .collect();
    let col_widths = pipe_table_widths(&rows, ncols);
    let mut t = Table { col_widths, header_rows: 0, header_col: false, caption: None, rows, nowrap: vec![] };
    t.repair();
    Some(Block::new(BlockKind::Table(t), RichText::default()))
}

/// Initial Markdown widths; saved DocxXML widths and manual resizing stay intact.
pub fn pipe_table_widths(rows: &[Vec<TableCell>], ncols: usize) -> Vec<f32> {
    use unicode_width::UnicodeWidthStr;
    let mut widths = vec![Table::MIN_WIDTH; ncols];
    for row in rows {
        for (c, cell) in row.iter().enumerate() {
            for b in &cell.blocks {
                let text = b.text.plain_text();
                let units = text.lines().map(UnicodeWidthStr::width).max().unwrap_or(0);
                // Approximate body text plus cell padding; prose wraps at 480px.
                widths[c] = widths[c].max((units as f32 * 8. + 24.).clamp(Table::MIN_WIDTH, 480.));
            }
        }
    }
    // Fit an ordinary text column when possible. Wide tables still scroll,
    // with at least the default width per column available on average.
    let total: f32 = widths.iter().sum();
    let budget = 720f32.max(ncols as f32 * Table::DEFAULT_WIDTH);
    if total > budget {
        let min = ncols as f32 * Table::MIN_WIDTH;
        let scale = (budget - min) / (total - min);
        widths.iter_mut().for_each(|w| *w = (Table::MIN_WIDTH + (*w - Table::MIN_WIDTH) * scale).floor());
    }
    widths
}

fn is_boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || "，。；：！？、）】》”’".contains(c))
}

/// The equation `rest` starts with (after `prev`), read as one in a line's words: its delimiter's
/// length and its source's.
pub fn math_at(prev: Option<char>, rest: &str) -> Option<(usize, usize)> {
    if !math_boundary(prev) { return None }
    for delim in ["$$", "$"] {
        if !rest.starts_with(delim) || rest[delim.len()..].starts_with('$') {
            continue;
        }
        let body = &rest[delim.len()..];
        // (an escaped `$` is none)
        let Some(end) = body.match_indices(delim).map(|(k, _)| k).find(|&k| !escaped(body.as_bytes(), k)) else { continue };
        let inner = &body[..end];
        let after = body[end + delim.len()..].chars().next();
        // A number after `$` is money only when the words run on to a later `$` (`$5 and $10`,
        // the second one after a space, as Pandoc reads it); `$2$` and `$0 < p < 2$` are math.
        let digit = delim == "$" && is_money(inner);
        if digit || inner.trim().is_empty() || inner.starts_with(' ') || !math_boundary(after) || after == Some('$') {
            continue;
        }
        return Some((delim.len(), end));
    }
    None
}

pub fn math_boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || c.is_ascii_punctuation() || "，。；：！？、（）【】《》“”‘’".contains(c))
}

pub fn markdown_equation_source(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'\\') && bytes.get(i + 2).is_some_and(u8::is_ascii_alphabetic) {
            out.push('\\');
            i += 2;
        } else {
            let c = src[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// `$`…`$` around `inner` reads as two amounts, not an equation: a number after the first `$`,
/// no operator, and a space before the second (`$5 and $10`).
pub fn is_money(inner: &str) -> bool {
    inner.starts_with(|c: char| c.is_ascii_digit()) && !is_numeric_math(inner) && inner.ends_with(char::is_whitespace)
}

pub fn is_numeric_math(src: &str) -> bool {
    src.contains('\\') || src.contains('=') || src.contains('+') || src.contains('/') || src.contains("×") || src.contains("÷")
}

/// Inline Markdown: code spans, equations, links, bare URLs and the emphasis
/// rules of the live shortcuts (`~x~` is underline), and paired `<u>…</u>`
/// (how Markdown export writes underline; no other HTML). Paste turns escapes,
/// images and `<…>` autolinks off.
/// A numeric character reference at the start of `s` (`&#32;`, `&#xA0;`):
/// the character and the reference's length.
pub fn char_ref(s: &str) -> Option<(char, usize)> {
    let body = s.strip_prefix("&#")?;
    let (hex, digits) = match body.strip_prefix(['x', 'X']) { Some(h) => (true, h), None => (false, body) };
    let n = digits.bytes().take_while(|b| if hex { b.is_ascii_hexdigit() } else { b.is_ascii_digit() }).count();
    if n == 0 || n > if hex { 6 } else { 7 } || digits.as_bytes().get(n) != Some(&b';') { return None; }
    let ch = char::from_u32(u32::from_str_radix(&digits[..n], if hex { 16 } else { 10 }).ok()?).filter(|&c| c != '\0')?;
    Some((ch, s.len() - digits.len() + n + 1))
}

pub fn md_inline(s: &str) -> RichText {
    let Some(_depth) = ShareDepth::enter() else { return RichText::plain(s) };
    let mut out = RichText::default();
    let mut plain = String::new();
    let flush = |plain: &mut String, out: &mut RichText| {
        if !plain.is_empty() {
            out.push(plain, Marks::default());
            plain.clear();
        }
    };
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let c = rest.chars().next().unwrap();
        let prev = s[..i].chars().next_back();
        // `\*`, `\_`, `\<` …: the character itself (CommonMark), which is how
        // Markdown export writes them.
        if c == '\\' && let Some(next) = rest[1..].chars().next().filter(char::is_ascii_punctuation) {
            plain.push(next);
            i += 1 + next.len_utf8();
            continue;
        }
        // `<br>`, a line break inside the block, and `&#32;`, a character
        // (a space a line would lose), as Markdown files are written.
        if c == '<' && let Some(t) = ["<br>", "<br/>", "<br />"].into_iter().find(|t| rest.get(..t.len()).is_some_and(|r| r.eq_ignore_ascii_case(t))) {
            plain.push('\n');
            i += t.len();
            continue;
        }
        if c == '&' && let Some((ch, n)) = char_ref(rest) {
            plain.push(ch);
            i += n;
            continue;
        }
        // Code span.
        if c == '`' {
            let n = rest.bytes().take_while(|&b| b == b'`').count();
            let delim = &rest[..n];
            if let Some(end) = find_run(&rest[n..], delim, b'`') {
                let inner = &rest[n..n + end];
                let inner = if inner.len() > 2 && inner.starts_with(' ') && inner.ends_with(' ') { &inner[1..inner.len() - 1] } else { inner };
                if !inner.is_empty() {
                    flush(&mut plain, &mut out);
                    out.push(inner, Marks { code: true, ..Marks::default() });
                    i += n + end + n;
                    continue;
                }
            }
            plain.push_str(delim);
            i += n;
            continue;
        }
        // Equations: `$$x$$` and `$x$` with whitespace/line boundaries.
        if c == '$' && let Some((n, end)) = math_at(prev, rest) {
            flush(&mut plain, &mut out);
            out.push(crate::model::EQUATION, Marks { inline: Some(crate::docxml::to_inline(InlineKind::Equation(markdown_equation_source(&rest[n..n + end])))), ..Marks::default() });
            i += n * 2 + end;
            continue;
        }
        if let Some(body) = rest.strip_prefix("![[") && let Some((inner, _)) = body.split_once("]]")
            && !inner.contains(['[', ']', '\n']) {
            let end = inner.len() + 5;
            plain.push_str(&rest[..end]);
            i += end;
            continue;
        }
        // `[^id]`: a footnote reference; `[^id]:` opening the block is its definition, text.
        if c == '[' && prev != Some('!') && let Some((id, n)) = footnote_ref(rest) && !(i == 0 && rest[n..].starts_with(':')) && !rest[n..].starts_with('(') {
            flush(&mut plain, &mut out);
            out.push(crate::model::EQUATION, Marks { inline: Some(crate::docxml::to_inline(InlineKind::Footnote(id.to_string()))), ..Marks::default() });
            i += n;
            continue;
        }
        if c == '[' && prev != Some('!') && let Some((inside, _)) = rest.strip_prefix("[[").and_then(|s| s.split_once("]]"))
            && !inside.contains(['[', ']', '\n']) {
            let (target, label) = inside.split_once('|').unwrap_or((inside, inside));
            if !target.trim().is_empty() && !label.is_empty() {
                flush(&mut plain, &mut out);
                out.push(label, Marks { link: Some(format!("quiet-wiki:{inside}")), ..Default::default() });
                i += inside.len() + 4;
                continue;
            }
        }
        // Links `[text](url)`.
        if c == '!' && rest.starts_with("![") && let Some(used) = link_at(&rest[1..]).map(|l| l.2).or_else(|| ref_link_at(&rest[1..]).map(|l| l.2)) {
            plain.push_str(&rest[..used + 1]);
            i += used + 1;
            continue;
        }
        if c == '[' {
            let open = 0;
            if let Some((label, url, used)) = link_at(&rest[open..]) {
                flush(&mut plain, &mut out);
                let mut t = md_inline(label);
                if t.is_empty() {
                    t = RichText::plain(url);
                }
                let len = t.len();
                t.update_marks(0..len, |m| m.link = Some(url.to_string()));
                out.append(&t);
                i += open + used;
                continue;
            }
            if let Some((label, url, used)) = ref_link_at(rest) {
                flush(&mut plain, &mut out);
                let mut t = md_inline(label);
                if t.is_empty() { t = RichText::plain(&url); }
                let len = t.len();
                t.update_marks(0..len, |m| m.link = Some(url.clone()));
                out.append(&t);
                i += used;
                continue;
            }
        }
        if c == '\u{3010}' && let Some((label, url, used)) = cjk_link_at(rest) {
            flush(&mut plain, &mut out);
            let mut t = md_inline(label);
            if t.is_empty() {
                t = RichText::plain(url);
            }
            let len = t.len();
            t.update_marks(0..len, |m| m.link = Some(url.to_string()));
            out.append(&t);
            i += used;
            continue;
        }
        // Bare URLs (they get links when drawn).
        if (c == 'h' || c == 'w') && !prev.is_some_and(|p| p.is_alphanumeric())
            && let Some(n) = bare_url(rest) {
            let url = &rest[..n];
            flush(&mut plain, &mut out);
            let href = if url.starts_with("www.") { format!("https://{url}") } else { url.to_string() };
            out.push(url, Marks { link: Some(href), ..Marks::default() });
            i += n;
            continue;
        }
        if let Some(body) = rest.strip_prefix("<u>") && let Some(end) = find_u_close(body).filter(|&e| e > 0) {
            flush(&mut plain, &mut out);
            let mut t = md_inline(&body[..end]);
            let len = t.len();
            t.update_marks(0..len, |m| m.underline = true);
            out.append(&t);
            i += 3 + end + 4;
            continue;
        }
        // `＊强调＊` / `＊＊加粗＊＊`: only a closed pair is emphasis; a lone `＊` stays itself.
        if c == '＊' {
            let n = rest.chars().take_while(|&x| x == '＊').count();
            let run = &rest[..n * 3];
            if n <= 3 && let Some(end) = find_wide_run(&rest[run.len()..], run) {
                let inner = &rest[run.len()..run.len() + end];
                if !inner.starts_with(char::is_whitespace) && !inner.ends_with(char::is_whitespace) {
                    flush(&mut plain, &mut out);
                    let mut t = md_inline(inner);
                    let len = t.len();
                    t.update_marks(0..len, |m| { m.bold |= n != 1; m.italic |= n != 2; });
                    out.append(&t);
                    i += run.len() * 2 + end;
                    continue;
                }
            }
            plain.push_str(run);
            i += run.len();
            continue;
        }
        // Emphasis.
        if matches!(c, '*' | '_' | '~') {
            let n = rest.bytes().take_while(|&b| b == c as u8).count();
            let run = &rest[..n];
            let rule: Option<fn(&mut Marks)> = match (c, n) {
                ('*' | '_', 3) => Some(|m| {
                    m.bold = true;
                    m.italic = true
                }),
                ('*' | '_', 2) => Some(|m| m.bold = true),
                ('*' | '_', 1) => Some(|m| m.italic = true),
                ('~', 2) => Some(|m| m.strike = true),
                ('~', 1) if !FILE.with(|f| f.get()) => Some(|m| m.underline = true),
                _ => None,
            };
            let bounded = c == '_' || (c == '~' && n == 1);
            if let Some(set) = rule
                && (!bounded || is_boundary(prev))
                && let Some(end) = if bounded { find_run(&rest[n..], run, c as u8) } else { find_closer(&rest[n..], run, c as u8) }
            {
                let inner = &rest[n..n + end];
                let after = rest[n + end + n..].chars().next();
                if !inner.starts_with(char::is_whitespace) && !inner.ends_with(char::is_whitespace) && (!bounded || is_boundary(after)) {
                    flush(&mut plain, &mut out);
                    let mut t = md_inline(inner);
                    let len = t.len();
                    t.update_marks(0..len, set);
                    out.append(&t);
                    i += n + end + n;
                    continue;
                }
            }
            plain.push_str(run);
            i += n;
            continue;
        }
        plain.push(c);
        i += c.len_utf8();
    }
    flush(&mut plain, &mut out);
    out
}

/// `[^id]` at the start of `s`: the id and the bytes used. An id is what
/// Obsidian and GFM take: no spaces or brackets.
pub fn footnote_ref(s: &str) -> Option<(&str, usize)> {
    let body = s.strip_prefix("[^")?;
    let end = body.find(']')?;
    let id = &body[..end];
    (!id.is_empty() && !id.contains(|c: char| c.is_whitespace() || matches!(c, '[' | '^' | '\\'))).then_some((id, end + 3))
}

/// A footnote's definition line `[^id]: text`: its id.
pub fn footnote_def(s: &str) -> Option<&str> {
    footnote_ref(s).filter(|(_, n)| s[*n..].starts_with(':')).map(|(id, _)| id)
}

/// Offset of the `</u>` closing an opened `<u>`: nested pairs count, escapes
/// and code spans are skipped (a tag inside code is text).
fn find_u_close(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with('\\') && rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) { i += 2; continue; }
        if rest.starts_with('`') {
            let n = rest.bytes().take_while(|&b| b == b'`').count();
            i += find_run(&rest[n..], &rest[..n], b'`').map_or(n, |end| n + end + n);
            continue;
        }
        if rest.starts_with("<u>") { depth += 1; i += 3; continue; }
        if rest.starts_with("</u>") {
            if depth == 0 { return Some(i); }
            depth -= 1;
            i += 4;
            continue;
        }
        i += rest.chars().next().unwrap().len_utf8();
    }
    None
}

/// `find_run` for a run of `＊` (not part of a longer one), non-empty match only.
fn find_wide_run(s: &str, delim: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(k) = s[from..].find(delim) {
        let at = from + k;
        if at > 0 && !s[..at].ends_with('＊') && !s[at + delim.len()..].starts_with('＊') { return Some(at); }
        from = at + delim.len();
    }
    None
}

/// Offset in `s` of a delimiter run exactly equal to `delim` (not part of a
/// longer run of `ch`), skipping a non-empty match only.
fn find_run(s: &str, delim: &str, ch: u8) -> Option<usize> {
    let b = s.as_bytes();
    let mut from = 0;
    while let Some(at) = next_delim(s, from, delim) {
        // (`\_` is the character, not a delimiter; in code a backslash is itself)
        let literal = |i: usize| ch != b'`' && escaped(b, i);
        if literal(at) { from = at + 1; continue }
        let before_ok = at == 0 || b[at - 1] != ch || literal(at - 1);
        let after_ok = b.get(at + delim.len()) != Some(&ch);
        if at > 0 && before_ok && after_ok {
            return Some(at);
        }
        from = at + delim.len().max(1);
        // Skip the rest of a longer run.
        while b.get(from) == Some(&ch) {
            from += 1;
        }
    }
    None
}

/// Where `delim` next is in `s` from `from`, past code spans (a code span's characters are its
/// words, CommonMark) unless it is a code span's.
fn next_delim(s: &str, mut from: usize, delim: &str) -> Option<usize> {
    let b = s.as_bytes();
    loop {
        let at = from + s.get(from..)?.find(delim)?;
        let tick = if delim.starts_with('`') { None } else { s[from..at].match_indices('`').map(|(k, _)| from + k).find(|&k| !escaped(b, k)) };
        let Some(k) = tick else { return Some(at) };
        from = code_span_end(b, k);
    }
}

/// The end of the code span whose backticks start at `at` (just past them where none close it).
fn code_span_end(b: &[u8], at: usize) -> usize {
    let run = |at: usize| b[at..].iter().take_while(|&&x| x == b'`').count();
    let n = run(at);
    let mut j = at + n;
    while j < b.len() {
        if b[j] != b'`' { j += 1; continue }
        let m = run(j);
        if m == n { return j + m }
        j += m;
    }
    at + n
}

/// Whether the byte at `at` follows an odd number of backslashes.
fn escaped(b: &[u8], at: usize) -> bool {
    b[..at].iter().rev().take_while(|&&c| c == b'\\').count() % 2 == 1
}

/// `find_run` for `*` and `~`: the first run that closes `delim`, which may also be a longer
/// run starting with it whose rest opens what follows (`**a***b*`, bold then italic, as
/// CommonMark reads it); CommonMark's rule of 3 keeps `*a**b**c*` an italic around a bold.
fn find_closer(s: &str, delim: &str, ch: u8) -> Option<usize> {
    let b = s.as_bytes();
    let n = delim.len();
    let mut from = 0;
    while let Some(at) = next_delim(s, from, delim) {
        if escaped(b, at) { from = at + 1; continue }
        let len = b[at..].iter().take_while(|&&x| x == ch).count();
        if at > 0 && (b[at - 1] != ch || escaped(b, at - 1)) {
            if len == n { return Some(at); }
            let opens = s[at + len..].chars().next().is_some_and(|c| !c.is_whitespace());
            if (1..=3).contains(&(len - n)) && opens && (!(n + len).is_multiple_of(3) || n.is_multiple_of(3) && len.is_multiple_of(3)) { return Some(at); }
        }
        from = at + len.max(1);
    }
    None
}

/// `[label](url "title")` at the start of `s`: (label, url, bytes used).
fn link_at(s: &str) -> Option<(&str, &str, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'[') {
        return None;
    }
    let mut depth = 0;
    let mut close = None;
    let mut k = 0;
    while k < b.len() {
        let c = b[k];
        k += 1;
        match c {
            // (`\[`, `\]` are the brackets themselves, as the writer escapes them)
            b'[' | b']' if escaped(b, k - 1) => {}
            // A code span's brackets are its words (CommonMark): past it.
            b'`' if !escaped(b, k - 1) => k = code_span_end(b, k - 1),
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(k - 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let rest = &s[close + 1..];
    let inner = rest.strip_prefix('(')?;
    let end = inner.find(')')?;
    let target = inner[..end].trim();
    let url = if let Some(inner) = target.strip_prefix('<').and_then(|s| s.split_once('>')) { inner.0 } else { target.split_whitespace().next().unwrap_or("").trim_matches(['<', '>']) };
    if url.is_empty() || !(link_ok(url) || relative_link(url) || url.starts_with("www.")
        || ShareDepth::active() && (crate::share_markdown::attachment_id(url).is_some() || url.starts_with("tel:") || url.starts_with("/n/"))) {
        return None;
    }
    Some((&s[1..close], url, close + 1 + 1 + end + 1))
}

/// The length of the bare address `s` starts with, as read in a line's words (`https://…`, `www.…`).
pub fn bare_url(s: &str) -> Option<usize> {
    let l = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    if !(l.starts_with("https://") || l.starts_with("http://") || l.starts_with("www.")) { return None }
    // (an escape ends it: `\~` after an address is the text's `~`, as the writer escapes it)
    let escape = |k: usize| s[k..].starts_with('\\') && s[k + 1..].starts_with(|c: char| c.is_ascii_punctuation());
    let end = s.char_indices().find(|&(k, c)| c.is_whitespace() || "<>\"'`".contains(c) || !c.is_ascii() || escape(k)).map_or(s.len(), |(k, _)| k);
    let url = s[..end].trim_end_matches(|c: char| ".,;:!?)]}*_~".contains(c));
    let host = url.splitn(2, "://").last().unwrap_or("");
    (host.len() > 3 && host.contains('.')).then_some(url.len())
}

/// `【label】(url)` or `【label】（url）` at the start of `s`.
fn cjk_link_at(s: &str) -> Option<(&str, &str, usize)> {
    let (label, tail) = s.strip_prefix('\u{3010}')?.split_once('\u{3011}')?;
    let (inner, close_ch) = tail
        .strip_prefix('(')
        .map(|inner| (inner, ')'))
        .or_else(|| tail.strip_prefix('\u{ff08}').map(|inner| (inner, '\u{ff09}')))?;
    let end = inner.find(close_ch)?;
    let url = inner[..end].trim();
    let used = s.len() - inner.len() + end + close_ch.len_utf8();
    (!url.is_empty() && (link_ok(url) || url.starts_with("www."))).then_some((label, url, used))
}

#[cfg(test)]
mod tests {
    use super::html_to_blocks;

    fn table_of(b: &[super::Block]) -> Option<&super::Table> {
        match b { [one] => match &one.kind { super::BlockKind::Table(t) => Some(t), _ => None }, _ => None }
    }

    fn cell_text(t: &super::Table, r: usize, c: usize) -> String {
        t.rows[r][c].blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn wps_sheet_page_is_a_table() {
        // WPS 表格's HTML Format: the whole page, Office conditional comments and styles in the head,
        // the fragment markers inside the row.
        let page = "<html xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\" xmlns=\"http://www.w3.org/TR/REC-html40\">\r\n<head>\r\n<meta http-equiv=Content-Type content=\"text/html; charset=utf-8\">\r\n<meta name=ProgId content=Excel.Sheet>\r\n<meta name=Generator content=\"WPS Office ET\">\r\n<!--[if gte mso 9]><xml><x:ExcelWorkbook><x:ExcelWorksheets><x:ExcelWorksheet><x:Name>Sheet1</x:Name></x:ExcelWorksheet></x:ExcelWorksheets></x:ExcelWorkbook></xml><![endif]-->\r\n<style>\r\n<!--\r\n@page {margin:1in 0.75in;}\r\ntd {mso-number-format:General;}\r\n.et2 {font-weight:700;}\r\n-->\r\n</style>\r\n</head>\r\n<body link=\"blue\" vlink=\"purple\">\r\n<table width=\"144\" border=\"0\" cellpadding=\"0\" cellspacing=\"0\" style='width:108pt;border-collapse:collapse;table-layout:fixed;'>\r\n<col width=\"72\" span=\"2\" style='width:54pt;'/>\r\n<tr height=\"19\" style='height:14.25pt;'>\r\n<!--StartFragment-->\r\n<td class=\"et2\" height=\"19\" width=\"72\" style='height:14.25pt;width:54pt;' x:str>能力</td>\r\n<td class=\"et2\" width=\"72\" style='width:54pt;' x:str>常用中间件</td>\r\n</tr>\r\n<tr height=\"19\" style='height:14.25pt;'>\r\n<td height=\"19\" style='height:14.25pt;' x:str>CI/CD</td>\r\n<td x:num>12</td>\r\n<!--EndFragment-->\r\n</tr>\r\n</table>\r\n</body>\r\n</html>";
        let b = html_to_blocks(page);
        let t = table_of(&b).unwrap_or_else(|| panic!("{b:?}"));
        assert_eq!((t.rows.len(), t.rows[0].len()), (2, 2));
        assert_eq!((cell_text(t, 0, 1), cell_text(t, 1, 1)), ("常用中间件".into(), "12".into()));
    }

    /// #607: copied from a lazy-loading page, the pictures not yet scrolled to carry a placeholder in
    /// `src` and the picture in a data- attribute (公众号 `data-src`, 知乎 `data-actualsrc` /
    /// `data-original`), or only a `srcset`.
    #[test]
    fn lazy_pictures_paste_their_real_address() {
        let srcs = |html: &str| html_to_blocks(html).into_iter().filter_map(|b| match b.kind { super::BlockKind::Image { src, .. } => Some(src), _ => None }).collect::<Vec<_>>();
        let page = concat!(
            r#"<p>a</p><img src="https://mmbiz.qpic.cn/1.png" data-src="https://mmbiz.qpic.cn/1.png">"#,
            r#"<img src="data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%3E%3C/svg%3E" data-src="https://mmbiz.qpic.cn/2.png?wx_fmt=png">"#,
            r#"<img src="data:image/svg+xml;utf8,&lt;svg/&gt;" data-actualsrc="https://pic1.zhimg.com/3.jpg" data-original="https://pic1.zhimg.com/3_r.jpg">"#,
            r#"<img data-original="//pic2.zhimg.com/4.jpg">"#,
            r#"<img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" srcset="https://x.y/5-400.jpg 400w, https://x.y/5-800.jpg 800w">"#,
            r#"<img src="//cdn.x.y/6.png"><img src="data:image/png;base64,iVBORw0KGgo=">"#,
        );
        assert_eq!(srcs(page), [
            "https://mmbiz.qpic.cn/1.png", "https://mmbiz.qpic.cn/2.png?wx_fmt=png", "https://pic1.zhimg.com/3_r.jpg",
            "https://pic2.zhimg.com/4.jpg", "https://x.y/5-800.jpg", "https://cdn.x.y/6.png", "data:image/png;base64,iVBORw0KGgo=",
        ]);
    }

    #[test]
    fn sheet_with_its_picture_pastes_as_a_table() {
        let html = Some(html_to_blocks("<table><tr><td>a</td><td>b</td></tr></table>"));
        let b = super::rich_paste(html, Some("a\tb\n"), true).expect("the table");
        assert!(table_of(&b).is_some(), "{b:?}");
        // No HTML (or none of use): the tab-separated text, not the picture.
        let tsv = "能力\t常用中间件\r\nCI/CD\t\"Jenkins\nGitLab \"\"CI\"\"\"\r\n";
        for html in [None, Some(vec![]), Some(html_to_blocks("<img src=\"cells.png\">"))] {
            let b = super::rich_paste(html, Some(tsv), true).expect("the table");
            let t = table_of(&b).unwrap();
            assert_eq!((t.rows.len(), t.rows[0].len(), t.header_rows), (2, 2, 0));
            assert_eq!(cell_text(t, 1, 1), "Jenkins\nGitLab \"CI\"");
        }
    }

    #[test]
    fn a_picture_alone_pastes_as_the_picture() {
        // A screenshot (its text a file name), a picture copied from a web page (HTML of the image).
        assert!(super::rich_paste(None, None, true).is_none());
        assert!(super::rich_paste(None, Some("Screenshot 2026-12-08.png"), true).is_none());
        assert!(super::rich_paste(Some(html_to_blocks("<img src=\"https://x.y/a.png\">")), Some("https://x.y/a.png"), true).is_none());
        // Tab-separated text without a picture stays text, as before.
        assert!(super::rich_paste(None, Some("a\tb"), false).is_none());
        assert!(super::tsv_table("one column\nonly").is_none());
    }

    #[test]
    fn divider_as_before() {
        // The rule `divider` had when it built a string per line.
        let old = |line: &str| {
            let t: String = line.trim().chars().filter(|c| *c != ' ').collect();
            matches!(t.as_str(), "---" | "***" | "___") || (t.len() > 3 && t.len() < 6 && t.chars().all(|c| c == '-'))
        };
        for line in ["---", "***", "___", "----", "-----", "------", "- - -", " * * * ", "__", "--", "-", "", "  ", "****", "____",
                     "-*-", "--- x", "—", "-\t--", "\t---\t", "- -- --", "──", "***_", "_ _ _ _"] {
            assert_eq!(super::divider(line), old(line), "{line:?}");
        }
        assert!(crate::emoji::is_emoji("💡") && !crate::emoji::is_emoji("x") && !crate::emoji::is_emoji(""));
    }
    use crate::docxml;
    use crate::model::{Document, RichText};

    fn xml(html: &str) -> String {
        docxml::serialize(&Document { blocks: html_to_blocks(html), ..Default::default() })
    }

    #[test]
    fn blocks_and_marks() {
        let x = xml(
            "<meta charset='utf-8'><h2>Title</h2><p>a <b>bold</b> and <a href=\"https://x.y/\">link</a></p>\
             <ul><li>one<ul><li>sub</li></ul></li><li><input type=checkbox checked> done</li></ul>\
             <ol start=3><li>three</li></ol><blockquote><p>q</p></blockquote><hr><pre><code class=\"language-rust\">fn x() {}\n</code></pre>",
        );
        assert!(x.contains("<h2>Title</h2>"), "{x}");
        assert!(x.contains("<p>a <b>bold</b> and <a href=\"https://x.y/\">link</a></p>"), "{x}");
        assert!(x.contains("<li>one"), "{x}");
        assert!(x.contains("sub"), "{x}");
        assert!(x.contains("<checkbox done=\"true\">done</checkbox>"), "{x}");
        assert!(x.contains("<li seq=\"3\">three</li>"), "{x}");
        assert!(x.contains("<blockquote>"), "{x}");
        assert!(x.contains("<hr/>"), "{x}");
        assert!(x.contains("lang=\"rust\""), "{x}");
        assert!(x.contains("<code>fn x() {}</code></pre>"), "{x}");
    }

    #[test]
    fn feishu_todo_and_callout() {
        let x = xml("<ul class=\"list-done1\"><li data-list=\"done\"><div>t</div></li></ul>\
             <div class=\"zoneType-calloutBlock\"><div class=\"callout-container\" data-emoji-id=\"chestnut\">\
             <div class=\"callout-block\" style=\"background-color:rgb(255,245,235);border-color:rgb(254,212,164);\"><div>c</div></div></div></div>");
        assert!(x.contains("<checkbox done=\"true\">t</checkbox>"), "{x}");
        assert!(x.contains("<callout emoji=\"🌰\" background-color=\"light-orange\" border-color=\"orange\">"), "{x}");
    }

    #[test]
    fn feishu_numbered_heading_is_one_heading() {
        // Feishu's H3 with 标题自动编号 is a heading in a list item (#594): one numbered heading, not
        // an empty item and the heading on a line of its own; the list's items around it stay items.
        let x = xml("<ol><li><h3>一H3标题加序号</h3></li><li><div>有序列表</div></li><li><h3>二H3标题加序号</h3></li></ol><ul><li><h2>要点</h2></li></ul>");
        assert!(x.contains("<h3 seq=\"auto\">一H3标题加序号</h3>\n<ol>\n  <li>有序列表</li>\n</ol>\n<h3 seq=\"auto\">二H3标题加序号</h3>"), "{x}");
        assert!(x.contains("<h2>要点</h2>") && !x.contains("<li></li>"), "{x}");
    }

    #[test]
    fn google_docs_wrapper_is_not_bold() {
        let x = xml("<b style=\"font-weight:normal;\" id=\"docs-internal-guid-1\"><p dir=\"ltr\"><span style=\"font-weight:700\">B</span><span> plain</span></p></b>");
        assert!(x.contains("<p><b>B</b> plain</p>"), "{x}");
    }

    #[test]
    fn whitespace_and_breaks() {
        let x = xml("<div>\n  line one <br>\n  line   two\n</div><p></p><div>x</div>");
        assert!(x.contains("<p>line one</p>\n<p>line two</p>\n<p></p>\n<p>x</p>"), "{x}");
    }

    #[test]
    fn markdown_callouts() {
        let md = |s: &str| docxml::serialize(&Document { blocks: super::markdown_to_blocks(s, Default::default()), ..Default::default() });
        let x = md("> [!WARNING]\n> Pass a pointer.\n");
        assert!(x.contains("<callout emoji=\"⚠️\" background-color=\"light-yellow\" border-color=\"yellow\" md-type=\"WARNING\">\n  <p>Pass a pointer.</p>\n</callout>"), "{x}");
        let x = md("> [!tip]- Folded title\n> body\n");
        assert!(x.contains("emoji=\"💡\"") && x.contains("<p><b>Folded title</b></p>\n  <p>body</p>"), "{x}");
        // What our own export writes comes back a callout.
        let x = md("> 🌰 nut\n");
        assert!(x.contains("<callout emoji=\"🌰\"") && x.contains("<p>nut</p>"), "{x}");
        // Plain quotes, and `[!x]` that is not a marker, stay quotes.
        for q in ["> just a quote\n", "> [!] x\n", "> [!a b] x\n", "> [!x-] x\n", "> :) hi\n"] { assert!(md(q).contains("<blockquote>"), "{q}: {}", md(q)); }
        // A Markdown file edited as itself too, its type kept to be written back.
        let off = super::Off { file: true, alt: true, ..Default::default() };
        let x = docxml::serialize(&Document { blocks: super::markdown_to_blocks("> [!NOTE]+\n> x\n", off), ..Default::default() });
        assert!(x.contains("md-type=\"NOTE+\""), "{x}");
    }

    #[test]
    fn markdown() {
        let x = docxml::serialize(&Document {
            title: RichText::default(),
            blocks: super::markdown_to_blocks(
                "# H1\n\nSome **bold** and *it* and ~u~ and `c` [l](https://a.b/c)\n- a\n  - b\n- [x] t\n3. three\n4. four\n> q\n\n---\n```rust\nfn main() {}\n```\n| A | B |\n|---|:-:|\n| 1 | 2 |\n",
                Default::default(),
            ),
            ..Default::default()
        });
        assert!(x.contains("<h1>H1</h1>"), "{x}");
        assert!(x.contains("<b>bold</b>"), "{x}");
        assert!(x.contains("<em>it</em>"), "{x}");
        assert!(x.contains("<u>u</u>"), "{x}");
        assert!(x.contains("<code>c</code>"), "{x}");
        assert!(x.contains("<a href=\"https://a.b/c\">l</a>"), "{x}");
        assert!(x.contains("<li>a"), "{x}");
        assert!(x.contains("<checkbox done=\"true\">t</checkbox>"), "{x}");
        assert!(x.contains("<li seq=\"3\">three</li>"), "{x}");
        assert!(x.contains("<li>four</li>"), "{x}");
        assert!(x.contains("<blockquote>"), "{x}");
        assert!(x.contains("<hr/>"), "{x}");
        assert!(x.contains("fn main() {}"), "{x}");
        assert!(x.contains("<table"), "{x}");
    }

    #[test]
    fn markdown_underline_tags() {
        let under = |s: &str| { let t = super::md_inline(s); t.spans().filter(|(_, m)| m.underline).map(|(r, _)| t.text[r].to_string()).collect::<Vec<_>>().join("|") };
        assert_eq!(under("a <u>b</u> c"), "b");
        // Found by the format fuzzer: emphasis right after emphasis, as the Markdown writer puts it
        // (closing and opening delimiters run together), reads as written.
        let marks = |s: &str| super::md_inline(s).spans().map(|(_, m)| (m.bold, m.italic, m.strike)).collect::<Vec<_>>();
        let (b, i, bi, st) = ((true, false, false), (false, true, false), (true, true, false), (false, false, true));
        assert_eq!(marks("**a***b*"), [b, i]);
        assert_eq!(marks("*a***b**"), [i, b]);
        assert_eq!(marks("***😀*****e**"), [bi, b]);
        assert_eq!(marks("~~a~~~~b~~"), [st]);
        assert_eq!(marks("*a**b**c*"), [i, bi, i]);
        assert_eq!(super::md_inline("**a***").text, "**a***");
        // An escaped delimiter is the character, even where it could close.
        assert_eq!(marks("**\\***|"), [b, (false, false, false)]);
        assert_eq!(super::md_inline("**\\***|").text, "*|");
        assert_eq!(super::md_inline("*a\\*b*").text, "a*b");
        assert_eq!(super::md_inline("_a\\_b_").text, "a_b");
        assert_eq!(under("<u>a <u>b</u> c</u>"), "a b c");
        assert_eq!(under("<u>a `</u>` b</u>"), "a |</u>| b");
        // Unpaired, empty, escaped or other tags stay text.
        for s in ["a <u>b", "b</u> c", "<u></u>", "\\<u>b\\</u>", "<U>b</U>", "<b>x</b>", "`<u>b</u>`"] {
            assert_eq!(under(s), "", "{s}");
        }
        assert_eq!(super::md_inline("a <u>b").text, "a <u>b");
        assert_eq!(super::md_inline("\\<u>b\\</u>").text, "<u>b</u>");
        // Opening a Markdown file and pasting read it the same.
        for off in [super::Off::default(), super::Off { file: true, ..Default::default() }] {
            let b = super::markdown_to_blocks("# <u>t</u>\n\n- <u>x</u>\n", off);
            assert!(b.iter().all(|b| b.text.spans().all(|(_, m)| m.underline)), "{b:?}");
        }
    }

    #[test]
    fn markdown_display_math() {
        for (src, equation) in [
            ("$$V = I R$$", "V = I R"),
            ("$$\nV &= I R \\\\\nQ_c &= 2I\n$$", "V &= I R \\\\\nQ_c &= 2I"),
        ] {
            let blocks = super::markdown_to_blocks(src, Default::default());
            assert_eq!(blocks.len(), 1, "{src}: {blocks:?}");
            assert_eq!(blocks[0].text.text, crate::model::EQUATION);
            let inline = blocks[0].text.spans().next().unwrap().1.inline.clone().unwrap();
            assert_eq!(inline.equation().unwrap(), equation);
        }
    }

    #[test]
    fn detects_math() {
        assert!(super::has_math("$$\nx\n$$"));
        assert!(super::has_math("$$x$$"));
        assert!(super::has_math("存储。$1{,}000 / 30 = 33{,}000{,}000$。"));
        assert!(!super::has_math("$$\nx"));
        assert!(!super::has_math("costs $5"));
        assert!(!super::has_math("```\n$1 / 2 = 3$\n```"));
    }

    #[test]
    fn math_detection_ignores_unclosed_fences() {
        assert!(super::has_math("```rust\n$1 / 2 = 3$\n```\n$1 / 2 = 3$"));
        assert!(!super::has_math("```math\n$1 / 2 = 3$\n```math"));
    }

    #[test]
    fn markdown_math_from_chat_latex() {
        let t = super::md_inline("存储。$10 亿页 \\\\times 500k = 500 TB$。");
        let equations: Vec<_> = t.spans().filter_map(|(_, m)| m.inline.as_ref().and_then(|i| i.equation().map(str::to_string))).collect();
        assert_eq!(equations, vec!["10 亿页 \\times 500k = 500 TB"]);
    }

    #[test]
    fn emphasis_after_chinese_punctuation() {
        let t = super::md_inline("中文，_强调_，后续");
        assert_eq!(t.text, "中文，强调，后续");
        assert!(t.spans().any(|(_, m)| m.italic), "{t:?}");
    }

    #[test]
    fn math_delimiters_and_latex_line_breaks() {
        let t = super::md_inline("Total: $x / 2$; costs $5 and $10 not math, matrix $a \\\\ b$ is.");
        let equations: Vec<_> = t.spans().filter_map(|(_, m)| m.inline.as_ref().and_then(|i| i.equation().map(str::to_string))).collect();
        assert_eq!(equations, vec!["x / 2", "a \\\\ b"]);
    }

    /// Reported from a chat answer pasted in: a number alone, or one starting an inequality, is
    /// math between `$`s (as Pandoc reads it); only words running on to a later `$` are money.
    #[test]
    fn numbers_between_dollars_are_math() {
        let eqs = |s: &str| super::md_inline(s).spans().filter_map(|(_, m)| m.inline.as_ref().and_then(|i| i.equation().map(str::to_string))).collect::<Vec<_>>();
        assert_eq!(eqs("收敛半径为 $2$。在 $x = 2$ 处"), vec!["2", "x = 2"]);
        assert_eq!(eqs("取交集得 $0 < p < 2$。当 $p = 0$ 时"), vec!["0 < p < 2", "p = 0"]);
        assert_eq!(eqs("tax($7$)"), vec!["7"]);
        assert!(eqs("costs $5 and $10").is_empty());
        assert!(eqs("from $5 to $10, or $20/$30").is_empty());
    }

    #[test]
    fn markdown_html_images() {
        use crate::model::BlockKind;
        let off = super::Off { file: true, alt: true, ..Default::default() };
        let img = |line: &str| match super::markdown_to_blocks(line, off).as_slice() {
            [b] => match &b.kind { BlockKind::Image { src, width, caption, .. } => Some((src.clone(), *width, caption.clone())), _ => None },
            _ => None,
        };
        assert_eq!(img(r#"<img src="https://file.oss/image.png" alt="" width="auto" height="auto" >"#), Some(("https://file.oss/image.png".into(), None, None)));
        assert_eq!(img(r#"<IMG SRC='img/a b.png' alt="Cat" width="300" />"#), Some(("img/a b.png".into(), Some(300.), Some("Cat".into()))));
        assert_eq!(img(r#"<img src="a.png" style="width: 120px" height="50%">"#), Some(("a.png".into(), Some(120.), None)));
        assert_eq!(img(r#"<img src="https://x.y/a.png?a=1&amp;b=2">"#).map(|i| i.0), Some("https://x.y/a.png?a=1&b=2".into()));
        // Anything else on the line, or no src: not a picture.
        for line in [r#"<img src="a.png"> and text"#, r#"<img alt="x">"#, r#"<img src="">"#, "<imgx src=\"a.png\">", r#"<img src="a.png"><img src="b.png">"#] {
            assert_eq!(img(line), None, "{line}");
        }
        // Pasting keeps it as text, as with `![](…)`.
        assert!(matches!(super::markdown_to_blocks(r#"<img src="a.png">"#, super::Off::default())[0].kind, BlockKind::Text));
    }

    #[test]
    fn markdown_literals() {
        let t = super::md_inline("a_b_c snake_case_name ** x** costs $5 and $6");
        assert!(t.runs.iter().all(|r| !r.marks.bold && !r.marks.italic), "{:?}", t);
    }

    fn markdown_table(text: &str) -> crate::model::Table {
        let mut blocks = super::markdown_to_blocks(text, super::Off::default());
        let crate::model::BlockKind::Table(t) = blocks.remove(0).kind else { panic!("expected table") };
        t
    }

    #[test]
    fn markdown_table_widths_follow_content() {
        let t = markdown_table("| ID | Status | Description |\n| --: | :--: | --- |\n| 1 | OK | A longer description should get more room than a short identifier or status. |\n| 2 | Done | Short |\n");
        assert!(t.col_widths[0] < t.col_widths[1], "{:?}", t.col_widths);
        assert!(t.col_widths[1] < 200. && t.col_widths[2] > 200., "{:?}", t.col_widths);
        assert!(t.col_widths.iter().sum::<f32>() <= 720.);
        assert_eq!(t.header_rows, 1);
        assert_eq!(t.rows[1][0].blocks[0].align, crate::model::Align::Right);
        assert_eq!(t.rows[1][1].blocks[0].align, crate::model::Align::Center);
        assert_eq!(t.rows[1][2].blocks[0].text.text, "A longer description should get more room than a short identifier or status.");
        let doc = Document { blocks: vec![crate::model::Block::new(crate::model::BlockKind::Table(t), RichText::default())], ..Default::default() };
        let saved = docxml::serialize(&doc);
        assert_eq!(docxml::serialize(&docxml::parse(&saved).unwrap()), saved);
    }

    #[test]
    fn markdown_table_widths_use_visible_unicode_text() {
        let t = markdown_table("| aaaaaa | 中文内容测试 |\n| --- | --- |\n| aaaaaa | 中文内容测试 |\n");
        assert!(t.col_widths[1] > t.col_widths[0], "{:?}", t.col_widths);
        let plain = markdown_table("| Label | Label |\n| --- | --- |\n| Resume | Resume |\n");
        let styled = markdown_table(&format!("| Label | Label |\n| --- | --- |\n| **Resume** | [Resume](https://example.com/{}) |\n", "long-path/".repeat(100)));
        assert_eq!(styled.col_widths, plain.col_widths);
        let accents = markdown_table("| éééééé | e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301} |\n| --- | --- |\n");
        assert_eq!(accents.col_widths[0], accents.col_widths[1]);
        let emoji = markdown_table("| 😀😀😀😀 | 👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦 |\n| --- | --- |\n");
        assert_eq!(emoji.col_widths[0], emoji.col_widths[1]);
    }

    #[test]
    fn markdown_table_widths_are_bounded() {
        use crate::model::Table;
        let empty = markdown_table("| | |\n| --- | --- |\n| |\n");
        assert_eq!(empty.col_widths, vec![Table::MIN_WIDTH; 2]);
        assert_eq!(empty.rows[1].len(), 2);
        let long = "description ".repeat(1000);
        let t = markdown_table(&format!("| x |\n| --- |\n| {long} |\n"));
        assert!(t.col_widths[0] > 200. && t.col_widths[0] <= 480.);
        for n in [3, 20] {
            let head = vec!["x"; n].join("|");
            let sep = vec!["---"; n].join("|");
            let body = vec![long.as_str(); n].join("|");
            let t = markdown_table(&format!("|{head}|\n|{sep}|\n|{body}|\n"));
            assert!(t.col_widths.iter().all(|w| w.is_finite() && *w >= Table::MIN_WIDTH && *w <= 480.));
            assert!(t.col_widths.iter().sum::<f32>() <= 720f32.max(n as f32 * Table::DEFAULT_WIDTH));
        }
    }

    #[test]
    fn markdown_chinese_punctuation() {
        let src = "＃ 一级标题\n－ 无序列表\n1．有序列表\n＞ 引用\n｜列一｜列二｜\n｜：－：｜：－：｜\n\
                   中文，＊强调＊，后续\n＊＊加粗＊＊\n【链接】（https://example.com）\n＊ 项目";
        let blocks = super::markdown_to_blocks(src, Default::default());
        let kind = |i: usize| &blocks[i].kind;
        assert!(matches!(kind(0), crate::model::BlockKind::Heading { level: 1, .. }), "{blocks:?}");
        assert!(matches!(kind(1), crate::model::BlockKind::Bullet), "{blocks:?}");
        assert!(matches!(kind(2), crate::model::BlockKind::Ordered { .. }), "{blocks:?}");
        assert!(matches!(kind(3), crate::model::BlockKind::Quote), "{blocks:?}");
        assert!(matches!(kind(4), crate::model::BlockKind::Table(_)), "{blocks:?}");
        assert!(matches!(kind(5), crate::model::BlockKind::Text), "{blocks:?}");
        let text = |i: usize| blocks[i].text.text.as_str();
        assert_eq!(text(5), "中文，强调，后续");
        assert_eq!(text(6), "加粗");
        assert!(blocks[7].text.runs.iter().any(|r| r.marks.link.is_some()), "{:?}", blocks[7].text);
        assert!(matches!(kind(8), crate::model::BlockKind::Bullet), "{blocks:?}");
    }

    #[test]
    fn markdown_chinese_punctuation_literals() {
        let blocks = super::markdown_to_blocks("——破折号\n——\n《书名》【正文】（注释）", Default::default());
        assert_eq!(blocks[0].text.text, "——破折号");
        assert!(matches!(blocks[1].kind, crate::model::BlockKind::Text), "{blocks:?}");
        assert_eq!(blocks[2].text.text, "《书名》【正文】（注释）");

        let code = super::markdown_to_blocks("```\n＃ ＊x＊ ｜【a】（b）｜\n```\n`＃ ＊x＊ 【a】（b）`", Default::default());
        assert!(matches!(code[0].kind, crate::model::BlockKind::Code { .. }), "{code:?}");
        assert_eq!(code[0].text.text, "＃ ＊x＊ ｜【a】（b）｜");
        assert_eq!(code[1].text.text, "＃ ＊x＊ 【a】（b）");
        assert!(code[1].text.runs[0].marks.code, "{:?}", code[1].text.runs[0]);

        // Full-width characters that aren't syntax are kept as typed.
        let prose = super::markdown_to_blocks("价格＊2\n选项一｜选项二\n2024。今天\n3．14 是圆周率\n—— 鲁迅\n＃标题没有空格", Default::default());
        let texts: Vec<&str> = prose.iter().map(|b| b.text.text.as_str()).collect();
        assert_eq!(texts, ["价格＊2", "选项一｜选项二", "2024。今天", "3．14 是圆周率", "—— 鲁迅", "＃标题没有空格"], "{prose:?}");
        assert!(prose.iter().all(|b| matches!(b.kind, crate::model::BlockKind::Text)), "{prose:?}");

        let escaped = super::md_inline("\\＊不是");
        assert_eq!(escaped.text, "\\＊不是", "{escaped:?}");
    }

    #[test]
    fn word_fragment() {
        // Word for Windows' CF_HTML fragment: lists are paragraphs with
        // `mso-list`, the marker in a `mso-list:Ignore` span.
        let x = xml("<h1><span lang=EN-US>Heading one<o:p></o:p></span></h1>\
            <p class=MsoNormal><b><span lang=EN-US>bold</span></b><span lang=EN-US> and <i>italic</i> <u>under</u><o:p></o:p></span></p>\
            <p class=MsoListParagraphCxSpFirst style='margin-left:18.0pt;text-indent:-18.0pt;mso-list:l0 level1 lfo1'><![if !supportLists]><span lang=EN-US style='font-family:Symbol'><span style='mso-list:Ignore'>·<span style='font:7.0pt \"Times New Roman\"'>&nbsp;&nbsp;&nbsp;&nbsp; </span></span></span><![endif]><span lang=EN-US>One<o:p></o:p></span></p>\
            <p class=MsoListParagraphCxSpLast style='margin-left:54.0pt;text-indent:-18.0pt;mso-list:l0 level2 lfo1'><![if !supportLists]><span style='font-family:\"Courier New\"'><span style='mso-list:Ignore'>o<span style='font:7.0pt \"Times New Roman\"'>&nbsp;&nbsp; </span></span></span><![endif]><span lang=EN-US>Sub<o:p></o:p></span></p>\
            <p class=MsoListParagraph style='text-indent:-18.0pt;mso-list:l1 level1 lfo2'><!--[if !supportLists]--><span lang=EN-US><span style='mso-list:Ignore'>1.<span>&nbsp;&nbsp; </span></span></span><!--[endif]--><span>第一项<o:p></o:p></span></p>\
            <p class=MsoListParagraph style='text-indent:-18.0pt;mso-list:l1 level1 lfo2'><![if !supportLists]><span><span style='mso-list:Ignore'>2.<span>&nbsp;&nbsp; </span></span></span><![endif]><span>Second<o:p></o:p></span></p>\
            <table class=MsoTableGrid border=1><tr><td><p class=MsoNormal><span lang=EN-US>a<o:p></o:p></span></p></td><td><p class=MsoNormal><b>b</b></p></td></tr></table>");
        assert!(x.contains("<h1>Heading one</h1>"), "{x}");
        assert!(x.contains("<p><b>bold</b> and <em>italic</em> <u>under</u></p>"), "{x}");
        assert!(x.contains("<ul>\n  <li>One\n    <ul>\n      <li>Sub</li>\n    </ul>\n  </li>\n</ul>"), "{x}");
        assert!(x.contains("<ol>\n  <li>第一项</li>\n  <li>Second</li>\n</ol>"), "{x}");
        assert!(x.contains("<td><p><b>b</b></p></td>"), "{x}");
        assert!(!x.contains('·'), "{x}");
    }

    #[test]
    fn browser_fragment() {
        // Chrome's fragment of a web page: inline styles, no semantic marks.
        let x = xml("<h2 style=\"color: rgb(31, 35, 40); font-family: -apple-system;\">安装</h2>\
            <p style=\"margin: 0px;\"><span style=\"font-weight: 700;\">粗</span>和<span style=\"font-style: italic;\">斜</span>，\
            <a href=\"https://example.com/a\" style=\"color: blue;\">链接</a>与<code style=\"font-size: 85%;\">npm i</code></p>\
            <ul style=\"padding-left: 2em;\"><li style=\"margin-top: 0.25em;\">甲</li><li>乙<ul><li>丙</li></ul></li></ul>\
            <div class=\"highlight\"><pre><span class=\"pl-k\">let</span> x = 1;</pre></div>");
        assert!(x.contains("<h2>安装</h2>"), "{x}");
        assert!(x.contains("<b>粗</b>和<em>斜</em>，<a href=\"https://example.com/a\">链接</a>与<code>npm i</code>"), "{x}");
        assert!(x.contains("<li>乙\n    <ul>\n      <li>丙</li>"), "{x}");
        assert!(x.contains("let x = 1;"), "{x}");
    }

    #[test]
    fn tables() {
        let x = xml("<table><tr><th>a</th><th>b</th></tr><tr><td colspan=2>c</td></tr></table>");
        assert!(x.contains("<table"), "{x}");
        assert!(x.contains("colspan=\"2\""), "{x}");
    }
}

/// #619: pasted text becomes a code block only when it is plainly code.
#[cfg(test)]
mod code_paste_tests {
    use crate::model::BlockKind;
    fn kinds(b: &[crate::model::Block]) -> Vec<bool> {
        b.iter().map(|b| matches!(b.kind, BlockKind::Code { .. })).collect()
    }

    #[test]
    fn prose_stays_text() {
        let md = |s| kinds(&super::markdown_to_blocks(s, super::Off::default()));
        // A stray fence in copied prose, closed nowhere.
        assert_eq!(md("说明如下：\n```\n这是正文\n还是正文"), [false, false, false, false]);
        assert_eq!(md("~~~\n分隔线下面的正文"), [false, false]);
        // Indented lines, a tab, full-width spaces: paragraphs.
        assert_eq!(md("    四个空格开头的段落\n第二段"), [false, false]);
        assert_eq!(md("\t制表符开头\n\u{3000}\u{3000}首行缩进"), [false, false]);
        let html = |s| kinds(&super::html_to_blocks(s));
        // A preformatted note with a word marked as code in it.
        assert_eq!(html("<pre>看 <code>foo</code> 这个词\n第二行</pre>"), [false, false]);
        assert_eq!(html("<pre>普通文字\n第二行</pre>"), [false, false]);
        assert_eq!(html("<p><code>inline</code> 正文</p>"), [false]);
        // White space kept, but not in a monospace face (a chat app's message).
        assert_eq!(html("<div style=\"white-space: pre\">一\n二</div>"), [false]);
    }

    #[test]
    fn code_still_pastes_as_code() {
        let md = |s| kinds(&super::markdown_to_blocks(s, super::Off::default()));
        assert_eq!(md("前面\n```rust\nfn main() {}\n```\n后面"), [false, true, false]);
        let html = |s| kinds(&super::html_to_blocks(s));
        assert_eq!(html("<pre><code>let x = 1;\nlet y = 2;</code></pre>"), [true]);
        assert_eq!(html("<pre data-lang=\"python\">print(1)</pre>"), [true]);
        // VS Code's copy.
        let vscode = "<div style=\"color: #3b3b3b;background-color: #ffffff;font-family: Menlo, Monaco, 'Courier New', monospace;font-weight: normal;font-size: 12px;line-height: 18px;white-space: pre;\"><div><span style=\"color: #0000ff;\">fn</span><span> main() {</span></div><div><span>    run();</span></div><div><span>}</span></div></div>";
        let b = super::html_to_blocks(vscode);
        assert_eq!(kinds(&b), [true]);
        assert_eq!(b[0].text.text, "fn main() {\n    run();\n}");
        // An unclosed fence in a whole file still runs to the end.
        let file = super::markdown_to_blocks("```\ncode", super::Off { file: true, ..Default::default() });
        assert_eq!(kinds(&file), [true]);
    }
}
