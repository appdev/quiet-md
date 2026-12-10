//! GUI-independent editing operations on a [`Document`].
//!
//! Positions are `(block id, utf-8 byte offset)`. The title is addressed with
//! the reserved id [`TITLE`]. Every mutation goes through [`Core`], which keeps
//! the selection valid and records undo snapshots.

use crate::model::*;
use super::json::{self, JsonFormat, JsonFormatError};
use std::cell::{Cell, RefCell};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::ops::Range;
use std::time::Duration;
use web_time::Instant;
use unicode_segmentation::UnicodeSegmentation;

pub const TITLE: BlockId = BlockId(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pos {
    pub block: BlockId,
    pub offset: usize,
}

impl Pos {
    pub fn new(block: BlockId, offset: usize) -> Self {
        Pos { block, offset }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
}

impl Selection {
    pub fn caret(p: Pos) -> Self {
        Selection { anchor: p, head: p }
    }
    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Seg {
    Child(usize),
    Cell(usize, usize, usize),
}

pub type Path = Vec<Seg>;

/// A selectable stop in document order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub id: BlockId,
    /// Text-bearing (caret can move inside) vs. atomic (divider, image, ...).
    pub text: bool,
    /// Table this unit lives in, if any (selection never crosses this boundary).
    pub scope: Option<BlockId>,
}

// ------------------------------------------------------------------ tree access

pub fn find_path(blocks: &[Block], id: BlockId) -> Option<Path> {
    for (i, b) in blocks.iter().enumerate() {
        if b.id == id {
            return Some(vec![Seg::Child(i)]);
        }
        if let Some(mut p) = find_path(&b.children, id) {
            p.insert(0, Seg::Child(i));
            // Child paths are relative to `b`; re-root below.
            return Some(p);
        }
        if let BlockKind::Table(t) = &b.kind {
            for (r, row) in t.rows.iter().enumerate() {
                for (c, cell) in row.iter().enumerate() {
                    if let Some(mut p) = find_path(&cell.blocks, id) {
                        let first = match p[0] {
                            Seg::Child(k) => Seg::Cell(r, c, k),
                            s => s,
                        };
                        p[0] = first;
                        p.insert(0, Seg::Child(i));
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

/// Paths of every block (table cells included), for bulk lookups that would
/// otherwise call `find_path` once per block.
pub fn path_index(blocks: &[Block]) -> HashMap<BlockId, Path> {
    fn walk(blocks: &[Block], base: &[Seg], seg: &dyn Fn(usize) -> Seg, out: &mut HashMap<BlockId, Path>) {
        for (i, b) in blocks.iter().enumerate() {
            let mut p = base.to_vec();
            p.push(seg(i));
            walk(&b.children, &p, &Seg::Child, out);
            if let BlockKind::Table(t) = &b.kind {
                for (r, row) in t.rows.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        walk(&cell.blocks, &p, &move |k| Seg::Cell(r, c, k), out);
                    }
                }
            }
            out.entry(b.id).or_insert(p);
        }
    }
    let mut out = HashMap::default();
    walk(blocks, &[], &Seg::Child, &mut out);
    out
}

/// Whether a block is one of `ids` or nested inside one of them.
fn inside_of(paths: HashMap<BlockId, Path>, ids: &[BlockId]) -> impl Fn(BlockId) -> bool + use<> {
    let set: HashSet<Path> = ids.iter().filter_map(|id| paths.get(id)).cloned().collect();
    move |id| paths.get(&id).is_some_and(|p| (1..=p.len()).any(|n| set.contains(&p[..n])))
}

/// Every block by id (table cells included).
pub fn block_index(doc: &Document) -> HashMap<BlockId, &Block> {
    fn walk<'a>(blocks: &'a [Block], out: &mut HashMap<BlockId, &'a Block>) {
        for b in blocks {
            out.entry(b.id).or_insert(b);
            walk(&b.children, out);
            if let BlockKind::Table(t) = &b.kind {
                t.rows.iter().flatten().for_each(|c| walk(&c.blocks, out));
            }
        }
    }
    let mut out = HashMap::default();
    walk(&doc.blocks, &mut out);
    out
}

/// Position of every unit in document order.
pub fn unit_positions(units: &[Unit]) -> HashMap<BlockId, usize> {
    units.iter().enumerate().map(|(i, u)| (u.id, i)).collect()
}

// A path is interpreted as: first seg indexes the root list; each following
// seg indexes into the previous block's children (Child) or table cell (Cell).

pub fn block_at<'a>(blocks: &'a [Block], path: &[Seg]) -> Option<&'a Block> {
    let Seg::Child(i) = path[0] else { return None };
    let mut b = blocks.get(i)?;
    for seg in &path[1..] {
        b = match *seg {
            Seg::Child(k) => b.children.get(k)?,
            Seg::Cell(r, c, k) => match &b.kind {
                BlockKind::Table(t) => t.rows.get(r)?.get(c)?.blocks.get(k)?,
                _ => return None,
            },
        };
    }
    Some(b)
}

pub fn block_at_mut<'a>(blocks: &'a mut [Block], path: &[Seg]) -> Option<&'a mut Block> {
    let Seg::Child(i) = path[0] else { return None };
    let mut b = blocks.get_mut(i)?;
    for seg in &path[1..] {
        b = match *seg {
            Seg::Child(k) => b.children.get_mut(k)?,
            Seg::Cell(r, c, k) => match &mut b.kind {
                BlockKind::Table(t) => t.rows.get_mut(r)?.get_mut(c)?.blocks.get_mut(k)?,
                _ => return None,
            },
        };
    }
    Some(b)
}

/// The list containing the block at `path`, and its index in that list.
pub fn siblings_at<'a>(blocks: &'a [Block], path: &[Seg]) -> Option<(&'a [Block], usize)> {
    let (last, outer) = path.split_last()?;
    if outer.is_empty() {
        let Seg::Child(i) = *last else { return None };
        return Some((blocks, i));
    }
    let parent = block_at(blocks, outer)?;
    match (*last, &parent.kind) {
        (Seg::Child(k), _) => Some((&parent.children, k)),
        (Seg::Cell(r, c, k), BlockKind::Table(t)) => Some((&t.rows.get(r)?.get(c)?.blocks, k)),
        _ => None,
    }
}

/// `siblings_at` for writing.
pub fn container_mut<'a>(blocks: &'a mut Vec<Block>, path: &[Seg]) -> Option<(&'a mut Vec<Block>, usize)> {
    if path.len() == 1 {
        let Seg::Child(i) = path[0] else { return None };
        return Some((blocks, i));
    }
    let parent = block_at_mut(blocks, &path[..path.len() - 1])?;
    match *path.last().unwrap() {
        Seg::Child(k) => Some((&mut parent.children, k)),
        Seg::Cell(r, c, k) => match &mut parent.kind {
            BlockKind::Table(t) => Some((&mut t.rows.get_mut(r)?.get_mut(c)?.blocks, k)),
            _ => None,
        },
    }
}

pub fn parent_path(path: &[Seg]) -> Option<&[Seg]> {
    if path.len() > 1 { Some(&path[..path.len() - 1]) } else { None }
}

/// Maximum nesting of text blocks below one container.
pub const MAX_NEST_DEPTH: usize = 16;

/// Nesting depth of the block at `path` counted from its nearest container
/// (document root or table cell).
fn nest_depth(path: &[Seg]) -> usize {
    path.iter().rev().take_while(|s| matches!(s, Seg::Child(_))).count()
}

fn seg_index(s: Seg) -> usize {
    match s {
        Seg::Child(i) | Seg::Cell(_, _, i) => i,
    }
}

fn with_index(s: Seg, i: usize) -> Seg {
    match s {
        Seg::Child(_) => Seg::Child(i),
        Seg::Cell(r, c, _) => Seg::Cell(r, c, i),
    }
}

pub fn units(doc: &Document) -> Vec<Unit> {
    let mut out = vec![Unit { id: TITLE, text: true, scope: None }];
    fn walk(blocks: &[Block], scope: Option<BlockId>, out: &mut Vec<Unit>) {
        let mut hide_below: Option<u8> = None;
        for b in blocks {
            // Folded headings hide following siblings until a heading of the
            // same or higher level.
            if let Some(level) = hide_below {
                match b.kind {
                    BlockKind::Heading { level: l, .. } if l <= level => hide_below = None,
                    _ => continue,
                }
            }
            if b.kind.has_text() {
                out.push(Unit { id: b.id, text: true, scope });
                if let BlockKind::Heading { level, .. } = b.kind
                    && b.folded
                {
                    hide_below = Some(level);
                }
                if !b.folded {
                    walk(&b.children, scope, out);
                }
            } else if b.kind.is_container() {
                walk(&b.children, scope, out);
            } else if let BlockKind::Table(t) = &b.kind {
                for row in &t.rows {
                    for cell in row {
                        walk(&cell.blocks, Some(b.id), out);
                    }
                }
            } else {
                out.push(Unit { id: b.id, text: false, scope });
            }
        }
    }
    walk(&doc.blocks, None, &mut out);
    out
}

pub fn prev_grapheme(s: &str, offset: usize) -> usize {
    s[..offset].grapheme_indices(true).next_back().map(|(i, _)| i).unwrap_or(0)
}

pub fn next_grapheme(s: &str, offset: usize) -> usize {
    s[offset..].graphemes(true).next().map(|g| offset + g.len()).unwrap_or(s.len())
}

pub fn prev_word(s: &str, offset: usize) -> usize {
    let mut last = 0;
    for (i, w) in s.split_word_bound_indices() {
        if i >= offset {
            break;
        }
        if !w.trim().is_empty() {
            last = i;
        }
    }
    last
}

pub fn next_word(s: &str, offset: usize) -> usize {
    for (i, w) in s.split_word_bound_indices() {
        let end = i + w.len();
        if end > offset && !w.trim().is_empty() {
            return end;
        }
    }
    s.len()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DropPlace {
    Before,
    After,
    FirstChild,
}

pub fn word_at(s: &str, offset: usize) -> Range<usize> {
    for (i, w) in s.split_word_bound_indices() {
        if offset >= i && offset < i + w.len() {
            return i..i + w.len();
        }
    }
    offset..offset
}

// ------------------------------------------------------------------ core

#[derive(Clone)]
struct Snapshot {
    doc: Document,
    sel: Selection,
    /// Rough heap size of `doc`, for the undo budget.
    bytes: usize,
}

/// The undo history keeps at most this many steps …
const UNDO_STEPS: usize = 500;
/// … and roughly this much memory (every step is a whole document), but
/// never fewer than `UNDO_MIN_STEPS` steps however long the document.
const UNDO_BYTES: usize = 256 << 20;
const UNDO_MIN_STEPS: usize = 20;

fn doc_bytes(doc: &Document) -> usize {
    let mut n = doc.title.text.len();
    doc.for_each_block(|b| {
        n += std::mem::size_of::<Block>() + b.text.text.len() + b.text.runs.len() * std::mem::size_of::<crate::model::Run>();
        if let BlockKind::Raw { xml, .. } = &b.kind {
            n += xml.len();
        }
        // A board is shared between snapshots until it changes; counted once
        // per snapshot all the same (a rough budget).
        if let BlockKind::Board(bd) = &b.kind {
            n += bd.elements.len() * std::mem::size_of::<crate::board::types::Element>();
        }
    });
    n
}

impl Snapshot {
    fn new(doc: Document, sel: Selection) -> Self {
        let bytes = doc_bytes(&doc);
        Snapshot { doc, sel, bytes }
    }
}

pub use fdl_document::model::EQUATION;

/// A plain paragraph's first-line indent: two full-width spaces kept as body
/// text, so Markdown, reading mode and export all show the same thing.
pub const PARA_INDENT: &str = "\u{3000}\u{3000}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Delete,
    /// Typing in an equation's editor.
    Equation,
    Other,
}

/// Block-selection mode: blocks from `anchor` to `head` in visible order.
/// The icon is file-level meta, and folding is not undoable:
/// undo and redo keep both as they are now instead of the snapshot's.
fn keep_outside_history(now: &Document, restored: &mut Document) {
    restored.icon = now.icon.clone();
    // 评论: threads aren't undone (their anchors are text, and are).
    restored.comments = now.comments.clone();
    let mut folded = HashMap::default();
    now.for_each_block(|b| {
        folded.insert(b.id, b.folded);
    });
    // Of the blocks in table cells only code blocks fold.
    fn walk(blocks: &mut [Block], folded: &HashMap<BlockId, bool>) {
        for b in blocks {
            if let Some(f) = folded.get(&b.id) {
                b.folded = *f;
            }
            walk(&mut b.children, folded);
            if let BlockKind::Table(t) = &mut b.kind {
                t.rows.iter_mut().flatten().for_each(|cell| walk(&mut cell.blocks, folded));
            }
        }
    }
    walk(&mut restored.blocks, &folded);
}

/// Puts thread `id`'s anchor on `anchors` (block, range, the words there when
/// it was made) in `doc`: an undo step's version of a block whose words moved
/// gets the nearest place they are now, one without them gets nothing.
/// A deleted thread kept for 撤销 (`Core::comment_snapshot`).
#[derive(Clone, Debug)]
pub struct RemovedComment {
    pub thread: crate::comments::Thread,
    at: usize,
    anchors: Vec<(BlockId, Option<Range<usize>>, String)>,
    /// Each undo then redo step's anchors, for a history still `depth` deep.
    history: Vec<Vec<(BlockId, Option<Range<usize>>, String)>>,
    depth: (usize, usize),
}

/// Where thread `id` is anchored in `doc`, as `mark_comment` takes it.
fn comment_anchors(doc: &Document, id: &str) -> Vec<(BlockId, Option<Range<usize>>, String)> {
    let mut words: HashMap<BlockId, String> = HashMap::default();
    doc.for_each_block(|b| { words.insert(b.id, b.text.text.clone()); });
    crate::comments::spans(doc).into_iter().filter(|s| s.id == id).map(|s| {
        let w = s.range.as_ref().and_then(|r| words.get(&s.block).and_then(|t| t.get(r.clone()))).unwrap_or_default().to_string();
        (s.block, s.range, w)
    }).collect()
}

