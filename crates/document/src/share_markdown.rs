//! Markdown shares can carry a bounded layout comment for details that plain Markdown drops.
use crate::{docxml, markdown, model::*, paste};
use base64::{Engine, engine::general_purpose::STANDARD};
use quick_xml::{Reader, events::{BytesStart, Event}};

const TAG: &str = "\n<!-- qingyu-share-layout:v1 ";
const END: &str = " -->\n";
const MAX_XML: usize = 256 * 1024;

pub fn attachment_id(src: &str) -> Option<String> {
    Some(uuid::Uuid::parse_str(src.strip_prefix("pane-file:")?).ok()?.to_string())
}

pub fn references(markdown: &str) -> impl Iterator<Item = String> + '_ {
    visible(markdown).split("](pane-file:").skip(1)
        .filter_map(|s| uuid::Uuid::parse_str(s.split_once(')')?.0).ok().map(|id| id.to_string()))
}

/// Split visible Markdown from its optional encoded layout.
pub fn parts(markdown: &str) -> (&str, Option<&str>) {
    markdown.rsplit_once(TAG).and_then(|(text, comment)| Some((text, Some(comment.strip_suffix(END)?))))
        .unwrap_or((markdown, None))
}

pub fn visible(markdown: &str) -> &str { parts(markdown).0 }

pub fn parse(text: &str, title: &str) -> Document {
    let (visible, layout) = parts(text);
    if let Some(encoded) = layout.filter(|payload| payload.len() <= MAX_XML.div_ceil(3) * 4)
        && let Ok(bytes) = STANDARD.decode(encoded)
        && bytes.len() <= MAX_XML
        && let Ok(xml) = std::str::from_utf8(&bytes)
        && bounded(xml)
        && let Ok(mut doc) = docxml::parse(xml)
    {
        doc.title = RichText::plain(title);
        return doc;
    }
    let mut doc = paste::with_share_attachments(|| markdown::parse(visible, title));
    if matches!(doc.blocks.first(), Some(first) if matches!(first.kind, BlockKind::Heading { level: 1, .. }) && first.text.plain_text() == title) {
        doc.blocks.remove(0);
    }
    doc
}

fn bounded(xml: &str) -> bool {
    // DocxXML's desktop parser assumes files fit in memory. Cap recursive
    // structure and the number of slots a merged cell can allocate here.
    let mut reader = Reader::from_str(xml);
    let (mut depth, mut nodes, mut cells, mut rows) = (0_usize, 0_usize, 0_usize, 0_usize);
    fn check(tag: &BytesStart<'_>, cells: &mut usize, rows: &mut usize) -> bool {
        if matches!(tag.name().as_ref(), b"whiteboard" | b"datatable") { return false }
        let mut area = 1;
        for attr in tag.attributes().flatten() {
            if matches!(attr.key.as_ref(), b"span" | b"colspan" | b"rowspan") {
                let Ok(raw) = std::str::from_utf8(attr.value.as_ref()) else { return false };
                let Ok(count) = raw.parse::<usize>() else { return false };
                if !(1..=64).contains(&count) { return false }
                area *= count;
            }
        }
        if matches!(tag.name().as_ref(), b"td" | b"th" | b"col") { *cells += area; }
        if tag.name().as_ref() == b"tr" { *rows += 1; }
        *cells <= 4096 && *rows <= 128
    }
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                (depth, nodes) = (depth + 1, nodes + 1);
                if depth > 48 || nodes > 8192 || !check(&tag, &mut cells, &mut rows) { return false }
            }
            Ok(Event::Empty(tag)) => {
                nodes += 1;
                if nodes > 8192 || !check(&tag, &mut cells, &mut rows) { return false }
            }
            Ok(Event::End(_)) => { let Some(next) = depth.checked_sub(1) else { return false }; depth = next; }
            Ok(Event::DocType(_) | Event::PI(_)) | Err(_) => return false,
            Ok(Event::Eof) => return depth == 0,
            _ => {}
        }
    }
}

/// Append a bounded DocxXML layout for the already-sanitized public document.
pub fn append_layout(visible: String, xml: &str, limit: usize) -> String {
    if xml.len() > MAX_XML || !bounded(xml) || visible.len() + TAG.len() + xml.len().div_ceil(3) * 4 + END.len() > limit { return visible }
    format!("{visible}{TAG}{}{END}", STANDARD.encode(xml))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_layout_falls_back_to_visible_markdown() {
        let bad = STANDARD.encode("<table><tr><td colspan=\"3000000000\"><p>W</p></td></tr></table>");
        let text = format!("# Share\n\nVisible{TAG}{bad}{END}");
        let doc = parse(&text, "Share");
        assert_eq!(doc.blocks[0].text.plain_text(), "Visible");
    }
}
