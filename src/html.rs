//! The app's PDF and print inputs for the shared HTML renderer.
use crate::model::Document;
use crate::themes::{self, Style, html_color};
use fdl_html::{Appearance, Labels, color::Hsla, theme::LineStyle};

pub struct Options<'a> {
    pub sub_pages: &'a [String],
    pub style: &'a Style,
}

struct PrintStyle<'a>(&'a Style);

impl Appearance for PrintStyle<'_> {
    fn feishu(&self) -> bool { self.0.feishu }
    fn num(&self, key: &str) -> f32 { self.0.num(key) }
    fn color(&self, key: &str) -> Option<Hsla> { self.0.color(key).map(html_color) }
    fn font(&self, key: &str) -> &str { self.0.font(key) }
    fn doc_font(&self, key: &str) -> &str { themes::doc_font_in(self.0, key) }
    fn len(&self, value: f32) -> f32 { themes::doc_len_in(self.0, value) }
    fn flag(&self, key: &str) -> bool { self.0.flag(key) }
    fn line(&self, key: &str) -> LineStyle { self.0.line(key) }
    fn named(&self, kind: &str, name: &str) -> Option<Hsla> { self.0.named(kind, name).map(html_color) }
    fn callout_border(&self, name: &str) -> Option<Hsla> { self.0.callout_border(name).map(html_color) }
    fn syntax(&self, key: &str) -> Hsla { html_color(themes::active().color(key).unwrap_or_else(|| crate::theme::c(0x8d9096))) }
}

fn print_link(src: &str, name: Option<&str>) -> Option<String> {
    match name {
        Some("") => data_uri(src),
        Some(_) => None,
        None => crate::paste::link_ok(src).then(|| src.to_owned()),
    }
}

pub fn to_html(doc: &Document, opts: &Options) -> String {
    let library = crate::store::Store::active_dir();
    crate::theme::light(|| fdl_html::page(doc, &fdl_html::Options {
        sub_pages: opts.sub_pages, style: &PrintStyle(opts.style), base: &PrintStyle(&Style::plain(false)),
        print_assets: Some(fdl_html::PrintAssets {
            table: &|table| fdl_core::table::block_grid(&library, table),
            board: &|board| fdl_core::whiteboard::svg_in(board, &library),
        }),
        link: &print_link,
        labels: Labels {
            image: crate::settings::tr("图片", "Picture"),
            image_unavailable: crate::settings::tr("图片不可用", "Image unavailable"),
            countdown: ["天", "时", "分", "秒"].map(crate::settings::text),
        },
        now_ms: crate::time::now_ms(),
    }))
}

