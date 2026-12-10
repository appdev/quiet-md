//! In-memory Markdown parsing and document anchors.

use crate::model::*;

/// An empty paragraph in a Markdown file: a line a reader would skip shows
/// as a blank line everywhere (Obsidian, Typora, GitHub) written this way.
pub const BLANK: &str = "&nbsp;";

/// Splits off a leading YAML front matter block (`---` … `---`), kept
/// verbatim and written back unchanged.
pub fn front_matter(text: &str) -> (&str, &str) {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return ("", text) };
    let mut at = text.len() - rest.len();
    for line in rest.split_inclusive('\n') {
        at += line.len();
        if line.trim_end() == "---" {
            let tail = &text[at..];
            let blank = tail.len() - tail.trim_start_matches(['\n', '\r']).len();
            return (&text[..at + blank], &text[at + blank..]);
        }
    }
    ("", text)
}

/// The YAML lines of front matter (`front_matter`'s first part), between its `---`s.
pub fn front_yaml(front: &str) -> &str {
    let Some(rest) = front.strip_prefix("---\n").or_else(|| front.strip_prefix("---\r\n")) else { return "" };
    let body = rest.trim_end_matches(['\n', '\r']);
    match body.rfind('\n') { Some(i) if body[i + 1..].trim_end() == "---" => &rest[..i + 1], _ if body.trim_end() == "---" => "", _ => rest }
}

/// `%20` and friends in a link.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// A heading's link anchor, GitHub's way: lower case, letters, digits, `-`
/// and `_` kept (any script), spaces made `-`, everything else dropped.
pub fn heading_slug(text: &str) -> String {
    text.trim().chars().filter_map(|c| match c {
        ' ' => Some('-'),
        c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
        _ => None,
    }).flat_map(char::to_lowercase).collect()
}

/// Every heading of `doc` in order with its text and anchor; a repeated
/// anchor gets `-1`, `-2` … the way GitHub numbers them.
pub fn heading_anchors(doc: &Document) -> Vec<(BlockId, String, String)> {
    let mut out: Vec<(BlockId, String, String)> = vec![];
    let mut seen = std::collections::HashMap::<String, usize>::new();
    doc.for_each_block(|b| {
        if !matches!(b.kind, BlockKind::Heading { .. }) { return; }
        let text: String = b.text.text.chars().filter(|c| *c != '\u{FFFC}').collect::<String>().trim().to_string();
        let base = heading_slug(&text);
        let n = seen.entry(base.clone()).or_insert(0);
        let slug = if *n == 0 { base.clone() } else { format!("{base}-{n}") };
        *n += 1;
        out.push((b.id, text, slug));
    });
    out
}

/// The heading `#anchor` (percent-encoded or not, `#` or not) points at: its
/// slug, else its text as typed, letter case aside.
pub fn find_heading(doc: &Document, anchor: &str) -> Option<BlockId> {
    let key = percent_decode(anchor.trim_start_matches('#')).trim().to_lowercase();
    if key.is_empty() { return None; }
    let all = heading_anchors(doc);
    all.iter().find(|h| h.2 == key)
        .or_else(|| all.iter().find(|h| { let t = h.1.to_lowercase(); t == key || t.replace(' ', "-") == key }))
        .map(|h| h.0)
}

/// A Markdown file as a page: `title` is its name (a Markdown file has no
/// title of its own), the body every line after the front matter.
pub fn parse(text: &str, title: &str) -> Document {
    let text = text.trim_start_matches('\u{feff}');
    let (front, body) = front_matter(text);
    let mut blocks = crate::paste::markdown_to_blocks(body, crate::paste::Off { file: true, alt: true, ..Default::default() });
    if blocks.is_empty() {
        blocks.push(Block::text(""));
    }
    Document { title: RichText::plain(title), icon: None, cover: None, blocks, props: Some(front_yaml(front).to_string()), comments: vec![] }
}