fn mark_comment(doc: &mut Document, id: &str, anchors: &[(BlockId, Option<Range<usize>>, String)]) {
    doc.for_each_block_mut(|b| {
        for (bid, r, words) in anchors {
            if *bid != b.id { continue }
            match r {
                None => if crate::comments::whole_block(&b.kind) { crate::comments::add_id(&mut b.comments, id) },
                Some(r) => {
                    if !crate::comments::marks_text(&b.kind) || words.is_empty() { continue }
                    let at = if b.text.text.get(r.clone()) == Some(words.as_str()) { Some(r.start) } else {
                        b.text.text.match_indices(words.as_str()).map(|(i, _)| i).min_by_key(|i| i.abs_diff(r.start))
                    };
                    if let Some(at) = at { b.text.update_marks(at..at + words.len(), |m| crate::comments::add_id(&mut m.comments, id)) }
                }
            }
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockSel {
    pub anchor: BlockId,
    pub head: BlockId,
}

#[derive(Clone, Debug, PartialEq)]
enum Stop {
    Cell(BlockId, usize, usize),
    Block(BlockId),
    Root,
}

/// Whether the block at `outer` is the one at `inner` or one of its ancestors.
fn covers(outer: &[Seg], inner: &[Seg]) -> bool {
    outer.len() <= inner.len() && inner.starts_with(outer)
}

#[derive(Clone)]
pub struct Core {
    pub doc: Document,
    pub sel: Selection,
    /// Set while whole blocks are selected (Esc, handle click, ⌘A, ⇧↑ at a block edge).
    pub block_sel: Option<BlockSel>,
    /// Set while table cells are selected (a cell drag, a row / column bar
    /// click). The caret stays collapsed in the anchor cell meanwhile.
    pub cell_sel: Option<super::table_ops::CellSel>,
    /// Marks to apply to the next typed text (set by ⌘B etc. on a caret).
    pub pending_marks: Option<Marks>,
    undo: std::collections::VecDeque<std::sync::Arc<Snapshot>>,
    redo: Vec<std::sync::Arc<Snapshot>>,
    last_edit: Option<(EditKind, Instant, BlockId)>,
    pub dirty: bool,
    /// Bumped by every change to the document, including folding.
    pub generation: u64,
    /// `find_path` memo. Entries are checked against the tree on use, so
    /// edits never need to invalidate it; a stale entry triggers a rebuild.
    paths: RefCell<HashMap<BlockId, Path>>,
    /// Memo hits since the last rebuild.
    path_hits: Cell<u32>,
    /// [`Core::reminders`] as of a `generation`.
    reminders: RefCell<Option<(u64, Vec<InlineReminder>)>>,
    /// Misses since the last rebuild, and how many it takes to rebuild.
    path_misses: Cell<(u32, u32)>,
    /// A message for the view to toast (e.g. 当前位置不支持粘贴表格).
    pub notice: Option<&'static str>,
    /// Backspace at the start of the body merges the first paragraph into the
    /// title and moves the caret there (设置 › 退格键回到标题).
    pub backspace_to_title: bool,
    /// A Markdown file: shortcuts for what only DocxXML keeps (heading
    /// auto-numbering) leave the typed text as it is.
    pub markdown: bool,
    /// Where the caret last typed between a `$` / `$$` pair (#69): the pair
    /// becomes an equation once the caret leaves it (`equation_on_leave`).
    typed_in_equation: Option<Pos>,
    /// An open edit group (`begin_group`): its edits are one undo step.
    group: EditGroup,
}

/// Vim's undo unit (one command, or one Insert from the command that began it to Esc), however
/// many checkpoints its edits take and however slowly it is typed: `Some(false)` open with no
/// snapshot yet, `Some(true)` once its first checkpoint took one. A copy of the `Core` (another
/// window taking this document) starts outside any group: its own edits must record their own.
#[derive(Debug, Default)]
struct EditGroup(Option<bool>);

impl Clone for EditGroup {
    fn clone(&self) -> Self { EditGroup(None) }
}

impl Core {
    pub fn new(doc: Document) -> Self {
        let first = units(&doc).get(1).map(|u| u.id).unwrap_or(TITLE);
        // Not inside a folded code block: the caret there would open it.
        let hidden = find_path(&doc.blocks, first).and_then(|p| block_at(&doc.blocks, &p)).is_some_and(|b| b.folded && matches!(b.kind, BlockKind::Code { .. }));
        let start = if doc.title.is_empty() || hidden { TITLE } else { first };
        Core {
            doc,
            sel: Selection::caret(Pos::new(start, 0)),
            block_sel: None,
            cell_sel: None,
            pending_marks: None,
            undo: Default::default(),
            redo: vec![],
            last_edit: None,
            dirty: false,
            generation: 0,
            paths: Default::default(),
            path_hits: Cell::new(u32::MAX),
            reminders: RefCell::new(None),
            path_misses: Cell::new((0, 1)),
            notice: None,
            backspace_to_title: false,
            markdown: false,
            typed_in_equation: None,
            group: EditGroup(None),
        }
    }

    // ---- lookup

    /// The document's 日期提醒, worked out again only after a change: the reminder loops ask
    /// every minute, and each walk of a big document took its main thread 100–200 ms and paged
    /// all of it back in (100 MB of Markdown: the footprint from 1055 to 1585 MB, every minute).
    pub fn reminders(&self) -> Vec<InlineReminder> {
        let mut memo = self.reminders.borrow_mut();
        if let Some((g, rs)) = memo.as_ref() && *g == self.generation { return rs.clone() }
        let rs = self.doc.reminders();
        *memo = Some((self.generation, rs.clone()));
        rs
    }

    pub fn text_of(&self, id: BlockId) -> Option<&RichText> {
        if id == TITLE {
            return Some(&self.doc.title);
        }
        let p = self.path(id)?;
        // Atomic blocks (divider, image, ...) have no caret text.
        block_at(&self.doc.blocks, &p).filter(|b| b.kind.has_text()).map(|b| &b.text)
    }

    /// Path of block `id` (cf. `find_path`), answered from the memo when
    /// its entry still points at the block.
    pub fn path(&self, id: BlockId) -> Option<Path> {
        if let Some(p) = self.paths.borrow().get(&id)
            && block_at(&self.doc.blocks, p).is_some_and(|b| b.id == id)
        {
            self.path_hits.set(self.path_hits.get().saturating_add(1));
            return Some(p.clone());
        }
        // A rebuild costs many searches. When the last one went stale before
        // it paid off (a loop restructuring the tree at every step), search
        // directly for a while, backing off further each time.
        let (misses, need) = self.path_misses.get();
        if misses + 1 < need {
            self.path_misses.set((misses + 1, need));
            return find_path(&self.doc.blocks, id);
        }
        let need = if self.path_hits.get() < 64 { (need * 2).min(1 << 16) } else { 1 };
        self.path_misses.set((0, need));
        *self.paths.borrow_mut() = path_index(&self.doc.blocks);
        self.path_hits.set(0);
        self.paths.borrow().get(&id).cloned()
    }

    pub fn text_mut(&mut self, id: BlockId) -> Option<&mut RichText> {
        if id == TITLE {
            return Some(&mut self.doc.title);
        }
        let p = self.path(id)?;
        block_at_mut(&mut self.doc.blocks, &p).filter(|b| b.kind.has_text()).map(|b| &mut b.text)
    }

    pub fn block(&self, id: BlockId) -> Option<&Block> {
        let p = self.path(id)?;
        block_at(&self.doc.blocks, &p)
    }

    pub fn block_mut(&mut self, id: BlockId) -> Option<&mut Block> {
        self.generation += 1;
        let p = self.path(id)?;
        block_at_mut(&mut self.doc.blocks, &p)
    }

    pub fn parent_of(&self, id: BlockId) -> Option<&Block> {
        let p = self.path(id)?;
        let pp = parent_path(&p)?;
        block_at(&self.doc.blocks, pp)
    }

    pub fn is_in_table(&self, id: BlockId) -> bool {
        self.path(id).is_some_and(|p| p.iter().any(|s| matches!(s, Seg::Cell(..))))
    }

    pub fn units(&self) -> Vec<Unit> {
        units(&self.doc)
    }

    fn unit_index(&self, units: &[Unit], id: BlockId) -> Option<usize> {
        units.iter().position(|u| u.id == id)
    }

    pub fn len_of(&self, id: BlockId) -> usize {
        self.text_of(id).map(|t| t.len()).unwrap_or(0)
    }

    /// (start, end) of the selection in document order.
    pub fn ordered(&self) -> (Pos, Pos) {
        let s = self.sel;
        if s.anchor.block == s.head.block {
            if s.anchor.offset <= s.head.offset { (s.anchor, s.head) } else { (s.head, s.anchor) }
        } else {
            self.ordered_in(&self.units())
        }
    }

    /// `ordered` with the units already at hand.
    pub fn ordered_in(&self, us: &[Unit]) -> (Pos, Pos) {
        let s = self.sel;
        if s.anchor.block == s.head.block {
            return self.ordered();
        }
        let a = self.unit_index(us, s.anchor.block).unwrap_or(0);
        let h = self.unit_index(us, s.head.block).unwrap_or(0);
        if a <= h { (s.anchor, s.head) } else { (s.head, s.anchor) }
    }

    /// Selected byte range inside block `id`, if the selection touches it.
    pub fn range_in(&self, id: BlockId, units: &[Unit]) -> Option<Range<usize>> {
        let (s, e) = self.ordered_in(units);
        if s.block == e.block {
            return (s.block == id).then_some(s.offset..e.offset);
        }
        let si = self.unit_index(units, s.block)?;
        let ei = self.unit_index(units, e.block)?;
        let i = self.unit_index(units, id)?;
        if i < si || i > ei {
            return None;
        }
        let len = self.len_of(id);
        let a = if i == si { s.offset } else { 0 };
        let b = if i == ei { e.offset } else { len };
        Some(a..b)
    }

    /// Atomic blocks fully covered by the selection (rendered as selected).
    pub fn atomic_selected(&self, id: BlockId, units: &[Unit]) -> bool {
        let (s, e) = self.ordered_in(units);
        if s.block == id && e.block == id {
            return true;
        }
        let (Some(si), Some(ei), Some(i)) =
            (self.unit_index(units, s.block), self.unit_index(units, e.block), self.unit_index(units, id))
        else {
            return false;
        };
        si != ei && i >= si && i <= ei
    }

    /// Whether a click at `pos` lands inside what is already selected.
    ///
    /// A right-click inside the selection keeps it; anywhere else it has to
    /// replace it (browsers get this wrong and Copy then acts on something
    /// the user can no longer see selected).
    pub fn selection_holds(&self, pos: Pos) -> bool {
        if self.block_sel.is_some() {
            return self.block_sel_ids().contains(&pos.block);
        }
        if self.sel.is_collapsed() {
            return false;
        }
        let us = self.units();
        self.range_in(pos.block, &us).is_some_and(|r| pos.offset >= r.start && pos.offset <= r.end)
    }

    pub fn selected_text(&self) -> String {
        let us = self.units();
        let (s, e) = self.ordered_in(&us);
        let si = self.unit_index(&us, s.block).unwrap_or(0);
        let ei = self.unit_index(&us, e.block).unwrap_or(0);
        let index = block_index(&self.doc);
        let mut out = String::new();
        for u in us[si..=ei.max(si)].iter().filter(|u| u.text) {
            let Some(t) = (if u.id == TITLE { Some(&self.doc.title) } else { index.get(&u.id).map(|b| &b.text) }) else { continue };
            let a = if u.id == s.block { s.offset } else { 0 };
            let b = if u.id == e.block { e.offset } else { t.len() };
            if !out.is_empty() {
                out.push('\n');
            }
            // Equations as their LaTeX source (#69): copied text keeps them.
            out.push_str(&t.slice(a.min(b)..b).plain_text());
        }
        out
    }

    /// Reformat selected JSON in one undo step, keeping the result selected.
    /// In paragraphs, line breaks stay inside the replacement paragraph so
    /// Markdown can read the indentation back as text. With only the caret in
    /// a code block, the whole block is the JSON.
    pub fn format_json_selection(&mut self, format: JsonFormat) -> Result<bool, JsonFormatError> {
        let (mut start, mut end) = self.ordered();
        if start == end && !self.in_block_mode() && self.cell_sel.is_none()
            && let Some(b) = self.block(start.block).filter(|b| matches!(b.kind, BlockKind::Code { .. })) {
            (start, end) = (Pos::new(b.id, 0), Pos::new(b.id, b.text.len()));
        }
        let source = self.json_source(start, end).ok_or(JsonFormatError::Selection)?;
        let replacement = json::format(&source, format)?;
        if source.text == replacement.text { return Ok(false); }

        let backward = self.sel.head == start;
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        self.pending_marks = None;
        self.typed_in_equation = None;
        let start = if start.block == end.block {
            self.text_mut(start.block).unwrap().replace(start.offset..end.offset, &replacement);
            start
        } else {
            let start = self.delete_selection_inner();
            self.text_mut(start.block).unwrap().replace(start.offset..start.offset, &replacement);
            start
        };
        let end = Pos::new(start.block, start.offset + replacement.len());
        self.sel = if backward { Selection { anchor: end, head: start } } else { Selection { anchor: start, head: end } };
        Ok(true)
    }

    /// Keep paragraph boundaries as whitespace. Check the actual blocks and
    /// runs before deleting a range: a clipboard copy can skip atomic blocks
    /// and turn inline objects into plain text.
    fn json_source(&self, start: Pos, end: Pos) -> Option<RichText> {
        if start == end || self.in_block_mode() || self.cell_sel.is_some() { return None; }
        let (a, b) = (self.path(start.block)?, self.path(end.block)?);
        let (siblings, first) = siblings_at(&self.doc.blocks, &a)?;
        let (end_siblings, last) = siblings_at(&self.doc.blocks, &b)?;
        if !std::ptr::eq(siblings, end_siblings) { return None; }
        let blocks = siblings.get(first..=last)?;
        let single = blocks.len() == 1;
        let mut out = RichText::default();
        for block in blocks {
            if !matches!(block.kind, BlockKind::Text) && !(single && matches!(block.kind, BlockKind::Code { .. })) { return None; }
            if !single && !block.children.is_empty() { return None; }
            let lo = if block.id == start.block { start.offset } else { 0 };
            let hi = if block.id == end.block { end.offset } else { block.text.len() };
            block.text.text.get(lo..hi)?;
            let part = block.text.slice(lo..hi);
            // A bare address can pick up a link on Markdown paste or reopen.
            // Its visible JSON characters still spell the address itself.
            for (range, marks) in part.spans() {
                if *marks == Marks::default() { continue; }
                let link = marks.link.as_deref()?;
                let label = &part.text[range];
                if *marks != (Marks { link: Some(link.to_string()), ..Marks::default() })
                    || crate::paste::bare_url(label) != Some(label.len())
                    || (link != label && !(label.starts_with("www.") && link.strip_prefix("https://") == Some(label))) {
                    return None;
                }
            }
            if block.id != start.block { out.push("\n", Marks::default()); }
            out.append(&part);
        }
        Some(out)
    }

    /// What ⌘C copies: the text for the clipboard and the blocks (for the
    /// DocxXML and HTML beside it); None with nothing selected. The text is
    /// the user's text as written, no Markdown marks (「复制为 Markdown」 is
    /// its own command): whole blocks and cells as the document's plain text,
    /// a selection inside the text as it reads.
    /// A caret on a picture or other textless block selects it (`atomic_selected`): ⌘C copies
    /// it and ⌘X removes it.
    pub fn caret_on_atomic(&self) -> bool {
        self.cell_sel.is_none() && !self.in_block_mode() && self.sel.is_collapsed() && self.sel.head.block != TITLE && self.text_of(self.sel.head.block).is_none()
    }

    pub fn copied(&self) -> Option<(String, Vec<Block>)> {
        let cells = self.cell_sel.is_some();
        let blocks = if cells { self.selected_cells_content() } else { self.selected_blocks_content() };
        let text = if self.in_block_mode() || cells || self.caret_on_atomic() {
            Document { blocks: blocks.clone(), ..Default::default() }.plain_text()
        } else if self.sel.is_collapsed() {
            return None;
        } else {
            self.selected_text()
        };
        Some((text, blocks))
    }

    // ---- undo

    /// Take in a whole revision of the document (written outside the editor, or the merge a save
    /// made with such a change) as one step of the undo history: ⌘Z puts back what was there.
    /// The caret stays in the block of the same text nearest where it was (docs/design/agent-safety-net.md).
    pub fn take_revision(&mut self, next: Document) {
        if next == self.doc { return }
        let old_units = self.units();
        let new_units = units(&next);
        let probe = Core::new(next.clone());
        let remap = |pos: Pos| {
            if pos.block == TITLE { return pos }
            let ix = old_units.iter().position(|u| u.id == pos.block).unwrap_or(0);
            let text = self.text_of(pos.block).map(|t| t.text.clone());
            let block = text.and_then(|t| new_units.iter().enumerate()
                .filter(|(_, u)| u.id != TITLE && probe.text_of(u.id).is_some_and(|v| v.text == t))
                .min_by_key(|(j, _)| j.abs_diff(ix)).map(|(_, u)| u))
                .or_else(|| new_units.get(ix)).or_else(|| new_units.last());
            Pos::new(block.map_or(TITLE, |u| u.id), pos.offset)
        };
        let head = remap(self.sel.head);
        let anchor = if self.sel.is_collapsed() { head } else { remap(self.sel.anchor) };
        let scope = |p: Pos| new_units.iter().find(|u| u.id == p.block).and_then(|u| u.scope);
        let sel = if scope(anchor) == scope(head) { Selection { anchor, head } } else { Selection::caret(head) };
        self.checkpoint(EditKind::Other);
        self.doc = next;
        if self.doc.blocks.is_empty() { self.doc.blocks.push(Block::text("")); }
        self.normalize();
        self.sel = sel;
        self.block_sel = None;
        self.cell_sel = None;
        self.pending_marks = None;
        self.fix_selection();
    }

    /// Record a snapshot before mutating. Consecutive typing in the same block
    /// coalesces into one undo step while each keystroke follows the previous
    /// one within 700 ms (the window slides).
    pub fn checkpoint(&mut self, kind: EditKind) {
        self.generation += 1;
        let now = Instant::now();
        let block = self.sel.head.block;
        let coalesce = matches!(
            self.last_edit,
            Some((k, t, b)) if k == kind && kind != EditKind::Other && b == block
                && (kind == EditKind::Equation || now.duration_since(t) < Duration::from_millis(700))
        );
        if !coalesce && self.group.0 != Some(true) {
            self.push_undo(Snapshot::new(self.doc.clone(), self.sel));
        }
        if self.group.0.is_some() { self.group.0 = Some(true); }
        self.last_edit = Some((kind, now, block));
        self.redo.clear();
        self.dirty = true;
    }

    /// Put `doc` back outside the edit history (阅读模式 refusing an edit).
    pub fn restore(&mut self, doc: Document) {
        self.generation += 1;
        self.doc = doc;
        self.block_sel = None;
        self.cell_sel = None;
        self.last_edit = None;
        if self.group.0.is_some() { self.group.0 = Some(false); }
        self.dirty = false;
        self.fix_selection();
    }

    /// Points every image whose source is `from` at `to`, in the document and
    /// across the undo / redo history, outside the edit history: a pasted web
    /// image becoming its downloaded copy (#220) is the same picture, so an
    /// undo must not bring the expiring link back. Whether the document changed.
    pub fn relink_image(&mut self, from: &str, to: &str) -> bool {
        fn walk(blocks: &mut [Block], from: &str, to: &str) -> bool {
            let mut hit = false;
            for b in blocks {
                hit |= walk(&mut b.children, from, to);
                match &mut b.kind {
                    BlockKind::Image { src, .. } if src == from => { *src = to.to_string(); hit = true; }
                    BlockKind::Table(t) => for cell in t.rows.iter_mut().flatten() { hit |= walk(&mut cell.blocks, from, to); },
                    _ => {}
                }
            }
            hit
        }
        let has = |doc: &Document| { let mut n = false; doc.for_each_block(|b| n |= matches!(&b.kind, BlockKind::Image { src, .. } if src == from)); n };
        for s in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            if has(&s.doc) { walk(&mut std::sync::Arc::make_mut(s).doc.blocks, from, to); }
        }
        let hit = walk(&mut self.doc.blocks, from, to);
        if hit { self.generation += 1; }
        hit
    }

    /// Links to files a move rewrote on disk (`Store::follow_moved_links`:
    /// `to` gives the new URL of one that changed), in the document and across
    /// the undo / redo history, outside the edit history, so neither writes the
    /// old path back. Whether the document changed.
    pub fn relink_files(&mut self, to: &dyn Fn(&str) -> Option<String>) -> bool {
        let has = |doc: &Document| doc.links().iter().any(|l| to(l).is_some());
        for s in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            if has(&s.doc) { std::sync::Arc::make_mut(s).doc.map_links(&mut |l| to(l)); }
        }
        let hit = self.doc.map_links(&mut |l| to(l));
        if hit { self.generation += 1; }
        hit
    }

    /// Every file source this editor can still bring back: the cover, images,
    /// attachments (inline ones too) and 数据表 files of the open document, and
    /// of the undo and redo snapshots behind it. The unused-asset sweep reads
    /// the disk, so without these a picture deleted a moment ago — still one
    /// Undo away — would be taken as unused (#237).
    pub fn asset_refs(&self) -> Vec<String> {
        fn take(doc: &Document, out: &mut Vec<String>) {
            out.extend(doc.cover.as_ref().map(|c| c.src.clone()));
            doc.for_each_block(|b| {
                match &b.kind {
                    BlockKind::Image { src, .. } | BlockKind::File(FileBlock { src, .. }) => out.push(src.clone()),
                    BlockKind::DataTable(t) => out.push(t.src.clone()),
                    _ => {}
                }
                out.extend(b.text.runs.iter().filter_map(|r| r.marks.inline.as_ref().and_then(Inline::file)).map(|f| f.src.clone()));
            });
        }
        let mut out = vec![];
        take(&self.doc, &mut out);
        for s in self.undo.iter().chain(self.redo.iter()) { take(&s.doc, &mut out); }
        out
    }

    pub fn break_coalescing(&mut self) {
        self.last_edit = None;
    }

    /// Opens an edit group (see `EditGroup`): the edits until `end_group` undo as one step.
    /// Nothing when one is open already.
    pub fn begin_group(&mut self) {
        if self.group.0.is_none() { self.group.0 = Some(false); self.last_edit = None; }
    }

    /// Closes the edit group; the next edit starts a step of its own.
    pub fn end_group(&mut self) {
        self.group.0 = None;
        self.last_edit = None;
    }

    fn push_undo(&mut self, s: Snapshot) {
        self.undo.push_back(std::sync::Arc::new(s));
        let mut total: usize = self.undo.iter().map(|s| s.bytes).sum();
        while self.undo.len() > UNDO_STEPS || (total > UNDO_BYTES && self.undo.len() > UNDO_MIN_STEPS) {
            let Some(old) = self.undo.pop_front() else { break };
            total -= old.bytes;
        }
    }

    pub fn receive_file_title(&mut self, title: &str) {
        if self.doc.title.text == title { return; }
        let rename = |doc: &mut Document, sel: &mut Selection| {
            doc.title = RichText::plain(title);
            for pos in [&mut sel.anchor, &mut sel.head] {
                if pos.block == TITLE {
                    pos.offset = title.grapheme_indices(true).map(|(i, _)| i).chain(std::iter::once(title.len()))
                        .take_while(|i| *i <= pos.offset).last().unwrap_or(0);
                }
            }
        };
        rename(&mut self.doc, &mut self.sel);
        for snapshot in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            let snapshot = std::sync::Arc::make_mut(snapshot);
            rename(&mut snapshot.doc, &mut snapshot.sel);
            snapshot.bytes = doc_bytes(&snapshot.doc);
        }
        self.last_edit = None; self.generation += 1;
    }

    pub fn undo(&mut self) -> bool {
        self.typed_in_equation = None;
        let Some(s) = self.undo.pop_back() else { return false };
        // An open group's step is gone (or redone): what it edits next records its own.
        if self.group.0.is_some() { self.group.0 = Some(false); }
        self.generation += 1;
        let mut doc = s.doc.clone();
        keep_outside_history(&self.doc, &mut doc);
        self.redo.push(std::sync::Arc::new(Snapshot::new(std::mem::replace(&mut self.doc, doc), self.sel)));
        self.sel = s.sel;
        self.block_sel = None;
        self.cell_sel = None;
        self.last_edit = None;
        self.dirty = true;
        self.unhide_selection();
        self.fix_selection();
        true
    }

    pub fn redo(&mut self) -> bool {
        self.typed_in_equation = None;
        let Some(s) = self.redo.pop() else { return false };
        if self.group.0.is_some() { self.group.0 = Some(false); }
        self.generation += 1;
        let mut doc = s.doc.clone();
        keep_outside_history(&self.doc, &mut doc);
        let back = Snapshot::new(std::mem::replace(&mut self.doc, doc), self.sel);
        self.push_undo(back);
        self.sel = s.sel;
        self.block_sel = None;
        self.cell_sel = None;
        self.last_edit = None;
        self.dirty = true;
        self.unhide_selection();
        self.fix_selection();
        true
    }

    /// Clamp the selection to existing blocks / valid char boundaries.
    /// A selection put back by undo / redo was taken with the folds of its time, but folds stay
    /// outside the history (`keep_outside_history`): an end a fold now hides goes, as a caret, to
    /// the end of the shown block just before it (the fold's own block), as `fix_selection_after_fold`
    /// does. Left alone, `fix_selection` would send it to the page's first block, out of its table.
    fn unhide_selection(&mut self) {
        let us = self.units();
        let shown = |id: BlockId| us.iter().any(|u| u.id == id);
        let Some(hidden) = [self.sel.head.block, self.sel.anchor.block].into_iter().find(|&id| !shown(id) && self.block(id).is_some()) else { return };
        let order = self.block_order(false);
        let Some(i) = order.iter().position(|&id| id == hidden) else { return };
        if let Some(&to) = order[..i].iter().rev().find(|&&id| shown(id)) {
            self.sel = Selection::caret(Pos::new(to, self.len_of(to)));
        }
    }

    pub fn fix_selection(&mut self) {
        let us = self.units();
        let fix = |core: &Core, p: Pos| -> Pos {
            match core.text_of(p.block) {
                Some(t) => {
                    let mut o = p.offset.min(t.len());
                    while !t.text.is_char_boundary(o) {
                        o -= 1;
                    }
                    Pos::new(p.block, o)
                }
                None if us.iter().any(|u| u.id == p.block) => Pos::new(p.block, 0),
                // A picture or other atomic block a fold hides is still there (`reveal_caret` shows it).
                None if core.block(p.block).is_some_and(|b| !b.kind.is_container() && !matches!(b.kind, BlockKind::Table(_))) => Pos::new(p.block, 0),
                None => Pos::new(us.get(1).map(|u| u.id).unwrap_or(TITLE), 0),
            }
        };
        self.sel = Selection { anchor: fix(self, self.sel.anchor), head: fix(self, self.sel.head) };
        // A text selection stays inside one table cell or outside tables (an undo can bring back
        // one that crossed: its blocks have moved since); then it is the caret where its head is.
        let scope = |id: BlockId| us.iter().find(|u| u.id == id).map(|u| u.scope);
        if self.cell_sel.is_none() && scope(self.sel.anchor.block) != scope(self.sel.head.block) {
            self.sel = Selection::caret(self.sel.head);
        }
    }

    // ---- primitive mutations (no checkpoint)

    fn ensure_non_empty(&mut self) {
        if self.doc.blocks.is_empty() {
            self.doc.blocks.push(Block::text(""));
        }
    }

    /// Remove a block; its children are lifted into its place.
    fn remove_lift(&mut self, id: BlockId) {
        let Some(p) = self.path(id) else { return };
        let Some((list, i)) = container_mut(&mut self.doc.blocks, &p) else { return };
        let b = list.remove(i);
        let kids = b.children;
        for (k, c) in kids.into_iter().enumerate() {
            list.insert(i + k, c);
        }
    }

    fn remove_subtree(&mut self, id: BlockId) -> Option<Block> {
        let p = self.path(id)?;
        let (list, i) = container_mut(&mut self.doc.blocks, &p)?;
        Some(list.remove(i))
    }

    pub fn insert_after(&mut self, id: BlockId, b: Block) {
        if id == TITLE {
            self.doc.blocks.insert(0, b);
            return;
        }
        let Some(p) = self.path(id) else { return };
        if let Some((list, i)) = container_mut(&mut self.doc.blocks, &p) {
            list.insert(i + 1, b);
        }
    }

    /// `blocks` in order right after `id` (at the top for the title).
    fn insert_all_after(&mut self, id: BlockId, blocks: Vec<Block>) {
        let mut anchor = id;
        for b in blocks {
            let next = b.id;
            self.insert_after(anchor, b);
            anchor = next;
        }
    }

    fn insert_before(&mut self, id: BlockId, b: Block) {
        let Some(p) = self.path(id) else { return };
        if let Some((list, i)) = container_mut(&mut self.doc.blocks, &p) {
            list.insert(i, b);
        }
    }

    /// Drop empty containers left behind after deletions/moves.
    fn normalize(&mut self) {
        fn walk(list: &mut Vec<Block>, in_cell: bool) {
            for b in list.iter_mut() {
                walk(&mut b.children, false);
                if let BlockKind::Table(t) = &mut b.kind {
                    for row in &mut t.rows {
                        for cell in row {
                            walk(&mut cell.blocks, true);
                            if cell.blocks.is_empty() && !cell.is_covered() {
                                cell.blocks.push(Block::text(""));
                            }
                        }
                    }
                }
                if matches!(b.kind, BlockKind::Grid) {
                    drop_empty_columns(&mut b.children);
                }
            }
            list.retain(|b| !(matches!(b.kind, BlockKind::Quote | BlockKind::Callout { .. }) && b.children.is_empty()));
            // A grid left with one column dissolves into its content.
            let mut i = 0;
            while i < list.len() {
                if matches!(list[i].kind, BlockKind::Grid) && list[i].children.len() <= 1 {
                    let g = list.remove(i);
                    let content: Vec<Block> = g.children.into_iter().flat_map(|c| c.children).collect();
                    let n = content.len();
                    list.splice(i..i, content);
                    i += n;
                } else {
                    i += 1;
                }
            }
            let _ = in_cell;
        }
        walk(&mut self.doc.blocks, false);
        self.ensure_non_empty();
    }

    /// Delete the current selection (if any). Returns the collapsed caret.
    fn delete_selection_inner(&mut self) -> Pos {
        let (s, e) = self.ordered();
        if s == e {
            return s;
        }
        if s.block == e.block {
            if let Some(t) = self.text_mut(s.block) {
                t.replace(s.offset..e.offset, &RichText::default());
            } else {
                // Atomic block selected on its own.
                return self.delete_atomic(s.block);
            }
            self.sel = Selection::caret(s);
            return s;
        }
        let us = self.units();
        let si = self.unit_index(&us, s.block).unwrap_or(0);
        let ei = self.unit_index(&us, e.block).unwrap_or(0);
        let start_unit = us[si];
        let end_unit = us[ei];
        // Tail of the end block survives and joins the start block.
        let tail = if end_unit.text {
            self.text_of(e.block).map(|t| t.slice(e.offset..t.len())).unwrap_or_default()
        } else {
            RichText::default()
        };
        let middle: Vec<BlockId> = us[si + 1..ei].iter().map(|u| u.id).collect();
        if start_unit.text {
            let tail = if self.is_code(s.block) { RichText::plain(tail.plain_text()) } else { tail };
            if let Some(t) = self.text_mut(s.block) {
                let len = t.len();
                t.replace(s.offset..len, &tail);
            }
            for id in middle.iter().rev() {
                self.remove_lift(*id);
            }
            if e.block != TITLE {
                // Children of the end block move under the start block when
                // it can hold them; otherwise they follow it.
                let kids = self.block_mut(e.block).map(|b| std::mem::take(&mut b.children)).unwrap_or_default();
                self.remove_lift(e.block);
                match self.block_mut(s.block) {
                    Some(b) if b.kind.nests() => {
                        let mut kids = kids;
                        kids.append(&mut b.children);
                        b.children = kids;
                    }
                    _ => self.insert_all_after(s.block, kids),
                }
            }
            self.normalize();
            self.sel = Selection::caret(s);
            s
        } else {
            // Selection starts on an atomic block: remove everything up to the end.
            for id in middle.iter().rev() {
                self.remove_lift(*id);
            }
            if end_unit.text {
                if let Some(t) = self.text_mut(e.block) {
                    t.replace(0..e.offset, &RichText::default());
                }
                self.remove_subtree(s.block);
                self.normalize();
                let p = Pos::new(e.block, 0);
                self.sel = Selection::caret(p);
                p
            } else {
                self.remove_subtree(e.block);
                self.delete_atomic(s.block)
            }
        }
    }

    /// Remove an atomic block, putting the caret on a neighbor (or a fresh paragraph).
    fn delete_atomic(&mut self, id: BlockId) -> Pos {
        let us = self.units();
        let i = self.unit_index(&us, id).unwrap_or(0);
        let p = self.path(id);
        let Some(p) = p else { return self.sel.head };
        let in_scope = us[i].scope;
        let next = us.get(i + 1).filter(|u| u.text && u.scope == in_scope).map(|u| u.id);
        let prev = us.get(i.wrapping_sub(1)).filter(|u| u.text && u.scope == in_scope && u.id != TITLE).map(|u| u.id);
        let (list, k) = container_mut(&mut self.doc.blocks, &p).unwrap();
        let pos = if let Some(n) = next.or(prev) {
            list.remove(k);
            if Some(n) == next { Pos::new(n, 0) } else { Pos::new(n, self.len_of(n)) }
        } else {
            let nb = Block::text("");
            let nid = nb.id;
            list[k] = nb;
            Pos::new(nid, 0)
        };
        self.normalize();
        self.sel = Selection::caret(pos);
        pos
    }

    // ---- public editing commands

    pub fn delete_selection(&mut self) {
        if !self.sel.is_collapsed() {
            self.checkpoint(EditKind::Other);
            self.delete_selection_inner();
        }
    }

    /// Insert text at the selection. `\n` in a text block is a soft break.
    pub fn insert_text(&mut self, s: &str) {
        self.checkpoint(EditKind::Typing);
        let mut p = self.delete_selection_inner();
        if self.text_of(p.block).is_none() {
            // Caret on an atomic block: typing goes into a new paragraph below.
            let b = Block::text("");
            let id = b.id;
            self.insert_after(p.block, b);
            p = Pos::new(id, 0);
        }
        let marks = match self.pending_marks.take() {
            Some(m) => m,
            None => self.text_of(p.block).map(|t| t.marks_at(p.offset)).unwrap_or_default(),
        };
        let marks = if self.is_code(p.block) || p.block == TITLE { Marks::default() } else { marks };
        if let Some(t) = self.text_mut(p.block) {
            t.insert_plain(p.offset, s, marks);
        }
        self.sel = Selection::caret(Pos::new(p.block, p.offset + s.len()));
    }

    /// Replace `range` in the caret block (IME / input handler path).
    pub fn replace_in_block(&mut self, id: BlockId, range: Range<usize>, s: &str) {
        self.checkpoint(EditKind::Typing);
        let marks = self.text_of(id).map(|t| t.marks_at(range.start)).unwrap_or_default();
        let marks = self.pending_marks.take().unwrap_or(marks);
        let marks = if self.is_code(id) || id == TITLE { Marks::default() } else { marks };
        if let Some(t) = self.text_mut(id) {
            let mut ins = RichText::default();
            ins.push(s, marks);
            t.replace(range.start..range.end.min(t.len()), &ins);
        }
        self.sel = Selection::caret(Pos::new(id, range.start + s.len()));
    }

    /// Insert an equation at the caret; returns its position.
    pub fn insert_equation(&mut self, src: &str) -> Option<Pos> {
        self.insert_object(InlineKind::Equation(src.to_string()))
    }

    /// The selected text as LaTeX source, if it can become an equation (#192):
    /// within one text block (not the title or a code block), not blank, and
    /// free of inline objects. Inline code and links are dropped.
    pub fn selection_equation_source(&self) -> Option<String> {
        let (s, e) = self.ordered();
        if s.block != e.block || s.offset >= e.offset || s.block == TITLE || self.is_code(s.block) {
            return None;
        }
        let part = self.text_of(s.block)?.slice(s.offset..e.offset);
        let src = part.plain_text();
        (!src.trim().is_empty() && part.runs.iter().all(|r| r.marks.inline.is_none())).then_some(src)
    }

    /// Turn the selected text into an inline equation with it as the source
    /// (one undo step); returns the equation's position.
    pub fn selection_to_equation(&mut self) -> Option<Pos> {
        let src = self.selection_equation_source()?;
        let (s, e) = self.ordered();
        let mut marks = self.text_of(s.block)?.slice(s.offset..e.offset).runs.first()?.marks.clone();
        marks.code = false;
        marks.link = None;
        marks.inline = Some(crate::docxml::to_inline(InlineKind::Equation(src)));
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let mut ins = RichText::default();
        ins.push(EQUATION, marks);
        self.text_mut(s.block)?.replace(s.offset..e.offset, &ins);
        self.sel = Selection::caret(Pos::new(s.block, s.offset + EQUATION.len()));
        Some(s)
    }

    /// Insert a 按钮 at the caret; returns its position.
    pub fn insert_button(&mut self, b: &InlineButton) -> Option<Pos> {
        self.insert_object(InlineKind::Button(b.clone()))
    }

    /// Insert a 日期提醒 at the caret; returns its position.
    pub fn insert_reminder(&mut self, r: &InlineReminder) -> Option<Pos> {
        self.insert_object(InlineKind::Reminder(*r))
    }

    /// @文档: an inline link to a local document.
    pub fn insert_doc_link(&mut self, l: &InlineDocLink) -> Option<Pos> {
        self.insert_object(InlineKind::DocLink(l.clone()))
    }

    fn insert_object(&mut self, kind: InlineKind) -> Option<Pos> {
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let p = self.delete_selection_inner();
        if self.is_code(p.block) || p.block == TITLE {
            return None;
        }
        let mut marks = self.text_of(p.block)?.marks_at(p.offset);
        marks.inline = Some(crate::docxml::to_inline(kind));
        let t = self.text_mut(p.block)?;
        let mut ins = RichText::default();
        ins.push(EQUATION, marks);
        t.replace(p.offset..p.offset, &ins);
        self.sel = Selection::caret(Pos::new(p.block, p.offset + EQUATION.len()));
        Some(p)
    }

    /// The inline object at `p`.
    pub fn object_at(&self, p: Pos) -> Option<&Inline> {
        let t = self.text_of(p.block)?;
        let (_, m) = t.spans().find(|(r, _)| r.start <= p.offset && p.offset < r.end)?;
        m.inline.as_ref()
    }

    /// Replace the object at `p` with one of `kind` (one undo step, except
    /// that an equation's live edits coalesce).
    fn set_object(&mut self, p: Pos, kind: InlineKind) {
        let obj = crate::docxml::to_inline(kind);
        if self.object_at(p).is_none_or(|old| old.kind == obj.kind) {
            return;
        }
        let keep = self.sel;
        self.sel = Selection::caret(p);
        if matches!(obj.kind, InlineKind::Equation(_)) {
            self.checkpoint(EditKind::Equation);
        } else {
            self.checkpoint(EditKind::Other);
            self.break_coalescing();
        }
        self.sel = keep;
        if let Some(t) = self.text_mut(p.block) {
            t.update_marks(p.offset..p.offset + EQUATION.len(), |m| m.inline = Some(obj.clone()));
        }
    }

    pub fn footnote_at(&self, p: Pos) -> Option<String> {
        self.object_at(p)?.footnote().map(str::to_string)
    }

    /// The line defining footnote `id` (`[^id]: …`), the first in reading order.
    pub fn footnote_def(&self, id: &str) -> Option<BlockId> {
        // Folded sections too (`units` skips them): the jump unfolds them.
        fn find(list: &[Block], id: &str) -> Option<BlockId> {
            list.iter().find_map(|b| if crate::paste::footnote_def(&b.text.text) == Some(id) { Some(b.id) } else { find(&b.children, id) })
        }
        find(&self.doc.blocks, id)
    }

    pub fn doc_link_at(&self, p: Pos) -> Option<InlineDocLink> {
        self.object_at(p)?.doc_link().cloned()
    }

    /// The LaTeX source of the equation at `p`.
    pub fn equation_source(&self, p: Pos) -> Option<String> {
        self.object_at(p)?.equation().map(str::to_string)
    }

    /// Replace the source of the equation at `p` (its editor's live updates
    /// coalesce into one undo step).
    pub fn set_equation_source(&mut self, p: Pos, src: &str) {
        if self.equation_source(p).is_some() {
            self.set_object(p, InlineKind::Equation(src.to_string()));
        }
    }

    /// The 按钮 at `p`.
    pub fn button_at(&self, p: Pos) -> Option<InlineButton> {
        self.object_at(p)?.button().cloned()
    }

    /// Replace the 按钮 at `p` (one undo step).
    pub fn set_button(&mut self, p: Pos, b: &InlineButton) {
        if self.button_at(p).is_some() {
            self.set_object(p, InlineKind::Button(b.clone()));
        }
    }

    /// 属性: the document's front matter becomes `yaml` (`props::set` and kin
    /// write it), one undo step; the caret stays where it is.
    pub fn set_props(&mut self, yaml: String) {
        if self.doc.props.as_deref().unwrap_or("") == yaml { return }
        self.checkpoint(EditKind::Other);
        self.doc.props = Some(yaml);
    }

    /// The 日期提醒 at `p`.
    pub fn reminder_at(&self, p: Pos) -> Option<InlineReminder> {
        self.object_at(p)?.reminder().copied()
    }

    /// Replace the 日期提醒 at `p` (one undo step).
    pub fn set_reminder(&mut self, p: Pos, r: &InlineReminder) {
        if self.reminder_at(p).is_some() {
            self.set_object(p, InlineKind::Reminder(*r));
        }
    }

    /// The inline attachment (文本视图) at `p`.
    pub fn file_at(&self, p: Pos) -> Option<FileBlock> {
        self.object_at(p)?.file().cloned()
    }

    /// 卡片视图 / 预览视图 of an attachment block.
    pub fn set_file_view(&mut self, id: BlockId, view: crate::model::FileView) {
        if !matches!(self.kind_of(id), Some(BlockKind::File(f)) if f.view != view) {
            return;
        }
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        if let Some(BlockKind::File(f)) = self.block_mut(id).map(|b| &mut b.kind) {
            f.view = view;
        }
    }

    /// 画板: block `id`'s scene replaced (the full-window board closed with
    /// changes), as one undo step. False when nothing changed.
    /// `join`: the open board saving as it's edited — every change after
    /// the session's first joins its undo step.
    pub fn set_board(&mut self, id: BlockId, bd: crate::whiteboard::Board, join: bool) -> bool {
        if !matches!(self.kind_of(id), Some(BlockKind::Board(b)) if **b != bd) {
            return false;
        }
        if join {
            self.generation += 1;
            self.redo.clear();
            self.dirty = true;
        } else {
            self.checkpoint(EditKind::Other);
            self.break_coalescing();
        }
        if let Some(b) = self.block_mut(id) {
            b.kind = BlockKind::Board(std::sync::Arc::new(bd));
        }
        true
    }

    /// 数据表: which table and view block `id` shows, and its height. False when nothing changed.
    pub fn set_table_ref(&mut self, id: BlockId, t: crate::table::TableRef) -> bool {
        if !matches!(self.kind_of(id), Some(BlockKind::DataTable(old)) if *old != t) { return false; }
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        if let Some(b) = self.block_mut(id) { b.kind = BlockKind::DataTable(t); }
        true
    }

    /// 文本视图: the block becomes a paragraph holding the attachment
    /// inline (same alignment); the caret lands after it.
    pub fn file_to_inline(&mut self, id: BlockId) {
        let Some(BlockKind::File(f)) = self.kind_of(id).cloned() else { return };
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let Some(b) = self.block_mut(id) else { return };
        let mut marks = crate::model::Marks::default();
        marks.inline = Some(crate::docxml::to_inline(InlineKind::File(f)));
        let mut t = RichText::default();
        t.push(EQUATION, marks);
        b.kind = BlockKind::Text;
        b.text = t;
        self.block_sel = None;
        self.sel = Selection::caret(Pos::new(id, EQUATION.len()));
    }

    /// 卡片视图 / 预览视图 of an inline attachment: it moves out of its
    /// paragraph into a block right after it (taking the paragraph's place
    /// when nothing else is left in it).
    pub fn inline_to_file(&mut self, p: Pos, view: crate::model::FileView) -> Option<BlockId> {
        let mut f = self.file_at(p)?;
        f.view = view;
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let t = self.text_mut(p.block)?;
        t.replace(p.offset..p.offset + EQUATION.len(), &RichText::default());
        let b = self.block(p.block)?;
        let empty = matches!(b.kind, BlockKind::Text) && b.text.is_empty() && b.children.is_empty();
        let id = if empty {
            let b = self.block_mut(p.block)?;
            b.kind = BlockKind::File(f);
            b.id
        } else {
            let nb = Block::new(BlockKind::File(f), RichText::default());
            let id = nb.id;
            self.insert_after(p.block, nb);
            id
        };
        self.block_sel = None;
        self.sel = Selection::caret(Pos::new(id, 0));
        Some(id)
    }

    /// Insert `blocks` in a row like `insert_block` (one undo step); the
    /// last one's id.
    pub fn insert_blocks(&mut self, mut blocks: Vec<Block>) -> Option<BlockId> {
        self.pasted_comments(&mut blocks);
        let mut it = blocks.into_iter();
        let mut last = self.insert_block(it.next()?);
        for b in it {
            let id = b.id;
            self.insert_after(last, b);
            last = id;
        }
        Some(last)
    }

    pub fn is_code(&self, id: BlockId) -> bool {
        self.block(id).is_some_and(|b| matches!(b.kind, BlockKind::Code { .. }))
    }

    pub fn kind_of(&self, id: BlockId) -> Option<&BlockKind> {
        self.block(id).map(|b| &b.kind)
    }

    /// Enter.
    pub fn enter(&mut self) {
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let p = self.delete_selection_inner();
        if p.block == TITLE {
            // Enter in the title moves into the body, splitting the title text.
            let tail = self.doc.title.split_off(p.offset);
            let first = self.doc.blocks.first().map(|b| b.id);
            let first_empty = self.doc.blocks.first().is_some_and(|b| matches!(b.kind, BlockKind::Text) && b.text.is_empty() && b.children.is_empty());
            if tail.is_empty() && first_empty {
                self.sel = Selection::caret(Pos::new(first.unwrap(), 0));
            } else {
                let b = Block::new(BlockKind::Text, tail);
                let id = b.id;
                self.doc.blocks.insert(0, b);
                self.sel = Selection::caret(Pos::new(id, 0));
            }
            return;
        }
        let Some(block) = self.block(p.block).cloned() else {
            // Atomic: add a paragraph after it.
            let b = Block::text("");
            let id = b.id;
            self.insert_after(p.block, b);
            self.sel = Selection::caret(Pos::new(id, 0));
            return;
        };
        if !block.kind.has_text() {
            let b = Block::text("");
            let id = b.id;
            self.insert_after(p.block, b);
            self.sel = Selection::caret(Pos::new(id, 0));
            return;
        }
        if let BlockKind::Code { .. } = block.kind {
            // The new line keeps the current line's indentation.
            let before = &block.text.text[..p.offset];
            let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
            let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let ins = format!("\n{indent}");
            self.text_mut(p.block).unwrap().insert_plain(p.offset, &ins, Marks::default());
            self.sel = Selection::caret(Pos::new(p.block, p.offset + ins.len()));
            return;
        }
        let empty = block.text.is_empty();
        // Empty list item / todo: outdent if nested, otherwise turn into text.
        if empty && block.kind.is_list() {
            if self.parent_is_text_block(p.block) {
                self.outdent_one(p.block);
            } else {
                self.block_mut(p.block).unwrap().kind = BlockKind::Text;
            }
            self.sel = Selection::caret(Pos::new(p.block, 0));
            return;
        }
        // Empty last paragraph inside a quote/callout exits the container.
        if empty && matches!(block.kind, BlockKind::Text) && block.children.is_empty() {
            if let Some(parent) = self.parent_of(p.block).cloned()
                && matches!(parent.kind, BlockKind::Quote | BlockKind::Callout { .. })
                && parent.children.last().map(|c| c.id) == Some(p.block)
                && parent.children.len() > 1
            {
                let b = self.remove_subtree(p.block).unwrap();
                self.insert_after(parent.id, b);
                self.sel = Selection::caret(Pos::new(p.block, 0));
                return;
            }
            if self.parent_is_text_block(p.block) {
                self.outdent_one(p.block);
                self.sel = Selection::caret(Pos::new(p.block, 0));
                return;
            }
        }
        let new_kind = match &block.kind {
            // Below a folded heading's section a paragraph would still be in
            // it, hidden; a heading of the same level ends the section.
            BlockKind::Heading { level, .. } if block.folded => BlockKind::Heading { level: *level, seq_auto: false },
            BlockKind::Heading { .. } => BlockKind::Text,
            BlockKind::Ordered { .. } => BlockKind::Ordered { seq: None },
            BlockKind::Todo { .. } => BlockKind::Todo { done: false },
            k => k.clone(),
        };
        if p.offset == 0 && !empty {
            // Caret at start: push an empty block of the same kind above.
            let kind = match &block.kind {
                BlockKind::Heading { .. } => BlockKind::Text,
                _ => new_kind,
            };
            let mut nb = Block::new(kind, RichText::default());
            nb.align = block.align;
            self.insert_before(p.block, nb);
            self.sel = Selection::caret(Pos::new(p.block, 0));
            return;
        }
        let tail = self.text_mut(p.block).unwrap().split_off(p.offset);
        let mut nb = Block::new(
            if tail.is_empty() { new_kind } else { block.kind.clone().reset_for_split() },
            tail,
        );
        nb.align = block.align;
        if !nb.text.is_empty() {
            nb.bg = block.bg.clone();
        }
        // A first-line indent goes on with the paragraph (#625): the new one
        // starts indented too, the caret after it.
        let indent = matches!(nb.kind, BlockKind::Text)
            && block.text.text.starts_with(PARA_INDENT)
            && p.offset >= PARA_INDENT.len()
            && !nb.text.text.starts_with(PARA_INDENT);
        if indent {
            nb.text.insert_plain(0, PARA_INDENT, Marks::default());
        }
        let nid = nb.id;
        let has_kids = !block.children.is_empty() && !block.folded;
        if has_kids {
            // New item becomes the first child, like an outliner.
            self.block_mut(p.block).unwrap().children.insert(0, nb);
        } else {
            // A folded heading keeps its section: the new block goes below it.
            let after = self.fold_end(p.block);
            self.insert_after(after, nb);
        }
        self.sel = Selection::caret(Pos::new(nid, if indent { PARA_INDENT.len() } else { 0 }));
    }

    fn parent_is_text_block(&self, id: BlockId) -> bool {
        self.parent_of(id).is_some_and(|p| p.kind.has_text())
    }

    /// Backspace.
    pub fn backspace(&mut self) {
        if !self.sel.is_collapsed() {
            self.checkpoint(EditKind::Delete);
            self.delete_selection_inner();
            return;
        }
        let p = self.sel.head;
        if p.offset > 0 {
            self.checkpoint(EditKind::Delete);
            let t = self.text_mut(p.block).unwrap();
            let start = prev_grapheme(&t.text, p.offset);
            t.replace(start..p.offset, &RichText::default());
            self.sel = Selection::caret(Pos::new(p.block, start));
            return;
        }
        if p.block == TITLE {
            return;
        }
        let Some(block) = self.block(p.block).cloned() else {
            self.checkpoint(EditKind::Other);
            self.delete_atomic(p.block);
            return;
        };
        if !block.kind.has_text() {
            self.checkpoint(EditKind::Other);
            self.delete_atomic(p.block);
            return;
        }
        // Unless 退格键回到标题 is on, a plain paragraph opening the body never
        // merges into the title and the caret stays in the body (an empty one
        // goes when text follows).
        if !self.backspace_to_title && matches!(block.kind, BlockKind::Text) && !self.parent_is_text_block(p.block) && !self.first_in_quote(p.block) {
            let us = self.units();
            if let Some(i) = self.unit_index(&us, p.block)
                && i > 0
                && us[i - 1].id == TITLE
                && us[i].scope.is_none()
            {
                if block.text.is_empty()
                    && block.children.is_empty()
                    && let Some(next) = us.get(i + 1).filter(|u| u.text && u.scope == us[i].scope && u.id != TITLE)
                {
                    let next = next.id;
                    self.checkpoint(EditKind::Other);
                    self.break_coalescing();
                    self.remove_subtree(p.block);
                    self.normalize();
                    self.sel = Selection::caret(Pos::new(next, 0));
                }
                return;
            }
        }
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        match block.kind {
            BlockKind::Text => {}
            BlockKind::Code { .. } => {
                if block.text.is_empty() {
                    self.block_mut(p.block).unwrap().kind = BlockKind::Text;
                }
                return;
            }
            _ => {
                // Non-text block at offset 0 first degrades to a paragraph.
                let b = self.block_mut(p.block).unwrap();
                b.kind = BlockKind::Text;
                return;
            }
        }
        // Indented paragraph: outdent.
        if self.parent_is_text_block(p.block) {
            self.outdent_one(p.block);
            return;
        }
        // First paragraph in a quote/callout: lift it out.
        if self.first_in_quote(p.block) {
            let parent = self.parent_of(p.block).unwrap().id;
            let b = self.remove_subtree(p.block).unwrap();
            self.insert_before(parent, b);
            self.normalize();
            return;
        }
        self.merge_into_previous(p.block);
    }

    fn first_in_quote(&self, id: BlockId) -> bool {
        self.parent_of(id).is_some_and(|q| matches!(q.kind, BlockKind::Quote | BlockKind::Callout { .. }) && q.children.first().map(|c| c.id) == Some(id))
    }

    fn merge_into_previous(&mut self, id: BlockId) {
        let us = self.units();
        let Some(i) = self.unit_index(&us, id) else { return };
        if i == 0 {
            return;
        }
        let cur = us[i];
        let prev = us[i - 1];
        // Backspace never leaves a cell. An empty first line goes
        // when a paragraph follows it in the cell, which takes the caret.
        // Once the cell is empty the table gets selected, so holding
        // Backspace inside it ends up removing the table.
        if let Some(mut p) = self.path(id)
            && let Some(&Seg::Cell(r, c, 0)) = p.last()
        {
            if self.len_of(id) == 0 && self.block(id).is_some_and(|b| b.children.is_empty() && matches!(b.kind, BlockKind::Text)) {
                let table = self.table_scope_at(&p);
                *p.last_mut().unwrap() = Seg::Cell(r, c, 1);
                match block_at(&self.doc.blocks, &p).map(|b| (b.id, b.kind.has_text())) {
                    Some((next, true)) => {
                        self.remove_subtree(id);
                        self.normalize();
                        self.sel = Selection::caret(Pos::new(next, 0));
                    }
                    Some(_) => {}
                    None => {
                        if let Some(t) = table {
                            self.select_block(t);
                        }
                    }
                }
            }
            return;
        }
        if prev.scope != cur.scope {
            // Previous unit is a cell of a table right before this block:
            // an empty paragraph disappears, then the table gets selected so
            // the next Backspace removes it.
            if let Some(t) = self.enclosing_table_in(prev.id, cur.scope) {
                if self.len_of(id) == 0 && self.block(id).is_some_and(|b| b.children.is_empty() && matches!(b.kind, BlockKind::Text)) {
                    self.remove_subtree(id);
                    self.normalize();
                    self.sel = Selection::caret(Pos::new(prev.id, self.len_of(prev.id)));
                } else {
                    self.sel = Selection::caret(Pos::new(id, 0));
                }
                self.select_block(t);
            }
            return;
        }
        if !prev.text {
            // Previous is atomic (divider, image...): an empty paragraph just
            // disappears, otherwise the atomic block is removed.
            if self.len_of(id) == 0 && self.block(id).is_some_and(|b| b.children.is_empty()) {
                self.remove_subtree(id);
                self.normalize();
                self.sel = Selection::caret(Pos::new(prev.id, 0));
            } else {
                self.remove_subtree(prev.id);
                self.normalize();
                self.sel = Selection::caret(Pos::new(id, 0));
            }
            return;
        }
        if self.is_code(prev.id) {
            // Don't merge text into code; just move the caret.
            self.sel = Selection::caret(Pos::new(prev.id, self.len_of(prev.id)));
            return;
        }
        let text = self.text_of(id).cloned().unwrap_or_default();
        let kids = self.block_mut(id).map(|b| std::mem::take(&mut b.children)).unwrap_or_default();
        let at = self.len_of(prev.id);
        self.text_mut(prev.id).unwrap().append(&text);
        self.remove_subtree(id);
        match self.block_mut(prev.id) {
            Some(pb) if pb.kind.nests() => pb.children.extend(kids),
            _ => self.insert_all_after(prev.id, kids),
        }
        self.normalize();
        self.sel = Selection::caret(Pos::new(prev.id, at));
    }

    /// Forward delete.
    pub fn delete_forward(&mut self) {
        if !self.sel.is_collapsed() {
            self.checkpoint(EditKind::Delete);
            self.delete_selection_inner();
            return;
        }
        let p = self.sel.head;
        let Some(len) = self.text_of(p.block).map(|t| t.len()) else {
            self.checkpoint(EditKind::Other);
            self.delete_atomic(p.block);
            return;
        };
        if p.offset < len {
            self.checkpoint(EditKind::Delete);
            let t = self.text_mut(p.block).unwrap();
            let end = next_grapheme(&t.text, p.offset);
            t.replace(p.offset..end, &RichText::default());
            return;
        }
        let us = self.units();
        let Some(i) = self.unit_index(&us, p.block) else { return };
        let Some(next) = us.get(i + 1).copied() else { return };
        if next.scope != us[i].scope {
            // A table follows: select it, so the next Delete removes it.
            if let Some(t) = self.enclosing_table_in(next.id, us[i].scope) {
                self.checkpoint(EditKind::Other);
                if p.block != TITLE
                    && len == 0
                    && self.block(p.block).is_some_and(|b| b.children.is_empty() && matches!(b.kind, BlockKind::Text))
                {
                    self.remove_subtree(p.block);
                    self.normalize();
                    self.sel = Selection::caret(Pos::new(next.id, 0));
                }
                self.select_block(t);
            }
            return;
        }
        // Nor does Delete pull the next cell in.
        if self.path(next.id).is_some_and(|q| matches!(q.last(), Some(Seg::Cell(_, _, 0)))) {
            return;
        }
        self.checkpoint(EditKind::Other);
        if !next.text {
            self.remove_subtree(next.id);
            self.normalize();
            self.sel = Selection::caret(p);
            return;
        }
        if self.is_code(next.id) || self.is_code(p.block) {
            return;
        }
        self.merge_into_previous(next.id);
        self.sel = Selection::caret(p);
    }

    /// Delete to start of the visual line is GUI-dependent; this deletes to block start.
    pub fn delete_to_start(&mut self) {
        let p = self.sel.head;
        if self.sel.is_collapsed() && p.offset > 0 {
            self.sel.anchor = Pos::new(p.block, 0);
        }
        self.backspace();
    }

    pub fn delete_word_back(&mut self) {
        let p = self.sel.head;
        if self.sel.is_collapsed() && p.offset > 0 {
            let t = &self.text_of(p.block).unwrap().text;
            self.sel.anchor = Pos::new(p.block, prev_word(t, p.offset));
        }
        self.backspace();
    }

    // ---- indentation

    /// Blocks touched by the selection that are "top-most" (no ancestor also selected).
    pub fn selected_blocks(&self) -> Vec<BlockId> {
        if self.block_sel.is_some() {
            return self.block_sel_ids();
        }
        if self.cell_sel.is_some() {
            return self.cell_blocks();
        }
        let us = self.units();
        let (s, e) = self.ordered_in(&us);
        let si = self.unit_index(&us, s.block).unwrap_or(0);
        let ei = self.unit_index(&us, e.block).unwrap_or(0);
        let ids: Vec<BlockId> = us[si..=ei].iter().map(|u| u.id).filter(|id| *id != TITLE).collect();
        self.topmost_in(&ids, &path_index(&self.doc.blocks))
    }

    pub fn indent(&mut self) {
        let ids = self.selected_blocks();
        if ids.is_empty() {
            return;
        }
        self.checkpoint(EditKind::Other);
        for id in ids {
            self.indent_one(id);
        }
    }

    /// Whether Tab would nest `id` under its previous sibling.
    pub fn can_indent(&self, id: BlockId) -> bool {
        let Some(p) = self.path(id) else { return false };
        let i = seg_index(*p.last().unwrap());
        if i == 0 {
            return false;
        }
        let mut prev_path = p.clone();
        *prev_path.last_mut().unwrap() = with_index(*p.last().unwrap(), i - 1);
        let Some(prev) = block_at(&self.doc.blocks, &prev_path) else { return false };
        let can_parent = prev.kind.nests();
        let me = block_at(&self.doc.blocks, &p).unwrap();
        can_parent && !matches!(me.kind, BlockKind::Column { .. }) && nest_depth(&p) < MAX_NEST_DEPTH
    }

    /// Whether Shift+Tab would lift `id` out of its parent.
    pub fn can_outdent(&self, id: BlockId) -> bool {
        let Some(p) = self.path(id) else { return false };
        let Some(pp) = parent_path(&p) else { return false };
        let Some(parent) = block_at(&self.doc.blocks, pp) else { return false };
        parent.kind.has_text() && !matches!(p.last(), Some(Seg::Cell(..)))
    }

    fn indent_one(&mut self, id: BlockId) -> bool {
        let Some(p) = self.path(id) else { return false };
        let i = seg_index(*p.last().unwrap());
        if i == 0 {
            return false;
        }
        let mut prev_path = p.clone();
        *prev_path.last_mut().unwrap() = with_index(*p.last().unwrap(), i - 1);
        let Some(prev) = block_at(&self.doc.blocks, &prev_path) else { return false };
        // Nestable parents: text, headings and the list kinds.
        let can_parent = matches!(
            prev.kind,
            BlockKind::Text
                | BlockKind::Heading { .. }
                | BlockKind::Bullet
                | BlockKind::Ordered { .. }
                | BlockKind::Todo { .. }
        );
        let me = block_at(&self.doc.blocks, &p).unwrap();
        if !can_parent || matches!(me.kind, BlockKind::Column { .. }) || nest_depth(&p) >= MAX_NEST_DEPTH {
            return false;
        }
        let b = self.remove_subtree(id).unwrap();
        let prev = block_at_mut(&mut self.doc.blocks, &prev_path).unwrap();
        prev.children.push(b);
        true
    }

    pub fn outdent(&mut self) {
        let ids = self.selected_blocks();
        if ids.is_empty() {
            return;
        }
        self.checkpoint(EditKind::Other);
        for id in ids.into_iter().rev() {
            self.outdent_one(id);
        }
    }

    /// Move a nested block after its parent; following siblings become its children.
    fn outdent_one(&mut self, id: BlockId) -> bool {
        let Some(p) = self.path(id) else { return false };
        let Some(pp) = parent_path(&p) else { return false };
        let Some(parent) = block_at(&self.doc.blocks, pp) else { return false };
        if !parent.kind.has_text() || matches!(p.last(), Some(Seg::Cell(..))) {
            return false;
        }
        let parent_id = parent.id;
        let i = seg_index(*p.last().unwrap());
        let pb = block_at_mut(&mut self.doc.blocks, pp).unwrap();
        let mut b = pb.children.remove(i);
        let following: Vec<Block> = pb.children.drain(i..).collect();
        // They stay below it: as its children, or after it when it can't hold any (code).
        let id = b.id;
        if b.kind.nests() {
            b.children.extend(following);
            self.insert_after(parent_id, b);
        } else {
            self.insert_after(parent_id, b);
            self.insert_all_after(id, following);
        }
        true
    }

    /// Whether 全文首行缩进 indents a paragraph (two full-width spaces): a
    /// plain paragraph outside table cells, quotes, callouts and list items.
    pub fn para_indent_scope(&self, id: BlockId) -> bool {
        if id == TITLE || !matches!(self.kind_of(id), Some(BlockKind::Text)) || self.is_in_table(id) {
            return false;
        }
        let Some(p) = self.path(id) else { return false };
        (1..p.len()).all(|n| {
            block_at(&self.doc.blocks, &p[..n]).is_some_and(|b| {
                !matches!(b.kind, BlockKind::Quote | BlockKind::Callout { .. }) && !b.kind.is_list()
            })
        })
    }

    /// How many plain paragraphs the 全文首行缩进 action applies to.
    pub fn para_indent_count(&self) -> usize {
        let mut n = 0;
        self.doc.for_each_block(|b| {
            if matches!(b.kind, BlockKind::Text) && !b.text.text.is_empty() && self.para_indent_scope(b.id) {
                n += 1;
            }
        });
        n
    }

    /// 全文首行缩进: every plain paragraph outside table cells, quotes,
    /// callouts and lists gets the first-line indent once, as one undo step;
    /// returns how many changed. An empty paragraph has no first line to
    /// indent and keeps its place.
    pub fn indent_all_paragraphs(&mut self) -> usize {
        let mut ids = vec![];
        self.doc.for_each_block(|b| {
            if matches!(b.kind, BlockKind::Text) && !b.text.text.is_empty() && self.para_indent_scope(b.id) {
                ids.push(b.id);
            }
        });
        let todo: Vec<BlockId> = ids
            .into_iter()
            .filter(|id| self.text_of(*id).is_some_and(|t| !t.text.starts_with(PARA_INDENT)))
            .collect();
        if todo.is_empty() {
            return 0;
        }
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        for id in &todo {
            let Some(marks) = self.text_of(*id).map(|t| t.marks_at(0)) else { continue };
            if let Some(text) = self.text_mut(*id) {
                text.insert_plain(0, PARA_INDENT, marks);
            }
        }
        // The indent moves the characters after it right; keep the selection on
        // its own characters (the fuzz test caught it going off the text).
        for p in [&mut self.sel.anchor, &mut self.sel.head] {
            if todo.contains(&p.block) && p.offset > 0 {
                p.offset += PARA_INDENT.len();
            }
        }
        todo.len()
    }

    /// Numbering is scoped to siblings, including lists inside cells and containers.
    pub fn ordered_number_options(&self, id: BlockId) -> Option<(u32, Option<u32>)> {
        let path = self.path(id)?;
        let (list, i) = siblings_at(&self.doc.blocks, &path)?;
        if !matches!(list[i].kind, BlockKind::Ordered { .. }) { return None }
        let previous = (0..i).rev().find(|j| matches!(list[*j].kind, BlockKind::Ordered { .. }));
        Some((ordered_number(list, i), previous.map(|j| ordered_number(list, j).saturating_add(1))))
    }

    pub fn set_ordered_number(&mut self, id: BlockId, value: u32, continue_previous: bool) {
        if value == 0 || self.ordered_number_options(id).is_none() { return }
        let seq = if continue_previous {
            let Some(path) = self.path(id) else { return };
            let Some((list, i)) = siblings_at(&self.doc.blocks, &path) else { return };
            if i > 0 && matches!(list[i - 1].kind, BlockKind::Ordered { .. }) { None } else { Some(value) }
        } else { Some(value) };
        self.checkpoint(EditKind::Other);
        if let Some(b) = self.block_mut(id) { b.kind = BlockKind::Ordered { seq }; }
        self.break_coalescing();
    }

    // ---- block kind changes

    pub fn turn_into(&mut self, ids: &[BlockId], kind: BlockKind) {
        let ids: Vec<BlockId> = ids.iter().copied().filter(|id| *id != TITLE).collect();
        if ids.is_empty() {
            return;
        }
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        if matches!(kind, BlockKind::Quote | BlockKind::Callout { .. }) {
            self.wrap_blocks(&ids, kind);
        } else {
            for id in &ids {
                self.turn_one(*id, kind.clone());
            }
        }
        self.normalize();
        self.fix_selection();
    }

    /// Keyboard turn-into toggles: when every target already has the kind,
    /// it goes back to plain text (or leaves the quote).
    pub fn toggle_turn_into(&mut self, ids: &[BlockId], kind: BlockKind) {
        let same = |k: &BlockKind| match (k, &kind) {
            (BlockKind::Heading { level: a, .. }, BlockKind::Heading { level: b, .. }) => a == b,
            (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
        };
        let already = !ids.is_empty()
            && ids.iter().all(|id| match kind {
                BlockKind::Quote => self.parent_of(*id).is_some_and(|p| matches!(p.kind, BlockKind::Quote)),
                _ => self.kind_of(*id).is_some_and(same),
            });
        if !already {
            self.turn_into(ids, kind);
        } else if matches!(kind, BlockKind::Quote) {
            self.checkpoint(EditKind::Other);
            for id in ids {
                self.lift_out_of_container(*id);
            }
            self.normalize();
            self.fix_selection();
        } else {
            self.turn_into(ids, BlockKind::Text);
        }
    }

    /// Move a container's children out in place of it.
    pub fn unwrap_container(&mut self, children: &[BlockId]) {
        self.checkpoint(EditKind::Other);
        for c in children {
            self.lift_out_of_container(*c);
        }
        self.normalize();
        self.fix_selection();
    }

    /// Wrap runs of adjacent sibling blocks into one quote / callout each.
    fn wrap_blocks(&mut self, ids: &[BlockId], kind: BlockKind) {
        let disc = std::mem::discriminant(&kind);
        // Blocks already inside the same kind of container stay put.
        let ids: Vec<BlockId> = ids
            .iter()
            .copied()
            .filter(|id| !self.parent_of(*id).is_some_and(|p| std::mem::discriminant(&p.kind) == disc))
            .filter(|id| !(disc == std::mem::discriminant(&BlockKind::Quote) && self.kind_of(*id).is_some_and(|k| matches!(k, BlockKind::Quote | BlockKind::Table(_)))))
            .collect();
        let mut groups: Vec<Vec<BlockId>> = vec![];
        let mut last: Option<Path> = None;
        for id in ids {
            let Some(p) = self.path(id) else { continue };
            let adjacent = last.as_ref().is_some_and(|l| {
                l.len() == p.len()
                    && l[..l.len() - 1] == p[..p.len() - 1]
                    // (the next in the same list: a table's next cell is another)
                    && with_index(*l.last().unwrap(), seg_index(*l.last().unwrap()) + 1) == *p.last().unwrap()
            });
            if adjacent {
                groups.last_mut().unwrap().push(id);
            } else {
                groups.push(vec![id]);
            }
            last = Some(p);
        }
        for g in groups {
            let p = self.path(g[0]).unwrap();
            let (list, i) = container_mut(&mut self.doc.blocks, &p).unwrap();
            let inner: Vec<Block> = list.drain(i..i + g.len()).collect();
            list.insert(i, Block::new(kind.clone(), RichText::default()).with_children(inner));
        }
    }

    /// Move a block out of its quote / callout, splitting the container when
    /// the block sits in the middle.
    fn lift_out_of_container(&mut self, id: BlockId) {
        let Some(parent) = self.parent_of(id).cloned() else { return };
        if !matches!(parent.kind, BlockKind::Quote | BlockKind::Callout { .. }) {
            return;
        }
        let i = parent.children.iter().position(|c| c.id == id).unwrap();
        let pp = self.path(parent.id).unwrap();
        let (list, k) = container_mut(&mut self.doc.blocks, &pp).unwrap();
        let mut before = list.remove(k);
        let kind = before.kind.clone();
        let mut after_kids = before.children.split_off(i);
        let me = after_kids.remove(0);
        let mut at = k;
        if !before.children.is_empty() {
            list.insert(at, before);
            at += 1;
        }
        list.insert(at, me);
        if !after_kids.is_empty() {
            let mut rest = Block::new(kind, RichText::default());
            rest.children = after_kids;
            list.insert(at + 1, rest);
        }
    }

    fn turn_one(&mut self, id: BlockId, kind: BlockKind) {
        if id == TITLE {
            return;
        }
        match kind {
            BlockKind::Quote | BlockKind::Callout { .. } => {
                // Already inside such a container? Then nothing to do.
                if self.parent_of(id).is_some_and(|p| std::mem::discriminant(&p.kind) == std::mem::discriminant(&kind)) {
                    return;
                }
                let Some(p) = self.path(id) else { return };
                let (list, i) = container_mut(&mut self.doc.blocks, &p).unwrap();
                let inner = list.remove(i);
                let wrapper = Block::new(kind, RichText::default()).with_children(vec![inner]);
                list.insert(i, wrapper);
            }
            k => {
                // Turning a block inside a quote/callout into plain text keeps it there.
                let Some(b) = self.block_mut(id) else { return };
                if !b.kind.has_text() {
                    return;
                }
                let anchors = crate::comments::ids_on(b);
                let to_code = matches!(k, BlockKind::Code { .. }) && !matches!(b.kind, BlockKind::Code { .. });
                if let BlockKind::Code { .. } = k {
                    b.text = RichText::plain(b.text.plain_text());
                }
                // A folded heading hides its section, a code block its code, any other fold just the
                // children: drop the fold rather than hide or reveal something else.
                if matches!(b.kind, BlockKind::Heading { .. }) != matches!(k, BlockKind::Heading { .. })
                    || matches!(b.kind, BlockKind::Code { .. }) != matches!(k, BlockKind::Code { .. })
                {
                    b.folded = false;
                }
                // Headings, lists and text can all hold children, so the
                // subtree stays attached; a code block can't, its children follow it instead.
                b.kind = k;
                // 评论 stay on it: a code block's on the whole block, words again once it is text.
                if to_code || !b.comments.is_empty() { crate::comments::refit(b, &anchors) }
                if !b.kind.nests() {
                    let kids = std::mem::take(&mut b.children);
                    self.insert_all_after(id, kids);
                }
            }
        }
    }

    pub fn set_align(&mut self, ids: &[BlockId], align: Align) {
        self.checkpoint(EditKind::Other);
        for id in ids {
            if let Some(b) = self.block_mut(*id) {
                b.align = align;
            }
        }
    }

    pub fn set_block_bg(&mut self, ids: &[BlockId], bg: Option<ColorName>) {
        self.checkpoint(EditKind::Other);
        for id in ids {
            if let Some(b) = self.block_mut(*id)
                && b.kind.takes_bg()
            {
                b.bg = bg.clone();
            }
        }
    }

    pub fn toggle_todo(&mut self, id: BlockId) {
        self.checkpoint(EditKind::Other);
        if let Some(b) = self.block_mut(id)
            && let BlockKind::Todo { done } = &mut b.kind
        {
            *done = !*done;
        }
    }

    /// What folds: headings always; paragraphs with children; list
    /// and todo items with children (or still marked folded). Never inside a
    /// table or a callout.
    pub fn can_fold(&self, id: BlockId) -> bool {
        let Some(p) = self.path(id) else { return false };
        if p.iter().any(|s| matches!(s, Seg::Cell(..)))
            || (1..p.len()).any(|k| block_at(&self.doc.blocks, &p[..k]).is_some_and(|a| matches!(a.kind, BlockKind::Callout { .. })))
        {
            return false;
        }
        let Some(b) = block_at(&self.doc.blocks, &p) else { return false };
        match b.kind {
            BlockKind::Heading { .. } => true,
            BlockKind::Text => !b.children.is_empty(),
            BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => !b.children.is_empty() || b.folded,
            _ => false,
        }
    }

    /// `folded` is part of the document (a single transaction).
    pub fn toggle_fold(&mut self, id: BlockId) {
        self.generation += 1;
        self.dirty = true;
        if let Some(b) = self.block_mut(id) {
            b.folded = !b.folded;
        }
        self.fix_selection_after_fold(id);
    }

    /// Folds or opens a code block (saved like any fold, outside the edit
    /// history). A caret inside the code it hides leaves for the block itself.
    /// Returns whether anything changed.
    pub fn set_code_folded(&mut self, id: BlockId, folded: bool) -> bool {
        if !self.block(id).is_some_and(|b| matches!(b.kind, BlockKind::Code { .. }) && b.folded != folded) { return false; }
        let Some(b) = self.block_mut(id) else { return false };
        b.folded = folded;
        self.generation += 1;
        self.dirty = true;
        if folded && self.block_sel.is_none() && (self.sel.head.block == id || self.sel.anchor.block == id) {
            self.select_block(id);
        }
        true
    }

    /// The last block a folded heading hides (itself when nothing is hidden),
    /// so content added "after" it lands below the folded section.
    pub fn fold_end(&self, id: BlockId) -> BlockId {
        let Some(b) = self.block(id) else { return id };
        let BlockKind::Heading { level, .. } = b.kind else { return id };
        if !b.folded {
            return id;
        }
        let Some(p) = self.path(id) else { return id };
        let Some((list, i)) = siblings_at(&self.doc.blocks, &p) else { return id };
        list[i + 1..]
            .iter()
            .take_while(|s| !matches!(s.kind, BlockKind::Heading { level: l, .. } if l <= level))
            .last()
            .map(|s| s.id)
            .unwrap_or(id)
    }

    /// Unfolds whatever hides `id`: folded ancestors, and folded headings
    /// above it in the same list.
    pub fn unfold_to(&mut self, id: BlockId) {
        self.generation += 1;
        // Fold state is saved with the document, so opening one is an edit.
        fn go(list: &mut [Block], id: BlockId, changed: &mut bool) {
            let Some(i) = list.iter().position(|b| find_path(std::slice::from_ref(b), id).is_some()) else { return };
            loop {
                let mut hider: Option<(u8, usize)> = None;
                for (j, b) in list[..i].iter().enumerate() {
                    if let BlockKind::Heading { level, .. } = b.kind {
                        if hider.is_some_and(|(l, _)| level <= l) {
                            hider = None;
                        }
                        if hider.is_none() && b.folded {
                            hider = Some((level, j));
                        }
                    }
                }
                if let (Some((l, _)), BlockKind::Heading { level, .. }) = (hider, &list[i].kind)
                    && *level <= l
                {
                    hider = None;
                }
                match hider {
                    Some((_, j)) => {
                        list[j].folded = false;
                        *changed = true;
                    }
                    None => break,
                }
            }
            if list[i].id != id {
                let b = &mut list[i];
                *changed |= b.folded;
                b.folded = false;
                go(&mut b.children, id, changed);
                if let BlockKind::Table(t) = &mut b.kind {
                    t.rows.iter_mut().flatten().for_each(|cell| go(&mut cell.blocks, id, changed));
                }
            }
        }
        let mut changed = false;
        go(&mut self.doc.blocks, id, &mut changed);
        self.dirty |= changed;
    }

    /// Whether folding hides `id` (block_order's rule, without walking the
    /// whole document): a folded ancestor, or a folded heading above it or
    /// above an ancestor with no heading at its level or higher in between.
    pub fn is_hidden(&self, id: BlockId) -> bool {
        let Some(p) = self.path(id) else { return false };
        for n in 1..=p.len() {
            let Some((list, i)) = siblings_at(&self.doc.blocks, &p[..n]) else { return false };
            if n < p.len() && list[i].folded {
                return true;
            }
            let mut stop = match list[i].kind {
                BlockKind::Heading { level, .. } => level,
                _ => u8::MAX,
            };
            for b in list[..i].iter().rev() {
                if let BlockKind::Heading { level, .. } = b.kind
                    && level < stop
                {
                    if b.folded {
                        return true;
                    }
                    stop = level;
                }
            }
        }
        false
    }

    /// Unfolds whatever hides either end of the (block) selection, so no
    /// command leaves it out of sight (indenting under a folded section,
    /// lifting a folded heading out of its parent, ...).
    pub fn reveal_caret(&mut self) {
        let ends = match self.block_sel {
            Some(bs) => [bs.anchor, bs.head],
            None => [self.sel.anchor.block, self.sel.head.block],
        };
        for id in ends {
            if id != TITLE && self.is_hidden(id) {
                self.unfold_to(id);
            }
        }
    }

    fn fix_selection_after_fold(&mut self, id: BlockId) {
        let us = self.units();
        if let Some(bs) = self.block_sel {
            // A block selection reaching into what just got hidden is dropped.
            let shown = self.block_order(true);
            if !shown.contains(&bs.anchor) || !shown.contains(&bs.head) {
                self.block_sel = None;
                self.sel = Selection::caret(Pos::new(id, self.len_of(id)));
            }
        }
        if !us.iter().any(|u| u.id == self.sel.head.block) || !us.iter().any(|u| u.id == self.sel.anchor.block) {
            // The caret got hidden: move it to the end of the folded block.
            self.sel = Selection::caret(Pos::new(id, self.len_of(id)));
            self.fix_selection();
        }
    }

    /// Insert a new block after the caret block (or replace it when it's an
    /// empty paragraph), returning its id.
    pub fn insert_block(&mut self, b: Block) -> BlockId {
        self.checkpoint(EditKind::Other);
        let id = b.id;
        let at = self.sel.head.block;
        let replace = at != TITLE
            && self.block(at).is_some_and(|x| matches!(x.kind, BlockKind::Text) && x.text.is_empty() && x.children.is_empty());
        if replace {
            let p = self.path(at).unwrap();
            let (list, i) = container_mut(&mut self.doc.blocks, &p).unwrap();
            list[i] = b;
        } else {
            self.insert_after(at, b);
        }
        id
    }

    /// Make sure something editable follows `id` (used after inserting atomic blocks).
    pub fn ensure_paragraph_after(&mut self, id: BlockId) -> BlockId {
        let us = self.units();
        let i = self.unit_index(&us, id);
        if let Some(i) = i
            && let Some(n) = us.get(i + 1)
            && n.text
            && n.scope == us[i].scope
            && self.cell_of(n.id) == self.cell_of(id)
        {
            return n.id;
        }
        // In a cell the next unit may be the next cell's (#602): the line goes in this cell, as Feishu's.
        let b = Block::text("");
        let nid = b.id;
        self.insert_after(id, b);
        nid
    }

    /// A new empty paragraph right after `id` (undoable), returning its id.
    pub fn insert_paragraph_after(&mut self, id: BlockId) -> BlockId {
        self.checkpoint(EditKind::Other);
        let b = Block::text("");
        let nid = b.id;
        self.insert_after(id, b);
        nid
    }

    pub fn delete_block(&mut self, id: BlockId) {
        self.checkpoint(EditKind::Other);
        let us = self.units();
        let i = self.unit_index(&us, id).unwrap_or(0);
        self.remove_subtree(id);
        self.normalize();
        let us2 = self.units();
        let target = us2.get(i.min(us2.len() - 1).max(1)).or(us2.last()).map(|u| u.id).unwrap_or(TITLE);
        self.sel = Selection::caret(Pos::new(target, 0));
    }

    /// Move block `id` before/after `target` (drag and drop).
    pub fn move_block(&mut self, id: BlockId, target: BlockId, after: bool) {
        if id == target {
            return;
        }
        // Can't drop a block inside itself.
        if let (Some(p), Some(t)) = (self.path(id), self.path(target))
            && t.starts_with(&p)
        {
            return;
        }
        self.checkpoint(EditKind::Other);
        let Some(b) = self.remove_subtree(id) else { return };
        if after { self.insert_after(target, b) } else { self.insert_before(target, b) }
        self.normalize();
        self.fix_selection();
    }

    /// Drag and drop: move `ids` (top-most blocks, document order) next to
    /// `target` or in as its first children. False when nothing would change.
    pub fn move_blocks(&mut self, ids: &[BlockId], target: BlockId, place: DropPlace) -> bool {
        let Some(tp) = self.path(target) else { return false };
        if ids.iter().any(|id| self.path(*id).is_none_or(|p| tp.starts_with(&p))) {
            return false;
        }
        if place == DropPlace::FirstChild && !self.holds_dropped(target) {
            return false;
        }
        let before = self.doc.blocks.clone();
        let blocks: Vec<Block> = ids.iter().filter_map(|id| self.remove_subtree(*id)).collect();
        let first = blocks.first().map(|b| b.id);
        match place {
            DropPlace::Before => blocks.into_iter().for_each(|b| self.insert_before(target, b)),
            DropPlace::After => self.insert_all_after(target, blocks),
            DropPlace::FirstChild => {
                if let Some(t) = self.block_mut(target) {
                    t.children.splice(0..0, blocks);
                }
            }
        }
        if self.doc.blocks == before || first.is_none() {
            self.doc.blocks = before;
            return false;
        }
        let after = std::mem::replace(&mut self.doc.blocks, before);
        self.checkpoint(EditKind::Other);
        self.doc.blocks = after;
        self.normalize();
        self.fix_selection();
        // A selection reaching into the moved blocks may now cross into or out of a table.
        let us = self.units();
        let scope = |id| us.iter().find(|u| u.id == id).map(|u| u.scope);
        if scope(self.sel.anchor.block) != scope(self.sel.head.block) {
            self.sel = Selection::caret(self.sel.head);
        }
        true
    }

    /// Only text blocks and the containers a drop can open hold children.
    fn holds_dropped(&self, id: BlockId) -> bool {
        self.kind_of(id).is_some_and(|k| k.nests() || matches!(k, BlockKind::Quote | BlockKind::Callout { .. } | BlockKind::Column { .. }))
    }

    /// Side drops accept a single image and a root image or an existing grid column.
    pub fn can_move_image_beside(&self, image: BlockId, target: BlockId) -> bool {
        image != target && matches!(self.kind_of(image), Some(BlockKind::Image { .. })) && self.takes_images_beside(target)
    }

    /// Whether a picture can go beside `target`: a picture at the top level, or in a row
    /// with a column to spare.
    pub fn takes_images_beside(&self, target: BlockId) -> bool {
        if !matches!(self.kind_of(target), Some(BlockKind::Image { .. })) { return false; }
        match self.parent_of(target) {
            None => true,
            Some(col) if matches!(col.kind, BlockKind::Column { .. }) => self.parent_of(col.id)
                .is_some_and(|grid| matches!(grid.kind, BlockKind::Grid) && grid.children.len() < MAX_COLUMNS),
            _ => false,
        }
    }

    /// Move an image to a neighbouring column, creating a grid when needed.
    /// The image id, dimensions and caption survive, and the entire move undoes once.
    pub fn move_image_beside(&mut self, image: BlockId, target: BlockId, before: bool) -> bool {
        if !self.can_move_image_beside(image, target) { return false; }
        self.checkpoint(EditKind::Other);
        self.place_image_beside(image, target, before);
        self.normalize();
        self.clear_block_sel();
        self.cell_sel = None;
        self.sel = Selection::caret(Pos::new(image, 0));
        self.fix_selection();
        true
    }

    /// New pictures (dropped files) beside `target`, in their order, as one edit: a row
    /// made or widened as `move_image_beside` does. Those past the row's last column go
    /// after it. False (nothing changed) unless `target` is a picture a row can take.
    pub fn insert_images_beside(&mut self, blocks: Vec<Block>, target: BlockId, before: bool) -> bool {
        if blocks.is_empty() || !blocks.iter().all(|b| matches!(b.kind, BlockKind::Image { .. })) { return false; }
        let Some(first) = blocks.first().map(|b| b.id) else { return false };
        if !self.takes_images_beside(target) { return false; }
        self.checkpoint(EditKind::Other);
        let ids: Vec<BlockId> = blocks.iter().map(|b| b.id).collect();
        self.insert_all_after(target, blocks);
        let mut anchor = target;
        for (i, &id) in ids.iter().enumerate() {
            let side = i == 0 && before;
            if !self.can_move_image_beside(id, anchor) { break; }
            self.place_image_beside(id, anchor, side);
            anchor = id;
        }
        self.normalize();
        self.clear_block_sel();
        self.cell_sel = None;
        self.sel = Selection::caret(Pos::new(*ids.last().unwrap_or(&first), 0));
        self.fix_selection();
        true
    }

    /// `move_image_beside` without the checkpoint, the normalizing or the caret.
    fn place_image_beside(&mut self, image: BlockId, target: BlockId, before: bool) {
        let column = self.parent_of(target).map(|b| b.id);
        let grid = column.and_then(|col| self.parent_of(col).map(|b| b.id));
        let moved = self.remove_subtree(image).unwrap();
        let new_column = Block::new(BlockKind::Column { ratio: 0.5 }, RichText::default()).with_children(vec![moved]);
        if let (Some(grid), Some(column)) = (grid, column) {
            let g = self.block_mut(grid).unwrap();
            let at = g.children.iter().position(|c| c.id == column).unwrap() + usize::from(!before);
            let ratio = 1. / (g.children.len() as f32 + 1.);
            for col in &mut g.children {
                if let BlockKind::Column { ratio: r } = &mut col.kind { *r *= 1. - ratio; }
            }
            let mut new_column = new_column;
            new_column.kind = BlockKind::Column { ratio };
            g.children.insert(at, new_column);
        } else {
            let grid = Block::new(BlockKind::Grid, RichText::default());
            let slot = self.block_mut(target).unwrap();
            let original = std::mem::replace(slot, grid);
            let old_column = Block::new(BlockKind::Column { ratio: 0.5 }, RichText::default()).with_children(vec![original]);
            slot.children = if before { vec![new_column, old_column] } else { vec![old_column, new_column] };
        }
    }

    /// The whole document swapped for `doc` (a version from elsewhere restored), as one edit that
    /// ⌘Z takes back; the caret goes to the start.
    pub fn replace_document(&mut self, doc: Document) {
        self.checkpoint(EditKind::Other);
        // The icon is file-level meta (see `restore`), so it stays as it is.
        self.doc.title = doc.title;
        self.doc.cover = doc.cover;
        self.doc.blocks = doc.blocks;
        if self.doc.blocks.is_empty() { self.doc.blocks.push(Block::text("")); }
        self.normalize();
        self.clear_block_sel();
        self.cell_sel = None;
        self.sel = Selection::caret(Pos::new(TITLE, 0));
        self.fix_selection();
    }

    /// New blocks (dropped files) placed relative to `target`, as one edit; into one
    /// that holds no children (a picture, code), after it.
    pub fn insert_blocks_at(&mut self, mut blocks: Vec<Block>, target: BlockId, place: DropPlace) {
        if blocks.is_empty() || self.path(target).is_none() {
            return;
        }
        self.pasted_comments(&mut blocks);
        let place = if place == DropPlace::FirstChild && !self.holds_dropped(target) { DropPlace::After } else { place };
        self.checkpoint(EditKind::Other);
        match place {
            DropPlace::Before => blocks.into_iter().for_each(|b| self.insert_before(target, b)),
            DropPlace::After => self.insert_all_after(target, blocks),
            DropPlace::FirstChild => {
                if let Some(t) = self.block_mut(target) {
                    t.children.splice(0..0, blocks);
                }
            }
        }
        self.normalize();
    }

    pub fn column_ratios(&self, grid: BlockId) -> Vec<f32> {
        self.block(grid)
            .map(|g| g.children.iter().map(|c| if let BlockKind::Column { ratio } = c.kind { ratio } else { 0. }).collect())
            .unwrap_or_default()
    }

    /// The new column takes 1/(n+1), paid for by the
    /// columns that stay wider than 1/24 afterwards.
    pub fn add_column(&mut self, grid: BlockId, at: usize) -> Option<BlockId> {
        let n = self.block(grid)?.children.len();
        if n >= MAX_COLUMNS {
            return None;
        }
        self.checkpoint(EditKind::Other);
        let g = self.block_mut(grid)?;
        for c in g.children.iter_mut().filter(|c| c.children.is_empty()) {
            c.children.push(Block::text(""));
        }
        let m = 1. / (n as f32 + 1.);
        let ratio = |b: &Block| if let BlockKind::Column { ratio } = b.kind { ratio } else { 0. };
        let eligible = |r: f32| r * (1. - m) > MIN_COLUMN_RATIO;
        let o: f32 = g.children.iter().map(ratio).filter(|&r| eligible(r)).sum();
        let i = if m < o { m / o } else { 0. };
        for c in g.children.iter_mut() {
            if let BlockKind::Column { ratio } = &mut c.kind
                && eligible(*ratio)
            {
                *ratio *= 1. - i;
            }
        }
        let text = Block::text("");
        let tid = text.id;
        let col = Block::new(BlockKind::Column { ratio: m }, RichText::default()).with_children(vec![text]);
        g.children.insert(at.min(n), col);
        self.sel = Selection::caret(Pos::new(tid, 0));
        Some(tid)
    }

    /// Commit a column resize as one undo step.
    pub fn set_column_ratios(&mut self, grid: BlockId, ratios: &[f32]) {
        if self.column_ratios(grid) == ratios {
            return;
        }
        self.checkpoint(EditKind::Other);
        if let Some(g) = self.block_mut(grid) {
            for (c, &r) in g.children.iter_mut().zip(ratios) {
                if let BlockKind::Column { ratio } = &mut c.kind {
                    *ratio = r;
                }
            }
        }
    }

    /// Clicking below a column's content lands in its trailing empty
    /// paragraph, creating one if needed.
    pub fn focus_column_end(&mut self, col: BlockId) {
        let Some(c) = self.block(col) else { return };
        let reuse = c.children.last().filter(|b| matches!(b.kind, BlockKind::Text) && b.text.is_empty()).map(|b| b.id);
        let id = match reuse {
            Some(id) => id,
            None => {
                self.checkpoint(EditKind::Other);
                let b = Block::text("");
                let id = b.id;
                if let Some(c) = self.block_mut(col) {
                    c.children.push(b);
                }
                id
            }
        };
        self.sel = Selection::caret(Pos::new(id, 0));
    }

    // ---- marks

    pub fn toggle_mark(&mut self, get: fn(&Marks) -> bool, set: fn(&mut Marks, bool)) {
        if self.sel.is_collapsed() {
            let p = self.sel.head;
            let mut m = self.pending_marks.clone().unwrap_or_else(|| self.text_of(p.block).map(|t| t.marks_at(p.offset)).unwrap_or_default());
            let v = get(&m);
            set(&mut m, !v);
            self.pending_marks = Some(m);
            return;
        }
        let us = self.units();
        let targets: Vec<(BlockId, Range<usize>)> = us
            .iter()
            .filter(|u| u.text && u.id != TITLE && !self.is_code(u.id))
            .filter_map(|u| self.range_in(u.id, &us).map(|r| (u.id, r)))
            .filter(|(_, r)| !r.is_empty())
            .collect();
        if targets.is_empty() {
            return;
        }
        let all = targets.iter().all(|(id, r)| self.text_of(*id).unwrap().all_marks(r.clone(), get));
        self.checkpoint(EditKind::Other);
        for (id, r) in targets {
            self.text_mut(id).unwrap().update_marks(r, |m| set(m, !all));
        }
    }

    /// Apply a mark mutation to the selection (colors, links).
    pub fn apply_marks(&mut self, f: impl Fn(&mut Marks) + Copy) {
        let us = self.units();
        let targets: Vec<(BlockId, Range<usize>)> = us
            .iter()
            .filter(|u| u.text && u.id != TITLE && !self.is_code(u.id))
            .filter_map(|u| self.range_in(u.id, &us).map(|r| (u.id, r)))
            .filter(|(_, r)| !r.is_empty())
            .collect();
        if targets.is_empty() {
            return;
        }
        self.checkpoint(EditKind::Other);
        for (id, r) in targets {
            self.text_mut(id).unwrap().update_marks(r, f);
        }
    }

    /// Apply to whole blocks (block menu → 颜色). Code keeps no marks, as with a text selection.
    pub fn apply_marks_to_blocks(&mut self, ids: &[BlockId], f: impl Fn(&mut Marks) + Copy) {
        self.checkpoint(EditKind::Other);
        for &id in ids {
            if !self.is_code(id) && let Some(t) = self.text_mut(id) {
                let len = t.len();
                t.update_marks(0..len, f);
            }
        }
    }

    // ---- comments (docs/design/comments.md 2)

    /// What a comment on the selection anchors: ranges of text that take marks,
    /// and whole blocks (`comments::whole_block`). Selected blocks give all the
    /// text in them; a caret or text selection in a code block gives the block.
    pub fn comment_targets(&self) -> Vec<(BlockId, Option<Range<usize>>)> {
        let mut out = vec![];
        let blocks = if self.block_sel.is_some() { self.block_sel_ids() } else if self.cell_sel.is_some() { self.cell_blocks() } else { vec![] };
        if !blocks.is_empty() {
            fn walk(b: &Block, out: &mut Vec<(BlockId, Option<Range<usize>>)>) {
                if crate::comments::whole_block(&b.kind) { out.push((b.id, None)); return }
                if crate::comments::marks_text(&b.kind) && !b.text.is_empty() { out.push((b.id, Some(0..b.text.len()))) }
                b.children.iter().for_each(|c| walk(c, out));
            }
            for id in blocks { if let Some(b) = self.block(id) { walk(b, &mut out) } }
            return out;
        }
        let us = self.units();
        for u in &us {
            if !u.text || u.id == TITLE { continue }
            let Some(r) = self.range_in(u.id, &us) else { continue };
            if self.is_code(u.id) { out.push((u.id, None)) } else if !r.is_empty() { out.push((u.id, Some(r))) }
        }
        out
    }

    /// Starts a thread on the selection (`comment_targets`) with `text` as its
    /// first reply; None when there is nothing to anchor. A comment is not an
    /// edit to undo: it stays outside the history (`keep_outside_history`), and
    /// its anchor also goes into every undo / redo step where its words are, so
    /// undoing another edit doesn't drop it.
    pub fn add_comment(&mut self, author: &str, text: RichText) -> Option<String> {
        let targets = self.comment_targets();
        if targets.is_empty() { return None }
        let quote: Vec<String> = targets.iter().filter_map(|(id, r)| {
            let b = self.block(*id)?;
            Some(match r { Some(r) => b.text.slice(r.clone()).plain_text(), None => crate::comments::block_label(b) })
        }).collect();
        let thread = crate::comments::Thread::new(quote.join("\n"), false, author, text);
        let id = thread.id.clone();
        let anchors: Vec<(BlockId, Option<Range<usize>>, String)> = targets.iter().filter_map(|(b, r)| {
            let block = self.block(*b)?;
            Some((*b, r.clone(), r.as_ref().map(|r| block.text.text[r.clone()].to_string()).unwrap_or_default()))
        }).collect();
        mark_comment(&mut self.doc, &id, &anchors);
        for snapshot in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            mark_comment(&mut std::sync::Arc::make_mut(snapshot).doc, &id, &anchors);
        }
        self.doc.comments.push(thread);
        self.comments_changed();
        Some(id)
    }

    /// A 全文评论: a thread about the whole page, with no anchor.
    pub fn add_page_comment(&mut self, author: &str, text: RichText) -> String {
        let t = crate::comments::Thread::new(String::new(), true, author, text);
        let id = t.id.clone();
        self.doc.comments.push(t);
        self.comments_changed();
        id
    }

    fn thread_mut(&mut self, id: &str) -> Option<&mut crate::comments::Thread> { self.doc.comments.iter_mut().find(|t| t.id == id) }

    /// Adds a reply; its id, or None when the thread is gone.
    pub fn reply_comment(&mut self, id: &str, author: &str, text: RichText) -> Option<String> {
        let r = crate::comments::Reply::new(author, text);
        let rid = r.id.clone();
        self.thread_mut(id)?.replies.push(r);
        self.comments_changed();
        Some(rid)
    }

    pub fn edit_reply(&mut self, id: &str, reply: &str, text: RichText) -> bool {
        let Some(r) = self.thread_mut(id).and_then(|t| t.replies.iter_mut().find(|r| r.id == reply)) else { return false };
        if r.text == text { return true }
        r.text = text;
        r.edited = Some(crate::time::now_ms().max(r.at));
        self.comments_changed();
        true
    }

    /// Removes a reply; removing the first (the comment itself) or the last one
    /// left removes the thread, as Feishu does.
    pub fn delete_reply(&mut self, id: &str, reply: &str) -> bool {
        let Some(t) = self.doc.comments.iter().find(|t| t.id == id) else { return false };
        match t.replies.iter().position(|r| r.id == reply) {
            None => false,
            Some(0) => self.delete_comment(id),
            Some(_) if t.replies.len() == 1 => self.delete_comment(id),
            Some(i) => {
                if let Some(t) = self.thread_mut(id) { t.replies.remove(i); }
                self.comments_changed();
                true
            }
        }
    }

    /// 回应: `who`'s `emoji` on a reply, given or taken back.
    pub fn react_comment(&mut self, id: &str, reply: &str, who: &str, emoji: &str) -> bool {
        if !crate::comments::valid_reaction(emoji) { return false }
        let Some(r) = self.thread_mut(id).and_then(|t| t.replies.iter_mut().find(|r| r.id == reply)) else { return false };
        r.toggle_reaction(who, emoji);
        self.comments_changed();
        true
    }

    /// 解决 (Some) or 重新打开 (None).
    pub fn solve_comment(&mut self, id: &str, by: Option<&str>) -> bool {
        let Some(t) = self.thread_mut(id) else { return false };
        let solved = by.map(|by| crate::comments::Solved { by: by.to_string(), at: crate::time::now_ms() });
        if t.solved.is_some() == solved.is_some() { return true }
        t.solved = solved;
        self.comments_changed();
        true
    }

    /// Deletes a thread and takes its anchor off the text, in the history too.
    pub fn delete_comment(&mut self, id: &str) -> bool {
        let Some(i) = self.doc.comments.iter().position(|t| t.id == id) else { return false };
        self.doc.comments.remove(i);
        crate::comments::strip(&mut self.doc, |x| x == id);
        if let Some(m) = &mut self.pending_marks { m.comments.retain(|x| x != id); }
        for snapshot in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            let snapshot = std::sync::Arc::make_mut(snapshot);
            crate::comments::strip(&mut snapshot.doc, |x| x == id);
        }
        self.comments_changed();
        true
    }

    /// A thread as it is now, with where it is anchored: what `restore_comment` puts back after
    /// it, or one of its replies, was deleted (删除's 撤销).
    pub fn comment_snapshot(&self, id: &str) -> Option<RemovedComment> {
        let at = self.doc.comments.iter().position(|t| t.id == id)?;
        let history = self.undo.iter().chain(self.redo.iter()).map(|s| comment_anchors(&s.doc, id)).collect();
        Some(RemovedComment { thread: self.doc.comments[at].clone(), at, anchors: comment_anchors(&self.doc, id), history, depth: (self.undo.len(), self.redo.len()) })
    }

    /// Puts a thread back as `comment_snapshot` saw it: its replies, its place in the list and its
    /// anchors on the words still there, and in the history as each step had them (undoing past the
    /// delete finds them as they were) while the history is as it was then.
    pub fn restore_comment(&mut self, r: RemovedComment) -> bool {
        let RemovedComment { thread, at, anchors, history, depth } = r;
        if let Some(t) = self.thread_mut(&thread.id) {
            *t = thread;
        } else {
            let id = thread.id.clone();
            mark_comment(&mut self.doc, &id, &anchors);
            let same = depth == (self.undo.len(), self.redo.len());
            for (i, snapshot) in self.undo.iter_mut().chain(self.redo.iter_mut()).enumerate() {
                let a = if same { &history[i] } else { &anchors };
                mark_comment(&mut std::sync::Arc::make_mut(snapshot).doc, &id, a);
            }
            let at = at.min(self.doc.comments.len());
            self.doc.comments.insert(at, thread);
        }
        self.comments_changed();
        true
    }

    fn comments_changed(&mut self) {
        self.generation += 1;
        self.dirty = true;
        self.last_edit = None;
    }

    /// Pasted blocks keep no anchor of a thread that isn't this page's or that
    /// is anchored elsewhere still: copying commented words copies no comment
    /// (Feishu), cutting and pasting them moves it.
    pub fn pasted_comments(&self, blocks: &mut [Block]) {
        let known: std::collections::HashSet<&str> = self.doc.comments.iter().map(|t| t.id.as_str()).collect();
        let here = crate::comments::anchored(&self.doc);
        crate::comments::strip_blocks(blocks, &|id: &str| !known.contains(id) || here.contains(id));
    }

    // ---- block selection (behavior-spec §4.4, §4.6, §5.4)

    pub fn in_block_mode(&self) -> bool {
        self.block_sel.is_some()
    }

    pub fn clear_block_sel(&mut self) {
        self.block_sel = None;
    }

    /// Enter block-selection mode on a single block (Esc, handle click).
    pub fn select_block(&mut self, id: BlockId) {
        if id == TITLE || self.block(id).is_none() {
            return;
        }
        self.block_sel = Some(BlockSel { anchor: id, head: id });
        self.cell_sel = None;
    }

    /// Block selection from `anchor` to `head` in the visible order (a marquee dragged from the
    /// page's margin, Feishu's 框选); either one missing or the title leaves things as they are.
    pub fn select_blocks(&mut self, anchor: BlockId, head: BlockId) {
        if [anchor, head].iter().any(|&id| id == TITLE || self.block(id).is_none()) {
            return;
        }
        self.select_range(anchor, head);
    }

    fn select_range(&mut self, anchor: BlockId, head: BlockId) {
        self.block_sel = Some(BlockSel { anchor, head });
        self.cell_sel = None;
    }

    /// Blocks in document order. With `visible`, content hidden by folded
    /// headings is skipped. Grid columns are layout only and never listed.
    pub fn block_order(&self, visible: bool) -> Vec<BlockId> {
        fn walk(blocks: &[Block], visible: bool, out: &mut Vec<BlockId>) {
            let mut hide_below: Option<u8> = None;
            for b in blocks {
                if visible && let Some(level) = hide_below {
                    match b.kind {
                        BlockKind::Heading { level: l, .. } if l <= level => hide_below = None,
                        _ => continue,
                    }
                }
                if !matches!(b.kind, BlockKind::Column { .. }) {
                    out.push(b.id);
                }
                if let BlockKind::Heading { level, .. } = b.kind
                    && b.folded
                {
                    hide_below = Some(level);
                }
                if !(visible && b.folded) {
                    walk(&b.children, visible, out);
                }
                if let BlockKind::Table(t) = &b.kind {
                    for row in &t.rows {
                        for cell in row {
                            walk(&cell.blocks, visible, out);
                        }
                    }
                }
            }
        }
        let mut out = vec![];
        walk(&self.doc.blocks, visible, &mut out);
        out
    }

    /// Nearest enclosing table, if any (block navigation stays inside it).
    /// Tab / Shift+Tab inside a table: caret to the end of the next / previous
    /// cell; Tab in the last cell appends a row. False outside tables.
    /// ↑/↓ out of a 表格 cell: the stop in the cell above / below, same
    /// column, or the first stop past the table. `None` when `us[i]` is in no
    /// table or the step stays inside its cell; `Some(None)` when nothing
    /// follows the table.
    pub fn cell_vertical(&self, us: &[Unit], i: usize, down: bool) -> Option<Option<usize>> {
        let p = self.path(us[i].id)?;
        let ci = p.iter().rposition(|s| matches!(s, Seg::Cell(..)))?;
        let Seg::Cell(r, c, _) = p[ci] else { return None };
        let BlockKind::Table(t) = &block_at(&self.doc.blocks, &p[..ci])?.kind else { return None };
        // In this table, and in cell `rc` when one is given.
        let inside = |id: BlockId, rc: Option<(usize, usize)>| {
            self.path(id).is_some_and(|q| q.len() > ci && q[..ci] == p[..ci] && matches!(q[ci], Seg::Cell(qr, qc, _) if rc.is_none_or(|x| x == (qr, qc))))
        };
        let next = if down { Some(i + 1) } else { i.checked_sub(1) };
        if next.and_then(|n| us.get(n)).is_some_and(|u| inside(u.id, Some((r, c)))) {
            return None;
        }
        let tr = if down { Some(r + (t.rows[r][c].rowspan as usize).max(1)).filter(|&x| x < t.rows.len()) } else { r.checked_sub(1) };
        let mut order: Box<dyn Iterator<Item = usize>> = if down { Box::new(i + 1..us.len()) } else { Box::new((0..i).rev()) };
        Some(match tr {
            Some(tr) => {
                let to = t.origin(tr, c);
                order.find(|&k| inside(us[k].id, Some(to)))
            }
            None => order.find(|&k| !inside(us[k].id, None)),
        })
    }

    pub fn cell_step(&mut self, forward: bool) -> bool {
        let h = self.sel.head;
        let Some(p) = self.path(h.block) else { return false };
        let Some(i) = p.iter().rposition(|s| matches!(s, Seg::Cell(..))) else { return false };
        let Seg::Cell(r, c, _) = p[i] else { return false };
        let tpath = p[..i].to_vec();
        let Some(BlockKind::Table(t)) = block_at(&self.doc.blocks, &tpath).map(|b| &b.kind) else { return false };
        let cells: Vec<(usize, usize)> = t.cells().map(|(ri, ci, _)| (ri, ci)).collect();
        let Some(k) = cells.iter().position(|x| *x == (r, c)) else { return false };
        let target = if forward { cells.get(k + 1).copied() } else { k.checked_sub(1).map(|j| cells[j]) };
        let (tr, tc) = match target {
            Some(x) => x,
            None if forward => {
                self.checkpoint(EditKind::Other);
                let Some(Block { kind: BlockKind::Table(t), .. }) = block_at_mut(&mut self.doc.blocks, &tpath) else { return false };
                let n = t.rows.len();
                t.insert_row(n);
                (n, 0)
            }
            None => return true,
        };
        let Some(BlockKind::Table(t)) = block_at(&self.doc.blocks, &tpath).map(|b| &b.kind) else { return false };
        // The cell's last stop: its last block may be a container or hidden under a fold.
        let ids: Vec<BlockId> = t.rows[tr][tc].blocks.iter().map(|b| b.id).collect();
        let inside = inside_of(path_index(&self.doc.blocks), &ids);
        let Some(last) = units(&self.doc).into_iter().rev().find(|u| inside(u.id)).map(|u| u.id) else { return true };
        self.break_coalescing();
        self.sel = Selection::caret(Pos::new(last, self.len_of(last)));
        true
    }

    fn table_scope(&self, id: BlockId) -> Option<BlockId> {
        self.table_scope_at(&self.path(id)?)
    }

    fn table_scope_at(&self, p: &[Seg]) -> Option<BlockId> {
        let i = p.iter().rposition(|s| matches!(s, Seg::Cell(..)))?;
        block_at(&self.doc.blocks, &p[..i]).map(|b| b.id)
    }

    /// The table that holds `id` in its cells and itself sits in `scope`
    /// (the editing scope of a neighbouring block).
    fn enclosing_table_in(&self, id: BlockId, scope: Option<BlockId>) -> Option<BlockId> {
        let mut t = self.table_scope(id);
        while let Some(tid) = t {
            let outer = self.table_scope(tid);
            if outer == scope {
                return Some(tid);
            }
            t = outer;
        }
        None
    }

    /// `ids` without the blocks nested inside another of them.
    fn topmost_in(&self, ids: &[BlockId], paths: &HashMap<BlockId, Path>) -> Vec<BlockId> {
        let set: HashSet<&[Seg]> = ids.iter().filter_map(|id| paths.get(id)).map(|p| p.as_slice()).collect();
        ids.iter()
            .filter(|id| paths.get(id).is_some_and(|p| !(1..p.len()).any(|n| set.contains(&p[..n]))))
            .copied()
            .collect()
    }

    /// The selected blocks in document order, top-most only. Passing over a
    /// folded heading also takes the blocks it hides.
    pub fn block_sel_ids(&self) -> Vec<BlockId> {
        let Some(bs) = self.block_sel else { return vec![] };
        let vis = self.block_order(true);
        let (Some(a), Some(h)) = (vis.iter().position(|x| *x == bs.anchor), vis.iter().position(|x| *x == bs.head))
        else {
            return vec![];
        };
        let (s, e) = if a <= h { (a, h) } else { (h, a) };
        let all = self.block_order(false);
        let first = all.iter().position(|x| *x == vis[s]).unwrap();
        // Extend the end over anything hidden behind the last visible block.
        let next_vis = vis.get(e + 1).and_then(|n| all.iter().position(|x| x == n)).unwrap_or(all.len());
        let paths = path_index(&self.doc.blocks);
        let last_path = &paths[&vis[e]];
        let mut end = all.iter().position(|x| *x == vis[e]).unwrap();
        while end + 1 < next_vis {
            // Only absorb hidden blocks; stop at anything outside the last
            // block's container (e.g. leaving a table cell).
            if !covers(&last_path[..last_path.len() - 1], &paths[&all[end + 1]]) {
                break;
            }
            end += 1;
        }
        self.topmost_in(&all[first..=end], &paths)
    }

    /// ↑ / ↓ (and ⌃P / ⌃N) in block mode. `extend` is Shift.
    /// ↓ past the last block focuses the trailing empty line, adding one if
    /// needed (the only way out of a final code block or table).
    pub fn trailing_line(&mut self) -> BlockId {
        if let Some(last) = self.doc.blocks.last()
            && matches!(last.kind, BlockKind::Text)
            && last.text.is_empty()
            && last.children.is_empty()
        {
            return last.id;
        }
        self.checkpoint(EditKind::Other);
        let b = Block::text("");
        let id = b.id;
        self.doc.blocks.push(b);
        id
    }

    pub fn block_sel_move(&mut self, down: bool, extend: bool) {
        let Some(bs) = self.block_sel else { return };
        let scope = self.table_scope(bs.head);
        let paths = path_index(&self.doc.blocks);
        let vis: Vec<BlockId> = self
            .block_order(true)
            .into_iter()
            .filter(|id| paths.get(id).and_then(|p| self.table_scope_at(p)) == scope)
            .collect();
        let Some(i) = vis.iter().position(|x| *x == bs.head) else { return };
        // Moving collapses onto the edge of the current range first.
        let ids = self.block_sel_ids();
        let next = if down {
            // Skip descendants of the selection when stepping down.
            let last = if extend { bs.head } else { *ids.last().unwrap_or(&bs.head) };
            let lp = paths.get(&last).cloned().unwrap_or_default();
            let li = vis.iter().position(|x| *x == last).unwrap_or(i);
            vis[li + 1..].iter().copied().find(|id| paths.get(id).is_some_and(|p| extend || !covers(&lp, p)))
        } else {
            let first = if extend { bs.head } else { *ids.first().unwrap_or(&bs.head) };
            let fi = vis.iter().position(|x| *x == first).unwrap_or(i);
            fi.checked_sub(1).map(|k| vis[k])
        };
        match next {
            Some(n) if extend => self.select_range(bs.anchor, n),
            Some(n) => self.select_block(n),
            None if down && !extend && scope.is_none() => {
                let id = self.trailing_line();
                self.block_sel = None;
                self.sel = Selection::caret(Pos::new(id, 0));
            }
            None => {}
        }
    }

    /// ← selects the parent (or folds); → selects the first child (or unfolds).
    pub fn block_sel_horizontal(&mut self, right: bool) {
        let Some(bs) = self.block_sel else { return };
        let id = bs.head;
        let Some(b) = self.block(id) else { return };
        let foldable = self.can_fold(id);
        if right {
            if b.folded {
                self.toggle_fold(id);
            } else if let Some(c) = b.children.iter().find(|c| !matches!(c.kind, BlockKind::Column { .. })).or_else(|| {
                b.children.first().and_then(|col| col.children.first())
            }) {
                let c = c.id;
                self.select_block(c);
            }
        } else if foldable && !b.folded && b.kind.has_text() {
            self.toggle_fold(id);
            self.select_block(id);
        } else {
            let mut p = self.parent_of(id).map(|p| (p.id, matches!(p.kind, BlockKind::Column { .. })));
            // Columns aren't selectable; go to the grid.
            if let Some((pid, true)) = p {
                p = self.parent_of(pid).map(|g| (g.id, false));
            }
            if let Some((pid, _)) = p {
                self.select_block(pid);
            }
        }
    }

    /// ⌘⇧↑ / ⌘⇧↓: select from the current top-level block (within the
    /// enclosing cell, callout, column or quote) to the start / end.
    pub fn block_sel_to_edge(&mut self, down: bool) {
        let cur = self.block_sel.map(|b| b.head).unwrap_or(self.sel.head.block);
        if cur == TITLE {
            let first = self.doc.blocks.first().map(|b| b.id);
            let last = self.doc.blocks.last().map(|b| b.id);
            if let (Some(f), Some(l)) = (first, last) {
                self.select_range(f, l);
            }
            return;
        }
        let Some(p) = self.path(cur) else { return };
        // Container boundary: the deepest cell / callout / column / quote ancestor.
        let mut base = 0;
        for n in (1..p.len()).rev() {
            if matches!(p[n], Seg::Cell(..)) {
                base = n;
                break;
            }
            let anc = block_at(&self.doc.blocks, &p[..n]).unwrap();
            if matches!(anc.kind, BlockKind::Callout { .. } | BlockKind::Column { .. } | BlockKind::Quote) {
                base = n;
                break;
            }
        }
        let top = block_at(&self.doc.blocks, &p[..=base]).unwrap().id;
        let siblings: Vec<BlockId> = match parent_path(&p[..=base]) {
            None => self.doc.blocks.iter().map(|b| b.id).collect(),
            Some(pp) => {
                let parent = block_at(&self.doc.blocks, pp).unwrap();
                match (p[base], &parent.kind) {
                    (Seg::Cell(r, c, _), BlockKind::Table(t)) => t.rows[r][c].blocks.iter().map(|b| b.id).collect(),
                    _ => parent.children.iter().map(|b| b.id).collect(),
                }
            }
        };
        let edge = if down { *siblings.last().unwrap() } else { siblings[0] };
        self.select_range(top, edge);
    }

    /// Shift+↑ at the start of a block / Shift+↓ at its end: switch from a
    /// text selection to selecting blocks.
    pub fn extend_into_blocks(&mut self, down: bool) {
        let id = self.sel.head.block;
        if id == TITLE {
            return;
        }
        self.select_block(id);
        self.block_sel_move(down, true);
    }

    /// Paste over a block selection (#632, as Feishu does): the blocks go and an empty
    /// paragraph takes their place, the caret in it, so what is pasted next replaces them.
    /// Run it with the paste in one edit group, so they undo as one step.
    pub fn paste_over_block_sel(&mut self) {
        let ids = self.block_sel_ids();
        let Some(&last) = ids.last() else { return };
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let p = Block::text("");
        let nid = p.id;
        self.insert_after(last, p);
        for id in ids.iter().rev() {
            self.remove_subtree(*id);
        }
        self.normalize();
        self.block_sel = None;
        self.sel = Selection::caret(Pos::new(nid, 0));
        self.fix_selection();
    }

    /// Backspace / Delete in block mode.
    pub fn delete_selected_blocks(&mut self) {
        let ids = self.block_sel_ids();
        if ids.is_empty() {
            return;
        }
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let us = self.units();
        let inside = inside_of(path_index(&self.doc.blocks), &ids);
        let first_unit = us.iter().position(|u| inside(u.id));
        let prev = first_unit.and_then(|i| us[..i].iter().rev().find(|u| u.id == TITLE || !inside(u.id)));
        for id in ids.iter().rev() {
            self.remove_subtree(*id);
        }
        self.normalize();
        self.block_sel = None;
        match prev.copied() {
            Some(u) if u.id == TITLE => {
                let first = self.doc.blocks[0].id;
                self.caret_to_start(first);
            }
            Some(u) if u.text => self.sel = Selection::caret(Pos::new(u.id, self.len_of(u.id))),
            Some(u) => {
                self.sel = Selection::caret(Pos::new(u.id, 0));
                self.select_block(u.id);
            }
            None => {
                let first = self.doc.blocks[0].id;
                self.caret_to_start(first);
            }
        }
        self.fix_selection();
    }

    fn caret_to_start(&mut self, id: BlockId) {
        let us = self.units();
        let inside = inside_of(path_index(&self.doc.blocks), &[id]);
        let target = us.iter().find(|u| inside(u.id)).map(|u| u.id).unwrap_or(id);
        self.sel = Selection::caret(Pos::new(target, 0));
    }

    /// Enter in block mode: caret to the end of the last selected text block,
    /// or a new paragraph after the selection.
    pub fn enter_from_block_sel(&mut self) {
        let ids = self.block_sel_ids();
        let Some(last) = ids.last().copied() else { return };
        self.block_sel = None;
        let us = self.units();
        let inside = inside_of(path_index(&self.doc.blocks), &ids);
        let target = us.iter().rev().find(|u| u.text && inside(u.id));
        if let Some(u) = target {
            self.sel = Selection::caret(Pos::new(u.id, self.len_of(u.id)));
        } else {
            self.checkpoint(EditKind::Other);
            let b = Block::text("");
            let id = b.id;
            self.insert_after(last, b);
            self.sel = Selection::caret(Pos::new(id, 0));
        }
    }

    /// ⌘A: block text → enclosing cell / table / callout → whole document.
    pub fn select_all(&mut self) {
        if self.block_sel.is_none() {
            let (s, e) = self.ordered();
            if s.block == e.block && self.text_of(s.block).is_some() {
                let len = self.len_of(s.block);
                if len > 0 && !(s.offset == 0 && e.offset == len) {
                    self.sel = Selection { anchor: Pos::new(s.block, 0), head: Pos::new(s.block, len) };
                    return;
                }
            }
        }
        let current: Vec<BlockId> = if self.block_sel.is_some() {
            self.block_sel_ids()
        } else {
            let (s, e) = self.ordered();
            if s.block == TITLE {
                vec![]
            } else if s.block == e.block {
                vec![s.block]
            } else {
                self.selected_blocks()
            }
        };
        let paths = path_index(&self.doc.blocks);
        let chains: Vec<Vec<Stop>> = current.iter().filter_map(|id| paths.get(id)).map(|p| self.stop_chain(p)).collect();
        let candidates: Vec<Stop> = match chains.first() {
            Some(c) => c.iter().filter(|s| chains.iter().all(|o| o.contains(s))).cloned().collect(),
            None => vec![Stop::Root],
        };
        for stop in candidates {
            let content = self.stop_content(&stop);
            if content != current && !content.is_empty() {
                // Ending on the last visible block still takes in what a
                // folded heading hides after it (block_sel_ids).
                let vis: HashSet<BlockId> = self.block_order(true).into_iter().collect();
                let mut shown = content.iter().filter(|id| vis.contains(id));
                if let Some(&first) = shown.next() {
                    self.select_range(first, shown.next_back().copied().unwrap_or(first));
                    return;
                }
            }
        }
    }

    /// Select-all stops from the block at `path` outward: tables, callouts,
    /// table cells, then the document root. Grids, columns and quotes are
    /// passed through.
    fn stop_chain(&self, path: &[Seg]) -> Vec<Stop> {
        let mut out = vec![];
        for n in (1..=path.len()).rev() {
            let b = block_at(&self.doc.blocks, &path[..n]).unwrap();
            if matches!(b.kind, BlockKind::Table(_) | BlockKind::Callout { .. }) {
                out.push(Stop::Block(b.id));
            }
            if n >= 2
                && let Seg::Cell(r, c, _) = path[n - 1]
            {
                let t = block_at(&self.doc.blocks, &path[..n - 1]).unwrap().id;
                out.push(Stop::Cell(t, r, c));
            }
        }
        out.push(Stop::Root);
        out
    }

    fn stop_content(&self, s: &Stop) -> Vec<BlockId> {
        match *s {
            Stop::Root => self.doc.blocks.iter().map(|b| b.id).collect(),
            Stop::Block(id) => vec![id],
            Stop::Cell(t, r, c) => match self.block(t).map(|b| &b.kind) {
                Some(BlockKind::Table(tb)) => tb.rows[r][c].blocks.iter().map(|b| b.id).collect(),
                _ => vec![],
            },
        }
    }

    // ---- Markdown-style shortcuts (behavior-spec §2)

    /// Blocks in which live Markdown conversion runs: text, headings, lists
    /// and todos (paragraphs inside quotes are plain text blocks).
    fn markdown_enabled(&self, id: BlockId) -> bool {
        id != TITLE
            && self.kind_of(id).is_some_and(|k| {
                matches!(
                    k,
                    BlockKind::Text | BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. }
                )
            })
    }

    fn parent_kind_is(&self, id: BlockId, f: fn(&BlockKind) -> bool) -> bool {
        self.parent_of(id).is_some_and(|p| f(&p.kind))
    }

    /// Line-start trigger for `prefix` (text before the caret, trigger
    /// character included). `enter` is true when the trigger is Enter.
    fn block_trigger(&self, id: BlockId, prefix: &str, enter: bool) -> Option<BlockKind> {
        let prefix = &ascii_marker(prefix);
        let cur = self.kind_of(id)?;
        let in_cell = self.is_in_table(id);
        let in_quote = self.parent_kind_is(id, |k| matches!(k, BlockKind::Quote));
        let in_callout = self.parent_kind_is(id, |k| matches!(k, BlockKind::Callout { .. }));
        let code = |lang: &str| -> Option<BlockKind> {
            (!lang.contains(char::is_whitespace) && !in_callout)
                .then(|| BlockKind::Code { lang: crate::lang::resolve(lang).into(), caption: None, wrap: false, show_code: false, raw: false })
        };
        if enter {
            return prefix.strip_prefix("```").and_then(code);
        }
        let body = prefix.strip_suffix(' ')?;
        match body {
            "-" | "*" | "+" => return Some(BlockKind::Bullet),
            "[]" | "[ ]" | "【】" => return Some(BlockKind::Todo { done: false }),
            ">" | "|" | "》" if !in_cell && !in_quote => return Some(BlockKind::Quote),
            _ => {}
        }
        if !body.is_empty() && body.len() <= 9 && body.bytes().all(|c| c == b'#') {
            let level = body.len() as u8;
            if matches!(cur, BlockKind::Heading { level: l, .. } if *l == level) {
                return None;
            }
            return Some(BlockKind::Heading { level, seq_auto: false });
        }
        if let Some(num) = body.strip_suffix('.').or_else(|| body.strip_suffix('。'))
            && !num.is_empty()
            && num.bytes().all(|c| c.is_ascii_digit())
        {
            let n: u32 = num.parse().ok()?;
            // On a heading, "1. " switches on heading auto-numbering instead
            // (not in Markdown, which can't keep it).
            if let BlockKind::Heading { level, .. } = cur {
                return (!self.markdown).then_some(BlockKind::Heading { level: *level, seq_auto: true });
            }
            return Some(BlockKind::Ordered { seq: (n != 1).then_some(n) });
        }
        // "1.1. ", "1.1.1. " … on a heading switch auto-numbering on too and
        // keep the heading's level; the depth comes from the levels the page
        // uses, so missing outer headings fall back to its highest level.
        if let BlockKind::Heading { level, .. } = cur
            && !self.markdown
            && let Some(num) = body.strip_suffix('.').or_else(|| body.strip_suffix('。'))
            && num.contains('.')
            && num.split('.').all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
        {
            return Some(BlockKind::Heading { level: *level, seq_auto: true });
        }
        if let Some(lang) = body.strip_prefix("```") {
            return code(lang);
        }
        None
    }

    /// Called right after a space was typed.
    pub fn markdown_block_shortcut(&mut self) -> bool {
        self.markdown_block_trigger(false)
    }

    /// Called on Enter before splitting ("```lang" + Enter makes a code block).
    pub fn markdown_enter_shortcut(&mut self) -> bool {
        self.markdown_divider() || self.markdown_block_trigger(true)
    }

    fn markdown_block_trigger(&mut self, enter: bool) -> bool {
        let p = self.sel.head;
        if !self.sel.is_collapsed() || !self.markdown_enabled(p.block) {
            return false;
        }
        let prefix = self.text_of(p.block).unwrap().text[..p.offset].to_string();
        let Some(kind) = self.block_trigger(p.block, &prefix, enter) else { return false };
        // The trigger character was its own undo step; the conversion is
        // another, so the first ⌘Z restores the literal prefix.
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let t = self.text_mut(p.block).unwrap();
        t.replace(0..p.offset, &RichText::default());
        if matches!(kind, BlockKind::Quote) {
            self.wrap_blocks(&[p.block], kind);
        } else {
            if matches!(kind, BlockKind::Code { .. })
                && let Some(b) = self.block_mut(p.block)
            {
                b.text = RichText::plain(b.text.text.clone());
            }
            self.turn_one(p.block, kind);
        }
        self.normalize();
        self.sel = Selection::caret(Pos::new(p.block, 0));
        true
    }

    /// `---` (on the third dash) and `***` (on space or Enter) at the start of
    /// a line become a divider; text after the caret moves below it.
    pub fn markdown_divider(&mut self) -> bool {
        let p = self.sel.head;
        if !self.sel.is_collapsed() || !self.markdown_enabled(p.block) || self.is_in_table(p.block) {
            return false;
        }
        let in_callout = self.parent_kind_is(p.block, |k| matches!(k, BlockKind::Callout { .. }));
        let text = &self.text_of(p.block).unwrap().text;
        let head = text[..p.offset].trim_end_matches(' ');
        if in_callout || !matches!(head, "---" | "***") {
            return false;
        }
        let tail = self.text_mut(p.block).unwrap().split_off(p.offset);
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let id = p.block;
        let path = self.path(id).unwrap();
        let (list, i) = container_mut(&mut self.doc.blocks, &path).unwrap();
        let old = std::mem::replace(&mut list[i], Block::new(BlockKind::Divider, RichText::default()));
        let mut nb = Block::new(BlockKind::Text, tail);
        nb.children = old.children;
        let nid = nb.id;
        list.insert(i + 1, nb);
        self.sel = Selection::caret(Pos::new(nid, 0));
        true
    }

    /// A URL followed by a typed space becomes a link (`http(s)://…`, `www.…`).
    pub fn autolink(&mut self) -> bool {
        let p = self.sel.head;
        if !self.sel.is_collapsed() || !self.markdown_enabled(p.block) {
            return false;
        }
        let Some(t) = self.text_of(p.block) else { return false };
        let Some(before) = t.text[..p.offset].strip_suffix(' ') else { return false };
        // after the last space, which may be wider than a byte (U+3000)
        let start = before.char_indices().rfind(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
        let word = before[start..].trim_end_matches(|c: char| ".,;:!?)]}'\"。，；：！？）】、".contains(c));
        let lower = word.to_ascii_lowercase();
        let rest = ["https://", "http://", "www."].iter().find_map(|s| lower.strip_prefix(s));
        if !rest.is_some_and(|r| r.len() > 1 && r.contains(|c: char| c.is_alphanumeric())) {
            return false;
        }
        let range = start..start + word.len();
        if t.slice(range.clone()).runs.iter().any(|r| r.marks.link.is_some() || r.marks.code || r.marks.inline.is_some()) {
            return false;
        }
        let href = if lower.starts_with("www.") { format!("https://{word}") } else { word.to_string() };
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        self.text_mut(p.block).unwrap().update_marks(range, |m| m.link = Some(href.clone()));
        true
    }

    /// 中英文之间自动加空格 while typing: the `n` bytes just typed before the
    /// caret get a space between them and the character before them, and
    /// among themselves, where `spacing::text_gaps` puts one; not in code.
    /// Coalesces with the typing, so one 撤销 takes both.
    pub fn space_typed(&mut self, n: usize) -> bool {
        let p = self.sel.head;
        if !self.sel.is_collapsed() || self.is_code(p.block) { return false; }
        let Some(start) = p.offset.checked_sub(n) else { return false };
        let Some(t) = self.text_of(p.block) else { return false };
        let gaps: Vec<usize> = crate::spacing::text_gaps(t).into_iter().filter(|g| (start..p.offset).contains(g)).collect();
        if gaps.is_empty() { return false; }
        self.checkpoint(EditKind::Typing);
        crate::spacing::insert_spaces(self.text_mut(p.block).unwrap(), &gaps);
        self.sel = Selection::caret(Pos::new(p.block, p.offset + gaps.len()));
        true
    }

    /// 整理本文空格: the spaces `space_typed` adds, everywhere in the document
    /// (title, folded and table text too; not code), as one undo step.
    /// Returns how many were added.
    pub fn space_document(&mut self) -> usize {
        let mut plan = vec![];
        let title = crate::spacing::text_gaps(&self.doc.title);
        if !title.is_empty() { plan.push((TITLE, title)); }
        self.doc.for_each_block(|b| if b.kind.has_text() && !matches!(b.kind, BlockKind::Code { .. }) {
            let g = crate::spacing::text_gaps(&b.text);
            if !g.is_empty() { plan.push((b.id, g)); }
        });
        if plan.is_empty() { return 0; }
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        for (id, gaps) in &plan {
            if let Some(t) = self.text_mut(*id) { crate::spacing::insert_spaces(t, gaps); }
            // The selection stays on the characters it was on.
            for p in [&mut self.sel.anchor, &mut self.sel.head] {
                if p.block == *id { p.offset += gaps.iter().filter(|g| **g < p.offset).count(); }
            }
        }
        plan.iter().map(|(_, g)| g.len()).sum()
    }

    /// Inline Markdown, run after each typed character: the closing delimiter
    /// turns `**x**`, `__x__`, `*x*`, `_x_`, `***x***`, `~~x~~`, `~x~`
    /// (underline) and `` `x` `` into marks, in a fixed priority order.
    pub fn markdown_inline_shortcut(&mut self) -> bool {
        let p = self.sel.head;
        if !self.sel.is_collapsed() || !self.markdown_enabled(p.block) {
            return false;
        }
        let Some(t) = self.text_of(p.block) else { return false };
        let before = &t.text[..p.offset];
        let after = &t.text[p.offset..];
        type Setter = fn(&mut Marks);
        // (delimiter, mark, needs whitespace/line boundary on both sides)
        let rules: [(&str, Setter, bool); 9] = [
            ("***", |m| { m.bold = true; m.italic = true }, false),
            ("___", |m| { m.bold = true; m.italic = true }, true),
            ("**", |m| m.bold = true, false),
            ("__", |m| m.bold = true, true),
            ("*", |m| m.italic = true, false),
            ("_", |m| m.italic = true, true),
            ("~~", |m| m.strike = true, false),
            ("~", |m| m.underline = true, true),
            ("`", |m| m.code = true, false),
        ];
        // `$x$` and `$$x$$` become an inline equation.
        for delim in ["$$", "$"] {
            if !before.ends_with(delim) || t.slice(0..p.offset).runs.last().is_some_and(|r| r.marks.code) {
                continue;
            }
            let inner_end = before.len() - delim.len();
            let Some(open) = before[..inner_end].rfind(delim) else { continue };
            let Some(src) = equation_between(t, open, inner_end, delim) else { continue };
            self.make_equation(p.block, open..p.offset, open + delim.len(), src);
            self.sel = Selection::caret(Pos::new(p.block, open + EQUATION.len()));
            return true;
        }
        for (delim, set, bounded) in rules {
            if !before.ends_with(delim) {
                continue;
            }
            let inner_end = before.len() - delim.len();
            let Some(open) = before[..inner_end].rfind(delim) else { continue };
            let inner = &before[open + delim.len()..inner_end];
            let dc = delim.chars().next().unwrap();
            if inner.is_empty() || inner.starts_with(char::is_whitespace) || inner.starts_with(dc) || inner.ends_with(dc) {
                continue;
            }
            // The delimiter run must be exactly this long on both ends.
            if before[..open].ends_with(dc) {
                continue;
            }
            if bounded && !(md_boundary(before[..open].chars().next_back()) && md_boundary(after.chars().next())) {
                continue;
            }
            if dc != '`' && t.slice(open..inner_end).runs.iter().any(|r| r.marks.code) {
                continue;
            }
            let mut core_inner = t.slice(open + delim.len()..inner_end);
            if core_inner.runs.iter().all(|r| {
                let mut m = r.marks.clone();
                set(&mut m);
                m == r.marks
            }) {
                // Already formatted this way: leave the text alone.
                continue;
            }
            let len = core_inner.len();
            core_inner.update_marks(0..len, set);
            self.checkpoint(EditKind::Other);
            self.break_coalescing();
            let t = self.text_mut(p.block).unwrap();
            t.replace(open..p.offset, &core_inner);
            let end = open + len;
            self.sel = Selection::caret(Pos::new(p.block, end));
            // Typing after the converted span continues unformatted.
            let mut m = self.text_of(p.block).unwrap().marks_at(end);
            m.bold = false;
            m.italic = false;
            m.underline = false;
            m.strike = false;
            m.code = false;
            self.pending_marks = Some(m);
            return true;
        }
        if equation_around(t, p.offset).is_some() { self.typed_in_equation = Some(p); }
        false
    }

    /// `$x$` / `$$x$$` typed delimiters first (#69): the caret typed between
    /// the pair and has now left it, so it becomes an equation by the rules of
    /// a typed closing `$`. While the caret stays inside, nothing happens.
    pub fn equation_on_leave(&mut self) -> bool {
        let Some(Pos { block, offset }) = self.typed_in_equation.take() else { return false };
        if !self.markdown_enabled(block) { return false; }
        let Some(t) = self.text_of(block) else { return false };
        let at = offset.min(t.len());
        if !t.text.is_char_boundary(at) { return false; }
        let Some((range, inner, src)) = equation_around(t, at) else { return false };
        let head = self.sel.head;
        if self.sel.is_collapsed() && self.block_sel.is_none() && self.cell_sel.is_none() && head.block == block
            && equation_around(t, head.offset).is_some_and(|(r, ..)| r.start == range.start) {
            self.typed_in_equation = Some(head);
            return false;
        }
        let shrink = range.len() - EQUATION.len();
        self.make_equation(block, range.clone(), inner, src);
        // The selection stays on the characters it was on.
        for p in [&mut self.sel.anchor, &mut self.sel.head] {
            if p.block == block && p.offset >= range.end { p.offset -= shrink; }
            else if p.block == block && p.offset > range.start { p.offset = range.start + EQUATION.len(); }
        }
        true
    }

    /// `range` of `block` (a `$` pair and what is between, which starts at
    /// `inner`) becomes an equation of `src`, as one undo step.
    fn make_equation(&mut self, block: BlockId, range: Range<usize>, inner: usize, src: String) {
        let t = self.text_of(block).unwrap();
        let mut marks = t.marks_at(inner);
        marks.inline = Some(crate::docxml::to_inline(InlineKind::Equation(src)));
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let mut ins = RichText::default();
        ins.push(EQUATION, marks);
        self.text_mut(block).unwrap().replace(range, &ins);
    }

    // ---- paste

    /// Paste blocks at the caret. The first pasted paragraph joins the text
    /// before the caret and the text after the caret joins the last one.
    pub fn paste_blocks(&mut self, blocks: Vec<Block>) {
        if blocks.is_empty() {
            return;
        }
        // One table pasted into a table fills its cells.
        if self.paste_table_matrix(&blocks) {
            return;
        }
        self.checkpoint(EditKind::Other);
        self.break_coalescing();
        let p = self.delete_selection_inner();
        let mut blocks: Vec<Block> = blocks.iter().map(|b| b.fresh_ids()).collect();
        self.pasted_comments(&mut blocks);
        let is_plain = |b: &Block| matches!(b.kind, BlockKind::Text) && b.children.is_empty();
        if p.block == TITLE {
            // Only the first block's text goes into the title; the rest
            // starts the body.
            let first = blocks.remove(0);
            let text = first.text.plain_text().replace('\n', " ");
            self.text_mut(TITLE).unwrap().insert_plain(p.offset, &text, Marks::default());
            self.sel = Selection::caret(Pos::new(TITLE, p.offset + text.len()));
            let mut prev = TITLE;
            for b in blocks {
                let id = b.id;
                self.insert_after(prev, b);
                prev = id;
            }
            if prev != TITLE {
                self.normalize();
                self.caret_to_end_of(prev);
            }
            return;
        }
        if self.is_code(p.block) {
            // Flattened to plain lines, two spaces per nesting level.
            fn flat(blocks: &[Block], depth: usize, out: &mut Vec<String>) {
                for b in blocks {
                    if b.kind.has_text() {
                        for line in b.text.plain_text().split('\n') {
                            out.push(format!("{}{line}", "  ".repeat(depth)));
                        }
                    }
                    if let BlockKind::Table(t) = &b.kind {
                        for (_, _, c) in t.cells() {
                            flat(&c.blocks, depth, out);
                        }
                    }
                    let nested = b.kind.has_text() && !b.kind.is_container();
                    flat(&b.children, depth + nested as usize, out);
                }
            }
            let mut lines = vec![];
            flat(&blocks, 0, &mut lines);
            let text = lines.join("\n");
            let t = self.text_mut(p.block).unwrap();
            t.insert_plain(p.offset, &text, Marks::default());
            self.sel = Selection::caret(Pos::new(p.block, p.offset + text.len()));
            return;
        }
        if self.is_in_table(p.block) {
            let n = blocks.len();
            blocks.retain(|b| !matches!(b.kind, BlockKind::Table(_)));
            if blocks.len() < n {
                self.notice = Some("当前位置不支持粘贴表格");
            }
            if blocks.is_empty() {
                return;
            }
        }
        let Some(cur) = self.block(p.block).cloned().filter(|b| b.kind.has_text()) else {
            // Caret on an atomic block: insert after it.
            let mut prev = p.block;
            let last = blocks.last().unwrap().id;
            for b in blocks {
                let id = b.id;
                self.insert_after(prev, b);
                prev = id;
            }
            self.normalize();
            self.caret_to_end_of(last);
            return;
        };
        let tail = self.text_mut(p.block).unwrap().split_off(p.offset);
        // First block merges into the head.
        let mut caret = Pos::new(p.block, p.offset);
        if is_plain(&blocks[0]) {
            let first = blocks.remove(0);
            let t = self.text_mut(p.block).unwrap();
            t.append(&first.text);
            caret = Pos::new(p.block, t.len());
        }
        let mut prev = p.block;
        let mut last_inserted = None;
        let head_empty = self.len_of(p.block) == 0;
        for b in blocks {
            let id = b.id;
            self.insert_after(prev, b);
            prev = id;
            last_inserted = Some(id);
        }
        if let Some(last) = last_inserted {
            let last_is_text = self.block(last).is_some_and(|b| b.kind.has_text() && !matches!(b.kind, BlockKind::Code { .. }));
            if last_is_text {
                let len = self.len_of(last);
                self.text_mut(last).unwrap().append(&tail);
                caret = Pos::new(last, len);
                // Pasting a non-text first block into an empty paragraph replaces it.
                if head_empty && matches!(cur.kind, BlockKind::Text) && cur.children.is_empty() {
                    self.remove_subtree(p.block);
                }
            } else {
                if !tail.is_empty() {
                    let nb = Block::new(cur.kind.clone().reset_for_split(), tail);
                    self.insert_after(last, nb);
                }
                if head_empty && matches!(cur.kind, BlockKind::Text) && cur.children.is_empty() {
                    self.remove_subtree(p.block);
                }
                self.normalize();
                self.caret_to_end_of(last);
                return;
            }
        } else {
            self.text_mut(p.block).unwrap().append(&tail);
        }
        self.normalize();
        self.sel = Selection::caret(caret);
    }

    /// Put the caret at the end of the last text unit inside block `id`
    /// (or on it when atomic). Found in the tree, folds or not: blocks pasted
    /// after a folded heading get their caret all the same (`reveal_caret` opens it).
    pub fn caret_to_end_of(&mut self, id: BlockId) {
        fn last(b: &Block) -> Option<BlockId> {
            let inner = match &b.kind {
                BlockKind::Table(t) => t.rows.iter().flatten().rev().find_map(|c| c.blocks.iter().rev().find_map(last)),
                _ => b.children.iter().rev().find_map(last),
            };
            inner.or_else(|| (!b.kind.is_container() && !matches!(b.kind, BlockKind::Table(_))).then_some(b.id))
        }
        let target = self.block(id).and_then(last).unwrap_or(id);
        let len = self.len_of(target);
        self.sel = Selection::caret(Pos::new(target, len));
    }

    /// Paste plain text: newlines create paragraphs (or stay literal in code).
    pub fn paste_text(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        if !s.contains('\n') || self.is_code(self.sel.head.block) {
            self.break_coalescing();
            self.insert_text(&s);
            self.break_coalescing();
            return;
        }
        let blocks: Vec<Block> = s.split('\n').map(Block::text).collect();
        self.paste_blocks(blocks);
    }

    /// Paste plain text as Markdown (behavior-spec §2.5): nothing is parsed
    /// in code or the title, a non-empty target only gets the inline rules
    /// (one paragraph per line), and the target disables the rules for its
    /// own kind.
    pub fn paste_markdown(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        let id = self.sel.head.block;
        if id == TITLE || self.is_code(id) {
            return self.paste_text(&s);
        }
        let empty_target = self.sel.is_collapsed() && self.block_sel.is_none() && self.len_of(id) == 0;
        if !empty_target {
            return self.paste_blocks(crate::paste::markdown_inline_lines(&s));
        }
        let kind = self.kind_of(id).cloned();
        let off = crate::paste::Off {
            bullet: matches!(kind, Some(BlockKind::Bullet)),
            ordered: matches!(kind, Some(BlockKind::Ordered { .. })),
            todo: matches!(kind, Some(BlockKind::Todo { .. })),
            quote: self.parent_kind_is(id, |k| matches!(k, BlockKind::Quote)),
            code_divider: self.parent_kind_is(id, |k| matches!(k, BlockKind::Callout { .. })),
            file: false,
            alt: false,
        };
        let blocks = crate::paste::markdown_to_blocks(&s, off);
        if blocks.is_empty() {
            return self.paste_text(&s);
        }
        self.paste_blocks(blocks);
    }

    /// Selected content as blocks (for internal copy).
    pub fn selected_blocks_content(&self) -> Vec<Block> {
        self.selected_content(false)
    }

    /// Selected blocks in full, within the subtree boundaries of the selection.
    pub fn selected_whole_blocks_content(&self) -> Vec<Block> {
        self.selected_content(true)
    }

    fn selected_content(&self, whole: bool) -> Vec<Block> {
        let index = block_index(&self.doc);
        if self.block_sel.is_some() {
            return self.block_sel_ids().iter().filter_map(|id| index.get(id).map(|b| (*b).clone())).collect();
        }
        let us = self.units();
        let pos = unit_positions(&us);
        let (s, e) = self.ordered_in(&us);
        let mut out = vec![];
        if s.block == e.block {
            if whole {
                return index.get(&s.block).map(|b| {
                    let mut block = (*b).clone();
                    block.children.clear();
                    block
                }).into_iter().collect();
            }
            if let Some(t) = self.text_of(s.block) {
                out.push(Block::new(BlockKind::Text, t.slice(s.offset..e.offset)));
            } else if let Some(b) = self.block(s.block) {
                out.push(b.clone());
            }
            return out;
        }
        let (si, ei) = (pos.get(&s.block).copied().unwrap_or(0), pos.get(&e.block).copied().unwrap_or(0));
        // Selected part of a block's own text (cf. `range_in`).
        let range = |id: BlockId, len: usize| {
            let i = *pos.get(&id)?;
            (si..=ei).contains(&i).then_some((if i == si { s.offset } else { 0 })..(if i == ei { e.offset } else { len }))
        };
        for id in self.selected_blocks() {
            if whole && id == e.block && e.offset == 0 { continue; }
            let Some(b) = index.get(&id) else { continue };
            let mut b = (*b).clone();
            if !whole && let Some(r) = range(id, b.text.len()) {
                b.text = b.text.slice(r);
            }
            // Trim children that fall after the selection end.
            prune_after(&mut b, e, &pos, whole);
            out.push(b);
        }
        out
    }
}

