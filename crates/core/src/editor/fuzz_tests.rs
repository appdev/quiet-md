//! Random-edit fuzzer: drives [`Core`] the way the view does (a selection,
//! then one editing command) from a rich seed document and checks the model
//! invariants after every step, plus a save round trip and full undo/redo.
//! Deterministic: a failure prints its seed and step for replay.

use super::core::*;
use super::json::JsonFormat;
use super::table_ops::{CellSel, CellSelKind};
use crate::docxml::{parse, serialize};
use crate::model::*;
use std::collections::HashSet;

const SEED_DOC: &str = r#"<title>随机 <b>编辑</b></title>
<h1>标题一</h1>
<p>普通 <b>加粗</b> <em>斜体</em> <code>code</code> 😀👍🏽 中文<br/>第二行</p>
<h2 folded="true">可折叠</h2>
<p>折叠内容</p>
<ul><li>一<ul><li>一.一</li><li>一.二</li></ul></li><li>二</li></ul>
<ol><li seq="3">三</li><li>四</li></ol>
<checkbox done="true">完成</checkbox>
<blockquote><p>引用一</p><p>引用二</p></blockquote>
<pre lang="rust"><code>fn main() {
    let s = "é";
}</code></pre>
<hr/>
<callout emoji="💡"><p>提示</p><ul><li>提示列表</li></ul></callout>
<grid><column width-ratio="0.5"><p>左</p></column><column width-ratio="0.5"><p>右</p><p>右二</p></column></grid>
<table><colgroup><col width="120"/><col width="80"/><col width="80"/></colgroup><thead><tr><th><p>A</p></th><th><p>B</p></th><th><p>C</p></th></tr></thead><tbody><tr><td colspan="2" rowspan="2"><p>合并</p><ul><li>格内列表</li></ul></td><td><p>3</p></td></tr><tr><td><p>6</p></td></tr><tr><td><p>7</p></td><td><p>8</p></td><td><pre lang="text"><code>a
b</code></pre></td></tr></tbody></table>
<p>公式 <latex>E=mc^2</latex> 结束</p>
<whiteboard type="excalidraw" height="200">{"elements":[
{"id":"r1","type":"rectangle","x":0,"y":0,"width":100,"height":50,"index":"a0","version":1,"versionNonce":1,"seed":1},
{"id":"t1","type":"text","x":10,"y":10,"width":40,"height":25,"index":"a1","version":1,"versionNonce":2,"seed":2,"text":"画","originalText":"画","fontSize":20,"fontFamily":5}
],"files":{}}</whiteboard>
<table caption="表注 $x$"><tr><td><p>注</p></td><td><p>格</p></td></tr></table>
<p>按钮 <button action="OpenLink" src="https://x.cn/?a=1&amp;b" background-color="deep-red">去 &lt;看&gt;</button> 提醒 <time expire-time="1761200000000" notify-time="1761199700000" should-notify="false">x</time> 附件 <source path="/a/c.pdf" name="c.pdf"/> <a href="https://a.com">链接</a> <span text-color="red">红</span></p>
<img src="https://x/y.png" width="200" caption="图"/>
<figure view-type="Preview"><source path="/a/报告.docx" name="报告.docx"/></figure>
<countdown duration="60000" start-time="0" notify="false" color="blue" timing="false"/>
<sub-page-list/>
<datatable src=".assets/3f2a.sqlite" table="任务" view="表格" height="420"/>
<okr id="1"><p>未知</p></okr>
<p>{ "z": [</p>
<p>1, 2] }</p>
<p></p>
"#;

/// The documents a run starts from: the one above, the DocxXML fixture with every
/// block type, and a Markdown page (Obsidian's syntax) as a `.md` file reads.
fn seed_doc(seed: u64) -> Document {
    match seed % 3 {
        0 => parse(SEED_DOC).unwrap(),
        1 => parse(include_str!("../../tests/fixtures/all-blocks.xml")).unwrap(),
        _ => {
            macro_rules! vault { ($f:literal) => { include_str!(concat!("../../tests/fixtures/compat/obsidian/vault/", $f)) } }
            let md = [vault!("Callouts.md"), vault!("Code and math.md"), vault!("HTML and links.md"), vault!("Tables.md"), vault!("Tasks.md"), vault!("Welcome.md")].join("\n");
            crate::markdown::parse_file(&md, "随机", None)
        }
    }
}

const TEXTS: &[&str] = &["a", "中文", "😀", " ", "ab cd", "é", "👍🏽", "x", "汉a字1", "かな"];
const MARKERS: &[&str] = &["# ", "＃＃ ", "- ", "—— ", "1. ", "2． ", "> ", "＞ ", "| ", "[] ", "``` ", "```rust", "···py", "*** "];
const PASTES: &[&str] = &["一\n二", "a\n\nb\nc", "\n", "😀\n中", "line"];

pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub(crate) fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }

    pub(crate) fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// A char-boundary offset in the unit's text (0 for atomic units).
fn offset_in(c: &Core, id: BlockId, rng: &mut Rng) -> usize {
    let Some(t) = c.text_of(id) else { return 0 };
    let mut o = rng.below(t.len() + 1);
    while !t.text.is_char_boundary(o) {
        o -= 1;
    }
    o
}

/// A caret or a range inside one scope, as mouse and keyboard produce.
fn random_selection(c: &mut Core, rng: &mut Rng) {
    let us = c.units();
    let a = *rng.pick(&us);
    let same: Vec<Unit> = us.iter().copied().filter(|u| u.scope == a.scope).collect();
    let b = if rng.chance(60) { a } else { *rng.pick(&same) };
    c.block_sel = None;
    c.cell_sel = None;
    let anchor = Pos::new(a.id, offset_in(c, a.id, rng));
    let head = Pos::new(b.id, offset_in(c, b.id, rng));
    c.sel = Selection { anchor, head };
    c.fix_selection();
}

fn random_kind(rng: &mut Rng) -> BlockKind {
    match rng.below(9) {
        7 => BlockKind::Callout { emoji: "💡".into(), bg: Some(ColorName("light-orange".into())), border: Some(ColorName("orange".into())), text_color: None, md: None },
        8 => BlockKind::Code { lang: "mermaid".into(), caption: None, wrap: true, show_code: false, raw: false },
        0 => BlockKind::Text,
        1 => BlockKind::Heading { level: 1 + rng.below(9) as u8, seq_auto: false },
        2 => BlockKind::Bullet,
        3 => BlockKind::Ordered { seq: None },
        4 => BlockKind::Todo { done: false },
        5 => BlockKind::Quote,
        _ => BlockKind::Code { lang: "plaintext".into(), caption: None, wrap: false, show_code: false, raw: false },
    }
}

fn tables(doc: &Document) -> Vec<BlockId> {
    let mut out = vec![];
    doc.for_each_block(|b| {
        if matches!(b.kind, BlockKind::Table(_)) {
            out.push(b.id)
        }
    });
    out
}

