use super::{Appearance, Labels, Link, Options, body, css, scoped, sheet};
use crate::color::{Hsla, hex, lift, to_dark};
use crate::theme::{self, Def, Kind, LineStyle, Style, TOKENS};
use fdl_document::{model::Document, share_theme::ShareTheme};
use std::{fmt::Write, sync::LazyLock};

static CRAFT: LazyLock<Style> = LazyLock::new(|| theme::parse(theme::BUNDLED[0].1, &[]).unwrap().0);
static FEISHU: LazyLock<Style> = LazyLock::new(|| theme::parse(theme::BUNDLED[1].1, &[]).unwrap().0);

struct WebStyle<'a> {
    style: &'a Style,
    settings: Option<&'a ShareTheme>,
    dark: bool,
}

impl WebStyle<'_> {
    fn adapt(&self, color: Hsla) -> Hsla { if self.dark { to_dark(color) } else { color } }
    fn base(&self) -> &Style { if self.style.feishu { &FEISHU } else { &CRAFT } }

    fn token(&self, key: &str) -> Option<Hsla> {
        let i = TOKENS.iter().position(|t| *t == key)?;
        self.style.tokens[i].or(self.base().tokens[i])
    }

    fn named_light(&self, kind: &str, name: &str) -> Option<Hsla> {
        self.style.raw_palette(kind, name).or_else(|| self.base().raw_palette(kind, name))
    }
}

impl Appearance for WebStyle<'_> {
    fn feishu(&self) -> bool { self.style.feishu }
    fn num(&self, key: &str) -> f32 { self.style.num(key) }
    fn color(&self, key: &str) -> Option<Hsla> {
        let color = self.style.raw_color(key).unwrap_or_else(|| match self.style.def(key) {
            Def::Tok(t) | Def::Like(t) => self.token(t),
            Def::Rgb(rgb) => Some(hex(rgb)),
            _ => None,
        })?;
        if key == "task.check" { return Some(color) }
        let color = self.adapt(color);
        Some(match (self.dark, key) {
            (true, "a.color" | "a.hover") => lift(color, 4.5),
            (true, "number.color" | "bullet.color" | "task.border") => lift(color, 3.),
            _ => color,
        })
    }
    fn font(&self, key: &str) -> &str {
        if key == "pre.font" && let Some(font) = self.settings.and_then(|s| s.code_font.as_deref()) { return font }
        self.style.font(key)
    }
    fn doc_font(&self, key: &str) -> &str {
        self.settings.and_then(|s| s.doc_font.as_deref()).unwrap_or_else(|| self.font(key))
    }
    fn len(&self, value: f32) -> f32 {
        let body = self.style.num("page.size");
        match self.settings {
            Some(s) if body > 0. && s.body_size != body => (value * s.body_size / body).round(),
            _ => value,
        }
    }
    fn flag(&self, key: &str) -> bool { self.style.flag(key) }
    fn line(&self, key: &str) -> LineStyle { self.style.line(key) }
    fn named(&self, kind: &str, name: &str) -> Option<Hsla> {
        self.named_light(kind, name).map(|color| {
            match (self.dark, kind) {
                (true, "color") => lift(to_dark(color), 4.5),
                (true, "highlight") => crate::color::mark(color),
                _ => self.adapt(color),
            }
        })
    }
    fn callout_border(&self, name: &str) -> Option<Hsla> {
        let hue = name.strip_prefix("light-").or_else(|| name.strip_prefix("medium-")).unwrap_or(name);
        self.style.raw_palette("border", hue).or_else(|| self.base().raw_palette("border", hue))
            .map(|c| self.adapt(c))
    }
}

fn palette(st: &dyn Appearance, scope: &str, dark: bool, out: &mut String) {
    let mut rules = String::new();
    let _ = write!(out, "{scope}{{");
    for (kind, class, property) in [
        ("color", "c", "color"), ("highlight", "hl", "background"),
        ("background", "bg", "background"), ("callout", "co", "background"), ("border", "cb", "border-color"),
    ] {
        for name in theme::palette_names(kind) {
            let color = if kind == "border" { st.callout_border(name) } else { st.named(kind, name) };
            if let Some(c) = color {
                let _ = write!(out, "--{class}-{name}:{};", css(c));
                if !dark { let _ = write!(rules, ".qd .{class}-{name}{{{property}:var(--{class}-{name})}}"); }
            }
        }
    }
    let fallback = |v| if dark { to_dark(hex(v)) } else { hex(v) };
    let fill = if st.feishu() { st.named("callout", "light-orange") } else { None };
    let edge = if st.feishu() { st.callout_border("orange") } else { None };
    let _ = write!(out, "--co-default:{};--cb-default:{};", css(fill.unwrap_or_else(|| fallback(crate::color::craft::O50))), css(edge.unwrap_or_else(|| fallback(crate::color::craft::O200))));
    for prop in theme::PROPS.iter().filter(|p| p.kind == Kind::Color) {
        if let Some(key) = prop.key.strip_prefix("syntax.") {
            let _ = write!(out, "--tk-{key}:{};", css(st.syntax(&prop.key)));
            if !dark { let _ = write!(rules, ".qd .tk-{key}{{color:var(--tk-{key})}}"); }
        }
    }
    out.push('}');
    if !dark {
        out.push_str(".qd .co-default{background:var(--co-default)}.qd .cb-default{border-color:var(--cb-default)}.qd .tk-comment{font-style:italic}");
        out.push_str(&rules);
    }
}