/// The full-width spellings a Chinese input method types for a line-start
/// marker (`＃＃ `, `－ `, `—— `, `1． `, `＞ `, `···lang`), as the ASCII
/// `block_trigger` matches. Only the comparison sees it: the prefix is
/// removed either way, so ⌘Z still brings back what was typed.
/// Where inline Markdown may open or close: a line edge, whitespace or CJK
/// punctuation.
fn md_boundary(c: Option<char>) -> bool { c.is_none_or(|c| c.is_whitespace() || "，。；：！？、）】》”’".contains(c)) }

/// The equation source of `delim` at `open`, the text up to `close` and
/// `delim` again, when that reads as one: not empty, not an amount
/// (`$5 and $`), on boundaries, not in code or around an inline object.
fn equation_between(t: &RichText, open: usize, close: usize, delim: &str) -> Option<String> {
    let inner = &t.text[open + delim.len()..close];
    let money = delim == "$" && crate::paste::is_money(inner);
    if money || inner.trim().is_empty()
        || inner.starts_with('$')
        || inner.ends_with('$')
        || inner.contains(EQUATION)
        || t.text[..open].ends_with('$')
        || !md_boundary(t.text[..open].chars().next_back())
        || !md_boundary(t.text[close + delim.len()..].chars().next())
        || t.slice(open..close + delim.len()).runs.iter().any(|r| r.marks.code || r.marks.inline.is_some())
    {
        return None;
    }
    Some(crate::paste::markdown_equation_source(inner))
}