/// One editing command; returns its name for the failure report. `vim` lasts the run
/// (its register and `.`), as the view's does.
fn step(c: &mut Core, rng: &mut Rng, vim: &mut super::vim::VimState, base: &mut Core) -> String {
    if rng.chance(70) {
        random_selection(c, rng);
    }
    if std::env::var("FDL_FUZZ_TRACE").is_ok() {
        eprintln!("  before: sel {:?} block_sel {:?}", c.sel, c.block_sel);
    }
    if c.block_sel.is_some() {
        return block_mode_step(c, rng);
    }
    if rng.chance(25) {
        return more_step(c, rng, base);
    }
    let us = c.units();
    let any = |rng: &mut Rng| rng.pick(&us).id;
    match rng.below(34) {
        0..=2 => {
            let s = *rng.pick(TEXTS);
            c.insert_text(s);
            // 中英文之间自动加空格, as typing does with it on.
            if rng.chance(30) && c.space_typed(s.len()) { return format!("insert_text({s:?})+space_typed"); }
            format!("insert_text({s:?})")
        }
        3 => {
            c.enter();
            "enter".into()
        }
        4 | 5 => {
            c.backspace_to_title = rng.below(2) == 0;
            c.backspace();
            format!("backspace(to_title: {})", c.backspace_to_title)
        }
        6 => {
            c.delete_forward();
            "delete_forward".into()
        }
        7 => {
            c.delete_word_back();
            "delete_word_back".into()
        }
        8 => {
            c.indent();
            "indent".into()
        }
        9 => {
            c.outdent();
            "outdent".into()
        }
        10 => {
            let ids = c.selected_blocks();
            let kind = random_kind(rng);
            let name = format!("turn_into({ids:?}, {kind:?})");
            c.turn_into(&ids, kind);
            name
        }
        11 => {
            match rng.below(3) {
                0 => c.toggle_mark(|m| m.bold, |m, v| m.bold = v),
                1 => c.toggle_mark(|m| m.italic, |m, v| m.italic = v),
                _ => c.toggle_mark(|m| m.code, |m, v| m.code = v),
            }
            "toggle_mark".into()
        }
        12 => {
            c.select_all();
            if rng.chance(50) {
                c.select_all();
            }
            if rng.chance(50) {
                c.delete_selected_blocks();
                return "select_all+delete_selected_blocks".into();
            }
            if c.in_block_mode() && rng.chance(50) {
                // a paste over the selected blocks (#632)
                let s = *rng.pick(MARKDOWN);
                c.begin_group();
                c.paste_over_block_sel();
                c.paste_markdown(s);
                c.end_group();
                return format!("select_all+paste_over_block_sel({s:?})");
            }
            "select_all".into()
        }
        13 => {
            let id = any(rng);
            // a marquee's range (select_blocks) or one block (select_block)
            if rng.chance(50) {
                let head = any(rng);
                c.select_blocks(id, head);
                c.delete_selected_blocks();
                return format!("select_blocks({id:?}, {head:?})+delete_selected_blocks");
            }
            c.select_block(id);
            c.delete_selected_blocks();
            format!("delete_selected_blocks({id:?})")
        }
        14 => {
            let fwd = rng.chance(50);
            c.cell_step(fwd);
            format!("cell_step({fwd})")
        }
        15 => {
            let s = *rng.pick(PASTES);
            c.paste_text(s);
            format!("paste_text({s:?})")
        }
        16 => {
            c.undo();
            "undo".into()
        }
        17 => {
            c.redo();
            "redo".into()
        }
        18 => {
            let id = any(rng);
            if let Some(b) = c.block(id).filter(|b| matches!(b.kind, BlockKind::Code { .. })) {
                let f = !b.folded;
                c.set_code_folded(id, f);
                return format!("set_code_folded({id:?}, {f})");
            }
            if c.can_fold(id) {
                c.toggle_fold(id);
            }
            format!("toggle_fold({id:?})")
        }
        19 => {
            let (a, b) = (any(rng), any(rng));
            let place = *rng.pick(&[DropPlace::Before, DropPlace::After, DropPlace::FirstChild]);
            c.move_blocks(&[a], b, place);
            format!("move_blocks({a:?}, {b:?}, {place:?})")
        }
        20 if rng.chance(20) => board_step(c, rng),
        20 => table_step(c, rng),
        21 => object_step(c, rng),
        26 if rng.chance(30) => {
            // Dropped pictures beside one (a new row, or more columns in one).
            let target = any(rng);
            let before = rng.chance(50);
            let n = 1 + rng.below(3);
            let pics = parse(&format!("<title></title>{}", "<img src=\"dropped.png\"/>".repeat(n))).unwrap().blocks;
            c.insert_images_beside(pics, target, before);
            format!("insert_images_beside({n}, {target:?}, {before})")
        }
        26 => {
            let (image, target) = (any(rng), any(rng));
            let before = rng.chance(50);
            c.move_image_beside(image, target, before);
            format!("move_image_beside({image:?}, {target:?}, {before})")
        }
        22 => {
            if c.sel.head.block != TITLE && !c.is_code(c.sel.head.block) {
                let images = parse("<title></title><img src=\"screenshot.png\"/><p></p>").unwrap();
                c.paste_blocks(images.blocks);
            }
            "paste_image".into()
        }
        23 => {
            // A line-start Markdown marker typed as the editor view does it.
            let s = *rng.pick(MARKERS);
            if rng.chance(50) && c.text_of(c.sel.head.block).is_some() {
                c.sel = Selection::caret(Pos::new(c.sel.head.block, 0));
            }
            c.insert_text(s);
            if s.ends_with(' ') {
                let _ = c.markdown_block_shortcut() || c.markdown_divider();
            } else if !c.markdown_enter_shortcut() {
                c.enter();
            }
            format!("markdown({s:?})")
        }
        // A miss on the chance guard falls through to trailing_line below.
        24 if rng.chance(15) => format!("space_document = {}", c.space_document()),
        // a version from elsewhere restored over the page (cloud history)
        24 if rng.chance(5) => {
            let doc = parse("<title>Restored</title><h1>Heading</h1><p>one</p><ul><li>two</li></ul>").unwrap();
            c.replace_document(doc);
            "replace_document".into()
        }
        25 if rng.chance(40) => {
            // `$x$` typed delimiters first (#69), then the caret leaves it.
            let d = *rng.pick(&["$$", "$$$$"]);
            c.insert_text(d);
            let h = c.sel.head;
            if c.sel.is_collapsed() && h.offset >= d.len() / 2 && c.text_of(h.block).is_some_and(|t| t.text[..h.offset].ends_with(d)) {
                c.sel = Selection::caret(Pos::new(h.block, h.offset - d.len() / 2));
            }
            for ch in ["x", "^", "2"] {
                c.insert_text(ch);
                c.markdown_inline_shortcut();
                c.equation_on_leave();
            }
            random_selection(c, rng);
            format!("equation_on_leave({d:?}) = {}", c.equation_on_leave())
        }
        27 if c.cell_sel.is_none() => vim_step(c, rng, vim),
        28 => {
            // 全部替换 (`find::replace_all`): a letter or a short pattern, in either mode.
            let (q, with, regex) = *rng.pick(&[("a", "xy", false), ("e", "", false), ("[a-c]+", "$0$0", true), ("(\\w)(\\w)", "$2$1", true), ("\\n", " ", true)]);
            let n = crate::find::replace_all(c, q, with, regex).unwrap_or(0);
            format!("replace_all({q:?}, {with:?}, {regex}) = {n}")
        }
        29 => group_step(c, rng),
        30 => {
            // A multi-level number typed at a heading's start turns numbering on.
            let headings: Vec<_> = us.iter().filter(|u| matches!(c.kind_of(u.id), Some(BlockKind::Heading { .. }))).map(|u| u.id).collect();
            if !headings.is_empty() {
                let id = *rng.pick(&headings);
                c.sel = Selection::caret(Pos::new(id, 0));
                c.insert_text(rng.pick(&["1.1. ", "1.1.1. "]));
                c.markdown_block_shortcut();
            }
            "heading_number_shortcut".into()
        }
        31 => {
            let n = c.indent_all_paragraphs();
            format!("indent_all_paragraphs = {n}")
        }
        32 => {
            // A revision written outside (or merged on save) taken in as one step: the seed
            // document, or this one with a paragraph more.
            // Threads stay out of the history (`keep_outside_history`): the seed comes back with
            // the threads there are now, a deleted one's anchors gone, as a file written since would.
            let next = if rng.chance(50) {
                let mut d = base.doc.clone();
                let now: HashSet<String> = c.doc.comments.iter().map(|t| t.id.clone()).collect();
                crate::comments::strip(&mut d, |id| !now.contains(id));
                d.comments = c.doc.comments.clone();
                d
            } else { let mut d = c.doc.clone(); d.blocks.push(crate::model::Block::text(rng.pick(TEXTS))); d };
            c.take_revision(next);
            "take_revision".into()
        }
        33 => {
            // Sometimes select the seed's entire JSON value so the fuzzer
            // reaches the cross-paragraph edit as well as rejecting other ranges.
            if rng.chance(70) && let Some(pair) = c.doc.blocks.windows(2).find(|p| p[0].text.text == "{ \"z\": [" && p[1].text.text == "1, 2] }") {
                let start = Pos::new(pair[0].id, 0);
                let end = Pos::new(pair[1].id, pair[1].text.len());
                c.cell_sel = None;
                c.sel = Selection { anchor: end, head: start };
            }
            let format = *rng.pick(&[JsonFormat::Pretty, JsonFormat::Compact]);
            format!("format_json_selection({format:?}) = {:?}", c.format_json_selection(format))
        }
        _ => {
            c.trailing_line();
            "trailing_line".into()
        }
    }
}

const MARKDOWN: &[&str] = &["# 标题\n\n- 一\n  - 二\n1. 三\n\n> [!tip] 提示\n> 内容", "| a | b |\n| :- | -: |\n| 1 | 2 |", "```rust\nfn x() {}\n```", "- [ ] 待办\n- [x] 完成",
    "$$\nx^2\n$$", "**粗** *斜* ~~删~~ `码` [链](https://a.b) $y$", "---", "![图](https://x/y.png)", "a[^1]\n\n[^1]: 注", "<b>html</b>", "> 引\n>\n> 二段"];

fn random_color(rng: &mut Rng) -> Option<ColorName> {
    rng.pick(&[None, Some("red"), Some("light-blue"), Some("medium-gray"), Some("deep-red")]).map(|s| ColorName(s.into()))
}

/// A toolbar's mark change (colors, links, underline, strike), named.
fn random_marks(rng: &mut Rng) -> (&'static str, fn(&mut Marks)) {
    *rng.pick(&[
        ("link", (|m: &mut Marks| m.link = Some("https://e.com/?a=1&b=<x>".into())) as fn(&mut Marks)),
        ("unlink", |m: &mut Marks| m.link = None),
        ("text_color", |m: &mut Marks| m.text_color = Some(ColorName("red".into()))),
        ("bg_color", |m: &mut Marks| m.bg_color = Some(ColorName("light-yellow".into()))),
        ("no colors", |m: &mut Marks| (m.text_color, m.bg_color) = (None, None)),
        ("underline", |m: &mut Marks| m.underline = true),
        ("strike", |m: &mut Marks| m.strike = true),
        ("plain", |m: &mut Marks| (m.bold, m.italic, m.underline, m.strike, m.code) = (false, false, false, false, false)),
    ])
}

/// Blocks as our own clipboard carries them (DocxXML in the item's metadata, read back with new ids).
fn reparse(blocks: Vec<Block>) -> Vec<Block> {
    parse(&serialize(&Document { blocks, ..Default::default() })).map(|d| d.blocks).unwrap_or_default()
}

/// Visible blocks (not under a fold) that `f` picks.
fn visible(c: &Core, f: impl Fn(&Block) -> bool) -> Vec<BlockId> {
    c.block_order(true).into_iter().filter(|id| c.block(*id).is_some_and(&f)).collect()
}

/// Inline objects `f` picks, where the caret can reach them.
fn objects(c: &Core, f: impl Fn(&InlineKind) -> bool) -> Vec<Pos> {
    let mut out = vec![];
    for u in c.units().into_iter().filter(|u| u.text) {
        let Some(t) = c.text_of(u.id) else { continue };
        out.extend(t.spans().filter(|(_, m)| m.inline.as_ref().is_some_and(|i| f(&i.kind))).map(|(r, _)| Pos::new(u.id, r.start)));
    }
    out
}

