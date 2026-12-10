//! Format properties over random input, seeded like the edit fuzzer (`FDL_FUZZ_SEEDS`,
//! `FDL_FUZZ_FROM`, `FDL_FUZZ_SEED`): a random document written as DocxXML reads back the
//! same; one written as Markdown, read and written again, gives the same text; a random
//! Markdown file (Obsidian's syntax too) read and saved untouched keeps every byte, and saved
//! with some blocks edited still reads as what was edited.

use crate::docxml::{parse, serialize, to_inline};
use crate::editor::fuzz_tests::{check_blocks, report, run_seeds, seeds_from_env, Rng};
use crate::markdown::{export, front_matter, parse_file, write_file, write_file_with, Options};
use crate::model::*;

// ------------------------------------------------------------------ random documents

/// Pieces text is made of: scripts, emoji sequences, what XML and Markdown escape, spaces.
const PIECES: &[&str] = &["a", "Zed", "中文", "汉字", "かな", "😀", "👍🏽", "👨‍👩‍👧", "é", "e\u{301}", " ", "  ", "\t", "<", ">", "&", "\"", "'", "*", "_", "`",
    "~", "$", "\\", "[", "]", "#", "|", "!", "(", ")", "-", "+", "=", "^", "%", "1.", "\u{a0}", "\u{200b}", "http://a.b/c?d=1&e=2", "x^2"];
const LINKS: &[&str] = &["https://a.com/?x=1&y=2", "../工作/周报.xml", "mailto:a@b.c", "#标题", "file:///tmp/a b.pdf"];
const COLORS: &[&str] = &["red", "light-blue", "medium-gray", "deep-red", "light-yellow"];
/// Display names, as the model keeps them.
const LANGS: &[&str] = &["Plain Text", "Rust", "Python", "Mermaid", "C++", "Bash", "JSON"];

fn color(rng: &mut Rng) -> ColorName {
    ColorName(rng.pick(COLORS).to_string())
}

/// 1 to `most` pieces.
fn words(rng: &mut Rng, most: usize) -> String {
    let n = 1 + rng.below(most);
    (0..n).map(|_| *rng.pick(PIECES)).collect()
}

// (attachments are written by paths relative to the file: an absolute path in a Markdown link is
// not read as one)
fn inline_object(rng: &mut Rng) -> Inline {
    to_inline(match rng.below(6) {
        0 => InlineKind::Equation(rng.pick(&["E=mc^2", "a<b & c", "\\frac{1}{2}", ""]).to_string()),
        1 => InlineKind::Button(InlineButton { text: words(rng, 2), action: *rng.pick(&[ButtonAction::OpenLink, ButtonAction::DuplicatePage, ButtonAction::FollowPage]),
            src: "https://x.cn/?a=1&b".into(), color: "light-blue".into() }),
        2 => InlineKind::Reminder(InlineReminder { expire: 1_761_200_000_000, notify: 1_761_199_700_000, should_notify: rng.chance(50), whole_day: rng.chance(50) }),
        3 => InlineKind::DocLink(InlineDocLink { id: "doc-1".into(), title: words(rng, 2) }),
        4 => InlineKind::File(FileBlock { src_kind: "path".into(), src: "附件/b c&d.pdf".into(), name: "b c&d.pdf".into(), view: FileView::Card }),
        _ => InlineKind::Footnote(rng.pick(&["1", "note", "注"]).to_string()),
    })
}

/// Rich text with random marks and inline objects (`code`: plain, as a code block holds).
fn rich(rng: &mut Rng, code: bool) -> RichText {
    let mut t = RichText::default();
    for _ in 0..rng.below(5) {
        if code {
            let s = words(rng, 4);
            t.push(if rng.chance(20) { "\n" } else { &s }, Marks::default());
            continue;
        }
        let mut m = Marks::default();
        if rng.chance(10) {
            m.inline = Some(inline_object(rng));
            m.bold = rng.chance(20);
            t.push("\u{FFFC}", m);
            continue;
        }
        (m.bold, m.italic, m.underline, m.strike, m.code) = (rng.chance(20), rng.chance(20), rng.chance(10), rng.chance(10), rng.chance(10));
        if rng.chance(10) { m.link = Some(rng.pick(LINKS).to_string()) }
        if rng.chance(10) { m.text_color = Some(color(rng)) }
        if rng.chance(10) { m.bg_color = Some(color(rng)) }
        let s = if rng.chance(8) { "\n".to_string() } else { words(rng, 4) };
        t.push(&s, m);
    }
    t
}