/// The `$x$` / `$$x$$` around `offset` (strictly between the pair, on one
/// line) that `equation_between` reads as an equation: its range, where the
/// source starts, and the source.
fn equation_around(t: &RichText, offset: usize) -> Option<(Range<usize>, usize, String)> {
    let line = t.text[..offset].rfind('\n').map_or(0, |i| i + 1)..t.text[offset..].find('\n').map_or(t.len(), |i| offset + i);
    ["$$", "$"].into_iter().find_map(|delim| {
        let open = line.start + t.text[line.start..offset].rfind(delim)?;
        let close = offset + t.text[offset..line.end].find(delim)?;
        if open + delim.len() > offset { return None; }
        Some((open..close + delim.len(), open + delim.len(), equation_between(t, open, close, delim)?))
    })
}

fn ascii_marker(prefix: &str) -> String {
    if prefix == "—— " {
        return "- ".into();
    }
    let (fence, rest) = match prefix.strip_prefix("···").or_else(|| prefix.strip_prefix("｀｀｀")) {
        Some(rest) => ("```", rest),
        None => ("", prefix),
    };
    let ascii = |c| match c {
        '＃' => '#',
        '－' => '-',
        '＋' => '+',
        '＊' => '*',
        '＞' => '>',
        '｜' => '|',
        '．' => '.',
        c => c,
    };
    fence.chars().chain(rest.chars().map(ascii)).collect()
}