/// The commands the menus, toolbars, dialogs and drops send (the less common half of the view).
/// `base` is the seed document: what changes outside the edit history (links a move
/// rewrote, the file's title) changes there too, as it would have been then.
fn more_step(c: &mut Core, rng: &mut Rng, base: &mut Core) -> String {
    let us = c.units();
    let any = |rng: &mut Rng| rng.pick(&us).id;
    match rng.below(37) {
        35 | 36 => comment_step(c, rng),
        33 => {
            // 属性 panel: set, rename, move, remove one, or write the YAML by hand.
            use crate::props::{self, Value};
            let src = c.doc.props.clone().unwrap_or_default();
            let keys = ["a", "tags", "评分", "x y"];
            let key = *rng.pick(&keys);
            let values = [Value::Text("v: #".into()), Value::List(vec!["p".into(), "q r".into()]), Value::Number("5".into()), Value::Checkbox(true), Value::Date("2026-12-05".into()), Value::Text(String::new())];
            let yaml = match rng.below(5) {
                0 => props::rename(&src, key, rng.pick(&keys)),
                1 => props::move_to(&src, key, rng.below(4)),
                2 => props::remove(&src, key),
                3 => rng.pick(&["", "a: 1\n# c\nn:\n  m: 1\n", "bad: [x\n"]).to_string(),
                _ => props::set(&src, key, rng.pick(&values)),
            };
            c.set_props(yaml);
            format!("set_props({key:?})")
        }
        0 => {
            c.delete_to_start();
            "delete_to_start".into()
        }
        1 => {
            // An input method replacing its marked text in the caret's block.
            let id = c.sel.head.block;
            let Some(t) = c.text_of(id).map(|t| t.text.clone()) else { return "replace_in_block(atomic)".into() };
            let (mut a, mut b) = (rng.below(t.len() + 1), rng.below(t.len() + 1));
            while !t.is_char_boundary(a) { a -= 1 }
            while !t.is_char_boundary(b) { b -= 1 }
            let (a, b) = (a.min(b), a.max(b));
            let s = *rng.pick(TEXTS);
            c.replace_in_block(id, a..b, s);
            format!("replace_in_block({id:?}, {a}..{b}, {s:?})")
        }
        2 => {
            let ps = objects(c, |k| matches!(k, InlineKind::Button(_)));
            let Some(&p) = ps.get(rng.below(ps.len().max(1))) else { return "set_button(none)".into() };
            let b = InlineButton { text: rng.pick(&["去", "", "a & <b>"]).to_string(), action: ButtonAction::OpenLink, src: "https://x.cn/?q=1&r=2".into(), color: "light-blue".into() };
            c.set_button(p, &b);
            format!("set_button({p:?})")
        }
        3 => {
            let ps = objects(c, |k| matches!(k, InlineKind::Reminder(_)));
            let Some(&p) = ps.get(rng.below(ps.len().max(1))) else { return "set_reminder(none)".into() };
            c.set_reminder(p, &InlineReminder { expire: 1_800_000_000_000, notify: 1_799_999_000_000, should_notify: rng.chance(50), whole_day: rng.chance(50) });
            format!("set_reminder({p:?})")
        }
        4 => {
            let fs = visible(c, |b| matches!(b.kind, BlockKind::File(_)));
            let Some(&id) = fs.get(rng.below(fs.len().max(1))) else { return "file view(none)".into() };
            match rng.below(3) {
                0 => { c.set_file_view(id, FileView::Card); format!("set_file_view({id:?}, Card)") }
                1 => { c.set_file_view(id, FileView::Preview); format!("set_file_view({id:?}, Preview)") }
                _ => { c.file_to_inline(id); format!("file_to_inline({id:?})") }
            }
        }
        5 => {
            let ps = objects(c, |k| matches!(k, InlineKind::File(_)));
            let Some(&p) = ps.get(rng.below(ps.len().max(1))) else { return "inline_to_file(none)".into() };
            let v = *rng.pick(&[FileView::Card, FileView::Preview]);
            format!("inline_to_file({p:?}, {v:?}) = {:?}", c.inline_to_file(p, v))
        }
        6 => {
            let ts = visible(c, |b| matches!(b.kind, BlockKind::DataTable(_)));
            let Some(&id) = ts.get(rng.below(ts.len().max(1))) else { return "set_table_ref(none)".into() };
            let Some(BlockKind::DataTable(mut t)) = c.block(id).map(|b| b.kind.clone()) else { unreachable!() };
            match rng.below(3) {
                0 => t.height = (100 + rng.below(800)) as f32,
                1 => t.width = rng.chance(50).then(|| (300 + rng.below(900)) as f32),
                _ => (t.table, t.view) = (Some("表 & <1>".into()), rng.chance(50).then(|| "看板".into())),
            }
            format!("set_table_ref({id:?}) = {}", c.set_table_ref(id, t))
        }
        7 => {
            // The slash menu: a block after the caret's (or in place of an empty paragraph).
            let head = c.sel.head.block;
            let empty = c.block(head).is_some_and(|b| matches!(b.kind, BlockKind::Text) && b.text.is_empty() && b.children.is_empty());
            let (name, b) = match rng.below(9) {
                0 => ("divider", Block::new(BlockKind::Divider, RichText::default())),
                1 => ("countdown", Block::new(BlockKind::Countdown(Default::default()), RichText::default())),
                2 => ("board", Block::new(BlockKind::Board(std::sync::Arc::default()), RichText::default())),
                3 => ("datatable", Block::new(BlockKind::DataTable(crate::table::TableRef::new(".assets/n.sqlite")), RichText::default())),
                4 => {
                    let (nr, nc) = (1 + rng.below(3), 1 + rng.below(3));
                    let t = Table { col_widths: vec![100.; nc], header_rows: 0, header_col: false, caption: None, rows: (0..nr).map(|_| (0..nc).map(|_| TableCell::empty()).collect()).collect(), nowrap: vec![] };
                    ("table", Block::new(BlockKind::Table(t), RichText::default()))
                }
                5 => {
                    let n = 2 + rng.below(3);
                    let cols = (0..n).map(|_| Block::new(BlockKind::Column { ratio: 1. / n as f32 }, RichText::default()).with_children(vec![Block::text("")])).collect();
                    ("grid", Block::new(BlockKind::Grid, RichText::default()).with_children(cols))
                }
                6 => ("callout", Block::new(BlockKind::Callout { emoji: "💡".into(), bg: None, border: None, text_color: None, md: None }, RichText::default()).with_children(vec![Block::text("")])),
                7 => ("quote", Block::new(BlockKind::Quote, RichText::default()).with_children(vec![Block::text("")])),
                _ => ("sub-page-list", Block::new(BlockKind::SubPageList, RichText::default())),
            };
            if head == TITLE || c.is_code(head) { return format!("slash {name}: not here") }
            let turn = name == "callout" || name == "quote";
            if turn && empty {
                c.turn_into(&[head], b.kind);
                return format!("slash {name}: turn_into");
            }
            // the caret: in the first cell, column or child, else on the paragraph after
            let first = match &b.kind { BlockKind::Table(t) => Some(t.rows[0][0].blocks[0].id), _ => b.children.first().map(|ch| ch.children.first().map_or(ch.id, |g| g.id)) };
            let nid = c.insert_block(b);
            let after = if turn { nid } else { c.ensure_paragraph_after(nid) };
            c.sel = Selection::caret(Pos::new(first.unwrap_or(after), 0));
            format!("slash {name}: insert_block -> {nid:?}")
        }
        8 => {
            // Files dropped on the page: beside a block, or at the caret.
            let blocks = parse("<title></title><img src=\"drop.png\" width=\"40\"/><figure view-type=\"Card\"><source path=\"/d/a.zip\" name=\"a.zip\"/></figure>").unwrap().blocks;
            let blocks = blocks[..1 + rng.below(blocks.len())].to_vec();
            let last = blocks.last().unwrap().id;
            (c.block_sel, c.cell_sel) = (None, None);
            if rng.chance(50) {
                let (t, place) = (any(rng), *rng.pick(&[DropPlace::Before, DropPlace::After, DropPlace::FirstChild]));
                if t == TITLE { return "insert_blocks_at(title)".into() }
                c.insert_blocks_at(blocks, t, place);
                c.sel = Selection::caret(Pos::new(last, 0));
                return format!("insert_blocks_at({t:?}, {place:?})");
            }
            let first = c.doc.blocks.first().map(|b| b.id).unwrap();
            if c.sel.head.block == TITLE { c.insert_blocks_at(blocks, first, DropPlace::Before) } else { c.insert_blocks(blocks); }
            let p = c.ensure_paragraph_after(last);
            c.sel = Selection::caret(Pos::new(p, 0));
            "insert_blocks".into()
        }
        9 => {
            let os = visible(c, |b| matches!(b.kind, BlockKind::Ordered { .. }));
            let Some(&id) = os.get(rng.below(os.len().max(1))) else { return "set_ordered_number(none)".into() };
            let (v, cont) = (rng.below(12) as u32, rng.chance(30));
            c.set_ordered_number(id, v, cont);
            format!("set_ordered_number({id:?}, {v}, {cont})")
        }
        10 => {
            let ids = c.selected_blocks();
            let kind = random_kind(rng);
            let name = format!("toggle_turn_into({ids:?}, {kind:?})");
            c.toggle_turn_into(&ids, kind);
            name
        }
        11 => {
            let cs = visible(c, |b| b.kind.is_container() && !matches!(b.kind, BlockKind::Grid | BlockKind::Column { .. }));
            let Some(&id) = cs.get(rng.below(cs.len().max(1))) else { return "unwrap_container(none)".into() };
            let kids: Vec<BlockId> = c.block(id).unwrap().children.iter().map(|b| b.id).collect();
            c.unwrap_container(&kids);
            format!("unwrap_container({id:?})")
        }
        12 => {
            let ids = c.selected_blocks();
            let a = *rng.pick(&[Align::Left, Align::Center, Align::Right]);
            c.set_align(&ids, a);
            format!("set_align({ids:?}, {a:?})")
        }
        13 => {
            let ids = c.selected_blocks();
            let bg = random_color(rng);
            c.set_block_bg(&ids, bg.clone());
            format!("set_block_bg({ids:?}, {bg:?})")
        }
        14 => {
            let ts = visible(c, |b| matches!(b.kind, BlockKind::Todo { .. }));
            let Some(&id) = ts.get(rng.below(ts.len().max(1))) else { return "toggle_todo(none)".into() };
            c.toggle_todo(id);
            format!("toggle_todo({id:?})")
        }
        15 => {
            let mut all = vec![];
            c.doc.for_each_block(|b| all.push(b.id));
            let id = *rng.pick(&all);
            c.unfold_to(id);
            format!("unfold_to({id:?})")
        }
        16 => {
            let id = any(rng);
            if id == TITLE { return "delete_block(title)".into() }
            c.delete_block(id);
            format!("delete_block({id:?})")
        }
        17 => {
            // ⌘⇧↑ / ⌘⇧↓ (the view's move_block_by): the selected blocks swap with the sibling before / after them.
            let down = rng.chance(50);
            let ids = c.selected_blocks();
            let (Some(&first), Some(&last)) = (ids.first(), ids.last()) else { return "move_block_by(nothing)".into() };
            let Some(path) = find_path(&c.doc.blocks, if down { last } else { first }) else { return "move_block_by(gone)".into() };
            let siblings: Vec<BlockId> = match parent_path(&path) {
                None => c.doc.blocks.iter().map(|b| b.id).collect(),
                Some(pp) => match (block_at(&c.doc.blocks, pp).map(|p| &p.kind), path.last()) {
                    (Some(BlockKind::Table(t)), Some(Seg::Cell(r, col, _))) => t.rows[*r][*col].blocks.iter().map(|b| b.id).collect(),
                    (Some(_), _) => block_at(&c.doc.blocks, pp).unwrap().children.iter().map(|b| b.id).collect(),
                    (None, _) => return "move_block_by(no parent)".into(),
                },
            };
            let Some(i) = siblings.iter().position(|x| *x == if down { last } else { first }) else { return "move_block_by(not a sibling)".into() };
            let other = if down { siblings.get(i + 1).copied() } else { i.checked_sub(1).map(|k| siblings[k]) };
            if let Some(o) = other { c.move_block(o, if down { first } else { last }, !down) }
            format!("move_block_by({ids:?}, down {down})")
        }
        18 => {
            let gs = visible(c, |b| matches!(b.kind, BlockKind::Grid));
            let Some(&g) = gs.get(rng.below(gs.len().max(1))) else { return "grid(none)".into() };
            let n = c.column_ratios(g).len();
            match rng.below(3) {
                0 => {
                    let at = rng.below(n + 1);
                    format!("add_column({g:?}, {at}) = {:?}", c.add_column(g, at))
                }
                1 => {
                    // A divider dragged between two neighbours: what one gains the other gives.
                    let mut r = c.column_ratios(g);
                    if n < 2 { return "set_column_ratios(one column)".into() }
                    let i = rng.below(n - 1);
                    let d = (r[i] + r[i + 1]) * (rng.below(100) as f32 / 100.) - r[i];
                    let (lo, hi) = (r[i] + d, r[i + 1] - d);
                    if lo < 0.04 || hi < 0.04 { return "set_column_ratios(too narrow)".into() }
                    (r[i], r[i + 1]) = (lo, hi);
                    c.set_column_ratios(g, &r);
                    format!("set_column_ratios({g:?}, {r:?})")
                }
                _ => {
                    let col = c.block(g).unwrap().children[rng.below(n)].id;
                    c.focus_column_end(col);
                    format!("focus_column_end({col:?})")
                }
            }
        }
        19 => {
            let (what, f) = random_marks(rng);
            c.apply_marks(f);
            format!("apply_marks({what})")
        }
        20 => {
            // A URL typed, then a space.
            let url = *rng.pick(&["https://a.cn/x?y=1", "www.b.org", "http://例.中国"]);
            c.insert_text(url);
            c.insert_text(" ");
            format!("autolink({url:?}) = {}", c.autolink())
        }
        21 => {
            let s = *rng.pick(MARKDOWN);
            c.paste_markdown(s);
            format!("paste_markdown({s:?})")
        }
        22 => {
            // ⌘C / ⌘X, then ⌘V where the caret goes: our own copy, another app's HTML, or Markdown text.
            let cut = rng.chance(40);
            let Some((text, blocks)) = c.copied() else { return "copy (nothing)".into() };
            if cut { c.delete_selection() }
            random_selection(c, rng);
            let how = rng.below(3);
            match how {
                0 => { let b = reparse(blocks); if !b.is_empty() { c.paste_blocks(b) } }
                1 => {
                    let html = crate::clip_html::blocks_to_html(&blocks, std::path::Path::new("/lib"));
                    let b = crate::paste::html_to_blocks(&html);
                    if !b.is_empty() && c.sel.head.block != TITLE && !c.is_code(c.sel.head.block) { c.paste_blocks(b) } else { c.paste_text(&text) }
                }
                _ => c.paste_markdown(&crate::markdown::clipboard(None, &blocks, std::path::Path::new("/lib"))),
            }
            format!("{} + paste (way {how})", if cut { "cut" } else { "copy" })
        }
        23 => {
            let mut srcs = vec![];
            c.doc.for_each_block(|b| if let BlockKind::Image { src, .. } = &b.kind { srcs.push(src.clone()) });
            let Some(from) = srcs.get(rng.below(srcs.len().max(1))).cloned() else { return "relink_image(none)".into() };
            base.relink_image(&from, "relinked/新 图.png");
            format!("relink_image({from:?}) = {}", c.relink_image(&from, "relinked/新 图.png"))
        }
        24 => {
            let to = |s: &str| s.starts_with('/').then(|| format!("/moved{s}"));
            base.relink_files(&to);
            let changed = c.relink_files(&to);
            format!("relink_files = {changed}")
        }
        25 => {
            let t = *rng.pick(&["新标题", "", "a/b <c> & 😀👍🏽", "  空格  "]);
            // (a title it already has changes nothing, the history included)
            if c.doc.title.text != t { base.receive_file_title(t) }
            c.receive_file_title(t);
            format!("receive_file_title({t:?})")
        }
        26 => {
            // The picture's own controls: size, crop and description.
            let is = visible(c, |b| matches!(b.kind, BlockKind::Image { .. }));
            let Some(&id) = is.get(rng.below(is.len().max(1))) else { return "image props(none)".into() };
            c.checkpoint(EditKind::Other);
            let w = (20 + rng.below(600)) as f32;
            let which = rng.below(3);
            if let Some(BlockKind::Image { width, height, caption, crop, .. }) = c.block_mut(id).map(|b| &mut b.kind) {
                match which {
                    0 => (*width, *height) = (Some(w), Some(w / 2.)),
                    1 => *crop = Some([0.1, 0.2, 0.9, 0.75]),
                    _ => *caption = Some("说明 \"引\" & <x>".into()),
                }
            }
            format!("image props({id:?}, {which})")
        }
        27 => {
            // A code block's language, name (caption.rs) and wrapping.
            let cs = visible(c, |b| matches!(b.kind, BlockKind::Code { .. }));
            let Some(&id) = cs.get(rng.below(cs.len().max(1))) else { return "code props(none)".into() };
            c.checkpoint(EditKind::Other);
            let which = rng.below(5);
            if let Some(BlockKind::Code { lang, caption, wrap, show_code, raw }) = c.block_mut(id).map(|b| &mut b.kind) {
                match which {
                    0 => *lang = ["mermaid", "rust", "plaintext", "cpp"][(*wrap as usize + lang.len()) % 4].into(),
                    1 => *caption = Some("名 & <x>".into()),
                    2 => *wrap = !*wrap,
                    3 => *show_code = !*show_code,
                    // A Markdown file's HTML block, written back as it is.
                    _ => *raw = !*raw,
                }
            }
            format!("code props({id:?}, {which})")
        }
        28 => {
            let cs = visible(c, |b| matches!(b.kind, BlockKind::Countdown(_)));
            let Some(&id) = cs.get(rng.below(cs.len().max(1))) else { return "countdown(none)".into() };
            c.checkpoint(EditKind::Other);
            if let Some(BlockKind::Countdown(cd)) = c.block_mut(id).map(|b| &mut b.kind) {
                (cd.duration, cd.start, cd.by_date, cd.notify) = (3601., 1_700_000_000_000, !cd.by_date, !cd.notify);
                cd.dhms = [0, 1, 0, 0];
            }
            format!("countdown settings({id:?})")
        }
        29 => {
            let down = rng.chance(50);
            c.extend_into_blocks(down);
            format!("extend_into_blocks({down})")
        }
        30 => {
            let id = any(rng);
            if id == TITLE { return "insert_paragraph_after(title)".into() }
            let p = c.insert_paragraph_after(id);
            c.sel = Selection::caret(Pos::new(p, 0));
            format!("insert_paragraph_after({id:?})")
        }
        31 => {
            c.delete_selection();
            "delete_selection".into()
        }
        32 => {
            // 转换为 from the block's own menu (a callout's acts on what it holds; 高亮块 unwraps it).
            let id = any(rng);
            if id == TITLE { return "block menu turn(title)".into() }
            let kind = random_kind(rng);
            let name = format!("block menu turn({id:?}, {kind:?})");
            let kids: Option<Vec<BlockId>> = c.block(id).filter(|b| matches!(b.kind, BlockKind::Callout { .. })).map(|b| b.children.iter().map(|c| c.id).collect());
            match kids {
                Some(ids) if matches!(kind, BlockKind::Callout { .. }) => c.unwrap_container(&ids),
                Some(ids) => c.turn_into(&ids, kind),
                None => c.turn_into(&[id], kind),
            }
            c.clear_block_sel();
            name
        }
        _ => {
            // Tab in a table's last cell, or ⌘⏎ to leave a code block: the caret goes to the start.
            let id = any(rng);
            c.caret_to_end_of(id);
            "caret_to_end_of".into()
        }
    }
}