/// An image source as a data URI: local files, and remote images already
/// downloaded for display. Other remote images stay links.
fn data_uri(src: &str) -> Option<String> {
    use base64::Engine;
    if src.starts_with("data:") {
        let encoded = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/jpg;base64,", "data:image/gif;base64,", "data:image/webp;base64,", "data:image/bmp;base64,"]
            .iter().find_map(|prefix| src.strip_prefix(prefix))?;
        return (encoded.len() <= 28 * 1024 * 1024 && base64::engine::general_purpose::STANDARD.decode(encoded).is_ok())
            .then(|| src.to_string());
    }
    let remote = src.starts_with("http://") || src.starts_with("https://");
    let path = if remote { crate::editor::image::cached_remote(src) } else { crate::store::export_path(src) };
    let Some(bytes) = path.and_then(|p| crate::store::read_bounded(&p, 20 * 1024 * 1024).ok()) else {
        return remote.then(|| src.replace('"', "%22"));
    };
    let mime = match image::guess_format(&bytes) {
        Ok(f) => f.to_mime_type(),
        Err(_) if bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") => "image/svg+xml",
        Err(_) => "image/png",
    };
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use fdl_html::CSS;

    fn inline(text: &RichText, style: &Style) -> String { fdl_html::inline(text, &PrintStyle(style), &print_link, false) }
    fn sheet(style: &Style) -> String { fdl_html::sheet(&PrintStyle(style), &PrintStyle(&Style::plain(false))) }


    #[test]
    fn exports_reject_active_data_and_unsafe_links() {
        assert!(data_uri("data:text/html;base64,PHNjcmlwdD4=").is_none());
        assert!(data_uri("data:image/svg+xml;base64,PHN2Zz4=").is_none());
        assert!(data_uri("data:image/png;base64,\" onerror=\"alert(1)").is_none());
        assert!(data_uri("data:image/png;base64,aGVsbG8=").is_some());
        let mut text = RichText::default();
        text.push("click", Marks { link: Some("javascript:alert(1)".into()), ..Default::default() });
        assert_eq!(inline(&text, crate::themes::active()), "click");
    }

    /// No script runs in an export (the page says so), and a cell's 垂直对齐 is one of
    /// the four it can be, never text spliced into the style.
    #[test]
    fn exports_forbid_scripts_and_odd_vertical_align() {
        let cell = |v: &str| TableCell { blocks: vec![Block::new(BlockKind::Text, RichText::plain("x"))], bg: None, valign: Some(v.into()), colspan: 1, rowspan: 1 };
        let table = Table { col_widths: vec![100., 100.], header_rows: 0, header_col: false, caption: None, rows: vec![vec![cell("center"), cell("top\"><img src=x onerror=alert(1)><x \"")]], nowrap: vec![] };
        let doc = Document { title: RichText::plain("T"), blocks: vec![Block::new(BlockKind::Table(table), RichText::default())], ..Default::default() };
        let h = to_html(&doc, &Options { sub_pages: &[], style: crate::themes::active() });
        assert!(h.contains("<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'; base-uri 'none'\">"));
        assert!(h.contains("vertical-align:middle;"));
        assert!(!h.contains("onerror") && !h.contains("vertical-align:top"), "{h}");
    }

    #[test]
    fn renders_blocks_and_marks() {
        let mut t = RichText::plain("a ");
        t.push("b", Marks { bold: true, text_color: Some(ColorName("red".into())), ..Default::default() });
        let doc = Document {
            title: RichText::plain("T"),
            blocks: vec![
                Block::new(BlockKind::Text, t),
                Block::new(BlockKind::Ordered { seq: None }, RichText::plain("x")),
                Block::new(BlockKind::Ordered { seq: None }, RichText::plain("y")),
                Block::new(BlockKind::SubPageList, RichText::default()),
                Block::new(BlockKind::Raw { tag: "iframe".into(), xml: "<iframe url=\"https://e.x\"/>".into() }, RichText::default()),
            ],
            ..Default::default()
        };
        let h = to_html(&doc, &Options { sub_pages: &["子页".into()], style: crate::themes::active() });
        assert!(h.contains("a <b><span style=\"color:#cb0424;\">b</span></b>"));
        assert!(h.contains(">2.</span>"));
        assert!(h.contains("📄 子页"));
        assert!(h.contains("href=\"https://e.x\""));
    }

    /// Craft exports as the page always has; another theme fills in its own values, the feishu base drawing its checkbox unfilled.
    #[test]
    fn export_css_follows_the_theme() {
        let literal = |s: &str| { let mut out = String::new(); for (i, part) in s.split('$').enumerate() { out.push_str(if i % 2 == 1 { part.split_once(':').map_or(part, |p| p.1) } else { part }) } out };
        assert_eq!(crate::theme::light(|| sheet(&Style::plain(false))), literal(CSS));
        let (craft, _, _) = themes::parse(fdl_html::theme::BUNDLED[0].1, &[]).unwrap();
        assert_eq!(crate::theme::light(|| sheet(&craft)), literal(CSS));
        assert!(literal(CSS).contains("font: 15px/22px -apple-system, \"SF Pro Text\", \"PingFang SC\", sans-serif;"));
        let (notion, _, _) = themes::parse(fdl_html::theme::BUNDLED[2].1, &[]).unwrap();
        let css = crate::theme::light(|| sheet(&notion));
        assert!(css.contains("body { margin: 0; color: #37352f; font: 16px/24px"), "{css}");
        assert!(css.contains("h1.title { font-size: 40px; line-height: 48px;"));
        assert!(css.contains(".h1 { font-size: 30px; line-height: 39px; font-weight: 600; margin-top: 32px; margin-bottom: 4px; }"));
        assert!(css.contains(".b { margin: 8px 0; min-height: 24px; }"));
        assert!(!css.contains("max-width: 708px") && !css.contains('$'));
        let mut text = RichText::default();
        text.push("red", Marks { text_color: Some(ColorName("red".into())), ..Default::default() });
        assert!(inline(&text, &notion).contains("color:#d44c47;"));
        let feishu = Style::plain(true);
        let css = crate::theme::light(|| sheet(&feishu));
        assert!(css.contains(".box.on { background: transparent;"), "{css}");
        // its title is craft's size but its headings aren't: the title stays above the h1, as in the editor
        assert!(css.contains("h1.title { font-size: 34px;") && css.contains(".h1 { font-size: 26px;"), "{css}");
        assert!(css.contains("hr{height:0;background:none;border-top:1px solid"));
    }

    /// 两端对齐随正文段落导出。
    #[test]
    fn exports_justified_paragraphs() {
        let mut p = Block::new(BlockKind::Text, RichText::plain("x"));
        p.align = Align::Justify;
        let doc = Document { title: RichText::plain("T"), blocks: vec![p], ..Default::default() };
        let h = to_html(&doc, &Options { sub_pages: &[], style: crate::themes::active() });
        assert!(h.contains("<div class=\"b\" style=\"text-align:justify\">x</div>"), "{h}");
    }
}