trait Dated { fn dated(self, on: bool) -> Self; }

/// A countdown to a date has its time too (the dialog sets both).
impl Dated for Countdown {
    fn dated(mut self, on: bool) -> Self {
        if on { (self.date, self.time) = ("2026-12-03".into(), "09:30".into()) }
        self
    }
}

fn text_kind(rng: &mut Rng) -> BlockKind {
    match rng.below(6) {
        0 => BlockKind::Heading { level: 1 + rng.below(9) as u8, seq_auto: rng.chance(20) },
        1 => BlockKind::Bullet,
        2 => BlockKind::Ordered { seq: rng.chance(30).then(|| 1 + rng.below(20) as u32) },
        3 => BlockKind::Todo { done: rng.chance(50) },
        _ => BlockKind::Text,
    }
}

struct Gen<'a> {
    rng: &'a mut Rng,
    /// Inside a table cell, where blocks are written on one line.
    in_cell: bool,
}

impl Gen<'_> {
    fn blocks(&mut self, n: usize, depth: usize) -> Vec<Block> {
        (0..n).map(|_| self.block(depth)).collect()
    }

    fn block(&mut self, depth: usize) -> Block {
        let deep = depth >= 3;
        let rng = &mut *self.rng;
        let mut b = match rng.below(if deep { 8 } else { 20 }) {
            0..=4 => {
                let k = text_kind(rng);
                Block::new(k, rich(rng, false))
            }
            5 => Block::new(BlockKind::Code { lang: rng.pick(LANGS).to_string(), caption: rng.chance(20).then(|| words(rng, 2)), wrap: rng.chance(30), show_code: rng.chance(20), raw: rng.chance(10) }, rich(rng, true)),
            6 => Block::new(BlockKind::Divider, RichText::default()),
            7 => Block::new(BlockKind::Image { src_kind: rng.pick(&["src", "href", "path"]).to_string(), src: rng.pick(&["https://x/y.png?a=1&b=2", "/lib/.assets/a b.png", "pics/中 文.jpg"]).to_string(),
                width: rng.chance(50).then(|| (10 + rng.below(800)) as f32), height: rng.chance(30).then(|| (10 + rng.below(600)) as f32),
                caption: rng.chance(30).then(|| words(rng, 3)), crop: rng.chance(20).then_some([0.1, 0.2, 0.9, 0.75]) }, RichText::default()),
            8 => Block::new(BlockKind::Quote, RichText::default()).with_children({ let n = 1 + self.rng.below(3); self.blocks(n, depth + 1) }),
            9 => {
                let k = BlockKind::Callout { emoji: rng.pick(&["💡", "⚠️", "📌"]).to_string(), bg: rng.chance(70).then(|| color(rng)), border: rng.chance(50).then(|| color(rng)),
                    text_color: rng.chance(20).then(|| color(rng)), md: rng.chance(20).then(|| rng.pick(&["tip", "note+", "warning-"]).to_string()) };
                Block::new(k, RichText::default()).with_children({ let n = 1 + self.rng.below(3); self.blocks(n, depth + 1) })
            }
            10 => {
                let n = 2 + rng.below(3);
                let cols = (0..n).map(|_| { let k = 1 + self.rng.below(2); Block::new(BlockKind::Column { ratio: (1000. / n as f32).round() / 1000. }, RichText::default()).with_children(self.blocks(k, depth + 1)) }).collect();
                Block::new(BlockKind::Grid, RichText::default()).with_children(cols)
            }
            11 => Block::new(BlockKind::Table(self.table(depth)), RichText::default()),
            12 => Block::new(BlockKind::SubPageList, RichText::default()),
            13 => Block::new(BlockKind::Countdown(Countdown { duration: (rng.below(10_000) + 1) as f64, start: rng.below(2) as u64 * 1_700_000_000_000, notify: rng.chance(50),
                color: crate::model::COUNTDOWN_COLORS[rng.below(7)].into(), by_date: rng.chance(50), dhms: [1, 2, 3, 4], date: String::new(), time: String::new() }.dated(rng.chance(50))), RichText::default()),
            14 => Block::new(BlockKind::File(FileBlock { src_kind: rng.pick(&["path", "token"]).to_string(), src: "附件/报告 & 1.docx".into(), name: "报告 & 1.docx".into(),
                view: *rng.pick(&[FileView::Card, FileView::Preview]) }), RichText::default()),
            15 => {
                let json = r#"{"elements":[{"id":"r1","type":"rectangle","x":0,"y":0,"width":100,"height":50,"seed":1},{"id":"t1","type":"text","x":10,"y":10,"width":40,"height":25,"seed":2,"text":"画 & <x>","originalText":"画 & <x>","fontSize":20,"fontFamily":5}]}"#;
                let bd = if rng.chance(50) { Default::default() } else { crate::whiteboard::Board::from_scene(json, (100 + rng.below(400)) as f32).unwrap() };
                Block::new(BlockKind::Board(std::sync::Arc::new(bd)), RichText::default())
            }
            16 => {
                let mut t = crate::table::TableRef::new(*rng.pick(&[".assets/3f2a.sqlite", "数据/表 & 1.sqlite"]));
                (t.table, t.view, t.height, t.width) = (rng.chance(50).then(|| "任务".into()), rng.chance(50).then(|| "看板 & <1>".into()), (100 + rng.below(600)) as f32, rng.chance(30).then_some(960.));
                Block::new(BlockKind::DataTable(t), RichText::default())
            }
            17 => parse(rng.pick(&["<title></title><okr id=\"1\"><p>未知 &amp; x</p></okr>", "<title></title><sheet token=\"shtabc\"/>", "<title></title><bookmark href=\"https://e.com/?a&amp;b\" title=\"书签\"/>"])).unwrap().blocks.remove(0),
            _ => {
                let k = text_kind(rng);
                Block::new(k, rich(rng, false))
            }
        };
        let rng = &mut *self.rng;
        // (a code block has no alignment)
        if b.kind.has_text() && !matches!(b.kind, BlockKind::Code { .. }) || matches!(b.kind, BlockKind::Image { .. } | BlockKind::File(_)) {
            b.align = *rng.pick(&[Align::Left, Align::Left, Align::Center, Align::Right]);
        }
        if b.kind.takes_bg() && rng.chance(15) {
            b.bg = Some(color(rng));
        }
        if b.kind.nests() && !deep && rng.chance(30) {
            let n = 1 + rng.below(3);
            b.children = self.blocks(n, depth + 1);
            // In a cell, spaces before nested blocks are read as indentation (known, kept so for
            // older files): text that has children doesn't end in them there.
            if self.in_cell {
                let end = b.text.text.trim_end_matches([' ', '\t']).len();
                b.text = b.text.slice(0..end);
            }
        }
        let rng = &mut *self.rng;
        let folds = matches!(b.kind, BlockKind::Heading { .. } | BlockKind::Code { .. }) || b.kind.nests() && !b.children.is_empty() || b.kind.is_list();
        b.folded = folds && rng.chance(15);
        b
    }

    fn table(&mut self, depth: usize) -> Table {
        let rng = &mut *self.rng;
        let (nr, nc) = (1 + rng.below(3), 1 + rng.below(3));
        let mut rows: Vec<Vec<TableCell>> = (0..nr).map(|_| (0..nc).map(|_| TableCell::empty()).collect()).collect();
        // one merged rectangle, now and then
        if rng.chance(30) {
            let (r, c) = (rng.below(nr), rng.below(nc));
            let (rs, cs) = (1 + rng.below(nr - r), 1 + rng.below(nc - c));
            for (i, row) in rows.iter_mut().enumerate().skip(r).take(rs) {
                for (j, cell) in row.iter_mut().enumerate().skip(c).take(cs) {
                    if (i, j) != (r, c) { *cell = TableCell::covered() }
                }
            }
            (rows[r][c].rowspan, rows[r][c].colspan) = (rs as u32, cs as u32);
        }
        for row in rows.iter_mut() {
            for cell in row.iter_mut().filter(|c| !c.is_covered()) {
                let n = 1 + self.rng.below(2);
                let outer = std::mem::replace(&mut self.in_cell, true);
                cell.blocks = self.blocks(n, depth + 2);
                self.in_cell = outer;
                if self.rng.chance(15) { cell.bg = Some(color(self.rng)) }
                if self.rng.chance(15) { cell.valign = Some(self.rng.pick(&["middle", "bottom"]).to_string()) }
            }
        }
        let rng = &mut *self.rng;
        let header_rows = rng.below(nr.min(2) + 1);
        // (a table of header rows alone has nowhere to say it has a header column)
        let mut t = Table { col_widths: (0..nc).map(|_| (40 + rng.below(200)) as f32).collect(), header_rows, header_col: header_rows < nr && rng.chance(30),
            caption: rng.chance(30).then(|| words(rng, 3)), rows, nowrap: (0..nc).map(|_| rng.chance(20)).collect() };
        t.repair();
        // (nor one whose body rows all start under a header cell merged down)
        if t.rows[t.header_rows.min(nr)..].iter().all(|r| r[0].is_covered()) { t.header_col = false }
        t
    }
}