/// Vim 编辑模式: a few random Normal / Visual keys (operators, counts, text objects, `.`, `u`, ⌃R,
/// `j` / `k` as the view moves them, Flash jumps), with typing while they leave it in Insert, then
/// Esc. The state lasts the run, so the register and `.` carry over from earlier keys.
fn vim_step(c: &mut Core, rng: &mut Rng, vim: &mut super::vim::VimState) -> String {
    use super::vim::{FlashKeyResult, VimKey, VimMode};
    const KEYS: &[char] = &['h', 'j', 'k', 'l', 'w', 'b', 'e', 'W', 'B', 'E', '0', '$', '^', '_', 'G', 'x', 'X', 'd', 'c', 'y', 'Y', 'p', 'P', 'J', 'D', 'C',
        'o', 'O', 'i', 'I', 'a', 'A', 'v', 'V', 'u', '.', '~', 'r', '>', '<', '2', '3', 'f', 'F', 't', 'T', ';', ',', 'g', '{', '}', '[', ']', 's', 'S',
        '(', ')', '"', '`', 'n', 'N', '/'];
    // What the view does when the pointer or another command moved the caret: a range is Visual.
    if c.block_sel.is_none() && !c.sel.is_collapsed() && vim.mode == VimMode::Normal { vim.mode = VimMode::VisualChar } else if !vim.is_visual() { vim.enter_normal(c) }
    let mut keys = String::new();
    for _ in 0..1 + rng.below(8) {
        // Block mode and cells take the keys from Vim, in the view.
        if c.block_sel.is_some() || c.cell_sel.is_some() { break }
        if vim.mode == VimMode::Insert {
            let s = *rng.pick(TEXTS);
            c.insert_text(s);
            vim.note_inserted_text(s);
            vim.handle_key(c, VimKey::named("escape"));
            keys.push_str("‹ins›");
            continue;
        }
        let key = match rng.below(20) {
            0 => { keys.push_str("‹⌃R›"); VimKey::ctrl_char('r') }
            1 => { keys.push_str("‹space›"); VimKey::named("space") }
            _ => { let k = *rng.pick(KEYS); keys.push(k); VimKey::char(k) }
        };
        let out = vim.handle_key(c, key);
        // `j` / `k`: the view moves the caret by laid-out rows, here a text line each.
        if let Some(super::vim::VimViewCmd::MoveVertical { count, down, extend }) = out.view_cmd {
            for _ in 0..count.max(1) {
                let all = c.units();
                let scope = all.iter().find(|u| u.id == c.sel.head.block).and_then(|u| u.scope);
                let us: Vec<Unit> = all.into_iter().filter(|u| u.text && u.scope == scope).collect();
                let Some(i) = us.iter().position(|u| u.id == c.sel.head.block) else { break };
                let Some(n) = (if down { us.get(i + 1) } else { i.checked_sub(1).and_then(|i| us.get(i)) }) else { break };
                let t = c.text_of(n.id).map(|t| t.text.clone()).unwrap_or_default();
                let mut o = c.sel.head.offset.min(t.len());
                while !t.is_char_boundary(o) { o -= 1 }
                let p = Pos::new(n.id, o);
                if extend { c.sel.head = p } else { c.sel = Selection::caret(p) }
            }
            vim.post_vertical_move(c);
        }
        // Flash: a letter of some text, then a label of what it found (or Esc).
        let mut tries = 0;
        while vim.flash.active && tries < 4 {
            tries += 1;
            let texts: Vec<(BlockId, RichText)> = c.units().into_iter().filter(|u| u.text).filter_map(|u| c.text_of(u.id).map(|t| (u.id, t.clone()))).collect();
            let visible: Vec<(BlockId, &RichText, std::ops::Range<usize>)> = texts.iter().map(|(id, t)| (*id, t, 0..t.len())).collect();
            let label = vim.flash.targets.get(rng.below(vim.flash.targets.len().max(1))).map(|t| t.label.clone()).filter(|_| !vim.flash.query.is_empty() && rng.chance(80));
            let ch = match label {
                Some(l) => l.chars().next().unwrap_or('a'),
                None if rng.chance(15) => { vim.handle_flash_key(c, &VimKey::named("escape")); keys.push_str("‹esc›"); break }
                None => texts.iter().map(|(_, t)| t.text.as_str()).filter(|t| !t.is_empty()).nth(rng.below(texts.len())).and_then(|t| t.chars().nth(rng.below(t.chars().count()))).unwrap_or('a'),
            };
            keys.push(ch);
            if vim.handle_flash_key(c, &VimKey::char(ch)) == FlashKeyResult::Refresh { vim.update_flash(&visible, c.sel.head) }
        }
        if vim.flash.active { vim.handle_flash_key(c, &VimKey::named("escape")); }
    }
    if vim.mode == VimMode::Insert || rng.chance(70) { vim.handle_key(c, VimKey::named("escape")); }
    format!("vim({keys:?})")
}

