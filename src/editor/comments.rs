//! 评论 on the page, as 飞书's (docs/design/comments-feishu.md): commented text underlined, filled
//! when its thread is picked or pointed at; the 评论 pane at the right, the page making room for it,
//! its cards level with their anchors, pushed apart so none overlap, the picked one exactly level;
//! folded (>>), a mark with the count in the margin of each commented line. 全文评论 sit at the
//! page's end; solved threads in 历史评论. A narrow pane (a phone, a split iPad) shows the picked
//! thread, or the list, in a sheet at the bottom instead.
//!
//! Threads change through `Core` (`add_comment`, `reply_comment`, …), which
//! keeps them out of the undo history; each change is saved as an edit is.
//! 阅读模式 lets them through: a comment is not an edit of the text.

use super::core::{Pos, Selection};
use super::view::Editor;
use crate::design::{color, Avatar, Button, ButtonSize, MenuItem, Popover};
use crate::editor_ui::ToastKind;
use crate::input::{TextField, TextFieldEvent};
use crate::model::*;
use crate::settings::tr;
use fdl_core::comments::{self, Reply, Span, Thread};
use crate::editor_ui::TipExt;
use gpui::{prelude::FluentBuilder, *};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The pane: its cards' width, the room round them, and what it takes from the page (飞书: 270 in 295).
pub const CARD_W: f32 = 270.;
const PAD: f32 = 12.;
pub const COLUMN: f32 = CARD_W + 2. * PAD + 1.;
/// The pane's head, 评论（N） and >>.
const HEAD: f32 = 40.;
/// How far past the column's sides its cards' shadows may fall.
const SHADE: f32 = 32.;
/// Between two cards pushed apart.
const CARD_GAP: f32 = 20.;
/// A card not measured yet.
const CARD_H: f32 = 96.;
/// A pane narrower than this (a split pane, a narrow window) has no column: its marks in the margin,
/// a thread picked opening in the sheet at the bottom; a phone always uses the sheet.
pub const COLUMN_MIN_PANE: f32 = 600.;
/// A line's box to type in, and the room each card keeps for its 回复 line.
const REPLY_H: f32 = 32.;
/// A card's head: its quote, and the tools (icon-xs, 24) beside it.
const TOOL_H: f32 = 24.;
/// The @ panel's tallest, scrolling past it.
const AT_MAX_H: f32 = 320.;

pub struct CommentUi {
    /// The pane folded (>>): marks in the margin instead (it opens on its own for a new comment).
    pub hidden: bool,
    /// The selected thread: its card level with its anchor, its text deeper.
    pub active: Option<String>,
    /// The card under the pointer: its text filled, its tools shown.
    pub hover: Option<String>,
    /// A new comment being written, on what was selected when 评论 was pressed. Written in, it stays
    /// when the person clicks away (飞书), until sent or 取消; left empty, it goes.
    pub draft: Option<Draft>,
    /// 全文评论 at the page's end shown though there are none yet (the top bar's 评论 on a page
    /// without comments), and its box.
    pub page_open: bool,
    pub page_field: Entity<TextField>,
    /// The page box's shape (empty, how many lines), for its row's key.
    page_box: u64,
    /// 历史评论 open (the page's 更多).
    pub history: bool,
    /// A reply's 回应 picker open: (thread, reply).
    pub reacting: Option<(String, String)>,
    pub new_field: Entity<TextField>,
    pub reply_field: Entity<TextField>,
    /// A reply being edited (thread, reply), in `edit_field`.
    pub editing: Option<(String, String)>,
    pub edit_field: Entity<TextField>,
    /// A card's 更多 menu: (thread, reply) — no reply for the thread's own.
    pub menu: Option<(String, Option<String>)>,
    /// Where the thread's menu was right-clicked open (window coordinates); none when its ⋯ opened it.
    menu_at: Option<Point<Pixels>>,
    /// The thread under a right-click in the text, for the page menu's 删除评论.
    pub ctx_thread: Option<String>,
    /// The last thread deleted (or the thread a reply was deleted from) as it was, and the
    /// document's generation right after: 撤销 and ⌘Z put it back while nothing else changed.
    removed: Option<(fdl_core::editor::core::RemovedComment, u64)>,
    /// Cards' heights last frame.
    heights: Rc<RefCell<HashMap<String, f32>>>,
    /// The selection the active thread was last picked from.
    sel_seen: Option<Selection>,
    /// Where each thread is anchored, for `generation`.
    spans: Rc<Vec<Span>>,
    pub live: Rc<HashSet<String>>,
    generation: Option<u64>,
    /// A narrow pane's sheet lists every thread (the top bar's button).
    pub sheet: bool,
    /// @ typed in a box: the documents to link, under it.
    pub at: Option<At>,
    /// Documents picked with @ (title, id): `@title` in a box becomes a link to it when sent.
    picked: Vec<(String, String)>,
    /// The focused box's bounds, for the @ panel to hang from.
    at_box: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where a reply's tools were last drawn, for 回应 and 更多 to hang off.
    tools_box: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The cards' anchors last frame (`comment_layer`).
    anchors_seen: RefCell<Vec<i32>>,
    /// A card picked by a click on it: where it stood below its anchor then. It stays there (it
    /// only opens its reply box); picked another way (its words, ↓ ↑, a link) it goes to its anchor.
    pin_off: Option<(String, f32)>,
    /// Each card's distance below its anchor as last drawn.
    shown_off: Rc<HashMap<String, f32>>,
    /// Each card's distance below its anchor, sliding: (from, to, since). A card moved by the layout
    /// (another picked, one grown) eases there over `SLIDE` (飞书's transform 0.3s); kept relative
    /// to the anchor, the page scrolling moves it at once.
    slide: RefCell<HashMap<String, (f32, f32, web_time::Instant)>>,
}

/// How long a card takes to slide to its new place (飞书: `transform 0.3s cubic-bezier(0, 0, 0.52, 1)`).
const SLIDE: f32 = 0.3;

/// Where along a slide `t` (0–1) of `SLIDE` a card is: ease-out, near 飞书's curve.
fn ease(t: f32) -> f32 { 1. - (1. - t.clamp(0., 1.)).powi(3) }

/// The boxes a comment is typed in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Which { New, Reply, Edit, Page }

/// The @ panel: which box, where its @ is (`trigger`, the query from `start`), the row picked.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct At { pub field: Which, trigger: usize, start: usize, selected: usize }

/// 回应's choices (飞书's 默认表情, the first row).
pub const REACTIONS: &[&str] = &["👍", "👌", "😊", "🎉", "❤️", "👏", "🙏", "😂", "🤔", "✅"];

#[derive(Clone)]
pub struct Draft {
    pub sel: Selection,
    pub block_sel: Option<super::core::BlockSel>,
    /// 全文评论: on the page itself.
    pub page: bool,
    /// Its box has had the focus (an empty draft goes when it loses it).
    pub focused: bool,
}

impl CommentUi {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> (Self, Vec<Subscription>) {
        let field = |hint: &'static str, cx: &mut Context<Editor>| cx.new(|cx| {
            let mut f = TextField::new(crate::settings::text(hint), cx);
            f.wrap = true;
            f.shift_newline = true;
            f.size = 14.;
            f.line_height = 22.;
            f.max_len = Some(20000);
            f
        });
        let (new_field, reply_field, edit_field, page_field) = (field("输入评论", cx), field("回复", cx), field("编辑回复", cx), field("输入评论", cx));
        let subs = vec![
            cx.subscribe_in(&new_field, window, |e: &mut Editor, _, ev: &TextFieldEvent, window, cx| if !e.at_event(Which::New, ev, window, cx) { match ev {
                TextFieldEvent::Submit => e.send_comment(window, cx),
                // Esc leaves the card as it is, as a click away does (empty, it goes)
                TextFieldEvent::Cancel => e.focus_page(window, cx),
                _ => cx.notify(),
            } }),
            cx.subscribe_in(&page_field, window, |e: &mut Editor, f, ev: &TextFieldEvent, window, cx| if !e.at_event(Which::Page, ev, window, cx) { match ev {
                TextFieldEvent::Submit => e.send_page_comment(window, cx),
                TextFieldEvent::Cancel => e.focus_page(window, cx),
                _ => {
                    // the row at the page's end re-measures as the box grows, and when 发送 shows
                    let t = &f.read(cx).text;
                    e.cm.page_box = (t.trim().is_empty() as u64) ^ ((t.matches('\n').count() + t.chars().count() / 30) as u64) << 1;
                    cx.notify()
                }
            } }),
            cx.subscribe_in(&reply_field, window, |e: &mut Editor, _, ev: &TextFieldEvent, window, cx| if !e.at_event(Which::Reply, ev, window, cx) { match ev {
                TextFieldEvent::Submit => e.send_reply(window, cx),
                TextFieldEvent::Cancel => { e.cm.active = None; e.focus_page(window, cx) }
                _ => cx.notify(),
            } }),
            cx.subscribe_in(&edit_field, window, |e: &mut Editor, _, ev: &TextFieldEvent, window, cx| if !e.at_event(Which::Edit, ev, window, cx) { match ev {
                TextFieldEvent::Submit => e.send_edit(window, cx),
                // 飞书: Esc doesn't leave an edit; 取消 does
                TextFieldEvent::Cancel => cx.notify(),
                _ => cx.notify(),
            } }),
        ];
        (CommentUi {
            hidden: false, active: None, hover: None, draft: None, page_open: false, page_field, page_box: 1, history: false, reacting: None, new_field, reply_field, editing: None, edit_field, menu: None, menu_at: None, ctx_thread: None, removed: None,
            heights: Rc::default(), sel_seen: None, spans: Rc::default(), live: Rc::default(), generation: None, sheet: false,
            at: None, picked: vec![], at_box: Rc::default(), tools_box: Rc::default(), anchors_seen: RefCell::default(), pin_off: None, shown_off: Rc::default(), slide: RefCell::default(),
        }, subs)
    }
}

/// A document's title now (renamed since it was linked), from the library's list.
fn doc_title(id: &str) -> Option<String> {
    super::text::DOC_TITLES.with(|t| t.borrow().get(id).map(|(t, _)| crate::settings::display_title(t)))
}

/// When a reply was written, as 搜索's results say it: 刚刚, N 分钟前, 今天 14:05, 12月6日 14:05, 2025年12月6日.
pub fn when(ms: u64) -> String { crate::ui::format_visit(ms / 1000) }

/// Who writes from this computer: 设置 › 通用 › 评论署名, else the account's name.
pub fn author() -> String {
    let n = crate::settings::prefs().comment_author.trim().to_string();
    if n.is_empty() { comments::system_author() } else { n }
}

