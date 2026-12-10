//! 文档目录: the heading outline at the top left of the page (or the top right:
//! 外观 › 文档大纲, #518), and the page margins that make room for it.

use super::core::TITLE;
use super::render::{TOP, flattens, visible_with_gaps};
use super::view::{Editor, EditorEvent};
use crate::model::*;
use crate::feishu_theme::{self as theme, Theme};
use crate::editor_ui::{TipExt, TipSide, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use crate::design::Pointer;

/// PAGE_MAIN_PADDING: the page's minimum side margin.
const PAD: f32 = 66.;
/// Kept between an outline in the margin and the text: the block handle (42 wide) fits in it.
const GAP: f32 = 52.;
/// The side margin on a phone (`theme::compact`).
const COMPACT_PAD: f32 = 20.;
/// CATALOGUE_MAX_UNFOLD_WIDTH: the widest outline; longer headings end in an ellipsis.
const UNFOLD: f32 = 236.5;
/// The narrowest outline (the 展开目录 button and a short heading).
const CAT_MIN: f32 = 88.;
/// The measured width is rounded up to this step, so typing in a heading seldom changes the layout.
const CAT_STEP: f32 = 20.;
/// EDITOR_MIN_EXTRUDING_WIDTH: the narrowest full-width text column beside a pinned catalogue.
const EDITOR_MIN: f32 = 520.;
/// RESPONSE_MAX.
const RESPONSE_MAX: f32 = 265.;
/// Catalogue padding-top; the pin row (PIN_HEIGHT 40) sits below it.
const CAT_TOP: f32 = 54.;
const PIN_H: f32 = 40.;
/// Item height: a 22px line plus 8px padding-bottom.
/// 36pt on touch: denser than a 44pt list, a long outline reads at a glance.
const ROW_H: f32 = if crate::design::touch() { 36. } else { 30. };
/// Indent per level.
const INDENT: f32 = 14.;
/// A heading this close below the viewport top already counts as current.
const ACTIVE_LINE: f32 = 90.;
/// The floating outline's inset from the pane's left edge.
const FLOAT_X: f32 = 8.;
/// On the right, the outline keeps clear of the page's scrollbar lane.
const BAR_LANE: f32 = 12.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum CatMode {
    /// No headings: no catalogue at all.
    #[default]
    None,
    /// The list is shown in the left margin, this wide.
    Pinned(f32),
    /// Only the 展开目录 button.
    Unpinned,
    /// The margin can't hold the opened list: it floats over the text as an opaque panel (飞书's narrow outline).
    Forced,
}

/// Side margins of the text column and the catalogue state for one pane width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageLayout {
    pub ml: f32,
    pub mr: f32,
    /// Width of the text column.
    pub content: f32,
    pub cat: CatMode,
    /// The outline sits in the right margin (外观 › 文档大纲 右侧).
    pub right: bool,
}

/// `cat`: the outline's measured width, `None` when there's none to show.
/// A centred column never moves for the outline: the outline sits in the
/// left margin when it fits there and floats over the text otherwise. A
/// full-width column (no `max`) narrows for it while it stays readable.
/// `right`: the outline's margin is the right one.
pub fn page_layout(o: f32, max: Option<f32>, cat: Option<f32>, pinned: bool, right: bool) -> PageLayout {
    // A phone (iOS, narrow pane): the text takes the width, with the system's
    // usual side margin. The outline opens from the top bar's button instead, floating over the text.
    if crate::theme::compact(o) {
        let mode = if cat.is_some() && pinned { CatMode::Forced } else { CatMode::None };
        return PageLayout { ml: COMPACT_PAD, mr: COMPACT_PAD, content: o - 2. * COMPACT_PAD, cat: mode, right };
    }
    let centered = |cat| {
        let m = max.map_or(PAD, |w| ((o - w) / 2.).max(PAD));
        PageLayout { ml: m, mr: m, content: o - 2. * m, cat, right }
    };
    let Some(w) = cat else { return centered(CatMode::None) };
    if !pinned {
        return centered(CatMode::Unpinned);
    }
    let c = centered(CatMode::Pinned(w));
    match max {
        None if o - w - GAP - PAD >= EDITOR_MIN => {
            let (ml, mr) = if right { (PAD, w + GAP) } else { (w + GAP, PAD) };
            PageLayout { ml, mr, content: o - w - GAP - PAD, cat: CatMode::Pinned(w), right }
        }
        Some(_) if c.ml >= w + GAP => c,
        _ => centered(CatMode::Forced),
    }
}

/// An outline `w` wide (rows whole), clamped and rounded up to a step.
fn cat_width(w: f32) -> f32 {
    ((w / CAT_STEP).ceil() * CAT_STEP).clamp(CAT_MIN, UNFOLD)
}

