//! The document editor entity: state, keyboard and mouse handling, and the
//! platform input handler (typing / IME). Rendering lives in `render.rs` and
//! the floating panels in `overlays.rs`.

use super::core::{self, Core, Pos, Selection, TITLE};
use super::keymap as k;
use super::menus::{self, SlashKind};
use super::text::{LayoutCache, hit_test};
use crate::docxml;
use crate::theme;
use crate::input::{TextField, TextFieldEvent, clamp_range, from16, live_marked, to16};
use crate::model::*;
use crate::store::PageWidth;
use fdl_core::editor::json::{JsonFormat, JsonFormatError};
use gpui::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

/// How long a caret blinks after the last thing done at it (`Editor::restart_blink`).
const BLINK_FOR: Duration = Duration::from_secs(10);

pub enum EditorEvent {
    Changed,
    /// ⌘S: write to disk now instead of waiting for the autosave debounce.
    Save,
    /// Toolbar 更多 → 文档库内搜索: the search dialog with this query.
    Search(String),
    /// 展开目录 / 收起目录, remembered per document.
    Catalogue(bool),
    /// A 子页面列表 item or an @文档 link was clicked.
    OpenDoc(String),
    OpenRelative(String),
    /// An attachment Quiet edits itself (`local_files::opens_here`): in a window of its own.
    OpenFile(std::path::PathBuf),
    /// A 反向引用 line: that document, scrolled to its nth block.
    OpenDocAt(String, usize),
    /// The reference list's close button.
    HideRefs,
    /// Switch to 阅读模式 (true) / 编辑模式 (false), e.g. "E" while reading.
    Mode(bool),
    /// 选择要展示的文档信息 / 隐藏文档信息 changed the info row.
    Info(crate::store::InfoRow),
    /// A 创建副本 button was clicked.
    Duplicate,
    /// A standalone 画板 was closed (退出 / Esc): go back to where it is.
    Leave,
    /// Esc while 版本历史 is open: back to the live document, then close.
    HistoryEscape,
    /// Esc in 专注模式 with nothing else to cancel: leave it.
    FocusEscape,
    /// A 数据库 made, trashed or restored a note for a 笔记 cell: the library's lists are read again.
    LibraryChanged,
    /// A note edited in a 数据库's record panel was saved: its row follows.
    NoteSaved(Box<crate::table::NoteSaved>),
    /// A pick on a cloud sync conflict bar: the record it settles and what to keep.
    CloudPick(std::path::PathBuf, crate::cloud::Keep),
}

/// A child page shown by 子页面列表 blocks.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct SubPage {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
}

/// Open slash menu: `trigger` is the byte offset of `/` (or `、`), `start`
/// the offset right after it; the query is `text[start..caret]`.
#[derive(Clone, Debug)]
pub struct Slash {
    pub block: BlockId,
    pub trigger: usize,
    pub start: usize,
    pub selected: usize,
    /// → on 表格 or 分栏 opened its size picker (the "+" panel shows it on hover; here Enter
    /// inserts the default and → asks for a size).
    pub pick: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlockSub {
    Indent,
    Color,
    /// 在下方添加: the insert panel, with its highlighted item.
    Add(usize),
}

/// Where a right-click landed: which menu it opens. A right-click inside the
/// selection keeps it, anywhere else moves the caret first (see
/// `Editor::on_right_click`), so the menu always describes what it will act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CtxKind {
    /// Text with a selection (or blocks selected as a whole).
    Selection,
    /// A caret in text: paste, insert and turn into.
    Caret,
    /// A caret in the title: paste and insert; the title is no block to
    /// turn, align or move.
    Title,
    /// A read-only page: copy what is selected (`sel`), or select all.
    ReadOnly { sel: bool },
    /// A table cell, by slot. Right-clicking does not select the cell.
    Cell { block: BlockId, row: usize, col: usize },
}

/// An open submenu of the right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtxSub {
    Insert,
    Turn,
    Align,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    /// "+" on an empty line: slash items without a trigger.
    Add { block: BlockId, selected: usize },
    /// Right-click; `pos` is the page-local point the menu hangs from.
    Ctx { pos: Point<Pixels>, kind: CtxKind, sub: Option<CtxSub> },
    /// Handle click.
    Block { block: BlockId, sub: Option<BlockSub> },
    /// Toolbar dropdowns.
    TurnInto,
    OrderedNumber { block: BlockId, pos: Point<Pixels>, edit: bool, depth: usize },
    Align,
    Color,
    /// Link panel; `range` is empty when inserting a new link, `only_link`
    /// asks for the URL of a selection.
    Link { block: BlockId, range: Range<usize>, only_link: bool },
    /// Toolbar 更多.
    TbMore,
    Lang { block: BlockId, selected: usize },
    CalloutColor { block: BlockId, section: usize },
    /// Emoji picker; `selected` is the highlighted search result.
    Emoji { target: super::emoji_picker::EmojiTarget, selected: usize },
    /// Table toolbar: 单元格背景颜色.
    CellBg,
    /// The LaTeX editor of the equation at `offset`.
    Equation { block: BlockId, offset: usize },
    /// 编辑封面 and its 选择图片 panel (官方图库 / 本地上传).
    CoverEdit,
    CoverPick { upload: bool },
    /// A click on the 文档信息 row: 选择要展示的文档信息, 隐藏文档信息.
    Info,
    /// 按钮设置 of the button at `offset`.
    Button { block: BlockId, offset: usize },
    /// The 日期提醒 at `offset`.
    Reminder { block: BlockId, offset: usize },
    /// 属性: the menu of the property named `key`.
    Prop { key: String },
    /// A date 属性's calendar (shadcn's DatePicker), the month it shows.
    PropDate { key: String, month: (i64, u32) },
}

pub type BoundsMap = Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScrollIntent { RevealCaret, PreserveViewport }

/// Feishu's 框选: a drag that starts in the page's margin draws a box and selects the blocks it spans.
#[derive(Clone, Copy)]
pub(super) struct Marquee {
    /// Where it was pressed, and the page's scroll then (the box's corner moves with the page).
    pub from: Point<Pixels>,
    pub scroll: Pixels,
    /// The block nearest the press: the selection's anchor.
    pub anchor: BlockId,
    /// Past the few points a click may wander: drawing.
    pub on: bool,
    pub at: Point<Pixels>,
}