/// Keys Vim's tests and fuzzing press: motions, operators, counts, text objects, Visual, `.`, `u`.
const VIM_KEYS: &[char] = &['h', 'l', 'j', 'k', 'w', 'b', 'e', 'W', 'B', 'E', '0', '$', '^', 'G', 'x', 'X', 'd', 'c', 'y', 'p', 'P', 'J', 'D', 'C', 'Y',
    'o', 'O', 'i', 'I', 'a', 'A', 'v', 'V', 'u', '.', '~', 'r', '>', '<', '2', '3', '0', 'f', 'F', 't', 'T', ';', ',', 'g', '{', '}', '[', ']', 'h', 's', 'S',
    'n', 'N', '(', '"', '{', 'w', '\'', '`', 'B', 'b', ' ', '中', '😀'];

/// One random key into `vim`, as the editor gives it: in Insert typing (with Enter and Backspace),
/// `j` / `k` by logical lines (no layout here), Flash given up (it waits for labels the view has).
fn vim_key(c: &mut Core, vim: &mut super::vim::VimState, rng: &mut Rng, log: &mut String) {
    use super::vim::{InsertKey, VimKey, VimMode, VimViewCmd};
    if vim.mode == VimMode::Insert {
        match rng.below(10) {
            0 => {
                c.enter();
                vim.note_inserted_key(InsertKey::Enter);
                log.push_str("‹cr›");
            }
            1 => {
                c.backspace();
                vim.note_inserted_key(InsertKey::Backspace);
                log.push_str("‹bs›");
            }
            2..=4 => {
                vim.handle_key(c, VimKey::named("escape"));
                log.push_str("‹esc›");
            }
            _ => {
                let s = *rng.pick(TEXTS);
                c.insert_text(s);
                vim.note_inserted_text(s);
                log.push_str(s);
            }
        }
        return;
    }
    let key = match rng.below(40) {
        0 => VimKey::named("escape"),
        1 => VimKey::ctrl_char('r'),
        2 => VimKey::named("backspace"),
        _ => VimKey::char(*rng.pick(VIM_KEYS)),
    };
    log.push_str(&key.ch.filter(|_| !key.ctrl).map_or_else(|| format!("‹{}{}›", if key.ctrl { "C-" } else { "" }, key.key), String::from));
    let out = vim.handle_key(c, key);
    if let Some(VimViewCmd::MoveVertical { count, down, extend }) = out.view_cmd {
        let us = c.units();
        let i = us.iter().position(|u| u.id == c.sel.head.block).unwrap_or(0);
        let j = if down { (i + count).min(us.len() - 1) } else { i.saturating_sub(count) };
        let p = Pos::new(us[j].id, 0);
        if extend { c.sel.head = p } else { c.sel = Selection::caret(p) }
        vim.post_vertical_move(c);
    }
    if vim.flash.active {
        vim.handle_key(c, VimKey::named("escape"));
    }
}

/// An edit group (Vim's one undo step for a command or an Insert): a few edits inside, maybe an
/// undo among them, and the group undone and redone whole.
fn group_step(c: &mut Core, rng: &mut Rng) -> String {
    let before = c.doc.clone();
    c.begin_group();
    let mut names = vec![];
    for _ in 0..1 + rng.below(4) {
        if rng.chance(15) {
            c.undo();
            names.push("undo".to_string());
            continue;
        }
        let s = *rng.pick(TEXTS);
        match rng.below(4) {
            0 => c.insert_text(s),
            1 => c.enter(),
            2 => c.backspace(),
            _ => c.paste_text(rng.pick(PASTES)),
        }
        names.push(format!("edit({s:?})"));
    }
    c.end_group();
    let undid = names.iter().any(|n| n == "undo");
    if !undid && c.doc != before && rng.chance(50) {
        // The group's edits are one step: one undo brings the document back.
        let after = c.doc.clone();
        c.undo();
        assert!(unfolded(&c.doc) == unfolded(&before), "one undo after a group leaves {}", diff(&unfolded(&before), &unfolded(&c.doc)));
        c.redo();
        assert!(unfolded(&c.doc) == unfolded(&after), "redo after a group's undo");
    }
    format!("group[{}]", names.join(", "))
}