impl Editor {
    /// Anchors and open threads, once per document change.
    pub(super) fn sync_comments(&mut self) {
        if self.cm.generation != Some(self.core.generation) { self.sync_anchors() }
        // The selection moved: the thread under the caret is the selected one (飞书: a click in the highlight picks its card).
        let sel = self.core.sel;
        if self.cm.sel_seen != Some(sel) {
            self.cm.sel_seen = Some(sel);
            if sel.is_collapsed() && !self.core.in_block_mode() {
                self.cm.active = self.comment_at(sel.head);
                // picked from its words: the card goes to them
                self.cm.pin_off = None;
            }
        }
    }

    fn sync_anchors(&mut self) {
        self.cm.generation = Some(self.core.generation);
        self.cm.spans = Rc::new(comments::spans(&self.core.doc));
        self.cm.live = Rc::new(self.core.doc.comments.iter().filter(|t| t.solved.is_none()).map(|t| t.id.clone()).collect());
        if self.cm.active.as_ref().is_some_and(|a| !self.core.doc.comments.iter().any(|t| &t.id == a)) { self.cm.active = None; }
        if self.cm.menu.as_ref().is_some_and(|(a, _)| !self.core.doc.comments.iter().any(|t| &t.id == a)) { self.cm.menu = None; }
        if self.cm.hover.as_ref().is_some_and(|a| !self.cm.live.contains(a)) { self.cm.hover = None; }
    }

    /// The open thread on the character at `p` (or just before it), the innermost (shortest) first.
    pub(super) fn comment_at(&self, p: Pos) -> Option<String> {
        let t = self.core.text_of(p.block)?;
        let mut best: Option<(usize, String)> = None;
        for (r, m) in t.spans() {
            if m.comments.is_empty() || p.offset < r.start || p.offset > r.end { continue }
            for id in &m.comments {
                if !self.cm.live.contains(id) { continue }
                let len = self.cm.spans.iter().filter(|s| &s.id == id).filter_map(|s| s.range.as_ref().map(|r| r.len())).sum::<usize>();
                if best.as_ref().is_none_or(|(l, _)| len < *l) { best = Some((len, id.clone())) }
            }
        }
        best.map(|(_, id)| id)
    }

    /// This block's commented runs as (range, filled), for `RichTextElement::comments`: underlined,
    /// filled while their thread is picked or pointed at. A block commented as a whole has its
    /// text so (飞书), but for code, which keeps its bar.
    pub(super) fn comment_runs(&self, id: BlockId, text: &RichText) -> Vec<(std::ops::Range<usize>, bool)> {
        if self.core.doc.comments.is_empty() && self.cm.draft.is_none() { return vec![] }
        let lit = |ids: &[String]| ids.iter().any(|c| self.cm.active.as_ref() == Some(c) || self.cm.hover.as_ref() == Some(c));
        let mut out: Vec<(std::ops::Range<usize>, bool)> = vec![];
        if let Some(b) = self.core.block(id) && !matches!(b.kind, BlockKind::Code { .. }) && b.comments.iter().any(|c| self.cm.live.contains(c)) && !text.is_empty() {
            return vec![(0..text.len(), lit(&b.comments) || self.draft_on_block(id))];
        }
        let draft = self.cm.draft.as_ref().filter(|d| !d.page && d.block_sel.is_none()).and_then(|d| self.core_range_of(d.sel, id));
        for (r, m) in text.spans() {
            if m.comments.is_empty() || !m.comments.iter().any(|c| self.cm.live.contains(c)) { continue }
            let on = lit(&m.comments);
            match out.last_mut() { Some((p, a)) if p.end == r.start && *a == on => p.end = r.end, _ => out.push((r, on)) }
        }
        if let Some(r) = draft { out.push((r, self.cm.active.is_none())) }
        if self.draft_on_block(id) && !text.is_empty() { out.push((0..text.len(), self.cm.active.is_none())) }
        out
    }

    /// A new comment is being written on this block as a whole.
    fn draft_on_block(&self, id: BlockId) -> bool {
        self.cm.draft.as_ref().and_then(|d| d.block_sel).is_some_and(|b| {
            let units = self.core.units();
            let at = |x| units.iter().position(|u| u.id == x);
            let (a, h, i) = (at(b.anchor), at(b.head), at(id));
            i.is_some() && i >= a.min(h) && i <= a.max(h)
        })
    }

    /// The part of `sel` in block `id`.
    fn core_range_of(&self, sel: Selection, id: BlockId) -> Option<std::ops::Range<usize>> {
        let (s, e) = if pos_le(&self.core, sel.anchor, sel.head) { (sel.anchor, sel.head) } else { (sel.head, sel.anchor) };
        let units = self.core.units();
        let i = units.iter().position(|u| u.id == id)?;
        let si = units.iter().position(|u| u.id == s.block)?;
        let ei = units.iter().position(|u| u.id == e.block)?;
        if i < si || i > ei { return None }
        // a draft's selection outlives edits to its words (deleted under it): held inside the text
        let t = &self.core.text_of(id)?.text;
        let fit = |o: usize| t.floor_char_boundary(o.min(t.len()));
        let a = if i == si { fit(s.offset) } else { 0 };
        let b = if i == ei { fit(e.offset) } else { t.len() };
        (a < b).then_some(a..b)
    }

    /// A block anchored as a whole to an open (or the selected) thread: the bar beside it.
    pub(super) fn block_commented(&self, id: BlockId) -> Option<bool> {
        let b = self.core.block(id)?;
        if b.comments.is_empty() { return None }
        let active = self.cm.active.as_ref().is_some_and(|a| b.comments.contains(a));
        (active || b.comments.iter().any(|c| self.cm.live.contains(c))).then_some(active)
    }

    /// The pane has room beside the page (not a phone, not a narrow split).
    fn wide(&self) -> bool { let w = self.pane_size().width.as_f32(); !crate::theme::compact(w) && w >= COLUMN_MIN_PANE }

    /// The threads the pane shows: open, on text or blocks still in the page, in the page's order.
    fn pane_threads(&self) -> Vec<&Thread> {
        let mut seen = HashSet::new();
        let order: Vec<&str> = self.cm.spans.iter().filter(|s| seen.insert(s.id.as_str())).map(|s| s.id.as_str()).collect();
        let mut out: Vec<&Thread> = self.core.doc.comments.iter().filter(|t| t.solved.is_none() && !t.whole && order.contains(&t.id.as_str())).collect();
        out.sort_by_key(|t| order.iter().position(|o| *o == t.id));
        out
    }

    /// The pane shows: the page has room for it and there is something to show.
    pub fn comment_column(&self) -> bool {
        !self.cm.hidden && self.wide() && (self.cm.draft.as_ref().is_some_and(|d| !d.page) || !self.pane_threads().is_empty())
    }

    /// 评论（N）: the pane's threads, and a new one being written (飞书 counts it).
    pub fn open_comments(&self) -> usize { self.pane_threads().len() + usize::from(self.cm.draft.as_ref().is_some_and(|d| !d.page)) }