pub struct Editor {
    pub core: Core,
    pub focus: FocusHandle,
    pub cache: LayoutCache,
    /// Window bounds of every rendered block wrapper (last frame).
    pub block_bounds: BoundsMap,
    /// 分栏 drawn side by side (set as each grid is laid out, before its columns): their
    /// columns after the first take the narrow handle.
    pub grids_across: std::cell::RefCell<std::collections::HashSet<BlockId>>,
    /// The page is virtualized: one list item per visible top-level block
    /// (plus the title header and the click area below), so only what is on
    /// screen is laid out and painted.
    pub list: ListState,
    pub(super) items: Vec<super::render::Item>,
    /// Per-item change keys of the last frame, diffed to re-measure only the
    /// items that changed.
    pub(super) item_keys: Vec<u64>,
    /// Everything `item_keys` was built from, hashed (`sync_items`).
    pub(super) items_key: Option<u64>,
    /// Scroll request applied once this frame's layout is known.
    pub(super) reveal: Option<(super::render::Reveal, u8)>,
    pub(super) frame: super::render::Frame,
    /// Wrapped rows per hard line of code blocks (last frame).
    pub(super) code_rows: HashMap<BlockId, Vec<usize>>,
    /// Slash / "+" menu list (keyboard selection is kept in view).
    pub slash_scroll: ScrollHandle,
    /// The slash menu's scrollbar: when the list last scrolled (or opened) and the offset then.
    pub slash_bar: std::rc::Rc<crate::design::ScrollBar>,
    /// Sideways scroll of each unwrapped code block, and its scrollbar.
    pub code_hscroll: RefCell<HashMap<BlockId, (ScrollHandle, Rc<super::scrollbar::Scrollbar>)>>,
    pub mention_scroll: ScrollHandle,
    pub links: super::links::Links,
    pub mention: Option<super::links::Mention>,
    /// Window origin of the editor (last frame); overlays are placed relative
    /// to it.
    pub content_origin: Rc<Cell<Point<Pixels>>>,
    /// Last-frame layout lookups the overlays were positioned from.
    pub probes: RefCell<Vec<(super::overlays::Probe, Option<Bounds<Pixels>>)>>,
    pub marked: Option<(BlockId, Range<usize>)>,
    pub dragging: bool,
    /// A press beside the text column (`beside_column`): its drag selects blocks (`marquee_to`).
    pub(super) marquee: Option<Marquee>,
    /// A touch long press selected a word and its drag extends the selection (iOS).
    pub(super) long_press: bool,
    /// Touch mode: selection handles, the edit menu, a tap's block handle (`touch.rs`).
    pub(super) touch: super::touch::Touch,
    /// Text drag: the pointer's last position and when the page last scrolled
    /// under it (`text_autoscroll`).
    drag_at: Option<Point<Pixels>>,
    drag_scrolled: Option<web_time::Instant>,
    /// The window was active when the page first scrolled under the drag.
    drag_active: Option<bool>,
    /// A press in the gap between blocks, for `gap_release`.
    pub gap_press: Option<Point<Pixels>>,
    pub hover: Option<BlockId>,
    /// The hovered block's top has scrolled out of the page viewport (last frame).
    pub hover_clipped: bool,
    /// An edit since the pointer last moved: the hover handle hides until it moves.
    pub typing: bool,
    /// Blocks that can show the hover handle (set during render).
    pub handle_targets: Vec<BlockId>,
    /// Painted bounds of the callout bar and its colour panel (last frame).
    pub callout_zone: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    pub caret_visible: bool,
    blink: Option<Task<()>>,
    pub goal_x: Option<Pixels>,
    /// The caret was placed on a wrap boundary from the row above: draw it at
    /// that row's end instead of the next row's start (same text offset).
    pub(super) caret_row_end: Option<(BlockId, usize)>,
    pub slash: Option<Slash>,
    pub menu: Option<Menu>,
    pub menu_hovered: bool,
    /// Toolbar suppressed after typing / Esc until the selection changes.
    pub toolbar_hidden: bool,
    /// The window is in 专注模式: Esc with nothing else to cancel leaves it (`EditorEvent::FocusEscape`).
    pub focus_mode: bool,
    /// Typing hides the mouse pointer until it moves, as browsers do, so the
    /// I-beam left where the user clicked doesn't sit on top of the new text.
    pub pointer_hidden: bool,
    pub autoscroll: bool,
    /// 打字机模式's glide toward the middle (丰富 motion): when the last step
    /// ran, where the page stood before it and for how many frames it hasn't
    /// moved (`apply_reveal`).
    pub(super) glide: Option<(web_time::Instant, Pixels, u8)>,
    /// The space below the last block this frame (`below_height`).
    pub(super) below_h: f32,
    /// 放大 / 缩小's percentage and when it was shown (`zoom_badge_el`).
    pub(super) zoom_badge: Option<(u32, web_time::Instant)>,
    /// A pinch towards the next 放大 / 缩小 step (`zoom_gesture`): a part of one step.
    pub(super) zoom_acc: f32,
    /// 段落聚焦: the rows kept clear this frame, and the ones before with when
    /// that changed while the fade runs (`sync_lit`).
    pub(super) lit: Option<(usize, usize)>,
    pub(super) lit_fade: Option<((usize, usize), web_time::Instant)>,
    /// 打字机模式: the caret's line was last brought to the middle (a wheel or a
    /// click puts it elsewhere); the page's size last frame; a resize asks for
    /// the line back without a glide.
    pub(super) tw_centred: bool,
    pub(super) tw_size: Option<Size<Pixels>>,
    pub(super) tw_snap: bool,
    /// Last applied (text color, background) from the color panel.
    pub last_color: (Option<ColorName>, Option<ColorName>),
    pub last_lang: String,
    pub link_field: Entity<TextField>,
    pub link_text_field: Entity<TextField>,
    pub(super) link_ui: super::link::LinkUi,
    pub eq_field: Entity<TextField>,
    pub number_field: Entity<TextField>,
    pub lang_field: Entity<TextField>,
    pub emoji_field: Entity<TextField>,
    pub emoji_scroll: ScrollHandle,
    pub emoji_bar: std::rc::Rc<crate::design::ScrollBar>,
    /// The emoji search box was clicked or typed into (draws its focus ring).
    pub emoji_search_active: bool,
    pub(super) cover_ui: super::cover::CoverUi,
    /// 属性 panel under the title (`props.rs`).
    pub(super) props_ui: super::props::PropsUi,
    pub find: Option<super::find::Find>,
    pub(crate) header_overlap: Pixels,
    pub find_field: Entity<TextField>,
    /// 评论: the column, the selected thread, the cards' inputs (`comments.rs`).
    pub cm: super::comments::CommentUi,
    pub replace_field: Entity<TextField>,
    /// 页宽设置 of this document.
    /// The document's own 页宽; `None` follows 设置 › 外观 › 默认页宽.
    pub page_width: Option<PageWidth>,
    /// Side margins and catalogue state for this frame's pane width.
    pub(super) layout: super::catalogue::PageLayout,
    /// 文档目录 pinned open (per document).
    pub cat_pinned: bool,
    /// A phone's outline, opened from the top bar over the text (not saved).
    pub cat_float: bool,
    /// Child pages of the open document (kept current by the workspace).
    pub sub_pages: Vec<SubPage>,
    pub(super) cat_entries: Rc<Vec<super::catalogue::CatEntry>>,
    /// The `core.generation` `cat_entries` was built from.
    pub(super) cat_generation: Option<u64>,
    /// The outline's measured width, and the generation and UI font it was measured for.
    pub(super) cat_width: (Option<(u64, &'static str)>, f32),
    /// The outline row with a formula under the pointer: its rich label takes the hover colour.
    pub(super) cat_hover: Option<BlockId>,
    /// Where the outline floating over the text was drawn last frame (window coords): no block
    /// handle shows under it, and the pointer over it hovers no block.
    pub(super) cat_rect: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Headings folded in the catalogue only.
    pub(super) cat_collapsed: std::collections::HashSet<BlockId>,
    pub(super) cat_active: Option<BlockId>,
    /// Active row the catalogue list was last scrolled to.
    pub(super) cat_shown_active: Option<BlockId>,
    /// Page scroll position and caret block of the last frame.
    pub(super) cat_seen: ((usize, u32), BlockId),
    /// Heading just clicked in the catalogue.
    pub(super) cat_jump: Option<BlockId>,
    pub(super) cat_scroll: UniformListScrollHandle,
    /// The outline's scrollbar (the shared one).
    pub(super) cat_bar: Rc<crate::design::ScrollBar>,
    pub(super) scrollbar: Rc<super::scrollbar::Scrollbar>,
    /// Column-gap hover: (grid, gap index, over the 新增分栏 circle).
    pub(super) gap_hover: Option<(BlockId, usize, bool)>,
    pub(super) col_drag: Option<super::grid::ColDrag>,
    /// Blocks moved by their handle.
    pub(super) block_drag: Option<super::drag::BlockDrag>,
    /// Blocks sliding aside for dragged blocks and gliding in once dropped.
    pub(super) drag_fx: RefCell<super::drag::DragFx>,
    /// The first and last top-level blocks the page drew rows of this frame.
    pub(super) rendered_top: Cell<Option<(usize, usize)>>,
    /// Blocks just dropped, flashing since.
    pub(super) drop_flash: Option<(Vec<BlockId>, web_time::Instant)>,
    /// The fold arrow turning after a click: block → start.
    pub(super) fold_anim: Option<(BlockId, web_time::Instant)>,
    /// 放大 / 缩小 gliding to its size (`tick_zoom`).
    pub(super) zoom_anim: Option<super::render::ZoomAnim>,
    /// Column widths easing to the document's after a column was added:
    /// grid → (widths before, start).
    pub(super) col_anim: HashMap<BlockId, (Vec<f32>, web_time::Instant)>,
    /// Table chrome: insert-point hover, bar / resize drags, bar geometry.
    pub(super) tables: super::table::TableUi,
    /// Name / description fields of code blocks and images (`caption.rs`).
    pub(super) captions: HashMap<BlockId, (Entity<TextField>, Vec<Subscription>)>,
    /// The caption field holding focus this frame: it shows its source while
    /// the other captions render their inline formulas.
    pub(super) caption_editing: Option<BlockId>,
    /// Code blocks' language buttons, window bounds as last drawn: the language menu hangs from them.
    pub(super) lang_btns: Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    pub(super) img: super::image::ImageUi,
    pub(super) cd: super::countdown::CdUi,
    pub(super) boards: super::board::BoardUi,
    pub(super) datatables: super::datatable::DataTablesUi,
    /// A standalone 数据库 (`.sqlite`): its table fills the pane.
    pub table_file: bool,
    pub(super) btn: super::button::BtnUi,
    pub(super) rm: super::reminder::RmUi,
    pub(super) file: super::file::FileUi,
    /// Numbers of auto-numbered headings, refreshed each frame.
    pub(super) heading_orders: rustc_hash::FxHashMap<BlockId, String>,
    /// (rows, cols) under the pointer in the "+" panel's table / column size picker.
    pub(super) size_pick: (usize, usize),
    pub modified: u64,
    pub created: u64,
    /// 阅读模式 (`reading.rs`), and the document as it was when it began.
    pub read_only: bool,
    /// A Markdown file: only what Markdown can hold is offered (no colors,
    /// alignment, callouts, columns, add-on blocks, icon or cover).
    pub markdown: bool,
    /// A standalone 画板 (`.excalidraw`): its one board is open over the
    /// window, and leaving it leaves the file.
    pub board_file: bool,
    pub(super) ro_doc: Option<crate::model::Document>,
    /// 版本历史 preview: this snapshot is not the live document. Only the
    /// hint text differs from 阅读模式.
    pub preview: bool,
    /// The 版本历史 drawer is open: Esc closes it (the window's capture
    /// handler never sees Esc — the editor's key binding takes it first).
    pub history_drawer: bool,
    /// Blocks this snapshot added or rewrote, tinted while 显示改动 is on.
    pub diff_marks: Option<std::collections::HashMap<BlockId, fdl_core::changes::Change>>,
    /// Cloud sync's conflict bars over this document (`cloud::ui::conflict`), which show the other
    /// side, and where each sits as last placed (`cloud_place`).
    pub cloud_bars: Vec<crate::cloud::ui::conflict::Bar>,
    pub cloud_open: std::collections::HashSet<usize>,
    pub(super) cloud_place: CloudPlace,
    /// The 文档信息 row under the title.
    pub info: crate::store::InfoRow,
    /// Where that row was drawn: its menu hangs off it.
    pub(super) info_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// 阅读位置: where to put the page once this document's rows are laid out
    /// (item index, offset in item). Applied by the next render, then dropped.
    pub restore_top: Option<(usize, f32)>,
    /// Vim 编辑模式 (设置 › 编辑): its mode, pending keys and register (src/editor/vim.rs).
    pub(super) vim: fdl_core::editor::vim::VimState,
    /// 拼写和语法检查: what was found per paragraph, what waits to be checked (editor/proof.rs).
    pub(super) spell: super::proof::SpellState,
    /// Vim's which-key card is up: a pending key held past `vim::WHICH_KEY_DELAY` (the timer);
    /// and whether the window was active at the last frame (a window going to the back takes the card).
    pub(super) which_key: (bool, Option<Task<()>>, bool),
    _subs: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for Editor {}

/// Where the conflict bars sit: over (or, `true`, under) a block, or over the title; worked out
/// again when the document or the bars change (the key).
#[derive(Default)]
pub struct CloudPlace { pub key: Option<(u64, u64)>, pub at: rustc_hash::FxHashMap<BlockId, Vec<(usize, bool)>>, pub head: Vec<usize>, pub bars: u64 }

impl Editor {
    /// New conflict bars for this document (none: they all go).
    pub fn set_cloud_bars(&mut self, bars: Vec<crate::cloud::ui::conflict::Bar>, cx: &mut Context<Self>) {
        if bars == self.cloud_bars { return }
        self.cloud_bars = bars;
        self.cloud_open.clear();
        self.cloud_place.bars = self.cloud_place.bars.wrapping_add(1);
        cx.notify();
    }

    /// Place the bars on the document as it is now (`sync_items`); returns a value that changes
    /// whenever any bar moves, appears or opens, so the rows round them re-measure.
    pub(super) fn place_cloud_bars(&mut self) -> u64 {
        let open: u64 = self.cloud_open.iter().map(|i| 1u64 << (i % 64)).fold(0, |a, b| a ^ b);
        let key = (self.core.generation, self.cloud_place.bars);
        if self.cloud_place.key != Some(key) {
            self.cloud_place.key = Some(key);
            self.cloud_place.at.clear();
            self.cloud_place.head.clear();
            for (i, b) in self.cloud_bars.iter().enumerate() {
                match crate::cloud::ui::conflict::locate(&self.core.doc, &b.place) {
                    Some((id, after)) => self.cloud_place.at.entry(id).or_default().push((i, after)),
                    None => self.cloud_place.head.push(i),
                }
            }
        }
        if self.cloud_bars.is_empty() { 0 } else { self.cloud_place.bars.wrapping_mul(31) ^ open.wrapping_mul(0x9E37_79B9) ^ 1 }
    }

    /// The bars over (`after` false) or under block `id`, or over the title (`id` None).
    pub(super) fn cloud_bars_el(&self, id: Option<BlockId>, after: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.cloud_bars.is_empty() || self.preview { return None }
        let list: Vec<usize> = match id {
            Some(id) => self.cloud_place.at.get(&id)?.iter().filter(|(_, a)| *a == after).map(|(i, _)| *i).collect(),
            None => self.cloud_place.head.clone(),
        };
        if list.is_empty() { return None }
        let can_edit = true;
        let mut col = div().w_full().flex().flex_col();
        for i in list {
            let bar = &self.cloud_bars[i];
            let record = bar.record.clone();
            let pick = cx.listener(move |_: &mut Editor, keep: &crate::cloud::Keep, _, cx| cx.emit(EditorEvent::CloudPick(record.clone(), *keep)));
            let fold = cx.listener(move |e: &mut Editor, _: &(), _, cx| { if !e.cloud_open.remove(&i) { e.cloud_open.insert(i); } cx.notify(); });
            col = col.child(crate::cloud::ui::conflict::bar_el(format!("cloud-bar-{}-{i}", cx.entity_id()), bar, self.cloud_open.contains(&i), can_edit,
                move |keep, window, cx| pick(&keep, window, cx), move |window, cx| fold(&(), window, cx)));
        }
        Some(col.into_any_element())
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}


fn looks_like_url(q: &str) -> bool {
    q.contains("://") || q.starts_with("www.") || (q.contains('@') && q.contains('.'))
}

impl Editor {
    pub fn new(doc: Document, modified: u64, page_width: Option<PageWidth>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let link_field = cx.new(|cx| {
            let mut f = TextField::new("粘贴或输入链接", cx);
            f.tab_events = true;
            f
        });
        let link_text_field = cx.new(|cx| {
            let mut f = TextField::new("输入文本", cx);
            f.tab_events = true;
            f
        });
        let lang_field = cx.new(|cx| TextField::new("搜索", cx));
        let emoji_field = cx.new(|cx| {
            let mut f = TextField::new("搜索", cx);
            f.size = 16.;
            f.line_height = 24.;
            f
        });
        let find_field = cx.new(|cx| TextField::new("在文档内查找", cx));
        let replace_field = cx.new(|cx| TextField::new("请输入文字", cx));
        let number_field = cx.new(|cx| TextField::new("编号", cx));
        let eq_field = cx.new(|cx| {
            let mut f = TextField::new("请输入公式", cx);
            f.multiline = true;
            f.wrap = true;
            f.mono = true;
            f.max_len = Some(10000);
            f.placeholder_color = theme::ta(0xbb, 0xbf, 0xc4, 1.);
            f
        });
        let focus = cx.focus_handle().tab_stop(true);
        let mut subs = vec![
            // the caret blinks only while it is focused in the front window (`restart_blink`)
            cx.on_focus(&focus, window, |e, window, cx| e.restart_blink(window, cx)),
            cx.observe_window_activation(window, |e, window, cx| { e.restart_blink(window, cx); cx.notify(); }),
            cx.subscribe_in(&number_field, window, |this, _, ev: &TextFieldEvent, window, cx| {
                if !matches!(this.menu, Some(Menu::OrderedNumber { edit: true, .. })) { return }
                match ev {
                    TextFieldEvent::Submit => this.submit_ordered_number(window, cx),
                    TextFieldEvent::Cancel => this.close_menu_focus(window, cx),
                    _ => cx.notify(),
                }
            }),
            cx.subscribe_in(&find_field, window, |this, _, ev: &TextFieldEvent, window, cx| this.on_find_event(ev, window, cx)),
            cx.subscribe_in(&replace_field, window, |this, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Cancel => this.close_find(window, cx),
                _ => cx.notify(),
            }),
            cx.subscribe_in(&link_field, window, |this, _, ev: &TextFieldEvent, window, cx| this.on_link_field(ev, false, window, cx)),
            cx.subscribe_in(&link_text_field, window, |this, _, ev: &TextFieldEvent, window, cx| this.on_link_field(ev, true, window, cx)),
            cx.subscribe_in(&eq_field, window, |this, field, ev: &TextFieldEvent, window, cx| {
                let Some(Menu::Equation { block, offset }) = this.menu.clone() else { return };
                match ev {
                    TextFieldEvent::Changed => {
                        let (src, at_end) = { let f = field.read(cx); (f.text.clone(), f.caret() == f.text.len()) };
                        this.core.set_equation_source(Pos::new(block, offset), &src);
                        // typing or pasting at the end of a long source keeps it in sight (#516)
                        if at_end { crate::design::scroll::handle("equation-input").scroll_to_bottom(); }
                        this.changed(window, cx);
                    }
                    TextFieldEvent::Cancel | TextFieldEvent::RightEdge => this.close_equation_editor(true, window, cx),
                    TextFieldEvent::LeftEdge => this.close_equation_editor(false, window, cx),
                    _ => {}
                }
            }),
            cx.subscribe_in(&emoji_field, window, |this, _, ev: &TextFieldEvent, window, cx| this.on_emoji_field(ev, window, cx)),
            cx.subscribe_in(&lang_field, window, |this, _, ev: &TextFieldEvent, window, cx| {
                let Some(Menu::Lang { block, selected }) = this.menu.clone() else { return };
                let n = menus::filter_languages(&this.lang_field.read(cx).query()).len();
                match ev {
                    TextFieldEvent::Changed => this.menu = Some(Menu::Lang { block, selected: 0 }),
                    TextFieldEvent::Up if n > 0 => {
                        this.menu = Some(Menu::Lang { block, selected: (selected + n - 1) % n })
                    }
                    TextFieldEvent::Down if n > 0 => this.menu = Some(Menu::Lang { block, selected: (selected + 1) % n }),
                    TextFieldEvent::Submit => {
                        if let Some(l) = menus::filter_languages(&this.lang_field.read(cx).query()).get(selected) {
                            this.set_lang(block, l, window, cx);
                        }
                        return;
                    }
                    TextFieldEvent::Cancel => return this.close_menu_focus(window, cx),
                    _ => {}
                }
                cx.notify();
            }),
        ];
        let (cd, cd_subs) = super::countdown::CdUi::new(window, cx);
        subs.extend(cd_subs);
        let (btn, btn_subs) = super::button::BtnUi::new(window, cx);
        subs.extend(btn_subs);
        let (rm, rm_subs) = super::reminder::RmUi::new(window, cx);
        subs.extend(rm_subs);
        let (cm, cm_subs) = super::comments::CommentUi::new(window, cx);
        subs.extend(cm_subs);
        let mut e = Editor {
            core: Core::new(doc),
            focus: focus.clone(),
            cache: Default::default(),
            block_bounds: Default::default(),
            grids_across: Default::default(),
            list: ListState::new(0, ListAlignment::Top, px(super::scrollbar::OVERDRAW)),
            items: vec![],
            item_keys: vec![],
            items_key: None,
            reveal: None,
            frame: Default::default(),
            code_rows: HashMap::new(),
            slash_scroll: ScrollHandle::new(),
            slash_bar: std::rc::Rc::new(crate::design::ScrollBar::rounded(crate::design::geo().menu_r)),
            code_hscroll: Default::default(),
            mention_scroll: ScrollHandle::new(),
            links: Default::default(),
            mention: None,
            content_origin: Rc::new(Cell::new(Point::default())),
            probes: RefCell::new(vec![]),
            marked: None,
            dragging: false,
            marquee: None,
            long_press: false,
            touch: Default::default(),
            drag_at: None,
            drag_scrolled: None,
            drag_active: None,
            gap_press: None,
            hover: None,
            hover_clipped: false,
            typing: false,
            handle_targets: vec![],
            callout_zone: Rc::default(),
            caret_visible: true,
            blink: None,
            goal_x: None,
            caret_row_end: None,
            slash: None,
            menu: None,
            menu_hovered: false,
            toolbar_hidden: false,
            focus_mode: false,
            pointer_hidden: false,
            autoscroll: false,
            glide: None,
            below_h: 200.,
            zoom_badge: None,
            zoom_acc: 0.,
            lit: None,
            lit_fade: None,
            tw_centred: false,
            tw_size: None,
            tw_snap: false,
            last_color: (None, Some(ColorName("light-yellow".into()))),
            last_lang: "Plain Text".into(),
            link_field,
            link_text_field,
            link_ui: Default::default(),
            eq_field,
            number_field,
            lang_field,
            emoji_field,
            emoji_scroll: ScrollHandle::new(),
            emoji_bar: std::rc::Rc::new(crate::design::ScrollBar::rounded(0.)),
            emoji_search_active: false,
            cover_ui: super::cover::CoverUi::new(),
            props_ui: Default::default(),
            find: None,
            header_overlap: px(0.),
            find_field,
            replace_field,
            page_width,
            layout: Default::default(),
            cat_pinned: false,
            cat_float: false,
            sub_pages: vec![],
            cat_entries: Rc::default(),
            cat_generation: None,
            cat_width: (None, 0.),
            cat_hover: None,
            cat_rect: Rc::default(),
            cat_collapsed: Default::default(),
            cat_active: None,
            cat_shown_active: None,
            // An impossible scroll position: the first frame picks the
            // active heading from the viewport, not from the caret.
            cat_seen: ((usize::MAX, 0), TITLE),
            cat_jump: None,
            cat_scroll: UniformListScrollHandle::new(),
            cat_bar: Default::default(),
            scrollbar: Rc::default(),
            gap_hover: None,
            col_drag: None,
            block_drag: None,
            drag_fx: Default::default(),
            rendered_top: Cell::new(None),
            drop_flash: None,
            fold_anim: None,
            zoom_anim: None,
            col_anim: HashMap::default(),
            tables: Default::default(),
            captions: HashMap::new(),
            caption_editing: None,
            lang_btns: Rc::default(),
            img: super::image::ImageUi::new(window.window_handle(), cx),
            file: super::file::FileUi::new(),
            heading_orders: Default::default(),
            size_pick: (0, 0),
            modified,
            created: modified,
            read_only: false,
            markdown: false,
            board_file: false,
            ro_doc: None,
            preview: false,
            history_drawer: false,
            diff_marks: None,
            cloud_bars: vec![],
            cloud_open: Default::default(),
            cloud_place: Default::default(),
            info: Default::default(),
            info_bounds: Default::default(),
            restore_top: None,
            cd,
            boards: Default::default(),
            datatables: Default::default(),
            table_file: false,
            btn,
            rm,
            cm,
            vim: Default::default(),
            spell: Default::default(),
            which_key: (false, None, false),
            _subs: subs,
        };
        e.cat_seen.1 = e.core.sel.head.block;
        e.restart_blink(window, cx);
        e
    }

    // ---- bookkeeping

    /// 阅读位置: the top row and how far into it the page sits. `None` at the
    /// very top, so a document that was never scrolled keeps no entry.
    pub fn scroll_top(&self) -> Option<(usize, f32)> {
        let top = self.list.logical_scroll_top();
        (top.item_ix > 0 || top.offset_in_item > px(0.)).then(|| (top.item_ix, f32::from(top.offset_in_item)))
    }

    pub fn restart_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.caret_visible = true;
        // Screenshot comparisons need a steady caret.
        if std::env::var_os("FDL_NOBLINK").is_some() {
            self.blink = None;
            return;
        }
        // #497: only a caret the user is typing at blinks, in the focused editor of the front
        // window, and only for BLINK_FOR after the last keystroke, click or caret move (GTK's
        // cursor-blink-timeout; Windows stops a caret after 5 s). Then, and anywhere else, it
        // stays still and no timer runs: each blink draws the window and wakes the app twice a
        // second. Typing, a click, focus or the window coming back starts it again.
        if !self.blinks(window) {
            self.blink = None;
            return;
        }
        let since = web_time::Instant::now();
        self.blink = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let go_on = this.update_in(cx, |e, window, cx| {
                    let on = e.blinks(window) && since.elapsed() < BLINK_FOR;
                    e.caret_visible = !e.caret_visible || !on;
                    cx.notify();
                    on
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn blinks(&self, window: &Window) -> bool { window.is_window_active() && self.focus.is_focused(window) }

    /// Markdown parsing allocates fresh block ids. Prefer the same paragraph
    /// near its old position, then fall back to that position in the new file.
    pub fn receive_markdown(&mut self, next: &Core, cx: &mut Context<Self>) {
        let old_units = self.core.units();
        let new_units = next.units();
        let remap = |pos: Pos| {
            if pos.block == TITLE { return pos }
            let ix = old_units.iter().position(|u| u.id == pos.block).unwrap_or(0);
            let text = self.core.text_of(pos.block);
            let block = text.and_then(|t| new_units.iter().enumerate()
                .filter(|(_, u)| u.id != TITLE && next.text_of(u.id).is_some_and(|v| v.text == t.text))
                .min_by_key(|(j, _)| j.abs_diff(ix)).map(|(_, u)| u))
                .or_else(|| new_units.get(ix)).or_else(|| new_units.last());
            Pos::new(block.map_or(TITLE, |u| u.id), pos.offset)
        };
        let head = remap(self.core.sel.head);
        let anchor = if self.core.sel.is_collapsed() { head } else { remap(self.core.sel.anchor) };
        let scope = |p: Pos| new_units.iter().find(|u| u.id == p.block).and_then(|u| u.scope);
        self.core.sel = if scope(anchor) == scope(head) { Selection { anchor, head } } else { Selection::caret(head) };
        self.restore_top = self.scroll_top();
        self.receive_document(next, cx);
    }

    /// A whole revision written outside, or the merge a save made with one
    /// (`Store::take_outside_merge`): one undo step, the caret where its text went.
    pub fn receive_external(&mut self, next: &crate::model::Document, cx: &mut Context<Self>) {
        let mut core = self.core.clone();
        core.take_revision(next.clone());
        let sel = core.sel;
        self.restore_top = self.scroll_top();
        self.receive_document(&core, cx);
        self.core.sel = sel;
        self.core.fix_selection();
    }

    /// Call after every command: emits Changed, keeps menus consistent,
    /// scrolls the caret into view and restarts the caret blink.
    pub fn receive_document(&mut self, core: &Core, cx: &mut Context<Self>) {
        let sel = self.core.sel;
        let generation = self.core.generation;
        let board_at = self.open_board_at();
        self.core = core.clone();
        self.core.sel = sel;
        self.core.block_sel = None;
        self.core.cell_sel = None;
        self.core.pending_marks = None;
        self.core.generation = generation.wrapping_add(1);
        self.core.fix_selection();
        // A caret kept inside code folded meanwhile would open it again.
        let at = self.core.sel.head.block;
        if self.core.block(at).is_some_and(|b| b.folded && matches!(b.kind, crate::model::BlockKind::Code { .. })) { self.core.select_block(at); }
        self.core.break_coalescing();
        self.marked = None;
        self.menu = None;
        self.slash = None;
        self.cat_generation = None;
        self.cat_width.0 = None;
        self.ro_doc = self.read_only.then(|| self.core.doc.clone());
        self.vim.reset_for_document();
        (self.which_key.0, self.which_key.1) = (false, None);
        self.follow_open_board(board_at, cx);
        self.refresh_find(false, cx);
        cx.notify();
    }

    pub fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.changed_with_scroll(ScrollIntent::RevealCaret, window, cx);
    }

    /// Pointer edits to an independent target must not scroll to an old caret.
    pub(super) fn changed_preserving_viewport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.changed_with_scroll(ScrollIntent::PreserveViewport, window, cx);
    }

    fn changed_with_scroll(&mut self, intent: ScrollIntent, window: &mut Window, cx: &mut Context<Self>) {
        let reveal = intent == ScrollIntent::RevealCaret;
        // `$x$` typed delimiters first turns into an equation once the caret leaves it.
        self.core.equation_on_leave();
        if reveal { self.core.reveal_caret(); }
        // A folded code block opens once the caret is inside it.
        if reveal && !self.core.in_block_mode() && self.core.set_code_folded(self.core.sel.head.block, false) {
            self.keep_read_only_fold();
        }
        if self.core.dirty {
            // The rows move under the caret: an old row end no longer applies.
            self.caret_row_end = None;
            self.core.dirty = false;
            self.typing = true;
            self.hide_link_card(cx);
            cx.emit(EditorEvent::Changed);
            self.refresh_find(false, cx);
        }
        self.sync_slash();
        self.sync_mention();
        self.autoscroll = reveal;
        if !reveal && matches!(self.reveal, Some((super::render::Reveal::Caret, _))) {
            self.reveal = None;
        }
        self.restart_blink(window, cx);
        cx.notify();
    }

    /// 打字机模式 was switched: the page pads its end for it, and turning it on
    /// brings the caret's line to the middle at once.
    pub fn typewriter_changed(&mut self, cx: &mut Context<Self>) {
        self.glide = None;
        self.items_key = None;
        if crate::settings::typewriter() && self.reveal.is_none() { self.autoscroll = true; }
        cx.notify();
    }

    /// The wheel takes over from a glide under way: the page stays where the
    /// user scrolled it until the caret moves again.
    pub(super) fn wheel_stops_glide(&mut self) {
        self.tw_centred = false;
        if self.glide.take().is_some() && matches!(self.reveal, Some((super::render::Reveal::Caret, _))) {
            self.reveal = None;
        }
    }

    /// 重命名 from the sidebar: swap the title text as one undoable edit,
    /// leaving the caret (clamped) and the scroll position alone.
    /// The open document's child pages, for 子页面列表 blocks.
    pub fn set_sub_pages(&mut self, pages: Vec<SubPage>, cx: &mut Context<Self>) {
        if self.sub_pages != pages {
            self.sub_pages = pages;
            cx.notify();
        }
    }

    pub(crate) fn receive_file_title(&mut self, title: &str, cx: &mut Context<Self>) {
        self.core.receive_file_title(title);
        self.keep_read_only_title();
        cx.notify();
    }

    pub fn set_title(&mut self, title: &str, cx: &mut Context<Self>) {
        if self.core.doc.title.text == title {
            return;
        }
        let sel = self.core.sel;
        self.core.checkpoint(core::EditKind::Other);
        self.core.doc.title = RichText::plain(title);
        let len = title.len();
        let clamp = |mut p: Pos| {
            if p.block == TITLE {
                p.offset = p.offset.min(len);
            }
            p
        };
        self.core.sel = Selection { anchor: clamp(sel.anchor), head: clamp(sel.head) };
        self.core.dirty = false;
        self.keep_read_only_title();
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn guard(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        // a right-click or block menu is in front: the page takes no keys (Radix's menu has them)
        if self.menu_holds_keys() && self.focus.is_focused(window) {
            false
        } else if self.focus.is_focused(window) {
            true
        } else {
            cx.propagate();
            false
        }
    }

    /// The right-click menu or a block handle's menu is open: keys don't reach the page behind it.
    fn menu_holds_keys(&self) -> bool { matches!(self.menu, Some(Menu::Ctx { .. } | Menu::Block { .. })) }

    pub(super) fn set_caret(&mut self, p: Pos, extend: bool) {
        self.core.cell_sel = None;
        self.caret_row_end = None;
        if extend {
            self.core.sel.head = p;
        } else {
            self.core.sel = Selection::caret(p);
        }
        self.core.pending_marks = None;
        self.core.break_coalescing();
        self.marked = None;
        if extend {
            self.toolbar_hidden = false;
        }
    }

    pub fn close_menu_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.menu_hovered = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // ---- slash menu

    fn sync_slash(&mut self) {
        let Some(s) = self.slash.clone() else { return };
        let sel = self.core.sel;
        let text = self.core.text_of(s.block).map(|t| t.text.clone()).unwrap_or_default();
        let close = !sel.is_collapsed()
            || self.core.in_block_mode()
            || sel.head.block != s.block
            || sel.head.offset < s.start
            || sel.head.offset > text.len()
            || !matches!(text.get(s.trigger..s.start), Some("/") | Some("、"))
            || text.get(s.start..sel.head.offset).is_none_or(|q| q.ends_with("  ") || looks_like_url(q));
        if close {
            self.slash = None;
            return;
        }
        let n = self.slash_results().len();
        if let Some(s) = &mut self.slash {
            s.selected = s.selected.min(n.saturating_sub(1));
        }
    }

    pub fn slash_query(&self) -> String {
        let Some(s) = &self.slash else { return String::new() };
        let text = self.core.text_of(s.block).map(|t| t.text.as_str()).unwrap_or("");
        text.get(s.start..self.core.sel.head.offset).unwrap_or("").to_string()
    }

    /// Matching items in display order: grouped under their group title,
    /// groups ordered by their best hit (design-spec §4).
    pub fn slash_results(&self) -> Vec<usize> {
        let ranked = if self.slash.is_some() {
            menus::filter_slash(&self.slash_query())
        } else {
            (0..menus::SLASH_ITEMS.len()).collect()
        };
        let (grid, with_text) = (self.slash_grid(), self.slash_grid_text());
        let ranked: Vec<usize> =
            ranked.into_iter().filter(|i| menus::SLASH_ITEMS[*i].group != 0 || menus::basic_visible(menus::SLASH_ITEMS[*i].kind, grid, with_text))
                .filter(|i| !self.markdown || menus::markdown_ok(menus::SLASH_ITEMS[*i].kind))
                .collect();
        let mut groups: Vec<usize> = vec![];
        for i in &ranked {
            let g = menus::SLASH_ITEMS[*i].group;
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        groups
            .iter()
            .flat_map(|g| ranked.iter().copied().filter(move |i| menus::SLASH_ITEMS[*i].group == *g))
            .collect()
    }

    /// The "+" panel, and the slash menu before anything is typed after "/",
    /// pack the basic group into one icon grid; a filtered list stays flat.
    pub fn slash_grid(&self) -> bool {
        match &self.slash {
            Some(_) => self.slash_query().is_empty(),
            None => matches!(self.menu, Some(Menu::Add { .. }) | Some(Menu::Block { sub: Some(BlockSub::Add(_)), .. })),
        }
    }

    /// Whether the grid offers 文本: not on an empty line, where the block
    /// already is one.
    pub fn slash_grid_text(&self) -> bool {
        match &self.slash {
            Some(s) => self.core.text_of(s.block).is_some_and(|t| t.text.len() > s.start - s.trigger),
            None => matches!(self.menu, Some(Menu::Block { .. })),
        }
    }

    fn maybe_open_slash(&mut self, trigger_len: usize) {
        let h = self.core.sel.head;
        if h.block == TITLE || self.core.is_code(h.block) || h.offset < trigger_len {
            return;
        }
        if !self.core.kind_of(h.block).is_some_and(|k| k.has_text()) {
            return;
        }
        let trigger = h.offset - trigger_len;
        let text = &self.core.text_of(h.block).unwrap().text;
        let before = &text[..trigger];
        if before.is_empty() || before.ends_with(char::is_whitespace) {
            self.slash = Some(Slash { block: h.block, trigger, start: h.offset, selected: 0, pick: false });
            self.slash_scroll.set_offset(Point::default());
        }
    }

    /// Keys while the slash menu or the "+" panel is open. Returns true when consumed.
    fn list_menu_key(&mut self, key: ListKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.mention.is_some() {
            return match key {
                ListKey::Up | ListKey::Down => self.mention_key(Some(matches!(key, ListKey::Up)), false, false, window, cx),
                ListKey::Enter => self.mention_key(None, true, false, window, cx),
                ListKey::Close | ListKey::Left | ListKey::Right => false,
                ListKey::CloseAndPass => {
                    self.mention = None;
                    false
                }
            };
        }
        let add = matches!(self.menu, Some(Menu::Add { .. }));
        if self.slash.is_none() && !add {
            return false;
        }
        // While the input method composes, its keys are its own (Enter commits the letters); the
        // menu keeps the match for the Enter after.
        if self.marked.is_some() && self.slash.is_some() {
            return false;
        }
        let grid = self.slash_grid();
        let results = self.slash_results();
        let n = results.len();
        let cur = match (&self.slash, &self.menu) {
            (Some(s), _) => s.selected,
            (None, Some(Menu::Add { selected, .. })) => *selected,
            _ => 0,
        };
        let set = |e: &mut Editor, v: usize| {
            if let Some(s) = &mut e.slash {
                s.selected = v;
                s.pick = false;
            } else if let Some(Menu::Add { selected, .. }) = &mut e.menu {
                *selected = v;
            }
            // Children of the scrolled list are group titles and items interleaved;
            // the icon grid holds the whole basic group.
            let mut child = 0;
            let mut last = usize::MAX;
            for (k, i) in results.iter().enumerate() {
                let g = menus::SLASH_ITEMS[*i].group;
                if g != last {
                    last = g;
                    child += 1;
                }
                if k == v {
                    break;
                }
                if !(grid && g == 0) {
                    child += 1;
                }
            }
            if grid && results.get(v).is_some_and(|i| menus::SLASH_ITEMS[*i].group > 0) {
                child += 1;
            }
            e.slash_scroll.scroll_to_item(child);
        };
        // The icon grid (rows of GRID_COLS, then the list): ← / → step through
        // items in order, ↑ / ↓ move a whole row inside the grid (issue #4).
        let cells = if grid { results.iter().take_while(|i| menus::SLASH_ITEMS[**i].group == 0).count() } else { 0 };
        let (prev, next) = (if cur >= n { n.saturating_sub(1) } else { (cur + n - 1) % n.max(1) }, if cur >= n { 0 } else { (cur + 1) % n.max(1) });
        // In the filtered list → on 表格 or 分栏 opens its size picker, ← shuts it.
        let sized = results.get(cur).is_some_and(|i| matches!(menus::SLASH_ITEMS[*i].kind, menus::SlashKind::Table | menus::SlashKind::Grid));
        if let Some(s) = self.slash.as_mut().filter(|_| !grid && !add) {
            match key {
                ListKey::Right if sized => { s.pick = true; cx.notify(); return true }
                ListKey::Left if s.pick => { s.pick = false; cx.notify(); return true }
                _ => {}
            }
        }
        let key = match key {
            ListKey::Left | ListKey::Right if !grid => ListKey::Close,
            k => k,
        };
        match key {
            _ if n == 0 && matches!(key, ListKey::Up | ListKey::Down | ListKey::Left | ListKey::Right) => {}
            ListKey::Left => set(self, prev),
            ListKey::Right => set(self, next),
            // Up: a row up in the grid; from the list's first item, back to the
            // grid's last row; from the grid's top row, around to the last item.
            ListKey::Up if cur < cells => set(self, if cur >= menus::GRID_COLS { cur - menus::GRID_COLS } else { n - 1 }),
            ListKey::Up if cur == cells && cells > 0 => set(self, (cells - 1) / menus::GRID_COLS * menus::GRID_COLS),
            ListKey::Up => set(self, prev),
            // Down: a row down in the grid; from its last row, into the list.
            ListKey::Down if cur < cells => set(self, if cur + menus::GRID_COLS < cells { cur + menus::GRID_COLS } else if cells < n { cells } else { 0 }),
            ListKey::Down => set(self, next),
            ListKey::Enter => match results.get(cur) {
                Some(i) => {
                    let kind = menus::SLASH_ITEMS[*i].kind;
                    self.run_slash(kind, window, cx);
                    return true;
                }
                // Nothing matches: Enter is the page's again (a new line), the menu gone.
                None if !add => {
                    self.slash = None;
                    cx.notify();
                    return false;
                }
                None => {
                    self.slash = None;
                    self.menu = None;
                }
            },
            ListKey::Close => {
                self.slash = None;
                if add {
                    self.menu = None;
                }
            }
            ListKey::CloseAndPass => {
                self.slash = None;
                if add {
                    self.menu = None;
                }
                cx.notify();
                return false;
            }
        }
        cx.notify();
        true
    }

    pub fn new_callout_kind(&self) -> BlockKind {
        // The last callout colours, and the last picked emoji (else a
        // random one).
        let s = super::emoji::callout_setting();
        let mut k = menus::callout(s.emoji.as_deref());
        if let BlockKind::Callout { bg: b, border: bo, .. } = &mut k
            && (s.bg.is_some() || s.border.is_some())
        {
            *b = s.bg.map(ColorName);
            *bo = s.border.map(ColorName);
        }
        k
    }

    /// Run a slash / "+" item at the caret.
    pub fn run_slash(&mut self, kind: SlashKind, window: &mut Window, cx: &mut Context<Self>) {
        self.run_slash_sized(kind, None, window, cx)
    }

    /// `size` is the (rows, cols) picked in the "+" panel's size picker.
    pub fn run_slash_sized(&mut self, kind: SlashKind, size: Option<(usize, usize)>, window: &mut Window, cx: &mut Context<Self>) {
        self.run_slash_with(kind, size, crate::model::ButtonAction::OpenLink, window, cx)
    }

    /// 按钮's type submenu.
    pub(super) fn run_slash_button(&mut self, action: crate::model::ButtonAction, window: &mut Window, cx: &mut Context<Self>) {
        self.run_slash_with(SlashKind::Button, None, action, window, cx)
    }

    fn run_slash_with(
        &mut self,
        kind: SlashKind,
        size: Option<(usize, usize)>,
        action: crate::model::ButtonAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Whatever asks (the slash menu lists only these), a Markdown file gets
        // only blocks it can keep.
        if self.markdown && !menus::markdown_ok(kind) { return; }
        if let Some(s) = self.slash.take() {
            let end = self.core.sel.head.offset.max(s.start);
            self.core.sel = Selection { anchor: Pos::new(s.block, s.trigger), head: Pos::new(s.block, end) };
            self.core.delete_selection();
        }
        // 在下方添加 runs the item on a fresh line under the block.
        if let Some(Menu::Block { block, sub: Some(BlockSub::Add(_)) }) = self.menu {
            self.core.clear_block_sel();
            let b = Block::text("");
            let id = b.id;
            self.core.checkpoint(core::EditKind::Other);
            self.core.insert_after(block, b);
            self.menu = Some(Menu::Add { block: id, selected: 0 });
        }
        if let Some(Menu::Add { block, .. }) = self.menu {
            self.core.clear_block_sel();
            self.core.sel = Selection::caret(Pos::new(block, 0));
        }
        self.menu = None;
        self.hover = None;
        let id = self.core.sel.head.block;
        let empty = self
            .core
            .block(id)
            .is_some_and(|b| matches!(b.kind, BlockKind::Text) && b.text.is_empty() && b.children.is_empty());
        let turn = match kind {
            SlashKind::Text => Some(BlockKind::Text),
            SlashKind::Heading(l) => Some(menus::heading(l)),
            SlashKind::Ordered => Some(BlockKind::Ordered { seq: None }),
            SlashKind::Bullet => Some(BlockKind::Bullet),
            SlashKind::Todo => Some(BlockKind::Todo { done: false }),
            SlashKind::Code => Some(menus::code_block(&self.last_lang)),
            SlashKind::Quote => Some(BlockKind::Quote),
            SlashKind::Callout => Some(self.new_callout_kind()),
            _ => None,
        };
        if let Some(k) = turn {
            if empty || id == TITLE && false {
                self.core.turn_into(&[id], k);
            } else {
                let container = matches!(k, BlockKind::Quote | BlockKind::Callout { .. });
                let b = if container {
                    Block::new(k, RichText::default()).with_children(vec![Block::text("")])
                } else {
                    Block::new(k, RichText::default())
                };
                let child = b.children.first().map(|c| c.id);
                let nid = self.core.insert_block(b);
                self.core.sel = Selection::caret(Pos::new(child.unwrap_or(nid), 0));
            }
            return self.changed(window, cx);
        }
        match kind {
            SlashKind::Formula => {
                if let Some(p) = self.core.insert_equation("") {
                    self.changed(window, cx);
                    return self.open_equation_editor(p, window, cx);
                }
            }
            SlashKind::Button => return self.insert_new_button(action, window, cx),
            SlashKind::Reminder => return self.insert_new_reminder(window, cx),
            SlashKind::Divider => {
                let k = BlockKind::Divider;
                let nid = self.core.insert_block(Block::new(k, RichText::default()));
                let p = self.core.ensure_paragraph_after(nid);
                self.core.sel = Selection::caret(Pos::new(p, 0));
            }
            SlashKind::Countdown => {
                let nid = self.core.insert_block(Block::new(BlockKind::Countdown(Default::default()), RichText::default()));
                let p = self.core.ensure_paragraph_after(nid);
                self.core.sel = Selection::caret(Pos::new(p, 0));
                self.changed(window, cx);
                return self.open_countdown(nid, window, cx);
            }
            // an empty board, opened over the window at once
            SlashKind::Board => {
                let nid = self.core.insert_block(Block::new(BlockKind::Board(std::sync::Arc::default()), RichText::default()));
                let p = self.core.ensure_paragraph_after(nid);
                self.core.sel = Selection::caret(Pos::new(p, 0));
                self.changed(window, cx);
                return self.open_board(nid, window, cx);
            }
            // an empty 数据库 in a file of its own, shown in the page
            SlashKind::DataTable => {
                let Some(src) = new_table_file() else { return };
                let nid = self.core.insert_block(Block::new(BlockKind::DataTable(crate::table::TableRef::new(src)), RichText::default()));
                let p = self.core.ensure_paragraph_after(nid);
                self.core.sel = Selection::caret(Pos::new(p, 0));
                return self.changed(window, cx);
            }
            SlashKind::Table => {
                let (rows, cols) = size.unwrap_or((3, 3));
                self.insert_table(rows, cols)
            }
            SlashKind::Grid => {
                let n = size.map_or(2, |s| s.1);
                let cols: Vec<Block> = (0..n)
                    .map(|_| Block::new(BlockKind::Column { ratio: 1. / n as f32 }, RichText::default()).with_children(vec![Block::text("")]))
                    .collect();
                let first = cols[0].children[0].id;
                let g = Block::new(BlockKind::Grid, RichText::default()).with_children(cols);
                let nid = self.core.insert_block(g);
                self.core.ensure_paragraph_after(nid);
                self.core.sel = Selection::caret(Pos::new(first, 0));
            }
            SlashKind::Image => self.pick_image(window, cx),
            SlashKind::File => self.pick_files(window, cx),
            SlashKind::Link => {
                let h = self.core.sel.head;
                self.open_link_panel(h.block, h.offset..h.offset, false, window, cx);
            }
            _ => {}
        }
        self.changed(window, cx);
    }

    fn insert_table(&mut self, rows: usize, cols: usize) {
        let t = Table {
            col_widths: vec![100.; cols],
            header_rows: 0,
            header_col: false,
            caption: None,
            rows: (0..rows).map(|_| (0..cols).map(|_| TableCell::empty()).collect()).collect(),
            nowrap: vec![],
        };
        let first = t.rows[0][0].blocks[0].id;
        let nid = self.core.insert_block(Block::new(BlockKind::Table(t), RichText::default()));
        self.core.ensure_paragraph_after(nid);
        self.core.sel = Selection::caret(Pos::new(first, 0));
    }

    fn pick_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::settings::text("插入图片").into()),
            extensions: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |e, window, cx| e.insert_image_file(&p, window, cx));
            }
        })
        .detach();
    }

    /// A picked picture: its copy in the assets keeps its name, as a dropped one's does.
    fn insert_image_file(&mut self, p: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let mut b = match super::image::image_block_from_file(p) {
            Ok(b) => b,
            Err(msg) => return self.toast(msg, cx),
        };
        self.size_new_image(&mut b);
        let nid = self.core.insert_block(b);
        let p = self.core.ensure_paragraph_after(nid);
        self.core.sel = Selection::caret(Pos::new(p, 0));
        self.changed(window, cx);
    }

    // ---- links, languages, colors

    /// The toolbar's 转为公式 (#192): the selected text becomes an inline
    /// equation and its editor opens; other selections get a hint.
    pub(super) fn selection_to_equation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.core.clear_block_sel();
        let Some(p) = self.core.selection_to_equation() else {
            return self.toast_kind(crate::editor_ui::ToastKind::Info, crate::settings::text("只有同一段里的文字能转为公式"), cx);
        };
        self.changed(window, cx);
        self.open_equation_editor(p, window, cx);
    }

    /// Open the LaTeX editor of the equation at `p` (its source selected).
    pub fn open_equation_editor(&mut self, p: Pos, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src) = self.core.equation_source(p) else { return };
        self.eq_field.update(cx, |f, cx| {
            f.set_text(&src, cx);
            f.select_all_text(cx);
        });
        self.core.clear_block_sel();
        self.core.break_coalescing();
        self.core.sel = Selection { anchor: p, head: Pos::new(p.block, p.offset + core::EQUATION.len()) };
        self.dragging = false;
        self.menu = Some(Menu::Equation { block: p.block, offset: p.offset });
        self.focus_equation_field(8, window, cx);
        cx.notify();
    }

    /// Focus the LaTeX field once its equation is laid out: one just inserted (/ 公式, in a page
    /// or a table cell) has no place yet, so its editor isn't drawn that frame and a focus given
    /// then is dropped, the keys typed next lost.
    fn focus_equation_field(&mut self, tries: u8, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Menu::Equation { block, offset }) = self.menu else { return };
        if tries > 0 && self.cache.borrow().get(&block).and_then(|l| l.equation_bounds(offset)).is_none() {
            return cx.on_next_frame(window, move |e, window, cx| e.focus_equation_field(tries - 1, window, cx));
        }
        let fh = self.eq_field.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
    }

    /// Leave the equation editor with the caret after (or before) it.
    fn close_equation_editor(&mut self, after: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Menu::Equation { block, offset }) = self.menu.take() else { return };
        self.core.break_coalescing();
        let o = if after { offset + core::EQUATION.len() } else { offset };
        self.core.sel = Selection::caret(Pos::new(block, o));
        window.focus(&self.focus, cx);
        self.restart_blink(window, cx);
        cx.notify();
    }

    fn on_link_field(&mut self, ev: &TextFieldEvent, text: bool, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextFieldEvent::Submit => self.submit_link(window, cx),
            TextFieldEvent::Cancel => self.close_link_panel(window, cx),
            // Basic mode: Tab / Shift+Tab move between 文本 and 链接.
            TextFieldEvent::Tab | TextFieldEvent::ShiftTab => {
                if let Some(Menu::Link { only_link: false, .. }) = self.menu {
                    let f = if text { &self.link_field } else { &self.link_text_field };
                    let fh = f.read(cx).focus_handle(cx);
                    f.update(cx, |f, cx| f.select_all_text(cx));
                    window.focus(&fh, cx);
                }
                cx.notify();
            }
            _ => cx.notify(),
        }
    }

    pub fn set_lang(&mut self, block: BlockId, lang: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.core.checkpoint(core::EditKind::Other);
        if let Some(b) = self.core.block_mut(block)
            && let BlockKind::Code { lang: l, raw, .. } = &mut b.kind
        {
            // A Markdown file's HTML block given another language is code in a fence from now on.
            if l != lang { *raw = false; }
            *l = lang.to_string();
        }
        self.last_lang = lang.to_string();
        self.close_menu_focus(window, cx);
        self.changed(window, cx);
    }

    pub fn open_lang_menu(&mut self, block: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.lang_field.update(cx, |f, cx| f.set_text("", cx));
        self.menu = Some(Menu::Lang { block, selected: 0 });
        let fh = self.lang_field.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    /// Text color / background from the color panel (None = default).
    pub fn apply_color(&mut self, text: Option<Option<ColorName>>, bg: Option<Option<ColorName>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.markdown { return; }
        if let Some(t) = &text {
            self.last_color.0 = t.clone();
        }
        if let Some(b) = &bg {
            self.last_color.1 = b.clone();
        }
        let (t, b) = (&text, &bg);
        let f = move |m: &mut Marks| {
            if let Some(t) = t {
                m.text_color = t.clone();
            }
            if let Some(b) = b {
                m.bg_color = b.clone();
            }
        };
        match self.whole_blocks() {
            Some(ids) => self.core.apply_marks_to_blocks(&ids, f),
            None => self.core.apply_marks(f),
        }
        self.changed(window, cx);
    }

    /// Handle menu 颜色 → 背景颜色: fills the selected blocks (or `block`).
    pub fn set_block_bg(&mut self, block: BlockId, bg: Option<ColorName>, window: &mut Window, cx: &mut Context<Self>) {
        let mut ids = self.core.block_sel_ids();
        if !ids.contains(&block) {
            ids = vec![block];
        }
        self.core.set_block_bg(&ids, bg);
        self.changed(window, cx);
    }

    /// Blocks formatted as a whole: the selected blocks in block mode, the
    /// text in the selected table cells. None for a text selection.
    pub fn whole_blocks(&self) -> Option<Vec<BlockId>> {
        if self.core.cell_sel.is_some() {
            Some(self.core.cell_text_blocks())
        } else if self.core.in_block_mode() {
            Some(self.core.block_sel_ids())
        } else {
            None
        }
    }

    /// Current (text color, bg) at the selection start, for the panel's selected state.
    pub fn current_colors(&self) -> (Option<ColorName>, Option<ColorName>) {
        let p = if let Some(ids) = self.whole_blocks() {
            ids.first().map(|id| Pos::new(*id, 0))
        } else {
            Some(self.core.ordered().0)
        };
        let Some(p) = p else { return (None, None) };
        let m = self
            .core
            .text_of(p.block)
            .and_then(|t| t.spans().find(|(r, _)| r.start <= p.offset && p.offset < r.end).map(|(_, m)| m.clone()))
            .unwrap_or_default();
        (m.text_color, m.bg_color)
    }

    pub fn set_callout(
        &mut self,
        block: BlockId,
        f: impl FnOnce(&mut Option<ColorName>, &mut Option<ColorName>, &mut Option<ColorName>, &mut String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.checkpoint(core::EditKind::Other);
        if let Some(b) = self.core.block_mut(block)
            && let BlockKind::Callout { emoji, bg, border, text_color, .. } = &mut b.kind
        {
            let old = emoji.clone();
            f(bg, border, text_color, emoji);
            let name = |c: &Option<ColorName>| c.as_ref().map(|c| c.0.clone());
            let picked = (*emoji != old).then(|| emoji.clone());
            super::emoji::save_callout(name(bg).as_deref(), name(border).as_deref(), picked.as_deref());
        }
        self.changed_preserving_viewport(window, cx);
    }

    pub fn toggle_mark(&mut self, which: Mark, window: &mut Window, cx: &mut Context<Self>) {
        let (get, set): (fn(&Marks) -> bool, fn(&mut Marks, bool)) = match which {
            Mark::Bold => (|m| m.bold, |m, v| m.bold = v),
            Mark::Italic => (|m| m.italic, |m, v| m.italic = v),
            Mark::Underline => (|m| m.underline, |m, v| m.underline = v),
            Mark::Strike => (|m| m.strike, |m, v| m.strike = v),
            Mark::Code => (|m| m.code, |m, v| m.code = v),
        };
        if let Some(ids) = self.whole_blocks() {
            // Code takes no marks (`apply_marks_to_blocks`), so it has no say in whether they're all on.
            let all = ids.iter().filter(|id| !self.core.is_code(**id)).all(|id| self.core.text_of(*id).is_none_or(|t| t.all_marks(0..t.len(), get)));
            if all {
                self.core.apply_marks_to_blocks(&ids, move |m| set(m, false));
            } else {
                self.core.apply_marks_to_blocks(&ids, move |m| set(m, true));
            }
        } else {
            self.core.toggle_mark(get, set);
        }
        self.changed(window, cx);
    }

    /// True when every selected character has the mark (toolbar active state).
    pub fn mark_active(&self, get: fn(&Marks) -> bool) -> bool {
        let us = self.core.units();
        let whole: Option<HashSet<BlockId>> = self.whole_blocks().map(|v| v.into_iter().collect());
        let mut any = false;
        for u in us.iter().filter(|u| u.text && u.id != TITLE) {
            let Some(t) = self.core.text_of(u.id) else { continue };
            let r = if let Some(whole) = &whole {
                if !whole.contains(&u.id) {
                    continue;
                }
                0..t.len()
            } else {
                match self.core.range_in(u.id, &us) {
                    Some(r) if !r.is_empty() => r,
                    _ => continue,
                }
            };
            any = true;
            if !t.all_marks(r, get) {
                return false;
            }
        }
        any
    }

    pub fn turn(&mut self, kind: BlockKind, toggle: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.core.selected_blocks();
        let kind = match kind {
            BlockKind::Code { .. } => menus::code_block(&self.last_lang),
            BlockKind::Callout { .. } => self.new_callout_kind(),
            k => k,
        };
        if toggle {
            self.core.toggle_turn_into(&ids, kind);
        } else {
            self.core.turn_into(&ids, kind);
        }
        self.changed(window, cx);
    }

    pub fn align(&mut self, a: Align, window: &mut Window, cx: &mut Context<Self>) {
        // A Markdown file keeps alignment only as a table column's, which
        // has no justified form.
        if self.markdown {
            if a != Align::Justify && (self.core.cell_sel.is_some() || self.core.cell_of(self.core.sel.head.block).is_some()) {
                self.core.table_align_columns(a);
                self.changed(window, cx);
            }
            return;
        }
        let mut ids = self.core.selected_blocks();
        if a == Align::Justify {
            ids.retain(|id| self.justify_allowed(*id));
            if ids.is_empty() {
                return;
            }
        }
        self.core.set_align(&ids, a);
        self.changed(window, cx);
    }

    /// 两端对齐只作用于正文段落：与菜单里出现该入口的块型一致（标题、
    /// 文档标题、表格单元格与引用容器跳过）。
    fn justify_allowed(&self, id: BlockId) -> bool {
        menus::justify_offered(&self.core, id)
    }

    pub fn current_align(&self) -> Align {
        self.core.selected_blocks().first().and_then(|id| self.core.block(*id)).map(|b| b.align).unwrap_or_default()
    }

    // ---- caret movement

    fn move_h(&mut self, right: bool, word: bool, extend: bool) {
        let s = self.core.sel;
        // In a line that reads right to left the arrows follow the reading
        // direction: → goes back towards the line's start, on its right.
        let rtl = self.core.text_of(s.head.block).is_some_and(|t| {
            let o = s.head.offset.min(t.text.len());
            let start = t.text[..o].rfind('\n').map_or(0, |i| i + 1);
            super::bidi::rtl_line(t.text[start..].split('\n').next().unwrap_or(""))
        });
        let right = right != rtl;
        if !extend && !s.is_collapsed() {
            let (a, b) = self.core.ordered();
            self.set_caret(if right { b } else { a }, false);
            return;
        }
        let h = s.head;
        let us = self.core.units();
        let Some(i) = us.iter().position(|u| u.id == h.block) else { return };
        if us[i].text {
            let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            // A wrap boundary is two caret stops: the end of the row above and
            // the start of the row below, at the same offset.
            let at_row_end = self.caret_row_end == Some((h.block, h.offset));
            let starts_row = self.cache.borrow().get(&h.block).is_some_and(|l| l.starts_row(h.offset));
            if !word && right && at_row_end {
                return self.set_caret(Pos::new(h.block, h.offset), extend);
            }
            if !word && !right && starts_row && !at_row_end && h.offset > 0 {
                self.set_caret(Pos::new(h.block, h.offset), extend);
                self.caret_row_end = Some((h.block, h.offset));
                return;
            }
            if right && h.offset < text.len() {
                let o = if word { core::next_word(&text, h.offset) } else { core::next_grapheme(&text, h.offset) };
                return self.set_caret(Pos::new(h.block, o), extend);
            }
            if !right && h.offset > 0 {
                let o = if word { core::prev_word(&text, h.offset) } else { core::prev_grapheme(&text, h.offset) };
                return self.set_caret(Pos::new(h.block, o), extend);
            }
        }
        if right {
            if let Some(n) = us.get(i + 1) {
                self.set_caret(Pos::new(n.id, 0), extend);
            }
        } else if i > 0 {
            let p = us[i - 1].id;
            let len = self.core.len_of(p);
            self.set_caret(Pos::new(p, len), extend);
        }
    }

    fn move_v(&mut self, down: bool, extend: bool) { self.move_v_in(down, extend, false) }

    /// Vim's `j` / `k`: rows as ↑/↓ go, but a selection never turns into a block selection and
    /// nothing is added below the last line.
    pub(super) fn move_v_vim(&mut self, down: bool, extend: bool) { self.move_v_in(down, extend, true) }

    fn move_v_in(&mut self, down: bool, extend: bool, vim: bool) {
        let h = self.core.sel.head;
        let us = self.core.units();
        let Some(i) = us.iter().position(|u| u.id == h.block) else { return };
        let cache = self.cache.clone();
        let cache = cache.borrow();
        let goal = self
            .goal_x
            .or_else(|| {
                cache.get(&h.block).map(|l| {
                    if self.caret_row_end == Some((h.block, h.offset)) { l.position_at_row_end(h.offset).x } else { l.position_for(h.offset).x }
                })
            })
            .unwrap_or_default();
        if us[i].text
            && let Some(l) = cache.get(&h.block)
            && !l.rows.is_empty()
        {
            let ri = l.row_index_for_caret(h.offset, self.caret_row_end == Some((h.block, h.offset)));
            let target = if down { (ri + 1 < l.rows.len()).then_some(ri + 1) } else { ri.checked_sub(1) };
            if let Some(t) = target {
                let (o, at_row_end) = l.caret_in_row(t, goal);
                drop(cache);
                self.set_caret(Pos::new(h.block, o), extend);
                self.caret_row_end = at_row_end.then_some((h.block, o));
                self.goal_x = Some(goal);
                return;
            }
        }
        if extend && h.block != TITLE && !vim {
            drop(cache);
            // Past a table cell's first / last line it selects that one cell (Feishu).
            if let Some(s) = self.core.cell_edge_sel(h.block, down) {
                self.core.select_cells(s);
                self.goal_x = None;
                return;
            }
            let len = self.core.len_of(h.block);
            // At the edge of a block Shift+↑/↓ goes to the block edge first, then into block selection.
            if us[i].text && !down && h.offset > 0 {
                self.set_caret(Pos::new(h.block, 0), true);
            } else if us[i].text && down && h.offset < len {
                self.set_caret(Pos::new(h.block, len), true);
            } else {
                self.core.extend_into_blocks(down);
            }
            return;
        }
        // In a 表格, ↑/↓ out of a cell keep its column instead of the reading order.
        let next = match self.core.cell_vertical(&us, i, down) {
            Some(k) => k.map(|k| &us[k]),
            None if down => us.get(i + 1),
            None => i.checked_sub(1).map(|k| &us[k]),
        };
        let p = match next {
            Some(u) if u.text => {
                let o = cache
                    .get(&u.id)
                    .filter(|l| !l.rows.is_empty())
                    .map(|l| l.index_in_row(if down { 0 } else { l.rows.len() - 1 }, goal))
                    .unwrap_or(0);
                Pos::new(u.id, o.min(self.core.len_of(u.id)))
            }
            Some(u) => Pos::new(u.id, 0),
            None if vim => return,
            None if down && h.block != TITLE => {
                drop(cache);
                let id = self.core.trailing_line();
                self.set_caret(Pos::new(id, 0), false);
                self.goal_x = None;
                return;
            }
            None if down => Pos::new(h.block, self.core.len_of(h.block)),
            None => Pos::new(h.block, 0),
        };
        drop(cache);
        self.set_caret(p, extend);
        self.goal_x = Some(goal);
    }

    fn line_edge(&mut self, end: bool, extend: bool) {
        let h = self.core.sel.head;
        let (o, at_row_end) = {
            let cache = self.cache.borrow();
            match cache.get(&h.block) {
                Some(l) if !l.rows.is_empty() => {
                    let ri = l.row_index_for_caret(h.offset, self.caret_row_end == Some((h.block, h.offset)));
                    let r = &l.rows[ri];
                    // The end of a wrapped row is a caret stop of its own: the
                    // caret stays on this row instead of the next one's start.
                    if end { (r.range.end, l.row_wraps(ri)) } else { (r.range.start, false) }
                }
                _ => {
                    if end {
                        (self.core.len_of(h.block), false)
                    } else {
                        (0, false)
                    }
                }
            }
        };
        self.set_caret(Pos::new(h.block, o), extend);
        self.caret_row_end = at_row_end.then_some((h.block, o));
    }

    // ---- action handlers

    fn on_move_left(&mut self, _: &k::MoveLeft, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Left, window, cx) {
            return;
        }
        if self.core.in_block_mode() {
            self.core.block_sel_horizontal(false);
        } else {
            self.goal_x = None;
            self.move_h(false, false, false);
        }
        self.changed(window, cx);
    }

    fn on_move_right(&mut self, _: &k::MoveRight, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Right, window, cx) {
            return;
        }
        if self.core.in_block_mode() {
            self.core.block_sel_horizontal(true);
        } else {
            self.goal_x = None;
            self.move_h(true, false, false);
        }
        self.changed(window, cx);
    }

    fn on_move_up(&mut self, _: &k::MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Up, window, cx) {
            return;
        }
        if self.core.in_block_mode() {
            self.core.block_sel_move(false, false);
        } else {
            self.move_v(false, false);
        }
        self.changed(window, cx);
    }

    fn on_move_down(&mut self, _: &k::MoveDown, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Down, window, cx) {
            return;
        }
        if self.core.in_block_mode() {
            self.core.block_sel_move(true, false);
        } else {
            self.move_v(true, false);
        }
        self.changed(window, cx);
    }

    fn on_select_left(&mut self, _: &k::SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        if !self.core.in_block_mode() {
            self.goal_x = None;
            self.move_h(false, false, true);
        }
        self.changed(window, cx);
    }

    fn on_select_right(&mut self, _: &k::SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        if !self.core.in_block_mode() {
            self.goal_x = None;
            self.move_h(true, false, true);
        }
        self.changed(window, cx);
    }

    fn on_select_up(&mut self, _: &k::SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        if self.core.in_block_mode() {
            self.core.block_sel_move(false, true);
        } else {
            self.move_v(false, true);
        }
        self.changed(window, cx);
    }

    fn on_select_down(&mut self, _: &k::SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        if self.core.in_block_mode() {
            self.core.block_sel_move(true, true);
        } else {
            self.move_v(true, true);
        }
        self.changed(window, cx);
    }

    fn on_word_left(&mut self, _: &k::WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.move_h(false, true, false);
        self.changed(window, cx);
    }

    fn on_word_right(&mut self, _: &k::WordRight, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.move_h(true, true, false);
        self.changed(window, cx);
    }

    fn on_select_word_left(&mut self, _: &k::SelectWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.move_h(false, true, true);
        self.changed(window, cx);
    }

    fn on_select_word_right(&mut self, _: &k::SelectWordRight, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.move_h(true, true, true);
        self.changed(window, cx);
    }

    fn on_line_start(&mut self, _: &k::LineStart, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.line_edge(false, false);
        self.changed(window, cx);
    }

    fn on_line_end(&mut self, _: &k::LineEnd, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.line_edge(true, false);
        self.changed(window, cx);
    }

    fn on_select_line_start(&mut self, _: &k::SelectLineStart, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.line_edge(false, true);
        self.changed(window, cx);
    }

    fn on_select_line_end(&mut self, _: &k::SelectLineEnd, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.line_edge(true, true);
        self.changed(window, cx);
    }

    fn on_doc_start(&mut self, _: &k::DocStart, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.clear_block_sel();
        self.goal_x = None;
        self.set_caret(Pos::new(TITLE, 0), false);
        self.changed(window, cx);
    }

    fn on_doc_end(&mut self, _: &k::DocEnd, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.clear_block_sel();
        self.goal_x = None;
        if let Some(u) = self.core.units().last() {
            let len = self.core.len_of(u.id);
            self.set_caret(Pos::new(u.id, len), false);
        }
        self.changed(window, cx);
    }

    fn on_select_to_doc_start(&mut self, _: &k::SelectToDocStart, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.block_sel_to_edge(false);
        self.changed(window, cx);
    }

    fn on_select_to_doc_end(&mut self, _: &k::SelectToDocEnd, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.block_sel_to_edge(true);
        self.changed(window, cx);
    }

    fn on_backspace(&mut self, _: &k::Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.pointer_hidden = true;
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text (#505)
        self.marked = None;
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.cell_sel.is_some() {
            self.core.table_clear_cells();
        } else if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            self.core.backspace_to_title = crate::settings::prefs().backspace_to_title;
            self.core.backspace();
            self.vim.note_inserted_key(fdl_core::editor::vim::InsertKey::Backspace);
        }
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    fn on_delete(&mut self, _: &k::Delete, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text (#505)
        self.marked = None;
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.cell_sel.is_some() {
            self.core.table_clear_cells();
        } else if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            self.core.delete_forward();
        }
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    fn on_delete_word_back(&mut self, _: &k::DeleteWordBack, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text (#505)
        self.marked = None;
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            self.core.backspace_to_title = crate::settings::prefs().backspace_to_title;
            self.core.delete_word_back();
        }
        self.changed(window, cx);
    }

    fn on_delete_word_forward(&mut self, _: &k::DeleteWordForward, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text (#505)
        self.marked = None;
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else if self.core.sel.is_collapsed() {
            let h = self.core.sel.head;
            let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            if h.offset < text.len() {
                let e = core::next_word(&text, h.offset);
                self.core.sel = Selection { anchor: h, head: Pos::new(h.block, e) };
                self.core.delete_selection();
            } else {
                self.core.delete_forward();
            }
        } else {
            self.core.delete_selection();
        }
        self.changed(window, cx);
    }

    fn on_delete_to_line_start(&mut self, _: &k::DeleteToLineStart, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text (#505)
        self.marked = None;
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            self.core.backspace_to_title = crate::settings::prefs().backspace_to_title;
            self.core.delete_to_start();
        }
        self.changed(window, cx);
    }

    fn on_enter(&mut self, _: &k::Enter, window: &mut Window, cx: &mut Context<Self>) {
        self.pointer_hidden = true;
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Enter, window, cx) {
            return;
        }
        if self.cropping() {
            return self.save_crop(true, window, cx);
        }
        if self.core.in_block_mode() {
            self.core.enter_from_block_sel();
        } else if self.core.is_code(self.core.sel.head.block) && self.core.sel.is_collapsed() {
            // Newline keeps the current line's indentation.
            let h = self.core.sel.head;
            let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            let line_start = text[..h.offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let indent: String = text[line_start..h.offset].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            self.core.break_coalescing();
            self.core.insert_text(&format!("\n{indent}"));
            self.vim.note_inserted_text(&format!("\n{indent}"));
            self.core.break_coalescing();
        } else {
            if !self.core.markdown_enter_shortcut() { self.core.enter(); }
            self.vim.note_inserted_key(fdl_core::editor::vim::InsertKey::Enter);
        }
        self.changed(window, cx);
    }

    fn on_soft_break(&mut self, _: &k::SoftBreak, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.core.in_block_mode() || self.core.sel.head.block == TITLE {
            return;
        }
        self.core.break_coalescing();
        self.core.insert_text("\n");
        self.core.break_coalescing();
        self.changed(window, cx);
    }

    fn on_toggle_todo(&mut self, _: &k::ToggleTodo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        for id in self.core.selected_blocks() {
            if matches!(self.core.kind_of(id), Some(BlockKind::Todo { .. })) {
                self.core.toggle_todo(id);
            }
        }
        self.changed(window, cx);
    }

    /// 全文首行缩进 (文档 menu): every plain paragraph in one undo step.
    pub fn indent_all_paragraphs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return self.read_only_toast(cx);
        }
        let n = self.core.indent_all_paragraphs();
        if n > 0 {
            self.changed_preserving_viewport(window, cx);
            let msg = crate::localized_count!(n, "已为 {} 段正文添加首行缩进", "Indented {} paragraph", "Indented {} paragraphs", n);
            self.toast_kind(crate::editor_ui::ToastKind::Success, &msg, cx);
        } else if self.core.para_indent_count() > 0 {
            self.toast_kind(crate::editor_ui::ToastKind::Info, crate::settings::tr("所有正文段落已有首行缩进", "All paragraphs are already indented"), cx);
        } else {
            self.toast_kind(crate::editor_ui::ToastKind::Info, crate::settings::tr("文档中没有可缩进的正文段落", "No paragraphs to indent in this document"), cx);
        }
    }

    fn on_tab(&mut self, _: &k::Tab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        if !self.core.in_block_mode() && self.core.is_code(self.core.sel.head.block) {
            self.core.insert_text("    ");
        } else if self.core.in_block_mode() || !self.core.cell_step(true) {
            self.core.indent();
        }
        self.changed(window, cx);
    }

    fn on_shift_tab(&mut self, _: &k::ShiftTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        if !self.core.in_block_mode() && self.core.is_code(self.core.sel.head.block) {
            // Remove up to 4 leading spaces of the current line.
            let h = self.core.sel.head;
            let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            let ls = text[..h.offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let n = text[ls..].chars().take(4).take_while(|c| *c == ' ').count();
            if n > 0 {
                self.core.checkpoint(core::EditKind::Other);
                self.core.text_mut(h.block).unwrap().replace(ls..ls + n, &RichText::default());
                self.core.sel = Selection::caret(Pos::new(h.block, h.offset.saturating_sub(n).max(ls)));
            }
        } else if self.core.in_block_mode() || !self.core.cell_step(false) {
            self.core.outdent();
        }
        self.changed(window, cx);
    }

    /// The system's Back (Android): what Esc closes in the editor goes first (a menu or picker, the
    /// slash and @ menus, the touch edit menu, find, a crop, version history, a cell or block selection); true if
    /// something was. Unlike Esc it never selects the block: Back with nothing open leaves the page.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.preview || self.history_drawer { cx.emit(EditorEvent::HistoryEscape); return true }
        if self.cropping() { self.cancel_crop(cx); return true }
        if self.mention.is_some() || self.slash.is_some() || self.menu.is_some() {
            self.mention = None; self.slash = None; self.menu = None; self.menu_hovered = false;
        } else if self.touch.menu || self.touch.format {
            // the touch edit menu (拷贝 / 粘贴 / 全选), the keyboard bar's 格式 panel
            self.touch.menu = false; self.touch.format = false;
        } else if self.find.is_some() {
            self.close_find(window, cx); return true
        } else if self.core.cell_sel.is_some() {
            self.core.cell_sel = None;
        } else if self.core.in_block_mode() {
            self.core.clear_block_sel();
        } else {
            return false
        }
        self.changed(window, cx);
        true
    }

    fn on_escape(&mut self, _: &k::Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_holds_keys() && self.focus.is_focused(window) {
            self.menu = None;
            return cx.notify();
        }
        if !self.guard(window, cx) {
            return;
        }
        // 版本历史: the key binding reaches the editor before the window's
        // capture handler, so the drawer gets its own way out here.
        if self.preview || self.history_drawer {
            cx.emit(EditorEvent::HistoryEscape);
            return;
        }
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.mention.is_some() {
            self.mention = None;
        } else if self.slash.is_some() || self.menu.is_some() {
            self.slash = None;
            self.menu = None;
        } else if self.find.is_some() {
            return self.close_find(window, cx);
        } else if self.focus_mode && self.core.cell_sel.is_none() && !self.core.in_block_mode() && (self.read_only || self.core.sel.is_collapsed()) {
            // 专注模式: the first Esc leaves it instead of selecting the block
            return cx.emit(EditorEvent::FocusEscape);
        } else if self.read_only {
            // Nothing to select blocks for.
            self.core.sel = Selection::caret(self.core.sel.head);
        } else if self.core.cell_sel.is_some() {
            self.core.cell_sel = None;
        } else if self.core.in_block_mode() {
            self.core.clear_block_sel();
        } else if self.vim_enabled() {
            // Vim: Esc goes back to Normal, never into a block selection.
            self.discard_marked();
            self.vim.enter_normal(&mut self.core);
        } else {
            let h = self.core.sel.head.block;
            self.core.select_block(h);
        }
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    fn on_select_all(&mut self, _: &k::SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        if self.cropping() {
            self.save_crop(false, window, cx);
        }
        self.slash = None;
        self.core.select_all();
        self.toolbar_hidden = false;
        self.changed(window, cx);
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((text, blocks)) = self.core.copied() else { return false };
        let doc = Document { blocks, ..Default::default() };
        cx.write_to_clipboard(crate::clipboard::copied(text, docxml::serialize(&doc), &doc.blocks));
        true
    }

    /// The image toolbar's 复制: that image alone, as ⌘C copies it when it
    /// is block-selected. ⌘C itself is unchanged.
    pub(super) fn copy_image(&mut self, id: BlockId, cx: &mut Context<Self>) -> bool {
        let Some(b) = self.core.block(id).cloned() else { return false };
        let doc = Document { blocks: vec![b], ..Default::default() };
        let (text, xml) = (doc.plain_text(), docxml::serialize(&doc));
        // A script's stand-in clipboard (devtools `clip`) instead of the system one.
        if let Some(f) = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().as_mut() {
            *f = crate::clipboard::FakeClipboard { text: xml, ..Default::default() };
            return true;
        }
        cx.write_to_clipboard(crate::clipboard::copied(text, xml, &doc.blocks));
        true
    }

    /// 复制为 Markdown (#60): the selection, or the whole document when
    /// nothing is selected, as Markdown text only.
    pub fn copy_markdown(&mut self, cx: &mut Context<Self>) {
        let cells = self.core.cell_sel.is_some();
        let whole = !cells && !self.core.in_block_mode() && self.core.sel.is_collapsed();
        let blocks = if cells { self.core.selected_cells_content() } else if whole { self.core.doc.blocks.clone() } else { self.core.selected_blocks_content() };
        // A Markdown file's title is its file name, not a line in it.
        let title = (whole && !self.markdown).then(|| self.core.doc.title.plain_text());
        let text = crate::markdown::clipboard(title.as_deref(), &blocks, &crate::store::Store::active_dir());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn on_copy_markdown(&mut self, _: &k::CopyMarkdown, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.copy_markdown(cx);
        }
    }

    /// 整理本文空格 (#293): the spaces typing would add, over the whole
    /// document at once; one 撤销 takes them all back.
    fn on_space_cjk(&mut self, _: &k::SpaceCjk, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.read_only { return; }
        let n = self.core.space_document();
        if n == 0 { return self.toast_kind(crate::editor_ui::ToastKind::Info, crate::settings::tr("空格都已加好", "Spacing is already right"), cx); }
        self.toast_kind(crate::editor_ui::ToastKind::Success, &crate::localized_count!(n, "已加 {} 个空格", "Added {} space", "Added {} spaces", n), cx);
        self.changed_preserving_viewport(window, cx);
    }

    /// Apply either JSON command to the editor's text selection.
    /// With only the caret in a code block, the whole block (the handle menu's rows too).
    fn format_json(&mut self, format: JsonFormat, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.read_only || self.marked.is_some() { return; }
        use crate::editor_ui::ToastKind;
        use crate::settings::tr;
        let whole = self.core.sel.is_collapsed();
        match self.core.format_json_selection(format) {
            // A whole block isn't left selected (that would raise the text toolbar): the caret at its start.
            Ok(true) => {
                if whole { self.core.sel = Selection::caret(self.core.ordered().0); }
                self.changed(window, cx)
            }
            Ok(false) => {},
            Err(JsonFormatError::Selection) => self.toast_kind(ToastKind::Info,
                tr("请选中正文或同一代码块中的纯文本 JSON", "Select plain-text JSON in the document body or within one code block"), cx),
            Err(JsonFormatError::Syntax(e)) if whole => self.toast_kind(ToastKind::Error, &crate::localized_format!(
                "JSON 格式有误（第 {} 行，第 {} 列）", "Invalid JSON (line {}, column {})", e.line(), e.column().max(1)), cx),
            Err(JsonFormatError::Syntax(e)) => self.toast_kind(ToastKind::Error, &crate::localized_format!(
                "JSON 格式有误（选区内第 {} 行，第 {} 列）", "Invalid JSON (line {}, column {} in the selection)", e.line(), e.column().max(1)), cx),
            Err(JsonFormatError::OutputTooLarge) => self.toast_kind(ToastKind::Error,
                tr("格式化后的 JSON 缩进过多", "The formatted JSON would contain too much indentation"), cx),
        }
    }

    fn on_copy(&mut self, _: &k::Copy, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.copy_selection(cx);
    }

    fn on_cut(&mut self, _: &k::Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || !self.copy_selection(cx) {
            return;
        }
        self.marked = None;
        if self.core.cell_sel.is_some() {
            self.core.table_clear_cells();
        } else if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else if self.core.caret_on_atomic() {
            self.core.backspace();
        } else {
            self.core.delete_selection();
        }
        self.changed(window, cx);
    }

    /// ⌘V. Our own copies paste as DocxXML; other apps' HTML is converted;
    /// images win over their text fallback; plain text is read as Markdown.
    fn on_paste(&mut self, _: &k::Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste(false, window, cx);
    }

    /// ⌘⇧V 粘贴为纯文本: the characters as they are, no Markdown parsing.
    fn on_paste_plain(&mut self, _: &k::PastePlain, window: &mut Window, cx: &mut Context<Self>) {
        self.paste(true, window, cx);
    }

    fn paste(&mut self, plain: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.marked = None;
        let fake = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().clone();
        let item = if fake.is_some() { None } else { cx.read_from_clipboard() };
        let (text, meta, image) = match (&fake, &item) {
            (Some(f), _) => (Some(f.text.clone()), None, (!f.images.is_empty()).then(|| f.images.iter().collect::<Vec<_>>())),
            (None, Some(item)) => {
                let s = item.entries().iter().find_map(|e| match e {
                    ClipboardEntry::String(s) => Some(s),
                    _ => None,
                });
                let images: Vec<_> = item.entries().iter().filter_map(|e| match e {
                    ClipboardEntry::Image(img) => Some(img),
                    _ => None,
                }).collect();
                let image = (!images.is_empty()).then_some(images);
                (s.map(|s| s.text().clone()), s.and_then(|s| s.metadata_json::<String>()), image)
            }
            (None, None) => return,
        };
        // A macOS file copy (including WeChat) can contain only native file
        // references. GPUI returns these before looking for bitmap data.
        let file_refs = item.as_ref().and_then(|item| item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(files) => Some(files.paths()),
            _ => None,
        }));
        // Over selected blocks (⌘A twice) the paste replaces them (#632), in one undo step.
        let over_blocks = self.core.in_block_mode();
        if over_blocks {
            self.core.begin_group();
            self.core.paste_over_block_sel();
        }
        let head = self.core.sel.head.block;
        let rich_target = head != TITLE && !self.core.is_code(head);
        // Into a Markdown file only what it can keep (no 高亮块, 分栏, attachments, 提醒 ...).
        let md = self.markdown;
        let keep = |b: Vec<Block>| if md { crate::markdown::keepable(b) } else { b };
        let internal = meta.and_then(|xml| docxml::parse(&xml).ok()).map(|d| keep(d.blocks)).filter(|b| !b.is_empty());
        let html = match &fake {
            Some(f) => f.html.clone(),
            // Math in the text keeps the HTML out (chat apps' HTML drops it), not in a spreadsheet's cells.
            None if !plain && internal.is_none() && rich_target
                && (!text.as_deref().is_some_and(crate::paste::has_math) || text.as_deref().and_then(crate::paste::tsv_table).is_some()) => {
                crate::clipboard::clipboard_html(item.as_ref())
            }
            None => None,
        };
        let html = html.filter(|_| !plain && rich_target).map(|h| {
            let mut b = keep(crate::paste::html_to_blocks(&h));
            super::image::localize_pasted_images(&mut b);
            b
        });
        let html = if plain || !rich_target { None } else { crate::paste::rich_paste(html, text.as_deref(), image.is_some()).map(keep).filter(|b| !b.is_empty()) };
        // HTML that only restates the text (a lone link to it, or the text
        // itself) pastes as text, so Markdown in it still converts.
        let restates = |b: &Vec<Block>| match (b.as_slice(), &text) {
            ([one], Some(t)) => {
                matches!(one.kind, BlockKind::Text)
                    && one.children.is_empty()
                    && one.text.text == t.trim()
                    && one.text.spans().all(|(_, m)| m.link.as_deref().is_none_or(|l| l == t.trim()) && Marks { link: None, ..m.clone() } == Marks::default())
            }
            _ => false,
        };
        if plain {
            // ⌘⇧V: 原样粘贴. Markdown markers stay literal here — `# title`
            // pastes as text, not as a heading. Anything that should become
            // structure goes through ⌘V, which is the parsing path.
            if let Some(s) = text.filter(|s| !s.is_empty()) {
                self.core.paste_text(&s);
            }
        } else if let Some(b) = internal {
            self.core.paste_blocks(b);
        } else if let Some(files) = file_refs.filter(|f| rich_target && !f.is_empty() && !f.iter().all(|p| super::image::is_local_image_file(p))) {
            // Files besides pictures (a PDF copied in the Finder; any file pasted on the web):
            // in as a drop puts them, the pictures first and the rest as attachments after them.
            let (files, target) = (files.to_vec(), self.caret_drop());
            self.slash = None;
            if over_blocks { self.core.end_group(); }
            return self.insert_files(&files, target, None, window, cx);
        } else if let Some(b) = html.filter(|b| !restates(b)) {
            let remote = super::image::pasted_remote(&b);
            if fake.is_none() { super::image::note_pasted_page(&remote, crate::clipboard::clipboard_source_url(item.as_ref())); }
            self.core.paste_blocks(b);
            self.adopt_pasted(remote, cx);
        } else if let Some(images) = image.filter(|_| rich_target) {
            let mut blocks = Vec::new();
            for img in images {
                match super::image::clipboard_image_data(img).and_then(|(bytes, ext)| super::image::image_block_from(&bytes, ext)) {
                    Ok(mut b) => { self.size_new_image(&mut b); blocks.push(b) }
                    Err(msg) => self.toast(msg, cx),
                }
            }
            if !blocks.is_empty() {
                // Split at the caret, replace the selection and keep a typing
                // position after the images, all in one undo step.
                blocks.push(Block::text(""));
                self.core.paste_blocks(blocks);
            }
        } else {
            let files = if !rich_target {
                None
            } else if let Some(paths) = file_refs.filter(|paths| !paths.is_empty()) {
                paths.iter().all(|p| super::image::is_local_image_file(p)).then(|| paths.to_vec())
            } else {
                text.as_deref().and_then(|s| {
                    s.lines().map(str::trim).filter(|line| !line.is_empty())
                        .map(super::image::local_image_path).collect::<Option<Vec<_>>>()
                }).filter(|paths| !paths.is_empty())
            };
            if let Some(files) = files {
                let mut blocks = Vec::new();
                for file in files {
                    match super::image::image_block_from_file(&file) {
                        Ok(mut b) => { self.size_new_image(&mut b); blocks.push(b) }
                        Err(msg) => self.toast(msg, cx),
                    }
                }
                if !blocks.is_empty() {
                    blocks.push(Block::text(""));
                    self.core.paste_blocks(blocks);
                }
            } else if let Some(s) = text.filter(|s| !s.is_empty()) {
                self.core.paste_markdown(&s);
            }
        }
        if over_blocks { self.core.end_group(); }
        if let Some(msg) = self.core.notice.take() {
            self.toast(msg, cx);
        }
        self.slash = None;
        self.changed(window, cx);
    }

    fn on_undo(&mut self, _: &k::Undo, window: &mut Window, cx: &mut Context<Self>) {
        // a comment just deleted comes back first (comments are outside the page's history)
        if self.undo_comment_delete(window, cx) {
            return;
        }
        if !self.guard(window, cx) {
            return;
        }
        self.cancel_crop(cx);
        self.slash = None;
        self.marked = None;
        self.core.undo();
        self.changed(window, cx);
    }

    fn on_redo(&mut self, _: &k::Redo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.cancel_crop(cx);
        self.slash = None;
        self.marked = None;
        self.core.redo();
        self.changed(window, cx);
    }

    fn on_save(&mut self, _: &k::Save, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.core.break_coalescing();
        cx.emit(EditorEvent::Save);
    }

    fn on_add_comment(&mut self, _: &k::AddComment, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) { self.start_comment(window, cx); }
    }

    fn on_bold(&mut self, _: &k::Bold, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Bold, window, cx);
        }
    }

    fn on_italic(&mut self, _: &k::Italic, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Italic, window, cx);
        }
    }

    fn on_underline(&mut self, _: &k::Underline, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Underline, window, cx);
        }
    }

    fn on_strike(&mut self, _: &k::Strike, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Strike, window, cx);
        }
    }

    fn on_inline_code(&mut self, _: &k::InlineCode, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Code, window, cx);
        }
    }

    fn on_link(&mut self, _: &k::Link, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.link_from_selection(window, cx);
        }
    }

    fn on_insert_reminder(&mut self, _: &k::InsertReminder, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.insert_new_reminder(window, cx);
        }
    }

    fn on_apply_last_color(&mut self, _: &k::ApplyLastColor, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            let (t, b) = self.last_color.clone();
            self.apply_color(Some(t), Some(b), window, cx);
        }
    }

    fn turn_key(&mut self, kind: BlockKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.turn(kind, true, window, cx);
        }
    }

    fn on_turn_text(&mut self, _: &k::TurnText, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Text, w, cx)
    }
    fn on_turn_h1(&mut self, _: &k::TurnH1, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(1), w, cx)
    }
    fn on_turn_h2(&mut self, _: &k::TurnH2, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(2), w, cx)
    }
    fn on_turn_h3(&mut self, _: &k::TurnH3, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(3), w, cx)
    }
    fn on_turn_h4(&mut self, _: &k::TurnH4, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(4), w, cx)
    }
    fn on_turn_h5(&mut self, _: &k::TurnH5, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(5), w, cx)
    }
    fn on_turn_h6(&mut self, _: &k::TurnH6, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(6), w, cx)
    }
    fn on_turn_h7(&mut self, _: &k::TurnH7, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(7), w, cx)
    }
    fn on_turn_h8(&mut self, _: &k::TurnH8, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(8), w, cx)
    }
    fn on_turn_h9(&mut self, _: &k::TurnH9, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(9), w, cx)
    }
    fn on_turn_ordered(&mut self, _: &k::TurnOrdered, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Ordered { seq: None }, w, cx)
    }
    fn on_turn_bullet(&mut self, _: &k::TurnBullet, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Bullet, w, cx)
    }
    fn on_turn_todo(&mut self, _: &k::TurnTodo, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Todo { done: false }, w, cx)
    }
    fn on_turn_code(&mut self, _: &k::TurnCode, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::code_block("Plain Text"), w, cx)
    }
    fn on_turn_quote(&mut self, _: &k::TurnQuote, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Quote, w, cx)
    }

    fn on_insert_divider(&mut self, _: &k::InsertDivider, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.core.clear_block_sel();
            self.run_slash(SlashKind::Divider, window, cx);
        }
    }

    fn on_insert_table(&mut self, _: &k::InsertTable, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.core.clear_block_sel();
            self.run_slash(SlashKind::Table, window, cx);
        }
    }

    fn on_align_left(&mut self, _: &k::AlignLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.align(Align::Left, window, cx);
        }
    }

    fn on_align_center(&mut self, _: &k::AlignCenter, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.align(Align::Center, window, cx);
        }
    }

    fn on_align_right(&mut self, _: &k::AlignRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.align(Align::Right, window, cx);
        }
    }

    fn on_align_justify(&mut self, _: &k::AlignJustify, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.align(Align::Justify, window, cx);
        }
    }

    fn move_block_by(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.core.selected_blocks();
        let (Some(first), Some(last)) = (ids.first().copied(), ids.last().copied()) else { return };
        // Swap with the sibling before / after the selected range.
        let Some(path) = core::find_path(&self.core.doc.blocks, if down { last } else { first }) else { return };
        let siblings: Vec<BlockId> = match core::parent_path(&path) {
            None => self.core.doc.blocks.iter().map(|b| b.id).collect(),
            Some(pp) => match core::block_at(&self.core.doc.blocks, pp) {
                Some(p) => match (&p.kind, path.last()) {
                    (BlockKind::Table(t), Some(core::Seg::Cell(r, c, _))) => t.rows[*r][*c].blocks.iter().map(|b| b.id).collect(),
                    _ => p.children.iter().map(|b| b.id).collect(),
                },
                None => return,
            },
        };
        let Some(i) = siblings.iter().position(|x| *x == if down { last } else { first }) else { return };
        let other = if down { siblings.get(i + 1).copied() } else { i.checked_sub(1).map(|k| siblings[k]) };
        if let Some(o) = other {
            self.core.move_block(o, if down { first } else { last }, !down);
        }
        self.changed(window, cx);
    }

    fn on_move_block_up(&mut self, _: &k::MoveBlockUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.move_block_by(false, window, cx);
        }
    }

    fn on_move_block_down(&mut self, _: &k::MoveBlockDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.move_block_by(true, window, cx);
        }
    }

    /// Attach every editor action to the root element.
    pub fn register_actions(&self, d: Div, cx: &mut Context<Self>) -> Div {
        d.on_action(guard(cx, Self::on_move_left))
            .on_action(guard(cx, Self::on_move_right))
            .on_action(guard(cx, Self::on_move_up))
            .on_action(guard(cx, Self::on_move_down))
            .on_action(guard(cx, Self::on_select_left))
            .on_action(guard(cx, Self::on_select_right))
            .on_action(guard(cx, Self::on_select_up))
            .on_action(guard(cx, Self::on_select_down))
            .on_action(guard(cx, Self::on_word_left))
            .on_action(guard(cx, Self::on_word_right))
            .on_action(guard(cx, Self::on_select_word_left))
            .on_action(guard(cx, Self::on_select_word_right))
            .on_action(guard(cx, Self::on_line_start))
            .on_action(guard(cx, Self::on_line_end))
            .on_action(guard(cx, Self::on_select_line_start))
            .on_action(guard(cx, Self::on_select_line_end))
            .on_action(guard(cx, Self::on_doc_start))
            .on_action(guard(cx, Self::on_doc_end))
            .on_action(guard(cx, Self::on_select_to_doc_start))
            .on_action(guard(cx, Self::on_select_to_doc_end))
            .on_action(guard(cx, |e, _: &k::VimCtrlR, w, cx| e.vim_ctrl('r', w, cx)))
            .on_action(guard(cx, |e, _: &k::VimCtrlD, w, cx| e.vim_ctrl('d', w, cx)))
            .on_action(guard(cx, |e, _: &k::VimCtrlU, w, cx| e.vim_ctrl('u', w, cx)))
            .on_action(guard(cx, |e, _: &k::VimCtrlO, w, cx| e.vim_ctrl('o', w, cx)))
            .on_action(guard(cx, |e, _: &k::VimCtrlI, w, cx| e.vim_ctrl('i', w, cx)))
            .on_action(guard(cx, Self::on_backspace))
            .on_action(guard(cx, Self::on_delete))
            .on_action(guard(cx, Self::on_delete_word_back))
            .on_action(guard(cx, Self::on_delete_word_forward))
            .on_action(guard(cx, Self::on_delete_to_line_start))
            .on_action(guard(cx, Self::on_enter))
            .on_action(guard(cx, Self::on_soft_break))
            .on_action(guard(cx, Self::on_toggle_todo))
            .on_action(guard(cx, Self::on_tab))
            .on_action(guard(cx, Self::on_shift_tab))
            .on_action(guard(cx, Self::on_escape))
            .on_action(guard(cx, Self::on_select_all))
            .on_action(guard(cx, Self::on_copy))
            .on_action(guard(cx, Self::on_copy_markdown))
            .on_action(guard(cx, Self::on_space_cjk))
            .on_action(guard(cx, |e, _: &k::FormatJson, w, cx| e.format_json(JsonFormat::Pretty, w, cx)))
            .on_action(guard(cx, |e, _: &k::CompactJson, w, cx| e.format_json(JsonFormat::Compact, w, cx)))
            .on_action(guard(cx, Self::on_cut))
            .on_action(guard(cx, Self::on_paste))
            .on_action(guard(cx, Self::on_paste_plain))
            .on_action(guard(cx, Self::on_undo))
            .on_action(guard(cx, Self::on_redo))
            .on_action(guard(cx, Self::on_save))
            .on_action(guard(cx, Self::on_bold))
            .on_action(guard(cx, Self::on_add_comment))
            .on_action(guard(cx, Self::on_italic))
            .on_action(guard(cx, Self::on_underline))
            .on_action(guard(cx, Self::on_strike))
            .on_action(guard(cx, Self::on_inline_code))
            .on_action(guard(cx, Self::on_link))
            .on_action(guard(cx, Self::on_apply_last_color))
            .on_action(guard(cx, Self::on_insert_reminder))
            .on_action(guard(cx, Self::on_turn_text))
            .on_action(guard(cx, Self::on_turn_h1))
            .on_action(guard(cx, Self::on_turn_h2))
            .on_action(guard(cx, Self::on_turn_h3))
            .on_action(guard(cx, Self::on_turn_h4))
            .on_action(guard(cx, Self::on_turn_h5))
            .on_action(guard(cx, Self::on_turn_h6))
            .on_action(guard(cx, Self::on_turn_h7))
            .on_action(guard(cx, Self::on_turn_h8))
            .on_action(guard(cx, Self::on_turn_h9))
            .on_action(guard(cx, Self::on_turn_ordered))
            .on_action(guard(cx, Self::on_turn_bullet))
            .on_action(guard(cx, Self::on_turn_todo))
            .on_action(guard(cx, Self::on_turn_code))
            .on_action(guard(cx, Self::on_turn_quote))
            .on_action(guard(cx, Self::on_insert_divider))
            .on_action(guard(cx, Self::on_insert_table))
            .on_action(guard(cx, Self::on_align_left))
            .on_action(guard(cx, Self::on_align_center))
            .on_action(guard(cx, Self::on_align_right))
            .on_action(guard(cx, Self::on_align_justify))
            .on_action(guard(cx, Self::on_move_block_up))
            .on_action(guard(cx, Self::on_move_block_down))
    }

    // ---- mouse

    /// The text position under `p`, and whether it is the end of a wrapped row
    /// (the caret is drawn there rather than at the next row's start).
    fn pos_at(&self, p: Point<Pixels>) -> Option<(Pos, bool)> {
        let us = self.core.units();
        let atomic = {
            let bb = self.block_bounds.borrow();
            us.iter().filter(|u| !u.text).find(|u| bb.get(&u.id).is_some_and(|b| b.contains(&p))).map(|u| u.id)
        };
        if let Some(id) = atomic {
            return Some((Pos::new(id, 0), false));
        }
        // A pinned header row covers the rows scrolled under it.
        let pinned = self.tables.stuck.borrow().iter().find(|(_, b)| b.contains(&p)).map(|(t, _)| *t);
        let ids: Vec<BlockId> = match pinned.and_then(|t| self.core.table(t)) {
            Some(t) => super::table::first_row_text(t),
            None => us.iter().filter(|u| u.text).map(|u| u.id).collect(),
        };
        let (mut pos, mut at_row_end) = hit_test(&self.cache, p, &ids)?;
        // In a tall row, the nearest text can belong to a different cell.
        // Resolve the clicked grid slot first so a click starts in that cell.
        if let Some((table, _, _)) = self.core.cell_of(pos.block)
            && let Some((r, c)) = self.slot_at(table, if pinned == Some(table) {
                self.tables.geo.borrow().get(&(table, false, 0)).map(|b| point(p.x, b.center().y)).unwrap_or(p)
            } else { p }, false)
            && let Some(t) = self.core.table(table)
        {
            let (r, c) = t.origin(if pinned == Some(table) { 0 } else { r }, c);
            let cell_ids: Vec<_> = ids.iter().copied().filter(|id| self.core.cell_of(*id) == Some((table, r, c))).collect();
            if let Some((cell_pos, cell_row_end)) = hit_test(&self.cache, p, &cell_ids) {
                let last = cell_ids.iter().rev().find(|id| self.cache.borrow().contains_key(id)).copied();
                (pos, at_row_end) = if let Some(id) = last
                    && self.cache.borrow().get(&id).is_some_and(|l| p.y > l.bounds.bottom())
                {
                    (Pos::new(id, self.core.len_of(id)), false)
                } else {
                    (cell_pos, cell_row_end)
                };
            }
        }
        Some((Pos::new(pos.block, pos.offset.min(self.core.len_of(pos.block))), at_row_end))
    }

    pub fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.tables.quiet_caption = None;
        let was = self.core.sel.is_collapsed().then_some(self.core.sel.head);
        self.touch.menu = false;
        self.touch_down(ev, window, cx);
        self.reminder_blur(window, cx);
        self.menu = None;
        self.menu_hovered = false;
        self.slash = None;
        self.toolbar_hidden = false;
        self.marked = None;
        self.tables.danger = false;
        self.hide_link_card(cx);
        self.link_ui.target = None;
        self.link_ui.click = None;
        self.btn_press_reset();
        self.gap_press = None;
        self.marquee = None;
        // A click puts the caret where it lands, off the middle.
        self.tw_centred = false;
        if !ev.modifiers.shift && self.button_press(ev.position) {
            // The caret stays; the action runs on release.
            window.prevent_default();
            return cx.notify();
        }
        if ev.click_count == 1 && !ev.modifiers.shift && self.gap_at(ev.position).is_some() {
            // The paragraph comes on release (a drag inserts nothing).
            self.gap_press = Some(ev.position);
            self.core.clear_block_sel();
            return cx.notify();
        }
        let Some((pos, at_row_end)) = self.pos_at(ev.position) else { return };
        // A press on a cell's left edge selects that one cell (Feishu).
        if ev.click_count == 1
            && !ev.modifiers.shift
            && let Some(s) = self.cell_edge_at(pos.block, ev.position)
        {
            self.core.select_cells(s);
            self.goal_x = None;
            self.dragging = false;
            self.restart_blink(window, cx);
            return cx.notify();
        }
        let eq = self.cache.borrow().get(&pos.block).and_then(|l| l.equation_at(ev.position));
        if let Some(ix) = eq
            && !ev.modifiers.shift
            && !self.read_only
        {
            // Keep the root's focus tracking from taking focus back.
            window.prevent_default();
            return self.open_equation_editor(Pos::new(pos.block, ix), window, cx);
        }
        // A plain click opens a link (the caret still lands).
        if ev.click_count == 1 && !ev.modifiers.shift && self.link_under(ev.position).is_some() {
            self.link_press(pos);
        } else if ev.click_count == 1 && !ev.modifiers.shift && let Some((_, tag)) = self.tag_under(ev.position) {
            self.tag_press(tag);
        }
        self.core.clear_block_sel();
        self.goal_x = None;
        let text = self.core.text_of(pos.block).map(|t| t.text.clone()).unwrap_or_default();
        if ev.modifiers.shift {
            self.set_caret(pos, true);
            self.cell_drag_to(ev.position, cx);
        } else if ev.click_count == 2 && !text.is_empty() {
            let r = core::word_at(&text, pos.offset);
            self.set_caret(Pos::new(pos.block, r.start), false);
            self.core.sel.head = Pos::new(pos.block, r.end);
        } else if ev.click_count >= 3 {
            self.set_caret(Pos::new(pos.block, 0), false);
            self.core.sel.head = Pos::new(pos.block, text.len());
        } else {
            self.set_caret(pos, false);
            self.caret_row_end = at_row_end.then_some((pos.block, pos.offset));
        }
        self.touch_tap(was, ev.click_count, window, cx);
        // A click out of a `$x$` typed delimiters first makes it an equation.
        if self.core.equation_on_leave() { self.changed_preserving_viewport(window, cx); }
        // A finger moving pans the page: a tap starts no text drag (the handles do that).
        self.dragging = ev.click_count == 1 && (!self.touch.on || self.touch.pinned);
        // Beside the text column a drag selects blocks instead (the caret above is a click's).
        if self.dragging && !ev.modifiers.shift && self.beside_column(ev.position) {
            self.marquee = self.top_block_near(ev.position.y).map(|anchor| Marquee { from: ev.position, scroll: self.list.scroll_px_offset_for_scrollbar().y, anchor, on: false, at: ev.position });
        }
        self.restart_blink(window, cx);
        cx.notify();
    }

    /// Right-click on the page: the menu for what was hit.
    ///
    /// The selection rule is the one browsers keep getting wrong: a click
    /// *inside* the selection keeps it, anywhere else moves the caret and
    /// clears it. The menu then matches what its items will act on, and
    /// copy / cut never act on something the user can't see selected.
    pub fn on_right_click(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The page's own click handling must not also run.
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        // A context menu replaces whatever was open, like any other click.
        self.menu = None;
        self.spell.menu = None;
        self.menu_hovered = false;
        self.slash = None;
        self.marked = None;
        self.hide_link_card(cx);
        self.cm.ctx_thread = None;
        if self.read_only {
            // Nothing to change, but what is selected can still be copied.
            let Some((pos, _)) = self.pos_at(ev.position) else { return cx.notify() };
            self.cm.ctx_thread = self.comment_at(pos);
            let sel = self.core.selection_holds(pos);
            self.menu = Some(Menu::Ctx { pos: self.rel(ev.position), kind: CtxKind::ReadOnly { sel }, sub: None });
            return cx.notify();
        }
        self.dragging = false;
        self.gap_press = None;
        self.tables.danger = false;
        let Some((pos, at_row_end)) = self.pos_at(ev.position) else { return cx.notify() };
        // A table cell: 行 / 列 operations act on the slot under the pointer,
        // so the cell selection is left as it is (a multi-cell selection the
        // click sits inside stays, for 合并单元格).
        if let Some((block, row, col)) = self.core.cell_of(pos.block) {
            self.menu = Some(Menu::Ctx { pos: self.rel(ev.position), kind: CtxKind::Cell { block, row, col }, sub: None });
            return cx.notify();
        }
        // Nothing to put a caret in (image, file, divider, ...): the block menu
        // already has 剪切 / 复制 / 删除 and 在下方添加 for those.
        // The title is text too, though no block.
        if pos.block != TITLE && !self.core.block(pos.block).is_some_and(|b| b.kind.has_text()) {
            return self.open_block_menu(pos.block, false, window, cx);
        }
        let in_sel = self.core.selection_holds(pos);
        // commented words: the menu offers 删除评论 (飞书)
        self.cm.ctx_thread = self.comment_at(pos);
        // A word with a wavy line: selected, its corrections on top of the menu.
        if !in_sel && self.spell_right_click(pos, self.rel(ev.position), window, cx) { return }
        if !in_sel {
            self.core.clear_block_sel();
            self.set_caret(pos, false);
            self.caret_row_end = at_row_end.then_some((pos.block, pos.offset));
            self.restart_blink(window, cx);
        }
        let kind = if in_sel { CtxKind::Selection } else if pos.block == TITLE { CtxKind::Title } else { CtxKind::Caret };
        self.menu = Some(Menu::Ctx { pos: self.rel(ev.position), kind, sub: None });
        cx.notify();
    }

    /// Touch: a long press selects the word under it (as a double click does)
    /// and moving the finger extends the selection.
    pub(super) fn on_long_press(&mut self, ev: &LongPressEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.touched(cx);
        if ev.phase != TouchPhase::Moved { log::info!("touch: long press {:?} at {:?}", ev.phase, ev.position) }
        match ev.phase {
            TouchPhase::Started => {
                // A link: lifted over its menu, with where it leads.
                if self.hold_link(ev.position, cx) { window.prevent_default(); cx.stop_propagation(); return }
                let Some((pos, _)) = self.pos_at(ev.position) else { return };
                let text = self.core.text_of(pos.block).map(|t| t.text.clone()).unwrap_or_default();
                // An image: selected, for its toolbar (a tap opens it in the viewer).
                if crate::design::touch() && !self.read_only && matches!(self.core.kind_of(pos.block), Some(BlockKind::Image { .. })) {
                    crate::phone::haptic(crate::phone::Haptic::Medium);
                    window.focus(&self.focus, cx);
                    self.core.clear_block_sel();
                    self.set_caret(Pos::new(pos.block, 0), false);
                    window.prevent_default();
                    cx.stop_propagation();
                    return cx.notify();
                }
                // A divider ...: nothing to select or put a caret in.
                if pos.block != TITLE && !self.core.block(pos.block).is_some_and(|b| b.kind.has_text()) { return; }
                // On the caret, or on an empty line: the caret's menu (粘贴 / 选择 / 全选).
                if text.is_empty() || self.core.sel == Selection::caret(pos) {
                    window.focus(&self.focus, cx);
                    if text.is_empty() { self.core.clear_block_sel(); self.set_caret(pos, false); }
                    self.touch.menu = true;
                    window.prevent_default();
                    cx.stop_propagation();
                    return cx.notify();
                }
                self.touch.menu = false;
                window.focus(&self.focus, cx);
                self.core.clear_block_sel();
                self.goal_x = None;
                self.slash = None;
                self.marked = None;
                let r = core::word_at(&text, pos.offset);
                self.set_caret(Pos::new(pos.block, r.start), false);
                self.core.sel.head = Pos::new(pos.block, r.end);
                self.toolbar_hidden = false;
                self.long_press = true;
                crate::phone::haptic(crate::phone::Haptic::Medium);
                window.prevent_default();
                cx.stop_propagation();
                self.restart_blink(window, cx);
                cx.notify();
            }
            TouchPhase::Moved if self.long_press => self.drag_to(ev.position, cx),
            // Let go of a word or what the drag reached: its menu.
            TouchPhase::Ended | TouchPhase::Cancelled if self.long_press => {
                self.long_press = false;
                self.touch.menu = true;
                cx.notify();
            }
            _ => {}
        }
    }

    pub fn drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_at = Some(p);
        if self.marquee.is_some() {
            return self.marquee_to(p, cx);
        }
        if self.cell_drag_to(p, cx) {
            return;
        }
        if let Some((pos, at_row_end)) = self.pos_at(p)
            && pos != self.core.sel.head
        {
            self.core.sel.head = pos;
            // Dragging to the end of a line selects up to its last character.
            self.caret_row_end = at_row_end.then_some((pos.block, pos.offset));
            cx.notify();
        }
    }

    /// Whether `p` is in the page's margin, beside every top-level block as drawn (the handles'
    /// lane included): a drag from there is a marquee.
    fn beside_column(&self, p: Point<Pixels>) -> bool {
        let bb = self.block_bounds.borrow();
        let (l, r) = self.core.doc.blocks.iter().filter_map(|b| bb.get(&b.id)).fold((f32::MAX, f32::MIN), |(l, r), b| (l.min(f32::from(b.left())), r.max(f32::from(b.right()))));
        l <= r && self.list.viewport_bounds().contains(&p) && (f32::from(p.x) < l - 4. || f32::from(p.x) > r + 4.)
    }

    /// The top-level block drawn at height `y`, or the nearest one above or below.
    fn top_block_near(&self, y: Pixels) -> Option<BlockId> {
        let bb = self.block_bounds.borrow();
        let y = f32::from(y);
        self.core.doc.blocks.iter().filter_map(|b| bb.get(&b.id).map(|r| (b.id, r))).min_by(|(_, a), (_, b)| {
            let d = |r: &Bounds<Pixels>| (f32::from(r.top()) - y).max(y - f32::from(r.bottom())).max(0.);
            d(a).total_cmp(&d(b))
        }).map(|(id, _)| id)
    }

    /// A marquee's drag: past a few points the box draws, and the blocks from the one it started
    /// by to the one under the pointer are selected (Feishu), for 删除, 拖动, 复制 as a handle's are.
    fn marquee_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(m) = &mut self.marquee else { return };
        m.at = p;
        if !m.on {
            let d = p - m.from;
            if f32::from(d.x).hypot(f32::from(d.y)) <= 4. { return }
            m.on = true;
            self.link_ui.click = None;
            self.toolbar_hidden = true;
        }
        let anchor = m.anchor;
        if let Some(head) = self.top_block_near(p.y) { self.core.select_blocks(anchor, head); }
        cx.notify();
    }

    /// The marquee's box (window coordinates), its first corner moving with the page.
    pub(super) fn marquee_box(&self) -> Option<Bounds<Pixels>> {
        let m = self.marquee.filter(|m| m.on)?;
        let from = point(m.from.x, m.from.y + self.list.scroll_px_offset_for_scrollbar().y - m.scroll);
        Some(Bounds::from_corners(point(from.x.min(m.at.x), from.y.min(m.at.y)), point(from.x.max(m.at.x), from.y.max(m.at.y))))
    }

    /// A text drag held near the page's top or bottom edge (or past it) scrolls
    /// the page like a block drag does, 600px/s, and the selection follows
    /// (#132). Runs every frame; the pointer may not move meanwhile.
    pub(super) fn text_autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.drag_at.filter(|_| self.dragging) else { return };
        // Switching away mid-drag stops the page (as a block drag does).
        let active = window.is_window_active();
        if *self.drag_active.get_or_insert(active) && !active {
            self.drag_scrolled = None;
            return;
        }
        let v = self.list.viewport_bounds();
        let dir = if at.y < v.top() + px(20.) { -1. } else if at.y > v.bottom() - px(20.) { 1. } else { 0. };
        if dir == 0. {
            self.drag_scrolled = None;
            return;
        }
        // Last frame's layout already shows the rows scrolled in: extend to them.
        self.drag_to(at, cx);
        let now = web_time::Instant::now();
        let dt = self.drag_scrolled.map_or(0., |t| (now - t).as_secs_f32().min(0.05));
        self.drag_scrolled = Some(now);
        self.list.scroll_by(px(dir * 600. * dt));
        window.request_animation_frame();
    }

    /// Mouse-up (or a move without the button) ends a text drag. Events can
    /// arrive before the frame that registers the window-level drag listeners,
    /// so the element-level handlers call this too.
    pub fn end_drag(&mut self, p: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if self.dragging {
            if let Some(p) = p {
                self.drag_to(p, cx);
                self.link_release(cx);
            }
            self.link_ui.click = None;
            self.dragging = false;
            self.marquee = None;
            self.drag_at = None;
            self.drag_scrolled = None;
            self.drag_active = None;
            self.vim_after_pointer();
            cx.notify();
        }
    }

    pub fn on_hover_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.touch.moused() {
            cx.notify();
        }
        if self.resizing_image() {
            return match ev.pressed_button {
                Some(MouseButton::Left) => self.resize_to(ev.position.x, cx),
                _ => self.end_resize(cx),
            };
        }
        if self.crop_dragging() {
            return match ev.pressed_button {
                Some(MouseButton::Left) => self.crop_drag_to(ev.position, ev.modifiers.shift, cx),
                _ => self.end_crop_drag(cx),
            };
        }
        if self.block_drag.is_some() {
            return self.block_drag_move(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx);
        }
        if self.tables.drag.is_some() {
            return self.table_drag_move(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx);
        }
        if self.col_drag.is_some() {
            match ev.pressed_button {
                Some(MouseButton::Left) => self.col_drag_to(ev.position.x, cx),
                _ => self.end_col_drag(window, cx),
            }
            return;
        }
        if self.dragging {
            match ev.pressed_button {
                Some(MouseButton::Left) => self.drag_to(ev.position, cx),
                _ => self.end_drag(None, cx),
            }
        }
        let p = ev.position;
        // Typing hides the handle until the pointer reaches another block (飞书's:
        // a nudge over the line being typed in leaves it hidden).
        if self.typing && self.hover_target(p) != self.hover {
            self.typing = false;
            cx.notify();
        }
        // A clicked callout dropdown stays open until a selection or outside click.
        if matches!(self.menu, Some(Menu::CalloutColor { .. })) {
            return;
        }
        if self.read_only {
            return;
        }
        if ev.pressed_button.is_none() {
            self.image_hover(p, cx);
            self.link_hover(Some(p), cx);
            self.button_hover(Some(p), cx);
        }
        if ev.pressed_button.is_some() || matches!(self.menu, Some(Menu::Block { .. }) | Some(Menu::Add { .. })) {
            return;
        }
        // Over the floating outline: no block under it is hovered (its handle would sit on the panel).
        if self.cat_rect.get().is_some_and(|r| r.contains(&p)) {
            if self.hover.take().is_some() { cx.notify(); }
            return;
        }
        let best = self.hover_target(p);
        if best.is_some() && best != self.hover {
            self.hover = best;
            cx.notify();
        } else if best.is_none() {
            self.hover_left(p, cx);
        }
    }

    /// The pointer is off every block's reach (the margins, the 评论 pane, out
    /// of the page): the handle goes, as 飞书's does, unless the pointer is
    /// crossing the gap to the next line or is on the handle itself.
    pub(super) fn hover_left(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(id) = self.hover else { return };
        if self.dragging || self.block_drag.is_some() || matches!(self.menu, Some(Menu::Block { .. }) | Some(Menu::Add { .. })) {
            return;
        }
        let near = self.block_bounds.borrow().get(&id).is_some_and(|b| {
            Bounds::from_corners(point(b.left() - px(60.), b.top() - px(12.)), point(b.right(), b.bottom() + px(12.))).contains(&p)
        }) || self.handle_rect(id, self.is_empty_line(id)).is_some_and(|r| r.dilate(px(4.)).contains(&p));
        if !near {
            self.hover = None;
            cx.notify();
        }
    }

    /// The block whose handle `p` would show: the smallest handle target
    /// under it, or in the 60px left of one (its handle's reach, in a 分栏 column after the first).
    pub(super) fn hover_target(&self, p: Point<Pixels>) -> Option<BlockId> {
        let bb = self.block_bounds.borrow();
        let mut best: Option<(f32, BlockId)> = None;
        for id in &self.handle_targets {
            let Some(b) = bb.get(id) else { continue };
            let ext = Bounds::from_corners(point(b.left() - px(60.), b.top()), b.bottom_right());
            // A narrow handle (分栏) reaches no further than its column gap.
            if ext.contains(&p) && !(self.narrow_handle(*id) && p.x < b.left() + px(self.handle_dx(*id, false) - 2.)) {
                let area = f32::from(b.size.width) * f32::from(b.size.height);
                if best.is_none_or(|(a, _)| area < a) {
                    best = Some((area, *id));
                }
            }
        }
        best.map(|(_, id)| id)
    }

    /// Click in the empty area below the content: focus a trailing empty paragraph.
    pub fn on_click_below(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.read_only {
            return;
        }
        self.menu = None;
        self.slash = None;
        self.core.clear_block_sel();
        let id = self.core.trailing_line();
        self.set_caret(Pos::new(id, 0), false);
        cx.stop_propagation();
        self.changed(window, cx);
    }

    /// Handle (⋮⋮) click: select the block and open its menu; "+" opens the add panel.
    pub fn open_block_menu(&mut self, block: BlockId, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.slash = None;
        self.menu_hovered = false;
        if add {
            self.core.clear_block_sel();
            self.core.sel = Selection::caret(Pos::new(block, 0));
            // No autoSelect: nothing is highlighted until hover or ↑↓.
            self.menu = Some(Menu::Add { block, selected: usize::MAX });
            self.size_pick = (0, 0);
            self.slash_scroll.set_offset(Point::default());
        } else {
            self.core.select_block(block);
            self.menu = Some(Menu::Block { block, sub: None });
        }
        cx.notify();
    }

    pub fn block_menu_action(&mut self, block: BlockId, act: BlockAct, window: &mut Window, cx: &mut Context<Self>) {
        // The 标题行 / 标题列 switches flip in place; the menu stays open.
        if !matches!(act, BlockAct::HeaderRow | BlockAct::HeaderCol) {
            self.menu = None;
        }
        match act {
            BlockAct::Cut => {
                self.core.select_block(block);
                self.copy_selection(cx);
                self.core.delete_selected_blocks();
            }
            BlockAct::Copy => {
                self.core.select_block(block);
                self.copy_selection(cx);
            }
            BlockAct::Download => {
                if let Some(BlockKind::File(f)) = self.core.block(block).map(|b| b.kind.clone()) { self.download_file(&f, cx); }
                return cx.notify();
            }
            BlockAct::Delete => {
                self.core.select_block(block);
                self.core.delete_selected_blocks();
            }
            BlockAct::Json(f) => {
                self.core.block_sel = None;
                self.core.sel = Selection::caret(Pos::new(block, 0));
                return self.format_json(f, window, cx);
            }
            BlockAct::Comment => {
                self.core.select_block(block);
                return self.start_comment(window, cx);
            }
            BlockAct::Indent => {
                self.core.select_block(block);
                self.core.indent();
            }
            BlockAct::Outdent => {
                self.core.select_block(block);
                self.core.outdent();
            }
            BlockAct::Align(a) => {
                if a != Align::Justify || self.justify_allowed(block) {
                    self.core.set_align(&[block], a);
                }
            }
            BlockAct::Turn(kind) => {
                let kind = match kind {
                    BlockKind::Code { .. } => menus::code_block(&self.last_lang),
                    BlockKind::Callout { .. } => self.new_callout_kind(),
                    k => k,
                };
                // A callout's grid acts on its content; 高亮块 itself unwraps it.
                let children: Option<Vec<BlockId>> = self
                    .core
                    .block(block)
                    .filter(|b| matches!(b.kind, BlockKind::Callout { .. }))
                    .map(|b| b.children.iter().map(|c| c.id).collect());
                match children {
                    Some(ids) if matches!(kind, BlockKind::Callout { .. }) => self.core.unwrap_container(&ids),
                    Some(ids) => self.core.turn_into(&ids, kind),
                    None => self.core.turn_into(&[block], kind),
                }
                self.core.clear_block_sel();
                // The caret lands in the block that was turned, not wherever it was before.
                let sel = self.core.sel;
                if sel.anchor.block != block || sel.head.block != block {
                    let end = self.core.text_of(block).map_or(0, |t| t.len());
                    self.core.sel = Selection::caret(Pos::new(block, end));
                }
            }
            BlockAct::HeaderRow => self.core.table_toggle_header_row(block),
            BlockAct::HeaderCol => self.core.table_toggle_header_col(block),
            BlockAct::DistributeCols => self.core.table_distribute(block),
        }
        window.focus(&self.focus, cx);
        self.changed(window, cx);
    }

    pub fn scroll_to_block(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.reveal = Some((super::render::Reveal::Block(id), 0));
        if let Some(u) = self.core.units().iter().find(|u| u.id == id) {
            self.core.sel = Selection::caret(Pos::new(u.id, 0));
        }
        cx.notify();
    }

    // ---- typing

    fn type_text(&mut self, s: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.core.cell_sel = None;
        if s.is_empty() {
            self.core.delete_selection();
            return self.changed(window, cx);
        }
        let s = s.replace('\r', "\n");
        if s == "\n" {
            return;
        }
        self.core.insert_text(&s);
        self.vim.note_inserted_text(&s);
        if crate::settings::prefs().cjk_spacing { self.core.space_typed(s.len()); }
        if s == " " {
            let _ = self.core.markdown_block_shortcut() || self.core.markdown_divider() || self.core.autolink();
        } else if s == "-" {
            self.core.markdown_divider();
        }
        self.core.markdown_inline_shortcut();
        if s == "/" || s == "、" {
            self.maybe_open_slash(s.len());
        } else if let Some(c) = s.chars().last().filter(|c| matches!(c, '@' | '＠')) {
            self.maybe_open_mention(c.len_utf8());
        }
        self.toolbar_hidden = true;
        self.goal_x = None;
        self.changed(window, cx);
    }

    fn head_text(&self) -> Option<String> {
        if self.core.in_block_mode() {
            return None;
        }
        self.core.text_of(self.core.sel.head.block).map(|t| t.text.clone())
    }

    /// Selection reported to the platform: within the head block only.
    fn reported_range(&self, text: &str) -> (Range<usize>, bool) {
        let s = self.core.sel;
        let h = s.head.offset.min(text.len());
        if s.anchor.block == s.head.block {
            let a = s.anchor.offset.min(text.len());
            (a.min(h)..a.max(h), h < a)
        } else {
            (h..h, false)
        }
    }
}

