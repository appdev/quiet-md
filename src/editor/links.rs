//! 双向链接: the @文档 panel and the 子文档 / 反向引用 / 本文引用 list at the
//! end of the document. The library side (titles, who links here) comes from the
//! workspace (`Editor::set_links`).

use std::collections::HashSet;
use std::rc::Rc;

use super::core::{Pos, Selection};
use super::overlays::at;
use super::view::{Editor, EditorEvent};
use crate::settings::display_title;
use crate::model::{BlockId, DocLink};
use crate::editor_theme::Theme;
use crate::editor_ui::{TipExt, icon, ui_text};
use crate::design::{Button, ButtonSize, MenuItem, Popover, color};
use gpui::{prelude::FluentBuilder, *};
use crate::design::Pointer;

#[derive(Clone, Debug, PartialEq)]
pub struct DocRef {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
    /// A folder rather than a document (the library's `meta.folder`).
    pub folder: bool,
    /// A file titled by its name (a 数据表, a 画板, Markdown): its glyph (`search::file_glyph`).
    pub glyph: Option<&'static str>,
    pub modified: u64,
    pub opened: u64,
    /// Its 属性 aliases: @ finds it by them too.
    pub aliases: Vec<String>,
}

/// A document linking here, with the paragraphs that do.
#[derive(Clone, Debug, PartialEq)]
pub struct Backlink {
    pub id: String,
    pub lines: Vec<DocLink>,
}

/// A child page under the open document (子文档), as its sidebar row shows it.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Child {
    pub id: String,
    pub title: String,
    pub glyph: Glyph,
}

/// The sidebar row's icon.
#[derive(Clone, Debug, PartialEq, Hash)]
pub enum Glyph {
    Folder,
    /// A file named by its file (an image, a PDF…): `search::file_glyph`.
    File(&'static str),
    Emoji(String),
    Doc,
}

/// The reference list's tabs, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Children,
    Back,
    Refs,
}

impl Tab {
    /// The tab shown: the chosen one while it still has a reason to be there,
    /// else 子文档 when there are any, else 反向引用 unless only 本文引用 has
    /// something; `None` when there is nothing in any of them.
    pub fn shown(chosen: Option<Tab>, children: usize, back: usize, refs: usize) -> Option<Tab> {
        if children + back + refs == 0 {
            return None;
        }
        match chosen {
            Some(Tab::Children) if children == 0 => {}
            Some(t) => return Some(t),
            None => {}
        }
        Some(if children > 0 { Tab::Children } else if back == 0 && refs != 0 { Tab::Refs } else { Tab::Back })
    }
}

#[derive(Default)]
pub struct Links {
    /// The library, the open document included.
    pub docs: Rc<Vec<DocRef>>,
    pub me: String,
    pub backlinks: Vec<Backlink>,
    /// 子文档: the pages under this one in the sidebar, in its order.
    pub children: Vec<Child>,
    /// 显示引用列表 off.
    pub hidden: bool,
    /// The chosen tab; unset follows the counts (`Tab::shown`).
    pub tab: Option<Tab>,
    pub collapsed: HashSet<String>,
    /// 查看更多 clicked, per tab (`Tab as usize`).
    pub more: [bool; 3],
    /// Bumped when a title changes (links re-shape).
    pub generation: u64,
    /// 本文引用, cached against `core.generation`.
    refs: (Option<u64>, Vec<String>),
}

/// The open @ panel: `trigger` is the byte offset of the "@", the query is
/// `text[start..caret]`.
#[derive(Clone, Debug)]
pub struct Mention {
    pub block: BlockId,
    pub trigger: usize,
    pub start: usize,
    pub selected: usize,
}

const INIT_RENDER: usize = 10;
/// The reference list sits in the page with crisp corners: the box at 5,
/// hover backgrounds inside it at 4.
const CARD: f32 = 5.;
const ROW: f32 = 4.;

/// Folders and documents share the @ panel and the reference list; a folder
/// gets the outline folder glyph on a blue tile, drawn in the page glyph's line color.
fn folder_avatar(size: f32) -> Div { glyph_tile("folder", size) }

/// A glyph on the blue tile: folders, and files titled by their names.
fn glyph_tile(glyph: &str, size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(size / 5.))
        .bg(Theme::primary_500())
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::icon(glyph, size * 0.625, Theme::bg_body()))
}

