//! Whitespace-only formatting for JSON selected in a document.

use crate::model::{Marks, RichText};

#[derive(Clone, Copy, Debug)]
pub enum JsonFormat { Pretty, Compact }

#[derive(Debug)]
pub enum JsonFormatError {
    Selection,
    Syntax(serde_json::Error),
    OutputTooLarge,
}

/// Validate one complete JSON value, then rewrite its whitespace. Discarding
/// parsed values lets the second pass keep duplicate keys, numbers and escapes
/// exactly as typed.
pub(super) fn format(source: &RichText, format: JsonFormat) -> Result<RichText, JsonFormatError> {
    serde_json::from_str::<serde::de::IgnoredAny>(&source.text).map_err(JsonFormatError::Syntax)?;
    let pretty = matches!(format, JsonFormat::Pretty);
    let mut out = String::with_capacity(source.len());
    let mut previous = '\0';
    let mut in_string = false;
    let mut escaped = false;
    let mut depth = 0;
    let mut indent_bytes = 0;
    let mut source_links = source.spans().filter(|(_, m)| m.link.is_some()).peekable();
    let mut links = Vec::new();
    for (i, ch) in source.text.char_indices() {
        if in_string {
            // A bare link is entirely inside a string, so its byte length stays the same.
            if let Some((range, marks)) = source_links.next_if(|(range, _)| range.start == i) {
                links.push((out.len()..out.len() + range.len(), marks));
            }
            out.push(ch);
            if !escaped && ch == '"' { in_string = false; }
            escaped = !escaped && ch == '\\';
            continue;
        }
        if matches!(ch, ' ' | '\t' | '\n' | '\r') { continue; }
        if pretty {
            let closing = matches!(ch, '}' | ']');
            if closing { depth -= 1; }
            // Break after an opener or before a closer, except for an empty pair.
            let after_open = matches!(previous, '{' | '[');
            if after_open != closing || previous == ',' {
                let indent = 2 * depth;
                indent_bytes += indent;
                // Deeply nested input can expand quadratically in the editor.
                if indent_bytes > 8 * 1024 * 1024 { return Err(JsonFormatError::OutputTooLarge); }
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', indent));
            } else if previous == ':' {
                out.push(' ');
            }
            if matches!(ch, '{' | '[') { depth += 1; }
        }
        out.push(ch);
        in_string = ch == '"';
        previous = ch;
    }
    debug_assert!(source_links.next().is_none());
    if links.is_empty() { return Ok(RichText::plain(out)); }
    let mut replacement = RichText::default();
    let mut last = 0;
    for (range, marks) in links {
        replacement.push(&out[last..range.start], Marks::default());
        last = range.end;
        replacement.push(&out[range], marks.clone());
    }
    replacement.push(&out[last..], Marks::default());
    Ok(replacement)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docxml::{parse, serialize};
    use crate::editor::core::{Core, Pos, Selection, TITLE};
    use crate::editor::table_ops::{CellSel, CellSelKind};

    fn core_of(xml: &str) -> Core { Core::new(parse(xml).unwrap()) }
    fn id(c: &Core, n: usize) -> crate::model::BlockId { c.units()[n].id }

    #[test]
    fn pretty_and_compact_preserve_spelling() {
        let loose = RichText::plain(r#"{ "z" : 1.2300e+02, "a" : [ { "str" : "中文  \" } ", "esc" : "\u4e2d" }, [ ], { } ], "z" : 900719925474099999999 }"#);
        let pretty = format(&loose, JsonFormat::Pretty).unwrap();
        let expected_pretty = "{\n  \"z\": 1.2300e+02,\n  \"a\": [\n    {\n      \"str\": \"中文  \\\" } \",\n      \"esc\": \"\\u4e2d\"\n    },\n    [],\n    {}\n  ],\n  \"z\": 900719925474099999999\n}";
        assert_eq!(pretty.text, expected_pretty);
        let compact = format(&pretty, JsonFormat::Compact).unwrap();
        assert_eq!(compact.text, r#"{"z":1.2300e+02,"a":[{"str":"中文  \" } ","esc":"\u4e2d"},[],{}],"z":900719925474099999999}"#);
    }

    #[test]
    fn bare_url_links_survive_pretty_and_compact() {
        let mut src = RichText::default();
        src.push(r#"{"u":["#, Marks::default());
        src.push("\"", Marks::default());
        src.push("https://a.example/p", Marks { link: Some("https://a.example/p".into()), ..Marks::default() });
        src.push(r#"",""#, Marks::default());
        src.push("www.b.example", Marks { link: Some("https://www.b.example".into()), ..Marks::default() });
        src.push("\"]}", Marks::default());

        let pretty = format(&src, JsonFormat::Pretty).unwrap();
        assert_eq!(pretty.text, "{\n  \"u\": [\n    \"https://a.example/p\",\n    \"www.b.example\"\n  ]\n}");
        let links: Vec<_> = pretty.spans().filter_map(|(r, m)| m.link.as_deref().map(|l| (&pretty.text[r], l))).collect();
        assert_eq!(links, vec![("https://a.example/p", "https://a.example/p"), ("www.b.example", "https://www.b.example")]);

        let compact = format(&pretty, JsonFormat::Compact).unwrap();
        assert_eq!(compact.text, src.text);
        assert_eq!(compact.runs, src.runs);
    }

    #[test]
    fn syntax_errors_and_output_limit() {
        match format(&RichText::plain("{\n  \"a\": [1,]\n}"), JsonFormat::Pretty) {
            Err(JsonFormatError::Syntax(e)) => assert_eq!((e.line(), e.column()), (2, 11)),
            other => panic!("expected syntax error, got {other:?}"),
        }
        assert!(matches!(format(&RichText::plain("{\"a\":1} {\"b\":2}"), JsonFormat::Compact), Err(JsonFormatError::Syntax(_))));
        let nested = "[".repeat(96) + "1" + &",1".repeat(45_000) + &"]".repeat(96);
        assert!(matches!(format(&RichText::plain(&nested), JsonFormat::Pretty), Err(JsonFormatError::OutputTooLarge)));
    }

    #[test]
    fn selection_formatting_across_contexts_and_undo() {
        // Partial selection in a paragraph keeps surrounding text and backward direction.
        let mut c = core_of("<title>T</title><p>Before {\"b\":1} after</p>");
        let p = id(&c, 1);
        let start = Pos::new(p, 7);
        let end = Pos::new(p, 14);
        c.sel = Selection { anchor: end, head: start };
        assert!(c.format_json_selection(JsonFormat::Pretty).unwrap());
        let expected = "{\n  \"b\": 1\n}";
        assert_eq!(c.text_of(p).unwrap().text, format!("Before {expected} after"));
        assert_eq!(c.sel, Selection { anchor: Pos::new(p, 7 + expected.len()), head: start });

        // No-op compact leaves dirty untouched when starting clean.
        let mut clean = core_of("<title>T</title><p>{\"a\":1}</p>");
        let cp = id(&clean, 1);
        clean.sel = Selection { anchor: Pos::new(cp, 0), head: Pos::new(cp, 7) };
        assert!(!clean.format_json_selection(JsonFormat::Compact).unwrap());
        assert!(!clean.dirty);
        assert!(!clean.undo());

        // Multi-paragraph selection collapses into one paragraph, undoes and redoes in one step.
        let mut multi = core_of("<title>T</title><p>{ \"z\": [</p><p>1, 2] }</p>");
        let (p1, p2) = (id(&multi, 1), id(&multi, 2));
        multi.sel = Selection { anchor: Pos::new(p1, 0), head: Pos::new(p2, 7) };
        assert!(multi.format_json_selection(JsonFormat::Compact).unwrap());
        assert_eq!(multi.units().len(), 2);
        assert_eq!(multi.text_of(p1).unwrap().text, "{\"z\":[1,2]}");
        assert!(multi.undo());
        assert_eq!(multi.units().len(), 3);
        assert_eq!(multi.text_of(p2).unwrap().text, "1, 2] }");
        assert!(multi.redo());
        assert_eq!(multi.text_of(p1).unwrap().text, "{\"z\":[1,2]}");

        // Code block keeps attributes and surrounding text.
        let mut code = core_of("<title>T</title><pre lang=\"json\" caption=\"Payload\"><code>pre {\"a\":1} post</code></pre>");
        let cb = id(&code, 1);
        code.sel = Selection { anchor: Pos::new(cb, 4), head: Pos::new(cb, 11) };
        assert!(code.format_json_selection(JsonFormat::Pretty).unwrap());
        assert!(serialize(&code.doc).contains("<pre lang=\"json\" caption=\"Payload\"><code>pre {\n  \"a\": 1\n} post</code></pre>"));

        // Table cell text selection works too.
        let mut tbl = core_of("<title>T</title><table><tr><td><p>{\"k\":1}</p></td></tr></table>");
        let cell_p = id(&tbl, 1);
        tbl.sel = Selection { anchor: Pos::new(cell_p, 0), head: Pos::new(cell_p, 7) };
        assert!(tbl.format_json_selection(JsonFormat::Pretty).unwrap());
        assert_eq!(tbl.text_of(cell_p).unwrap().text, "{\n  \"k\": 1\n}");
    }

    #[test]
    fn caret_in_a_code_block_formats_the_whole_block() {
        let mut c = core_of("<title>T</title><pre lang=\"json\"><code>{ \"a\" : [1, 2] }</code></pre><p>{\"p\":1}</p>");
        let (cb, p) = (id(&c, 1), id(&c, 2));
        c.sel = Selection::caret(Pos::new(cb, 3));
        assert!(c.format_json_selection(JsonFormat::Compact).unwrap());
        assert_eq!(c.text_of(cb).unwrap().text, "{\"a\":[1,2]}");
        assert_eq!(c.sel, Selection { anchor: Pos::new(cb, 0), head: Pos::new(cb, 11) });
        c.sel = Selection::caret(Pos::new(cb, 0));
        assert!(c.format_json_selection(JsonFormat::Pretty).unwrap());
        assert_eq!(c.text_of(cb).unwrap().text, "{\n  \"a\": [\n    1,\n    2\n  ]\n}");
        assert!(c.undo());
        assert_eq!(c.text_of(cb).unwrap().text, "{\"a\":[1,2]}");
        // Invalid JSON in the block reports where, counted from the block's start.
        c.text_mut(cb).unwrap().replace(0..0, &RichText::plain("x"));
        c.sel = Selection::caret(Pos::new(cb, 0));
        match c.format_json_selection(JsonFormat::Pretty) {
            Err(JsonFormatError::Syntax(e)) => assert_eq!((e.line(), e.column()), (1, 1)),
            other => panic!("expected syntax error, got {other:?}"),
        }
        // A caret in a paragraph still needs a selection.
        c.sel = Selection::caret(Pos::new(p, 0));
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
    }

    #[test]
    fn unsafe_selections_are_rejected() {
        // Collapsed, title, heading, mixed blocks, nested children, block mode, cell_sel, styled, commented, non-bare link, equation.
        let mut c = core_of(
            "<title>{\"t\":1}</title>\
             <h2>{\"h\":1}</h2>\
             <p>{\"a\":1}</p>\
             <p><b>{\"b\":1}</b></p>\
             <p><a href=\"https://x.test\">{\"x\":1}</a></p>\
             <p>{\"e\":<latex>1</latex>}</p>\
             <p>{\"c\":1}</p>\
             <p>{</p><p>\"child\":1}<ul><li>nested</li></ul></p>\
             <table><tr><td><p>{\"t\":1}</p></td></tr></table>",
        );
        // Collapsed selection.
        let p = id(&c, 2);
        c.sel = Selection::caret(Pos::new(p, 0));
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
        // Title.
        let title_len = c.doc.title.len();
        c.sel = Selection { anchor: Pos::new(TITLE, 0), head: Pos::new(TITLE, title_len) };
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
        // Heading.
        let h = id(&c, 1);
        c.sel = Selection { anchor: Pos::new(h, 0), head: Pos::new(h, 7) };
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
        // Mixed heading + paragraph.
        c.sel = Selection { anchor: Pos::new(h, 0), head: Pos::new(p, 7) };
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
        // Styled bold, non-bare link, and inline equation.
        for unit_ix in [3, 4, 5] {
            let bid = id(&c, unit_ix);
            let len = c.text_of(bid).unwrap().len();
            c.sel = Selection { anchor: Pos::new(bid, 0), head: Pos::new(bid, len) };
            assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
        }
        // Comment-anchored text (`Marks::comments`).
        let comment_p = id(&c, 6);
        c.text_mut(comment_p).unwrap().update_marks(0..7, |m| m.comments.push("c1".into()));
        c.sel = Selection { anchor: Pos::new(comment_p, 0), head: Pos::new(comment_p, 7) };
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
        // Multi-paragraph where one paragraph has children.
        let (k1, k2) = (id(&c, 7), id(&c, 8));
        assert!(!c.block(k2).unwrap().children.is_empty());
        c.sel = Selection { anchor: Pos::new(k1, 0), head: Pos::new(k2, 10) };
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
        // Block mode.
        c.select_block(p);
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
        c.block_sel = None;
        // Table cell selection (`cell_sel`).
        let tbl_id = c.doc.blocks.last().unwrap().id;
        c.cell_sel = Some(CellSel { table: tbl_id, anchor: (0, 0), head: (0, 0), kind: CellSelKind::Range });
        let cell_p = id(&c, 10);
        c.sel = Selection { anchor: Pos::new(cell_p, 0), head: Pos::new(cell_p, 7) };
        assert!(matches!(c.format_json_selection(JsonFormat::Pretty), Err(JsonFormatError::Selection)));
    }
}
