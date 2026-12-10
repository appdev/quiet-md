//! GUI-independent Vim state machine, motions, operators, text objects and
//! Flash jump target allocation, operating solely through [`Core`].

use super::core::{next_grapheme, prev_grapheme, Core, DropPlace, EditKind, Pos, Seg, Selection, TITLE};
use crate::model::{Block, BlockKind, RichText};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VimMode {
    #[default]
    Normal,
    Insert,
    VisualChar,
    VisualLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
}

impl Operator {
    pub fn label(self) -> char {
        match self {
            Operator::Delete => 'd',
            Operator::Change => 'c',
            Operator::Yank => 'y',
            Operator::Indent => '>',
            Operator::Outdent => '<',
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindKind {
    Forward,      // f
    Backward,     // F
    TillForward,  // t
    TillBackward, // T
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingPrefix {
    G,
    Find(FindKind),
    Replace,
    TextObj { inner: bool },
    Bracket { next: bool },
    Space,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Register {
    pub text: String,
    pub blocks: Vec<Block>,
    pub linewise: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlashTarget {
    pub block: crate::model::BlockId,
    pub range: Range<usize>,
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub struct FlashState {
    pub active: bool,
    pub query: String,
    pub op: Option<Operator>,
    pub visual: Option<VimMode>,
    pub targets: Vec<FlashTarget>,
}

/// Platform-independent keystroke fed into [`VimState::handle_key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VimKey {
    pub key: String,
    pub ch: Option<char>,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl VimKey {
    pub fn char(c: char) -> Self {
        VimKey { key: c.to_string(), ch: Some(c), ctrl: false, shift: c.is_ascii_uppercase(), alt: false }
    }

    pub fn named(name: &str) -> Self {
        VimKey { key: name.to_string(), ch: None, ctrl: false, shift: false, alt: false }
    }

    pub fn ctrl_char(c: char) -> Self {
        VimKey { key: c.to_string(), ch: Some(c), ctrl: true, shift: false, alt: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimViewCmd {
    /// Move cursor visually up/down `count` rows (delegated to LayoutCache).
    MoveVertical { count: usize, down: bool, extend: bool },
    /// Scroll roughly half a viewport up/down.
    HalfPage { down: bool },
    /// Open built-in Find bar (`/`).
    OpenFind,
    /// Jump to next/prev Find match (`n` / `N`).
    FindNext(bool),
    /// Request entering Flash jump mode (view collects visible ranges and calls `update_flash`).
    StartFlash,
    /// 后退 (`false`) or 前进 (`true`) through the documents this window showed (`Ctrl+o`/`Ctrl+i`).
    JumpHistory { forward: bool },
    /// 搜索文档 (`Space b` / `Space Space`).
    OpenBufferSwitcher,
    /// Show / hide the 目录 (`Space o`).
    ToggleCatalogue,
    /// Show / hide the sidebar (`Space e`).
    ToggleSidebar,
    /// The 快捷键 drawer (`Space ?`).
    ToggleShortcuts,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VimOutcome {
    pub consumed: bool,
    pub changed: bool,
    pub view_cmd: Option<VimViewCmd>,
}

impl VimOutcome {
    fn ignored() -> Self {
        VimOutcome { consumed: false, changed: false, view_cmd: None }
    }

    fn stay(changed: bool) -> Self {
        VimOutcome { consumed: true, changed, view_cmd: None }
    }

    fn cmd(view_cmd: VimViewCmd) -> Self {
        VimOutcome { consumed: true, changed: false, view_cmd: Some(view_cmd) }
    }
}

#[derive(Clone, Debug)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordStart,
    BigWordStart,
    WordBack,
    BigWordBack,
    WordEnd,
    BigWordEnd,
    LineStart,
    LineFirstNonBlank,
    LineEnd,
    DocStart,
    DocEnd,
    ParagraphPrev,
    ParagraphNext,
    HeadingPrev,
    HeadingNext,
    /// `f` `F` `t` `T`; `true` when repeated by `;` / `,` (a `t` then skips the match it stands before).
    FindChar(FindKind, char, bool),
    /// `{count}G` / `{count}gg`: that line, a block being one.
    GotoLine(usize),
}

/// What Insert typed, keystroke by keystroke, for `.` and a count (`3ia<Esc>`).
#[derive(Clone, Debug, PartialEq)]
enum Typed {
    Text(String),
    Enter,
    Backspace,
}

/// The keys of Insert the editor (not Vim) handles that `.` repeats too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertKey {
    Enter,
    Backspace,
}

/// How much a Visual operator took, for `.` to take as much from the caret (`:help visual-repeat`):
/// whole lines, characters in one line, or lines with the last one up to a column (in characters).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Region {
    Lines(usize),
    Chars(usize),
    Span { lines: usize, end_col: usize },
}

/// What began a change: Normal keys (counts left out) or a Visual operator.
#[derive(Clone, Debug)]
enum Opener {
    Keys(Vec<VimKey>),
    Visual(Operator, Region),
}

/// The last change, for `.`: its opener, its count and what it typed in Insert.
#[derive(Clone, Debug)]
struct Change {
    opener: Opener,
    count: Option<usize>,
    typed: Option<Vec<Typed>>,
}

/// The Insert going on: what began it, and how many times Esc puts in what is typed (`3i`).
#[derive(Clone, Debug)]
struct InsertRec {
    opener: Opener,
    count: Option<usize>,
    repeat: usize,
    typed: Vec<Typed>,
}

#[derive(Clone, Debug, Default)]
pub struct VimState {
    pub mode: VimMode,
    pub count: Option<usize>,
    /// The count typed before the operator (`2d3w`: 2); the two multiply.
    pub op_count: Option<usize>,
    pub pending_op: Option<Operator>,
    pub pending_prefix: Option<PendingPrefix>,
    pub last_find: Option<(FindKind, char)>,
    pub register: Register,
    pub flash: FlashState,
    last_change: Option<Change>,
    insert: Option<InsertRec>,
    replaying: bool,
    /// Keys buffered for the current Normal command (used to capture repeatable edits).
    cmd_buf: Vec<VimKey>,
}

impl VimState {
    pub fn is_visual(&self) -> bool {
        matches!(self.mode, VimMode::VisualChar | VimMode::VisualLine)
    }

    pub fn is_visual_line(&self) -> bool {
        self.mode == VimMode::VisualLine
    }

    /// Inclusive selection range inside `id` for rendering Visual / VisualLine modes.
    pub fn visual_range_in(&self, core: &Core, id: crate::model::BlockId, units: &[crate::editor::core::Unit]) -> Option<Range<usize>> {
        if !self.is_visual() {
            return None;
        }
        let (a, b) = order_pair_in(units, core.sel.anchor, core.sel.head);
        let (start, end) = match self.mode {
            VimMode::VisualChar => (a, inclusive_visual_end(core, a, b)),
            VimMode::VisualLine => (line_start_pos(core, a), line_end_pos(core, b)),
            _ => return None,
        };
        if start.block == end.block {
            return (start.block == id).then_some(start.offset..end.offset);
        }
        let si = units.iter().position(|u| u.id == start.block)?;
        let ei = units.iter().position(|u| u.id == end.block)?;
        let i = units.iter().position(|u| u.id == id)?;
        if i < si || i > ei {
            return None;
        }
        let len = core.len_of(id);
        let ra = if i == si { start.offset } else { 0 };
        let rb = if i == ei { end.offset } else { len };
        Some(ra..rb)
    }

    pub fn clear_pending(&mut self) {
        self.count = None;
        self.op_count = None;
        self.pending_op = None;
        self.pending_prefix = None;
        self.cmd_buf.clear();
    }

    /// Another document in the editor: Normal with nothing pending. The register, the last `f`
    /// and the last change stay, as Vim's do across buffers.
    pub fn reset_for_document(&mut self) {
        *self = VimState { register: std::mem::take(&mut self.register), last_find: self.last_find, last_change: self.last_change.take(), ..Default::default() };
    }

    pub fn enter_normal(&mut self, core: &mut Core) {
        let was_insert = self.mode == VimMode::Insert;
        self.mode = VimMode::Normal;
        self.clear_pending();
        self.flash = FlashState::default();
        if was_insert {
            if let Some(rec) = self.insert.take() {
                // A count puts in what was typed again (`3ia<Esc>`, `2oab<Esc>`: a new line each time).
                let reopen = match &rec.opener { Opener::Keys(k) => k.last().and_then(|k| match k.ch { Some('o') => Some(true), Some('O') => Some(false), _ => None }), _ => None };
                for _ in 1..rec.repeat {
                    if let Some(below) = reopen { self.open_line(core, below); }
                    replay_typed(core, &rec.typed);
                }
                if !self.replaying {
                    self.last_change = Some(Change { opener: rec.opener, count: rec.count, typed: Some(rec.typed) });
                }
            }
            // Standard Vim: leaving Insert steps one grapheme left inside the logical line.
            let h = core.sel.head;
            if let Some(t) = core.text_of(h.block) {
                let (ls, _) = line_bounds(&t.text, h.offset);
                if h.offset > ls {
                    let prev = prev_grapheme(&t.text, h.offset).max(ls);
                    core.sel = Selection::caret(Pos::new(h.block, prev));
                } else {
                    core.sel = Selection::caret(h);
                }
            }
        } else if !core.sel.is_collapsed() {
            core.sel = Selection::caret(core.sel.head);
        }
        // An Insert (or a command) ends here: what comes next is a step of its own.
        core.end_group();
        core.block_sel = None;
        core.cell_sel = None;
        self.clamp_normal_caret(core);
    }

    /// The caret moved in Insert other than by typing (a click): what comes next is an undo step
    /// of its own, and `.` puts in only what is typed from here, as after `i` (Vim's `i_<Left>`).
    pub fn insert_moved(&mut self, core: &mut Core) {
        if self.mode != VimMode::Insert {
            return;
        }
        core.end_group();
        core.begin_group();
        self.insert = Some(InsertRec { opener: Opener::Keys(vec![VimKey::char('i')]), count: None, repeat: 1, typed: vec![] });
    }

    /// Text the editor typed in Insert (one keystroke, or what an input method committed).
    pub fn note_inserted_text(&mut self, text: &str) { self.note_typed(Typed::Text(text.to_string())); }

    /// Enter or Backspace the editor did in Insert.
    pub fn note_inserted_key(&mut self, key: InsertKey) { self.note_typed(match key { InsertKey::Enter => Typed::Enter, InsertKey::Backspace => Typed::Backspace }); }

    fn note_typed(&mut self, t: Typed) {
        if self.mode == VimMode::Insert
            && !self.replaying
            && let Some(rec) = &mut self.insert
        {
            rec.typed.push(t);
        }
    }

    /// The count typed, the one before an operator times the one after (`2d3w` is six).
    fn count_given(&self) -> Option<usize> {
        match (self.op_count, self.count) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(1).saturating_mul(b.unwrap_or(1)).min(9999)),
        }
    }

    fn count1(&self) -> usize { self.count_given().unwrap_or(1) }

    pub fn pending_display(&self) -> String {
        let mut s = String::new();
        if let Some(c) = self.op_count {
            s.push_str(&c.to_string());
        }
        if let Some(op) = self.pending_op {
            s.push(op.label());
        }
        if let Some(c) = self.count {
            s.push_str(&c.to_string());
        }
        if let Some(p) = self.pending_prefix {
            match p {
                PendingPrefix::G => s.push('g'),
                PendingPrefix::Find(k) => s.push(match k {
                    FindKind::Forward => 'f',
                    FindKind::Backward => 'F',
                    FindKind::TillForward => 't',
                    FindKind::TillBackward => 'T',
                }),
                PendingPrefix::Replace => s.push('r'),
                PendingPrefix::TextObj { inner } => s.push(if inner { 'i' } else { 'a' }),
                PendingPrefix::Bracket { next } => s.push(if next { ']' } else { '[' }),
                PendingPrefix::Space => s.push('␣'),
            }
        }
        s
    }

    pub fn mode_badge_text(&self) -> String {
        if self.flash.active {
            return if self.flash.query.is_empty() {
                "FLASH".into()
            } else {
                format!("FLASH: {}", self.flash.query)
            };
        }
        let name = match self.mode {
            VimMode::Normal => "NORMAL",
            VimMode::Insert => "INSERT",
            VimMode::VisualChar => "VISUAL",
            VimMode::VisualLine => "V-LINE",
        };
        let pend = self.pending_display();
        if pend.is_empty() { name.into() } else { format!("{name} · {pend}") }
    }

    /// Keep Normal-mode caret inside `[ls, last_grapheme_start]` of its logical line.
    pub fn clamp_normal_caret(&self, core: &mut Core) {
        if self.mode == VimMode::Insert {
            return;
        }
        let h = core.sel.head;
        let Some(t) = core.text_of(h.block) else { return };
        let offset = h.offset.min(t.len());
        let (ls, le) = line_bounds(&t.text, offset);
        let max_off = if le > ls { prev_grapheme(&t.text, le).max(ls) } else { ls };
        let clamped = offset.clamp(ls, max_off);
        let head = Pos::new(h.block, clamped);
        if self.is_visual() {
            core.sel.head = head;
        } else if clamped != h.offset || !core.sel.is_collapsed() {
            core.sel = Selection::caret(head);
        }
    }

    /// Enter Insert mode and begin recording what is typed for `.`; `repeat`: a count puts it in
    /// that many times (`i a I A o O`, not an operator's `c`).
    fn begin_insert(&mut self, opener: Opener, repeat: bool) {
        let count = self.count_given();
        self.mode = VimMode::Insert;
        self.insert = Some(InsertRec { opener, count, repeat: if repeat { count.unwrap_or(1) } else { 1 }, typed: vec![] });
        self.clear_pending();
    }

    fn finish_edit(&mut self, keys: Vec<VimKey>, core: &mut Core) {
        core.break_coalescing();
        // A yank changes nothing: `.` keeps repeating the change before it.
        if !self.replaying && !keys.is_empty() && self.pending_op != Some(Operator::Yank) {
            self.last_change = Some(Change { opener: Opener::Keys(keys), count: self.count_given(), typed: None });
        }
        self.clear_pending();
        self.clamp_normal_caret(core);
    }

    /// One key in Normal / Visual (or Esc in Insert). A command's edits undo as one step, and an
    /// Insert's with the command that began it (`Core::begin_group`).
    pub fn handle_key(&mut self, core: &mut Core, key: VimKey) -> VimOutcome {
        let top = !self.replaying;
        if top && self.mode != VimMode::Insert {
            core.begin_group();
        }
        let out = self.key(core, key);
        if top && self.mode != VimMode::Insert {
            core.end_group();
        }
        out
    }

    fn key(&mut self, core: &mut Core, key: VimKey) -> VimOutcome {
        if self.flash.active {
            // Flash keys are handled via `handle_flash_key` because target recomputation
            // needs the editor's visible text slices; Escape cancels right away.
            if key.key == "escape" || (key.ctrl && key.key == "[") {
                self.flash = FlashState::default();
                return VimOutcome::stay(true);
            }
            return VimOutcome::ignored();
        }
        if self.mode == VimMode::Insert {
            if key.key == "escape" || (key.ctrl && key.key == "[") {
                self.enter_normal(core);
                return VimOutcome::stay(true);
            }
            return VimOutcome::ignored();
        }
        if key.key == "escape" || (key.ctrl && key.key == "[") {
            let had_sel = !core.sel.is_collapsed() || self.mode != VimMode::Normal;
            self.enter_normal(core);
            return VimOutcome::stay(had_sel);
        }
        if key.alt {
            return VimOutcome::ignored();
        }

        // Ctrl combinations in Normal / Visual modes (allow `Ctrl+w` followed by `Ctrl+h/l/w`).
        if key.ctrl {
            return self.handle_ctrl_key(core, &key);
        }

        // Buffer key for repeatable `.` commands.
        if !self.replaying && !(self.pending_op.is_none() && self.pending_prefix.is_none() && key.ch == Some('.')) {
            self.cmd_buf.push(key.clone());
        }

        // Handle pending single-char prefixes (`f/F/t/T`, `r`, `g`, `i/a`).
        if let Some(prefix) = self.pending_prefix {
            return self.handle_prefixed(core, prefix, key);
        }

        let Some(ch) = key.ch else {
            return self.handle_non_char(core, &key);
        };

        // Numeric count prefix (`1..=9`, or `0` when count already started). Not kept for `.`:
        // the change keeps its count apart (a count on `.` takes its place).
        if ch.is_ascii_digit() && (ch != '0' || self.count.is_some()) {
            if !self.replaying {
                self.cmd_buf.pop();
            }
            let d = (ch as u8 - b'0') as usize;
            let next = self.count.unwrap_or(0).saturating_mul(10).saturating_add(d).min(9999);
            self.count = Some(next);
            return VimOutcome::stay(false);
        }

        // Visual modes.
        if matches!(self.mode, VimMode::VisualChar | VimMode::VisualLine) {
            return self.handle_visual_char_key(core, ch);
        }

        // Operator-pending doubled operators (`dd`, `cc`, `yy`, `>>`, `<<`) or Flash (`s`).
        if let Some(op) = self.pending_op {
            if ch == op.label() {
                let count = self.count1();
                let keys = std::mem::take(&mut self.cmd_buf);
                let changed = self.exec_line_operator(core, op, count);
                if op == Operator::Change {
                    self.begin_insert(Opener::Keys(keys), false);
                } else {
                    self.finish_edit(keys, core);
                }
                return VimOutcome::stay(changed);
            }
            if ch == 's' {
                self.flash = FlashState { active: true, op: Some(op), ..Default::default() };
                self.clear_pending();
                return VimOutcome::cmd(VimViewCmd::StartFlash);
            }
            if matches!(ch, 'i' | 'a') {
                self.pending_prefix = Some(PendingPrefix::TextObj { inner: ch == 'i' });
                return VimOutcome::stay(false);
            }
        }

        self.handle_normal_char(core, ch)
    }

    fn handle_ctrl_key(&mut self, core: &mut Core, key: &VimKey) -> VimOutcome {
        match key.key.as_str() {
            "r" => {
                let count = self.count1();
                self.clear_pending();
                let mut ok = false;
                for _ in 0..count {
                    if !core.redo() { break }
                    ok = true;
                }
                if ok { core.sel = Selection::caret(core.ordered().0) }
                self.clamp_normal_caret(core);
                VimOutcome::stay(ok)
            }
            "d" => {
                self.clear_pending();
                VimOutcome::cmd(VimViewCmd::HalfPage { down: true })
            }
            "u" => {
                self.clear_pending();
                VimOutcome::cmd(VimViewCmd::HalfPage { down: false })
            }
            "o" if self.mode == VimMode::Normal && self.pending_op.is_none() => {
                self.clear_pending();
                VimOutcome::cmd(VimViewCmd::JumpHistory { forward: false })
            }
            "i" if self.mode == VimMode::Normal && self.pending_op.is_none() => {
                self.clear_pending();
                VimOutcome::cmd(VimViewCmd::JumpHistory { forward: true })
            }
            _ => VimOutcome::ignored(),
        }
    }

    fn handle_non_char(&mut self, core: &mut Core, key: &VimKey) -> VimOutcome {
        let extend = matches!(self.mode, VimMode::VisualChar | VimMode::VisualLine);
        match key.key.as_str() {
            "space" if self.mode == VimMode::Normal && self.pending_op.is_none() && self.pending_prefix.is_none() => {
                self.pending_prefix = Some(PendingPrefix::Space);
                VimOutcome::stay(false)
            }
            "backspace" => {
                if self.pending_op.is_none() && self.pending_prefix.is_none() {
                    let count = self.count1();
                    self.clear_pending();
                    self.apply_motion(core, Motion::Left, count, extend);
                    return VimOutcome::stay(true);
                }
                self.clear_pending();
                VimOutcome::stay(false)
            }
            _ => VimOutcome::ignored(),
        }
    }

    fn handle_prefixed(&mut self, core: &mut Core, prefix: PendingPrefix, key: VimKey) -> VimOutcome {
        self.pending_prefix = None;
        match prefix {
            PendingPrefix::G => {
                if key.ch == Some('g') {
                    return self.dispatch_motion(core, Motion::DocStart, 1);
                }
                self.clear_pending();
                VimOutcome::stay(false)
            }
            PendingPrefix::Find(kind) => {
                if let Some(c) = key.ch {
                    self.last_find = Some((kind, c));
                    let count = self.count1();
                    return self.dispatch_motion(core, Motion::FindChar(kind, c, false), count);
                }
                self.clear_pending();
                VimOutcome::stay(false)
            }
            PendingPrefix::Replace => {
                let Some(c) = key.ch else {
                    self.clear_pending();
                    return VimOutcome::stay(false);
                };
                let count = self.count1();
                let keys = std::mem::take(&mut self.cmd_buf);
                let changed = self.exec_replace_char(core, c, count);
                self.finish_edit(keys, core);
                VimOutcome::stay(changed)
            }
            PendingPrefix::TextObj { inner } => {
                let Some(c) = key.ch else {
                    self.clear_pending();
                    return VimOutcome::stay(false);
                };
                if let Some(range) = resolve_text_object(core, c, inner) {
                    if let Some(op) = self.pending_op {
                        let keys = std::mem::take(&mut self.cmd_buf);
                        let changed = self.apply_operator_range(core, op, range, false);
                        if op == Operator::Change {
                            self.begin_insert(Opener::Keys(keys), false);
                        } else {
                            self.finish_edit(keys, core);
                        }
                        return VimOutcome::stay(changed);
                    }
                    if matches!(self.mode, VimMode::VisualChar | VimMode::VisualLine) {
                        self.mode = VimMode::VisualChar;
                        let head = prev_pos_in_block(core, range.1);
                        core.sel = Selection { anchor: range.0, head };
                        self.clear_pending();
                        return VimOutcome::stay(true);
                    }
                }
                self.clear_pending();
                VimOutcome::stay(false)
            }
            PendingPrefix::Bracket { next } => {
                if !key.ctrl {
                    let same = if next { ']' } else { '[' };
                    if key.ch == Some('h') || key.ch == Some(same) {
                        let count = self.count1();
                        let m = if next { Motion::HeadingNext } else { Motion::HeadingPrev };
                        return self.dispatch_motion(core, m, count);
                    }
                }
                self.clear_pending();
                VimOutcome::stay(false)
            }
            PendingPrefix::Space => {
                self.clear_pending();
                if !key.ctrl {
                    match key.ch {
                        Some('b' | ' ') => return VimOutcome::cmd(VimViewCmd::OpenBufferSwitcher),
                        Some('o') => return VimOutcome::cmd(VimViewCmd::ToggleCatalogue),
                        Some('e') => return VimOutcome::cmd(VimViewCmd::ToggleSidebar),
                        Some('?') => return VimOutcome::cmd(VimViewCmd::ToggleShortcuts),
                        _ if key.key == "space" => return VimOutcome::cmd(VimViewCmd::OpenBufferSwitcher),
                        _ => {}
                    }
                }
                VimOutcome::stay(false)
            }
        }
    }

    fn handle_normal_char(&mut self, core: &mut Core, ch: char) -> VimOutcome {
        let count = self.count1();
        // Operators; a count typed before one waits apart (`2d3w`).
        if self.pending_op.is_none() {
            let op = match ch {
                'd' => Some(Operator::Delete),
                'c' => Some(Operator::Change),
                'y' => Some(Operator::Yank),
                '>' => Some(Operator::Indent),
                '<' => Some(Operator::Outdent),
                _ => None,
            };
            if let Some(op) = op {
                self.pending_op = Some(op);
                self.op_count = self.count.take();
                return VimOutcome::stay(false);
            }
        }

        // Prefixes
        match ch {
            'g' => {
                self.pending_prefix = Some(PendingPrefix::G);
                return VimOutcome::stay(false);
            }
            'f' => {
                self.pending_prefix = Some(PendingPrefix::Find(FindKind::Forward));
                return VimOutcome::stay(false);
            }
            'F' => {
                self.pending_prefix = Some(PendingPrefix::Find(FindKind::Backward));
                return VimOutcome::stay(false);
            }
            't' => {
                self.pending_prefix = Some(PendingPrefix::Find(FindKind::TillForward));
                return VimOutcome::stay(false);
            }
            'T' => {
                self.pending_prefix = Some(PendingPrefix::Find(FindKind::TillBackward));
                return VimOutcome::stay(false);
            }
            'r' if self.pending_op.is_none() => {
                self.pending_prefix = Some(PendingPrefix::Replace);
                return VimOutcome::stay(false);
            }
            '[' => {
                self.pending_prefix = Some(PendingPrefix::Bracket { next: false });
                return VimOutcome::stay(false);
            }
            ']' => {
                self.pending_prefix = Some(PendingPrefix::Bracket { next: true });
                return VimOutcome::stay(false);
            }
            ' ' if self.pending_op.is_none() => {
                self.pending_prefix = Some(PendingPrefix::Space);
                return VimOutcome::stay(false);
            }
            _ => {}
        }

        // Motions (shared with operator-pending mode)
        if let Some(m) = char_to_motion(ch, self.last_find) {
            return self.dispatch_motion(core, m, count);
        }

        // If an operator was pending and the key isn't a motion, cancel.
        if self.pending_op.is_some() {
            self.clear_pending();
            return VimOutcome::stay(false);
        }

        // Normal-only commands
        let keys = std::mem::take(&mut self.cmd_buf);
        match ch {
            's' => {
                self.flash = FlashState { active: true, ..Default::default() };
                self.clear_pending();
                VimOutcome::cmd(VimViewCmd::StartFlash)
            }
            'i' => {
                self.begin_insert(Opener::Keys(keys), true);
                VimOutcome::stay(true)
            }
            'I' => {
                self.apply_motion(core, Motion::LineFirstNonBlank, 1, false);
                self.begin_insert(Opener::Keys(keys), true);
                VimOutcome::stay(true)
            }
            'a' => {
                let h = core.sel.head;
                if let Some(t) = core.text_of(h.block) {
                    let (_, le) = line_bounds(&t.text, h.offset);
                    if h.offset < le {
                        let next = next_grapheme(&t.text, h.offset).min(le);
                        core.sel = Selection::caret(Pos::new(h.block, next));
                    }
                }
                self.begin_insert(Opener::Keys(keys), true);
                VimOutcome::stay(true)
            }
            'A' => {
                let h = core.sel.head;
                if let Some(t) = core.text_of(h.block) {
                    let (_, le) = line_bounds(&t.text, h.offset);
                    core.sel = Selection::caret(Pos::new(h.block, le));
                }
                self.begin_insert(Opener::Keys(keys), true);
                VimOutcome::stay(true)
            }
            'o' => {
                self.open_line(core, true);
                self.begin_insert(Opener::Keys(keys), true);
                VimOutcome::stay(true)
            }
            'O' => {
                self.open_line(core, false);
                self.begin_insert(Opener::Keys(keys), true);
                VimOutcome::stay(true)
            }
            'v' => {
                self.mode = VimMode::VisualChar;
                core.sel = Selection::caret(core.sel.head);
                self.clear_pending();
                VimOutcome::stay(true)
            }
            'V' => {
                self.mode = VimMode::VisualLine;
                core.sel = Selection::caret(core.sel.head);
                self.clear_pending();
                VimOutcome::stay(true)
            }
            'x' => {
                let changed = self.exec_delete_chars(core, count, true);
                self.finish_edit(keys, core);
                VimOutcome::stay(changed)
            }
            'X' => {
                let changed = self.exec_delete_chars(core, count, false);
                self.finish_edit(keys, core);
                VimOutcome::stay(changed)
            }
            'D' => {
                let changed = self.dispatch_operator_to_eol(core, Operator::Delete, count);
                self.finish_edit(keys, core);
                VimOutcome::stay(changed)
            }
            'C' => {
                let changed = self.dispatch_operator_to_eol(core, Operator::Change, count);
                self.begin_insert(Opener::Keys(keys), false);
                VimOutcome::stay(changed)
            }
            'Y' => {
                self.exec_line_operator(core, Operator::Yank, count);
                self.clear_pending();
                VimOutcome::stay(false)
            }
            'S' => {
                let changed = self.exec_line_operator(core, Operator::Change, count);
                self.begin_insert(Opener::Keys(keys), false);
                VimOutcome::stay(changed)
            }
            'p' => {
                let changed = self.exec_paste(core, true, count);
                self.finish_edit(keys, core);
                VimOutcome::stay(changed)
            }
            'P' => {
                let changed = self.exec_paste(core, false, count);
                self.finish_edit(keys, core);
                VimOutcome::stay(changed)
            }
            '~' => {
                let changed = self.exec_toggle_case(core, count);
                self.finish_edit(keys, core);
                VimOutcome::stay(changed)
            }
            'J' => {
                let changed = self.exec_join(core, count);
                self.finish_edit(keys, core);
                VimOutcome::stay(changed)
            }
            'u' => {
                self.clear_pending();
                let mut ok = false;
                for _ in 0..count {
                    if !core.undo() { break }
                    ok = true;
                }
                // At the start of what changed (the edit's own range when it had one).
                if ok { core.sel = Selection::caret(core.ordered().0) }
                self.clamp_normal_caret(core);
                VimOutcome::stay(ok)
            }
            '.' => {
                let count = self.count_given();
                self.clear_pending();
                let changed = self.replay_last_change(core, count);
                VimOutcome::stay(changed)
            }
            '/' => {
                self.clear_pending();
                VimOutcome::cmd(VimViewCmd::OpenFind)
            }
            'n' => {
                self.clear_pending();
                VimOutcome::cmd(VimViewCmd::FindNext(true))
            }
            'N' => {
                self.clear_pending();
                VimOutcome::cmd(VimViewCmd::FindNext(false))
            }
            _ => {
                self.clear_pending();
                VimOutcome::stay(false)
            }
        }
    }

    fn handle_visual_char_key(&mut self, core: &mut Core, ch: char) -> VimOutcome {
        let count = self.count.unwrap_or(1);
        match ch {
            'i' | 'a' if self.mode == VimMode::VisualChar => {
                self.pending_prefix = Some(PendingPrefix::TextObj { inner: ch == 'i' });
                return VimOutcome::stay(false);
            }
            'g' => {
                self.pending_prefix = Some(PendingPrefix::G);
                return VimOutcome::stay(false);
            }
            '[' => {
                self.pending_prefix = Some(PendingPrefix::Bracket { next: false });
                return VimOutcome::stay(false);
            }
            ']' => {
                self.pending_prefix = Some(PendingPrefix::Bracket { next: true });
                return VimOutcome::stay(false);
            }
            'f' => {
                self.pending_prefix = Some(PendingPrefix::Find(FindKind::Forward));
                return VimOutcome::stay(false);
            }
            'F' => {
                self.pending_prefix = Some(PendingPrefix::Find(FindKind::Backward));
                return VimOutcome::stay(false);
            }
            't' => {
                self.pending_prefix = Some(PendingPrefix::Find(FindKind::TillForward));
                return VimOutcome::stay(false);
            }
            'T' => {
                self.pending_prefix = Some(PendingPrefix::Find(FindKind::TillBackward));
                return VimOutcome::stay(false);
            }
            's' => {
                self.flash = FlashState { active: true, visual: Some(self.mode), ..Default::default() };
                self.clear_pending();
                return VimOutcome::cmd(VimViewCmd::StartFlash);
            }
            'v' => {
                if self.mode == VimMode::VisualChar {
                    self.enter_normal(core);
                } else {
                    self.mode = VimMode::VisualChar;
                }
                self.clear_pending();
                return VimOutcome::stay(true);
            }
            'V' => {
                if self.mode == VimMode::VisualLine {
                    self.enter_normal(core);
                } else {
                    self.mode = VimMode::VisualLine;
                }
                self.clear_pending();
                return VimOutcome::stay(true);
            }
            'o' => {
                core.sel = Selection { anchor: core.sel.head, head: core.sel.anchor };
                self.clear_pending();
                return VimOutcome::stay(true);
            }
            'd' | 'x' | 'y' | 'c' | '>' | '<' => {
                let op = match ch {
                    'd' | 'x' => Operator::Delete,
                    'y' => Operator::Yank,
                    'c' => Operator::Change,
                    '>' => Operator::Indent,
                    _ => Operator::Outdent,
                };
                let linewise = self.mode == VimMode::VisualLine;
                let (a, b) = core.ordered();
                // VisualChar is inclusive of the character under head; VisualLine covers full lines.
                let (start, end) = if linewise {
                    (line_start_pos(core, a), line_end_pos(core, b))
                } else {
                    (a, inclusive_visual_end(core, a, b))
                };
                let region = visual_region(core, a, b, linewise);
                self.cmd_buf.clear();
                let changed = self.apply_operator_range(core, op, (start, end), linewise);
                match op {
                    Operator::Change => self.begin_insert(Opener::Visual(op, region), false),
                    // Back to where the selection starts (its top line, for whole lines).
                    Operator::Yank => {
                        core.sel = Selection::caret(a);
                        self.enter_normal(core);
                    }
                    _ => {
                        self.enter_normal(core);
                        if !self.replaying {
                            self.last_change = Some(Change { opener: Opener::Visual(op, region), count: None, typed: None });
                        }
                    }
                }
                return VimOutcome::stay(changed);
            }
            _ => {}
        }

        if let Some(m) = char_to_motion(ch, self.last_find) {
            return self.dispatch_motion(core, m, count);
        }

        self.clear_pending();
        VimOutcome::stay(false)
    }

    fn dispatch_motion(&mut self, core: &mut Core, m: Motion, count: usize) -> VimOutcome {
        // `{count}G` / `{count}gg` go to that line.
        let m = match (m, self.count_given()) {
            (Motion::DocStart | Motion::DocEnd, Some(n)) => Motion::GotoLine(n),
            (m, _) => m,
        };
        if let Some(op) = self.pending_op {
            let start = core.sel.head;
            // Vim's special case: `cw` on a non-blank changes to the end of the word, as `ce`
            // (on a word's last character, that character).
            let on_blank = core.text_of(start.block).is_none_or(|t| t.text[start.offset.min(t.len())..].chars().next().is_none_or(char::is_whitespace));
            let cw = matches!(m, Motion::WordStart | Motion::BigWordStart) && op == Operator::Change && !on_blank;
            let target = if cw {
                let big = matches!(m, Motion::BigWordStart);
                let first = word_end_at(core, start, big);
                Some((motion_target(core, first, &if big { Motion::BigWordEnd } else { Motion::WordEnd }, count - 1, false), true, false))
            } else {
                self.compute_motion_target(core, start, &m, count)
            };
            let Some((end, inclusive, linewise)) = target else {
                // A motion that fails (`dfz` with no z) cancels the operator.
                self.clear_pending();
                return VimOutcome::stay(false);
            };
            let end = clamp_scope(core, start, end);
            let (range, linewise) = operator_range(core, start, end, inclusive, linewise);
            let keys = std::mem::take(&mut self.cmd_buf);
            let changed = self.apply_operator_range(core, op, range, linewise);
            if op == Operator::Change {
                self.begin_insert(Opener::Keys(keys), false);
            } else {
                self.finish_edit(keys, core);
            }
            return VimOutcome::stay(changed);
        }

        let extend = matches!(self.mode, VimMode::VisualChar | VimMode::VisualLine);
        if matches!(m, Motion::Up | Motion::Down) {
            let down = matches!(m, Motion::Down);
            self.clear_pending();
            return VimOutcome::cmd(VimViewCmd::MoveVertical { count, down, extend });
        }

        self.apply_motion(core, m, count, extend);
        self.clear_pending();
        self.clamp_normal_caret(core);
        VimOutcome::stay(true)
    }

    /// After the view finishes a `MoveVertical`, keep `head` clamped onto valid characters, and a
    /// Visual selection inside the table cell(s) it began in.
    pub fn post_vertical_move(&mut self, core: &mut Core) {
        if self.mode != VimMode::Insert {
            if self.is_visual() {
                core.sel.head = clamp_scope(core, core.sel.anchor, core.sel.head);
            }
            self.clamp_normal_caret(core);
        }
    }

    fn apply_motion(&self, core: &mut Core, m: Motion, count: usize, extend: bool) {
        let clamp = self.mode != VimMode::Insert;
        let p = motion_target(core, core.sel.head, &m, count, clamp);
        if extend {
            // A selection never crosses a table's edge.
            core.sel.head = clamp_scope(core, core.sel.anchor, p);
        } else {
            core.sel = Selection::caret(p);
        }
    }

    /// Where an operator's motion goes: (end, inclusive, linewise); `None` when it fails.
    fn compute_motion_target(&self, core: &Core, start: Pos, m: &Motion, count: usize) -> Option<(Pos, bool, bool)> {
        let inclusive = matches!(m, Motion::WordEnd | Motion::BigWordEnd | Motion::LineEnd | Motion::FindChar(FindKind::Forward | FindKind::TillForward, _, _));
        let linewise = matches!(m, Motion::Up | Motion::Down | Motion::DocStart | Motion::DocEnd | Motion::GotoLine(_));
        if let Motion::FindChar(kind, c, repeat) = m {
            return find_char(core, start, *kind, *c, count, *repeat).map(|p| (p, inclusive, linewise));
        }
        Some((motion_target(core, start, m, count, false), inclusive, linewise))
    }

    /// `D` / `C`: to the line's end, and the end of `count - 1` lines more.
    fn dispatch_operator_to_eol(&mut self, core: &mut Core, op: Operator, count: usize) -> bool {
        let h = core.sel.head;
        let end = clamp_scope(core, h, motion_target(core, h, &Motion::LineEnd, count, false));
        self.apply_operator_range(core, op, (h, end), false)
    }

    /// The register takes `a..b` (the selection is left on it): its text, and its content as
    /// blocks, so that `p` brings back formatting and inline objects as ⌘V does.
    fn yank(&mut self, core: &mut Core, a: Pos, b: Pos, linewise: bool) {
        core.sel = Selection { anchor: a, head: b };
        let text = core.selected_text();
        let blocks = if !linewise || a.block != b.block {
            core.selected_blocks_content()
        } else if is_full_block_span(core, a, b) {
            core.block(a.block).cloned().into_iter().collect()
        } else {
            vec![]
        };
        self.register = Register { text, blocks, linewise };
    }

    fn apply_operator_range(&mut self, core: &mut Core, op: Operator, range: (Pos, Pos), linewise: bool) -> bool {
        let (a, b) = order_pair(core, range.0, range.1);
        match op {
            Operator::Indent | Operator::Outdent => {
                let indent = op == Operator::Indent;
                core.sel = Selection { anchor: a, head: b };
                if core.is_code(a.block) {
                    indent_code_lines(core, a, b, indent);
                    return true;
                }
                // Nothing that can move: no edit (and no empty undo step).
                let ids = core.selected_blocks();
                if !ids.iter().any(|id| if indent { core.can_indent(*id) } else { core.can_outdent(*id) }) {
                    core.sel = Selection::caret(a);
                    return false;
                }
                if indent { core.indent() } else { core.outdent() }
                core.sel = Selection::caret(first_non_blank(core, a));
                true
            }
            Operator::Yank | Operator::Delete | Operator::Change => {
                if a == b && !linewise {
                    return false;
                }
                let prev_sel = core.sel;
                self.yank(core, a, b, linewise);
                if op == Operator::Yank {
                    // Op-pending: to the start of what was yanked; a linewise yank from its first line stays.
                    core.sel = if self.mode != VimMode::Normal {
                        prev_sel
                    } else if linewise && line_start_pos(core, prev_sel.head) == a {
                        Selection::caret(prev_sel.head)
                    } else {
                        Selection::caret(a)
                    };
                    return false;
                }
                // Delete or Change
                if linewise && a.block == b.block && is_full_block_span(core, a, b) && a.block != TITLE {
                    if op == Operator::Delete {
                        delete_single_block_safely(core, a.block);
                        core.sel = Selection::caret(first_non_blank(core, core.sel.head));
                    } else {
                        core.delete_selection();
                    }
                    return true;
                }
                // Whole blocks across several lines (`Vjd`): the blocks go, not just their text.
                if linewise && op == Operator::Delete && a.block != b.block && a.block != TITLE && a.offset == 0 && b.offset >= core.len_of(b.block) && !core.is_code(a.block) && !core.is_code(b.block) {
                    let us = core.units();
                    let after = us.iter().position(|u| u.id == b.block).and_then(|i| us.get(i + 1)).map(|u| u.id);
                    core.select_blocks(a.block, b.block);
                    core.delete_selected_blocks();
                    // Block mode, which that leaves on a picture or table before them, is not Vim's.
                    if let Some(bs) = core.block_sel.take() {
                        core.sel = Selection::caret(Pos::new(bs.head, 0));
                    }
                    if let Some(n) = after.filter(|n| core.text_of(*n).is_some()) {
                        core.sel = Selection::caret(Pos::new(n, 0));
                    }
                    core.sel = Selection::caret(first_non_blank(core, core.sel.head));
                    return true;
                }
                // For multi-line block with trailing `\n` on linewise delete
                if linewise && a.block == b.block && let Some(t) = core.text_of(a.block) {
                    let del = expand_linewise_delete_in_block(&t.text, a.offset..b.offset, op == Operator::Delete);
                    core.sel = Selection { anchor: Pos::new(a.block, del.start), head: Pos::new(a.block, del.end) };
                }
                core.delete_selection();
                // `dd` and its kin: on the next line's first non-blank.
                if linewise && op == Operator::Delete {
                    core.sel = Selection::caret(first_non_blank(core, core.sel.head));
                }
                true
            }
        }
    }

    fn exec_line_operator(&mut self, core: &mut Core, op: Operator, count: usize) -> bool {
        let h = core.sel.head;
        match op {
            // `3>>`: this line and two below.
            Operator::Indent | Operator::Outdent => {
                let mut e = h;
                for _ in 1..count {
                    e = step_motion(core, e, &Motion::Down, false);
                }
                let e = clamp_scope(core, h, e);
                self.apply_operator_range(core, op, (h, e), true)
            }
            Operator::Yank | Operator::Delete | Operator::Change => {
                let text_has_nl = core.text_of(h.block).is_some_and(|t| t.text.contains('\n'));
                if !text_has_nl && count == 1 {
                    if h.block == TITLE {
                        let len = core.len_of(TITLE);
                        let txt = core.text_of(TITLE).map(|t| t.text.clone()).unwrap_or_default();
                        self.register = Register { text: txt, blocks: vec![], linewise: true };
                        if op == Operator::Yank {
                            return false;
                        }
                        if len > 0 {
                            core.checkpoint(EditKind::Other);
                            core.replace_in_block(TITLE, 0..len, "");
                            return true;
                        }
                        return op == Operator::Change;
                    }
                    if let Some(b) = core.block(h.block).cloned() {
                        self.register = Register {
                            text: b.text.plain_text(),
                            blocks: vec![b],
                            linewise: true,
                        };
                    }
                    if op == Operator::Yank {
                        return false;
                    }
                    if op == Operator::Delete {
                        delete_single_block_safely(core, h.block);
                        core.sel = Selection::caret(first_non_blank(core, core.sel.head));
                    } else {
                        let len = core.len_of(h.block);
                        core.sel = Selection { anchor: Pos::new(h.block, 0), head: Pos::new(h.block, len) };
                        core.delete_selection();
                    }
                    return true;
                }
                // Logical-line operation (inside code block / soft-broken text, or count > 1).
                let start = line_start_pos(core, h);
                let mut end_pos = h;
                for _ in 1..count {
                    end_pos = step_motion(core, end_pos, &Motion::Down, false);
                }
                let end = line_end_pos(core, clamp_scope(core, h, end_pos));
                self.apply_operator_range(core, op, (start, end), true)
            }
        }
    }

    fn exec_delete_chars(&mut self, core: &mut Core, count: usize, forward: bool) -> bool {
        let h = core.sel.head;
        let Some(t) = core.text_of(h.block) else {
            if forward && h.block != TITLE {
                if let Some(b) = core.block(h.block).cloned() {
                    self.register = Register { text: String::new(), blocks: vec![b], linewise: true };
                }
                delete_single_block_safely(core, h.block);
                return true;
            }
            return false;
        };
        let (ls, le) = line_bounds(&t.text, h.offset);
        if ls == le {
            return false;
        }
        let range = if forward {
            let mut end = h.offset;
            for _ in 0..count {
                if end < le {
                    end = next_grapheme(&t.text, end).min(le);
                }
            }
            h.offset..end
        } else {
            let mut start = h.offset;
            for _ in 0..count {
                if start > ls {
                    start = prev_grapheme(&t.text, start).max(ls);
                }
            }
            start..h.offset
        };
        if range.is_empty() {
            return false;
        }
        self.yank(core, Pos::new(h.block, range.start), Pos::new(h.block, range.end), false);
        core.delete_selection();
        true
    }

    /// `~`: swap the case of `count` characters from the caret, then step past them (within the line).
    fn exec_toggle_case(&self, core: &mut Core, count: usize) -> bool {
        let h = core.sel.head;
        let Some(t) = core.text_of(h.block) else { return false };
        let (_, le) = line_bounds(&t.text, h.offset);
        let mut end = h.offset;
        for _ in 0..count.max(1) {
            if end >= le { break }
            end = next_grapheme(&t.text, end).min(le);
        }
        if end == h.offset { return false }
        let old = &t.text[h.offset..end];
        let new: String = old.chars().flat_map(|c| if c.is_lowercase() { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() }).collect();
        if new != old {
            core.checkpoint(EditKind::Other);
            core.replace_in_block(h.block, h.offset..end, &new);
        }
        core.sel = Selection::caret(Pos::new(h.block, h.offset + new.len()));
        true
    }

    fn exec_replace_char(&self, core: &mut Core, ch: char, count: usize) -> bool {
        let h = core.sel.head;
        let Some(t) = core.text_of(h.block) else { return false };
        let (_, le) = line_bounds(&t.text, h.offset);
        let mut end = h.offset;
        let mut n = 0;
        for _ in 0..count {
            if end < le {
                end = next_grapheme(&t.text, end).min(le);
                n += 1;
            }
        }
        if n < count || n == 0 {
            return false;
        }
        let s: String = std::iter::repeat_n(ch, n).collect();
        core.checkpoint(EditKind::Other);
        core.replace_in_block(h.block, h.offset..end, &s);
        let final_off = prev_grapheme(&core.text_of(h.block).unwrap().text, h.offset + s.len()).max(h.offset);
        core.sel = Selection::caret(Pos::new(h.block, final_off));
        true
    }

    /// `p` / `P`, `count` times: whole lines as lines below / above, characters after / before the
    /// caret, as ⌘V pastes them (formatting and inline objects kept).
    fn exec_paste(&self, core: &mut Core, after: bool, count: usize) -> bool {
        let n = count.max(1);
        let h = core.sel.head;
        if self.register.linewise {
            // The title is one line: lines go below it, as the body's first; nothing goes above it.
            let (target, after) = match h.block {
                TITLE if !after => return false,
                TITLE => match core.doc.blocks.first() { Some(b) => (b.id, false), None => return false },
                id => (id, after),
            };
            let place = if after { DropPlace::After } else { DropPlace::Before };
            if !self.register.blocks.is_empty() && !core.is_code(target) {
                let mut blocks: Vec<Block> = (0..n).flat_map(|_| self.register.blocks.iter().map(|b| b.fresh_ids())).collect();
                core.pasted_comments(&mut blocks);
                if core.is_in_table(target) {
                    blocks.retain(|b| !matches!(b.kind, BlockKind::Table(_)));
                }
                let Some(first_id) = blocks.first().map(|b| b.id) else { return false };
                core.insert_blocks_at(blocks, target, place);
                core.sel = Selection::caret(first_non_blank(core, Pos::new(first_id, 0)));
                return true;
            }
            let line = self.register.text.trim_end_matches('\n');
            let Some(t) = core.text_of(target) else { return false };
            if h.block == TITLE || (!core.is_code(target) && !t.text.contains('\n')) {
                let blocks: Vec<Block> = (0..n).map(|_| Block::text(line)).collect();
                let id = blocks[0].id;
                core.insert_blocks_at(blocks, target, place);
                core.sel = Selection::caret(Pos::new(id, 0));
                return true;
            }
            let (ls, le) = line_bounds(&t.text, h.offset);
            core.checkpoint(EditKind::Other);
            let at = if after {
                core.replace_in_block(target, le..le, &format!("\n{line}").repeat(n));
                le + 1
            } else {
                core.replace_in_block(target, ls..ls, &format!("{line}\n").repeat(n));
                ls
            };
            core.sel = Selection::caret(first_non_blank(core, Pos::new(target, at)));
            return true;
        }
        if self.register.text.is_empty() && self.register.blocks.is_empty() {
            return false;
        }
        let at = match core.text_of(h.block) {
            Some(t) => {
                let (_, le) = line_bounds(&t.text, h.offset);
                if after && h.offset < le { next_grapheme(&t.text, h.offset).min(le) } else { h.offset }
            }
            None => h.offset,
        };
        core.sel = Selection::caret(Pos::new(h.block, at));
        for _ in 0..n {
            if self.register.blocks.is_empty() {
                core.insert_text(&self.register.text);
            } else {
                core.paste_blocks(self.register.blocks.clone());
            }
        }
        // On the last character put in; text of several lines: on its first.
        let end = core.sel.head;
        if self.register.text.contains('\n') || end.block != h.block {
            if core.text_of(h.block).is_some() {
                core.sel = Selection::caret(Pos::new(h.block, at));
            }
        } else if let Some(t) = core.text_of(end.block)
            && end.offset > at
        {
            core.sel = Selection::caret(Pos::new(end.block, prev_grapheme(&t.text, end.offset)));
        }
        true
    }

    /// `J`: `count` lines (two at least) into one.
    fn exec_join(&self, core: &mut Core, count: usize) -> bool {
        let mut any = false;
        for _ in 1..count.max(2) {
            if !join_once(core) {
                break;
            }
            any = true;
        }
        any
    }

    fn open_line(&self, core: &mut Core, below: bool) {
        let h = core.sel.head;
        if h.block == TITLE {
            if below {
                let len = core.len_of(TITLE);
                core.sel = Selection::caret(Pos::new(TITLE, len));
                core.enter();
            }
            return;
        }
        if core.is_code(h.block) {
            let text = core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            let (ls, le) = line_bounds(&text, h.offset);
            let indent: String = text[ls..le].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            core.checkpoint(EditKind::Other);
            if below {
                let ins = format!("\n{indent}");
                core.replace_in_block(h.block, le..le, &ins);
                core.sel = Selection::caret(Pos::new(h.block, le + ins.len()));
            } else {
                let ins = format!("{indent}\n");
                core.replace_in_block(h.block, ls..ls, &ins);
                core.sel = Selection::caret(Pos::new(h.block, ls + indent.len()));
            }
            return;
        }
        // A list's new line is another item (an empty one too, where Enter would leave the list).
        let kind = match core.kind_of(h.block) {
            Some(k @ (BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. })) => k.clone().reset_for_split(),
            _ => BlockKind::Text,
        };
        if below && core.text_of(h.block).is_some_and(|t| !t.is_empty()) {
            let len = core.len_of(h.block);
            core.sel = Selection::caret(Pos::new(h.block, len));
            core.enter();
        } else {
            let b = Block::new(kind, RichText::default());
            let nid = b.id;
            core.insert_blocks_at(vec![b], h.block, if below { DropPlace::After } else { DropPlace::Before });
            core.sel = Selection::caret(Pos::new(nid, 0));
        }
    }

    /// `.`: the last change again at the caret; `count` takes the place of its own (and is kept
    /// for the next `.`).
    fn replay_last_change(&mut self, core: &mut Core, count: Option<usize>) -> bool {
        let Some(last) = self.last_change.clone() else { return false };
        self.replaying = true;
        let mut changed = false;
        match &last.opener {
            Opener::Keys(keys) => {
                self.count = count.or(last.count);
                for k in keys {
                    changed |= self.handle_key(core, k.clone()).changed;
                }
            }
            Opener::Visual(op, region) => changed |= self.visual_again(core, *op, *region),
        }
        if self.mode == VimMode::Insert {
            let typed = last.typed.clone().unwrap_or_default();
            replay_typed(core, &typed);
            if let Some(rec) = &mut self.insert {
                rec.typed = typed;
            }
            self.enter_normal(core);
            changed = true;
        }
        self.replaying = false;
        self.clear_pending();
        self.clamp_normal_caret(core);
        if let (Some(n), Some(lc)) = (count, &mut self.last_change) {
            lc.count = Some(n);
        }
        changed
    }

    /// A Visual operator's `.`: as much text again from the caret (`Region`).
    fn visual_again(&mut self, core: &mut Core, op: Operator, region: Region) -> bool {
        let h = core.sel.head;
        let down = |p: Pos, n: usize| (1..n).fold(p, |p, _| step_motion(core, p, &Motion::Down, false));
        let chars = |p: Pos, n: usize| {
            let Some(t) = core.text_of(p.block) else { return p };
            let (_, le) = line_bounds(&t.text, p.offset);
            Pos::new(p.block, (0..n).fold(p.offset, |o, _| if o < le { next_grapheme(&t.text, o).min(le) } else { o }))
        };
        let (range, linewise) = match region {
            Region::Lines(n) => ((line_start_pos(core, h), line_end_pos(core, clamp_scope(core, h, down(h, n)))), true),
            Region::Chars(n) => ((h, chars(h, n)), false),
            Region::Span { lines, end_col } => {
                let e = clamp_scope(core, h, down(h, lines));
                let e = chars(line_start_pos(core, e), end_col);
                ((h, inclusive_visual_end(core, e, e)), false)
            }
        };
        let changed = self.apply_operator_range(core, op, range, linewise);
        if op == Operator::Change {
            self.begin_insert(Opener::Visual(op, region), false);
        }
        changed
    }

    // ---- Flash jump

    /// Recompute visible Flash matches and conflict-free jump labels.
    pub fn update_flash(&mut self, visible: &[(crate::model::BlockId, &RichText, Range<usize>)], caret: Pos) {
        self.flash.targets = compute_flash_targets(visible, caret, &self.flash.query);
    }

    /// Handle one key in Flash mode. Returns `Some(jump_done)` if consumed, `None` if ignored.
    /// When `needs_refresh` is set on the returned outcome, caller recomputes targets from visible slices.
    pub fn handle_flash_key(&mut self, core: &mut Core, key: &VimKey) -> FlashKeyResult {
        if !self.flash.active {
            return FlashKeyResult::Ignored;
        }
        // An operator's jump (`ds`, `cs`) is one undo step, its Insert included.
        core.begin_group();
        let out = self.flash_key(core, key);
        if self.mode != VimMode::Insert {
            core.end_group();
        }
        out
    }

    fn flash_key(&mut self, core: &mut Core, key: &VimKey) -> FlashKeyResult {
        if key.key == "escape" || (key.ctrl && key.key == "[") {
            let back = self.flash.visual.unwrap_or(VimMode::Normal);
            self.flash = FlashState::default();
            self.mode = back;
            return FlashKeyResult::Cancelled;
        }
        if key.key == "backspace" {
            self.flash.query.pop();
            return FlashKeyResult::Refresh;
        }
        let Some(ch) = key.ch else {
            return FlashKeyResult::Stay;
        };
        if key.ctrl || key.alt {
            return FlashKeyResult::Stay;
        }
        // Check if `ch` directly matches a unique label (or single-char prefix of a two-char label).
        if !self.flash.query.is_empty() {
            let mut exact = None;
            let mut prefix_hits = Vec::new();
            for t in &self.flash.targets {
                if t.label.len() == 1 && t.label.starts_with(ch) {
                    exact = Some(t.clone());
                    break;
                }
                if t.label.starts_with(ch) {
                    prefix_hits.push(t.clone());
                }
            }
            if let Some(target) = exact {
                return self.finish_flash_jump(core, &target);
            }
            if !prefix_hits.is_empty() {
                // Narrow down to targets starting with this two-char label prefix, stripping the first char.
                self.flash.targets = prefix_hits
                    .into_iter()
                    .map(|mut t| {
                        t.label.remove(0);
                        t
                    })
                    .collect();
                if self.flash.targets.len() == 1 && self.flash.targets[0].label.is_empty() {
                    let target = self.flash.targets[0].clone();
                    return self.finish_flash_jump(core, &target);
                }
                return FlashKeyResult::Stay;
            }
        }
        self.flash.query.push(ch);
        FlashKeyResult::Refresh
    }

    fn finish_flash_jump(&mut self, core: &mut Core, target: &FlashTarget) -> FlashKeyResult {
        let op = self.flash.op;
        let visual = self.flash.visual;
        self.flash = FlashState::default();
        let dest = Pos::new(target.block, target.range.start);
        if let Some(op) = op {
            let start = core.sel.head;
            let range = order_pair(core, start, clamp_scope(core, start, dest));
            let changed = self.apply_operator_range(core, op, range, false);
            if op == Operator::Change {
                self.begin_insert(Opener::Keys(vec![]), false);
            } else {
                self.finish_edit(vec![], core);
            }
            return FlashKeyResult::Jumped { changed };
        }
        if let Some(vm) = visual {
            self.mode = vm;
            core.sel.head = clamp_scope(core, core.sel.anchor, dest);
            return FlashKeyResult::Jumped { changed: true };
        }
        core.sel = Selection::caret(dest);
        self.clamp_normal_caret(core);
        FlashKeyResult::Jumped { changed: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashKeyResult {
    Ignored,
    Stay,
    Refresh,
    Cancelled,
    Jumped { changed: bool },
}

// ------------------------------------------------------------------ Flash algorithm

const FLASH_LABELS: &str = "asdghklqwertyuiopzxcvbnmfj";

/// Find all matches of `query` inside the given visible block ranges, sort by
/// distance to `caret`, and assign labels that never collide with continuation chars.
pub fn compute_flash_targets(
    visible: &[(crate::model::BlockId, &RichText, Range<usize>)],
    caret: Pos,
    query: &str,
) -> Vec<FlashTarget> {
    if query.is_empty() {
        return vec![];
    }
    let smart_case = query.chars().any(|c| c.is_uppercase());
    let q_chars: Vec<char> = query
        .chars()
        .map(|c| if smart_case { c } else { c.to_lowercase().next().unwrap_or(c) })
        .collect();

    struct RawHit {
        block: crate::model::BlockId,
        range: Range<usize>,
        next_char: Option<char>,
        dist: usize,
    }

    let caret_bi = visible.iter().position(|(id, _, _)| *id == caret.block);
    let mut hits = Vec::new();
    for (bi, (id, rt, vis_range)) in visible.iter().enumerate() {
        let raw_inlines: Vec<Range<usize>> = rt.spans().filter(|(_, m)| m.inline.is_some()).map(|(r, _)| r).collect();
        let chars: Vec<(usize, char)> = rt.text.char_indices().collect();
        let mut i = 0;
        while i + q_chars.len() <= chars.len() {
            let start = chars[i].0;
            let end = chars.get(i + q_chars.len()).map_or(rt.len(), |(o, _)| *o);
            if start >= vis_range.start && end <= vis_range.end {
                let matched = chars[i..i + q_chars.len()].iter().zip(&q_chars).all(|((_, c), q)| {
                    let lc = if smart_case { *c } else { c.to_lowercase().next().unwrap_or(*c) };
                    lc == *q
                });
                if matched && !raw_inlines.iter().any(|r| r.start < end && start < r.end) {
                    let next_char = chars.get(i + q_chars.len()).map(|(_, c)| *c);
                    let dist = match caret_bi {
                        Some(cb) if cb == bi => start.abs_diff(caret.offset),
                        Some(cb) => cb.abs_diff(bi) * 10_000 + start,
                        None => bi * 10_000 + start,
                    };
                    hits.push(RawHit { block: *id, range: start..end, next_char, dist });
                    i += q_chars.len();
                    continue;
                }
            }
            i += 1;
        }
    }
    hits.sort_by_key(|h| h.dist);

    // Exclude characters that appear immediately after any match so continuing to type
    // `query` never misfires as a label jump.
    let mut forbidden = Vec::<char>::new();
    for h in &hits {
        if let Some(nc) = h.next_char {
            if !forbidden.contains(&nc) {
                forbidden.push(nc);
            }
            let lower = nc.to_lowercase().next().unwrap_or(nc);
            if !forbidden.contains(&lower) {
                forbidden.push(lower);
            }
        }
    }

    let avail: Vec<char> = FLASH_LABELS.chars().filter(|c| !forbidden.contains(c)).collect();
    if avail.is_empty() {
        return vec![];
    }

    let n = hits.len();
    let mut labels = Vec::with_capacity(n);
    if n <= avail.len() {
        for &c in avail.iter().take(n) {
            labels.push(c.to_string());
        }
    } else {
        // Reserve enough prefix letters for two-char labels when hits exceed single labels.
        let group_size = avail.len();
        let two_groups = ((n - avail.len()) + group_size - 1) / (group_size - 1).max(1);
        let single_count = avail.len().saturating_sub(two_groups);
        for &c in avail.iter().take(single_count) {
            labels.push(c.to_string());
        }
        'outer: for &p in avail.iter().skip(single_count) {
            for &s in &avail {
                if labels.len() >= n {
                    break 'outer;
                }
                labels.push(format!("{p}{s}"));
            }
        }
    }

    hits.into_iter()
        .zip(labels)
        .map(|(h, label)| FlashTarget { block: h.block, range: h.range, label })
        .collect()
}

// ------------------------------------------------------------------ helpers

pub fn line_bounds(text: &str, offset: usize) -> (usize, usize) {
    let off = offset.min(text.len());
    let start = text[..off].rfind('\n').map_or(0, |i| i + 1);
    let end = text[off..].find('\n').map_or(text.len(), |i| off + i);
    (start, end)
}

fn line_start_pos(core: &Core, p: Pos) -> Pos {
    let Some(t) = core.text_of(p.block) else { return Pos::new(p.block, 0) };
    let (ls, _) = line_bounds(&t.text, p.offset);
    Pos::new(p.block, ls)
}

fn line_end_pos(core: &Core, p: Pos) -> Pos {
    let Some(t) = core.text_of(p.block) else { return Pos::new(p.block, 0) };
    let (_, le) = line_bounds(&t.text, p.offset);
    Pos::new(p.block, le)
}

fn prev_pos_in_block(core: &Core, p: Pos) -> Pos {
    let Some(t) = core.text_of(p.block) else { return p };
    let (ls, _) = line_bounds(&t.text, p.offset);
    if p.offset > ls {
        Pos::new(p.block, prev_grapheme(&t.text, p.offset).max(ls))
    } else {
        p
    }
}

fn inclusive_visual_end(core: &Core, a: Pos, b: Pos) -> Pos {
    let _ = a;
    let Some(t) = core.text_of(b.block) else { return b };
    let (_, le) = line_bounds(&t.text, b.offset);
    if b.offset < le {
        Pos::new(b.block, next_grapheme(&t.text, b.offset).min(le))
    } else {
        b
    }
}

fn char_to_motion(ch: char, last_find: Option<(FindKind, char)>) -> Option<Motion> {
    Some(match ch {
        'h' => Motion::Left,
        'l' => Motion::Right,
        'j' => Motion::Down,
        'k' => Motion::Up,
        'w' => Motion::WordStart,
        'W' => Motion::BigWordStart,
        'b' => Motion::WordBack,
        'B' => Motion::BigWordBack,
        'e' => Motion::WordEnd,
        'E' => Motion::BigWordEnd,
        '0' => Motion::LineStart,
        '^' => Motion::LineFirstNonBlank,
        '$' => Motion::LineEnd,
        'G' => Motion::DocEnd,
        '{' => Motion::ParagraphPrev,
        '}' => Motion::ParagraphNext,
        ';' => {
            let (kind, c) = last_find?;
            Motion::FindChar(kind, c, true)
        }
        ',' => {
            let (kind, c) = last_find?;
            let rev = match kind {
                FindKind::Forward => FindKind::Backward,
                FindKind::Backward => FindKind::Forward,
                FindKind::TillForward => FindKind::TillBackward,
                FindKind::TillBackward => FindKind::TillForward,
            };
            Motion::FindChar(rev, c, true)
        }
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn classify(c: char, big_word: bool) -> CharClass {
    if c.is_whitespace() {
        CharClass::Space
    } else if big_word || c.is_alphanumeric() || c == '_' || c == '\u{FFFC}' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

fn vim_next_word(s: &str, offset: usize, big_word: bool) -> usize {
    let mut it = s[offset..].grapheme_indices(true).map(|(i, g)| (offset + i, g));
    let Some((_, first)) = it.next() else { return s.len() };
    let cls = classify(first.chars().next().unwrap_or(' '), big_word);
    let mut saw_space = cls == CharClass::Space;
    for (i, g) in it {
        let c = classify(g.chars().next().unwrap_or(' '), big_word);
        if c == CharClass::Space {
            saw_space = true;
        } else if saw_space || c != cls {
            return i;
        }
    }
    s.len()
}

fn vim_prev_word(s: &str, offset: usize, big_word: bool) -> usize {
    let mut gs: Vec<(usize, &str)> = s[..offset].grapheme_indices(true).collect();
    while gs.last().is_some_and(|(_, g)| g.chars().next().is_some_and(char::is_whitespace)) {
        gs.pop();
    }
    let Some((mut start, last)) = gs.pop() else { return 0 };
    let cls = classify(last.chars().next().unwrap_or(' '), big_word);
    // Walk back while same non-space class.
    let mut idx = gs.len();
    while idx > 0 {
        let (pos, g) = gs[idx - 1];
        if classify(g.chars().next().unwrap_or(' '), big_word) != cls {
            return start;
        }
        start = pos;
        idx -= 1;
    }
    start
}

/// The last character of the first word at or after `from` (blanks and line breaks skipped);
/// `None` when no word follows.
fn word_end_from(s: &str, from: usize, big_word: bool) -> Option<usize> {
    let mut it = s[from..].grapheme_indices(true).map(|(i, g)| (from + i, g)).skip_while(|(_, g)| g.chars().all(char::is_whitespace)).peekable();
    let (mut cur, first) = it.next()?;
    let cls = classify(first.chars().next().unwrap_or(' '), big_word);
    while let Some((i, g)) = it.next_if(|(_, g)| classify(g.chars().next().unwrap_or(' '), big_word) == cls) {
        let _ = g;
        cur = i;
    }
    Some(cur)
}

/// `cw`'s end: the current word's last character (where the caret is, on that character).
fn word_end_at(core: &Core, p: Pos, big: bool) -> Pos {
    let Some(t) = core.text_of(p.block) else { return p };
    let (_, le) = line_bounds(&t.text, p.offset);
    let line = &t.text[..le];
    let Some(g) = line[p.offset..].graphemes(true).next() else { return p };
    let cls = classify(g.chars().next().unwrap_or(' '), big);
    let mut end = p.offset;
    for (i, g) in line[p.offset..].grapheme_indices(true).skip(1) {
        if classify(g.chars().next().unwrap_or(' '), big) != cls {
            break;
        }
        end = p.offset + i;
    }
    Pos::new(p.block, end)
}

fn is_heading_unit(core: &Core, id: crate::model::BlockId) -> bool {
    id == TITLE || matches!(core.block(id).map(|b| &b.kind), Some(BlockKind::Heading { .. }))
}

fn step_motion(core: &Core, p: Pos, m: &Motion, clamp_normal: bool) -> Pos {
    let us = core.units();
    let Some(ui) = us.iter().position(|u| u.id == p.block) else { return p };
    let text_opt = core.text_of(p.block);
    match m {
        Motion::Left => {
            let Some(t) = text_opt else { return p };
            let (ls, _) = line_bounds(&t.text, p.offset);
            Pos::new(p.block, if p.offset > ls { prev_grapheme(&t.text, p.offset).max(ls) } else { ls })
        }
        Motion::Right => {
            let Some(t) = text_opt else { return p };
            let (ls, le) = line_bounds(&t.text, p.offset);
            let limit = if clamp_normal && le > ls { prev_grapheme(&t.text, le).max(ls) } else { le };
            Pos::new(p.block, if p.offset < limit { next_grapheme(&t.text, p.offset).min(limit) } else { limit })
        }
        Motion::Up => {
            if let Some(t) = text_opt {
                let (ls, _) = line_bounds(&t.text, p.offset);
                if ls > 0 {
                    let (pls, _) = line_bounds(&t.text, ls - 1);
                    return Pos::new(p.block, pls);
                }
            }
            ui.checked_sub(1).map_or(p, |k| Pos::new(us[k].id, 0))
        }
        Motion::Down => {
            if let Some(t) = text_opt {
                let (_, le) = line_bounds(&t.text, p.offset);
                if le < t.len() && t.text[le..].starts_with('\n') {
                    return Pos::new(p.block, le + 1);
                }
            }
            us.get(ui + 1).map_or(p, |u| Pos::new(u.id, 0))
        }
        Motion::LineStart => {
            let Some(t) = text_opt else { return p };
            let (ls, _) = line_bounds(&t.text, p.offset);
            Pos::new(p.block, ls)
        }
        Motion::LineFirstNonBlank => {
            let Some(t) = text_opt else { return p };
            let (ls, le) = line_bounds(&t.text, p.offset);
            let skip = t.text[ls..le].grapheme_indices(true).find(|(_, g)| !g.chars().all(char::is_whitespace)).map_or(0, |(i, _)| i);
            Pos::new(p.block, ls + skip)
        }
        Motion::LineEnd => {
            let Some(t) = text_opt else { return p };
            let (ls, le) = line_bounds(&t.text, p.offset);
            let target = if clamp_normal && le > ls { prev_grapheme(&t.text, le).max(ls) } else { le };
            Pos::new(p.block, target)
        }
        Motion::WordStart | Motion::BigWordStart => {
            let big = matches!(m, Motion::BigWordStart);
            if let Some(t) = text_opt {
                let (_, le) = line_bounds(&t.text, p.offset);
                if p.offset < le {
                    let nw = vim_next_word(&t.text, p.offset, big);
                    if nw < le || !clamp_normal {
                        return Pos::new(p.block, nw.min(le));
                    }
                }
                // The next line's first word; an empty line is one, a line of blanks is not.
                let mut ls = le + 1;
                while ls <= t.len() && t.text[..ls].ends_with('\n') {
                    let (_, e) = line_bounds(&t.text, ls);
                    let blank = t.text[ls..e].chars().all(char::is_whitespace);
                    if ls == e || !blank {
                        return first_non_blank(core, Pos::new(p.block, ls));
                    }
                    ls = e + 1;
                }
            }
            // The next block's first word (an operator's motion stops at its start).
            match us.get(ui + 1) {
                Some(n) if clamp_normal => first_non_blank(core, Pos::new(n.id, 0)),
                Some(n) => Pos::new(n.id, 0),
                None => p,
            }
        }
        Motion::WordBack | Motion::BigWordBack => {
            let big = matches!(m, Motion::BigWordBack);
            if let Some(t) = text_opt {
                let (ls, _) = line_bounds(&t.text, p.offset);
                if p.offset > ls {
                    let pw = vim_prev_word(&t.text, p.offset, big);
                    if pw >= ls {
                        return Pos::new(p.block, pw);
                    }
                }
                if ls > 0 {
                    return Pos::new(p.block, vim_prev_word(&t.text, ls - 1, big));
                }
            }
            if let Some(prev_u) = ui.checked_sub(1).map(|k| us[k]) {
                let len = core.len_of(prev_u.id);
                let off = core.text_of(prev_u.id).map_or(0, |t| if len > 0 { vim_prev_word(&t.text, len, big) } else { 0 });
                Pos::new(prev_u.id, off)
            } else {
                p
            }
        }
        Motion::WordEnd | Motion::BigWordEnd => {
            let big = matches!(m, Motion::BigWordEnd);
            // Past the current character, to the end of the next word: in this block, or the
            // first block after it with a word (blank lines skipped; a picture is a word).
            if let Some(t) = text_opt
                && let Some(e) = word_end_from(&t.text, next_grapheme(&t.text, p.offset.min(t.len())), big)
            {
                return Pos::new(p.block, e);
            }
            for u in &us[ui + 1..] {
                match core.text_of(u.id) {
                    Some(t) => {
                        if let Some(e) = word_end_from(&t.text, 0, big) {
                            return Pos::new(u.id, e);
                        }
                    }
                    None => return Pos::new(u.id, 0),
                }
            }
            p
        }
        Motion::DocStart => first_non_blank(core, Pos::new(us.get(1).unwrap_or(&us[0]).id, 0)),
        Motion::DocEnd => first_non_blank(core, Pos::new(us.last().unwrap_or(&us[0]).id, 0)),
        Motion::GotoLine(n) => first_non_blank(core, Pos::new(us[(*n).clamp(1, us.len().max(2) - 1).min(us.len() - 1)].id, 0)),
        Motion::ParagraphNext => {
            for k in ui + 1..us.len() {
                if core.text_of(us[k].id).is_some_and(|t| t.is_empty()) {
                    return Pos::new(us[k].id, 0);
                }
            }
            // No blank line below: the last line's end.
            let last = us.last().unwrap_or(&us[0]).id;
            let len = core.len_of(last);
            let end = Pos::new(last, len);
            match core.text_of(last) {
                Some(t) if clamp_normal && len > 0 => Pos::new(last, prev_grapheme(&t.text, len).max(line_start_pos(core, end).offset)),
                _ => end,
            }
        }
        Motion::ParagraphPrev => {
            for k in (0..ui).rev() {
                if core.text_of(us[k].id).is_some_and(|t| t.is_empty()) {
                    return Pos::new(us[k].id, 0);
                }
            }
            let first = us.get(1).unwrap_or(&us[0]);
            Pos::new(first.id, 0)
        }
        Motion::HeadingNext => {
            for k in ui + 1..us.len() {
                if is_heading_unit(core, us[k].id) {
                    return Pos::new(us[k].id, 0);
                }
            }
            p
        }
        Motion::HeadingPrev => {
            if p.offset > 0 && is_heading_unit(core, p.block) {
                return Pos::new(p.block, 0);
            }
            for k in (0..ui).rev() {
                if is_heading_unit(core, us[k].id) {
                    return Pos::new(us[k].id, 0);
                }
            }
            p
        }
        Motion::FindChar(kind, c, repeat) => find_char(core, p, *kind, *c, 1, *repeat).unwrap_or(p),
    }
}

/// `count` motions from `start`. `2$`: the end of the line below; `G` / `gg` / `{count}G` once;
/// `f` and its kin stay put when they find nothing.
fn motion_target(core: &Core, start: Pos, m: &Motion, count: usize, clamp: bool) -> Pos {
    match m {
        Motion::LineEnd => {
            let p = (1..count.max(1)).fold(start, |p, _| step_motion(core, p, &Motion::Down, false));
            step_motion(core, p, m, clamp)
        }
        Motion::DocStart | Motion::DocEnd | Motion::GotoLine(_) => step_motion(core, start, m, clamp),
        Motion::FindChar(kind, c, repeat) => find_char(core, start, *kind, *c, count, *repeat).unwrap_or(start),
        _ => (0..count).fold(start, |p, _| step_motion(core, p, m, clamp)),
    }
}

/// `f` `F` `t` `T` in the caret's line: the `count`th match. A `t` / `T` repeated by `;` / `,`
/// skips the match it stands next to, so it goes on to the next (Vim without `;` in 'cpo').
fn find_char(core: &Core, p: Pos, kind: FindKind, target: char, count: usize, repeat: bool) -> Option<Pos> {
    let t = core.text_of(p.block)?;
    let (ls, le) = line_bounds(&t.text, p.offset);
    let line = &t.text[..le];
    let hit = |g: &str| g.starts_with(target);
    let n = count.max(1);
    match kind {
        FindKind::Forward | FindKind::TillForward => {
            let till = kind == FindKind::TillForward;
            let mut gs = line[p.offset..].grapheme_indices(true).skip(1).map(|(i, g)| (p.offset + i, g)).peekable();
            if till && repeat {
                gs.next_if(|(_, g)| hit(g));
            }
            let (at, _) = gs.filter(|(_, g)| hit(g)).nth(n - 1)?;
            Some(Pos::new(p.block, if till { prev_grapheme(&t.text, at).max(p.offset) } else { at }))
        }
        FindKind::Backward | FindKind::TillBackward => {
            let till = kind == FindKind::TillBackward;
            let mut gs: Vec<(usize, &str)> = t.text[ls..p.offset].grapheme_indices(true).map(|(i, g)| (ls + i, g)).collect();
            if till && repeat && gs.last().is_some_and(|(_, g)| hit(g)) {
                gs.pop();
            }
            let &(at, g) = gs.iter().rev().filter(|(_, g)| hit(g)).nth(n - 1)?;
            Some(Pos::new(p.block, if till { at + g.len() } else { at }))
        }
    }
}

/// The first non-blank of `p`'s line (its start on an atomic block).
fn first_non_blank(core: &Core, p: Pos) -> Pos {
    step_motion(core, p, &Motion::LineFirstNonBlank, false)
}

/// `p` kept inside the table cell `from` is in (or outside tables, if `from` is): a selection, and
/// so an operator's range, never crosses a cell's or a table's edge. Past it, the last line before.
fn clamp_scope(core: &Core, from: Pos, p: Pos) -> Pos {
    let us = core.units();
    let (Some(fi), Some(pi)) = (us.iter().position(|u| u.id == from.block), us.iter().position(|u| u.id == p.block)) else { return p };
    // The table cell (or the text outside tables) `from` is in, as a mouse selection keeps to one.
    let home = |k: usize| (us[k].scope, core.cell_of(us[k].id));
    let scope = home(fi);
    if home(pi) == scope {
        return p;
    }
    if pi > fi {
        let k = (fi..pi).take_while(|&k| home(k) == scope).last().unwrap_or(fi);
        Pos::new(us[k].id, core.len_of(us[k].id))
    } else {
        let k = (pi + 1..=fi).rev().take_while(|&k| home(k) == scope).last().unwrap_or(fi);
        Pos::new(us[k].id, 0)
    }
}

fn order_pair_in(units: &[crate::editor::core::Unit], a: Pos, b: Pos) -> (Pos, Pos) {
    let ai = units.iter().position(|u| u.id == a.block).unwrap_or(0);
    let bi = units.iter().position(|u| u.id == b.block).unwrap_or(0);
    if (ai, a.offset) <= (bi, b.offset) { (a, b) } else { (b, a) }
}

fn order_pair(core: &Core, a: Pos, b: Pos) -> (Pos, Pos) {
    order_pair_in(&core.units(), a, b)
}

/// An operator's range from its motion, and whether it is linewise. An exclusive motion that ends
/// at the start of a later line ends at the end of the line before instead, and is linewise when
/// it starts at or before its line's first non-blank (`:help o_v`'s "exclusive-linewise": `d}`,
/// `dw` on an empty line, `d]h`).
fn operator_range(core: &Core, start: Pos, end: Pos, inclusive: bool, linewise: bool) -> ((Pos, Pos), bool) {
    let (a, mut b) = order_pair(core, start, end);
    if !linewise && !inclusive && b != a && line_start_pos(core, b) == b && line_start_pos(core, a) != b {
        let us = core.units();
        let prev = if b.offset > 0 {
            Some(Pos::new(b.block, b.offset - 1))
        } else {
            us.iter().position(|u| u.id == b.block).filter(|&i| i > 1).map(|i| Pos::new(us[i - 1].id, core.len_of(us[i - 1].id)))
        };
        if let Some(prev) = prev.filter(|p| order_pair(core, a, *p).0 == a) {
            let lw = a.offset <= first_non_blank(core, a).offset;
            return if lw { ((line_start_pos(core, a), line_end_pos(core, prev)), true) } else { ((a, prev), false) };
        }
    }
    if linewise {
        return ((line_start_pos(core, a), line_end_pos(core, b)), true);
    }
    if inclusive && let Some(t) = core.text_of(b.block) {
        let (_, le) = line_bounds(&t.text, b.offset);
        if b.offset < le {
            b.offset = next_grapheme(&t.text, b.offset).min(le);
        }
    }
    ((a, b), false)
}

/// How much a Visual selection from `a` to `b` (inclusive) covers, for its `.`.
fn visual_region(core: &Core, a: Pos, b: Pos, linewise: bool) -> Region {
    let (bs, mut p, mut lines) = (line_start_pos(core, b), line_start_pos(core, a), 1);
    while p != bs && lines < 100_000 {
        let q = step_motion(core, p, &Motion::Down, false);
        if q == p {
            break;
        }
        (p, lines) = (line_start_pos(core, q), lines + 1);
    }
    let graphemes = |p: Pos, r: Range<usize>| core.text_of(p.block).map_or(0, |t| t.text[r].graphemes(true).count());
    match (linewise, lines) {
        (true, n) => Region::Lines(n),
        (false, 1) => Region::Chars(graphemes(a, a.offset..inclusive_visual_end(core, b, b).offset)),
        (false, n) => Region::Span { lines: n, end_col: graphemes(b, bs.offset..b.offset) },
    }
}

/// `J` once: the caret's line and the next, one space between (none after a blank, before an
/// empty line or a `)`), the next line's leading blanks dropped; the caret at the join. Lines of
/// one block, or the next block of text in the same place (not code, the title, a table's next
/// cell). False when there is nothing to join.
fn join_once(core: &mut Core) -> bool {
    let h = core.sel.head;
    let Some(t) = core.text_of(h.block).map(|t| t.text.clone()) else { return false };
    let (_, le) = line_bounds(&t, h.offset);
    let space = |next: &str| le > 0 && !t[..le].ends_with(char::is_whitespace) && !next.is_empty() && !next.starts_with('\n') && !next.starts_with(')');
    if le < t.len() {
        let ws = t[le + 1..].bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
        let sp = space(&t[le + 1 + ws..]);
        core.checkpoint(EditKind::Other);
        core.replace_in_block(h.block, le..le + 1 + ws, if sp { " " } else { "" });
        core.sel = Selection::caret(Pos::new(h.block, le));
        return true;
    }
    let us = core.units();
    let Some(i) = us.iter().position(|u| u.id == h.block) else { return false };
    let Some(next) = us.get(i + 1).copied() else { return false };
    let first_in_cell = core.path(next.id).is_some_and(|q| matches!(q.last(), Some(Seg::Cell(_, _, 0))));
    if !next.text || next.scope != us[i].scope || first_in_cell || core.is_code(h.block) || core.is_code(next.id) || h.block == TITLE {
        return false;
    }
    let nt = core.text_of(next.id).map(|t| t.text.clone()).unwrap_or_default();
    let ws = nt.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
    let sp = space(&nt[ws..]);
    if ws > 0 {
        core.replace_in_block(next.id, 0..ws, "");
    }
    core.sel = Selection::caret(Pos::new(h.block, le));
    core.delete_forward();
    if sp {
        core.insert_text(" ");
    }
    core.sel = Selection::caret(Pos::new(h.block, le));
    true
}

/// What an Insert typed, put in again as the editor would (`Editor::type_text`, its Enter and
/// Backspace): a line-start Markdown marker becomes its block, `**x**` its marks, and so on.
fn replay_typed(core: &mut Core, typed: &[Typed]) {
    for t in typed {
        match t {
            Typed::Text(s) => {
                core.insert_text(s);
                if s == " " {
                    let _ = core.markdown_block_shortcut() || core.markdown_divider() || core.autolink();
                } else if s == "-" {
                    core.markdown_divider();
                }
                core.markdown_inline_shortcut();
            }
            Typed::Enter => {
                if !core.markdown_enter_shortcut() {
                    core.enter();
                }
            }
            Typed::Backspace => core.backspace(),
        }
    }
}

fn is_full_block_span(core: &Core, a: Pos, b: Pos) -> bool {
    a.block == b.block && a.offset == 0 && b.offset >= core.len_of(b.block)
}

fn delete_single_block_safely(core: &mut Core, id: crate::model::BlockId) {
    if id == TITLE {
        return;
    }
    // If deleting the last remaining body block, clear it instead of creating a new id unnecessarily,
    // or let `delete_block` normalize cleanly.
    if core.doc.blocks.len() == 1 && core.doc.blocks[0].id == id && core.doc.blocks[0].children.is_empty() && matches!(core.doc.blocks[0].kind, BlockKind::Text) {
        let len = core.len_of(id);
        if len > 0 {
            core.checkpoint(EditKind::Other);
            core.replace_in_block(id, 0..len, "");
            core.sel = Selection::caret(Pos::new(id, 0));
        }
        return;
    }
    core.delete_block(id);
}

fn expand_linewise_delete_in_block(text: &str, r: Range<usize>, delete_newline: bool) -> Range<usize> {
    if !delete_newline {
        return r;
    }
    if r.end < text.len() && text[r.end..].starts_with('\n') {
        r.start..r.end + 1
    } else if r.start > 0 && text[..r.start].ends_with('\n') {
        r.start - 1..r.end
    } else {
        r
    }
}

fn indent_code_lines(core: &mut Core, a: Pos, b: Pos, indent: bool) {
    let (a, b) = order_pair(core, a, b);
    let Some(t) = core.text_of(a.block).map(|r| r.text.clone()) else { return };
    let (ls, _) = line_bounds(&t, a.offset.min(t.len()));
    // A range running past the code block (`>j` on its last line) indents to the block's end.
    let le = if b.block == a.block { line_bounds(&t, b.offset.min(t.len())).1 } else { t.len() }.max(ls);
    let slice = &t[ls..le];
    // Four spaces a level; empty lines stay empty (as Vim's `>`), `<` takes a tab too.
    let out: String = slice
        .split('\n')
        .map(|line| {
            if indent {
                if line.is_empty() { String::new() } else { format!("    {line}") }
            } else if let Some(rest) = line.strip_prefix('\t') {
                rest.to_string()
            } else {
                let n = line.chars().take(4).take_while(|c| *c == ' ').count();
                line[n..].to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if out != slice {
        core.checkpoint(EditKind::Other);
        core.replace_in_block(a.block, ls..le, &out);
    }
    core.sel = Selection::caret(first_non_blank(core, Pos::new(a.block, ls)));
}

fn resolve_text_object(core: &Core, ch: char, inner: bool) -> Option<(Pos, Pos)> {
    let h = core.sel.head;
    let t = core.text_of(h.block)?;
    let (ls, le) = line_bounds(&t.text, h.offset);
    let line = &t.text[ls..le];
    let rel = h.offset.saturating_sub(ls);
    let (s, e) = match ch {
        'w' | 'W' => {
            let big = ch == 'W';
            let gs: Vec<(usize, &str)> = line.grapheme_indices(true).collect();
            let idx = gs.iter().rposition(|(i, _)| *i <= rel).unwrap_or(0);
            let cls = gs.get(idx).map(|(_, g)| classify(g.chars().next().unwrap_or(' '), big))?;
            let mut l = idx;
            while l > 0 && classify(gs[l - 1].1.chars().next().unwrap_or(' '), big) == cls {
                l -= 1;
            }
            let mut r = idx;
            while r + 1 < gs.len() && classify(gs[r + 1].1.chars().next().unwrap_or(' '), big) == cls {
                r += 1;
            }
            // `aw` on blanks: the blanks and the word after them.
            if !inner && cls == CharClass::Space && r + 1 < gs.len() {
                let wc = classify(gs[r + 1].1.chars().next().unwrap_or(' '), big);
                r += 1;
                while r + 1 < gs.len() && classify(gs[r + 1].1.chars().next().unwrap_or(' '), big) == wc {
                    r += 1;
                }
                return Some((Pos::new(h.block, ls + gs[l].0), Pos::new(h.block, ls + gs[r].0 + gs[r].1.len())));
            }
            let mut start = gs[l].0;
            let mut end = gs[r].0 + gs[r].1.len();
            if !inner && cls != CharClass::Space {
                let after = gs[r + 1..].iter().take_while(|(_, g)| g.chars().all(char::is_whitespace)).map(|(_, g)| g.len()).sum::<usize>();
                if after > 0 {
                    end += after;
                } else {
                    let before = gs[..l].iter().rev().take_while(|(_, g)| g.chars().all(char::is_whitespace)).map(|(_, g)| g.len()).sum::<usize>();
                    start -= before;
                }
            }
            (start, end)
        }
        '"' | '\'' | '`' => find_quote_pair(line, rel, ch, inner)?,
        // Brackets pair across the block's lines (a code block's `{ … }`).
        '(' | ')' | 'b' => return find_bracket_pair(&t.text, h.offset, '(', ')', inner).map(|(s, e)| (Pos::new(h.block, s), Pos::new(h.block, e))),
        '[' | ']' => return find_bracket_pair(&t.text, h.offset, '[', ']', inner).map(|(s, e)| (Pos::new(h.block, s), Pos::new(h.block, e))),
        '{' | '}' | 'B' => return find_bracket_pair(&t.text, h.offset, '{', '}', inner).map(|(s, e)| (Pos::new(h.block, s), Pos::new(h.block, e))),
        '<' | '>' => return find_bracket_pair(&t.text, h.offset, '<', '>', inner).map(|(s, e)| (Pos::new(h.block, s), Pos::new(h.block, e))),
        _ => return None,
    };
    Some((Pos::new(h.block, ls + s), Pos::new(h.block, ls + e)))
}

/// `i"` / `a"` and the other quotes, in one line as Vim (`:help a"`): on a quote, the pairs count
/// from the line's start; elsewhere the quotes around the caret, or before any, the first pair
/// after it. A quote after a backslash is not one. `a"` takes the blanks after it (or before).
fn find_quote_pair(line: &str, rel: usize, q: char, inner: bool) -> Option<(usize, usize)> {
    let qs: Vec<usize> = line.char_indices().filter(|&(i, c)| c == q && line[..i].chars().rev().take_while(|c| *c == '\\').count() % 2 == 0).map(|(i, _)| i).collect();
    let (a, b) = if let Some(k) = qs.iter().position(|&i| i == rel) {
        if k % 2 == 0 { (rel, *qs.get(k + 1)?) } else { (qs[k - 1], rel) }
    } else {
        match (qs.iter().rposition(|&i| i < rel), qs.iter().position(|&i| i > rel)) {
            (Some(p), Some(n)) => (qs[p], qs[n]),
            (None, Some(n)) => (qs[n], *qs.get(n + 1)?),
            _ => return None,
        }
    };
    let qlen = q.len_utf8();
    if inner {
        return Some((a + qlen, b));
    }
    let blank = |c: &char| *c == ' ' || *c == '\t';
    let after: usize = line[b + qlen..].chars().take_while(blank).map(char::len_utf8).sum();
    let before: usize = if after == 0 { line[..a].chars().rev().take_while(blank).map(char::len_utf8).sum() } else { 0 };
    Some((a - before, b + qlen + after))
}

/// The innermost `open`…`close` around `rel` in `text`. Inner over whole lines (`{` ending its
/// line, `}` alone on its own) leaves the brackets' lines as they are, as Vim's `i{`.
fn find_bracket_pair(text: &str, rel: usize, open: char, close: char, inner: bool) -> Option<(usize, usize)> {
    let mut stack = Vec::new();
    let mut best: Option<(usize, usize)> = None;
    for (i, c) in text.char_indices() {
        if c == open {
            stack.push(i);
        } else if c == close
            && let Some(a) = stack.pop()
            && a <= rel
            && rel <= i
        {
            best = Some((a, i));
            break;
        }
    }
    let (a, b) = best?;
    if !inner {
        return Some((a, b + close.len_utf8()));
    }
    let mut s = a + open.len_utf8();
    let mut e = b;
    if text[s..e].starts_with('\n') {
        s += 1;
        if let Some(ls) = text[s..e].rfind('\n').map(|i| s + i + 1)
            && text[ls..e].chars().all(|c| c == ' ' || c == '\t')
        {
            e = ls;
        }
    }
    Some((s, e))
}

#[cfg(test)]
#[path = "vim_tests.rs"]
mod review_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Document;

    fn doc_with(lines: &[&str]) -> Core {
        let doc = Document {
            title: RichText::plain("标题"),
            blocks: lines.iter().map(|s| Block::text(s)).collect(),
            ..Default::default()
        };
        let mut c = Core::new(doc);
        let first = c.doc.blocks[0].id;
        c.sel = Selection::caret(Pos::new(first, 0));
        c
    }

    fn type_seq(vim: &mut VimState, core: &mut Core, seq: &str) {
        for ch in seq.chars() {
            vim.handle_key(core, VimKey::char(ch));
        }
    }

    #[test]
    fn normal_motions_and_utf8_boundaries() {
        let mut core = doc_with(&["hello 世界 👍🏽 end"]);
        let mut vim = VimState::default();
        let id = core.doc.blocks[0].id;

        type_seq(&mut vim, &mut core, "w");
        assert_eq!(core.sel.head, Pos::new(id, 6)); // "世"
        type_seq(&mut vim, &mut core, "l");
        assert_eq!(core.sel.head, Pos::new(id, 9)); // "界"
        type_seq(&mut vim, &mut core, "$");
        assert_eq!(core.sel.head, Pos::new(id, "hello 世界 👍🏽 en".len()));
        type_seq(&mut vim, &mut core, "0");
        assert_eq!(core.sel.head, Pos::new(id, 0));
        type_seq(&mut vim, &mut core, "f👍");
        assert_eq!(core.sel.head, Pos::new(id, "hello 世界 ".len()));
    }

    #[test]
    fn insert_esc_and_dot_repeat() {
        let mut core = doc_with(&["one two three"]);
        let mut vim = VimState::default();

        type_seq(&mut vim, &mut core, "ciw");
        assert_eq!(vim.mode, VimMode::Insert);
        core.insert_text("UNO");
        vim.note_inserted_text("UNO");
        vim.handle_key(&mut core, VimKey::named("escape"));
        assert_eq!(vim.mode, VimMode::Normal);
        assert_eq!(core.text_of(core.doc.blocks[0].id).unwrap().text, "UNO two three");

        type_seq(&mut vim, &mut core, "w.");
        assert_eq!(core.text_of(core.doc.blocks[0].id).unwrap().text, "UNO UNO three");
    }

    #[test]
    fn dd_yy_p_and_undo_redo() {
        let mut core = doc_with(&["first", "second"]);
        let mut vim = VimState::default();

        type_seq(&mut vim, &mut core, "dd");
        assert_eq!(core.doc.blocks.len(), 1);
        assert_eq!(core.doc.blocks[0].text.text, "second");

        type_seq(&mut vim, &mut core, "p");
        assert_eq!(core.doc.blocks.len(), 2);
        assert_eq!(core.doc.blocks[1].text.text, "first");

        type_seq(&mut vim, &mut core, "u");
        assert_eq!(core.doc.blocks.len(), 1);
        vim.handle_key(&mut core, VimKey::ctrl_char('r'));
        assert_eq!(core.doc.blocks.len(), 2);
    }

    #[test]
    fn code_block_logical_line_dd_and_o() {
        let mut core = Core::new(Document {
            title: RichText::plain("T"),
            blocks: vec![Block::new(BlockKind::Code { lang: "rust".into(), caption: None, wrap: false, show_code: false, raw: false }, RichText::plain("  let a = 1;\n  let b = 2;"))],
            ..Default::default()
        });
        let id = core.doc.blocks[0].id;
        core.sel = Selection::caret(Pos::new(id, 0));
        let mut vim = VimState::default();

        type_seq(&mut vim, &mut core, "dd");
        assert_eq!(core.text_of(id).unwrap().text, "  let b = 2;");

        type_seq(&mut vim, &mut core, "o");
        assert_eq!(vim.mode, VimMode::Insert);
        assert_eq!(core.text_of(id).unwrap().text, "  let b = 2;\n  ");
    }

    #[test]
    fn text_objects_and_visual_mode() {
        let mut core = doc_with(&[r#"say("hello world")"#]);
        let mut vim = VimState::default();
        let id = core.doc.blocks[0].id;
        core.sel = Selection::caret(Pos::new(id, 6));

        type_seq(&mut vim, &mut core, "di\"");
        assert_eq!(core.text_of(id).unwrap().text, r#"say("")"#);

        type_seq(&mut vim, &mut core, "u");
        core.sel = Selection::caret(Pos::new(id, 4));
        type_seq(&mut vim, &mut core, "v");
        // Immediately highlights the character under the cursor on `v`.
        let us = core.units();
        assert_eq!(vim.visual_range_in(&core, id, &us), Some(4..5));
        // Backward Visual selection keeps `anchor` inclusive too.
        type_seq(&mut vim, &mut core, "h");
        assert_eq!(vim.visual_range_in(&core, id, &us), Some(3..5));
        type_seq(&mut vim, &mut core, "llllly");
        assert_eq!(vim.mode, VimMode::Normal);
        assert_eq!(vim.register.text, "\"hell");
    }

    #[test]
    fn visual_line_keeps_head_column_and_covers_full_lines() {
        let mut core = doc_with(&["alpha beta", "gamma delta", "omega"]);
        let mut vim = VimState::default();
        let b0 = core.doc.blocks[0].id;
        let b1 = core.doc.blocks[1].id;
        let b2 = core.doc.blocks[2].id;
        core.sel = Selection::caret(Pos::new(b0, 3));

        type_seq(&mut vim, &mut core, "V");
        assert_eq!(vim.mode, VimMode::VisualLine);
        assert_eq!(core.sel.head, Pos::new(b0, 3));
        let us = core.units();
        assert_eq!(vim.visual_range_in(&core, b0, &us), Some(0.."alpha beta".len()));
        assert_eq!(vim.visual_range_in(&core, b1, &us), None);

        // Extend down onto b1 at col 2; both full blocks are covered without clobbering `head`.
        core.sel.head = Pos::new(b1, 2);
        assert_eq!(vim.visual_range_in(&core, b0, &us), Some(0.."alpha beta".len()));
        assert_eq!(vim.visual_range_in(&core, b1, &us), Some(0.."gamma delta".len()));
        assert_eq!(vim.visual_range_in(&core, b2, &us), None);

        // `o` swaps endpoints, `v` converts cleanly back to charwise preserving true offsets.
        type_seq(&mut vim, &mut core, "ov");
        assert_eq!(vim.mode, VimMode::VisualChar);
        assert_eq!(core.sel.anchor, Pos::new(b1, 2));
        assert_eq!(core.sel.head, Pos::new(b0, 3));
        assert_eq!(vim.visual_range_in(&core, b0, &us), Some(3.."alpha beta".len()));
        assert_eq!(vim.visual_range_in(&core, b1, &us), Some(0..3));
    }

    #[test]
    fn flash_targets_avoid_continuation_collisions_and_jump() {
        let mut core = doc_with(&["apple apply apricot alpha"]);
        let id = core.doc.blocks[0].id;
        let rt = core.text_of(id).unwrap().clone();
        let mut vim = VimState::default();
        vim.flash = FlashState { active: true, query: "ap".into(), ..Default::default() };
        vim.update_flash(&[(id, &rt, 0..rt.len())], Pos::new(id, 0));

        assert_eq!(vim.flash.targets.len(), 3);
        // Next chars are 'p' and 'r'; labels must never use 'p' or 'r'.
        for t in &vim.flash.targets {
            assert!(!t.label.contains('p'));
            assert!(!t.label.contains('r'));
        }
        let third_label = vim.flash.targets[2].label.chars().next().unwrap();
        let res = vim.handle_flash_key(&mut core, &VimKey::char(third_label));
        assert_eq!(res, FlashKeyResult::Jumped { changed: true });
        assert_eq!(core.sel.head, Pos::new(id, 12)); // "apricot"
    }

    #[test]
    fn view_commands_and_dot_isolation() {
        let mut core = doc_with(&["abcdef"]);
        let mut vim = VimState::default();

        // Perform a repeatable edit (`x`) first.
        let out = vim.handle_key(&mut core, VimKey::char('x'));
        assert!(out.changed);
        assert_eq!(core.text_of(core.doc.blocks[0].id).unwrap().text, "bcdef");

        // Ctrl+o / Ctrl+i.
        assert_eq!(vim.handle_key(&mut core, VimKey::ctrl_char('o')).view_cmd, Some(VimViewCmd::JumpHistory { forward: false }));
        assert_eq!(vim.handle_key(&mut core, VimKey::ctrl_char('i')).view_cmd, Some(VimViewCmd::JumpHistory { forward: true }));

        // Space b / Space Space / Space o / Space e / Space ?.
        vim.handle_key(&mut core, VimKey::char(' '));
        assert_eq!(vim.mode_badge_text(), "NORMAL · ␣");
        assert_eq!(vim.handle_key(&mut core, VimKey::char('b')).view_cmd, Some(VimViewCmd::OpenBufferSwitcher));
        vim.handle_key(&mut core, VimKey::char(' '));
        assert_eq!(vim.handle_key(&mut core, VimKey::char(' ')).view_cmd, Some(VimViewCmd::OpenBufferSwitcher));
        vim.handle_key(&mut core, VimKey::char(' '));
        assert_eq!(vim.handle_key(&mut core, VimKey::char('o')).view_cmd, Some(VimViewCmd::ToggleCatalogue));
        vim.handle_key(&mut core, VimKey::char(' '));
        assert_eq!(vim.handle_key(&mut core, VimKey::char('e')).view_cmd, Some(VimViewCmd::ToggleSidebar));
        vim.handle_key(&mut core, VimKey::char(' '));
        assert_eq!(vim.handle_key(&mut core, VimKey::char('?')).view_cmd, Some(VimViewCmd::ToggleShortcuts));

        // `.` must still repeat `x`, unaffected by navigation commands.
        let out = vim.handle_key(&mut core, VimKey::char('.'));
        assert!(out.changed);
        assert_eq!(core.text_of(core.doc.blocks[0].id).unwrap().text, "cdef");
    }

    #[test]
    fn heading_motions_work_across_normal_visual_and_operator() {
        let mut core = Core::new(Document {
            title: RichText::plain("Doc"),
            blocks: vec![
                Block::new(BlockKind::Heading { level: 1, seq_auto: false }, RichText::plain("H1")),
                Block::text("body one"),
                Block::new(BlockKind::Heading { level: 2, seq_auto: false }, RichText::plain("H2")),
                Block::text("body two"),
            ],
            ..Default::default()
        });
        let h1 = core.doc.blocks[0].id;
        let p1 = core.doc.blocks[1].id;
        let h2 = core.doc.blocks[2].id;
        core.sel = Selection::caret(Pos::new(h1, 0));
        let mut vim = VimState::default();

        type_seq(&mut vim, &mut core, "]h");
        assert_eq!(core.sel.head, Pos::new(h2, 0));
        type_seq(&mut vim, &mut core, "[h");
        assert_eq!(core.sel.head, Pos::new(h1, 0));
        type_seq(&mut vim, &mut core, "]]");
        assert_eq!(core.sel.head, Pos::new(h2, 0));
        type_seq(&mut vim, &mut core, "[[");
        assert_eq!(core.sel.head, Pos::new(h1, 0));
        type_seq(&mut vim, &mut core, "[[");
        assert_eq!(core.sel.head, Pos::new(TITLE, 0));

        core.sel = Selection::caret(Pos::new(p1, 0));
        type_seq(&mut vim, &mut core, "V]h");
        assert_eq!(vim.mode, VimMode::VisualLine);
        assert_eq!(core.sel.head, Pos::new(h2, 0));
        vim.handle_key(&mut core, VimKey::named("escape"));
        assert_eq!(vim.mode, VimMode::Normal);

        core.sel = Selection::caret(Pos::new(p1, 0));
        type_seq(&mut vim, &mut core, "d]h");
        assert_eq!(core.doc.blocks.len(), 3);
        assert_eq!(core.doc.blocks[1].id, h2);
    }
    #[test]
    fn cw_changes_to_word_end_like_ce() {
        let mut core = doc_with(&["beta gamma"]);
        let mut vim = VimState::default();
        type_seq(&mut vim, &mut core, "cw");
        core.insert_text("BETA");
        vim.note_inserted_text("BETA");
        vim.handle_key(&mut core, VimKey::named("escape"));
        assert_eq!(core.doc.blocks[0].text.text, "BETA gamma");
        // On a blank, `cw` still deletes up to the next word as `dw` does.
        let mut core = doc_with(&["a  b"]);
        let mut vim = VimState::default();
        type_seq(&mut vim, &mut core, "lcw");
        vim.handle_key(&mut core, VimKey::named("escape"));
        assert_eq!(core.doc.blocks[0].text.text, "ab");
    }

    #[test]
    fn visual_line_delete_across_blocks_removes_them() {
        let mut core = Core::new(Document {
            title: RichText::plain("T"),
            blocks: vec![
                Block::new(BlockKind::Heading { level: 1, seq_auto: false }, RichText::plain("Head")),
                Block::text("para"),
                Block::text("keep"),
            ],
            ..Default::default()
        });
        let first = core.doc.blocks[0].id;
        core.sel = Selection::caret(Pos::new(first, 0));
        let mut vim = VimState::default();
        // `j` is a view command (it moves by laid-out rows): do its move here.
        type_seq(&mut vim, &mut core, "V");
        core.sel.head = Pos::new(core.doc.blocks[1].id, 0);
        type_seq(&mut vim, &mut core, "d");
        assert_eq!(core.doc.blocks.len(), 1);
        assert_eq!(core.doc.blocks[0].text.text, "keep");
        assert!(matches!(core.doc.blocks[0].kind, BlockKind::Text));
        assert_eq!(core.sel.head, Pos::new(core.doc.blocks[0].id, 0));
        type_seq(&mut vim, &mut core, "u");
        assert_eq!(core.doc.blocks.len(), 3);
    }

    #[test]
    fn tilde_toggles_case_and_repeats() {
        let mut core = doc_with(&["abC 中d"]);
        let mut vim = VimState::default();
        type_seq(&mut vim, &mut core, "~");
        assert_eq!(core.doc.blocks[0].text.text, "AbC 中d");
        type_seq(&mut vim, &mut core, "2~");
        assert_eq!(core.doc.blocks[0].text.text, "ABc 中d");
        type_seq(&mut vim, &mut core, "$.");
        assert_eq!(core.doc.blocks[0].text.text, "ABc 中D");
        type_seq(&mut vim, &mut core, "u");
        assert_eq!(core.doc.blocks[0].text.text, "ABc 中d");
    }

    /// Found by the fuzzer: from inside a table cell, `vGd` merged the paragraph after the table
    /// into the cell and emptied the cell beside it, and `dgg` deleted the whole table. A Visual
    /// selection and an operator's motion stop at the cell's edge (as a mouse selection does), and
    /// one in the text outside stops before the table.
    #[test]
    fn operators_and_visual_stay_in_their_table_cell() {
        let flat = |c: &Core| crate::docxml::serialize(&c.doc).lines().map(str::trim).filter(|l| l.starts_with("<p") || l.starts_with("<tr")).collect::<Vec<_>>().join(" ");
        for (keys, from, want) in [
            ("vGd", "cell one", "<p>before</p> <tr><td><p>ce</p></td><td><p>c2</p></td></tr> <p>after</p>"),
            ("vggd", "cell one", "<p>before</p> <tr><td><p>l one</p></td><td><p>c2</p></td></tr> <p>after</p>"),
            ("dG", "cell one", "<p>before</p> <tr><td><p></p></td><td><p>c2</p></td></tr> <p>after</p>"),
            ("dgg", "cell one", "<p>before</p> <tr><td><p></p></td><td><p>c2</p></td></tr> <p>after</p>"),
            ("d}", "cell one", "<p>before</p> <tr><td><p>ce</p></td><td><p>c2</p></td></tr> <p>after</p>"),
            ("vwwwd", "before", "<p>be</p> <tr><td><p>cell one</p></td><td><p>c2</p></td></tr> <p>after</p>"),
            ("vbbbd", "after", "<p>before</p> <tr><td><p>cell one</p></td><td><p>c2</p></td></tr> <p>er</p>"),
            ("2dd", "cell one", "<p>before</p> <tr><td><p></p></td><td><p>c2</p></td></tr> <p>after</p>"),
        ] {
            let mut core = Core::new(crate::docxml::parse("<title>T</title><p>before</p><table><tr><td><p>cell one</p></td><td><p>c2</p></td></tr></table><p>after</p>").unwrap());
            let mut at = None;
            core.doc.for_each_block(|b| if b.text.text == from { at = Some(b.id) });
            core.sel = Selection::caret(Pos::new(at.unwrap(), 2));
            let mut vim = VimState::default();
            vim.enter_normal(&mut core);
            type_seq(&mut vim, &mut core, keys);
            assert_eq!(flat(&core), want, "{keys} from {from:?}");
        }
    }

    /// Found by the fuzzer: `2dd` (or `Vjd`) after a picture left block mode on it, where the
    /// next keys were no longer Vim's (`j` moved the block selection, Backspace deleted the picture).
    #[test]
    fn deleting_lines_after_a_picture_stays_in_normal_mode() {
        let mut core = Core::new(crate::docxml::parse("<title>T</title><img src=\"a.png\"/><p>a</p><p>b</p>").unwrap());
        let (img, a) = (core.doc.blocks[0].id, core.doc.blocks[1].id);
        core.sel = Selection::caret(Pos::new(a, 0));
        let mut vim = VimState::default();
        vim.enter_normal(&mut core);
        type_seq(&mut vim, &mut core, "2dd");
        assert_eq!(core.doc.blocks.len(), 1);
        assert!(core.block_sel.is_none(), "{:?}", core.block_sel);
        assert_eq!((vim.mode, core.sel), (VimMode::Normal, Selection::caret(Pos::new(img, 0))));
        type_seq(&mut vim, &mut core, "u");
        assert_eq!(core.doc.blocks.len(), 3);
    }
}