/// A random document that keeps the model's invariants (the edit fuzzer's checks).
fn random_doc(rng: &mut Rng) -> Document {
    let title = rich(rng, false);
    let mut title = RichText::plain(title.plain_text().replace(['\n', '\u{FFFC}'], ""));
    if rng.chance(20) { title = RichText::default() }
    let n = 1 + rng.below(8);
    let blocks = Gen { rng, in_cell: false }.blocks(n, 0);
    let doc = Document { title, icon: rng.chance(10).then(|| "📘".into()), cover: None, blocks, props: None, comments: vec![] };
    if let Err(e) = check_blocks(&doc.blocks, None, &mut Default::default()) {
        panic!("generated an invalid document: {e}\n{}", serialize(&doc));
    }
    doc
}

fn each_block_mut(blocks: &mut [Block], f: &mut dyn FnMut(&mut Block)) {
    for b in blocks {
        f(b);
        each_block_mut(&mut b.children, f);
        if let BlockKind::Table(t) = &mut b.kind { t.rows.iter_mut().flatten().for_each(|c| each_block_mut(&mut c.blocks, f)) }
    }
}

/// The document with every id 0, to compare two readings.
fn no_ids(doc: &Document) -> Document {
    fn walk(blocks: &mut [Block]) {
        for b in blocks {
            b.id = BlockId(0);
            walk(&mut b.children);
            if let BlockKind::Table(t) = &mut b.kind {
                t.rows.iter_mut().flatten().for_each(|c| walk(&mut c.blocks));
            }
        }
    }
    let mut d = doc.clone();
    walk(&mut d.blocks);
    d
}