/// 画板: a random board block gets a changed scene (what leaving the
/// full-window board writes back).
fn board_step(c: &mut Core, rng: &mut Rng) -> String {
    let mut boards = vec![];
    c.doc.for_each_block(|b| if let BlockKind::Board(bd) = &b.kind { boards.push((b.id, (**bd).clone())) });
    if boards.is_empty() {
        return "set_board(none)".into();
    }
    let (id, mut bd) = boards.swap_remove(rng.below(boards.len()));
    match rng.below(4) {
        0 if !bd.elements.is_empty() => {
            let i = rng.below(bd.elements.len());
            let e = &mut bd.elements[i];
            e.x += rng.below(200) as f64 - 100.5;
            // (bound text only turns with its container)
            if e.container_id().is_none() { e.angle = rng.below(7) as f64 * 0.5 }
            e.version += 1;
            // its bound text turns with it, as the board does it
            let (id, angle) = (e.id.clone(), e.angle);
            for t in bd.elements.iter_mut().filter(|t| t.container_id() == Some(id.as_str())) { t.angle = angle }
        }
        1 => bd.height = (80 + rng.below(600)) as f32,
        2 => bd.elements.retain(|e| e.is_text() && e.container_id().is_none()),
        _ => {
            let n = bd.elements.len();
            let json = format!(r#"{{"elements":[{{"id":"n{n}","type":"ellipse","x":{},"y":{},"width":30,"height":{},"seed":{n}}}]}}"#, rng.below(300), rng.below(300), 1 + rng.below(90));
            let extra = crate::whiteboard::Board::from_scene(&json, bd.height).unwrap().elements;
            bd.elements.extend(extra);
            // as saving then loading would leave it (indices, versions)
            bd = crate::whiteboard::Board::from_scene(&bd.scene_json(), bd.height).unwrap();
        }
    }
    let changed = c.set_board(id, bd.clone(), false);
    // the open board saving again: joins that step
    if changed && rng.below(3) == 0 {
        bd.height += 10.;
        c.set_board(id, bd, true);
        return format!("set_board({id:?}, {changed}) + join");
    }
    format!("set_board({id:?}, {changed})")
}

/// Block mode takes only block commands (the view ignores text ones).
/// 评论: start one on the selection or the page, reply, solve or reopen, delete one or a reply.
fn comment_step(c: &mut Core, rng: &mut Rng) -> String {
    let ids: Vec<String> = c.doc.comments.iter().map(|t| t.id.clone()).collect();
    match rng.below(8) {
        0 | 1 => match c.add_comment("fuzz", RichText::plain("评论")) {
            Some(id) => format!("add_comment -> {id}"),
            None => "add_comment (nothing to anchor)".into(),
        },
        2 => { c.add_page_comment("fuzz", RichText::plain("全文")); "add_page_comment".into() }
        _ if ids.is_empty() => "comments: none yet".into(),
        3 => { let id = rng.pick(&ids).clone(); c.reply_comment(&id, "fuzz", RichText::plain("回复\n第二行")); format!("reply_comment({id})") }
        4 => {
            let id = rng.pick(&ids).clone();
            let solved = c.doc.comments.iter().any(|t| t.id == id && t.solved.is_some());
            c.solve_comment(&id, (!solved).then_some("fuzz"));
            format!("solve_comment({id}, {})", !solved)
        }
        5 => {
            let id = rng.pick(&ids).clone();
            let kept = c.comment_snapshot(&id);
            c.delete_comment(&id);
            // 撤销 now and then: the thread back where it was
            if rng.below(2) == 0 && let Some(k) = kept { c.restore_comment(k); return format!("delete_comment({id}) + restore_comment") }
            format!("delete_comment({id})")
        }
        6 => {
            let t = rng.pick(&c.doc.comments).clone();
            let r = rng.pick(&t.replies).id.clone();
            let (who, e) = (*rng.pick(&["fuzz", "Claude"]), *rng.pick(&["👍", "🎉"]));
            c.react_comment(&t.id, &r, who, e);
            format!("react_comment({}, {r}, {who}, {e})", t.id)
        }
        _ => {
            let t = rng.pick(&c.doc.comments).clone();
            let r = rng.pick(&t.replies).id.clone();
            c.delete_reply(&t.id, &r);
            format!("delete_reply({}, {r})", t.id)
        }
    }
}

fn block_mode_step(c: &mut Core, rng: &mut Rng) -> String {
    if rng.chance(5) { return comment_step(c, rng) }
    let ids = c.block_sel_ids();
    match rng.below(20) {
        8 => {
            let right = rng.chance(50);
            c.block_sel_horizontal(right);
            format!("block mode: horizontal (right {right})")
        }
        9 => {
            let down = rng.chance(50);
            c.block_sel_to_edge(down);
            format!("block mode: to_edge (down {down})")
        }
        10 => {
            c.enter_from_block_sel();
            "block mode: enter".into()
        }
        11 => {
            // Dragging the selection by a handle.
            let us = c.units();
            let target = rng.pick(&us).id;
            let place = *rng.pick(&[DropPlace::Before, DropPlace::After, DropPlace::FirstChild]);
            let moved = c.move_blocks(&ids, target, place);
            format!("block mode: move_blocks({ids:?}, {target:?}, {place:?}) = {moved}")
        }
        12 => {
            let a = *rng.pick(&[Align::Left, Align::Center, Align::Right]);
            c.set_align(&ids, a);
            format!("block mode: set_align({a:?})")
        }
        13 => {
            let bg = random_color(rng);
            c.set_block_bg(&ids, bg.clone());
            format!("block mode: set_block_bg({bg:?})")
        }
        14 => {
            let (what, f) = random_marks(rng);
            c.apply_marks_to_blocks(&ids, f);
            format!("block mode: apply_marks_to_blocks({what})")
        }
        15 => {
            // Tab / Shift+Tab with blocks selected.
            if rng.chance(50) { c.indent(); "block mode: indent".into() } else { c.outdent(); "block mode: outdent".into() }
        }
        16 => {
            let kind = random_kind(rng);
            let name = format!("block mode: toggle_turn_into({ids:?}, {kind:?})");
            c.toggle_turn_into(&ids, kind);
            name
        }
        17 => {
            // ⌘X then ⌘V somewhere else, as the view's clipboard does with our own copies.
            let Some((_, blocks)) = c.copied() else { return "block mode: copy (nothing)".into() };
            c.delete_selected_blocks();
            random_selection(c, rng);
            let pasted = reparse(blocks);
            if c.block_sel.is_none() && !pasted.is_empty() { c.paste_blocks(pasted); }
            "block mode: cut + paste".into()
        }
        0 | 1 => {
            c.delete_selected_blocks();
            format!("block mode: delete {ids:?}")
        }
        2 => {
            let down = rng.chance(50);
            c.block_sel_move(down, rng.chance(50));
            format!("block mode: move selection (down {down})")
        }
        3 => {
            let kind = random_kind(rng);
            let name = format!("block mode: turn_into({ids:?}, {kind:?})");
            c.turn_into(&ids, kind);
            name
        }
        4 => {
            c.select_all();
            "block mode: select_all".into()
        }
        5 => {
            c.undo();
            "block mode: undo".into()
        }
        _ => {
            // Paste and Enter leave block mode at the end of the selection.
            if let Some(&last) = ids.last() {
                c.clear_block_sel();
                c.caret_to_end_of(last);
            }
            let s = *rng.pick(PASTES);
            c.paste_text(s);
            format!("block mode: paste_text({s:?}) after {ids:?}")
        }
    }
}

fn table_step(c: &mut Core, rng: &mut Rng) -> String {
    // Only tables on screen (not hidden under a folded heading).
    let vis: HashSet<BlockId> = c.block_order(true).into_iter().collect();
    let ts: Vec<BlockId> = tables(&c.doc).into_iter().filter(|t| vis.contains(t)).collect();
    if ts.is_empty() {
        return "table: none".into();
    }
    let table = *rng.pick(&ts);
    let t = c.table(table).unwrap();
    let (nr, nc) = (t.rows.len(), t.ncols());
    let slot = |rng: &mut Rng| (rng.below(nr), rng.below(nc));
    let kind = *rng.pick(&[CellSelKind::Range, CellSelKind::Rows, CellSelKind::Cols]);
    let mut s = CellSel { table, anchor: slot(rng), head: slot(rng), kind };
    // Or one cell, as Shift+↑/↓ past its first / last text block selects it.
    if rng.chance(25) {
        let (r, col) = t.origin(rng.below(nr), rng.below(nc));
        let mut ids = vec![];
        super::table_ops::text_blocks(&t.rows[r][col].blocks, &mut ids);
        let down = rng.chance(50);
        if let Some(one) = (if down { ids.last() } else { ids.first() }).and_then(|id| c.cell_edge_sel(*id, down)) {
            s = one;
        }
    }
    c.select_cells(s);
    let what = match rng.below(18) {
        16 => {
            // an inline equation in a cell, by each of the page's ways: `$…$` typed, inserted, the cell's words turned
            c.caret_in_cell(table, rng.below(nr), rng.below(nc));
            match rng.below(3) {
                0 => {
                    for ch in ["$", "a", "^", "2", "$"] {
                        c.insert_text(ch);
                        c.markdown_inline_shortcut();
                    }
                    "cell_equation_typed"
                }
                1 => {
                    c.insert_equation(rng.pick(&["x^2", "\\frac{1}{2}", ""]));
                    "cell_equation_inserted"
                }
                _ => {
                    let h = c.sel.head;
                    let n = c.text_of(h.block).map_or(0, |t| t.text.len());
                    if n == 0 { c.insert_text("a+b"); }
                    let n = c.text_of(h.block).map_or(0, |t| t.text.len());
                    c.sel = Selection { anchor: Pos::new(h.block, 0), head: Pos::new(h.block, n) };
                    c.selection_to_equation();
                    "cell_equation_turned"
                }
            }
        }
        17 => {
            // A row or column picked up by its grip (it and the lines selected with it) and dropped at a boundary.
            let cols = rng.chance(50);
            let (i, j) = (rng.below(if cols { nc } else { nr }), rng.below(if cols { nc } else { nr }));
            let (anchor, head) = if cols { ((0, i), (0, j)) } else { ((i, 0), (j, 0)) };
            c.select_cells(CellSel { table, anchor, head, kind: if cols { CellSelKind::Cols } else { CellSelKind::Rows } });
            c.table_move_selected(rng.below(if cols { nc } else { nr } + 1));
            "grip_move"
        }
        15 => {
            // 自动换行 for some columns
            let (a, b) = (rng.below(nc), rng.below(nc + 2));
            c.table_set_nowrap(table, a..b, rng.chance(60));
            "set_nowrap"
        }
        8 => {
            let bg = random_color(rng);
            c.table_set_bg(bg);
            "set_bg"
        }
        9 => {
            c.table_set_valign(*rng.pick(&[None, Some("middle"), Some("bottom")]));
            "set_valign"
        }
        10 => {
            c.table_distribute(table);
            "distribute"
        }
        11 => {
            if rng.chance(50) { c.table_toggle_header_row(table) } else { c.table_toggle_header_col(table) }
            "toggle_header"
        }
        12 => {
            // 表注 typed in its field: a typing checkpoint, then the table's caption (empty is none).
            c.checkpoint(EditKind::Typing);
            let cap = *rng.pick(&["", "表注", "材料 $x^2$ & <b>\"引\"</b>", " 前后空格 ", "😀"]);
            if let Some(BlockKind::Table(t)) = c.block_mut(table).map(|b| &mut b.kind) {
                t.caption = (!cap.is_empty()).then(|| cap.to_string());
            }
            "caption"
        }
        13 => {
            c.caret_in_cell(table, rng.below(nr + 1), rng.below(nc + 1));
            "caret_in_cell"
        }
        14 => {
            // ⌘C on cells, ⌘V into the caret's place.
            let Some((_, blocks)) = c.copied() else { return "table: copy (nothing)".into() };
            random_selection(c, rng);
            let pasted = reparse(blocks);
            if !pasted.is_empty() { c.paste_blocks(pasted) }
            "copy+paste"
        }
        0 => {
            c.table_merge();
            "merge"
        }
        1 => {
            c.table_unmerge();
            "unmerge"
        }
        2 => {
            c.table_delete_selected();
            "delete_selected"
        }
        3 => {
            let cols = rng.chance(50);
            c.table_insert(table, cols, rng.below(if cols { nc } else { nr } + 1));
            "insert"
        }
        4 => {
            c.table_move_selected(rng.below(nr.max(nc) + 1));
            "move_selected"
        }
        5 => {
            c.table_align_columns(*rng.pick(&[Align::Left, Align::Center, Align::Right]));
            "align_columns"
        }
        6 => {
            // a column sized in a text column of any width (a table that filled it keeps the rest)
            c.table_set_width(table, rng.below(nc), (rng.below(400) + 20) as f32, rng.below(1200) as f32);
            "set_width"
        }
        _ => {
            c.table_clear_cells();
            "clear_cells"
        }
    };
    format!("table_{what}({s:?})")
}

/// Inline objects: insert one at the caret, or edit the one under it.
fn object_step(c: &mut Core, rng: &mut Rng) -> String {
    let p = c.sel.head;
    match rng.below(6) {
        0 => {
            c.insert_equation(rng.pick(&["x^2", "a<b", ""]));
            "insert_equation".into()
        }
        1 => {
            c.insert_button(&InlineButton::new(*rng.pick(&[ButtonAction::DuplicatePage, ButtonAction::FollowPage])));
            "insert_button".into()
        }
        2 => {
            c.insert_reminder(&InlineReminder { expire: 1_700_000_000_000, notify: 1_700_000_000_000, should_notify: rng.chance(50), whole_day: rng.chance(50) });
            "insert_reminder".into()
        }
        3 => {
            c.insert_doc_link(&InlineDocLink { id: "doc1".into(), title: "文档 & <一>".into() });
            "insert_doc_link".into()
        }
        4 => {
            let at = c.selection_to_equation();
            format!("selection_to_equation -> {at:?}")
        }
        _ => {
            c.set_equation_source(p, rng.pick(&["y", "\\frac{1}{2}", "x^2"]));
            format!("set_equation_source({p:?})")
        }
    }
}

// ------------------------------------------------------------------ invariants

fn check_text(t: &RichText, at: &str) -> Result<(), String> {
    let mut o = 0;
    for (i, r) in t.runs.iter().enumerate() {
        if r.len == 0 {
            return Err(format!("{at}: zero-length run {i} in {t:?}"));
        }
        o += r.len;
        if o > t.text.len() || !t.text.is_char_boundary(o) {
            return Err(format!("{at}: run {i} ends off a char boundary in {t:?}"));
        }
        if r.marks.inline.is_some() && t.text[o - r.len..o].chars().any(|ch| ch != '\u{FFFC}') {
            return Err(format!("{at}: object run {i} holds text in {t:?}"));
        }
        if i > 0 && t.runs[i - 1].marks == r.marks {
            return Err(format!("{at}: runs {} and {i} have the same marks in {t:?}", i - 1));
        }
    }
    if o != t.text.len() {
        return Err(format!("{at}: runs cover {o} of {} bytes in {t:?}", t.text.len()));
    }
    Ok(())
}

fn check_table(t: &Table, at: &str) -> Result<(), String> {
    let (nr, nc) = (t.rows.len(), t.ncols());
    if nr == 0 || nc == 0 {
        return Err(format!("{at}: empty table {nr}×{nc}"));
    }
    let mut count = vec![vec![0; nc]; nr];
    for (r, row) in t.rows.iter().enumerate() {
        if row.len() != nc {
            return Err(format!("{at}: row {r} has {} of {nc} cells", row.len()));
        }
        for (c, cell) in row.iter().enumerate() {
            if cell.is_covered() {
                if cell.rowspan != 0 || !cell.blocks.is_empty() {
                    return Err(format!("{at}: covered slot ({r},{c}) has content or a span"));
                }
                continue;
            }
            let (rs, cs) = (cell.rowspan as usize, cell.colspan as usize);
            if rs == 0 || r + rs > nr || c + cs > nc {
                return Err(format!("{at}: cell ({r},{c}) spans {rs}×{cs} outside {nr}×{nc}"));
            }
            if cell.blocks.is_empty() {
                return Err(format!("{at}: cell ({r},{c}) has no blocks"));
            }
            for row in count.iter_mut().skip(r).take(rs) {
                for n in row.iter_mut().skip(c).take(cs) {
                    *n += 1;
                }
            }
        }
    }
    for (r, row) in count.iter().enumerate() {
        for (c, n) in row.iter().enumerate() {
            if *n != 1 {
                return Err(format!("{at}: slot ({r},{c}) covered by {n} cells"));
            }
        }
    }
    Ok(())
}

pub(crate) fn check_blocks(blocks: &[Block], parent: Option<&BlockKind>, ids: &mut HashSet<BlockId>) -> Result<(), String> {
    for b in blocks {
        let at = format!("block {:?} ({:?})", b.id, std::mem::discriminant(&b.kind));
        if !ids.insert(b.id) {
            return Err(format!("{at}: duplicate id"));
        }
        check_text(&b.text, &at)?;
        let in_grid = matches!(parent, Some(BlockKind::Grid));
        if matches!(b.kind, BlockKind::Column { .. }) != in_grid {
            return Err(format!("{at}: column outside a grid, or a grid holding a non-column"));
        }
        if matches!(b.kind, BlockKind::Grid | BlockKind::Column { .. }) && b.children.is_empty() {
            return Err(format!("{at}: empty grid or column"));
        }
        if matches!(b.kind, BlockKind::Grid) {
            let sum: f32 = b.children.iter().map(|c| if let BlockKind::Column { ratio } = c.kind { ratio } else { 0. }).sum();
            if (sum - 1.).abs() > 0.01 {
                return Err(format!("{at}: column ratios sum to {sum}"));
            }
        }
        if matches!(b.kind, BlockKind::Code { .. }) && b.text.runs.iter().any(|r| r.marks != Marks::default()) {
            return Err(format!("{at}: marks or inline objects in code"));
        }
        if !b.children.is_empty() && !b.kind.nests() && !b.kind.is_container() {
            return Err(format!("{at}: children under a block that can't hold (or save) them"));
        }
        if let BlockKind::Table(t) = &b.kind {
            check_table(t, &at)?;
            for (_, _, cell) in t.cells() {
                check_blocks(&cell.blocks, None, ids)?;
            }
        }
        check_blocks(&b.children, Some(&b.kind), ids)?;
    }
    Ok(())
}

pub(super) fn check(c: &Core) -> Result<(), String> {
    if c.doc.blocks.is_empty() {
        return Err("document has no blocks".into());
    }
    check_text(&c.doc.title, "title")?;
    check_blocks(&c.doc.blocks, None, &mut HashSet::new())?;
    check_comments(&c.doc)?;
    let us = c.units();
    if let Some(bs) = c.block_sel {
        // Block mode: the text selection is not shown; its ends are.
        for id in [bs.anchor, bs.head] {
            if c.block(id).is_none() || c.is_hidden(id) {
                return Err(format!("block selection end {id:?} is gone or hidden"));
            }
        }
        return Ok(());
    }
    let (a, h) = (c.sel.anchor, c.sel.head);
    for p in [a, h] {
        let Some(u) = us.iter().find(|u| u.id == p.block) else {
            return Err(format!("selection end {p:?} is not a unit (selection {:?})", c.sel));
        };
        match c.text_of(p.block) {
            Some(t) if p.offset > t.len() || !t.text.is_char_boundary(p.offset) => {
                return Err(format!("selection end {p:?} is off the text {:?}", t.text));
            }
            None if u.text => return Err(format!("text unit {p:?} has no text")),
            _ => {}
        }
    }
    let vis: HashSet<BlockId> = c.block_order(true).into_iter().collect();
    let mut hidden_mismatch = None;
    c.doc.for_each_block(|b| {
        if !matches!(b.kind, BlockKind::Column { .. }) && c.is_hidden(b.id) == vis.contains(&b.id) {
            hidden_mismatch.get_or_insert(b.id);
        }
    });
    if let Some(id) = hidden_mismatch {
        return Err(format!("is_hidden({id:?}) disagrees with block_order"));
    }
    let scope = |id| us.iter().find(|u| u.id == id).map(|u| u.scope);
    if c.cell_sel.is_none() && scope(a.block) != scope(h.block) {
        return Err(format!("selection {a:?}..{h:?} crosses a table boundary"));
    }
    Ok(())
}

/// 评论: every anchor names a thread of the page, thread ids are unique, and
/// marks are only on text that takes them (not code), no anchor on a block kept verbatim.
fn check_comments(doc: &crate::model::Document) -> Result<(), String> {
    let known: HashSet<&str> = doc.comments.iter().map(|t| t.id.as_str()).collect();
    if known.len() != doc.comments.len() { return Err("two threads share an id".into()) }
    if let Some(t) = doc.comments.iter().find(|t| t.replies.is_empty()) { return Err(format!("thread {} has no replies", t.id)) }
    for r in doc.comments.iter().flat_map(|t| &t.replies) {
        if r.reactions.iter().enumerate().any(|(i, x)| r.reactions[..i].contains(x)) { return Err(format!("reply {} has a reaction twice", r.id)) }
    }
    if let Some(id) = crate::comments::anchored(doc).into_iter().find(|id| !known.contains(id.as_str())) { return Err(format!("anchor {id} has no thread")) }
    let mut bad = None;
    doc.for_each_block(|b| {
        if !b.comments.is_empty() && matches!(b.kind, BlockKind::Raw { .. }) { bad.get_or_insert(b.id); }
        if !crate::comments::marks_text(&b.kind) && b.text.runs.iter().any(|r| !r.marks.comments.is_empty()) { bad.get_or_insert(b.id); }
    });
    if let Some(id) = bad { return Err(format!("block {id:?} holds an anchor its kind can't")) }
    Ok(())
}

fn round_trip(c: &Core) -> Result<(), String> {
    // Known loss: in a table cell, spaces between a block's text and its nested blocks read back as the
    // indentation older versions wrote there (docs/FORMAT.md).
    fn trim_before_nested(blocks: &mut [Block], in_cell: bool) {
        for b in blocks {
            let keep = b.text.text.trim_end_matches([' ', '\t']).len();
            if in_cell && !b.children.is_empty() && keep < b.text.len() {
                b.text.replace(keep..b.text.len(), &RichText::default());
            }
            trim_before_nested(&mut b.children, in_cell);
            if let BlockKind::Table(t) = &mut b.kind {
                t.rows.iter_mut().flatten().for_each(|cell| trim_before_nested(&mut cell.blocks, true));
            }
        }
    }
    let mut doc = c.doc.clone();
    trim_before_nested(&mut doc.blocks, false);
    let x = serialize(&doc);
    let back = parse(&x).map_err(|e| format!("saved document no longer parses: {e}\n{x}"))?;
    let y = serialize(&back);
    if x != y {
        return Err(format!("save → load → save differs:\n--- first\n{x}\n--- second\n{y}"));
    }
    // A board reads back as the same scene, not just the same text.
    let boards = |d: &Document| { let mut v = vec![]; d.for_each_block(|b| if let BlockKind::Board(bd) = &b.kind { v.push(bd.clone()) }); v };
    if boards(&doc) != boards(&back) {
        return Err(format!("a board's scene changed on save → load:\n{x}"));
    }
    Ok(())
}

/// The saved form with folds cleared: folding is outside the edit history.
fn unfolded(doc: &Document) -> String {
    fn walk(blocks: &mut [Block]) {
        for b in blocks {
            b.folded = false;
            walk(&mut b.children);
            if let BlockKind::Table(t) = &mut b.kind {
                t.rows.iter_mut().flatten().for_each(|cell| walk(&mut cell.blocks));
            }
        }
    }
    let mut doc = doc.clone();
    walk(&mut doc.blocks);
    serialize(&doc)
}

/// `unfolded` with the 评论 the history doesn't hold set aside: threads, and the
/// anchors of every thread but the seed's that are still there (`live`).
fn uncommented(doc: &Document, live: &HashSet<String>) -> String {
    let mut doc = doc.clone();
    crate::comments::strip(&mut doc, |id| !live.contains(id));
    doc.comments.clear();
    unfolded(&doc)
}

/// The first differing line of two documents, with a little context.
fn diff(a: &str, b: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    let i = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let near = |v: &[&str]| v[i.saturating_sub(2)..(i + 3).min(v.len())].join("\n");
    format!("from line {}:\n--- expected\n{}\n--- actual\n{}", i + 1, near(&a), near(&b))
}

fn run(seed: u64, steps: usize) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut c = Core::new(seed_doc(seed));
    assert!(!seed.is_multiple_of(3) || c.doc.blocks.iter().any(|b| matches!(&b.kind, BlockKind::Board(bd) if bd.elements.len() == 2)), "the seed's board reads");
    let mut vim = super::vim::VimState::default();
    let mut base = Core::new(c.doc.clone());

    let mut log: Vec<String> = vec![];
    let fail = |log: &[String], c: &Core, e: String| -> ! {
        let tail = log.iter().rev().take(12).rev().cloned().collect::<Vec<_>>().join("\n  ");
        panic!("seed {seed}, step {}: {e}\nlast steps:\n  {tail}\ndocument:\n{}", log.len(), serialize(&c.doc));
    };
    for i in 0..steps {
        let (before, generation) = (c.doc.clone(), c.generation);
        log.push(step(&mut c, &mut rng, &mut vim, &mut base));
        // The editor caches per-frame work against `generation`.
        if c.generation == generation && c.doc != before {
            fail(&log, &c, "the document changed without bumping `generation`".into());
        }
        // Editor::changed, after every command.
        c.reveal_caret();
        if std::env::var("FDL_FUZZ_TRACE").is_ok() {
            eprintln!("step {i}: {}\n  after: sel {:?}\n{}", log[i], c.sel, serialize(&c.doc));
        }
        if let Err(e) = check(&c) {
            fail(&log, &c, e);
        }
        if i % 25 == 0
            && let Err(e) = round_trip(&c)
        {
            fail(&log, &c, e);
        }
    }
    if let Err(e) = round_trip(&c) {
        fail(&log, &c, e);
    }
    // Every change is undoable (steps < UNDO_STEPS), and redo replays it.
    while c.redo() {}
    let end = unfolded(&c.doc);
    let mut undone = 0;
    while c.undo() { undone += 1 }
    let live: HashSet<String> = base.doc.comments.iter().filter(|t| c.doc.comments.iter().any(|x| x.id == t.id)).map(|t| t.id.clone()).collect();
    let start = uncommented(&base.doc, &live);
    // A full history (UNDO_STEPS, 500) has forgotten the first steps.
    if undone < 500 && uncommented(&c.doc, &live) != start {
        fail(&log, &c, format!("undoing everything does not restore the seed document, {}", diff(&start, &uncommented(&c.doc, &live))));
    }
    while c.redo() {}
    if unfolded(&c.doc) != end {
        fail(&log, &c, format!("redoing everything does not restore the final document, {}", diff(&end, &unfolded(&c.doc))));
    }
}

