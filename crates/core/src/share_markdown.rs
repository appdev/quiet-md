//! Prepare the app's document and files for a public sharing snapshot.
use crate::{docxml, markdown, model::*, paste};
use std::path::Path;

pub use fdl_document::share_markdown::references;

/// The public layout is untrusted. Reuse the publisher's block filtering before
/// letting the desktop renderer see a local path, reminder or private object.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn import_document(markdown: &str, title: &str, author: &str, url: &str, resolve: &markdown::ShareLink<'_>) -> Document {
    let parsed = fdl_document::share_markdown::parse(markdown, title);
    let author: String = author.split_whitespace().collect::<Vec<_>>().join(" ");
    let props = fdl_document::props::set("", "来源", &fdl_document::props::Value::Text(url.into()));
    let props = if author.is_empty() { props } else { fdl_document::props::set(&props, "作者", &fdl_document::props::Value::Text(author)) };
    let mut blocks = public_blocks(parsed.blocks, Path::new("."), resolve);
    if blocks.is_empty() { blocks.push(Block::text("")); }
    Document { title: RichText::plain(title), blocks, props: Some(props), ..Default::default() }
}

/// Add the visible content's richer layout. The resolver may only return links
/// and attachments already approved for the visible Markdown.
pub fn export_layout(doc: &Document, visible: String, library: &Path, resolve: &markdown::ShareLink<'_>, limit: usize) -> String {
    if markdown::losses(doc).is_empty() { return visible }
    let doc = Document { title: RichText::plain(&doc.title.text), blocks: public_blocks(doc.blocks.clone(), library, resolve), ..Default::default() };
    fdl_document::share_markdown::append_layout(visible, &docxml::serialize(&doc), limit)
}

fn public_blocks(blocks: Vec<Block>, library: &Path, resolve: &markdown::ShareLink<'_>) -> Vec<Block> {
    blocks.into_iter().filter_map(|mut b| {
        b.comments.clear();
        b.children = public_blocks(b.children, library, resolve);
        b.text = public_text(&b.text, resolve);
        match &mut b.kind {
            BlockKind::Image { src, src_kind, .. } => {
                *src = resolve(src, Some(""))?;
                *src_kind = "src".into();
            }
            BlockKind::File(f) => {
                f.src = resolve(if f.src_kind == "path" { &f.src } else { "" }, Some(&f.name)).unwrap_or_default();
                f.src_kind = "path".into();
            }
            BlockKind::Table(t) => for cell in t.rows.iter_mut().flatten() { cell.blocks = public_blocks(std::mem::take(&mut cell.blocks), library, resolve); },
            BlockKind::Board(board) => return Some(Block::text(&board.plain_text())),
            BlockKind::DataTable(t) => {
                let grid = crate::table::block_grid(library, t);
                let columns = grid.first()?.len();
                let rows = grid.into_iter().map(|row| row.into_iter().map(|s| TableCell {
                    blocks: vec![Block::text(&s)], ..TableCell::empty()
                }).collect()).collect();
                b.kind = BlockKind::Table(Table { col_widths: vec![Table::DEFAULT_WIDTH; columns], header_rows: 1, header_col: false, caption: None, rows, nowrap: vec![] });
            }
            BlockKind::Raw { xml, .. } => {
                let (text, href) = docxml::raw_summary(xml);
                let mut visible = RichText::default();
                visible.push(&text, Marks { link: href.and_then(|href| resolve(&href, None)), ..Default::default() });
                return Some(Block::new(BlockKind::Text, visible));
            }
            BlockKind::SubPageList | BlockKind::Countdown(_) => return None,
            _ => {}
        }
        Some(b)
    }).collect()
}

fn public_text(text: &RichText, resolve: &markdown::ShareLink<'_>) -> RichText {
    let mut out = RichText::default();
    for (range, marks) in text.spans() {
        let mut m = marks.clone();
        m.comments.clear();
        m.link = m.link.as_deref().and_then(|src| resolve(src, None));
        let words = &text.text[range];
        match m.inline.take().map(|obj| obj.kind) {
            Some(kind @ (InlineKind::Equation(_) | InlineKind::Footnote(_))) => {
                m.inline = Some(docxml::to_inline(kind));
                out.push(words, m);
            }
            Some(InlineKind::File(mut file)) => {
                file.src = resolve(if file.src_kind == "path" { &file.src } else { "" }, Some(&file.name)).unwrap_or_default();
                file.src_kind = "path".into();
                m.inline = Some(docxml::to_inline(InlineKind::File(file)));
                out.push(words, m);
            }
            Some(InlineKind::Button(button)) => {
                m.link = paste::link_ok(&button.src).then_some(button.src);
                out.push(&button.text, m);
            }
            Some(InlineKind::DocLink(page)) => out.push(&page.title, m),
            Some(InlineKind::Reminder(reminder)) => out.push(&reminder.label(" "), m),
            Some(InlineKind::Other { .. }) => {
                if let Some(inline) = &marks.inline { out.push(&docxml::raw_summary(&inline.xml).0, m); }
            }
            None => out.push(words, m),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn public_layout_keeps_colors_and_columns_without_private_metadata() {
        let doc = docxml::parse(concat!(
            "<title>Share</title>\n",
            "<grid><column ratio=\"1\"><p><span text-color=\"red\" background-color=\"light-yellow\" comment-ids=\"private-comment\">A</span></p></column>",
            "<column ratio=\"1\"><p><a href=\"private-note.md\">B</a></p></column></grid>"
        )).unwrap();
        let encoded = export_layout(&doc, "# Share\n\nA\n\nB\n".into(), Path::new("."), &|_, _| None, 256 * 1024);
        let layout = fdl_document::share_markdown::parts(&encoded).1.expect("layout needed for columns");
        let xml = String::from_utf8(STANDARD.decode(layout).unwrap()).unwrap();
        assert!(xml.contains("text-color=\"red\"") && xml.contains("background-color=\"light-yellow\""));
        assert!(!xml.contains("private-comment") && !xml.contains("private-note.md"));
        assert!(matches!(fdl_document::share_markdown::parse(&encoded, "Share").blocks[0].kind, BlockKind::Grid));
    }
}