/// The first line where two texts differ, with a few around it.
fn first_difference(a: &str, b: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.split('\n').collect(), b.split('\n').collect());
    let i = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let near = |v: &[&str]| v[i.saturating_sub(12)..(i + 3).min(v.len())].iter().map(|l| format!("{l:?}")).collect::<Vec<_>>().join("\n");
    format!("line {}:\n--- expected\n{}\n--- actual\n{}", i + 1, near(&a), near(&b))
}

// ------------------------------------------------------------------ shrinking

/// Every block list in the document, by path (top level, children, table cells).
fn lists(blocks: &[Block], at: Vec<usize>, out: &mut Vec<Vec<usize>>) {
    out.push(at.clone());
    for (i, b) in blocks.iter().enumerate() {
        let mut p = at.clone();
        p.extend([i, usize::MAX]);
        lists(&b.children, p, out);
        if let BlockKind::Table(t) = &b.kind {
            for (k, c) in t.rows.iter().flatten().enumerate() {
                let mut p = at.clone();
                p.extend([i, k]);
                lists(&c.blocks, p, out);
            }
        }
    }
}

fn list_mut<'a>(blocks: &'a mut Vec<Block>, at: &[usize]) -> &'a mut Vec<Block> {
    match at {
        [] => blocks,
        [i, k, rest @ ..] => {
            let b = &mut blocks[*i];
            if *k == usize::MAX { return list_mut(&mut b.children, rest) }
            let BlockKind::Table(t) = &mut b.kind else { unreachable!() };
            list_mut(&mut t.rows.iter_mut().flatten().nth(*k).unwrap().blocks, rest)
        }
        _ => unreachable!(),
    }
}