/// One catalogue row.
#[derive(Clone, Debug)]
pub struct CatEntry {
    pub id: BlockId,
    /// The label as text: inline objects read as their words, formulas as
    /// `$source$` (the tooltip of a row that draws them).
    pub text: SharedString,
    /// Set when the label holds an inline formula: the row draws it with the
    /// editor's rich-text element, other inline objects as their words.
    pub rich: Option<RichText>,
    /// A rich label's drawn width, normal and semibold (`update_catalogue`).
    pub w: (f32, f32),
    /// 1 for the title and the top heading level present.
    pub level: usize,
    pub h1: bool,
    /// The page list item showing it (or the one hiding it).
    pub item: usize,
}

/// A heading's outline label: newlines become spaces, a file, button,
/// reminder, mention or footnote its words, and an inline formula stays a
/// formula in the rich label (`None` when there is none).
fn label(text: &RichText) -> (String, Option<RichText>) {
    let (mut plain, mut rich, mut math) = (String::new(), RichText::default(), false);
    for (range, marks) in text.spans() {
        let Some(obj) = marks.inline.as_ref() else {
            let s = text.text[range].replace('\n', " ");
            plain.push_str(&s);
            rich.push(&s, Marks::default());
            continue;
        };
        if let Some(src) = obj.equation() {
            math = true;
            plain.push_str(&format!("${src}$"));
            rich.push(&text.text[range], Marks { inline: Some(obj.clone()), ..Marks::default() });
            continue;
        }
        let words = match &obj.kind {
            InlineKind::File(f) => f.name.clone(),
            InlineKind::Button(b) => b.text.clone(),
            InlineKind::Reminder(r) => r.label(" "),
            InlineKind::DocLink(l) => l.title.clone(),
            InlineKind::Footnote(id) => format!("[^{id}]"),
            InlineKind::Equation(_) | InlineKind::Other { .. } => crate::docxml::raw_summary(&obj.xml).0.replace('\n', " "),
        };
        plain.push_str(&words);
        rich.push(&words, Marks::default());
    }
    (plain, math.then_some(rich))
}

/// The title plus every heading outside tables and callouts, in page order.
/// Levels are ranks among the heading levels present, so a document of h2
/// and h4 indents only once.
pub fn entries(doc: &Document) -> Vec<CatEntry> {
    fn walk<'a>(list: &'a [Block], item: &mut usize, shown: bool, raw: &mut Vec<(BlockId, &'a RichText, u8, usize)>) {
        if list.is_empty() {
            return;
        }
        let mut visible = vec![false; list.len()];
        if shown {
            visible_with_gaps(list, TOP).into_iter().for_each(|(i, _)| visible[i] = true);
        }
        for (i, b) in list.iter().enumerate() {
            let row = visible[i];
            if row {
                *item += 1;
            }
            if let BlockKind::Heading { level, .. } = b.kind {
                raw.push((b.id, &b.text, level, *item));
            }
            match b.kind {
                BlockKind::Table(_) | BlockKind::Callout { .. } => {}
                _ => walk(&b.children, item, row && flattens(b), raw),
            }
        }
    }
    let mut raw = vec![];
    walk(&doc.blocks, &mut 0, true, &mut raw);
    if raw.is_empty() {
        return vec![];
    }
    // Numbered headings read "1.2 Title".
    let orders = super::core::heading_orders(&doc.blocks);
    let mut levels: Vec<u8> = raw.iter().map(|r| r.2).collect();
    levels.sort();
    levels.dedup();
    // The 文档图标 leads the title entry.
    let lead = |s: Option<String>, (text, rich): (String, Option<RichText>)| match s {
        Some(s) => (format!("{s} {text}"), rich.map(|r| { let mut t = RichText::plain(format!("{s} ")); t.append(&r); t })),
        None => (text, rich),
    };
    let (text, rich) = match label(&doc.title) {
        (t, None) => (crate::settings::display_title(&t), None),
        l => l,
    };
    let (text, rich) = lead(doc.icon.clone(), (text, rich));
    let mut out = vec![CatEntry { id: TITLE, text: text.into(), rich, w: (0., 0.), level: 1, h1: false, item: 0 }];
    out.extend(raw.into_iter().map(|(id, text, l, item)| {
        let (text, rich) = lead(orders.get(&id).map(|o| o.to_string()), label(text));
        CatEntry { id, text: text.into(), rich, w: (0., 0.), level: levels.iter().position(|x| *x == l).unwrap_or(0) + 1, h1: l == 1, item }
    }));
    out
}