/// A document's glyph in the @ panels: its emoji, the folder tile, or the blue page.
pub(super) fn doc_avatar(d: &DocRef, size: f32) -> AnyElement {
    if d.folder { return folder_avatar(size).into_any_element() }
    if let Some(g) = d.glyph { return glyph_tile(g, size).into_any_element() }
    match &d.icon {
        Some(e) => div().size(px(size)).flex_none().flex().items_center().justify_center().text_size(px(size * 0.75)).child(e.clone()).into_any_element(),
        None => div().relative().flex_none().size(px(size))
            .child(icon("doc-blue", size, Theme::primary_500()).absolute())
            .child(icon("doc-blue-lines", size, Theme::bg_body()).absolute())
            .into_any_element(),
    }
}

impl Links {
    fn doc(&self, id: &str) -> Option<&DocRef> {
        self.docs.iter().find(|d| d.id == id)
    }
}

impl Editor {
    pub fn set_links(&mut self, me: String, docs: Vec<DocRef>, backlinks: Vec<Backlink>, children: Vec<Child>, hidden: bool, cx: &mut Context<Self>) {
        let l = &mut self.links;
        if l.me != me {
            *l = Links { generation: l.generation, ..Links::default() };
            l.me = me;
        }
        if *l.docs != docs {
            let titles = docs.iter().map(|d| (d.id.clone(), (d.title.clone(), d.icon.clone()))).collect();
            super::text::DOC_TITLES.with(|t| *t.borrow_mut() = titles);
            l.docs = Rc::new(docs);
            l.generation += 1;
        }
        l.backlinks = backlinks;
        l.children = children;
        l.hidden = hidden;
        cx.notify();
    }

    /// Distinct link targets of the open document, in order.
    pub(super) fn doc_refs(&mut self) -> &[String] {
        if self.links.refs.0 != Some(self.core.generation) {
            let mut seen = HashSet::new();
            let refs = self.core.doc.doc_links().into_iter().map(|l| l.target).filter(|t| seen.insert(t.clone())).collect();
            self.links.refs = (Some(self.core.generation), refs);
        }
        &self.links.refs.1
    }

    /// The bottom list's state, for the row key.
    pub(super) fn links_key(&mut self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.doc_refs().hash(&mut h);
        let l = &self.links;
        (l.generation, l.hidden, l.tab, l.more, l.backlinks.len(), &l.children).hash(&mut h);
        for b in &l.backlinks {
            (&b.id, b.lines.len(), l.collapsed.contains(&b.id)).hash(&mut h);
            for d in &b.lines {
                (d.block, &d.line).hash(&mut h);
            }
        }
        h.finish() | 1
    }

    // ---- @ panel

    pub(super) fn maybe_open_mention(&mut self, trigger_len: usize) {
        let h = self.core.sel.head;
        if h.block == crate::editor::core::TITLE || self.core.is_code(h.block) || h.offset < trigger_len {
            return;
        }
        if !self.core.kind_of(h.block).is_some_and(|k| k.has_text()) {
            return;
        }
        self.mention = Some(Mention { block: h.block, trigger: h.offset - trigger_len, start: h.offset, selected: 0 });
        self.mention_scroll.set_offset(Point::default());
    }

    pub(super) fn sync_mention(&mut self) {
        let Some(m) = self.mention.clone() else { return };
        let sel = self.core.sel;
        let text = self.core.text_of(m.block).map(|t| t.text.clone()).unwrap_or_default();
        let query = text.get(m.start..sel.head.offset.max(m.start)).unwrap_or("");
        let close = !sel.is_collapsed()
            || self.core.in_block_mode()
            || sel.head.block != m.block
            || sel.head.offset < m.start
            || sel.head.offset > text.len()
            || !matches!(text.get(m.trigger..m.start), Some("@") | Some("＠"))
            || query.contains('\n')
            || query.chars().count() > 40
            || (query.ends_with(' ') && self.mention_results().is_empty());
        if close {
            self.mention = None;
            return;
        }
        let n = self.mention_results().len();
        if let Some(m) = &mut self.mention {
            m.selected = m.selected.min(n.saturating_sub(1));
        }
    }

    fn mention_query(&self) -> String {
        let Some(m) = &self.mention else { return String::new() };
        let text = self.core.text_of(m.block).map(|t| t.text.as_str()).unwrap_or("");
        text.get(m.start..self.core.sel.head.offset).unwrap_or("").trim().to_string()
    }