/// A column goes once its last block does, and the
/// others share its width in proportion.
pub const MAX_COLUMNS: usize = 10;
pub const MIN_COLUMN_RATIO: f32 = 1. / 24.;

fn drop_empty_columns(cols: &mut Vec<Block>) {
    let ratio = |b: &Block| if let BlockKind::Column { ratio } = b.kind { ratio } else { 0. };
    let total: f32 = cols.iter().map(ratio).sum();
    let gone: f32 = cols.iter().filter(|c| c.children.is_empty()).map(ratio).sum();
    if cols.iter().all(|c| !c.children.is_empty()) {
        return;
    }
    cols.retain(|c| !c.children.is_empty());
    let left = total - gone;
    for c in cols.iter_mut() {
        if let BlockKind::Column { ratio } = &mut c.kind
            && left > 0.
        {
            *ratio /= left;
        }
    }
}

fn prune_after(b: &mut Block, end: Pos, pos: &HashMap<BlockId, usize>, whole: bool) {
    let ei = pos.get(&end.block).copied().unwrap_or(usize::MAX);
    fn walk(list: &mut Vec<Block>, ei: usize, end: Pos, pos: &HashMap<BlockId, usize>, whole: bool) {
        list.retain(|c| !(whole && c.id == end.block && end.offset == 0) && pos.get(&c.id).is_none_or(|i| *i <= ei));
        for c in list.iter_mut() {
            if !whole && c.id == end.block {
                c.text = c.text.slice(0..end.offset.min(c.text.len()));
            }
            walk(&mut c.children, ei, end, pos, whole);
        }
    }
    walk(&mut b.children, ei, end, pos, whole);
}