#[derive(Clone, Copy)]
enum ListKey {
    Up,
    Down,
    /// ← / →: step through the icon grid; elsewhere they close the menu.
    Left,
    Right,
    Enter,
    Close,
    CloseAndPass,
}

#[derive(Clone, Copy)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
}

#[derive(Clone)]
pub enum BlockAct {
    Cut,
    Copy,
    /// An attachment's 下载 (the web's handle menu).
    Download,
    Delete,
    /// 评论 on the block.
    Comment,
    Indent,
    Outdent,
    Align(Align),
    Turn(BlockKind),
    /// A code block's 格式化 JSON / 压缩 JSON: the whole block.
    Json(JsonFormat),
    /// Tables: 设置为标题行 / 标题列, 均分列宽.
    HeaderRow,
    HeaderCol,
    DistributeCols,
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let t = self.head_text()?;
        let r = clamp_range(&t, from16(&t, range.start)..from16(&t, range.end));
        actual.replace(to16(&t, r.start)..to16(&t, r.end));
        Some(t[r].to_string())
    }

    /// The caret block's length: iOS (gpui_ios) brings up the keyboard only
    /// for a handler that reports one.
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.head_text()?.encode_utf16().count())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let t = self.head_text()?;
        let (r, reversed) = self.reported_range(&t);
        Some(UTF16Selection { range: to16(&t, r.start)..to16(&t, r.end), reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let (b, r) = self.marked.as_ref()?;
        if *b != self.core.sel.head.block {
            return None;
        }
        let t = self.core.text_of(*b)?;
        let r = live_marked(&t.text, Some(r.clone()))?;
        Some(to16(&t.text, r.start)..to16(&t.text, r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.pointer_hidden = true;
        if self.core.in_block_mode() || self.menu_holds_keys() {
            return;
        }
        let head = self.core.sel.head.block;
        if let Some((b, r)) = self.marked.take()
            && let Some(r) = self.core.text_of(b).and_then(|t| live_marked(&t.text, Some(r)))
        {
            self.core.sel = Selection { anchor: Pos::new(b, r.start), head: Pos::new(b, r.end) };
        } else if let Some(r16) = range
            && let Some(t) = self.head_text()
        {
            let (rep, _) = self.reported_range(&t);
            let r = from16(&t, r16.start)..from16(&t, r16.end);
            if r != rep {
                self.core.sel = Selection { anchor: Pos::new(head, r.start), head: Pos::new(head, r.end) };
            }
        }
        self.type_text(text, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_sel: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_hidden = true;
        if self.core.in_block_mode() {
            return;
        }
        if self.core.text_of(self.core.sel.head.block).is_none() || self.core.sel.head.block != self.core.sel.anchor.block {
            // Atomic caret or a cross-block selection: clear it first.
            if !self.core.sel.is_collapsed() {
                self.core.delete_selection();
            }
            if self.core.text_of(self.core.sel.head.block).is_none() {
                self.core.insert_text("");
            }
        }
        let head = self.core.sel.head.block;
        let t = self.core.text_of(head).map(|t| t.text.clone()).unwrap_or_default();
        let marked = self.marked.as_ref().filter(|(b, _)| *b == head).and_then(|(_, r)| live_marked(&t, Some(r.clone())));
        let r = clamp_range(&t, match (marked, range) {
            (Some(r), _) => r,
            (_, Some(r16)) => from16(&t, r16.start)..from16(&t, r16.end),
            _ => self.reported_range(&t).0,
        });
        self.core.replace_in_block(head, r.clone(), text);
        self.marked = (!text.is_empty()).then(|| (head, r.start..r.start + text.len()));
        if let Some(ns) = new_sel {
            let t2 = self.core.text_of(head).map(|t| t.text.clone()).unwrap_or_default();
            let base = to16(&t2, r.start);
            let a = from16(&t2, base + ns.start);
            let b = from16(&t2, base + ns.end);
            self.core.sel = Selection { anchor: Pos::new(head, a), head: Pos::new(head, b) };
        }
        // The "/" menu filters by what is being composed too (`table`, `biao` before the input
        // method commits it), as by typed text; it closes only on what would close it then.
        self.sync_slash();
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let head = self.core.sel.head.block;
        let t = self.core.text_of(head)?.text.clone();
        let cache = self.cache.borrow();
        let l = cache.get(&head)?;
        let at = |ix: usize| {
            if self.caret_row_end == Some((head, ix)) { l.position_at_row_end(ix) } else { l.position_for(ix) }
        };
        let a = at(from16(&t, range.start));
        let b = at(from16(&t, range.end));
        let r = Bounds::from_corners(a, point(b.x.max(a.x), b.y + l.line_height));
        Some(r)
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let head = self.core.sel.head.block;
        let t = self.core.text_of(head)?.text.clone();
        let cache = self.cache.borrow();
        let l = cache.get(&head)?;
        Some(to16(&t, l.index_for(p).min(t.len())))
    }
}

/// An editor action handler that stands aside while 倒计时设置 holds the
/// keyboard (the dialog sits inside the editor's key context).
fn guard<A: Action, F: Fn(&mut Editor, &A, &mut Window, &mut Context<Editor>) + 'static>(
    cx: &mut Context<Editor>,
    f: F,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    cx.listener(move |e, a: &A, w, cx| {
        if e.cd.dialog.is_none() && !e.tables_focused(w, cx) {
            f(e, a, w, cx)
        } else {
            cx.propagate()
        }
    })
}

impl Editor { pub(crate) fn refresh_theme(&mut self) { self.items_key = None; self.menu = None; } }

/// A blank `.sqlite` in the library's assets for a new 数据库 block; its path relative to the library.
#[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
fn new_table_file() -> Option<String> {
    let name = format!("{}.sqlite", uuid::Uuid::new_v4());
    let path = crate::store::Store::assets_dir().join(&name);
    crate::table::sqlite::create(&path, &crate::table::blank_base()).ok()?;
    fdl_core::paths::portable_in(&path, &crate::store::Store::active_dir())
}
#[cfg(all(target_family = "wasm", not(feature = "web-library")))]
fn new_table_file() -> Option<String> { None }