thread_local! {
    /// Last pane size any editor was laid out at, so a newly opened document
    /// gets its margins right on the first frame.
    static PANE: Cell<Size<Pixels>> = const { Cell::new(size(px(1012.), px(736.))) };
    /// Rich labels' drawn widths by label, size and fonts, so typing measures
    /// only a formula row that changed.
    static RICH_W: RefCell<HashMap<(SharedString, bool, &'static str, u32), (f32, f32)>> = RefCell::default();
    /// Where a cut rich label ends, by label, weight, room and fonts (`rich_cut`).
    static RICH_CUT: RefCell<HashMap<(SharedString, bool, u32, &'static str, u32), usize>> = RefCell::default();
}

/// A rich label: the row's size and weight, inline formulas sized to the
/// text and kept in the 22px line (as captions), drawn only (`inert`).
fn rich_label(id: BlockId, text: &RichText, color: Hsla, strong: bool) -> super::text::RichTextElement {
    let mut spec = super::text::TextSpec::body();
    spec.size = if id == TITLE { 14. } else { 13. };
    spec.line_height = ROW_H - 8.;
    spec.wrap = false;
    spec.doc_font = false;
    spec.caption_math = true;
    spec.color = color;
    spec.weight = if strong { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
    super::text::RichTextElement {
        id,
        text: text.clone(),
        spec,
        align: Align::Left,
        placeholder: None,
        placeholder_color: None,
        placeholder_dx: 0.,
        selection: None,
        caret: None,
        caret_row_end: false,
        marked: None,
        cache: Default::default(),
        show_caret: false,
        block_caret: false,
        line_select: false,
        highlight: None,
        found: vec![],
        spelling: vec![],
        comments: vec![],
        eq_counter: 0,
        button_edit: None,
        scroll: None,
        fit_content: true,
        inert: true,
    }
}

/// Every rich label's drawn width, measured once per label, size and fonts
/// (`RICH_W`), so typing in a heading costs a lookup per formula row.
fn rich_widths(entries: &[CatEntry], window: &mut Window, cx: &mut App) -> Vec<(f32, f32)> {
    let fonts = (theme::ui_family(), crate::editor_theme::body_size().to_bits());
    RICH_W.with_borrow_mut(|known| {
        if known.len() > 512 {
            known.clear();
        }
        entries.iter().filter_map(|e| {
            let rich = e.rich.as_ref()?;
            Some(*known.entry((e.text.clone(), e.id == TITLE, fonts.0, fonts.1)).or_insert_with(|| {
                let mut w = |strong| {
                    let mut el = rich_label(e.id, rich, Theme::text(), strong).into_any_element();
                    f32::from(el.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx).width)
                };
                (w(false), w(true))
            }))
        }).collect()
    })
}

/// A rich label too wide for `avail`: as much of it as fits whole, then "…", so the cut falls between
/// characters (a formula stays whole or goes) rather than through one, as a plain row's ellipsis does.
fn rich_cut(e: &CatEntry, rich: &RichText, strong: bool, avail: f32, window: &mut Window, cx: &mut App) -> RichText {
    let fonts = (theme::ui_family(), crate::editor_theme::body_size().to_bits());
    let key = (e.text.clone(), strong, avail.to_bits(), fonts.0, fonts.1);
    let end = RICH_CUT.with_borrow(|known| known.get(&key).copied()).unwrap_or_else(|| {
        let with_dots = |end: usize| { let mut r = rich.slice(0..end); r.push("…", Marks::default()); r };
        let mut w = |end: usize| {
            let mut el = rich_label(e.id, &with_dots(end), Theme::text(), strong).into_any_element();
            f32::from(el.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx).width)
        };
        // the longest prefix that fits with its "…": widths grow with the prefix, so halve the boundaries
        let ends: Vec<usize> = rich.text.char_indices().map(|(i, _)| i).skip(1).collect();
        let (mut lo, mut hi) = (0, ends.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if w(ends[mid - 1]) <= avail { lo = mid } else { hi = mid - 1 }
        }
        let end = if lo == 0 { 0 } else { ends[lo - 1] };
        RICH_CUT.with_borrow_mut(|known| { if known.len() > 512 { known.clear() } known.insert(key, end); });
        end
    });
    let mut r = rich.slice(0..end);
    r.push("…", Marks::default());
    r
}

impl Editor {
    /// The text column's max width: a theme sets 标准 (max-width); 较宽 / 全宽 stay.
    pub(crate) fn column_max(&self) -> Option<f32> {
        #[cfg(all(feature = "devtools", any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        if crate::devtools::picture_parity_width() { return Some(crate::docshare::picture::CardSize::current().body_width()); }
        match self.page_width.unwrap_or_else(crate::settings::page_width) {
            crate::store::PageWidth::Standard => Some(crate::editor_theme::style().num("page.width")),
            w => w.max(),
        }
    }

    /// Pane size for this frame's layout (last frame's list viewport).
    pub(super) fn pane_size(&self) -> Size<Pixels> {
        let v = self.list.viewport_bounds().size;
        if v.width > px(0.) {
            PANE.with(|p| p.set(v));
            v
        } else {
            PANE.with(|p| p.get())
        }
    }

    /// Width of the text column.
    pub(crate) fn content_width(&self) -> f32 {
        self.layout.content
    }

    /// How far a wide page-level table may reach past the text column on
    /// each side: to the page's minimum margin, as in Feishu, but not over
    /// a pinned catalogue (nor nearer to it than that margin).
    pub(super) fn bleed(&self) -> (f32, f32) {
        let outline = match self.layout.cat { CatMode::Pinned(u) => u.min(RESPONSE_MAX), _ => 0. };
        let (l, r) = if self.layout.right { (0., outline) } else { (outline, 0.) };
        ((self.layout.ml - PAD - l).max(0.), (self.layout.mr - PAD - r).max(0.))
    }

    /// Recomputes the outline and the page margins for this frame.
    pub(super) fn update_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cat_generation != Some(self.core.generation) {
            self.cat_generation = Some(self.core.generation);
            self.cat_entries = Rc::new(entries(&self.core.doc));
        }
        // Formula rows: their drawn width, for the outline's width and the ellipsis.
        if self.cat_entries.iter().any(|e| e.rich.is_some()) {
            let ws = rich_widths(&self.cat_entries, window, cx);
            if self.cat_entries.iter().filter(|e| e.rich.is_some()).zip(&ws).any(|(e, w)| e.w != *w) {
                let entries = Rc::make_mut(&mut self.cat_entries);
                entries.iter_mut().filter(|e| e.rich.is_some()).zip(ws).for_each(|(e, w)| e.w = w);
                self.cat_width.0 = None;
            }
        }
        let key = (self.core.generation, theme::ui_family());
        if self.cat_width.0 != Some(key) {
            self.cat_width = (Some(key), self.measure_catalogue(window));
        }
        // 评论's column takes its room from the right of the page first.
        let column = if self.comment_column() { super::comments::COLUMN } else { 0. };
        let o = f32::from(self.pane_size().width) - column;
        // 外观 › 文档大纲 off, or 专注模式: as a document without headings, no outline and no button
        let p = crate::settings::prefs();
        let shown = !p.hide_outline && !self.focus_mode && !self.cat_entries.is_empty();
        let pinned = if crate::theme::compact(o) { self.cat_float } else { self.cat_pinned };
        self.layout = page_layout(o, self.column_max(), shown.then_some(self.cat_width.1), pinned, p.outline_right && column == 0.);
        self.layout.mr += column;
    }

    /// The outline's width with every row whole (semibold, as the current row
    /// is drawn), between `CAT_MIN` and `UNFOLD`, rounded up to `CAT_STEP`.
    fn measure_catalogue(&self, window: &mut Window) -> f32 {
        let mut style = window.text_style();
        style.font_family = theme::ui_family().into();
        style.font_weight = FontWeight::SEMIBOLD;
        let widest = self.cat_entries.iter().map(|e| {
            let size = if e.id == TITLE { 14. } else { 13. };
            let w = if e.rich.is_some() { e.w.1 } else {
                let runs = crate::editor_ui::ui_runs(&e.text, &TextStyle { font_size: px(size).into(), ..style.clone() }, &[], style.color);
                f32::from(window.text_system().shape_line(e.text.clone(), px(size), &runs, None).width)
            };
            INDENT * (e.level - 1) as f32 + w
        }).fold(0., f32::max);
        // the 4 inset, the 16 fold arrow, the list's 11 trailing, and 2 to spare the ellipsis
        cat_width(widest + 33.)
    }

    /// Scroll-spy: the last heading at most 90px below the viewport top. A
    /// caret move without scrolling selects the heading above the caret.
    /// Runs at paint time, once this frame's block bounds are known; returns
    /// whether the active row changed.
    pub(super) fn update_active(&mut self) -> bool {
        let before = self.cat_active;
        self.spy();
        self.cat_active != before
    }

    fn spy(&mut self) {
        let top = self.list.logical_scroll_top();
        let scroll = (top.item_ix, f32::from(top.offset_in_item).to_bits());
        let head = self.core.sel.head.block;
        let entries = self.cat_entries.clone();
        if entries.is_empty() {
            self.cat_active = None;
            return;
        }
        let scrolled = self.cat_seen.0 != scroll;
        let moved = self.cat_seen.1 != head;
        self.cat_seen = (scroll, head);
        // A clicked entry stays active through its jump (even when the page
        // can't scroll it up to the top).
        if let Some(id) = self.cat_jump
            && entries.iter().any(|e| e.id == id)
            && !moved
        {
            if self.reveal.is_none() {
                self.cat_jump = None;
            }
            return;
        }
        self.cat_jump = None;
        if moved && !scrolled {
            let at = self.item_of_block(head);
            self.cat_active = entries.iter().rev().find(|e| e.item <= at).map(|e| e.id);
        } else if scrolled || self.cat_active.is_none_or(|id| !entries.iter().any(|e| e.id == id)) {
            let view = self.list.viewport_bounds();
            let bounds = self.block_bounds.borrow();
            self.cat_active = entries
                .iter()
                .rev()
                .find(|e| {
                    e.id == TITLE
                        || e.item < top.item_ix
                        || bounds.get(&e.id).is_some_and(|b| b.top() - view.top() <= px(ACTIVE_LINE))
                })
                .map(|e| e.id);
        }
    }

    fn item_of_block(&self, id: BlockId) -> usize {
        self.item_of(id).unwrap_or(0)
    }

    /// A phone (`theme::compact`): the top bar's outline button, shown when
    /// the document has headings, and whether the outline is open.
    /// It has its own state, never saved: the document's pinned outline is the desktop's.
    pub fn outline(&self) -> Option<bool> { (!self.cat_entries.is_empty()).then_some(self.cat_float) }

    pub fn toggle_outline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cat_float = !self.cat_float;
        // Opened over the note: its keyboard, edit menu and handles step aside.
        if self.cat_float { self.step_aside(window, cx); }
        cx.notify();
    }

    /// Something opens over the note (a drawer, the outline): the keyboard
    /// goes with the focus, and with it the touch edit menu, the selection's
    /// handles and the format toolbar (all drawn only while focused).
    pub fn step_aside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.touch.menu = false;
        self.touch.handle = None;
        self.touch.format = false;
        if self.focus.is_focused(window) { window.blur(cx); }
        cx.notify();
    }

    pub(super) fn set_cat_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {

        self.cat_pinned = pinned;
        // The pointer is on the button: the block it last hovered loses its handle, which would
        // otherwise sit on the panel that now opens over it.
        self.hover = None;
        cx.emit(EditorEvent::Catalogue(pinned));
        cx.notify();
    }

    fn jump_to_heading(&mut self, id: BlockId, cx: &mut Context<Self>) {
        // A phone's outline floats over the text: it closes once used.
        if self.cat_float { self.cat_float = false; cx.notify(); }
        self.cat_active = Some(id);
        self.cat_jump = Some(id);
        if id == TITLE {
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        } else {
            self.core.unfold_to(id);
            if self.core.dirty {
                self.core.dirty = false;
                cx.emit(super::view::EditorEvent::Changed);
            }
            self.reveal = Some((super::render::Reveal::Block(id), 0));
        }
        cx.notify();
    }

    /// A `#heading` link: the outline's jump, with the caret at the heading.
    pub(super) fn go_to_heading(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.jump_to_heading(id, cx);
        self.core.sel = super::core::Selection::caret(super::core::Pos::new(id, 0));
    }

    pub(super) fn render_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mode = self.layout.cat;
        self.cat_rect.set(None);
        if mode == CatMode::None {
            return None;
        }
        // Touch: a tapped block's handle sits where the folded outline's
        // button does (the first paragraph on screen); the button steps aside
        // while it shows.
        if self.touch.on && mode == CatMode::Unpinned && self.handle_block().is_some() {
            return None;
        }
        let compact = crate::theme::compact(f32::from(self.pane_size().width));
        if compact { return Some(self.render_outline_drawer(window, cx)); }
        let floating = mode == CatMode::Forced;
        let pinned = self.cat_pinned;
        let right = self.layout.right;
        // where it is in the margin, as the panel floats out of it; on the right, mirrored
        let pin_x = px(if floating { 14. - FLOAT_X } else { 14. });
        let pin = crate::design::Button::ghost(SharedString::from(format!("cat-pin-{pinned}")))
            .sized(crate::design::ButtonSize::Xs)
            .absolute()
            .map(|b| if right { b.right(pin_x) } else { b.left(pin_x) })
            .top(px(10.))
            .child(icon(if pinned { "catalogue-collapse" } else { "catalogue-list" }, 16., crate::design::color::muted_foreground()))
            .tip_label(if pinned { crate::settings::text("收起目录") } else { crate::settings::text("展开目录") }.into(), TipSide::Above)
            .on_click(cx.listener(move |ed, _, _, cx| ed.set_cat_pinned(!pinned, cx)));

        let pane = self.pane_size();
        let list_w = match mode {
            CatMode::Pinned(u) => Some(u.min(RESPONSE_MAX) - 4.),
            CatMode::Forced => Some(self.cat_width.1.min(f32::from(pane.width) - 2. * FLOAT_X) - 4.),
            _ => None,
        };
        // Below the cover while it is in view, and below the top bar floating over the page with
        // its frosted fade (`header_overlap`): the button would be blurred under it, as the text is.
        let top = CAT_TOP + f32::from(self.header_overlap).max(self.core.doc.cover.as_ref().map_or(0., |_| {
            let at = self.list.logical_scroll_top();
            if at.item_ix == 0 { (super::cover::cover_height(window) - f32::from(at.offset_in_item)).max(0.) } else { 0. }
        }));
        let body = list_w.map(|w| self.catalogue_list(w, f32::from(pane.height) - top - PIN_H - 40., window, cx));
        let edge = px(if floating { FLOAT_X } else { 0. });
        Some(
            div()
                .id("catalogue")
                .absolute()
                .map(|d| if right { d.right(edge).when(!floating, |d| d.pr(px(BAR_LANE))) } else { d.left(edge) })
                .top(px(top))
                .pl(px(4.))
                .pt(px(PIN_H))
                .block_mouse_except_scroll()
                .cursor(CursorStyle::Arrow)
                .when(list_w.is_none(), |d| d.w(px(42.)).h(px(PIN_H)).pt_0())
                // Glass over the text: the popover's face, translucent, with its ring and drop, so
                // the list reads as a layer above the page, not as text over text.
                // Opaque (飞书's): text showing through at 5% read as text over text in the dark.
                // The ring at least one device pixel, which 0.5pt is not on a 1x screen.
                .when(floating, |d| {
                    let mut sh = crate::design::shadow::popover();
                    if let Some(r) = sh.first_mut() { r.spread_radius = r.spread_radius.max(px(1. / window.scale_factor())); }
                    let rect = self.cat_rect.clone();
                    d.bg(crate::design::color::popover()).rounded(px(crate::design::R)).shadow(sh)
                        .child(canvas(move |b, _, _| rect.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(!compact, |d| d.child(pin))
                .when(compact, |d| d.pt(px(8.)).bg(Theme::bg_body()).shadow(crate::design::shadow::popover()))
                .children(body)
                .into_any_element(),
        )
    }

    /// A phone's outline: a drawer from the right over the whole window, as
    /// the sidebar's is from the left; tapping the scrim or a heading closes it.
    fn render_outline_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let size = window.viewport_size();
        let (vw, vh) = (f32::from(size.width), f32::from(size.height));
        let insets = window.insets();
        let (top, bottom) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom));
        let w = (vw * 0.8).min(300.);
        let body = self.catalogue_list(w - 16., vh - top - bottom - 24. - 44., window, cx);
        deferred(anchored().position(point(px(0.), px(0.))).child(
            div().id("outline-drawer").relative().w(px(vw)).h(px(vh))
                .child(div().id("outline-scrim").absolute().inset_0().bg(crate::design::color::overlay()).occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(|ed, _, _, cx| { cx.stop_propagation(); ed.cat_float = false; cx.notify(); })))
                .child(div().id("outline-panel").absolute().top_0().right_0().h_full().w(px(w)).pt(px(top + 12.)).pb(px(bottom)).pl(px(8.))
                    .bg(Theme::bg_body()).shadow(crate::design::shadow::dialog()).occlude().cursor(CursorStyle::Arrow)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Named, as a panel is: 目录.
                    .child(div().h(px(44.)).pl(px(24.)).flex().items_center().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::text())
                        .child(crate::settings::tr("目录", "Outline")))
                    // Clipped under the header: a scrolled row doesn't show above it.
                    .child(div().overflow_hidden().child(body))),
        )).with_priority(3).into_any_element()
    }

    fn catalogue_list(&mut self, width: f32, max_h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Catalogue-only folding: hide everything deeper below a folded row.
        let entries = self.cat_entries.clone();
        let mut rows: Vec<(CatEntry, bool)> = vec![];
        let mut hide_below: Option<usize> = None;
        for (i, e) in entries.iter().enumerate() {
            if let Some(l) = hide_below {
                if e.level > l {
                    continue;
                }
                hide_below = None;
            }
            let parent = e.id != TITLE && entries.get(i + 1).is_some_and(|n| n.level > e.level);
            if parent && self.cat_collapsed.contains(&e.id) {
                hide_below = Some(e.level);
            }
            rows.push((e.clone(), parent));
        }
        let active = self.cat_active;
        if active != self.cat_shown_active {
            self.cat_shown_active = active;
            if let Some(ix) = rows.iter().position(|(e, _)| Some(e.id) == active) {
                self.cat_scroll.scroll_to_item(ix, ScrollStrategy::Top);
            }
        }
        let collapsed = self.cat_collapsed.clone();
        let mut style = window.text_style();
        style.font_family = theme::ui_family().into();
        let entity = cx.entity();
        let right = self.layout.right;
        let hover = self.cat_hover;
        let n = rows.len();
        let rows = Rc::new(rows);
        let h = (n as f32 * ROW_H + 22.).min(max_h.max(ROW_H));
        let scrolls = n as f32 * ROW_H + 22. > h;
        // a list that scrolls runs out to the side, its rows `room_for` clear of the shared scrollbar's lane
        let text_w = if scrolls { width - crate::design::scroll::room_for(0.) } else { width - 11. };
        let list = uniform_list("catalogue-list", n, move |range, window, cx| {
            range
                .map(|ix| {
                    let (e, parent) = &rows[ix];
                    let folded = collapsed.contains(&e.id);
                    let title = e.id == TITLE;
                    // Touch: an iOS list's density, body-size text centred in
                    // its 44pt row, the deeper levels a step smaller.
                    let touch = crate::design::touch();
                    let size = match (touch, title || e.level <= 2) { (true, true) => 17., (true, false) => 15., (false, _) => if title { 14. } else { 13. } };
                    let fold_w = if touch { 24. } else { 16. };
                    let indent = if touch { 16. } else { INDENT } * (e.level - 1) as f32;
                    let avail = text_w - indent - fold_w;
                    // The outline: quiet secondary rows, the current one in full text colour.
                    let on = Some(e.id) == active;
                    let strong = title || e.h1 || on;
                    let full_w = match &e.rich {
                        Some(_) => if strong { e.w.1 } else { e.w.0 },
                        None => {
                            let runs = crate::editor_ui::ui_runs(&e.text, &TextStyle { font_size: px(size).into(), ..style.clone() }, &[], style.color);
                            f32::from(window.text_system().shape_line(e.text.clone(), px(size), &runs, None).width)
                        }
                    };
                    let color = if on { Theme::text() } else { Theme::text_caption() };
                    let (id, ent, ent2) = (e.id, entity.clone(), entity.clone());
                    let group = SharedString::from(format!("cat-row-{ix}"));
                    let row = div()
                        .id(("cat-row", ix))
                        .group(group.clone())
                        .w(px(text_w))
                        .h(px(ROW_H))
                        .when(!touch, |d| d.pb(px(8.)))
                        .when(touch, |d| d.items_center())
                        .pl(px(indent))
                        .flex()
                        .cursor_control()
                        .child(
                            div()
                                .id(("cat-fold", ix))
                                .flex_none()
                                .w(px(fold_w))
                                .h(px(if touch { ROW_H } else { 22. }))
                                .when(!touch, |d| d.px(px(3.)).py(px(6.)))
                                .when(touch, |d| d.flex().items_center().justify_center())
                                // Touch has no hover: the triangles always show.
                                .when(*parent, |d| {
                                    d.child(
                                        div()
                                            .size(px(if touch { 12. } else { 10. }))
                                            .when(!folded && !touch, |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                                            .child(
                                                icon(if folded { "triangle-right" } else { "triangle-down" }, if touch { 12. } else { 10. }, Theme::icon())
                                                    .hover(|s| s.text_color(Theme::text())),
                                            ),
                                    )
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        ent2.update(cx, |ed, cx| {
                                            if !ed.cat_collapsed.remove(&id) {
                                                ed.cat_collapsed.insert(id);
                                            }
                                            cx.notify();
                                        });
                                    })
                                }),
                        )
                        .child(
                            div()
                                .id(("cat-label", ix))
                                .flex_1()
                                .min_w_0()
                                .h(px(22.))
                                .text_size(px(size))
                                .line_height(px(22.))
                                .when(strong, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .text_color(color)
                                .hover(|s| s.text_color(Theme::text()))
                                .whitespace_nowrap()
                                .map(|d| match &e.rich {
                                    None => d.overflow_hidden().text_ellipsis().child(ui_text(e.text.clone())),
                                    // A formula row: the label drawn rich, clipped, and an ellipsis when it is cut,
                                    // in the colour a plain row's hover gives it.
                                    Some(rich) => {
                                        let ent = entity.clone();
                                        let hot = if hover == Some(id) { Theme::text() } else { color };
                                        d.flex()
                                            .on_hover(move |h, _, cx| ent.update(cx, |ed, cx| {
                                                let next = if *h { Some(id) } else { ed.cat_hover.filter(|x| *x != id) };
                                                if ed.cat_hover != next {
                                                    ed.cat_hover = next;
                                                    cx.notify();
                                                }
                                            }))
                                            // clipped in a box 6 taller each way than the row, so a fraction, taller than
                                            // the 22pt line, is drawn whole into the gap between rows (GPUI's x-only
                                            // overflow still clips y at the bounds)
                                            .relative()
                                            .child(
                                                div().absolute().left_0().right_0().top(px(-6.)).h(px(34.)).flex().items_center().overflow_hidden()
                                                    .child(rich_label(id, &if full_w > avail { rich_cut(e, rich, strong, avail, window, cx) } else { rich.clone() }, hot, strong)),
                                            )
                                    }
                                }),
                        )
                        .on_click(move |_, _, cx| ent.update(cx, |ed, cx| ed.jump_to_heading(id, cx)));
                    if !touch && full_w > avail { row.tip_label(e.text.to_string(), if right { TipSide::Below } else { TipSide::Right }) } else { row }
                })
                .collect()
        })
        .track_scroll(&self.cat_scroll)
        .w(px(if scrolls { width } else { width - 11. }))
        .h(px(h))
        // A list that scrolls ends 44 below its last row: GPUI 0.2's
        // uniform_list counted the bottom padding twice.
        .pb(px(if scrolls { 44. } else { 22. }));
        // A list that scrolls keeps the wheel: the page under it stays put.
        let handle = self.cat_scroll.0.borrow().base_handle.clone();
        div().relative().w(px(width)).when(scrolls, |d| d.on_scroll(|_, _, cx| cx.stop_propagation())).child(list).child(self.cat_bar.render(&handle)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{CAT_MIN, CatMode, PageLayout, UNFOLD, cat_width, entries, page_layout};
    use crate::model::*;

    #[test]
    fn outline_labels_keep_inline_formulas() {
        let mut heading = RichText::plain("Energy ");
        heading.push(
            "\u{fffc}",
            Marks {
                inline: Some(Inline { kind: InlineKind::Equation("E=mc^2".into()), xml: "E=mc^2".into() }),
                ..Marks::default()
            },
        );
        heading.push(" flow", Marks::default());
        let mut doc = Document::default();
        doc.title = RichText::plain("Doc");
        doc.blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, heading)];
        let rows = entries(&doc);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].text, "Energy $E=mc^2$ flow");
        let rich = rows[1].rich.as_ref().unwrap();
        assert_eq!(rich.text, "Energy \u{fffc} flow");
        assert!(rich.runs.iter().any(|r| r.marks.inline.as_ref().and_then(Inline::equation) == Some("E=mc^2")));
        assert!(rows[0].rich.is_none());
    }

    #[test]
    fn kept_inline_objects_show_their_words() {
        let mut heading = RichText::plain("By ");
        heading.push(
            "\u{fffc}",
            Marks {
                inline: Some(Inline {
                    kind: InlineKind::Other { tag: "cite".into() },
                    xml: "<cite type=\"user\">R&amp;D <b>张三</b></cite>".into(),
                }),
                ..Marks::default()
            },
        );
        let mut doc = Document::default();
        doc.title = RichText::plain("Doc");
        doc.blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, heading)];
        let rows = entries(&doc);
        // Words only: a plain row, with its ellipsis and tooltip.
        assert_eq!(rows[1].text, "By R&D 张三");
        assert!(rows[1].rich.is_none());
    }

    #[test]
    fn a_plain_title_with_icon_and_spaces_stays_plain() {
        let mut doc = Document::default();
        doc.title = RichText::plain("  Doc  ");
        doc.icon = Some("📄".into());
        doc.blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, RichText::plain("Body"))];
        let rows = entries(&doc);
        assert_eq!(rows[0].text, "📄 Doc");
        assert!(rows[0].rich.is_none());
    }

    #[test]
    fn outline_fits_in_the_margin_without_moving_the_text() {
        // 标准 (820) in a wide pane: the margin holds a short outline, the column stays centred.
        let l = page_layout(1380., Some(820.), Some(140.), true, false);
        assert_eq!((l.ml, l.mr, l.cat), (280., 280., CatMode::Pinned(140.)));
        assert_eq!(page_layout(1380., Some(820.), Some(140.), false, false).ml, l.ml);
        // a long outline in the same pane floats instead of pushing the column
        let l = page_layout(1380., Some(820.), Some(236.5), true, false);
        assert_eq!((l.ml, l.mr, l.cat), (280., 280., CatMode::Forced));
    }

    #[test]
    fn narrow_panes_float_the_outline() {
        for o in [500., 800., 1000., 1150.] {
            let l = page_layout(o, Some(820.), Some(140.), true, false);
            assert_eq!(l.cat, CatMode::Forced, "{o}");
            assert_eq!(l, page_layout(o, Some(820.), Some(140.), false, false).with_cat(CatMode::Forced));
        }
    }

    #[test]
    fn the_column_never_jumps_while_resizing() {
        // A centred column's margins follow the pane alone, whatever the outline does.
        let mut o = 400.;
        while o < 2400. {
            for w in [CAT_MIN, 180., UNFOLD] {
                let (a, b) = (page_layout(o, Some(820.), Some(w), true, false), page_layout(o, Some(820.), None, true, false));
                assert_eq!((a.ml, a.mr), (b.ml, b.mr));
            }
            o += 0.5;
        }
    }

    #[test]
    fn scaled_displays_centre_the_column_with_a_fixed_outline() {
        // Windows at 125% / 150% / 175%: panes of fractional logical width. The column stays
        // centred and the outline keeps its own width, whatever share of the window that is.
        for scale in [1.25f32, 1.5, 1.75] {
            for phys in [1366., 1600., 1920., 2560., 3840.] {
                let o = phys / scale - 280.;
                for (max, w) in [(820., 140.), (1020., 236.5)] {
                    let l = page_layout(o, Some(max), Some(w), true, false);
                    assert!((l.ml - l.mr).abs() < 1e-3, "{scale} {phys}: {l:?}");
                    assert!(matches!(l.cat, CatMode::Pinned(x) if x == w) || l.cat == CatMode::Forced, "{scale} {phys}: {l:?}");
                }
            }
        }
    }

    #[test]
    fn full_width_narrows_for_the_outline_while_readable() {
        let l = page_layout(1200., None, Some(160.), true, false);
        assert_eq!((l.ml, l.mr, l.cat), (212., 66., CatMode::Pinned(160.)));
        assert_eq!(page_layout(700., None, Some(160.), true, false).cat, CatMode::Forced);
    }

    #[test]
    fn widths_round_up_within_bounds() {
        assert_eq!(cat_width(30.), CAT_MIN);
        assert_eq!(cat_width(90.), 100.);
        assert_eq!(cat_width(141.), 160.);
        assert_eq!(cat_width(400.), UNFOLD);
    }

    /// #518: on the right, a full-width column gives up its right margin instead; a centred one stays.
    #[test]
    fn the_outline_can_sit_on_the_right() {
        let l = page_layout(1200., None, Some(160.), true, true);
        assert_eq!((l.ml, l.mr, l.content, l.cat), (66., 212., 922., CatMode::Pinned(160.)));
        let (a, b) = (page_layout(1380., Some(820.), Some(140.), true, true), page_layout(1380., Some(820.), Some(140.), true, false));
        assert_eq!((a.ml, a.mr, a.cat, a.right), (b.ml, b.mr, b.cat, true));
    }

    impl PageLayout {
        fn with_cat(self, cat: CatMode) -> Self { PageLayout { cat, ..self } }
    }
}