    /// The top bar's 评论: the pane (or a narrow pane's sheet) unfolded or folded; on a page
    /// without comments, 全文评论 at its end.
    pub fn toggle_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane_threads().is_empty() && self.cm.draft.is_none() { return self.start_page_comment(window, cx) }
        if !self.wide() {
            self.cm.sheet = !self.cm.sheet;
            if !self.cm.sheet { self.cm.active = None; }
        } else {
            self.cm.hidden = !self.cm.hidden;
            if self.cm.hidden { self.cm.active = None; }
        }
        cx.notify();
    }

    /// Whether the pane is showing (the top bar's button, pressed).
    pub fn comments_shown(&self) -> bool { if self.wide() { self.comment_column() } else { self.cm.sheet } }

    /// 评论 (⌘⌥M, the toolbar, the menus): a card for a new comment on what is selected.
    pub fn start_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview { self.read_only_toast(cx); return }
        let block_sel = self.core.block_sel;
        if self.core.comment_targets().is_empty() {
            self.toast_with(crate::design::Toast::new(ToastKind::Info, tr("先选中文字或块", "Select some text or a block first")), cx);
            return;
        }
        self.menu = None;
        self.cm.draft = Some(Draft { sel: self.core.sel, block_sel, page: false, focused: false });
        self.open_draft(window, cx);
    }

    /// 全文评论: the box at the page's end, scrolled to and typed in.
    pub fn start_page_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview { self.read_only_toast(cx); return }
        self.cm.page_open = true;
        let n = self.list.item_count();
        if n > 0 { self.list.scroll_to_reveal_item(n - 1); }
        let f = self.cm.page_field.clone();
        window.focus(&f.focus_handle(cx), cx);
        cx.notify();
    }

    fn send_page_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview { self.read_only_toast(cx); return }
        let text = self.cm.page_field.read(cx).text.trim().to_string();
        if text.is_empty() { return }
        self.core.add_page_comment(&author(), self.rich(&text));
        self.cm.page_field.update(cx, |f, cx| f.set_text("", cx));
        self.comments_saved(window, cx);
    }

    fn open_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cm.hidden = false;
        self.cm.active = None;
        self.cm.editing = None;
        self.new_field_reset(cx);
        let f = self.cm.new_field.clone();
        window.focus(&f.focus_handle(cx), cx);
        cx.notify();
    }

    fn new_field_reset(&mut self, cx: &mut Context<Self>) {
        self.cm.new_field.update(cx, |f, cx| f.set_text("", cx));
    }

    fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn cancel_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cm.draft = None;
        self.new_field_reset(cx);
        self.focus_page(window, cx);
    }

    /// A thread or reply changed: saved as an edit is; 阅读模式 keeps it.
    fn comments_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.ro_doc { *d = self.core.doc.clone(); }
        self.cm.generation = None;
        self.changed_preserving_viewport(window, cx);
    }

    fn send_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.cm.new_field.read(cx).text.trim().to_string();
        if text.is_empty() { return }
        let Some(d) = self.cm.draft.take() else { return };
        let who = author();
        let id = if d.page {
            Some(self.core.add_page_comment(&who, self.rich(&text)))
        } else {
            let (sel, bs) = (self.core.sel, self.core.block_sel);
            self.core.sel = clamp(&self.core, d.sel).unwrap_or(sel);
            self.core.block_sel = d.block_sel.filter(|b| self.core.block(b.anchor).is_some() && self.core.block(b.head).is_some());
            let id = self.core.add_comment(&who, self.rich(&text));
            if id.is_none() { (self.core.sel, self.core.block_sel) = (sel, bs); }
            id
        };
        self.new_field_reset(cx);
        match id {
            Some(id) => {
                // The commented text stays put: the caret goes to its end, so typing on doesn't replace it.
                if self.core.block_sel.is_none() { let (_, e) = self.core.ordered(); self.core.sel = Selection::caret(e); }
                self.cm.active = Some(id);
                self.cm.sel_seen = Some(self.core.sel);
                self.comments_saved(window, cx);
                let f = self.cm.reply_field.clone();
                f.update(cx, |f, cx| f.set_text("", cx));
                window.focus(&self.focus, cx);
            }
            None => self.toast_with(crate::design::Toast::new(ToastKind::Info, tr("评论的内容已经不在了", "What you were commenting on is gone")), cx),
        }
    }

    fn send_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.cm.reply_field.read(cx).text.trim().to_string();
        let Some(id) = self.cm.active.clone() else { return };
        if text.is_empty() { return }
        if self.core.reply_comment(&id, &author(), self.rich(&text)).is_some() {
            self.cm.reply_field.update(cx, |f, cx| f.set_text("", cx));
            self.comments_saved(window, cx);
        }
    }

    fn send_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.cm.edit_field.read(cx).text.trim().to_string();
        let Some((t, r)) = self.cm.editing.take() else { return };
        if text.is_empty() { return }
        if self.core.edit_reply(&t, &r, self.rich(&text)) { self.comments_saved(window, cx); }
    }

    /// 解决并隐藏 / 重新打开: a solved thread leaves the pane for 历史评论, and comes back.
    pub fn solve_comment(&mut self, id: &str, solved: bool, window: &mut Window, cx: &mut Context<Self>) {
        let who = author();
        if self.core.solve_comment(id, solved.then_some(who.as_str())) {
            if solved && self.cm.active.as_deref() == Some(id) { self.cm.active = None; }
            if solved && self.cm.hover.as_deref() == Some(id) { self.cm.hover = None; }
            self.comments_saved(window, cx);
        }
    }

    /// 回应: `emoji` from this computer's name on a reply, or taken back.
    pub fn react(&mut self, thread: &str, reply: &str, emoji: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.cm.reacting = None;
        if self.core.react_comment(thread, reply, &author(), emoji) { self.comments_saved(window, cx); }
    }

    /// The thread after (or before) the picked one in the pane, picked (↓ ↑).
    fn step_comment(&mut self, id: &str, down: bool, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.pane_threads().iter().map(|t| t.id.clone()).collect();
        let Some(i) = ids.iter().position(|x| x == id) else { return };
        let j = if down { i + 1 } else { i.wrapping_sub(1) };
        if let Some(next) = ids.get(j).cloned() { self.cm.reply_field.update(cx, |f, cx| f.set_text("", cx)); self.show_comment(&next, cx); }
    }

    /// 删除: a thread (or one reply of it) gone at once, as 飞书's is, with 撤销 in a toast and on ⌘Z.
    pub fn delete_thread(&mut self, id: &str, reply: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.core.comment_snapshot(id);
        let whole = reply.is_none_or(|r| kept.as_ref().is_some_and(|k| k.thread.replies.len() == 1 || k.thread.replies.first().is_some_and(|x| x.id == r)));
        let done = match reply { Some(r) => self.core.delete_reply(id, r), None => self.core.delete_comment(id) };
        self.cm.menu = None;
        self.cm.menu_at = None;
        if !done { return }
        self.comments_saved(window, cx);
        let Some(kept) = kept else { return };
        self.cm.removed = Some((kept, self.core.generation));
        let me = cx.entity().downgrade();
        let t = crate::design::Toast::new(ToastKind::Success, if whole { tr("已删除评论", "Comment deleted") } else { tr("已删除回复", "Reply deleted") })
            .action(tr("撤销", "Undo"), move |window, cx| { let _ = me.update(cx, |e, cx| e.undo_comment_delete(window, cx)); });
        self.toast_with(t, cx);
    }

    /// 撤销 a 删除 (the toast's, or ⌘Z right after it): the thread back as it was. False when there
    /// is none to put back or the page changed since.
    pub(super) fn undo_comment_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((kept, generation)) = self.cm.removed.take() else { return false };
        if generation != self.core.generation { return false }
        let id = kept.thread.id.clone();
        self.core.restore_comment(kept);
        self.comments_saved(window, cx);
        crate::design::toast::dismiss_where(window.window_handle(), |_, title| title == tr("已删除评论", "Comment deleted") || title == tr("已删除回复", "Reply deleted"), cx);
        self.show_comment(&id, cx);
        true
    }

    /// Pick a thread (a card clicked, 所有评论): selected, its anchor scrolled to.
    pub fn show_comment(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(t) = self.core.doc.comments.iter().find(|t| t.id == id) else { return };
        // 全文评论 live at the page's end
        if t.whole {
            self.cm.page_open = true;
            let n = self.list.item_count();
            if n > 0 { self.list.scroll_to_reveal_item(n - 1); }
            cx.notify();
            return;
        }
        // the caret first: a page just opened would otherwise pick what is under it next frame
        self.sync_comments();
        self.cm.active = Some(id.to_string());
        self.cm.pin_off = None;
        self.cm.hidden = false;
        self.cm.sheet = false;
        self.cm.history = false;
        // 飞书: a card picked brings its text into view, unless it is in view.
        if let Some(s) = self.cm.spans.iter().find(|s| s.id == id) && self.block_rect(s.block).is_none() { self.reveal = Some((super::render::Reveal::Block(s.block), 0)); }
        cx.notify();
    }

    /// A thread picked from its card (a click on it, its 回复, its menu): the card stays where it
    /// stands, opening in place (飞书 slides it to its words; maintainer 2026-12-10: not under the pointer).
    fn pick_card(&mut self, id: &str, cx: &mut Context<Self>) {
        let off = self.cm.shown_off.get(id).copied();
        self.show_comment(id, cx);
        if let Some(off) = off { self.cm.pin_off = Some((id.to_string(), off)) }
    }

    /// Where a thread's card wants its top (page coordinates), from last frame's layout.
    fn anchor_y(&self, t: &Thread) -> Option<f32> {
        let s = self.cm.spans.iter().find(|s| s.id == t.id)?;
        Some(match &s.range {
            Some(r) => self.rel(self.point_of(Pos::new(s.block, r.start))?.0).y.as_f32(),
            None => self.rel(self.block_rect(s.block)?.origin).y.as_f32(),
        })
    }

    fn draft_y(&self, d: &Draft) -> Option<f32> {
        let p = if pos_le(&self.core, d.sel.anchor, d.sel.head) { d.sel.anchor } else { d.sel.head };
        match d.block_sel { Some(b) => self.block_rect(b.anchor.min(b.head)).map(|r| self.rel(r.origin).y.as_f32()), None => self.point_of(p).map(|(q, _)| self.rel(q).y.as_f32()) }
    }

    /// The pane (or, folded, the marks in the margin), or a narrow pane's sheet. Built from last
    /// frame's layout, with the overlays.
    pub(super) fn comment_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.sync_comments();
        // a new comment nothing was written in goes once its box is left (clicked away, Esc, another
        // card): no card with only a name and an empty box stays behind. The window going to the
        // back keeps its focus, and the card.
        if let Some(d) = &mut self.cm.draft && !d.page {
            // its words edited (or deleted) since: its selection held inside what is left
            if let Some(sel) = clamp(&self.core, d.sel) { d.sel = sel; }
            let f = self.cm.new_field.read(cx);
            if f.is_focused(window) { d.focused = true } else if d.focused && f.text.trim().is_empty() { self.cm.draft = None; }
        }
        let pane = self.pane_size();
        // Code commented as a whole: a bar in the margin beside it.
        let bars = self.block_bars();
        let history = self.history_popover(window, cx);
        if !self.wide() {
            let sheet = self.comment_sheet(window, cx);
            // a narrow pane beside another: folded to marks, as >> does
            let marks = if sheet.is_none() && !crate::theme::compact(pane.width.as_f32()) { self.fold_marks(cx) } else { vec![] };
            if bars.is_empty() && sheet.is_none() && marks.is_empty() && history.is_none() { return None }
            return Some(div().absolute().top_0().left_0().size_full().children(bars).children(marks).children(sheet).children(history).into_any_element());
        }
        if !self.comment_column() {
            let mut marks = if self.cm.hidden { self.fold_marks(cx) } else { vec![] };
            if !marks.is_empty() { marks.push(self.unfold_tab(cx)) }
            if bars.is_empty() && marks.is_empty() && history.is_none() { return None }
            return Some(div().absolute().top_0().left_0().size_full().children(bars).children(marks).children(history).into_any_element());
        }
        // Cards in the order of their anchors.
        const DRAFT: &str = "\u{0}draft";
        let mut cards: Vec<(String, f32)> = self.pane_threads().iter().filter_map(|t| Some((t.id.clone(), self.anchor_y(t)?))).collect();
        let typing = self.cm.new_field.read(cx).is_focused(window);
        if let Some(y) = self.cm.draft.clone().filter(|d| !d.page).and_then(|d| self.draft_y(&d)) { cards.push((DRAFT.to_string(), y)) }
        cards.sort_by(|a, b| a.1.total_cmp(&b.1));
        // anchors read from the page as last laid out: when they moved (a pane narrowed, text rewrapped), once more
        let at: Vec<i32> = cards.iter().map(|c| c.1.round() as i32).collect();
        if *self.cm.anchors_seen.borrow() != at { *self.cm.anchors_seen.borrow_mut() = at; window.request_animation_frame(); }
        // Pushed apart: the picked (or new) one level with its anchor, those above it up, below it down.
        let heights = self.cm.heights.borrow().clone();
        let h = |id: &str| heights.get(id).copied().unwrap_or(CARD_H);
        let pin = self.cm.active.as_ref().and_then(|a| cards.iter().position(|(id, _)| id == a))
            .or_else(|| if typing || self.cm.active.is_none() { cards.iter().position(|(id, _)| id == DRAFT) } else { None });
        let mut ys: Vec<f32> = cards.iter().map(|c| c.1).collect();
        // a card clicked stays where it stood
        if let Some(i) = pin && let Some((pid, off)) = &self.cm.pin_off && &cards[i].0 == pid { ys[i] += off; }
        let start = pin.unwrap_or(0);
        for i in start + 1..ys.len() { ys[i] = ys[i].max(ys[i - 1] + h(&cards[i - 1].0) + CARD_GAP); }
        for i in (0..start).rev() { ys[i] = ys[i].min(ys[i + 1] - h(&cards[i].0) - CARD_GAP); }
        let view_h = pane.height.as_f32();
        // Cards scroll under the head (飞书). The clip reaches SHADE past the column's sides: the picked
        // card's lift is never cut along the column's edge, 12 from the card (the column has the page's
        // ground, nothing to keep apart); above, the head covers what scrolls under it.
        let mut body = div().absolute().top(px(HEAD)).left(px(-SHADE)).right(px(-SHADE)).bottom_0().overflow_hidden();
        let heights_rc = self.cm.heights.clone();
        // slid there: each card's distance below its anchor eases to the new one; a card's height not
        // measured yet (just shown) puts every card straight where it goes, as the frame after will
        let now = web_time::Instant::now();
        let settled = cards.iter().all(|(id, _)| heights.contains_key(id));
        let mut moving = false;
        let ys: Vec<f32> = {
            let mut slide = self.cm.slide.borrow_mut();
            cards.iter().zip(ys).map(|((id, anchor), y)| {
                let to = y - anchor;
                let at = |&(a, b, since): &(f32, f32, web_time::Instant)| { let t = now.duration_since(since).as_secs_f32() / SLIDE; if t >= 1. { b } else { a + (b - a) * ease(t) } };
                let e = match slide.get(id) {
                    Some(e) if (e.1 - to).abs() < 0.5 => *e,
                    Some(e) if settled => (at(e), to, now),
                    _ => (to, to, now),
                };
                slide.insert(id.clone(), e);
                let off = at(&e);
                if (off - to).abs() > 0.25 { moving = true }
                anchor + off
            }).collect()
        };
        if moving { window.request_animation_frame(); }
        // what a click on a card keeps: where it stands below its anchor
        let offs: HashMap<String, f32> = cards.iter().zip(&ys).map(|((id, a), y)| (id.clone(), y - a)).collect();
        self.cm.shown_off = Rc::new(offs);
        for ((id, _), y) in cards.iter().zip(ys) {
            if y > view_h + 40. || y + h(id) < -40. { continue }
            let card = if id == DRAFT { self.draft_card(typing, cx) } else {
                let Some(t) = self.core.doc.comments.iter().find(|t| &t.id == id).cloned() else { continue };
                self.thread_card(&t, false, window, cx)
            };
            let (key, hs, me) = (id.clone(), heights_rc.clone(), cx.entity_id());
            let measure = canvas(move |b, window, cx| {
                let was = hs.borrow_mut().insert(key.clone(), b.size.height.as_f32());
                // this editor drawn again, not only the window: a pane beside the focused one is a cached view
                if was.is_none_or(|w| (w - b.size.height.as_f32()).abs() > 0.5) { cx.defer(move |cx| cx.notify(me)); window.refresh(); }
            }, |_, _, _, _| {}).absolute().size_full();
            body = body.child(div().absolute().left(px(PAD + SHADE)).top(px(y - HEAD)).w(px(CARD_W)).child(div().relative().child(card).child(measure)));
        }
        // on the page's white, no rule beside it: a line would float under the top bar or claim its buttons
        let col = div().id("cm-pane").absolute().top_0().right_0().bottom_0().w(px(COLUMN))
            .bg(pane_ground())
            // no hitbox block: a pane behind (a split) is brought forward by its own press first, seen through it
            .on_mouse_move(|_, _, cx| cx.stop_propagation()).cursor_default()
            // a click on the pane's empty part puts the picked card down, as one on the page's blank does
            .on_mouse_down(MouseButton::Left, cx.listener(|e, _, _, cx| { cx.stop_propagation(); e.cm.menu = None; e.cm.reacting = None; if e.cm.active.take().is_some() { cx.notify() } }))
            .child(body)
            .child(self.column_head(cx));
        Some(div().absolute().top_0().left_0().size_full().children(bars).child(col).children(history).into_any_element())
    }

    /// The pane's head: 评论（N）, and >> to fold it.
    fn column_head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.open_comments();
        div().absolute().top_0().left_0().right_0().h(px(HEAD)).pl(px(PAD)).pr(px(PAD - 4.)).flex().items_center()
            .bg(pane_ground())
            .child(div().flex_1().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground())
                .child(if matches!(crate::settings::lang(), crate::settings::Lang::Zh | crate::settings::Lang::ZhTw) { format!("评论（{n}）") } else { format!("{} ({n})", tr("评论", "Comments")) }))
            .child(icon_btn("cm-fold", "chevrons-right", 0.).tip(tr("收起评论", "Hide comments"), None)
                .on_click(cx.listener(|e, _, _, cx| { e.cm.hidden = true; e.cm.active = None; e.cm.hover = None; e.cm.menu = None; e.cm.reacting = None; cx.notify() })))
    }

    /// The pane folded: a mark in the right margin of each commented line, with how many threads
    /// start there; a click unfolds the pane on the first of them.
    fn fold_marks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let x = self.pane_size().width.as_f32() - 40.;
        let mut lines: Vec<(f32, Vec<String>)> = vec![];
        for t in self.pane_threads() {
            let Some(y) = self.anchor_y(t) else { continue };
            match lines.iter_mut().find(|(ly, _)| (ly - y).abs() < 4.) { Some((_, ids)) => ids.push(t.id.clone()), None => lines.push((y, vec![t.id.clone()])) }
        }
        lines.into_iter().map(|(y, ids)| {
            let first = ids[0].clone();
            div().id(SharedString::from(format!("cm-mark-{first}"))).absolute().left(px(x)).top(px(y + 1.)).h(px(18.)).min_w(px(22.)).px(px(5.))
                .flex().items_center().justify_center().gap(px(2.)).rounded(px(4.)).rounded_bl(px(1.))
                .bg(crate::editor_theme::Theme::comment_line()).text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color({ let l = crate::editor_theme::Theme::comment_line(); if l.l > 0.6 && l.h > 0.1 && l.h < 0.2 { crate::theme::rgbaf(0, 0, 0, 0.85) } else { gpui::white() } })
                .cursor_pointer().hover(|s| s.opacity(0.85))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |e, _, _, cx| e.show_comment(&first, cx)))
                .child(ids.len().to_string())
                .into_any_element()
        }).collect()
    }

    /// Folded: a tab at the page's right edge under the top bar, 展开评论 (飞书's, 23 / 31).
    fn unfold_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        div().id("cm-unfold").absolute().top(px(8.)).right_0().w(px(40.)).h(px(32.)).flex().items_center().justify_center()
            .rounded_l(px(crate::design::R - 2.)).border_1().border_r_0().border_color(color::border()).bg(color::background())
            .cursor_pointer().hover(|s| s.bg(color::accent_hover()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|e, _, window, cx| e.toggle_comments(window, cx)))
            .child(crate::design::icon("comment", 16., color::muted_foreground()))
            .tip(tr("展开评论", "Show comments"), None)
            .into_any_element()
    }

    /// A bar beside each code block commented as a whole, in the right margin (other blocks have their text marked).
    fn block_bars(&self) -> Vec<AnyElement> {
        let x = self.layout.ml + self.layout.content + 10.;
        let mut out = vec![];
        let mut seen = HashSet::new();
        for s in self.cm.spans.iter().filter(|s| s.range.is_none()) {
            if !seen.insert(s.block) { continue }
            let Some(b) = self.core.block(s.block) else { continue };
            if self.core.text_of(s.block).is_some_and(|t| !t.is_empty()) && !matches!(b.kind, BlockKind::Code { .. }) { continue }
            let Some(active) = self.block_commented(s.block) else { continue };
            let active = active || b.comments.iter().any(|c| self.cm.hover.as_ref() == Some(c));
            let Some(r) = self.block_rect(s.block) else { continue };
            let o = self.rel(r.origin);
            out.push(div().absolute().left(px(x)).top(o.y).w(px(3.)).h(r.size.height).rounded(px(1.5))
                .bg(if active { crate::editor_theme::Theme::comment_line() } else { crate::editor_theme::Theme::comment_bg_active() }).into_any_element());
        }
        out
    }

    /// A narrow pane: the selected thread (or the new one, or the list) in a sheet at the bottom.
    fn comment_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let body: AnyElement = if self.cm.draft.as_ref().is_some_and(|d| !d.page) {
            self.draft_card(true, cx)
        } else if let Some(t) = self.cm.active.as_ref().and_then(|a| self.core.doc.comments.iter().find(|t| &t.id == a)).cloned() {
            self.thread_card(&t, true, window, cx)
        } else if self.cm.sheet {
            let list: Vec<Thread> = self.pane_threads().into_iter().cloned().collect();
            let mut col = div().id("cm-sheet-list").flex().flex_col().gap(px(8.)).overflow_y_scroll().max_h(px(self.pane_size().height.as_f32() * 0.6));
            if list.is_empty() { col = col.child(div().p(px(16.)).text_color(color::muted_foreground()).child(tr("还没有评论", "No comments yet"))); }
            for t in &list { col = col.child(self.thread_card(t, false, window, cx)); }
            div().flex().flex_col().gap(px(8.)).child(self.sheet_head(cx)).child(col).into_any_element()
        } else { return None };
        Some(div().absolute().left_0().right_0().bottom_0().p(px(8.)).child(
            div().id("cm-sheet").max_h(px(self.pane_size().height.as_f32() * 0.7)).overflow_y_scroll()
                .when(self.cm.sheet && self.cm.draft.is_none() && self.cm.active.is_none(), |d| d.p(px(8.)).rounded(px(crate::design::R + 4.)).bg(color::background()).shadow(crate::design::shadow::popover()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(body),
        ).into_any_element())
    }

    fn sheet_head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.open_comments();
        div().flex().items_center().justify_between().px(px(4.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(if matches!(crate::settings::lang(), crate::settings::Lang::Zh | crate::settings::Lang::ZhTw) { format!("评论（{n}）") } else { format!("{} ({n})", tr("评论", "Comments")) }))
            .child(Button::ghost("cm-sheet-close").sized(ButtonSize::Xs).icon("x")
                .on_click(cx.listener(|e, _, _, cx| { e.cm.sheet = false; e.cm.active = None; cx.notify() })))
    }

    /// One line quoting what a thread is on: a bar (the comment colour while its card is picked), the words.
    fn quote_line(&self, text: &str, on: bool) -> AnyElement {
        div().flex().items_center().gap(px(6.)).min_w_0().h(px(18.)).text_size(px(12.)).text_color(color::muted_foreground())
            .child(div().flex_none().w(px(2.)).h(px(12.)).rounded(px(1.)).bg(if on { crate::editor_theme::Theme::comment_line() } else { color::border() }))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(text.replace('\n', " ")))
            .into_any_element()
    }

    /// The card for a new comment: the words, who writes, the box; 取消 / 发送 once something is typed.
    fn draft_card(&mut self, typing: bool, cx: &mut Context<Self>) -> AnyElement {
        let d = self.cm.draft.clone().unwrap();
        let quote = self.draft_quote(&d);
        let f = self.cm.new_field.clone();
        let empty = f.read(cx).text.trim().is_empty();
        let who = author();
        // left while written: flat, as any card not picked (飞书)
        card("cm-draft", typing)
            .child(div().h(px(TOOL_H)).flex().items_center().child(self.quote_line(&quote, typing)))
            .child(div().flex().items_center().gap(px(8.)).child(Avatar::new(&who).tinted(&who).sized(28.)).child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(who)))
            .child(self.typed_box(Which::New, "cm-new-box", &f, typing, cx))
            .when(!empty, |c| c.child(send_row("cm", cx.listener(|e, _, window, cx| e.cancel_comment(window, cx)), cx.listener(|e, _, window, cx| e.send_comment(window, cx)), tr("发送", "Send"))))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // the page's right-click menu has no place in the comment box
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _, window, cx| {
                // picked again: lifted, its text marked
                e.cm.active = None;
                let f = e.cm.new_field.clone();
                window.focus(&f.focus_handle(cx), cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn draft_quote(&self, d: &Draft) -> String {
        if let Some(b) = d.block_sel {
            return self.core.block(b.anchor).map(comments::block_label).unwrap_or_default();
        }
        let e = if pos_le(&self.core, d.sel.anchor, d.sel.head) { d.sel.head } else { d.sel.anchor };
        let mut out = String::new();
        for u in self.core.units() {
            let Some(r) = self.core_range_of(d.sel, u.id) else { continue };
            if let Some(t) = self.core.text_of(u.id) { if !out.is_empty() { out.push(' ') } out.push_str(&t.text[r]); }
            if u.id == e.block || out.chars().count() > 200 { break }
        }
        out
    }

    /// A thread's card: flat with an edge; under the pointer its tools and the 回复 line; picked,
    /// lifted with a yellow bar on top and the 回复 box in that line's room.
    fn thread_card(&mut self, t: &Thread, sheet: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let active = self.cm.active.as_ref() == Some(&t.id);
        let hovered = self.cm.hover.as_ref() == Some(&t.id);
        let tid = t.id.clone();
        let many = t.replies.len() > 3 && !active;
        let shown: Vec<&Reply> = if many { vec![&t.replies[0]] } else { t.replies.iter().collect() };
        let quote = comments::anchor_texts(&self.core.doc).get(&t.id).cloned().unwrap_or_else(|| t.quote.clone());
        let menu_open = self.cm.menu.as_ref().is_some_and(|(a, r)| a == &t.id && r.is_none());
        // the words quoted, and the tools beside them in the same row (they shorten the quote, never cover it)
        let head = div().h(px(TOOL_H)).flex().items_center().gap(px(4.))
            .child(div().flex_1().min_w_0().child(self.quote_line(&quote, active || sheet)))
            .when(active || hovered || sheet || menu_open, |d| d.child(self.card_tools(&tid, cx)));
        let mut c = card(SharedString::from(format!("cm-{}", t.id)), active || sheet).children(crate::devtools::anchor_probe(format!("card {}", t.quote))).child(head);
        for r in &shown { c = c.child(self.reply_row(t, r, active || sheet, window, cx)); }
        if many {
            let id = tid.clone();
            c = c.child(div().id(SharedString::from(format!("cm-expand-{}", t.id))).pl(px(36.)).text_size(px(12.)).text_color(color::muted_foreground()).cursor_pointer()
                .child({ let n = t.replies.len() - 1; crate::localized_count!(n, "展开 {} 条回复", "Show {} reply", "Show {} replies", n) })
                .on_click(cx.listener(move |e, _, _, cx| { e.pick_card(&id, cx) })));
        }
        if active || sheet {
            let f = self.cm.reply_field.clone();
            let focused = f.read(cx).is_focused(window);
            let empty = f.read(cx).text.trim().is_empty();
            c = c.child(self.typed_box(Which::Reply, "cm-reply-box", &f, focused, cx))
                .when(!empty, |c| c.child(send_row("cm-reply", cx.listener(|e, _, _, cx| { e.cm.reply_field.update(cx, |f, cx| f.set_text("", cx)); }), cx.listener(|e, _, window, cx| e.send_reply(window, cx)), tr("发送", "Send"))));
        }
        let (id, hid, rid) = (tid.clone(), tid.clone(), tid.clone());
        c.when(menu_open, |c| c.child(self.thread_menu(&tid, cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // the card's own menu, not the page's (飞书)
            .on_mouse_down(MouseButton::Right, cx.listener(move |e, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                e.cm.reacting = None;
                e.cm.menu = Some((rid.clone(), None));
                e.cm.menu_at = Some(ev.position);
                cx.notify()
            }))
            .on_hover(cx.listener(move |e, on: &bool, _, cx| {
                let was = e.cm.hover.clone();
                if *on { e.cm.hover = Some(hid.clone()) } else if e.cm.hover.as_ref() == Some(&hid) { e.cm.hover = None }
                if was != e.cm.hover { cx.notify() }
            }))
            .on_click(cx.listener(move |e, _, window, cx| {
                if e.cm.active.as_ref() != Some(&id) { e.cm.reply_field.update(cx, |f, cx| f.set_text("", cx)); e.pick_card(&id, cx); }
                let f = e.cm.reply_field.clone();
                if e.cm.editing.is_none() { window.focus(&f.focus_handle(cx), cx); }
            }))
            .into_any_element()
    }

    /// The card's tools: ghost icon-xs buttons in the card's head (↓ ↑ | 🔗 ✓ ⋯), shadcn's way of a
    /// row's actions; no capsule of their own, the card is their surface.
    fn card_tools(&self, id: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let ids: Vec<String> = self.pane_threads().iter().map(|t| t.id.clone()).collect();
        let at = ids.iter().position(|x| x == id);
        let (has_next, has_prev) = (at.is_some_and(|i| i + 1 < ids.len()), at.is_some_and(|i| i > 0));
        let (a, b, c, d, m) = (id.to_string(), id.to_string(), id.to_string(), id.to_string(), id.to_string());
        let open = self.cm.menu.as_ref().is_some_and(|(t, r)| t == id && r.is_none());
        div().relative().flex_none().flex().items_center().gap(px(2.))
            .child(icon_btn(SharedString::from(format!("cm-next-{id}")), "chevron-down", 0.).disabled(!has_next).tip(tr("下一条", "Next"), None)
                .on_click(cx.listener(move |e, _, _, cx| { cx.stop_propagation(); e.step_comment(&a, true, cx) })))
            .child(icon_btn(SharedString::from(format!("cm-prev-{id}")), "chevron-down", std::f32::consts::PI).disabled(!has_prev).tip(tr("上一条", "Previous"), None)
                .on_click(cx.listener(move |e, _, _, cx| { cx.stop_propagation(); e.step_comment(&b, false, cx) })))
            .child(crate::design::ButtonGroupSeparator::new().h(px(16.)).mx(px(2.)))
            .child(icon_btn(SharedString::from(format!("cm-link-{id}")), "link", 0.).tip(tr("复制链接", "Copy link"), None)
                .on_click(cx.listener(move |e, _, _, cx| { cx.stop_propagation(); e.copy_comment_link(&c, cx) })))
            .child(icon_btn(SharedString::from(format!("cm-solve-{id}")), "circle-check", 0.).tip(tr("解决并隐藏", "Resolve and hide"), None)
                .on_click(cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.solve_comment(&d, true, window, cx) })))
            .child(icon_btn(SharedString::from(format!("cm-more-{id}")), "ellipsis", 0.).selected(open).el().has_popup().tip(tr("更多", "More"), None).children(crate::devtools::anchor_probe("cm-more"))
                .on_click(cx.listener(move |e, _, _, cx| {
                    cx.stop_propagation();
                    e.cm.reacting = None;
                    let k = (m.clone(), None);
                    e.cm.menu = if e.cm.menu.as_ref() == Some(&k) && e.cm.menu_at.is_none() { None } else { Some(k) };
                    e.cm.menu_at = None;
                    cx.notify()
                })))
            .when(open && self.cm.menu_at.is_none(), |d| d.child(watch(&self.cm.tools_box, true, cx.entity_id())))
    }

    /// The thread's own 更多 (its ⋯, or a right-click on its card): 回复, 编辑, 复制链接, 解决, 删除.
    fn thread_menu(&self, thread: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = thread.to_string();
        let first = self.core.doc.comments.iter().find(|x| x.id == t).and_then(|x| x.replies.first()).map(|r| r.id.clone());
        let mut p = Popover::new("cm-thread-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|e, _, _, cx| { if e.cm.menu.take().is_some() { e.cm.menu_at = None; cx.notify() } }));
        let mut rows = 0;
        let t2 = t.clone();
        p = p.child(MenuItem::new("cm-t-reply").label(tr("回复", "Reply")).on_click(cx.listener(move |e, _, window, cx| {
            cx.stop_propagation();
            (e.cm.menu, e.cm.menu_at) = (None, None);
            if e.cm.active.as_ref() != Some(&t2) { e.cm.reply_field.update(cx, |f, cx| f.set_text("", cx)); e.pick_card(&t2, cx); }
            let f = e.cm.reply_field.clone();
            window.focus(&f.focus_handle(cx), cx);
        })));
        rows += 1;
        if let Some(r) = first.clone() {
            let t2 = t.clone();
            p = p.child(MenuItem::new("cm-t-edit").label(tr("编辑", "Edit")).on_click(cx.listener(move |e, _, window, cx| {
                cx.stop_propagation();
                (e.cm.menu, e.cm.menu_at) = (None, None);
                if e.cm.active.as_ref() != Some(&t2) { e.pick_card(&t2, cx); }
                e.start_edit(&t2, &r, window, cx);
            })));
            rows += 1;
        }
        if !self.links.me.is_empty() {
            let t2 = t.clone();
            p = p.child(MenuItem::new("cm-t-link").label(tr("复制链接", "Copy link")).on_click(cx.listener(move |e, _, _, cx| {
                cx.stop_propagation();
                (e.cm.menu, e.cm.menu_at) = (None, None);
                e.copy_comment_link(&t2, cx);
            })));
            rows += 1;
        }
        let t2 = t.clone();
        p = p.child(MenuItem::new("cm-t-solve").label(tr("解决并隐藏", "Resolve and hide")).on_click(cx.listener(move |e, _, window, cx| {
            cx.stop_propagation();
            (e.cm.menu, e.cm.menu_at) = (None, None);
            e.solve_comment(&t2, true, window, cx);
        })));
        rows += 1;
        let t2 = t.clone();
        p = p.child(crate::design::MenuSeparator::new())
            .child(MenuItem::new("cm-t-delete").label(tr("删除评论", "Delete comment")).destructive(true).on_click(cx.listener(move |e, _, window, cx| {
                cx.stop_propagation();
                e.delete_thread(&t2, None, window, cx);
            })));
        rows += 1;
        let h = 2. * crate::design::menu::PAD + rows as f32 * crate::design::menu::ROW_H + crate::design::menu::SEP_H;
        match self.cm.menu_at {
            // a right-click's menu: at the pointer, as every context menu is
            Some(at) => {
                let m = px(crate::design::menu::EDGE);
                deferred(anchored().position(at).snap_to_window_with_margin(Edges::all(m)).child(p)).with_priority(3).into_any_element()
            }
            None => self.hang_off_tools(h, p, 3),
        }
    }

    /// 编辑 a reply: its words in the edit box, in its place.
    fn start_edit(&mut self, thread: &str, reply: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.core.doc.comments.iter().find(|x| x.id == thread).and_then(|x| x.replies.iter().find(|y| y.id == reply)).map(|y| y.text.clone()).map(|t| self.typed_text(&t)).unwrap_or_default();
        self.cm.editing = Some((thread.to_string(), reply.to_string()));
        self.cm.edit_field.update(cx, |f, cx| f.set_text(&text, cx));
        let f = self.cm.edit_field.clone();
        window.focus(&f.focus_handle(cx), cx);
        cx.notify();
    }

    /// 复制链接: a `qingyumd://` link that opens this page with the thread picked.
    fn copy_comment_link(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.links.me.is_empty() { return }
        let url = fdl_core::app_url::Target::Doc { top: None, doc: self.links.me.clone(), block: None, comment: Some(id.to_string()) }.to_url();
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        self.toast_with(crate::design::Toast::new(ToastKind::Success, tr("链接已复制", "Link copied")), cx);
    }

    /// A link's thread (`qingyumd://…&comment=`): picked in the pane, or, solved, shown in 历史评论.
    pub fn show_comment_link(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(t) = self.core.doc.comments.iter().find(|t| t.id == id) else { return false };
        if t.solved.is_some() { self.cm.history = true; cx.notify(); return true }
        self.show_comment(id, cx);
        true
    }

    fn reply_row(&self, t: &Thread, r: &Reply, open: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.cm.editing.as_ref().is_some_and(|(a, b)| a == &t.id && b == &r.id);
        let menu_open = self.cm.menu.as_ref().is_some_and(|(a, b)| a == &t.id && b.as_ref() == Some(&r.id));
        let picking = self.cm.reacting.as_ref().is_some_and(|(a, b)| a == &t.id && b == &r.id);
        let group = SharedString::from(format!("cm-r-{}", r.id));
        let (tid, rid) = (t.id.clone(), r.id.clone());
        let body: AnyElement = if editing {
            let f = self.cm.edit_field.clone();
            let focused = f.read(cx).is_focused(window);
            div().flex().flex_col().gap(px(8.)).child(self.typed_box(Which::Edit, "cm-edit-box", &f, focused, cx))
                .child(send_row("cm-edit", cx.listener(|e, _, _, cx| { e.cm.editing = None; cx.notify() }), cx.listener(|e, _, window, cx| e.send_edit(window, cx)), tr("确认", "Confirm")))
                .into_any_element()
        } else {
            div().text_size(px(14.)).line_height(px(22.)).text_color(color::foreground()).whitespace_normal().child(self.reply_text(&r.id, &r.text, cx)).into_any_element()
        };
        // 回应 under the words: each emoji and who gave it
        let mut chips = div().flex().flex_wrap().gap(px(6.));
        for (emoji, who) in comments::reactions_of(r) {
            let mine = who.iter().any(|w| *w == author());
            let (t2, r2, e2) = (tid.clone(), rid.clone(), emoji.clone());
            chips = chips.child(div().id(SharedString::from(format!("cm-re-{}-{emoji}", r.id))).h(px(22.)).px(px(6.)).flex().items_center().gap(px(4.)).rounded(px(11.))
                .bg(if mine { crate::editor_theme::Theme::comment_bg() } else { color::muted() }).text_size(px(12.)).text_color(color::muted_foreground()).cursor_pointer()
                .hover(|s| s.bg(color::accent()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |e, _, window, cx| e.react(&t2, &r2, &e2, window, cx)))
                .child(emoji.clone()).child(who.join("、")));
        }
        let tools = div().relative().flex().items_center().gap(px(2.)).invisible().group_hover(group.clone(), |s| s.visible()).when(menu_open || picking, |d| d.visible())
            .child({
                // 飞书: 👍 at a click; the pointer resting on it opens the other emoji
                let k = (tid.clone(), rid.clone());
                let (t2, r2) = (tid.clone(), rid.clone());
                icon_btn(SharedString::from(format!("cm-react-{}", r.id)), "thumbs-up", 0.).el()
                    .on_hover(cx.listener(move |e, on: &bool, _, cx| { if *on && e.cm.reacting.as_ref() != Some(&k) { e.cm.menu = None; e.cm.reacting = Some(k.clone()); cx.notify() } }))
                    .on_click(cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.react(&t2, &r2, "👍", window, cx) }))
            })
            .child({
                let (t2, name) = (tid.clone(), r.author.clone());
                icon_btn(SharedString::from(format!("cm-quote-{}", r.id)), "quote", 0.).tip(tr("回复", "Reply"), None)
                    .on_click(cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        if e.cm.active.as_ref() != Some(&t2) { e.pick_card(&t2, cx); }
                        let f = e.cm.reply_field.clone();
                        f.update(cx, |f, cx| f.set_text(&format!("{}{name}：", tr("回复 ", "Re ")), cx));
                        window.focus(&f.focus_handle(cx), cx);
                    }))
            })
            .child(icon_btn(SharedString::from(format!("cm-rm-{}", r.id)), "ellipsis", 0.).selected(menu_open)
                .on_click(cx.listener({ let (tid, rid) = (tid.clone(), rid.clone()); move |e, _, _, cx| {
                    cx.stop_propagation();
                    e.cm.reacting = None;
                    let k = (tid.clone(), Some(rid.clone()));
                    e.cm.menu = if e.cm.menu.as_ref() == Some(&k) { None } else { Some(k) };
                    e.cm.menu_at = None;
                    cx.notify()
                }})))
            .when(menu_open || picking, |d| d.child(watch(&self.cm.tools_box, true, cx.entity_id())))
            .when(menu_open, |d| d.child(self.card_menu(&tid, &rid, cx)))
            .when(picking, |d| d.child(self.reaction_picker(&tid, &rid, cx)));
        let _ = open;
        div().group(group).flex().gap(px(8.))
            .child(Avatar::new(&r.author).tinted(&r.author).sized(28.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().h(px(20.)).flex().items_center().gap(px(6.))
                    .child(div().flex_none().text_size(px(13.)).text_color(color::foreground()).child(r.author.clone()))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(12.)).text_color(color::muted_foreground())
                        .child(if r.edited.is_some() { format!("{} · {}", when(r.at), tr("已编辑", "edited")) } else { when(r.at) }))
                    .child(tools))
                .child(body)
                .when(!comments::reactions_of(r).is_empty(), |d| d.child(div().pt(px(4.)).child(chips))))
            .into_any_element()
    }

    /// 回应's picker under a reply's smile.
    fn reaction_picker(&self, thread: &str, reply: &str, cx: &mut Context<Self>) -> AnyElement {
        let mut grid = div().flex().flex_wrap().gap(px(2.)).w(px(5. * 32. + 4. * 2.));
        for emoji in REACTIONS {
            let (t, r) = (thread.to_string(), reply.to_string());
            grid = grid.child(div().id(SharedString::from(format!("cm-pick-{emoji}"))).size(px(32.)).flex().items_center().justify_center().rounded(px(crate::design::R - 6.))
                .text_size(px(18.)).cursor_pointer().hover(|s| s.bg(color::accent()))
                .on_click(cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.react(&t, &r, emoji, window, cx) }))
                .child(*emoji));
        }
        let p = Popover::new("cm-react-menu").p(px(6.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|e, _, _, cx| { if e.cm.reacting.take().is_some() { cx.notify() } }))
            .child(grid);
        self.hang_off_tools(2. * 32. + 2. + 12., p, 3)
    }

    /// A popover `p` off a reply's tools (its 回应, its 更多), `h` tall: Radix's, below them 4 off and
    /// right-aligned, above when it doesn't fit there, scrolling inside where neither side holds it.
    fn hang_off_tools(&self, h: f32, p: Popover, priority: usize) -> AnyElement {
        let Some(b) = self.cm.tools_box.get() else { return div().into_any_element() };
        let (pos, corner) = crate::design::hang(b, crate::design::Align::End, Some(h));
        let m = px(crate::design::menu::EDGE);
        deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(Edges { top: px(0.), bottom: px(0.), left: m, right: m })
            .child(p.fit(crate::design::room(pos, corner)))).with_priority(priority).into_any_element()
    }

    /// A reply's 更多: 编辑, 删除 (the first reply's 删除 takes the whole thread, as 飞书's does, without asking).
    fn card_menu(&self, thread: &str, reply: &str, cx: &mut Context<Self>) -> AnyElement {
        let (t, r) = (thread.to_string(), reply.to_string());
        let mut p = Popover::new("cm-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|e, _, _, cx| { if e.cm.menu.take().is_some() { cx.notify() } }));
        let (t2, r2) = (t.clone(), r.clone());
        p = p.child(MenuItem::new("cm-edit").label(tr("编辑", "Edit")).on_click(cx.listener(move |e, _, window, cx| {
            cx.stop_propagation();
            e.cm.menu = None;
            e.start_edit(&t2, &r2, window, cx);
        })));
        let first = self.core.doc.comments.iter().find(|x| x.id == t).is_some_and(|x| x.replies.first().is_some_and(|y| y.id == r));
        let (t3, r3) = (t.clone(), r.clone());
        p = p.child(MenuItem::new("cm-delete").label(tr("删除", "Delete")).destructive(true)
            .on_click(cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.delete_thread(&t3, if first { None } else { Some(r3.as_str()) }, window, cx) })));
        self.hang_off_tools(2. * crate::design::menu::PAD + 2. * crate::design::menu::ROW_H, p, 3)
    }

    // ---- 历史评论

    /// 历史评论 (the page's 更多): the solved threads, the last solved first, each with 重新打开 and 🗑.
    pub fn toggle_history(&mut self, cx: &mut Context<Self>) { self.cm.history = !self.cm.history; cx.notify() }

    fn history_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.cm.history { return None }
        let mut solved: Vec<Thread> = self.core.doc.comments.iter().filter(|t| t.solved.is_some()).cloned().collect();
        solved.sort_by_key(|t| std::cmp::Reverse(t.solved.as_ref().map_or(0, |s| s.at)));
        let vh = self.pane_size().height.as_f32();
        let mut list = div().id("cm-history").flex().flex_col().overflow_y_scroll().max_h(px((vh - 80.).clamp(200., 560.)));
        if solved.is_empty() {
            list = list.child(div().h(px(260.)).flex().flex_col().items_center().justify_center().gap(px(12.))
                .child(crate::design::icon("comment", 40., color::border()))
                .child(div().text_size(px(13.)).text_color(color::muted_foreground()).child(tr("在这可查看所有已解决的评论", "Resolved comments show up here"))));
        }
        for t in &solved {
            let (a, b) = (t.id.clone(), t.id.clone());
            let quote = if t.whole { tr("全文评论", "On the page").to_string() } else { comments::anchor_texts(&self.core.doc).get(&t.id).cloned().unwrap_or_else(|| t.quote.clone()) };
            let mut item = div().flex().flex_col().gap(px(10.)).px(px(16.)).py(px(14.)).border_b_1().border_color(color::border())
                .child(div().flex().items_center().gap(px(8.))
                    .child(div().flex_1().text_size(px(13.)).text_color(color::foreground()).child(tr("已解决此评论", "Resolved")))
                    .child(Button::link(SharedString::from(format!("cm-reopen-{}", t.id))).sized(ButtonSize::Xs).label(tr("重新打开", "Reopen"))
                        .on_click(cx.listener(move |e, _, window, cx| e.solve_comment(&a, false, window, cx))))
                    .child(div().w(px(1.)).h(px(12.)).bg(color::border()))
                    .child(icon_btn(SharedString::from(format!("cm-hdel-{}", t.id)), "bin", 0.).tip(tr("删除", "Delete"), None)
                        .on_click(cx.listener(move |e, _, window, cx| e.delete_thread(&b, None, window, cx)))))
                .child(div().px(px(8.)).py(px(8.)).rounded(px(crate::design::R - 6.)).bg(color::muted()).child(self.quote_line(&quote, false)));
            for r in &t.replies {
                item = item.child(div().flex().gap(px(8.)).child(Avatar::new(&r.author).tinted(&r.author).sized(28.))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                        .child(div().flex().gap(px(6.)).text_size(px(12.))
                            .child(div().text_color(color::foreground()).child(r.author.clone()))
                            .child(div().text_color(color::muted_foreground()).child(when(r.at))))
                        .child(div().text_size(px(14.)).line_height(px(22.)).text_color(color::foreground()).child(self.reply_text(&r.id, &r.text, cx)))));
            }
            list = list.child(item);
        }
        let _ = window;
        let p = Popover::new("cm-history-pop").w(px(360.)).p_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().h(px(48.)).px(px(16.)).flex().items_center().gap(px(6.)).border_b_1().border_color(color::border())
                .child(div().flex_1().text_size(px(15.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(tr("历史评论", "Comment history")))
                .child(icon_btn("cm-history-close", "x", 0.).on_click(cx.listener(|e, _, _, cx| { e.cm.history = false; cx.notify() }))))
            .child(list);
        // hung under the top bar's 更多, at the pane's top right (飞书)
        Some(div().absolute().top(px(4.)).right(px(12.)).on_mouse_down_out(cx.listener(|e, _, _, cx| { if e.cm.history { e.cm.history = false; cx.notify() } }))
            .child(deferred(p).with_priority(3)).into_any_element())
    }

    // ---- @ 文档 in a box

    fn field_of(&self, w: Which) -> Entity<TextField> {
        match w { Which::New => &self.cm.new_field, Which::Reply => &self.cm.reply_field, Which::Edit => &self.cm.edit_field, Which::Page => &self.cm.page_field }.clone()
    }

    /// A box's events while @ is typed in it: ↑ ↓ pick, 回车 links, Esc closes; true when taken.
    fn at_event(&mut self, w: Which, ev: &TextFieldEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if *ev == TextFieldEvent::Changed { self.sync_at(w, cx); return false }
        let Some(a) = self.cm.at.filter(|a| a.field == w) else { return false };
        let n = self.doc_matches(&self.at_query(cx)).len();
        match ev {
            TextFieldEvent::Up | TextFieldEvent::Down => {
                let up = *ev == TextFieldEvent::Up;
                let m = n.max(1);
                if let Some(a) = &mut self.cm.at { a.selected = if up { (a.selected + m - 1) % m } else { (a.selected + 1) % m } }
            }
            TextFieldEvent::Submit => match self.doc_matches(&self.at_query(cx)).into_iter().nth(a.selected) {
                Some(d) => self.pick_at(d, window, cx),
                None => self.cm.at = None,
            },
            TextFieldEvent::Cancel => self.cm.at = None,
            _ => return false,
        }
        cx.notify();
        true
    }

    /// After typing: @ just typed opens the panel; the caret leaving the query, a new line or a query
    /// matching nothing that ends in a space closes it (as the page's @).
    fn sync_at(&mut self, w: Which, cx: &mut Context<Self>) {
        let (text, caret) = { let f = self.field_of(w); let f = f.read(cx); (f.text.clone(), f.caret()) };
        match self.cm.at.filter(|a| a.field == w) {
            Some(a) => {
                let q = text.get(a.start..caret.max(a.start)).filter(|_| caret >= a.start);
                let keep = matches!(text.get(a.trigger..a.start), Some("@" | "＠"))
                    && q.is_some_and(|q| !q.contains('\n') && q.chars().count() <= 40 && !(q.ends_with(' ') && self.doc_matches(q.trim()).is_empty()));
                if !keep { self.cm.at = None; return }
                let n = self.doc_matches(q.unwrap_or("").trim()).len();
                if let Some(a) = &mut self.cm.at { a.selected = a.selected.min(n.saturating_sub(1)) }
            }
            None => {
                let c = text.get(..caret).and_then(|t| t.chars().last());
                self.cm.at = c.filter(|c| matches!(c, '@' | '＠')).map(|c| At { field: w, trigger: caret - c.len_utf8(), start: caret, selected: 0 });
            }
        }
    }

    fn at_query(&self, cx: &App) -> String {
        let Some(a) = self.cm.at else { return String::new() };
        let f = self.field_of(a.field);
        let f = f.read(cx);
        f.text.get(a.start..f.caret().max(a.start)).unwrap_or("").trim().to_string()
    }

    /// The picked document as `@title ` over what was typed; linked when the box is sent.
    fn pick_at(&mut self, d: super::links::DocRef, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.cm.at.take() else { return };
        let title = crate::settings::display_title(&d.title);
        let f = self.field_of(a.field);
        f.update(cx, |f, cx| {
            let caret = f.caret().max(a.start).min(f.text.len());
            let mut t = f.text.clone();
            let put = format!("@{title} ");
            t.replace_range(a.trigger..caret, &put);
            f.set_text(&t, cx);
            f.select_range(a.trigger + put.len()..a.trigger + put.len(), cx);
        });
        window.focus(&f.focus_handle(cx), cx);
        self.cm.picked.retain(|(t, _)| *t != title);
        self.cm.picked.push((title, d.id));
    }

    /// Typed text as a reply's: its lines kept, each `@title` of a picked document a link to it.
    fn rich(&self, s: &str) -> RichText {
        let s = s.trim();
        let mut picked: Vec<&(String, String)> = self.cm.picked.iter().filter(|(t, _)| !t.is_empty()).collect();
        picked.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
        let mut out = RichText::default();
        let (mut plain, mut i) = (String::new(), 0);
        while i < s.len() {
            let rest = &s[i..];
            let hit = rest.strip_prefix('@').or_else(|| rest.strip_prefix('＠'))
                .and_then(|r| picked.iter().find(|(t, _)| r.starts_with(t.as_str())).map(|p| (*p, rest.len() - r.len())));
            if let Some(((title, id), at)) = hit {
                if !plain.is_empty() { out.push(&plain, Marks::default()); plain.clear() }
                let link = fdl_core::docxml::to_inline(InlineKind::DocLink(InlineDocLink { id: id.clone(), title: title.clone() }));
                out.push("\u{fffc}", Marks { inline: Some(link), ..Default::default() });
                i += at + title.len();
                continue;
            }
            let c = rest.chars().next().unwrap_or(' ');
            plain.push(c);
            i += c.len_utf8();
        }
        if !plain.is_empty() { out.push(&plain, Marks::default()) }
        out
    }

    /// A reply's text back in a box: links as `@title`, remembered so they stay links.
    fn typed_text(&mut self, t: &RichText) -> String {
        let mut out = String::new();
        for (r, m) in t.spans() {
            match m.inline.as_ref() {
                Some(i) => if let Some(l) = i.doc_link() {
                    let title = doc_title(&l.id).unwrap_or_else(|| l.title.clone());
                    out.push('@'); out.push_str(&title);
                    self.cm.picked.retain(|(x, _)| *x != title);
                    self.cm.picked.push((title, l.id.clone()));
                } else if let Some(src) = i.equation() { out.push_str(src) },
                None => out.push_str(&t.text[r]),
            }
        }
        out
    }

    /// A reply's words: links to documents as `@title` in the link colour, opening the document.
    fn reply_text(&self, id: &str, t: &RichText, cx: &mut Context<Self>) -> AnyElement {
        if !t.text.contains('\u{fffc}') { return t.text.clone().into_any_element() }
        let (mut s, mut hl, mut ranges, mut docs) = (String::new(), vec![], vec![], vec![]);
        for (r, m) in t.spans() {
            match m.inline.as_ref() {
                Some(i) => if let Some(l) = i.doc_link() {
                    let a = s.len();
                    s.push('@'); s.push_str(&doc_title(&l.id).unwrap_or_else(|| l.title.clone()));
                    hl.push((a..s.len(), HighlightStyle { color: Some(crate::theme::Theme::link()), ..Default::default() }));
                    ranges.push(a..s.len());
                    docs.push(l.id.clone());
                } else if let Some(src) = i.equation() { s.push_str(src) },
                None => s.push_str(&t.text[r]),
            }
        }
        let open = cx.listener(move |_, ix: &usize, _, cx| if let Some(d) = docs.get(*ix) { cx.emit(super::view::EditorEvent::OpenDoc(d.clone())) });
        InteractiveText::new(SharedString::from(format!("cm-text-{id}")), StyledText::new(s).with_highlights(hl))
            .on_click(ranges, move |ix, window, cx| open(&ix, window, cx))
            .into_any_element()
    }

    /// A box with @: its bounds kept while focused, the documents panel hung under it.
    fn typed_box(&self, w: Which, id: &'static str, f: &Entity<TextField>, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let keep = self.cm.at_box.clone();
        let mut d = div().relative().child(input_box(id, f, focused, cx));
        // the @ panel hangs off the box: drawn again when the box moves or grows as it is typed in
        if focused { d = d.child(watch(&keep, self.cm.at.is_some(), cx.entity_id())) }
        if focused && self.cm.at.is_some_and(|a| a.field == w) { d = d.children(self.at_panel(cx)) }
        d.into_any_element()
    }

    /// 280 wide under the box: the library's documents matching what follows @ (the page's @ panel's).
    fn at_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.cm.at?;
        let b = self.cm.at_box.get()?;
        let docs = self.doc_matches(&self.at_query(cx));
        // Radix's Popover off the box: below it 4 off, above when it doesn't fit there, never over it;
        // where neither side holds it, as tall as the side with more room, scrolling inside
        let rows: f32 = docs.iter().take(8).map(|d| if !d.folder && d.modified > 0 { 12. + crate::design::text::SM_LINE + crate::design::text::XS_LINE } else { crate::design::menu::ROW_H }).sum();
        let h = 2. * crate::design::menu::PAD + if docs.is_empty() { 24. + crate::design::text::SM_LINE } else { rows };
        let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, Some(h.min(AT_MAX_H)));
        let mut p = Popover::new("cm-at").menu().w(px(280.)).fit(crate::design::room(pos, corner).min(AT_MAX_H))
            .on_mouse_down_out(cx.listener(|e, _, _, cx| { if e.cm.at.take().is_some() { cx.notify() } }));
        if docs.is_empty() {
            p = p.child(div().p(px(12.)).text_size(px(13.)).text_color(color::muted_foreground()).child(crate::settings::text("没有匹配结果，换个关键词试试吧")));
        }
        for (k, d) in docs.into_iter().take(8).enumerate() {
            let pick = d.clone();
            p = p.child(MenuItem::new(("cm-at", k)).selected(k == a.selected).leading(super::links::doc_avatar(&d, 24.))
                .label(crate::settings::display_title(&d.title))
                // 飞书: each document with when it last changed
                .when(!d.folder && d.modified > 0, |m| m.description(format!("{}{}", tr("最近修改：", "Modified "), crate::ui::format_visit(d.modified))))
                .on_mouse_move(cx.listener(move |e, _: &MouseMoveEvent, _, cx| { if let Some(a) = &mut e.cm.at && a.selected != k { a.selected = k; cx.notify() } }))
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _: &MouseDownEvent, window, cx| { cx.stop_propagation(); e.pick_at(pick.clone(), window, cx); cx.notify() })));
        }
        // kept inside the window across only: up and down `fit` has it in its room already
        let m = px(crate::design::menu::EDGE);
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(Edges { top: px(0.), bottom: px(0.), left: m, right: m }).child(p)).with_priority(4).into_any_element())
    }

    // ---- 全文评论 at the page's end

    /// What the page's end shows of 全文评论, for the row's key.
    pub(super) fn page_comments_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.cm.page_open.hash(&mut h);
        for t in self.core.doc.comments.iter().filter(|t| t.whole && t.solved.is_none()) {
            t.id.hash(&mut h);
            for r in &t.replies { (&r.id, r.edited, r.text.plain_text()).hash(&mut h); }
        }
        (self.cm.page_box, self.cm.at, self.cm.hover.as_ref(), self.cm.menu.as_ref(), self.cm.menu_at.map(|p| (p.x.as_f32().to_bits(), p.y.as_f32().to_bits())), self.cm.reacting.as_ref(), self.cm.editing.as_ref()).hash(&mut h);
        h.finish()
    }

    /// 全文评论: a heading, the page's comments by time, and a box (飞书's, at the page's end).
    pub(super) fn page_comments(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let threads: Vec<Thread> = self.core.doc.comments.iter().filter(|t| t.whole && t.solved.is_none()).cloned().collect();
        if threads.is_empty() && !self.cm.page_open { return None }
        let f = self.cm.page_field.clone();
        let focused = f.read(cx).is_focused(window);
        let empty = f.read(cx).text.trim().is_empty();
        let mut col = div().id("cm-page").pt(px(48.)).pb(px(8.)).flex().flex_col().gap(px(16.)).cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().pb(px(10.)).border_b_1().border_color(color::border()).text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground())
                .child(tr("全文评论", "Comments on the page")));
        for t in &threads {
            for r in &t.replies {
                col = col.child(self.reply_row(t, r, true, window, cx));
            }
        }
        col = col.child(self.typed_box(Which::Page, "cm-page-box", &f, focused, cx))
            .when(!empty, |c| c.child(send_row("cm-page", cx.listener(|e, _, _, cx| { e.cm.page_field.update(cx, |f, cx| f.set_text("", cx)); }), cx.listener(|e, _, window, cx| e.send_page_comment(window, cx)), tr("发送", "Send"))));
        Some(col.into_any_element())
    }
}