pub use fdl_document::numbering::{heading_orders, ordered_marker, ordered_number};

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(xml: &str) -> Core {
        Core::new(crate::docxml::parse(xml).unwrap())
    }

    fn xml(c: &Core) -> String {
        crate::docxml::serialize(&c.doc)
    }

    fn id(c: &Core, n: usize) -> BlockId {
        c.units()[n].id
    }

    #[test]
    fn a_deleted_comment_comes_back_where_it_was() {
        let mut c = doc("<title>T</title><p>博士奖学金，三年</p><p>第二段</p>");
        let p = id(&c, 1);
        c.sel = Selection { anchor: Pos::new(p, 0), head: Pos::new(p, "博士奖学金，".len()) };
        let a = c.add_comment("eve", RichText::plain("这里")).unwrap();
        c.sel = Selection { anchor: Pos::new(id(&c, 2), 0), head: Pos::new(id(&c, 2), "第二".len()) };
        let b = c.add_comment("eve", RichText::plain("那里")).unwrap();
        c.reply_comment(&a, "bob", RichText::plain("好"));
        let before = xml(&c);
        let kept = c.comment_snapshot(&a).unwrap();
        assert!(c.delete_comment(&a));
        assert_ne!(xml(&c), before);
        assert!(c.restore_comment(kept));
        assert_eq!(xml(&c), before, "the thread, its replies, its place and its anchor");
        assert_eq!(c.doc.comments.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), [a.as_str(), b.as_str()]);
        // a reply deleted comes back too
        let r = c.doc.comments[0].replies[1].id.clone();
        let kept = c.comment_snapshot(&a).unwrap();
        assert!(c.delete_reply(&a, &r));
        assert!(c.restore_comment(kept));
        assert_eq!(xml(&c), before);
    }

    #[test]
    fn paragraph_indent_skips_non_body_and_container_paragraphs() {
        let mut c = doc(
            "<title>T</title><h1>h</h1><ul><li>l<p>list child</p></li></ul>\
             <blockquote><p>q</p></blockquote>\
             <callout><p>c</p></callout><pre lang=\"plaintext\"><code>x</code></pre>\
             <table><tr><td><p>cell</p></td></tr></table><p>正文</p>",
        );
        let list_child = c.block_order(false).into_iter().find(|id| c.text_of(*id).is_some_and(|t| t.text == "list child")).unwrap();
        assert!(matches!(c.kind_of(list_child), Some(BlockKind::Text)));
        assert!(!c.para_indent_scope(list_child));
        let body = c.block_order(false).into_iter().last().unwrap();
        for id in c.block_order(false) {
            assert_eq!(c.para_indent_scope(id), id == body);
        }
        // Only the plain paragraph at the end takes the indent.
        assert_eq!(c.indent_all_paragraphs(), 1);
        assert_eq!(xml(&c).matches(PARA_INDENT).count(), 1, "{}", xml(&c));
        assert!(xml(&c).ends_with(&format!("<p>{PARA_INDENT}正文</p>\n")), "{}", xml(&c));
        // Typing right after the indent keeps the paragraph's styling.
        let mut c = doc("<title>T</title><p><b>粗</b>正文</p>");
        let p = id(&c, 1);
        assert_eq!(c.indent_all_paragraphs(), 1);
        c.sel = Selection::caret(Pos::new(p, PARA_INDENT.len()));
        c.insert_text("新");
        let t = c.text_of(p).unwrap();
        assert_eq!(t.text, format!("{PARA_INDENT}新粗正文"));
        let bold_at = |off: usize| t.spans().find(|(r, _)| r.contains(&off)).is_some_and(|(_, m)| m.bold);
        assert!(bold_at(PARA_INDENT.len()));
        assert!(bold_at(PARA_INDENT.len() + "新".len()));
    }

    #[test]
    fn paragraph_indent_survives_markdown_round_trip() {
        let mut c = doc("<title>T</title><p>第一行</p>");
        assert_eq!(c.indent_all_paragraphs(), 1);
        let saved = crate::markdown::write_file(&c.doc, "", None);
        assert!(saved.contains(&format!("{PARA_INDENT}第一行")), "{saved}");
        let again = crate::markdown::parse_file(&saved, "T", None);
        assert_eq!(again.blocks[0].text.text, format!("{PARA_INDENT}第一行"));
    }

    /// #625: Enter in an indented paragraph starts the next one indented,
    /// at its end and in its middle; an unindented one, a heading or a
    /// caret inside the indent don't.
    #[test]
    fn enter_carries_the_first_line_indent() {
        let mut c = doc("<title>T</title><p>\u{3000}\u{3000}一二</p><p>三</p>");
        let p = id(&c, 1);
        c.sel = Selection::caret(Pos::new(p, c.text_of(p).unwrap().text.len()));
        c.enter();
        let n = c.sel.head.block;
        assert_eq!(c.text_of(n).unwrap().text, PARA_INDENT);
        assert_eq!(c.sel.head.offset, PARA_INDENT.len());
        c.insert_text("新");
        assert_eq!(c.text_of(n).unwrap().text, format!("{PARA_INDENT}新"));
        // In the middle: the tail is indented.
        c.sel = Selection::caret(Pos::new(p, PARA_INDENT.len() + "一".len()));
        c.enter();
        assert_eq!(c.text_of(p).unwrap().text, format!("{PARA_INDENT}一"));
        assert_eq!(c.text_of(c.sel.head.block).unwrap().text, format!("{PARA_INDENT}二"));
        assert_eq!(c.sel.head.offset, PARA_INDENT.len());
        // Inside the indent, and in a paragraph without one: as before.
        c.sel = Selection::caret(Pos::new(p, "\u{3000}".len()));
        c.enter();
        assert!(!c.text_of(c.sel.head.block).unwrap().text.starts_with(PARA_INDENT));
        let q = c.doc.blocks.last().unwrap().id;
        c.sel = Selection::caret(Pos::new(q, "三".len()));
        c.enter();
        assert_eq!(c.text_of(c.sel.head.block).unwrap().text, "");
        assert!(c.undo());
    }

    #[test]
    fn indent_all_paragraphs_is_one_undo_step() {
        let mut c = doc(
            "<title>T</title>\
             <p>一</p>\
             <p>\u{3000}\u{3000}二</p>\
             <h1>标题</h1>\
             <ul><li>列表项<p>列表里的段落</p></li></ul>\
             <blockquote><p>引用</p></blockquote>\
             <callout><p>高亮块</p></callout>\
             <table><tr><td><p>格</p></td></tr></table>\
             <pre lang=\"plaintext\"><code>f()</code></pre>",
        );
        let before = xml(&c);
        assert_eq!(c.para_indent_count(), 2, "只有两句普通正文在范围内");
        // A selection inside an indented paragraph moves with its characters.
        c.sel = Selection { anchor: Pos::new(id(&c, 1), 0), head: Pos::new(id(&c, 1), 3) };
        assert_eq!(c.indent_all_paragraphs(), 1, "已缩进的那句不重复补");
        assert_eq!(c.sel, Selection { anchor: Pos::new(id(&c, 1), 0), head: Pos::new(id(&c, 1), 3 + PARA_INDENT.len()) });
        assert_eq!(c.indent_all_paragraphs(), 0);
        let mut texts = vec![];
        c.doc.for_each_block(|b| {
            if !b.text.text.is_empty() {
                texts.push(b.text.text.clone());
            }
        });
        let has = |s: &str| texts.iter().any(|t| t.as_str() == s);
        assert!(has("\u{3000}\u{3000}一"), "{texts:?}");
        assert!(has("\u{3000}\u{3000}二"), "{texts:?}");
        assert!(has("列表项") && has("列表里的段落") && has("引用") && has("高亮块") && has("格"), "{texts:?}");
        assert!(c.undo());
        assert_eq!(xml(&c), before, "一次撤销退回全文缩进");
        assert!(!c.undo());
    }

    /// 右键: a click inside the selection keeps it, one outside replaces it.
    #[test]
    fn right_click_keeps_the_selection_it_lands_in() {
        let mut c = doc("<title>t</title><p>one two</p><p>three four</p>");
        let (a, b) = (id(&c, 1), id(&c, 2));
        // A caret has nothing to keep.
        c.sel = Selection::caret(Pos::new(a, 2));
        assert!(!c.selection_holds(Pos::new(a, 2)));
        // A selection across blocks: kept anywhere from its start to its end,
        // in the middle block's whole length included.
        c.sel = Selection { anchor: Pos::new(a, 4), head: Pos::new(b, 5) };
        assert!(c.selection_holds(Pos::new(a, 4)));
        assert!(c.selection_holds(Pos::new(a, 6)));
        assert!(c.selection_holds(Pos::new(b, 3)));
        assert!(!c.selection_holds(Pos::new(a, 1)));
        assert!(!c.selection_holds(Pos::new(b, 7)));
        // Whole blocks selected (handle click, Esc): kept on those blocks.
        c.clear_block_sel();
        c.select_block(a);
        assert!(c.selection_holds(Pos::new(a, 0)));
        assert!(!c.selection_holds(Pos::new(b, 0)));
    }

    /// #220: a pasted web image relinked to its download, in tables too and
    /// across undo / redo, so stepping back never revives the expiring link.
    #[test]
    fn relink_image_rewrites_document_and_history() {
        let u = "https://f.cn/a?code=1";
        let mut c = doc(&format!("<title>t</title><p>x</p><img href=\"{u}\"/><table><tr><td><img href=\"{u}\"/></td></tr></table><img href=\"https://e/b.png\"/>"));
        c.checkpoint(EditKind::Other);
        c.doc.blocks.remove(0);
        c.checkpoint(EditKind::Other);
        c.doc.blocks.pop();
        assert!(c.undo());
        assert!(c.relink_image(u, "/lib/assets/a.png"));
        assert!(!xml(&c).contains(u) && xml(&c).matches("/lib/assets/a.png").count() == 2 && xml(&c).contains("https://e/b.png"));
        assert!(c.redo());
        assert!(!xml(&c).contains(u));
        assert!(c.undo() && c.undo());
        assert!(!xml(&c).contains(u) && xml(&c).contains("<p>x</p>"));
        assert!(!c.relink_image(u, "/lib/assets/a.png"));
    }

    #[test]
    fn file_title_keeps_current_and_history_grapheme_boundaries() {
        for title in ["中文", "👩‍💻笔记", "e\u{301}cole"] {
            let mut c = doc("<title>abc</title><p>body</p>");
            c.sel = Selection::caret(Pos::new(TITLE, 1));
            c.checkpoint(EditKind::Other);
            c.receive_file_title(title);
            assert_eq!(c.sel.head.offset, 0);
            assert_eq!(c.undo.back().unwrap().sel.head.offset, 0);
            c.backspace();
            assert_eq!(c.doc.title.text, title);
            assert!(c.undo());
            assert_eq!(c.doc.title.text, title);
        }
    }

    #[test]
    fn unchanged_code_fold_keeps_pending_edit_generation_valid() {
        let mut c = doc("<title>T</title><p>a</p><pre lang=\"plaintext\"><code>x</code></pre>");
        let code = id(&c, 2);
        let generation = c.generation;
        for block in [code, TITLE, id(&c, 1)] {
            assert!(!c.set_code_folded(block, false));
            assert_eq!(c.generation, generation);
        }
        assert!(c.set_code_folded(code, true));
        let folded_generation = c.generation;
        assert!(folded_generation > generation);
        assert!(!c.set_code_folded(code, true));
        assert_eq!(c.generation, folded_generation);
    }

    /// A code block's fold is saved with the document, outside the edit history.
    #[test]
    fn code_folds_are_saved_not_undone() {
        let mut c = doc("<title>T</title><p>a</p><pre lang=\"plaintext\"><code>x</code></pre>");
        let code = id(&c, 2);
        c.sel = Selection::caret(Pos::new(code, 1));
        c.checkpoint(EditKind::Other);
        c.insert_text("y");
        assert!(c.set_code_folded(code, true));
        assert!(!c.set_code_folded(code, true));
        assert_eq!(c.block_sel_ids(), vec![code], "the caret leaves the hidden code");
        assert!(xml(&c).contains("<pre lang=\"plaintext\" folded=\"true\"><code>xy</code></pre>"), "{}", xml(&c));
        assert!(c.undo());
        assert!(xml(&c).contains("<pre lang=\"plaintext\" folded=\"true\"><code>x</code></pre>"), "{}", xml(&c));
        assert!(!c.set_code_folded(id(&c, 1), true), "only code blocks");
        c.turn_into(&[code], BlockKind::Text);
        assert!(!c.block(code).unwrap().folded, "{}", xml(&c));
        let c = doc("<title>T</title><pre lang=\"plaintext\" folded=\"true\"><code>x</code></pre>");
        assert_eq!(c.sel.head.block, TITLE, "opening never starts inside folded code");
    }

    #[test]
    fn paste_replaces_a_block_selection() {
        // ⌘A twice, then paste (#632): the whole body is replaced, in one undo step.
        let src = "<title>T</title><p>one</p><h1>two</h1><p>three</p>";
        let mut c = doc(src);
        c.sel = Selection::caret(Pos::new(id(&c, 1), 1));
        c.select_all();
        c.select_all();
        assert!(c.in_block_mode());
        c.begin_group();
        c.paste_over_block_sel();
        c.paste_markdown("new\nlines");
        c.end_group();
        let x = xml(&c);
        assert!(x.contains("new") && x.contains("lines") && !x.contains("one") && !x.contains("two") && !x.contains("three"), "{x}");
        c.undo();
        assert_eq!(xml(&c), xml(&doc(src)));
        // One line over one selected block, and ⌘A once (the paragraph's text).
        let mut c = doc(src);
        c.select_block(id(&c, 2));
        c.begin_group();
        c.paste_over_block_sel();
        c.paste_text("x");
        c.end_group();
        let x = xml(&c);
        assert!(x.contains("<p>one</p>") && x.contains("<p>x</p>") && !x.contains("two"), "{x}");
        let mut c = doc(src);
        c.sel = Selection::caret(Pos::new(id(&c, 1), 1));
        c.select_all();
        c.paste_text("y");
        assert!(xml(&c).contains("<p>y</p>") && !xml(&c).contains("one"), "{}", xml(&c));
    }

    #[test]
    fn select_all_twice_deletes_a_folded_tail() {
        let mut c = doc("<title>T</title><h1>a</h1><h2 folded=\"true\">b</h2><p>hidden</p>");
        c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
        c.select_all();
        c.select_all();
        assert_eq!(c.block_sel_ids().len(), 3);
        c.delete_selected_blocks();
        assert!(!xml(&c).contains("hidden"), "{}", xml(&c));
    }

    #[test]
    fn enter_on_a_folded_heading_never_hides_the_new_line() {
        let mut c = doc("<title>T</title><h1>a</h1><p>x</p><h1 folded=\"true\">b</h1><p>hidden</p>");
        let b = id(&c, 3);
        c.sel = Selection::caret(Pos::new(b, 1));
        c.enter();
        assert!(c.units().iter().any(|u| u.id == c.sel.head.block));
        assert!(c.block(b).unwrap().folded);
        assert!(xml(&c).ends_with("<p>hidden</p>\n<h1></h1>\n"), "{}", xml(&c));
    }

    #[test]
    fn code_keeps_equations_as_source_and_never_holds_children() {
        let mut c = doc("<title>T</title><p>e <latex>x^2</latex><ul><li>kid</li></ul></p><p>b <b>bold</b></p>");
        let p = id(&c, 1);
        c.turn_into(&[p], BlockKind::Code { lang: "plaintext".into(), caption: None, wrap: false, show_code: false, raw: false });
        assert!(xml(&c).starts_with("<title>T</title>\n<pre lang=\"plaintext\"><code>e x^2</code></pre>\n<ul>"), "{}", xml(&c));
        // Deleting into code merges the tail as plain text, its children after the code block.
        let mut c = doc("<title>T</title><pre lang=\"plaintext\"><code>c</code></pre><p>b <b>bold</b><ul><li>kid</li></ul></p>");
        c.sel = Selection { anchor: Pos::new(id(&c, 1), 1), head: Pos::new(id(&c, 2), 2) };
        c.delete_selection();
        assert!(xml(&c).starts_with("<title>T</title>\n<pre lang=\"plaintext\"><code>cbold</code></pre>\n<ul>"), "{}", xml(&c));
        // Nor does a drop open blocks that can't hold children.
        let mut c = doc("<title>T</title><hr/><p>a</p>");
        let (hr, a) = (id(&c, 1), id(&c, 2));
        assert!(!c.move_blocks(&[a], hr, DropPlace::FirstChild));
        // Found by the fuzzer: dropped files went in as a code block's or a divider's
        // children, which nothing shows or saves; they go after it.
        let mut c = doc("<title>T</title><pre lang=\"rust\"><code>c</code></pre><hr/>");
        let (code, hr) = (id(&c, 1), id(&c, 2));
        c.insert_blocks_at(vec![Block::text("x")], code, DropPlace::FirstChild);
        c.insert_blocks_at(vec![Block::text("y")], hr, DropPlace::FirstChild);
        assert_eq!(xml(&c), "<title>T</title>\n<pre lang=\"rust\"><code>c</code></pre>\n<p>x</p>\n<hr/>\n<p>y</p>\n");
    }

    /// Found by the fuzzer: ⌘B or a color with blocks selected (Esc, a marquee, cells) styled a
    /// code block among them, which saving then dropped.
    #[test]
    fn marks_on_selected_blocks_skip_code() {
        let mut c = doc("<title>T</title><p>a</p><pre lang=\"rust\"><code>fn</code></pre>");
        let (p, code) = (id(&c, 1), id(&c, 2));
        c.select_blocks(p, code);
        let ids = c.block_sel_ids();
        assert_eq!(ids, [p, code]);
        c.apply_marks_to_blocks(&ids, |m| m.bold = true);
        c.apply_marks_to_blocks(&ids, |m| m.text_color = Some(ColorName("red".into())));
        assert_eq!(xml(&c), "<title>T</title>\n<p><span text-color=\"red\"><b>a</b></span></p>\n<pre lang=\"rust\"><code>fn</code></pre>\n");
        assert!(c.block(code).unwrap().text.runs.iter().all(|r| r.marks == Marks::default()));
    }

    /// Found by the fuzzer: Markdown with a quote pasted on an empty folded heading left the
    /// caret on the quote itself (no place for a caret): the end of what was pasted was looked
    /// for among the blocks on screen, and the fold hid it.
    #[test]
    fn paste_after_a_folded_heading_puts_the_caret_in_it() {
        for md in ["> 引\n>\n> 二段", "| a |\n| - |\n| b |"] {
            let mut c = doc("<title>T</title><h1 folded=\"true\"></h1><p>藏</p>");
            c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
            c.paste_markdown(md);
            c.reveal_caret();
            let h = c.sel.head.block;
            assert!(c.units().iter().any(|u| u.id == h && u.text), "{md:?}: caret on {:?} in\n{}", c.block(h).map(|b| &b.kind), xml(&c));
            assert_eq!(c.text_of(h).unwrap().text, if md.starts_with('>') { "二段" } else { "b" });
        }
    }

    /// Found by the fuzzer: ⌘⇧↓ on blocks ending in a picture, with a folded heading next, put
    /// the heading above them; the fold hid the picture and the selection's end jumped to the
    /// document's first place (here a table cell), across the table's edge.
    #[test]
    fn a_selection_end_on_a_picture_a_fold_hides_stays_on_it() {
        let mut c = doc("<title>T</title><table><tr><td><p>c</p></td></tr></table><p>a</p><img src=\"x.png\"/><h1 folded=\"true\">H</h1><p>藏</p>");
        let [a, img, h] = [1, 2, 3].map(|i| c.doc.blocks[i].id);
        c.sel = Selection { anchor: Pos::new(a, 0), head: Pos::new(img, 0) };
        c.move_block(h, a, false);
        assert_eq!(c.sel, Selection { anchor: Pos::new(a, 0), head: Pos::new(img, 0) });
        c.reveal_caret();
        assert!(c.units().iter().any(|u| u.id == img), "{}", xml(&c));
    }

    /// #237: the unused-asset sweep reads the disk, so an editor has to say
    /// what it can still bring back — the document, and the snapshots behind it.
    #[test]
    fn asset_refs_keep_a_picture_undo_can_bring_back() {
        let mut c = doc("<title>T</title><img src=\"/lib/.assets/a.png\"/><p>x</p>");
        assert_eq!(c.asset_refs(), ["/lib/.assets/a.png".to_string()]);
        c.delete_block(id(&c, 1));
        assert!(!c.asset_refs().is_empty(), "the picture is one Undo away");
        assert!(c.asset_refs().iter().any(|s| s.ends_with("a.png")));
        assert!(c.undo());
        assert_eq!(c.asset_refs(), ["/lib/.assets/a.png".to_string()]);
        // The cover is a file of the library's assets as much as a picture is.
        let c = doc("<title cover=\".assets/c.png\">T</title><p>x</p>");
        assert_eq!(c.asset_refs(), [".assets/c.png".to_string()]);
    }

    #[test]
    fn undo_keeps_folds_and_icon() {
        let mut c = doc("<title>T</title><h1>h</h1><p>a</p>");
        let h = id(&c, 1);
        c.sel = Selection::caret(Pos::new(id(&c, 2), 1));
        c.insert_text("b");
        c.toggle_fold(h);
        c.doc.icon = Some("🐱".into());
        c.undo();
        assert_eq!(c.text_of(id(&c, 1)).map(|t| t.text.as_str()), Some("h"));
        assert!(c.block(h).unwrap().folded);
        assert_eq!(c.doc.icon.as_deref(), Some("🐱"));
        assert!(xml(&c).contains("<p>a</p>"), "{}", xml(&c));
    }

    /// Side drops preserve images and captions across new/existing grids and undo.
    #[test]
    fn image_side_drop_creates_and_extends_grid() {
        for before in [false, true] {
            let mut c = doc("<img src=\"a.png\" caption=\"A\"/><p>Middle</p><img src=\"b.png\" caption=\"B\"/><img src=\"c.png\"/>");
            let (a, b, third) = (c.doc.blocks[0].id, c.doc.blocks[2].id, c.doc.blocks[3].id);
            let original = xml(&c);
            assert!(!c.move_image_beside(a, a, before));
            assert!(c.move_image_beside(b, a, before));
            let g = &c.doc.blocks[0];
            assert_eq!(g.children[usize::from(!before)].children[0].id, b);
            let pair = xml(&c);
            c.undo();
            assert_eq!(xml(&c), original);
            c.redo();
            assert_eq!(xml(&c), pair);
            assert!(c.move_image_beside(third, a, before));
            assert_eq!(c.doc.blocks[0].children.len(), 3);
            assert!(c.move_image_beside(b, third, before));
            assert_eq!(c.doc.blocks[0].children.len(), 3);
            let saved = xml(&c);
            assert_eq!(crate::docxml::serialize(&crate::docxml::parse(&saved).unwrap()), saved);
            assert_eq!(c.block(a).unwrap().id, a);
            assert_eq!(c.block(b).unwrap().id, b);
        }
    }

    /// Pictures dropped beside one make a row in their order, left or right, undone at once.
    #[test]
    fn dropped_images_beside_make_a_row() {
        for before in [false, true] {
            let mut c = doc("<img src=\"a.png\"/><p>after</p>");
            let a = c.doc.blocks[0].id;
            let original = xml(&c);
            let pics = crate::docxml::parse("<title></title><img src=\"x.png\"/><img src=\"y.png\"/>").unwrap().blocks;
            let (x, y) = (pics[0].id, pics[1].id);
            assert!(!c.insert_images_beside(vec![Block::text("no")], a, before));
            assert!(c.insert_images_beside(pics, a, before));
            let row: Vec<BlockId> = c.doc.blocks[0].children.iter().map(|col| col.children[0].id).collect();
            assert_eq!(row, if before { vec![x, y, a] } else { vec![a, x, y] });
            assert_eq!(c.sel.head.block, y);
            let saved = xml(&c);
            assert_eq!(crate::docxml::serialize(&crate::docxml::parse(&saved).unwrap()), saved);
            c.undo();
            assert_eq!(xml(&c), original);
        }
        // Not beside a paragraph.
        let mut c = doc("<p>text</p>");
        let p = c.doc.blocks[0].id;
        let pics = crate::docxml::parse("<title></title><img src=\"x.png\"/>").unwrap().blocks;
        assert!(!c.insert_images_beside(pics, p, false));
    }

    #[test]
    fn move_blocks_reorders_nests_and_undoes() {
        let mut c = doc("<title>T</title><p>a</p><p>b</p><ul><li>c</li></ul>");
        let (a, b, li) = (id(&c, 1), id(&c, 2), id(&c, 3));
        assert!(c.move_blocks(&[a], b, DropPlace::After));
        assert!(xml(&c).starts_with("<title>T</title>\n<p>b</p>\n<p>a</p>"), "{}", xml(&c));
        assert!(c.move_blocks(&[a, b], li, DropPlace::FirstChild));
        let li_el = c.block(li).unwrap();
        assert_eq!(li_el.children.iter().map(|x| x.id).collect::<Vec<_>>(), vec![a, b]);
        // Into its own subtree, or where it already is: nothing happens.
        assert!(!c.move_blocks(&[li], a, DropPlace::After));
        assert!(!c.move_blocks(&[b], a, DropPlace::After));
        c.undo();
        c.undo();
        assert!(xml(&c).starts_with("<title>T</title>\n<p>a</p>\n<p>b</p>"), "{}", xml(&c));
    }

    #[test]
    fn can_fold_follows_feishu() {
        let c = doc(concat!(
            "<title>T</title><h2>h</h2><p>plain</p><p>parent<p>child</p></p><ul><li>leaf</li><li folded=\"true\">gone</li></ul>",
            "<callout emoji=\"💡\"><ul><li>x<ul><li>y</li></ul></li></ul></callout>",
            "<table><tbody><tr><td><h2>in cell</h2></td></tr></tbody></table>"
        ));
        fn walk(list: &[Block], t: &str) -> Option<BlockId> {
            list.iter().find_map(|b| {
                let rows = match &b.kind {
                    BlockKind::Table(tb) => tb.rows.iter().flat_map(|r| r.iter()).find_map(|cell| walk(&cell.blocks, t)),
                    _ => None,
                };
                (b.text.text == t).then_some(b.id).or(rows).or_else(|| walk(&b.children, t))
            })
        }
        let find = |t: &str| walk(&c.doc.blocks, t).unwrap();
        assert!(c.can_fold(find("h")));
        assert!(!c.can_fold(find("plain")));
        assert!(c.can_fold(find("parent")));
        assert!(!c.can_fold(find("leaf")));
        // A list item stays foldable while marked folded, even with no children.
        assert!(c.can_fold(find("gone")));
        assert!(!c.can_fold(find("x")));
        assert!(!c.can_fold(find("in cell")));
    }

    #[test]
    fn undo_history_is_bounded() {
        let mut c = doc("<title>T</title><p>a</p>");
        for _ in 0..UNDO_STEPS + 10 {
            c.checkpoint(EditKind::Other);
        }
        assert_eq!(c.undo.len(), UNDO_STEPS);
        // Huge steps: memory wins, down to the minimum.
        for _ in 0..UNDO_MIN_STEPS + 5 {
            c.push_undo(Snapshot { doc: Document::default(), sel: c.sel, bytes: UNDO_BYTES / 4 });
        }
        assert_eq!(c.undo.len(), UNDO_MIN_STEPS);
        assert!(c.undo());
    }

    #[test]
    fn unfolding_to_a_heading_is_saved() {
        let mut c = doc("<title>T</title><h1 folded=\"true\">A</h1><h2>B</h2><p>b1</p>");
        let b = c.doc.blocks[1].id;
        c.dirty = false;
        c.unfold_to(b);
        assert!(c.dirty);
        assert_eq!(xml(&c), "<title>T</title>\n<h1>A</h1>\n<h2>B</h2>\n<p>b1</p>\n");
        // Nothing hidden: nothing to save.
        c.dirty = false;
        c.unfold_to(b);
        assert!(!c.dirty);
    }

    #[test]
    fn folding_moves_hidden_caret_and_enter_skips_section() {
        let mut c = doc("<title>T</title><h1>A</h1><p>a1</p><h2>B</h2><p>b1</p><h1>C</h1>");
        let (a, b1) = (id(&c, 1), id(&c, 4));
        c.sel = Selection::caret(Pos::new(b1, 1));
        c.toggle_fold(a);
        assert!(c.dirty);
        assert_eq!(c.sel.head, Pos::new(a, 1));
        assert_eq!(c.units().len(), 3);
        c.enter();
        assert_eq!(xml(&c), "<title>T</title>\n<h1 folded=\"true\">A</h1>\n<p>a1</p>\n<h2>B</h2>\n<p>b1</p>\n<h1></h1>\n<h1>C</h1>\n");
    }

    #[test]
    fn undo_into_a_folded_block_puts_the_caret_on_the_fold() {
        // fuzz seed 1470: a selection inside a cell taken before an edit; the block holding one end
        // folded after it; undo put that end back in the hidden block (folds stay outside the
        // history), out of the cell's units, so the selection crossed the table's edge
        let mut c = doc("<title>T</title><p>top</p><table><tbody><tr><td><p>A<p>B</p></p><p>C</p></td></tr></tbody></table>");
        let (a, b, cc) = (id(&c, 2), id(&c, 3), id(&c, 4));
        c.sel = Selection { anchor: Pos::new(b, 0), head: Pos::new(cc, 1) };
        c.insert_text("x");
        c.toggle_fold(a);
        assert!(c.undo());
        assert_eq!(c.sel, Selection::caret(Pos::new(a, 1)), "the caret on the folded block, not in what it hides");
        let us = c.units();
        assert!(us.iter().any(|u| u.id == a && u.scope.is_some()), "still in the cell");
        assert!(c.redo());
        assert_eq!(c.sel, Selection::caret(Pos::new(a, 1)));
        // with nothing hidden the selection comes back as it was
        let mut c = doc("<title>T</title><p>top</p><table><tbody><tr><td><p>A<p>B</p></p><p>C</p></td></tr></tbody></table>");
        let (b, cc) = (id(&c, 3), id(&c, 4));
        c.sel = Selection { anchor: Pos::new(b, 0), head: Pos::new(cc, 1) };
        c.insert_text("x");
        assert!(c.undo());
        assert_eq!(c.sel, Selection { anchor: Pos::new(b, 0), head: Pos::new(cc, 1) });
    }

    #[test]
    fn backspace_at_body_start_stays_in_body() {
        // Text, empty or not, never goes into the title, and no undo step is spent.
        for body in ["abc", ""] {
            let mut c = doc(&format!("<title>T</title><p>{body}</p>"));
            let b = id(&c, 1);
            c.sel = Selection::caret(Pos::new(b, 0));
            let steps = c.undo.len();
            c.backspace();
            c.delete_to_start();
            assert_eq!(xml(&c), format!("<title>T</title>\n<p>{body}</p>\n"));
            assert_eq!(c.sel.head, Pos::new(b, 0));
            assert_eq!(c.undo.len(), steps);
        }
        // An empty first line goes when text follows, caret moves down.
        let mut c = doc("<title>T</title><p></p><h2>x</h2>");
        c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
        c.backspace();
        assert_eq!(xml(&c), "<title>T</title>\n<h2>x</h2>\n");
        assert_eq!(c.sel.head, Pos::new(id(&c, 1), 0));
        // Formatted blocks first turn into a paragraph, then stay put.
        for src in ["<ul><li>a</li></ul>", "<h1>a</h1>", "<blockquote><p>a</p></blockquote>", "<checkbox done=\"false\">a</checkbox>"] {
            let mut c = doc(&format!("<title>T</title>{src}"));
            let first = c.units()[1].id;
            c.sel = Selection::caret(Pos::new(first, 0));
            c.backspace();
            assert_eq!(xml(&c), "<title>T</title>\n<p>a</p>\n", "{src}");
            c.backspace();
            assert_eq!(xml(&c), "<title>T</title>\n<p>a</p>\n", "{src}");
            assert_ne!(c.sel.head.block, TITLE);
        }
        // 退格键回到标题 brings the old merge back.
        let mut c = doc("<title>T</title><p>a</p>");
        c.backspace_to_title = true;
        c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
        c.backspace();
        assert_eq!(c.doc.title.text, "Ta");
        assert_eq!(c.sel.head, Pos::new(TITLE, 1));
        // Delete at the end of the title still pulls the body up.
        let mut c = doc("<title>T</title><p>a</p><p>b</p>");
        c.sel = Selection::caret(Pos::new(TITLE, 1));
        c.delete_forward();
        assert_eq!(xml(&c), "<title>Ta</title>\n<p>b</p>\n");
    }

    #[test]
    fn enter_splits_and_backspace_merges() {
        let mut c = doc("<title>T</title><p>hello world</p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 5));
        c.enter();
        assert_eq!(c.units().len(), 3);
        assert_eq!(c.text_of(c.sel.head.block).unwrap().text, " world");
        c.backspace();
        assert_eq!(xml(&c), "<title>T</title>\n<p>hello world</p>\n");
        assert_eq!(c.sel.head, Pos::new(b, 5));
    }

    #[test]
    fn code_enter_keeps_indent_and_down_leaves_last_block() {
        let mut c = doc("<title>T</title><pre lang=\"py\"><code>def f():\n    x</code></pre>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, c.len_of(b)));
        c.enter();
        c.insert_text("y");
        assert!(xml(&c).contains("<pre lang=\"python\"><code>def f():\n    x\n    y</code></pre>"), "{}", xml(&c));
        let t = c.trailing_line();
        assert_ne!(t, b);
        assert_eq!(c.trailing_line(), t);
        assert!(xml(&c).ends_with("</pre>\n<p></p>\n"), "{}", xml(&c));
    }

    #[test]
    fn copy_text_has_no_markdown_marks() {
        let mut c = doc("<title>T</title><h2>Head</h2><p>a <b>b</b></p><ul><li>one</li></ul>");
        let us = c.units();
        assert!(c.copied().is_none());
        let marks = |t: &str| ["#", "- ", "**", "*", "`"].iter().any(|m| t.contains(m));
        // Inside one block: the text as it reads.
        c.sel = Selection { anchor: Pos::new(us[2].id, 0), head: Pos::new(us[2].id, 3) };
        assert_eq!(c.copied().unwrap().0, "a b");
        // Across blocks, from the title, or blocks selected: still the plain text.
        c.sel = Selection { anchor: Pos::new(us[1].id, 0), head: Pos::new(us[3].id, 3) };
        let t = c.copied().unwrap().0;
        assert!(!marks(&t) && t.contains("Head") && t.contains("a b") && t.contains("one"), "{t:?}");
        c.sel = Selection { anchor: Pos::new(TITLE, 0), head: Pos::new(us[2].id, 1) };
        assert_eq!(c.copied().unwrap().0, "T\nHead\na");
        c.select_block(us[1].id);
        c.block_sel_move(true, true);
        c.block_sel_move(true, true);
        let (t, blocks) = c.copied().unwrap();
        assert!(!marks(&t) && t.contains("Head") && t.contains("a b") && t.contains("one"), "{t:?}");
        assert_eq!(blocks.len(), 3);
    }

    #[test]
    fn caret_on_picture_copies_and_cuts_it() {
        let mut c = doc("<title>T</title><p>a</p><img href=\"x.png\"/><p>b</p>");
        let us = c.units();
        c.sel = Selection::caret(Pos::new(us[2].id, 0));
        let (_, blocks) = c.copied().expect("a clicked picture is selected");
        assert!(matches!(blocks[..], [Block { kind: BlockKind::Image { .. }, .. }]));
        assert!(c.caret_on_atomic());
        c.backspace();
        assert_eq!(c.doc.blocks.len(), 2);
        c.sel = Selection::caret(Pos::new(us[1].id, 1));
        assert!(!c.caret_on_atomic() && c.copied().is_none());
    }

    #[test]
    fn backspace_stays_inside_table_cells() {
        let src = "<title>T</title><p>ab</p><table><tr><td><p>x</p></td><td><p></p><p>y</p></td></tr></table>";
        let mut c = doc(src);
        let us = c.units();
        // Start of the first cell: nothing happens, however often.
        c.sel = Selection::caret(Pos::new(us[2].id, 0));
        c.backspace();
        c.backspace();
        assert_eq!(xml(&c), xml(&doc(src)));
        assert!(!c.in_block_mode());
        // An empty first line of a cell goes; the next one takes the caret.
        c.sel = Selection::caret(Pos::new(us[3].id, 0));
        c.backspace();
        assert_eq!(c.sel.head, Pos::new(us[4].id, 0));
        assert!(xml(&c).contains("<td><p>y</p></td>"), "{}", xml(&c));
        // Then it stays put too.
        c.backspace();
        assert!(xml(&c).contains("<td><p>x</p></td><td><p>y</p></td>"), "{}", xml(&c));
        assert_eq!(c.sel.head, Pos::new(us[4].id, 0));
        assert!(!c.in_block_mode());
        // Delete at the end of a cell doesn't pull the next one in.
        c.sel = Selection::caret(Pos::new(us[2].id, 1));
        c.delete_forward();
        assert!(xml(&c).contains("<td><p>x</p></td><td><p>y</p></td>"), "{}", xml(&c));
    }

    #[test]
    fn backspace_in_empty_cell_selects_then_deletes_table() {
        let mut c = doc("<title>T</title><p>ab</p><table><tr><td><p>x</p></td><td><p></p></td></tr></table><p>cd</p>");
        let us = c.units();
        c.sel = Selection::caret(Pos::new(us[3].id, 0));
        c.backspace();
        assert!(c.in_block_mode());
        assert!(xml(&c).contains("<table>"), "{}", xml(&c));
        c.delete_selected_blocks();
        assert!(!xml(&c).contains("<table>"), "{}", xml(&c));
        // A nested table goes first, leaving the outer one.
        let mut c = doc("<title>T</title><table><tr><td><table><tr><td><p></p></td></tr></table></td><td><p>y</p></td></tr></table>");
        let us = c.units();
        c.sel = Selection::caret(Pos::new(us[1].id, 0));
        c.backspace();
        c.delete_selected_blocks();
        assert_eq!(xml(&c).matches("<table>").count(), 1, "{}", xml(&c));
    }

    #[test]
    fn backspace_after_table_selects_then_deletes_it() {
        let mut c = doc("<title>T</title><p>ab</p><table><tr><td><p>x</p></td><td><p></p></td></tr></table><p></p>");
        let last = c.units().last().unwrap().id;
        c.sel = Selection::caret(Pos::new(last, 0));
        // Empty line goes, table is selected.
        c.backspace();
        assert!(c.in_block_mode());
        assert!(xml(&c).contains("<table>"), "{}", xml(&c));
        assert!(!xml(&c).ends_with("<p></p>\n"), "{}", xml(&c));
        // Next Backspace (block mode) removes the table, caret lands on "ab".
        c.delete_selected_blocks();
        assert!(!xml(&c).contains("<table>"), "{}", xml(&c));
        assert_eq!(c.text_of(c.sel.head.block).unwrap().text, "ab");
        assert_eq!(c.sel.head.offset, 2);
        // And deletion keeps going through the text.
        c.backspace();
        assert_eq!(c.text_of(c.sel.head.block).unwrap().text, "a");

        // A non-empty line after the table stays; only the table is selected.
        let mut c = doc("<title>T</title><table><tr><td><p>x</p></td></tr></table><p>keep</p>");
        let last = c.units().last().unwrap().id;
        c.sel = Selection::caret(Pos::new(last, 0));
        c.backspace();
        assert!(c.in_block_mode());
        c.delete_selected_blocks();
        assert_eq!(xml(&c), "<title>T</title>\n<p>keep</p>\n");
    }

    #[test]
    fn a_table_caption_survives_editing_saving_and_reopening() {
        let mut c = doc("<title>T</title><table><tr><td><p>a</p></td></tr></table><p>b</p>");
        let t = c.doc.blocks[0].id;
        // 编辑表注:界面按 Typing 检查点后直接改表字段。
        c.checkpoint(EditKind::Typing);
        let Some(b) = c.block_mut(t) else { panic!() };
        let BlockKind::Table(tt) = &mut b.kind else { panic!("table expected") };
        tt.caption = Some("材料 $x^2$".into());
        let saved = xml(&c);
        assert!(saved.contains("<table caption=\"材料 $x^2$\">"), "{saved}");
        // 保存后重开:表注仍在,原样再存一次一个字节都不变。
        let mut c2 = doc(&saved);
        let t2 = c2.doc.blocks[0].id;
        let BlockKind::Table(t2t) = &c2.doc.blocks[0].kind else { panic!() };
        assert_eq!(t2t.caption.as_deref(), Some("材料 $x^2$"));
        assert_eq!(xml(&c2), saved);
        // 清空表注等于没有:不写属性,读回是 None。
        c2.checkpoint(EditKind::Typing);
        let BlockKind::Table(t3) = &mut c2.block_mut(t2).unwrap().kind else { panic!() };
        t3.caption = None;
        assert!(!xml(&c2).contains("caption="), "{}", xml(&c2));
        // 撤销回到有表注的版本。
        assert!(c2.undo());
        assert!(xml(&c2).contains("caption=\"材料 $x^2$\""));
        // 最初那次编辑也只是一步撤销。
        assert!(c.undo());
        assert!(!xml(&c).contains("caption="));
    }

    #[test]
    fn delete_before_table_selects_it() {
        let mut c = doc("<title>T</title><p>ab</p><table><tr><td><p>x</p></td></tr></table>");
        let a = id(&c, 1);
        c.sel = Selection::caret(Pos::new(a, 2));
        c.delete_forward();
        assert!(c.in_block_mode());
        c.delete_selected_blocks();
        assert!(!xml(&c).contains("<table>"), "{}", xml(&c));
    }

    #[test]
    fn tab_steps_through_table_cells() {
        let mut c = doc("<title>T</title><table><tr><td><p></p></td><td><p></p></td></tr></table><p></p>");
        let a = id(&c, 1);
        c.sel = Selection::caret(Pos::new(a, 0));
        c.insert_text("a");
        assert!(c.cell_step(true));
        c.insert_text("b");
        assert!(c.cell_step(true));
        c.insert_text("c");
        assert!(c.cell_step(false));
        assert!(c.cell_step(false));
        c.insert_text("X");
        let out = xml(&c);
        assert!(out.contains("<td><p>aX</p></td>"), "{out}");
        assert!(out.contains("<td><p>b</p></td>"), "{out}");
        assert!(out.contains("<td><p>c</p></td>"), "{out}");
        assert_eq!(out.matches("<tr>").count(), 2, "{out}");
        let p = c.units().last().unwrap().id;
        c.sel = Selection::caret(Pos::new(p, 0));
        assert!(!c.cell_step(true));
    }

    #[test]
    fn up_down_keep_the_table_column() {
        let row = |r: usize| format!("<tr>{}</tr>", ["A", "B", "C"].map(|k| format!("<td><p>{k}{r}</p></td>")).concat());
        let c = doc(&format!("<title>T</title><p>before</p><table>{}{}{}</table><p>after</p>", row(1), row(2), row(3)));
        let us = c.units();
        let at = |name: &str| us.iter().position(|u| c.text_of(u.id).is_some_and(|t| t.text == name)).unwrap();
        let name = |k: Option<usize>| k.map(|k| c.text_of(us[k].id).unwrap().text.clone());
        assert_eq!(name(c.cell_vertical(&us, at("B2"), false).unwrap()).as_deref(), Some("B1"));
        assert_eq!(name(c.cell_vertical(&us, at("B2"), true).unwrap()).as_deref(), Some("B3"));
        assert_eq!(name(c.cell_vertical(&us, at("C1"), false).unwrap()).as_deref(), Some("before"));
        assert_eq!(name(c.cell_vertical(&us, at("A3"), true).unwrap()).as_deref(), Some("after"));
        assert_eq!(c.cell_vertical(&us, at("before"), true), None);
        let c = doc("<title>T</title><table><tr><td><p>a</p></td><td><p>b</p></td></tr></table>");
        let us = c.units();
        assert_eq!(c.cell_vertical(&us, 1, true), Some(None));
        // A cell holding two paragraphs steps between them first.
        let c = doc("<title>T</title><table><tr><td><p>x</p><p>y</p></td></tr><tr><td><p>z</p></td></tr></table>");
        let us = c.units();
        assert_eq!(c.cell_vertical(&us, 1, true), None);
        assert_eq!(c.cell_vertical(&us, 2, true), Some(Some(3)));
        assert_eq!(c.cell_vertical(&us, 3, false), Some(Some(2)));
    }

    #[test]
    fn typed_url_becomes_link() {
        let mut c = doc("<title>T</title><p></p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 0));
        c.insert_text("见 www.a.com/x).");
        c.insert_text(" ");
        assert!(c.autolink());
        c.insert_text("https:// ");
        assert!(!c.autolink());
        assert!(xml(&c).contains("<p>见 <a href=\"https://www.a.com/x\">www.a.com/x</a>). https:// </p>"), "{}", xml(&c));
    }

    /// 中英文之间自动加空格 (#293): typing, IME commits of several characters,
    /// code blocks left alone; 整理本文空格 over title, folded, table and nested
    /// text in one undo step, the caret kept on its character.
    #[test]
    fn cjk_spacing_typed_and_whole_document() {
        let mut c = doc("<title>T</title><p>用</p><pre lang=\"go\"><code>中a</code></pre>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, "用".len()));
        for s in ["i", "Phone", "拍了3张", " ", "a"] {
            c.insert_text(s);
            c.space_typed(s.len());
        }
        assert_eq!(c.text_of(b).unwrap().text, "用 iPhone 拍了 3 张 a");
        assert_eq!(c.sel.head.offset, c.text_of(b).unwrap().len());
        let code = id(&c, 2);
        c.sel = Selection::caret(Pos::new(code, "中a".len()));
        c.insert_text("文");
        assert!(!c.space_typed("文".len()));
        assert_eq!(c.text_of(code).unwrap().text, "中a文");

        let mut c = doc("<title>标题v2</title><h2 folded=\"true\">折叠a</h2><p>藏b</p><table><tr><td><p>格c</p></td></tr></table><ul><li>一<ul><li>二d</li></ul></li></ul><pre><code>码e</code></pre>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, "折叠a".len()));
        let before = xml(&c);
        assert_eq!(c.space_document(), 5);
        let after = xml(&c);
        for t in ["标题 v2", "折叠 a", "藏 b", "格 c", "二 d", "码e"] { assert!(after.contains(t), "{t}: {after}"); }
        assert_eq!(c.sel.head.offset, "折叠 a".len());
        assert_eq!(c.space_document(), 0);
        c.undo();
        assert_eq!(xml(&c), before);
    }

    #[test]
    fn list_enter_on_empty_exits() {
        let mut c = doc("<title>T</title><ul><li>a</li></ul>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 1));
        c.enter();
        c.enter();
        assert!(xml(&c).contains("<ul>\n  <li>a</li>\n</ul>\n<p></p>"), "{}", xml(&c));
    }

    #[test]
    fn markdown_shortcuts() {
        let mut c = doc("<title>T</title><p></p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 0));
        for ch in ["#", "#", " "] {
            c.insert_text(ch);
        }
        assert!(c.markdown_block_shortcut());
        assert!(matches!(c.kind_of(b), Some(BlockKind::Heading { level: 2, .. })));
        c.insert_text("a**b*");
        assert!(!c.markdown_inline_shortcut());
        c.insert_text("*");
        assert!(c.markdown_inline_shortcut());
        assert_eq!(xml(&c), "<title>T</title>\n<h2>a<b>b</b></h2>\n");
        c.undo();
        assert_eq!(c.text_of(b).unwrap().text, "a**b**");
    }

    #[test]
    fn a_divider_in_a_cell_has_a_line_after_it() {
        // #602: the paragraph after a divider put in a cell is in that cell, not the next one
        let mut c = doc("<title>T</title><table><colgroup><col width=\"100\"/><col width=\"100\"/></colgroup><tbody><tr><td><p>a</p></td><td><p>b</p></td></tr></tbody></table>");
        let a = c.units().iter().find(|u| c.is_in_table(u.id)).unwrap().id;
        c.sel = Selection::caret(Pos::new(a, 1));
        let d = c.insert_block(Block::new(BlockKind::Divider, RichText::default()));
        let p = c.ensure_paragraph_after(d);
        assert_eq!(c.cell_of(p), c.cell_of(a));
        assert!(xml(&c).contains("<td><p>a</p><hr/><p></p></td><td><p>b</p></td>"), "{}", xml(&c));
    }

    #[test]
    fn selected_cells_turn_into_equations() {
        // 转为公式 on the cell toolbar: each selected cell's words become an equation, in one undo step
        let src = "<title>T</title><table><colgroup><col width=\"100\"/><col width=\"100\"/><col width=\"100\"/></colgroup><tbody><tr><td><p>a+b</p></td><td><p>x^2</p><p></p></td><td><p>keep</p></td></tr></tbody></table>";
        let mut c = doc(src);
        let table = c.doc.blocks[0].id;
        c.select_cells(crate::editor::table_ops::CellSel { table, anchor: (0, 0), head: (0, 1), kind: crate::editor::table_ops::CellSelKind::Range });
        assert_eq!(c.cells_to_equations(), 2);
        let out = xml(&c);
        assert!(out.contains("<td><p><latex>a+b</latex></p></td><td><p><latex>x^2</latex></p><p></p></td><td><p>keep</p></td>"), "{out}");
        c.undo();
        assert!(xml(&c).contains("<td><p>a+b</p></td><td><p>x^2</p><p></p></td>"), "{}", xml(&c));
    }

    #[test]
    fn equations_in_table_cells() {
        // a cell's paragraph takes an equation as the page's does: `$…$` typed, the selection turned
        let src = "<title>T</title><table><colgroup><col width=\"100\"/><col width=\"100\"/></colgroup><tbody><tr><td><p></p></td><td><p>a+b</p></td></tr></tbody></table>";
        let mut c = doc(src);
        let cells: Vec<BlockId> = c.units().iter().filter(|u| c.is_in_table(u.id)).map(|u| u.id).collect();
        assert_eq!(cells.len(), 2);
        c.sel = Selection::caret(Pos::new(cells[0], 0));
        c.insert_text("$x^2$");
        assert!(c.markdown_inline_shortcut());
        c.sel = Selection { anchor: Pos::new(cells[1], 0), head: Pos::new(cells[1], 3) };
        assert!(c.selection_to_equation().is_some());
        let out = xml(&c);
        assert!(out.contains("<td><p><latex>x^2</latex></p></td><td><p><latex>a+b</latex></p></td>"), "{out}");
        // and back from DocxXML and Markdown alike
        assert_eq!(crate::docxml::serialize(&crate::docxml::parse(&out).unwrap()), out);
        let md = crate::markdown::write_file(&c.doc, "", None);
        assert!(md.contains("| $x^2$ | $a+b$ |"), "{md}");
        let back = crate::markdown::parse_file(&md, "t", None);
        assert_eq!(crate::markdown::write_file(&back, "", None), md);
        let BlockKind::Table(t) = &back.blocks[0].kind else { panic!("{md}") };
        assert_eq!(t.rows[0][1].blocks[0].text.runs[0].marks.inline.as_ref().and_then(Inline::equation), Some("a+b"));
    }

    #[test]
    fn markdown_equations() {
        for (typed_text, src) in [
            ("x $a^2$", Some("a^2")),
            ("x $$b$$", Some("b")),
            ("x$a$", None),
            ("$ $", None),
            ("价格：$5", None),
            ("QPS：$1000 / 30 = 33$", Some("1000 / 30 = 33")),
            ("外推：$1 \\\\times 2 = 2$", Some("1 \\times 2 = 2")),
        ] {
            let mut c = doc("<title>T</title><p></p>");
            let b = id(&c, 1);
            c.sel = Selection::caret(Pos::new(b, 0));
            typed(&mut c, typed_text);
            let t = c.text_of(b).unwrap().text.clone();
            match src {
                Some(src) => {
                    let at = t.rfind(EQUATION).unwrap();
                    assert_eq!(c.equation_source(Pos::new(b, at)).as_deref(), Some(src), "{typed_text}");
                    assert_eq!(c.sel.head.offset, t.len());
                }
                None => assert!(!t.contains(EQUATION), "{typed_text}"),
            }
        }
    }

    /// #69: `$$` (or `$$$$`) typed first, the caret moved between them and the
    /// source typed there: an equation once the caret leaves, not before.
    #[test]
    fn equation_delimiters_first() {
        for (pair, inside, source) in [("$$", 1, "X_t"), ("$$$$", 2, "\\frac{a}{b}")] {
            for after in ["", " cd"] {
                let mut c = doc("<title>T</title><p></p>");
                let b = id(&c, 1);
                c.sel = Selection::caret(Pos::new(b, 0));
                typed(&mut c, &format!("ab {pair}{after}"));
                c.sel = Selection::caret(Pos::new(b, 3 + inside));
                typed(&mut c, source);
                assert!(!c.equation_on_leave(), "still inside");
                assert!(!c.text_of(b).unwrap().text.contains(EQUATION));
                let raw = c.text_of(b).unwrap().text.clone();
                c.sel = Selection::caret(Pos::new(b, raw.len()));
                assert!(c.equation_on_leave());
                assert_eq!(c.equation_source(Pos::new(b, 3)).as_deref(), Some(source.replace("\\\\", "\\").as_str()));
                assert_eq!(c.text_of(b).unwrap().text, format!("ab {EQUATION}{after}"));
                assert_eq!(c.sel.head.offset, c.text_of(b).unwrap().len(), "the caret stays after the text");
                assert!(!c.equation_on_leave(), "once");
                c.undo();
                assert_eq!(c.text_of(b).unwrap().text, raw);
            }
        }
        // Left by moving before the pair: the caret keeps its place.
        let mut c = doc("<title>T</title><p></p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 0));
        typed(&mut c, "ab $$");
        c.sel = Selection::caret(Pos::new(b, 4));
        typed(&mut c, "y");
        c.sel = Selection::caret(Pos::new(b, 1));
        assert!(c.equation_on_leave());
        assert_eq!(c.sel.head.offset, 1);
        assert_eq!(c.equation_source(Pos::new(b, 3)).as_deref(), Some("y"));
    }

    /// What the typed closing `$` leaves alone stays text this way too: an
    /// amount, no boundary, an empty pair, a pair nobody typed in.
    #[test]
    fn equation_delimiters_first_rules() {
        for (text, inside, typed_in) in [("$$", 1, "5 and 6 "), ("x$$", 2, "a"), ("$ $", 1, "")] {
            let mut c = doc("<title>T</title><p></p>");
            let b = id(&c, 1);
            c.sel = Selection::caret(Pos::new(b, 0));
            typed(&mut c, text);
            c.sel = Selection::caret(Pos::new(b, inside));
            typed(&mut c, typed_in);
            let len = c.text_of(b).unwrap().len();
            c.sel = Selection::caret(Pos::new(b, len));
            assert!(!c.equation_on_leave(), "{text} {typed_in}");
            assert!(!c.text_of(b).unwrap().text.contains(EQUATION), "{text} {typed_in}");
        }
        let mut c = doc("<title>T</title><p>$a$ b</p>");
        let b = id(&c, 1);
        // The caret only passing through: nothing typed between the pair.
        c.sel = Selection::caret(Pos::new(b, 1));
        assert!(!c.equation_on_leave());
        c.sel = Selection::caret(Pos::new(b, 5));
        assert!(!c.equation_on_leave());
    }

    #[test]
    fn equation_edits_coalesce() {
        let mut c = doc("<title>T</title><p>ab</p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 1));
        let p = c.insert_equation("").unwrap();
        c.break_coalescing();
        for s in ["x", "x^", "x^2"] {
            c.set_equation_source(p, s);
        }
        assert_eq!(c.equation_source(p).as_deref(), Some("x^2"));
        c.undo();
        assert_eq!(c.equation_source(p).as_deref(), Some(""));
        c.undo();
        assert_eq!(c.text_of(b).unwrap().text, "ab");
    }

    #[test]
    fn tab_indents_under_previous() {
        let mut c = doc("<title>T</title><ul><li>a</li><li>b</li><li>c</li></ul>");
        let b = id(&c, 2);
        c.sel = Selection::caret(Pos::new(b, 0));
        c.indent();
        assert_eq!(c.doc.blocks.len(), 2);
        assert_eq!(c.doc.blocks[0].children.len(), 1);
        c.outdent();
        assert_eq!(c.doc.blocks.len(), 3);
    }

    #[test]
    fn cross_block_delete() {
        let mut c = doc("<title>T</title><p>abc</p><hr/><h1>def</h1>");
        let a = id(&c, 1);
        let d = id(&c, 3);
        c.sel = Selection { anchor: Pos::new(a, 1), head: Pos::new(d, 2) };
        c.backspace();
        assert_eq!(xml(&c), "<title>T</title>\n<p>af</p>\n");
    }

    #[test]
    fn ordered_numbering() {
        let c = doc("<title>T</title><ol><li>a</li><li>b</li></ol><p>x</p><ol><li seq=\"5\">c</li><li>d</li></ol>");
        let bl = &c.doc.blocks;
        assert_eq!(ordered_number(bl, 1), 2);
        assert_eq!(ordered_number(bl, 4), 6);
        assert_eq!(ordered_marker(3, 1), "c.");
        assert_eq!(ordered_marker(4, 2), "iv.");
    }

    #[test]
    fn paste_multiline() {
        let mut c = doc("<title>T</title><p>xy</p>");
        let a = id(&c, 1);
        c.sel = Selection::caret(Pos::new(a, 1));
        c.paste_text("1\n2\n3");
        assert_eq!(xml(&c), "<title>T</title>\n<p>x1</p>\n<p>2</p>\n<p>3y</p>\n");
        assert_eq!(c.sel.head.offset, 1);
    }

    #[test]
    fn paste_markdown_targets() {
        // An empty paragraph gets block rules.
        let mut c = doc("<title>T</title><p></p>");
        c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
        c.paste_markdown("# H\n- a\n**b**");
        assert_eq!(xml(&c), "<title>T</title>\n<h1>H</h1>\n<ul>\n  <li>a</li>\n</ul>\n<p><b>b</b></p>\n");
        // A non-empty one only inline rules, one paragraph per line.
        let mut c = doc("<title>T</title><p>xy</p>");
        c.sel = Selection::caret(Pos::new(id(&c, 1), 1));
        c.paste_markdown("# H\n**b**");
        assert_eq!(xml(&c), "<title>T</title>\n<p>x# H</p>\n<p><b>b</b>y</p>\n");
        // The title takes the first line; the rest starts the body.
        let mut c = doc("<title>T</title><p>body</p>");
        c.sel = Selection::caret(Pos::new(TITLE, 1));
        c.paste_markdown("A\nB");
        assert_eq!(xml(&c), "<title>TA</title>\n<p>B</p>\n<p>body</p>\n");
        assert_eq!(c.sel.head, Pos::new(id(&c, 1), 1));
    }

    #[test]
    fn paste_markdown_display_math_into_nonempty_block() {
        let mut c = doc("<title>T</title><p>x</p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 1));
        c.paste_markdown("$$\nV = I R\n$$\nafter");
        assert_eq!(c.doc.blocks[0].text.text, "x");
        assert_eq!(c.doc.blocks[1].text.text, EQUATION);
        let equation = c.doc.blocks.iter().find(|b| b.text.text == EQUATION).unwrap();
        assert_eq!(c.equation_source(Pos::new(equation.id, 0)).as_deref(), Some("V = I R"));
        assert!(c.doc.blocks.iter().any(|b| b.text.text == "after"));
    }

    #[test]
    fn paste_images_at_selection_undo_and_round_trip() {
        for (body, range, before, after) in [
            ("前后", 3..3, "前", "后"),
            ("前删除后", 3..9, "前", "后"),
            ("", 0..0, "", ""),
        ] {
            let mut c = doc(&format!("<title>T</title><p>{body}</p>"));
            let p = id(&c, 1);
            c.sel = Selection { anchor: Pos::new(p, range.start), head: Pos::new(p, range.end) };
            let original = xml(&c);
            let selection = c.sel;
            let images = crate::docxml::parse("<title></title><img src=\"a.png\"/><img src=\"b.png\"/><p></p>").unwrap();
            c.paste_blocks(images.blocks);
            let blocks = &c.doc.blocks;
            let first = usize::from(!before.is_empty());
            assert_eq!(blocks.len(), first + 3);
            if first > 0 { assert_eq!(blocks[0].text.text, before); }
            assert!(matches!(&blocks[first].kind, BlockKind::Image { src, .. } if src == "a.png"));
            assert!(matches!(&blocks[first + 1].kind, BlockKind::Image { src, .. } if src == "b.png"));
            assert_eq!(blocks[first + 2].text.text, after);
            assert_eq!(c.sel, Selection::caret(Pos::new(blocks[first + 2].id, 0)));
            let pasted = xml(&c);
            assert_eq!(xml(&doc(&pasted)), pasted);
            assert!(c.undo());
            assert_eq!(xml(&c), original);
            assert_eq!(c.sel, selection);
            assert!(c.redo());
            assert_eq!(xml(&c), pasted);
        }
    }

    #[test]
    fn paste_blocks_into_code_flattens() {
        let mut c = doc("<title>T</title><pre lang=\"python\"><code></code></pre>");
        c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
        let src = crate::docxml::parse("<title>x</title><ul><li><b>a</b><ul><li>b</li></ul></li></ul><p>c</p>").unwrap();
        c.paste_blocks(src.blocks);
        assert_eq!(c.text_of(id(&c, 1)).unwrap().text, "a\n  b\nc");
    }

    #[test]
    fn paste_table_into_table() {
        let mut c = doc("<title>T</title><table><tbody><tr><td><p>1</p></td><td><p>2</p></td></tr></tbody></table>");
        let cell = id(&c, 2);
        c.sel = Selection::caret(Pos::new(cell, 0));
        let src = crate::docxml::parse("<title>x</title><table><tbody><tr><td><p>a</p></td><td><p>b</p></td></tr><tr><td><p>c</p></td><td><p>d</p></td></tr></tbody></table>").unwrap();
        c.paste_blocks(src.blocks);
        let t = c.doc.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Table(t) => Some(t.clone()),
            _ => None,
        });
        let t = t.unwrap();
        let cells: Vec<String> = t.cells().map(|(_, _, c)| c.blocks[0].text.text.clone()).collect();
        assert_eq!((t.rows.len(), t.ncols()), (2, 3));
        assert_eq!(cells, ["1", "a", "b", "", "c", "d"]);
        assert!(c.cell_sel.is_some());
        // Anything else with a table drops it, with a notice.
        let mut c = doc("<title>T</title><table><tbody><tr><td><p>1</p></td></tr></tbody></table>");
        c.sel = Selection::caret(Pos::new(id(&c, 1), 1));
        let src = crate::docxml::parse("<title>x</title><p>p</p><table><tbody><tr><td><p>a</p></td></tr></tbody></table>").unwrap();
        c.paste_blocks(src.blocks);
        assert_eq!(c.notice, Some("当前位置不支持粘贴表格"));
        assert_eq!(c.text_of(id(&c, 1)).unwrap().text, "1p");
    }

    fn typed(c: &mut Core, s: &str) {
        for ch in s.chars() {
            c.insert_text(&ch.to_string());
            if ch == ' ' {
                c.markdown_block_shortcut();
            }
            if ch == '-' || ch == ' ' {
                c.markdown_divider();
            }
            c.markdown_inline_shortcut();
        }
    }

    #[test]
    fn markdown_block_triggers() {
        let cases = [
            ("- ", "<ul>\n  <li></li>\n</ul>"),
            ("+ ", "<ul>\n  <li></li>\n</ul>"),
            ("3. ", "<ol>\n  <li seq=\"3\"></li>\n</ol>"),
            ("1。 ", "<ol>\n  <li></li>\n</ol>"),
            ("【】 ", "<checkbox"),
            ("> ", "<blockquote>"),
            ("```rust ", "<pre lang=\"rust\""),
            ("--- ", "<hr/>"),
            ("*** ", "<hr/>"),
        ];
        for (input, want) in cases {
            let mut c = doc("<title>T</title><p></p>");
            let b = id(&c, 1);
            c.sel = Selection::caret(Pos::new(b, 0));
            typed(&mut c, input);
            assert!(xml(&c).contains(want), "{input:?} -> {}", xml(&c));
        }
        // Full-width markers from a Chinese input method, then a half-width space.
        for (input, want) in [
            ("＃ ", "<h1>"),
            ("＃＃＃ ", "<h3>"),
            ("－ ", "<ul>\n  <li></li>\n</ul>"),
            ("＋ ", "<ul>\n  <li></li>\n</ul>"),
            ("＊ ", "<ul>\n  <li></li>\n</ul>"),
            ("—— ", "<ul>\n  <li></li>\n</ul>"),
            ("1． ", "<ol>\n  <li></li>\n</ol>"),
            ("3． ", "<ol>\n  <li seq=\"3\"></li>\n</ol>"),
            ("＞ ", "<blockquote>"),
            ("｜ ", "<blockquote>"),
            ("···rust ", "<pre lang=\"rust\""),
        ] {
            let mut c = doc("<title>T</title><p></p>");
            let b = id(&c, 1);
            c.sel = Selection::caret(Pos::new(b, 0));
            typed(&mut c, input);
            assert!(xml(&c).contains(want), "{input:?} -> {}", xml(&c));
            assert!(!xml(&c).contains(input.trim_end()), "{input:?} -> {}", xml(&c));
        }
        // Not a marker: full-width text stays as typed.
        for input in ["＃标题 ", "——破折号 ", "中＃ ", "1．5 ", "· ", "·· "] {
            let mut c = doc("<title>T</title><p></p>");
            c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
            typed(&mut c, input);
            assert_eq!(xml(&c), format!("<title>T</title>\n<p>{input}</p>\n"), "{input:?}");
        }
        // "[x] " stays literal.
        let mut c = doc("<title>T</title><p></p>");
        c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
        typed(&mut c, "[x] ");
        assert!(xml(&c).contains("<p>[x] </p>"), "{}", xml(&c));
    }

    #[test]
    fn markdown_full_width_markers() {
        // Typed in front of existing text: the text stays, ⌘Z brings back the marker as typed.
        let mut c = doc("<title>T</title><p>a<b>bc</b></p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 0));
        typed(&mut c, "＃＃ ");
        assert_eq!(xml(&c), "<title>T</title>\n<h2>a<b>bc</b></h2>\n");
        c.undo();
        assert_eq!(xml(&c), "<title>T</title>\n<p>＃＃ a<b>bc</b></p>\n");
        // Mid-paragraph is not a line start.
        let mut c = doc("<title>T</title><p>中文</p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, "中".len()));
        typed(&mut c, "＞ ");
        assert_eq!(xml(&c), "<title>T</title>\n<p>中＞ 文</p>\n");
        // "···lang" + Enter, like "```lang" + Enter; the text after the caret stays.
        let mut c = doc("<title>T</title><p>x</p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 0));
        typed(&mut c, "···java");
        assert!(c.markdown_enter_shortcut());
        assert!(matches!(c.kind_of(b), Some(BlockKind::Code { lang, .. }) if lang == "Java"), "{}", xml(&c));
        assert_eq!(c.text_of(b).unwrap().text, "x");
        let mut c = doc("<title>T</title><p></p>");
        c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
        typed(&mut c, "··java");
        assert!(!c.markdown_enter_shortcut());
        // Not in a table cell, as with "| ".
        let mut c = doc("<title>T</title><table><tr><td></td></tr></table>");
        let cell = c.units().into_iter().find(|u| u.id != TITLE).unwrap().id;
        c.sel = Selection::caret(Pos::new(cell, 0));
        typed(&mut c, "｜ ");
        assert_eq!(c.text_of(cell).unwrap().text, "｜ ");
    }

    #[test]
    fn markdown_in_list_and_heading() {
        // Triggers also convert non-text blocks.
        let mut c = doc("<title>T</title><ul><li></li></ul>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 0));
        typed(&mut c, "## ");
        assert!(matches!(c.kind_of(b), Some(BlockKind::Heading { level: 2, seq_auto: false })));
        typed(&mut c, "1. ");
        assert!(matches!(c.kind_of(b), Some(BlockKind::Heading { level: 2, seq_auto: true })));
    }

    /// "1.1. ", "1.1.1. " … at a heading's start switch auto-numbering on at
    /// any depth, keep the level and the text; elsewhere the prefix stays.
    #[test]
    fn multilevel_heading_shortcuts() {
        for (level, prefix) in [(2u8, "1.1. "), (3, "1.1.1. "), (4, "1.1.1.1. "), (2, "1.1。 "), (2, "1．1． ")] {
            let mut c = doc(&format!("<title>T</title><h{level}>内容</h{level}>"));
            let b = id(&c, 1);
            c.sel = Selection::caret(Pos::new(b, 0));
            typed(&mut c, prefix);
            assert!(matches!(c.kind_of(b), Some(BlockKind::Heading { level: l, seq_auto: true }) if *l == level), "{prefix:?}");
            assert_eq!(c.text_of(b).unwrap().text, "内容");
            assert!(c.undo());
            assert!(matches!(c.kind_of(b), Some(BlockKind::Heading { seq_auto: false, .. })));
            assert_eq!(c.text_of(b).unwrap().text, format!("{prefix}内容"), "{prefix:?}");
            assert!(c.undo());
            assert_eq!(c.text_of(b).unwrap().text, "内容");
        }
        // Only headings trigger; a body paragraph keeps the prefix as typed.
        for prefix in ["1.1. ", "1.1.1. ", "1..1. ", "1.1 ", "1.1.2 "] {
            let mut c = doc("<title>T</title><p></p>");
            let b = id(&c, 1);
            c.sel = Selection::caret(Pos::new(b, 0));
            typed(&mut c, prefix);
            assert!(matches!(c.kind_of(b), Some(BlockKind::Text)), "{prefix:?}");
            assert_eq!(c.text_of(b).unwrap().text, prefix);
        }
        // The single-level "1. " still turns a heading's numbering on.
        let mut c = doc("<title>T</title><h2></h2>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 0));
        typed(&mut c, "1. ");
        assert!(matches!(c.kind_of(b), Some(BlockKind::Heading { level: 2, seq_auto: true })));
    }

    /// Markdown can't keep heading auto-numbering, so there "1. " and "1.1. "
    /// stay as typed.
    #[test]
    fn markdown_headings_keep_typed_numbers() {
        for prefix in ["1. ", "1.1. "] {
            let mut c = doc("<title>T</title><h2></h2>");
            c.markdown = true;
            let b = id(&c, 1);
            c.sel = Selection::caret(Pos::new(b, 0));
            typed(&mut c, prefix);
            assert!(matches!(c.kind_of(b), Some(BlockKind::Heading { level: 2, seq_auto: false })), "{prefix:?}");
            assert_eq!(c.text_of(b).unwrap().text, prefix);
        }
    }

    /// The numbers fall back to the highest heading level the page uses: one
    /// auto-numbered h3 is "1.", while h2 + h4 are "1." and "1.1".
    #[test]
    fn multilevel_numbering_falls_back_to_the_used_levels() {
        let mut c = doc("<title>T</title><h3></h3>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 0));
        typed(&mut c, "1.1. ");
        assert_eq!(heading_orders(&c.doc.blocks).get(&b).map(String::as_str), Some("1."));
        let mut c = doc("<title>T</title><h2 seq=\"auto\"></h2><h4></h4>");
        let ids: Vec<BlockId> = c.block_order(false).into_iter().filter(|id| matches!(c.kind_of(*id), Some(BlockKind::Heading { .. }))).collect();
        c.sel = Selection::caret(Pos::new(ids[1], 0));
        typed(&mut c, "1.1.1. ");
        let orders = heading_orders(&c.doc.blocks);
        assert_eq!(orders.get(&ids[0]).map(String::as_str), Some("1."));
        assert_eq!(orders.get(&ids[1]).map(String::as_str), Some("1.1"), "{orders:?}");
    }

    #[test]
    fn markdown_inline_rules() {
        let cases = [
            ("a __b__ ", "<b>b</b>"),
            ("a_b_c", "a_b_c"),
            ("_i_", "<em>i</em>"),
            ("***x***", "<b><em>x</em></b>"),
            ("~~s~~", "<del>s</del>"),
            ("~u~", "<u>u</u>"),
            ("`c`", "<code>c</code>"),
            ("a * x*", "a * x*"),
        ];
        for (input, want) in cases {
            let mut c = doc("<title>T</title><p></p>");
            c.sel = Selection::caret(Pos::new(id(&c, 1), 0));
            typed(&mut c, input);
            assert!(xml(&c).contains(want), "{input:?} -> {}", xml(&c));
        }
    }

    #[test]
    fn toggle_turn_into_quote() {
        let mut c = doc("<title>T</title><p>a</p><p>b</p>");
        let (a, b) = (id(&c, 1), id(&c, 2));
        c.toggle_turn_into(&[a, b], BlockKind::Quote);
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].children.len(), 2);
        c.toggle_turn_into(&[a, b], BlockKind::Quote);
        assert_eq!(xml(&c), "<title>T</title>\n<p>a</p>\n<p>b</p>\n");
    }

    /// Found by the edit fuzzer: blocks first in one cell and second in the next were taken
    /// for neighbours (the same place in their cells) and wrapped as one group: a panic.
    #[test]
    fn turn_into_a_quote_across_cells_wraps_each_cells_own() {
        let mut c = doc("<title>T</title><table><tr><td><p>a</p></td><td><p>b</p><p>c</p></td></tr><tr><td><p>d</p><p>e</p></td><td><p>f</p></td></tr></table>");
        let ids = |c: &Core, cell: (usize, usize), i: usize| match &c.doc.blocks[0].kind { BlockKind::Table(t) => t.rows[cell.0][cell.1].blocks[i].id, _ => unreachable!() };
        let (b, e) = (ids(&c, (0, 1), 0), ids(&c, (1, 0), 1));
        c.turn_into(&[b, e], BlockKind::Quote);
        assert_eq!(xml(&c), "<title>T</title>\n<table>\n  <colgroup><col width=\"100\"/><col width=\"100\"/></colgroup>\n  <tbody>\n    <tr><td><p>a</p></td><td><blockquote><p>b</p></blockquote><p>c</p></td></tr>\n    <tr><td><p>d</p><blockquote><p>e</p></blockquote></td><td><p>f</p></td></tr>\n  </tbody>\n</table>\n");
    }

    #[test]
    fn heading_numbers() {
        let c = doc(concat!(
            "<title>T</title><h2 seq=\"auto\">a</h2><h4 seq=\"auto\">b</h4><h4 seq=\"auto\">c</h4>",
            "<h2 seq=\"auto\">d</h2><h2>e</h2><callout><h3 seq=\"auto\">f</h3></callout><h4 seq=\"auto\">g</h4>"
        ));
        let o = heading_orders(&c.doc.blocks);
        let n = |i| o.get(&id(&c, i)).map(String::as_str);
        assert_eq!([n(1), n(2), n(3), n(4), n(5), n(6), n(7)], [Some("1."), Some("1.1"), Some("1.2"), Some("2."), None, Some("1."), Some("2.1")]);
    }

    #[test]
    fn block_selection() {
        let mut c = doc("<title>T</title><p>a</p><ul><li>b<ul><li>c</li></ul></li></ul><p>d</p>");
        let (a, b, cc, d) = (id(&c, 1), id(&c, 2), id(&c, 3), id(&c, 4));
        c.select_block(a);
        c.block_sel_move(true, false);
        assert_eq!(c.block_sel_ids(), vec![b]);
        // Plain ↓ from a parent skips over its children.
        c.block_sel_move(true, false);
        assert_eq!(c.block_sel_ids(), vec![d]);
        c.block_sel_move(false, true);
        assert_eq!(c.block_sel_ids(), vec![cc, d]);
        c.block_sel_horizontal(false);
        assert_eq!(c.block_sel_ids(), vec![b]);
        c.select_range(a, cc);
        assert_eq!(c.block_sel_ids(), vec![a, b]);
        c.delete_selected_blocks();
        assert_eq!(xml(&c), "<title>T</title>\n<p>d</p>\n");
        assert_eq!(c.sel.head, Pos::new(d, 0));
    }

    /// 框选: a marquee's range either way round; the title or a block gone leaves things as they are.
    #[test]
    fn select_blocks_takes_a_range() {
        let mut c = doc("<title>T</title><p>a</p><p>b</p><p>c</p><p>d</p>");
        let (a, b, cc, d) = (id(&c, 1), id(&c, 2), id(&c, 3), id(&c, 4));
        c.select_blocks(cc, a);
        assert_eq!(c.block_sel_ids(), vec![a, b, cc]);
        c.select_blocks(TITLE, d);
        assert_eq!(c.block_sel_ids(), vec![a, b, cc]);
        c.select_blocks(b, d);
        c.delete_selected_blocks();
        assert_eq!(xml(&c), "<title>T</title>\n<p>a</p>\n");
    }

    #[test]
    fn selected_text_keeps_equations() {
        let mut c = doc("<title>T</title><p>ab</p>");
        let b = id(&c, 1);
        c.sel = Selection::caret(Pos::new(b, 1));
        let p = c.insert_equation("X_t").unwrap();
        c.sel = Selection { anchor: Pos::new(b, 0), head: Pos::new(b, p.offset + EQUATION.len() + 1) };
        assert_eq!(c.selected_text(), "aX_tb");
    }

    #[test]
    fn selection_to_equation() {
        let mut c = doc("<title>T</title><p>a <b>x^2</b><code>+1</code> b</p><p>c</p><pre lang=\"plaintext\"><code>y</code></pre>");
        let (b, cb, code) = (id(&c, 1), id(&c, 2), id(&c, 3));
        let before = xml(&c);
        c.sel = Selection { anchor: Pos::new(b, 7), head: Pos::new(b, 2) };
        assert_eq!(c.selection_equation_source().as_deref(), Some("x^2+1"));
        let p = c.selection_to_equation().unwrap();
        assert_eq!(p, Pos::new(b, 2));
        assert_eq!(c.equation_source(p).as_deref(), Some("x^2+1"));
        assert_eq!(c.sel, Selection::caret(Pos::new(b, 2 + EQUATION.len())));
        let after = xml(&c);
        // (bold like the text it was: its first run's marks, links and code aside)
        assert!(after.contains("<p>a <b><latex>x^2+1</latex></b> b</p>"), "{after}");
        // Markdown keeps it as `$...$`, and reads it back as the same equation.
        let md = crate::markdown::write_file(&c.doc, "", None);
        assert!(md.contains("a $x^2+1$ b"), "{md}");
        let back = crate::markdown::parse_file(&md, "T", None);
        assert_eq!(crate::markdown::write_file(&back, "", None), md);
        assert_eq!(back.blocks[0].text.runs.iter().find_map(|r| r.marks.inline.as_ref()?.equation().map(str::to_string)).as_deref(), Some("x^2+1"));
        // The equation itself, across blocks, blank, in code: refused.
        for (a, h) in [(Pos::new(b, 2), Pos::new(b, 2 + EQUATION.len())), (Pos::new(b, 0), Pos::new(cb, 1)), (Pos::new(b, 1), Pos::new(b, 2)), (Pos::new(code, 0), Pos::new(code, 1))] {
            c.sel = Selection { anchor: a, head: h };
            assert!(c.selection_to_equation().is_none());
        }
        assert_eq!(xml(&c), after);
        c.undo();
        assert_eq!(xml(&c), before);
    }

    #[test]
    fn select_all_escalates() {
        let mut c = doc("<title>T</title><p>x</p><callout><p>ab</p></callout>");
        let (x, ab) = (id(&c, 1), id(&c, 2));
        let callout = c.doc.blocks[1].id;
        c.sel = Selection::caret(Pos::new(ab, 1));
        c.select_all();
        assert_eq!(c.selected_text(), "ab");
        c.select_all();
        assert_eq!(c.block_sel_ids(), vec![callout]);
        c.select_all();
        assert_eq!(c.block_sel_ids(), vec![x, callout]);
    }

    #[test]
    fn block_mode_enter() {
        let mut c = doc("<title>T</title><p>ab</p><hr/>");
        let (ab, hr) = (id(&c, 1), id(&c, 2));
        c.select_range(ab, hr);
        c.enter_from_block_sel();
        assert_eq!(c.sel.head, Pos::new(ab, 2));
        c.select_block(hr);
        c.enter_from_block_sel();
        assert_eq!(c.units().len(), 4);
    }

    /// ⌥← / ⌥→ in a text field land where the editor's do.
    #[test]
    fn words_are_moved_past_whole_words() {
        let s = "rename this file";
        assert_eq!(next_word(s, 0), 6);
        assert_eq!(next_word(s, 6), 11);
        assert_eq!(prev_word(s, 11), 7);
        assert_eq!(prev_word(s, 6), 0);
        // Runs of spaces are skipped, not stopped in.
        assert_eq!(next_word("rename  this", 6), 12);
        assert_eq!(prev_word("  this", 6), 2);
        // Chinese has no spaces between words: a stop per character, as in the
        // editor.
        assert_eq!(next_word("中文标题", 0), 3);
        assert_eq!(prev_word("中文标题", 12), 9);
    }
}