    /// Matching documents: the most recently opened first, or title matches.
    fn mention_results(&self) -> Vec<DocRef> { self.doc_matches(&self.mention_query()) }

    /// Documents for an @ query (the panel here and in a comment's box).
    pub(super) fn doc_matches(&self, q: &str) -> Vec<DocRef> {
        let q = q.to_lowercase();
        let mut out: Vec<DocRef> = self.links.docs.iter().filter(|d| d.id != self.links.me).cloned().collect();
        if q.is_empty() {
            out.sort_by(|a, b| b.opened.cmp(&a.opened).then(b.modified.cmp(&a.modified)));
        } else {
            out.retain(|d| { let t = display_title(&d.title); t.to_lowercase().contains(&q) || fdl_core::spell::matches(&t, &q) || d.aliases.iter().any(|a| a.to_lowercase().contains(&q)) });
            out.sort_by_key(|e| std::cmp::Reverse(e.modified));
        }
        out.truncate(20);
        out
    }

    /// Keys while the @ panel is open. Returns true when consumed.
    pub(super) fn mention_key(&mut self, up: Option<bool>, enter: bool, close: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.mention.clone() else { return false };
        if close {
            self.mention = None;
            cx.notify();
            return true;
        }
        let results = self.mention_results();
        if let Some(up) = up {
            let n = results.len().max(1);
            let v = if up { (m.selected + n - 1) % n } else { (m.selected + 1) % n };
            if let Some(m) = &mut self.mention {
                m.selected = v;
            }
            self.mention_scroll.scroll_to_item(v);
            cx.notify();
            return true;
        }
        if enter {
            match results.get(m.selected) {
                Some(d) => self.pick_mention(d.clone(), window, cx),
                None => self.mention = None,
            }
            cx.notify();
            return true;
        }
        false
    }

    fn pick_mention(&mut self, d: DocRef, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mention.take() else { return };
        let head = self.core.sel.head;
        self.core.sel = Selection { anchor: Pos::new(m.block, m.trigger), head };
        let link = crate::model::InlineDocLink { id: d.id, title: display_title(&d.title).to_string() };
        if self.core.insert_doc_link(&link).is_none() {
            self.core.sel = Selection::caret(head);
        }
        self.changed(window, cx);
    }