/// Seeds spread over every core: each failure's message, by seed, in seed order. A run of
/// one seed panics as it is (for `FDL_FUZZ_TRACE`).
pub(crate) fn run_seeds(seeds: std::ops::Range<u64>, run: impl Fn(u64) + Sync) -> Vec<(u64, String)> {
    if seeds.end - seeds.start <= 1 {
        seeds.for_each(&run);
        return vec![];
    }
    let next = std::sync::atomic::AtomicU64::new(seeds.start);
    let fails = std::sync::Mutex::new(vec![]);
    // Quiet only on the seed threads: other tests running alongside keep their panic messages.
    thread_local! { static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) } }
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| { let prev = std::panic::take_hook(); std::panic::set_hook(Box::new(move |i| if !QUIET.with(|q| q.get()) { prev(i) })) });
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            s.spawn(|| loop {
                QUIET.with(|q| q.set(true));
                let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if seed >= seeds.end { break }
                if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(seed))) {
                    let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                    fails.lock().unwrap().push((seed, msg));
                }
            });
        }
    });
    let mut fails = fails.into_inner().unwrap();
    fails.sort_by_key(|f| f.0);
    fails
}

/// Failures grouped by what went wrong (the message's first line without its seed, step and ids),
/// each kind with its seeds and the first one's whole message.
pub(crate) fn report(fails: &[(u64, String)]) -> String {
    let kind = |m: &str| {
        let first = m.lines().next().unwrap_or("");
        let first = first.split_once(": ").filter(|(h, _)| h.starts_with("seed ")).map_or(first, |(_, r)| r);
        // and the command that broke it (the last of the steps listed), by name
        let last = m.split("last steps:\n").nth(1).and_then(|r| r.lines().take_while(|l| l.starts_with("  ")).last()).unwrap_or("");
        let last = last.trim().split(['(', ':', '=']).next().unwrap_or("");
        let first = format!("{} ← {last}", first.chars().take(70).collect::<String>());
        let mut out = String::new();
        let mut digits = false;
        for ch in first.chars() {
            if ch.is_ascii_digit() { if !digits { out.push('#') } digits = true } else { digits = false; out.push(ch) }
        }
        out
    };
    let mut kinds: Vec<(String, Vec<u64>, &str)> = vec![];
    for (seed, m) in fails {
        let k = kind(m);
        match kinds.iter_mut().find(|x| x.0 == k) { Some(x) => x.1.push(*seed), None => kinds.push((k, vec![*seed], m)) }
    }
    let mut out = format!("{} failing seeds, {} kinds\n", fails.len(), kinds.len());
    for (k, seeds, m) in &kinds {
        out.push_str(&format!("\n=== {} × {k}\nseeds {:?}\n{}\n", seeds.len(), &seeds[..seeds.len().min(20)], m.chars().take(6000).collect::<String>()));
    }
    out
}