/// The smallest document (greedy: fewer blocks, then shorter, plainer text) that still `fails`.
fn shrink(mut doc: Document, fails: impl Fn(&Document) -> bool) -> Document {
    let valid = |d: &Document| check_blocks(&d.blocks, None, &mut Default::default()).is_ok();
    let ok = |d: &Document| valid(d) && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fails(d))).unwrap_or(true);
    loop {
        let mut cands: Vec<Document> = vec![];
        let mut paths = vec![];
        lists(&doc.blocks, vec![], &mut paths);
        for p in &paths {
            let n = list_mut(&mut doc.clone().blocks, p).len();
            for i in 0..n {
                // drop the block; put its children in its place; drop its children
                let mut d = doc.clone();
                list_mut(&mut d.blocks, p).remove(i);
                cands.push(d);
                let mut d = doc.clone();
                let kids = std::mem::take(&mut list_mut(&mut d.blocks, p)[i].children);
                // (a grid: what its columns hold)
                let kids = if list_mut(&mut d.blocks, p)[i].kind == BlockKind::Grid { kids.into_iter().flat_map(|c| c.children).collect() } else { kids };
                if !kids.is_empty() {
                    cands.push(d.clone());
                    list_mut(&mut d.blocks, p).splice(i..i + 1, kids);
                    cands.push(d);
                }
                // its text: halves, fewer runs, no marks, one char less at either end
                let t = list_mut(&mut doc.clone().blocks, p)[i].text.clone();
                let len = t.len();
                let mut cut = |r: std::ops::Range<usize>| {
                    if t.text.is_char_boundary(r.start) && t.text.is_char_boundary(r.end) && r.len() < len {
                        let mut d = doc.clone();
                        list_mut(&mut d.blocks, p)[i].text = t.slice(r);
                        cands.push(d);
                    }
                };
                cut(0..len / 2);
                cut(len / 2..len);
                let mut off = 0;
                for run in &t.runs { cut(off..off + run.len); off += run.len }
                if let Some(c) = t.text.chars().next() { cut(c.len_utf8()..len) }
                if let Some(c) = t.text.chars().last() { cut(0..len - c.len_utf8()) }
                if t.runs.iter().any(|r| r.marks != Marks::default() && r.marks.inline.is_none()) {
                    let mut d = doc.clone();
                    let b = &mut list_mut(&mut d.blocks, p)[i];
                    b.text.update_marks(0..len, |m| if m.inline.is_none() { *m = Marks::default() });
                    cands.push(d);
                }
                let mut d = doc.clone();
                let b = &mut list_mut(&mut d.blocks, p)[i];
                if b.align != Align::Left || b.bg.is_some() || b.folded {
                    (b.align, b.bg, b.folded) = (Align::Left, None, false);
                    cands.push(d);
                }
            }
        }
        if !doc.title.is_empty() { cands.push(Document { title: RichText::default(), ..doc.clone() }) }
        match cands.into_iter().find(|d| ok(d)) {
            Some(d) => doc = d,
            None => return doc,
        }
    }
}

/// With FDL_FUZZ_SHRINK, a failing seed's document is shrunk and shown.
fn shrunk(doc: &Document, fails: impl Fn(&Document) -> bool) -> String {
    if std::env::var("FDL_FUZZ_SHRINK").is_err() { return String::new() }
    let d = shrink(doc.clone(), fails);
    let md = write_file(&d, "", None);
    format!("\n--- shrunk\n{}--- as Markdown\n{md}--- read and written again\n{}", serialize(&d), write_file(&parse_file(&md, "t", None), "", None))
}