    /// 280 wide, the documents as 48px options, in the editor's list
    /// popover (grey row highlight).
    pub(super) fn mention_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.mention.as_ref()?;
        let (p, lh) = self.point_of(Pos::new(m.block, m.trigger))?;
        let q = self.mention_query();
        let results = self.mention_results();
        let pad = crate::design::menu::PAD;
        let mut list = crate::design::scroll::make_room(div().id("mention-list").max_h(px(366.)).overflow_y_scroll().track_scroll(&self.mention_scroll).py(px(pad)).flex().flex_col(), "mention-list", pad).child(crate::design::scroll::bar("mention-list", &self.mention_scroll, crate::design::geo().menu_r));
        if results.is_empty() {
            list = list.child(div().p(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(Theme::text_caption()).child(ui_text(crate::settings::text("没有匹配结果，换个关键词试试吧"))));
        }
        for (k, d) in results.into_iter().enumerate() {
            let title = display_title(&d.title).to_string();
            let mut runs = vec![];
            let lower = title.to_lowercase();
            if let Some(at) = (!q.is_empty()).then(|| lower.find(&q.to_lowercase())).flatten().filter(|&a| title.is_char_boundary(a) && title.is_char_boundary(a + q.len())) {
                runs.push((0..at, Theme::text()));
                runs.push((at..at + q.len(), Theme::primary_500()));
                runs.push((at + q.len()..title.len(), Theme::text()));
            } else {
                runs.push((0..title.len(), Theme::text()));
            }
            let font = window.text_style().font();
            let hl: Vec<TextRun> = runs
                .into_iter()
                .filter(|(r, _)| !r.is_empty())
                .map(|(r, c)| TextRun { len: r.len(), font: font.clone(), color: c, background_color: None, underline: None, strikethrough: None })
                .collect();
            let avatar = doc_avatar(&d, 32.);
            let pick = d.clone();
            list = list.child(
                MenuItem::new(("mention", k))
                    .h(px(48.))
                    .selected(k == m.selected)
                    .leading(avatar)
                    .on_mouse_move(cx.listener(move |e, _: &MouseMoveEvent, _, cx| {
                        if let Some(m) = &mut e.mention
                            && m.selected != k
                        {
                            m.selected = k;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.pick_mention(pick.clone(), window, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .line_height(px(20.))
                                    .text_color(Theme::text())
                                    .truncate()
                                    .child(StyledText::new(title).with_runs(hl)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(Theme::text_placeholder())
                                    .truncate()
                                    .child(ui_text(crate::localized_format!("最近修改：{}", "Last modified: {}", crate::editor_ui::format_ago(d.modified)))),
                            ),
                    ),
            );
        }
        let el = Popover::new("mention-box")
            .w(px(280.) + crate::design::scroll::room("mention-list", pad))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list);
        let vh = f32::from(window.viewport_size().height);
        let below = point(p.x, p.y + lh);
        Some(if vh - f32::from(below.y) < 380. { at(self.rel(p), Anchor::BottomLeft, el) } else { at(self.rel(below), Anchor::TopLeft, el) })
    }

    // ---- 子文档 / 反向引用 / 本文引用

    /// The list, or nothing when there are no links either way (or the list
    /// is hidden).
    pub(super) fn refs_list(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Refreshed by `links_key` in `sync_items`.
        let refs = self.links.refs.1.clone();
        let l = &self.links;
        let (nc, nb, nr) = (l.children.len(), l.backlinks.len(), refs.len());
        if l.hidden {
            return None;
        }
        let shown_tab = Tab::shown(l.tab, nc, nb, nr)?;
        // The tabs: the chosen one in the accent and semibold over a
        // 2pt accent bar, the other secondary.
        let tab = |id: &'static str, name: &str, n: usize, t: Tab| {
            let active = t == shown_tab;
            div()
                .id(id)
                .mr(px(32.))
                .relative()
                .flex()
                .items_center()
                .py(px(10.))
                .px(px(2.))
                .text_size(px(13.))
                .line_height(px(20.))
                .cursor_control()
                .text_color(if active { crate::design::color::foreground() } else { Theme::text_caption() })
                .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                .when(!active, |d| d.hover(|s| s.text_color(Theme::text())))
                .on_click(cx.listener(move |e, _, _, cx| {
                    e.links.tab = Some(t);
                    cx.notify();
                }))
                .child(ui_text(format!("{name} ({n})")))
                .when(active, |d| d.child(div().absolute().left_0().right_0().bottom(px(-1.)).h(px(2.)).rounded(px(1.)).bg(crate::design::color::foreground())))
        };
        let help = div()
            .id("refs-help")
            .ml(px(4.))
            .child(icon("circle-help", 14., Theme::icon()))
            .tip_above(crate::settings::text("本文被以下文档所引用"), None);
        let close = Button::ghost("refs-hide")
            .sized(ButtonSize::Xs)
            .icon("x")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::HideRefs)))
            .tip_above(crate::settings::text("隐藏引用列表"), None);
        let tabs = div()
            .flex()
            .items_center()
            .justify_between()
            .mr(px(20.))
            .border_b_1()
            .border_color(Theme::line_divider())
            .child(
                div()
                    .flex()
                    .items_center()
                    // 子文档 only when there are any: a page without children keeps the two tabs it had.
                    .when(nc > 0, |d| d.child(tab("refs-tab-children", crate::settings::text("子文档"), nc, Tab::Children)))
                    .child(tab("refs-tab-back", crate::settings::text("反向引用"), nb, Tab::Back).child(help))
                    .child(tab("refs-tab-refs", crate::settings::text("本文引用"), nr, Tab::Refs)),
            )
            .child(close);
        let mut list = div().py(px(12.)).pr(px(20.)).flex().flex_col();
        let docs = self.links.docs.clone();
        let font = window.text_style().font();
        let title_row = |id: String, row: usize, chevron: Option<bool>, cx: &mut Context<Self>| {
            let d = docs.iter().find(|d| d.id == id);
            let name = d.map(|d| display_title(&d.title).to_string()).unwrap_or_else(|| crate::settings::text("此文档已被删除").into());
            let glyph = if d.is_some_and(|d| d.folder) {
                folder_avatar(16.).mr(px(4.)).into_any_element()
            } else {
                match d.and_then(|d| d.icon.clone()) {
                    Some(e) => div().mr(px(4.)).text_size(px(16.)).child(e).into_any_element(),
                    None => div()
                        .relative()
                        .mr(px(4.))
                        .flex_none()
                        .size(px(16.))
                        .child(icon("doc-blue", 16., Theme::primary_500()).absolute())
                        .child(icon("doc-blue-lines", 16., Theme::bg_body()).absolute())
                        .into_any_element(),
                }
            };
            let open = id.clone();
            // A long title ends in "…" at the panel's edge (narrow panes, a phone).
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .py(px(3.))
                .when_some(chevron, |d, expanded| {
                    let key = id.clone();
                    d.child(
                        Button::ghost(("refs-fold", row))
                            .sized(ButtonSize::Xs)
                            .size(px(20.))
                            .on_click(cx.listener(move |e, _, _, cx| {
                                if !e.links.collapsed.remove(&key) {
                                    e.links.collapsed.insert(key.clone());
                                }
                                cx.notify();
                            }))
                            .child(icon(if expanded { "triangle-down" } else { "triangle-right" }, 12., color::muted_foreground()))
                            .tip_above(if expanded { crate::settings::text("收起") } else { crate::settings::text("展开") }, None),
                    )
                })
                .child(
                    // The document is a link: the link colour, a grey hover.
                    div()
                        .id(("refs-doc", row))
                        .min_w_0()
                        .flex_shrink(1.)
                        .h(px(26.))
                        .px(px(4.))
                        .rounded(px(ROW))
                        .flex()
                        .items_center()
                        .cursor_control()
                        .hover(|s| s.bg(Theme::fill_hover_strong()))
                        .active(|s| s.bg(Theme::fill_pressed()))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::OpenDoc(open.clone()))))
                        .child(glyph)
                        .child(div().min_w_0().truncate().text_size(px(15.)).text_color(Theme::link()).child(ui_text(name))),
                )
        };
        let back = shown_tab == Tab::Back;
        let (count, more_ix) = match shown_tab { Tab::Children => (nc, 0), Tab::Back => (nb, 1), Tab::Refs => (nr, 2) };
        let shown = if count > INIT_RENDER + 2 && !self.links.more[more_ix] { INIT_RENDER } else { count };
        if count == 0 {
            list = list.child(
                div()
                    .min_h(px(172.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(Theme::text_caption())
                    .child(ui_text(if back { crate::settings::text("本文暂未被其它文档引用") } else { crate::settings::text("本文暂未引用其它文档") })),
            );
        } else if shown_tab == Tab::Children {
            // The sidebar row's glyph and name, in the reference rows' link style.
            for (row, c) in self.links.children.clone().into_iter().take(shown).enumerate() {
                let glyph = div().mr(px(4.)).size(px(16.)).flex_none().flex().items_center().justify_center().map(|d| match &c.glyph {
                    Glyph::Folder => d.child(crate::ui::icon("folder", 16., crate::theme::Theme::icon())),
                    Glyph::File(g) => d.child(crate::ui::icon(g, 16., crate::theme::Theme::icon())),
                    Glyph::Emoji(e) => d.text_size(px(14.)).child(e.clone()),
                    Glyph::Doc => d.child(crate::ui::icon("doc", 16., crate::theme::Theme::icon())),
                });
                let open = c.id.clone();
                list = list.child(
                    div().h(px(32.)).flex().items_center().child(
                        div()
                            .id(("refs-child", row))
                            .min_w_0()
                            .h(px(26.))
                            .px(px(4.))
                            .rounded(px(ROW))
                            .flex()
                            .items_center()
                            .cursor_control()
                            .hover(|s| s.bg(Theme::fill_hover_strong()))
                            .active(|s| s.bg(Theme::fill_pressed()))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::OpenDoc(open.clone()))))
                            .child(glyph)
                            .child(div().min_w_0().truncate().text_size(px(15.)).text_color(Theme::link()).child(ui_text(display_title(&c.title).to_string()))),
                    ),
                );
            }
        } else if back {
            let backlinks = self.links.backlinks.clone();
            for (row, b) in backlinks.into_iter().take(shown).enumerate() {
                let expanded = !self.links.collapsed.contains(&b.id);
                list = list.child(title_row(b.id.clone(), row, Some(expanded), cx));
                if !expanded {
                    continue;
                }
                let mut lines = div().ml(px(18.)).my(px(2.)).flex().flex_col();
                for (k, d) in b.lines.iter().enumerate() {
                    let (target, ordinal) = (b.id.clone(), d.block);
                    let mut text = String::new();
                    let mut hl = vec![];
                    for (seg, link) in &d.line {
                        let s = match link {
                            Some(id) => self.links.doc(id).map(|d| display_title(&d.title).to_string()).unwrap_or_else(|| seg.clone()),
                            None => seg.clone(),
                        };
                        let color = if link.is_some() { Theme::link() } else { Theme::text() };
                        hl.push((text.len()..text.len() + s.len(), color));
                        text.push_str(&s);
                    }
                    let runs: Vec<TextRun> = hl
                        .into_iter()
                        .filter(|(r, _)| !r.is_empty())
                        .map(|(r, color)| TextRun { len: r.len(), font: font.clone(), color, background_color: None, underline: None, strikethrough: None })
                        .collect();
                    lines = lines.child(
                        div()
                            .id(SharedString::from(format!("refs-line-{row}-{k}")))
                            .relative()
                            .text_size(px(13.))
                            .line_height(px(22.))
                            .pt(px(3.))
                            .pb(px(3.))
                            .pl(px(24.))
                            .pr(px(6.))
                            .rounded(px(ROW))
                            .cursor_control()
                            .hover(|s| s.bg(Theme::fill_hover_strong()))
                            .active(|s| s.bg(Theme::fill_pressed()))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::OpenDocAt(target.clone(), ordinal))))
                            .child(div().absolute().left(px(8.)).top(px(3.)).text_color(Theme::text_placeholder()).child("•"))
                            .child(StyledText::new(text).with_runs(runs)),
                    );
                }
                list = list.child(lines);
            }
        } else {
            for (row, id) in refs.into_iter().take(shown).enumerate() {
                list = list.child(div().h(px(32.)).flex().items_center().child(title_row(id, 1000 + row, None, cx)));
            }
        }
        if shown < count {
            list = list.child(
                div()
                    .id("refs-more")
                    .mt(px(4.))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(crate::design::color::foreground())
                    .cursor_control()
                    .on_click(cx.listener(move |e, _, _, cx| {
                        e.links.more[more_ix] = true;
                        cx.notify();
                    }))
                    .child(ui_text(crate::settings::text("查看更多"))),
            );
        }
        // A quiet box: the light fill inside the note, crisp corners.
        Some(
            div()
                .id("refs")
                .mt(px(40.))
                .mb(px(40.))
                .pl(px(20.))
                .pt(px(8.))
                .rounded(px(CARD))
                .bg(Theme::bg_overlay())
                // the caret stays where it is; the keys, though, come back to the page (from the sidebar, say)
                .on_mouse_down(MouseButton::Left, cx.listener(|e, _, window, cx| {
                    cx.stop_propagation();
                    if !e.holds_focus(window, cx) { window.focus(&e.focus, cx); }
                }))
                .child(tabs)
                .child(list)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Tab;

    /// 子文档 comes first and is chosen when the page has children; without
    /// them it is not there and the old choice (反向引用 unless only 本文引用) holds.
    #[test]
    fn children_tab_leads_when_there_are_children() {
        assert_eq!(Tab::shown(None, 3, 2, 1), Some(Tab::Children));
        assert_eq!(Tab::shown(None, 1, 0, 0), Some(Tab::Children));
        assert_eq!(Tab::shown(None, 0, 2, 1), Some(Tab::Back));
        assert_eq!(Tab::shown(None, 0, 0, 1), Some(Tab::Refs));
        assert_eq!(Tab::shown(None, 0, 0, 0), None);
        // A choice holds…
        assert_eq!(Tab::shown(Some(Tab::Back), 3, 0, 0), Some(Tab::Back));
        assert_eq!(Tab::shown(Some(Tab::Refs), 3, 2, 0), Some(Tab::Refs));
        // …except 子文档 once the last child is gone.
        assert_eq!(Tab::shown(Some(Tab::Children), 0, 2, 1), Some(Tab::Back));
        assert_eq!(Tab::shown(Some(Tab::Children), 0, 0, 1), Some(Tab::Refs));
        assert_eq!(Tab::shown(Some(Tab::Children), 0, 0, 0), None);
    }
}