/// `FDL_FUZZ_SEEDS=n` runs seeds 0..n (`FDL_FUZZ_FROM=k`: k..k+n) on every core,
/// `FDL_FUZZ_STEPS=m` steps each; `FDL_FUZZ_SEED=k` replays one seed.
pub(crate) fn seeds_from_env(default: u64) -> std::ops::Range<u64> {
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    match env("FDL_FUZZ_SEED") {
        Some(k) => k..k + 1,
        None => { let from = env("FDL_FUZZ_FROM").unwrap_or(0); from..from + env("FDL_FUZZ_SEEDS").unwrap_or(default) }
    }
}

/// Vim alone: random key sequences from the seed document never panic, keep the model valid after
/// every key, and undo back to the seed (and redo to the end) step by step.
fn run_vim(seed: u64, keys: usize) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut c = Core::new(parse(SEED_DOC).unwrap());
    let start = unfolded(&c.doc);
    let mut vim = super::vim::VimState::default();
    vim.enter_normal(&mut c);
    let mut log = String::new();
    for i in 0..keys {
        if rng.chance(3) {
            // A click somewhere, as the editor's pointer gives Vim.
            random_selection(&mut c, &mut rng);
            c.sel = Selection::caret(c.sel.head);
            vim.enter_normal(&mut c);
            log.push_str("‹click›");
        }
        let (before, generation) = (c.doc.clone(), c.generation);
        vim_key(&mut c, &mut vim, &mut rng, &mut log);
        if std::env::var("FDL_FUZZ_TRACE").is_ok() {
            eprintln!("key {i}: …{} mode {:?} sel {:?} {:?}", log.chars().rev().take(6).collect::<String>().chars().rev().collect::<String>(), vim.mode, c.sel, c.text_of(c.sel.head.block).map(|t| &t.text));
        }
        c.reveal_caret();
        let fail = |c: &Core, e: String| -> ! {
            let tail: String = log.chars().rev().take(80).collect::<Vec<_>>().into_iter().rev().collect();
            panic!("vim seed {seed}, key {i}: {e}\nlast keys: {tail}\ndocument:\n{}", serialize(&c.doc));
        };
        if c.generation == generation && c.doc != before {
            fail(&c, "the document changed without bumping `generation`".into());
        }
        if let Err(e) = check(&c) {
            fail(&c, e);
        }
        if vim.mode == super::vim::VimMode::Normal && c.text_of(c.sel.head.block).is_some_and(|t| {
            let (ls, le) = super::vim::line_bounds(&t.text, c.sel.head.offset);
            le > ls && c.sel.head.offset >= le
        }) {
            fail(&c, format!("Normal caret {:?} past its line's last character in {:?}", c.sel.head, c.text_of(c.sel.head.block).map(|t| &t.text)));
        }
    }
    vim.handle_key(&mut c, super::vim::VimKey::named("escape"));
    if let Err(e) = round_trip(&c) {
        panic!("vim seed {seed}: {e}");
    }
    while c.redo() {}
    let end = unfolded(&c.doc);
    while c.undo() {}
    assert!(unfolded(&c.doc) == start, "vim seed {seed}: undoing everything does not restore the seed document, {}\nkeys: {log}", diff(&start, &unfolded(&c.doc)));
    while c.redo() {}
    assert!(unfolded(&c.doc) == end, "vim seed {seed}: redoing everything does not restore the final document, {}\nkeys: {log}", diff(&end, &unfolded(&c.doc)));
}

#[test]
fn random_edits_vim_keys() {
    // FDL_FUZZ_SEEDS=n runs seeds 0..n (FDL_FUZZ_SEED=k one), FDL_FUZZ_STEPS=m keys each.
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let seeds = match env("FDL_FUZZ_SEED") { Some(k) => k..k + 1, None => 0..env("FDL_FUZZ_SEEDS").unwrap_or(40) };
    let keys = env("FDL_FUZZ_STEPS").unwrap_or(300) as usize;
    for seed in seeds {
        run_vim(seed, keys);
    }
}

#[test]
fn random_edits_keep_the_model_valid() {
    // FDL_FUZZ_STEPS=m steps each (under UNDO_STEPS for the undo check); with FDL_FUZZ_SEED and
    // FDL_FUZZ_TRACE set, step by step.
    let steps = std::env::var("FDL_FUZZ_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
    let fails = run_seeds(seeds_from_env(40), |seed| run(seed, steps));
    assert!(fails.is_empty(), "{}", report(&fails));
}