/// Notes where its parent is drawn in `keep`; when it moves or changes size (a box growing as it is
/// typed in) and a popover hangs off it (`open`), the editor `me` is drawn again for the popover to follow.
fn watch(keep: &Rc<Cell<Option<Bounds<Pixels>>>>, open: bool, me: EntityId) -> impl IntoElement {
    let keep = keep.clone();
    canvas(move |b, window, cx| { if keep.replace(Some(b)) != Some(b) && open { cx.defer(move |cx| cx.notify(me)); window.refresh(); } }, |_, _, _, _| {}).absolute().inset_0()
}

/// A card of the pane: flat with an edge; picked, lifted to the popover's edge and drop (its quote's
/// bar taking the comment colour ties it to its words). No coloured bar along the top: a straight
/// band under round corners ends in points.
fn card(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    let r = crate::design::R - 4.;
    div().id(id).relative().flex().flex_col().gap(px(10.)).px(px(12.)).pt(px(8.)).pb(px(12.)).rounded(px(r))
        .text_color(color::foreground()).cursor_default()
        // the edge stays when picked, unseen, for the card to keep its height; the bar lies over it,
        // flush with the card's outer edge and corners
        .border_1().map(|d| if active { d.bg(color::popover()).border_color(gpui::transparent_black()).shadow(crate::design::shadow::picked()) } else { d.bg(color::card()).border_color(color::border()) })
}