fn seed_rng(seed: u64, salt: u64) -> Rng {
    Rng((seed ^ salt).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
}

/// DocxXML: what is written reads back as the same document, and writes the same bytes.
fn docxml_round_trip(seed: u64) {
    let doc = random_doc(&mut seed_rng(seed, 0xd0c));
    let x = serialize(&doc);
    let back = parse(&x).unwrap_or_else(|e| panic!("seed {seed}: written DocxXML no longer parses: {e}\n{x}"));
    let y = serialize(&back);
    assert!(x == y, "seed {seed}: write → read → write differs, {}\n{x}", first_difference(&x, &y));
    let (want, got) = (no_ids(&doc), no_ids(&back));
    if want != got {
        let (want, got) = (format!("{want:#?}"), format!("{got:#?}"));
        panic!("seed {seed}: the document reads back different, {}\n{x}", first_difference(&want, &got));
    }
}

#[test]
fn random_documents_round_trip_docxml() {
    let fails = run_seeds(seeds_from_env(300), docxml_round_trip);
    assert!(fails.is_empty(), "{}", report(&fails));
}

/// What a Markdown file can't hold and keeps as words, which may take more than one round to
/// settle: a paragraph's or heading's indented blocks (losses() says so), an equation right
/// next to a word or another (`a$x$`, `$x$$y$`, which no reader takes for one, money being
/// written so).
fn lossy(blocks: &[Block]) -> bool {
    let glued = |t: &RichText| t.spans().any(|(r, m)| m.inline.as_ref().and_then(Inline::equation).is_some()
        && (t.text[r.clone()].chars().count() > 1 || !(crate::paste::math_boundary(t.text[..r.start].chars().last()) && crate::paste::math_boundary(t.text[r.end..].chars().next()))));
    blocks.iter().any(|b| matches!(b.kind, BlockKind::Text | BlockKind::Heading { .. }) && !b.children.is_empty() || glued(&b.text) || lossy(&b.children)
        || matches!(&b.kind, BlockKind::Table(t) if t.rows.iter().flatten().any(|c| lossy(&c.blocks))))
}

/// Markdown: a document written as a file, read back and written again gives the same text
/// (what Markdown can't hold is lost on the first write, never later). 下载为 Markdown, which
/// doesn't keep spaces at the ends of a block as a file does, gives the same text from its
/// second round on, and nothing it writes reads as front matter.
fn markdown_stable(seed: u64) {
    let doc = random_doc(&mut seed_rng(seed, 0x3d));
    // Where words took the place of more, each round may take off a level of it: from where that ends.
    let lossy = lossy(&doc.blocks);
    let settle = |mut once: String, again: &dyn Fn(&str) -> String| {
        if lossy { for _ in 0..4 { let next = again(&once); if next == once { break } once = next } }
        let twice = again(&once);
        (once, twice)
    };
    let file = |d: &Document| settle(write_file(d, "", None), &|t| write_file(&parse_file(t, "t", None), "", None));
    let (once, twice) = file(&doc);
    assert!(once == twice, "seed {seed}: Markdown file written, read and written again differs, {}{}\n--- first\n{once}",
        first_difference(&once, &twice), shrunk(&doc, |d| { let (a, b) = file(d); a != b }));
    let opts = Options { assets: Some("assets"), ..Default::default() };
    let exported = |d: &Document| {
        // (pictures on the web: a local one not on this disk is left out, and counted as missing)
        let mut d = Document { title: RichText::default(), ..d.clone() };
        each_block_mut(&mut d.blocks, &mut |b| if let BlockKind::Image { src, .. } = &mut b.kind { *src = format!("https://x/{}", src.replace(' ', "%20")) });
        let first = export(&d, &opts).text;
        assert!(front_matter(&first).0.is_empty(), "exported as front matter:\n{first}");
        settle(export(&parse_file(&first, "", None), &opts).text, &|t| export(&parse_file(t, "", None), &opts).text)
    };
    let (once, twice) = exported(&doc);
    assert!(once == twice, "seed {seed}: 下载为 Markdown, read and exported again, twice, differs, {}{}\n--- first\n{once}",
        first_difference(&once, &twice), shrunk(&doc, |d| { let (a, b) = exported(d); a != b }));
}

#[test]
fn random_documents_markdown_is_stable() {
    let fails = run_seeds(seeds_from_env(300), markdown_stable);
    assert!(fails.is_empty(), "{}", report(&fails));
}

// ------------------------------------------------------------------ random Markdown

/// Inline Markdown, Obsidian's included.
fn md_inline(rng: &mut Rng) -> String {
    const BITS: &[&str] = &["word", "中文", "😀", "a_b_c", "2*3*4", "**粗**", "*斜*", "_斜_", "***都***", "~~删~~", "~单~", "==高亮==", "`码`", "``a`b``", "$x^2$", "$$y$$",
        "[链](https://a.b/c \"t\")", "[ref][r]", "<https://x.y/z>", "https://bare.example/a_b", "www.example.org", "[[页面]]", "[[页面|别名]]", "[[页面#标题]]", "[[页面#^块]]",
        "![[图.png]]", "![[图.png|300]]", "![[笔记#节]]", "![图](a%20b.png)", "![](https://x/y.png \"t\")", "[^1]", "[^注]", "#tag", "#嵌套/标签", "<sup>2</sup>", "<sub>i</sub>",
        "<mark>m</mark>", "<span style=\"color:red\">红</span>", "<u>下</u>", "<br>", "\\*不是\\*", "\\_", "\\<b>", "&amp;", "&nbsp;", "&lt;tag&gt;", "%%注释%%", "1\\.", "a|b",
        "<!-- c -->", "** 不是 **", "_a_b", "*", "_", "`", "[", "]", "(x)", "!", "x^2^", "H~2~O"];
    let n = 1 + rng.below(5);
    let mut s = (0..n).map(|_| *rng.pick(BITS)).collect::<Vec<_>>().join(*rng.pick(&[" ", " ", "", "  "]));
    if rng.chance(5) { s.push_str(" ^blk-1") }
    s
}

/// `least` to `most` lines.
fn md_lines(rng: &mut Rng, least: usize, most: usize) -> String {
    let n = least + rng.below(most - least + 1);
    (0..n).map(|_| md_inline(rng)).collect::<Vec<_>>().join(rng.pick(&["\n", "\n", "  \n", "\\\n"]))
}

fn md_list(rng: &mut Rng, depth: usize) -> String {
    let ordered = rng.chance(30);
    let marker = *rng.pick(&["-", "*", "+"]);
    let indent = *rng.pick(&["  ", "    ", "\t"]);
    let mut out = vec![];
    for i in 0..1 + rng.below(4) {
        let m = if ordered { format!("{}{}", i + 1, rng.pick(&[".", ")"])) } else { marker.to_string() };
        let task = if !ordered && rng.chance(40) { *rng.pick(&["[ ] ", "[x] ", "[X] ", "[/] ", "[-] ", "[>] ", "[?] ", "[!] "]) } else { "" };
        out.push(format!("{m} {task}{}", md_inline(rng)));
        if depth < 2 && rng.chance(25) {
            let sub = md_list(rng, depth + 1);
            out.extend(sub.lines().map(|l| format!("{indent}{l}")));
        }
        if rng.chance(10) { out.push(String::new()) }
    }
    out.join("\n")
}

fn md_block(rng: &mut Rng) -> String {
    match rng.below(22) {
        0..=3 => md_lines(rng, 1, 3),
        4 => format!("{} {}{}", "#".repeat(1 + rng.below(6)), md_inline(rng), if rng.chance(10) { " ##" } else { "" }),
        5 => format!("{}\n{}", md_inline(rng), rng.pick(&["===", "---", "=", "-----"])),
        6 | 7 => md_list(rng, 0),
        8 => md_lines(rng, 1, 3).lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n") + if rng.chance(20) { "\nlazy 续行" } else { "" },
        9 => {
            let kind = *rng.pick(&["note", "tip", "warning", "info", "custom-type", "TODO", "quote"]);
            let fold = *rng.pick(&["", "+", "-"]);
            let title = if rng.chance(60) { format!(" {}", md_inline(rng)) } else { String::new() };
            let body = md_lines(rng, 0, 2).lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n");
            let nested = if rng.chance(15) { "\n> > [!tip] 里面\n> > 内容".to_string() } else { String::new() };
            format!("> [!{kind}]{fold}{title}{}{}{nested}", if body.is_empty() { "" } else { "\n" }, body)
        }
        10 => {
            let fence = *rng.pick(&["```", "~~~", "````"]);
            let lang = *rng.pick(&["", "rust", "python", "mermaid", "c++", "js title=\"x.js\""]);
            let body = (0..rng.below(4)).map(|_| rng.pick(&["fn main() {}", "", "  indented", "# not a heading", "```inner", "<b>&amp;</b>", "\t tab"]).to_string()).collect::<Vec<_>>().join("\n");
            format!("{fence}{lang}\n{body}{}{fence}", if body.is_empty() { "" } else { "\n" })
        }
        11 => format!("    code line\n    {}", md_inline(rng)),
        12 => format!("$$\n{}\n$$", rng.pick(&["x^2", "\\frac{a}{b}\n+ c", "\\begin{aligned}a&=b\\end{aligned}"])),
        13 => {
            let nc = 1 + rng.below(3);
            let cell = |rng: &mut Rng| if rng.chance(20) { String::new() } else { md_inline(rng).replace('|', "\\|") };
            let head: Vec<String> = (0..nc).map(|_| cell(rng)).collect();
            let delim: Vec<&str> = (0..nc).map(|_| *rng.pick(&["---", ":--", ":-:", "--:", ":---:", "-"])).collect();
            let mut t = format!("| {} |\n| {} |", head.join(" | "), delim.join(" | "));
            for _ in 0..rng.below(3) { t.push_str(&format!("\n| {} |", (0..nc).map(|_| cell(rng)).collect::<Vec<_>>().join(" | "))) }
            t
        }
        14 => rng.pick(&["---", "***", "___", "- - -", "* * *"]).to_string(),
        15 => rng.pick(&["<div class=\"x\">\nA block of HTML.\n</div>", "<details>\n<summary>More</summary>\n\nHidden.\n</details>", "<!-- 作者注释 -->",
            "<img src=\"a.png\" width=\"200\">", "<p align=\"center\">居中</p>", "<table><tr><td>x</td></tr></table>"]).to_string(),
        16 => format!("[^{}]: {}{}", rng.pick(&["1", "注", "long"]), md_inline(rng), if rng.chance(30) { "\n    续行" } else { "" }),
        17 => format!("[r]: https://e.com/{} \"标题\"", rng.below(9)),
        18 => rng.pick(&["![[笔记]]", "![[图.png]]", "![[a.pdf#page=2]]"]).to_string(),
        19 => "%%\n块注释\n%%".to_string(),
        20 => format!("{}  ", md_inline(rng)),
        _ => format!("\t{}", md_inline(rng)),
    }
}

fn random_markdown(rng: &mut Rng) -> String {
    let mut s = String::new();
    if rng.chance(15) { s.push_str(rng.pick(&["---\ntitle: 标题\ntags: [a, b]\n---\n", "---\n---\n", "---\nx: 1\n---\n\n"])) }
    let n = 1 + rng.below(8);
    for i in 0..n {
        s.push_str(&md_block(rng));
        if i + 1 < n { s.push_str(rng.pick(&["\n\n", "\n\n", "\n", "\n\n\n", "\n \n"])) }
    }
    if rng.chance(85) { s.push('\n') }
    if rng.chance(8) { s = s.replace('\n', "\r\n") }
    if rng.chance(5) { s.insert(0, '\u{feff}') }
    s
}

/// What saving a Markdown file writes (as `Store` does: its front matter, its BOM, the file as
/// it was for the blocks that didn't change).
fn save_markdown(doc: &Document, original: &str) -> String {
    let front = front_matter(original.trim_start_matches('\u{feff}')).0;
    let out = write_file_with(doc, front, &Options { original: Some(original), ..Default::default() }).text;
    let bom = if original.starts_with('\u{feff}') { "\u{feff}" } else { "" };
    format!("{bom}{out}")
}

/// A random Markdown file read and saved untouched keeps every byte; with some blocks
/// edited, what is saved reads back as the edited document.
fn markdown_file_kept(seed: u64) {
    let mut rng = seed_rng(seed, 0x0b5);
    let text = random_markdown(&mut rng);
    let doc = parse_file(&text, "t", None);
    let out = save_markdown(&doc, &text);
    assert!(out == text, "seed {seed}: an untouched Markdown file changed on save, {}\n--- file\n{text}", first_difference(&text, &out));
    let mut edited = doc.clone();
    let n = edited.blocks.len();
    for _ in 0..1 + rng.below(2) {
        let i = rng.below(n);
        let b = &mut edited.blocks[i];
        if b.kind.has_text() && !matches!(b.kind, BlockKind::Code { .. }) { b.text.push(" 改", Marks::default()) }
    }
    let out = save_markdown(&edited, &text);
    // (where what Markdown can't hold is in it, see `lossy`, as that settles)
    let lossy = lossy(&edited.blocks);
    let canon = |d: &Document| {
        let mut s = write_file(d, "", None);
        if lossy { for _ in 0..4 { s = write_file(&parse_file(&s, "t", None), "", None) } }
        s
    };
    let back = parse_file(&out, "t", None);
    assert!(canon(&back) == canon(&edited), "seed {seed}: an edited Markdown file doesn't read back as edited, {}\n--- file\n{text}\n--- saved\n{out}",
        first_difference(&canon(&edited), &canon(&back)));
}

#[test]
fn random_markdown_files_save_unchanged() {
    let fails = run_seeds(seeds_from_env(300), markdown_file_kept);
    assert!(fails.is_empty(), "{}", report(&fails));
}


/// `FDL_PROBE=<file> cargo test --release probe_markdown -- --ignored --nocapture`, for looking
/// into a failure: a DocxXML file's document as a Markdown file, read back and written again,
/// and the same exported; a Markdown file (`.md`) as read, written afresh, read back, and saved.
#[test]
#[ignore]
fn probe_markdown() {
    let path = std::env::var("FDL_PROBE").unwrap();
    let x = std::fs::read_to_string(&path).unwrap();
    if path.ends_with(".md") {
        let doc = parse_file(&x, "t", None);
        let w = write_file(&doc, "", None);
        return eprintln!("--- read\n{}--- written\n{w}--- written, read\n{}--- saved\n{}", serialize(&doc), serialize(&parse_file(&w, "t", None)), save_markdown(&doc, &x));
    }
    let doc = parse(&x).unwrap();
    let once = write_file(&doc, "", None);
    let back = parse_file(&once, "t", None);
    eprintln!("--- once\n{once}--- read back\n{}--- twice\n{}", serialize(&back), write_file(&back, "", None));
    let opts = Options { assets: Some("assets"), ..Default::default() };
    let once = export(&doc, &opts).text;
    let back = parse_file(&once, "", None);
    eprintln!("--- exported\n{once}--- read back\n{}--- exported again\n{}", serialize(&back), export(&back, &opts).text);
}