/// Return a stylesheet and public note body. The caller supplies attachment URLs and owns the cache.
pub fn reader(doc: &Document, theme: Option<&ShareTheme>, link: &Link<'_>, now_ms: u64) -> (String, String) {
    let theme = theme.filter(|theme| theme.valid());
    let parsed = theme.and_then(|theme| theme::parse(&theme.css, &[]).ok().map(|r| r.0));
    let style = parsed.as_ref().unwrap_or(&FEISHU);
    let base_style = Style::plain(false);
    let base = WebStyle { style: &base_style, settings: None, dark: false };
    let light = WebStyle { style, settings: theme.filter(|_| parsed.is_some()), dark: false };
    let dark = WebStyle { dark: true, ..light };
    let mut css_text = String::new();
    page_colors(&light, ":root", &mut css_text);
    css_text.push_str(&scoped(&sheet(&light, &base), ".qd"));
    palette(&light, ".qd", false, &mut css_text);
    let dark_sheet = sheet(&dark, &base);
    let dark_rules = |root: &str, css_text: &mut String| {
        let scope = format!("{root} .qd");
        page_colors(&dark, root, css_text);
        css_text.push_str(&scoped(&dark_sheet, &scope));
        palette(&dark, &scope, true, css_text);
        let _ = write!(css_text, "{scope} :is(.cap,.hn,.lang,.raw){{color:var(--muted,#9c9fa0)}}{scope} .raw{{background:var(--code,#222324)}}");
    };
    css_text.push_str("@media (prefers-color-scheme: dark){");
    dark_rules(":root:not([data-theme=\"light\"])", &mut css_text);
    css_text.push('}');
    dark_rules(":root[data-theme=\"dark\"]", &mut css_text);
    let html = body(doc, &Options {
        sub_pages: &[], style: &light, base: &base, print_assets: None, link,
        labels: Labels { image: "图片", image_unavailable: "图片不可用", countdown: ["天", "时", "分", "秒"] },
        now_ms,
    });
    (css_text, html)
}

fn page_colors(st: &dyn Appearance, root: &str, out: &mut String) {
    let paper = st.color("page.bg").map(css).unwrap_or_else(|| "Canvas".into());
    let ink = st.color("page.color").map(css).unwrap_or_else(|| "CanvasText".into());
    let _ = write!(out, "{root}{{--paper:{paper};--ink:{ink}}}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_uses_semantic_colors_in_both_schemes() {
        let doc = fdl_document::docxml::parse(concat!(
            "<p><span text-color=\"red\" background-color=\"light-yellow\">Marked</span></p>",
            "<callout emoji=\"!\" background-color=\"light-orange\" border-color=\"orange\"><p>Tip</p></callout>",
            "<pre lang=\"rust\"><code>fn test() {}</code></pre>",
        )).unwrap();
        let mut theme = ShareTheme {
            css: ":root { --theme-base: feishu; } .page { color:#123456; }".into(),
            doc_font: Some("Reader Serif".into()), code_font: Some("Reader Mono".into()), body_size: 18.,
        };
        let (stylesheet, html) = reader(&doc, Some(&theme), &|_, _| None, 0);
        let (light, dark) = stylesheet.split_once("@media (prefers-color-scheme: dark){").unwrap();
        let system_root = ":root:not([data-theme=\"light\"])";
        let forced_root = ":root[data-theme=\"dark\"]";
        let (system, forced) = dark.split_once(&format!("{forced_root}{{")).unwrap();
        assert_eq!(system.strip_suffix('}').unwrap().replace(system_root, forced_root), format!("{forced_root}{{{forced}"));
        for root in [system_root, forced_root] {
            assert!(dark.contains(&format!("{root} .qd td,{root} .qd th{{")));
            assert!(dark.match_indices(&format!("{root} .qd{{")).any(|(start, sel)| {
                dark[start + sel.len()..].split('}').next().is_some_and(|body| body.contains("--c-red:"))
            }));
        }
        assert!(!stylesheet.contains("&{"));
        let value = |dark_scheme, name| {
            let sheet = if dark_scheme { dark } else { light };
            sheet.split_once(&format!("--{name}:")).unwrap().1.split([';', '}']).next().unwrap()
        };
        assert_eq!(value(false, "ink"), "#123456");
        assert!(light.contains("Reader Serif"));
        assert!(light.contains("Reader Mono"));
        assert!(html.contains("class=\"c-red hl-light-yellow\"") && html.contains("class=\"callout co-light-orange cb-orange\""));
        assert!(html.contains("class=\"tk-keyword\""));
        for name in ["ink", "c-red", "hl-light-yellow", "co-light-orange", "tk-keyword"] {
            assert_ne!(value(false, name), value(true, name), "{name}");
        }
        theme.css = "not a theme".into();
        assert_eq!(reader(&doc, Some(&theme), &|_, _| None, 0), reader(&doc, None, &|_, _| None, 0));
    }

    #[test]
    fn reader_renders_resolved_links_and_keeps_unresolved_text() {
        let doc = fdl_document::docxml::parse(concat!(
            "<h2>Section</h2><p><a href=\"#section\">Jump</a> ",
            "<a href=\"pane-file:asset\">Attachment</a> <a href=\"private.md\">Private</a></p>",
        )).unwrap();
        let link = |src: &str, name: Option<&str>| match (src, name) {
            ("#section", None) => Some(src.into()),
            ("pane-file:asset", None) => Some("/files/asset?a=1&b=2".into()),
            _ => None,
        };
        let (_, html) = reader(&doc, None, &link, 0);
        assert!(html.contains("id=\"section\"") && html.contains("<a href=\"#section\">Jump</a>"));
        assert!(html.contains("<a href=\"/files/asset?a=1&amp;b=2\">Attachment</a>"));
        assert!(html.contains(" Private</div>") && !html.contains("private.md"));
    }
}