/// The 评论 column's ground: the page's own (maintainer 2026-12-10: no grey, no rule, no edge);
/// its cards are told apart by their 1px edge, the picked one by its lift.
pub fn pane_ground() -> Hsla { color::background() }

/// The box a comment or reply is typed in: a line high, growing with what is typed.
fn input_box(id: &'static str, f: &Entity<TextField>, focused: bool, cx: &App) -> impl IntoElement {
    let b = div().id(id).min_h(px(REPLY_H)).px(px(10.)).py(px(4.)).flex().items_center().rounded(px(crate::design::R - 6.)).bg(color::field()).border_1()
                // 飞书: typing, the edge takes the emphasis colour; ours is every field's focus ring (design::field)
        .map(|d| if focused { d.border_color(color::ring()).shadow(vec![crate::design::shadow::ring(color::focus_ring(), 3.)]) } else { d.border_color(color::input()) });
    crate::gallery::text_in(f, b, cx)
}

/// 取消 and 发送 (or 确认), at the right under a box.
fn send_row(id: &'static str, cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, send: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, label: &'static str) -> impl IntoElement {
    div().flex().justify_end().gap(px(8.))
        .child(Button::outline(SharedString::from(format!("{id}-cancel"))).sized(ButtonSize::Sm).label(tr("取消", "Cancel")).on_click(move |e, w, cx| { cx.stop_propagation(); cancel(e, w, cx) }))
        .child(Button::primary(SharedString::from(format!("{id}-send"))).sized(ButtonSize::Sm).label(label).on_click(move |e, w, cx| { cx.stop_propagation(); send(e, w, cx) }))
}

/// A small tool of the pane (a card's, a reply's, the column's): the design system's ghost icon-xs
/// `Button` (24 square, `muted` under the pointer and while its menu is open), its glyph in
/// `muted-foreground` (shadcn's secondary actions) and turned by `turn` radians.
struct IconBtn { id: ElementId, icon: &'static str, turn: f32, selected: bool, disabled: bool }
fn icon_btn(id: impl Into<ElementId>, icon: &'static str, turn: f32) -> IconBtn { IconBtn { id: id.into(), icon, turn, selected: false, disabled: false } }
impl IconBtn {
    fn selected(mut self, on: bool) -> Self { self.selected = on; self }
    fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    fn tip(self, text: &'static str, _: Option<()>) -> Button { self.el().tip(text, None) }
    fn on_click(self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Button { self.el().on_click(f) }
    fn el(self) -> Button {
        let fg = color::muted_foreground();
        let glyph = |name: &str| { let s = crate::design::icon(name, 16., fg); if self.turn != 0. { s.with_transformation(Transformation::rotate(radians(self.turn))) } else { s } };
        // >>: two chevrons drawn close (no such glyph in the set)
        let svg = if self.icon == "chevrons-right" {
            div().flex().items_center().child(glyph("chevron-right")).child(div().ml(px(-9.)).child(glyph("chevron-right"))).into_any_element()
        } else { glyph(self.icon).into_any_element() };
        Button::ghost(self.id).sized(ButtonSize::Xs).selected(self.selected).disabled(self.disabled)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(svg)
    }
}

/// `a` comes before `b` (or is `b`) in the page's order.
fn pos_le(core: &super::core::Core, a: Pos, b: Pos) -> bool {
    if a.block == b.block { return a.offset <= b.offset }
    let units = core.units();
    let at = |id| units.iter().position(|u| u.id == id);
    at(a.block) <= at(b.block)
}

/// `sel` if its ends are still in the page (the text may have changed under a card left open).
fn clamp(core: &super::core::Core, sel: Selection) -> Option<Selection> {
    let fit = |p: Pos| core.text_of(p.block).map(|t| Pos::new(p.block, t.text.floor_char_boundary(p.offset.min(t.len()))));
    Some(Selection { anchor: fit(sel.anchor)?, head: fit(sel.head)? })
}
