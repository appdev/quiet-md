//! A phone's pages in the 飞书 look (docs/design/COMPONENTS.md, 移动端): what iOS 26 lists are made
//! of, drawn by GPUI. Measured on 飞记's iPhone build (飞书 interface style, iPhone 17 Pro, iOS 26.5)
//! and read off its UIKit code; the colours are 飞书's UD palette (`feishu_theme::ud`).
//!
//! ```ignore
//! div().bg(tone::grouped())
//!     .child(GlassButton::new("back", "chevron-left"))
//!     .child(large_title("文档库"))
//!     .child(ListGroup::new("scopes").child(ListRow::new("fav").icon("star", Some(tone::star())).title("收藏").subtitle("0 项").chevron()))
//!     .child(section_header("我的 iPhone"))
//! ```
//!
//! Glass here is a near-white face over a wide soft drop (no blur behind it): GPUI has no backdrop
//! filter on iOS, and over the grouped ground the two read alike.

use super::base::{element, label, under};
use super::{R, Pointer};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// Floating buttons: a circle, and the capsule's height.
pub const GLASS: f32 = 44.;
/// One button's width in a capsule.
pub const GLASS_ITEM_W: f32 = 50.;
/// Between floating buttons in a row.
pub const GLASS_GAP: f32 = 10.;
/// The page's side margin for floating buttons and the large title.
pub const EDGE: f32 = 16.;
/// A group's side margin and its corners (`R` two steps up, iOS 26's inset group).
pub const GROUP_X: f32 = 20.;
pub const GROUP_R: f32 = R * 2.;
/// A row's side padding, the icon's slot and the gap after it.
pub const ROW_PX: f32 = 16.;
pub const ICON_SLOT: f32 = 28.;
pub const ICON_GAP: f32 = 14.;
/// A row with a title alone, and with a line under it.
pub const ROW_H: f32 = 52.;
/// The search capsule and compose button at the foot: height, side margin, gap.
pub const DOCK_H: f32 = 48.;
pub const DOCK_X: f32 = 26.;
/// Over the home indicator (or the keyboard).
pub const DOCK_LIFT: f32 = 8.;
/// A swipe action: the pill, and the width it takes with its gap.
pub const PILL_W: f32 = 60.;
pub const PILL_H: f32 = 38.;
pub const PILL_STEP: f32 = 70.;
/// The top bar under the status bar (`TopBar`).
pub const BAR_H: f32 = 44.;

/// 飞书's UD palette as a phone's list uses it; dark values are ours (the page is #1c1c1c, so the
/// ground goes under it and rows over it).
pub mod tone {
    use crate::feishu_theme::ud::*;
    use crate::theme::{dark, rgbaf};
    use gpui::{Hsla, rgb};
    fn pick(light: u32, dark_v: u32) -> Hsla { rgb(if dark() { dark_v } else { light }).into() }
    /// The page under groups (UIKit's grouped background).
    pub fn grouped() -> Hsla { pick(N100, 0x141414) }
    /// A group's face, a row's.
    pub fn row() -> Hsla { pick(N00, 0x242424) }
    /// A row or button under the finger, and a picked row (neutral, never the accent).
    pub fn pressed() -> Hsla { pick(N300, 0x3a3a3a) }
    /// A floating button's face.
    pub fn glass() -> Hsla { if dark() { rgbaf(48, 48, 48, 0.94) } else { rgbaf(252, 252, 254, 0.96) } }
    pub fn title() -> Hsla { pick(N900, 0xebebeb) }
    pub fn caption() -> Hsla { pick(N500, 0x8f959e) }
    pub fn placeholder() -> Hsla { pick(N400, 0x6b6f75) }
    pub fn chevron() -> Hsla { pick(N400, 0x5c6066) }
    pub fn hairline() -> Hsla { pick(N300, 0x333333) }
    /// 飞书 blue: the compose button, a done button, checks, settings' icons.
    pub fn accent() -> Hsla { pick(B500, 0x4c88ff) }
    pub fn on_accent() -> Hsla { rgb(N00).into() }
    pub fn danger() -> Hsla { pick(R400, 0xf76964) }
    pub fn orange() -> Hsla { pick(O350, 0xff8f33) }
    /// 收藏's star.
    pub fn star() -> Hsla { pick(0xffc60a, 0xffd033) }
    /// An off mobile switch's track.
    pub fn switch_off() -> Hsla { pick(0xd9dde3, 0x39393d) }
}

/// A floating button's shadow: a hairline and a wide, faint drop.
pub fn glass_shadow() -> Vec<BoxShadow> {
    let s = |a: f32, y: f32, blur: f32| BoxShadow { color: crate::theme::rgbaf(0, 0, 0, a), offset: point(px(0.), px(y)), blur_radius: px(blur), spread_radius: px(0.), inset: false };
    if crate::theme::dark() { return vec![super::shadow::ring(crate::theme::rgbaf(255, 255, 255, 0.10), 0.5), s(0.45, 6., 20.)]; }
    vec![super::shadow::ring(crate::theme::rgbaf(0, 0, 0, 0.05), 0.5), s(0.08, 8., 28.), s(0.04, 1., 4.)]
}

/// Text at the reader's Dynamic Type size.
fn sized(pt: f32) -> f32 { crate::phone::text(pt) }

/// A floating circle (back, settings, done): 44pt, a 22pt glyph. `primary` fills it with the title
/// colour, the glyph in the row's (done ✓); `selected` (its menu is open) and the finger darken the face.
#[derive(IntoElement)]
pub struct GlassButton { base: Stateful<Div>, glyph: SharedString, primary: bool, selected: bool, size: f32 }
element!(GlassButton, parent);
impl GlassButton {
    pub fn new(id: impl Into<ElementId>, glyph: impl Into<SharedString>) -> Self { GlassButton { base: div().id(id), glyph: glyph.into(), primary: false, selected: false, size: GLASS } }
    pub fn primary(mut self, on: bool) -> Self { self.primary = on; self }
    pub fn selected(mut self, on: bool) -> Self { self.selected = on; self }
    /// The dock's compose button is 48.
    pub fn sized(mut self, size: f32) -> Self { self.size = size; self }
}
impl RenderOnce for GlassButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (fill, ink) = if self.primary { (tone::title(), tone::row()) } else { (if self.selected { tone::pressed() } else { tone::glass() }, tone::title()) };
        let (size, glyph, primary) = (self.size, self.glyph, self.primary);
        under(self.base, |d| d.flex_none().size(px(size)).rounded_full().bg(fill).shadow(glass_shadow()).flex().items_center().justify_center().cursor_control()
            .active(move |s| if primary { s.opacity(0.8) } else { s.bg(tone::pressed()) }))
            .child(super::icon(&glyph, 22., ink))
    }
}

/// Floating buttons side by side in one capsule (a page's view and "…"; a document's comment, share
/// and "…"): `GlassItem`s, 44 tall.
#[derive(IntoElement)]
pub struct GlassGroup { base: Stateful<Div> }
element!(GlassGroup, parent);
impl GlassGroup {
    pub fn new(id: impl Into<ElementId>) -> Self { GlassGroup { base: div().id(id) } }
}
impl RenderOnce for GlassGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        under(self.base, |d| d.flex_none().h(px(GLASS)).px(px(2.)).rounded_full().bg(tone::glass()).shadow(glass_shadow()).flex().items_center())
    }
}

/// One button in a `GlassGroup`: 50 wide, a 22pt glyph; `selected` (its menu is open) and the finger
/// darken a pill behind it.
#[derive(IntoElement)]
pub struct GlassItem { base: Stateful<Div>, glyph: SharedString, selected: bool }
element!(GlassItem, parent);
impl GlassItem {
    pub fn new(id: impl Into<ElementId>, glyph: impl Into<SharedString>) -> Self { GlassItem { base: div().id(id), glyph: glyph.into(), selected: false } }
    pub fn selected(mut self, on: bool) -> Self { self.selected = on; self }
}
impl RenderOnce for GlassItem {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (selected, glyph) = (self.selected, self.glyph);
        under(self.base, |d| d.flex_none().w(px(GLASS_ITEM_W)).h(px(GLASS - 4.)).rounded_full().flex().items_center().justify_center().cursor_control()
            .when(selected, |d| d.bg(tone::pressed()))
            .active(|s| s.bg(tone::pressed())))
            .child(super::icon(&glyph, 22., tone::title()))
    }
}

/// A page's top bar, 44 tall: `lead` (a `GlassButton`, back or settings) at the left, the title
/// centred, `trail` (glass) at the right. It draws no ground of its own: `page` floats it in glass
/// over the page's column. `title_shown` fades the title in as a large one scrolls under the bar
/// (0 hidden, 1 shown, the default).
#[derive(IntoElement)]
pub struct TopBar { lead: Option<AnyElement>, title: SharedString, shown: f32, trail: Vec<AnyElement> }
impl TopBar {
    pub fn new(title: impl Into<SharedString>) -> Self { TopBar { lead: None, title: title.into(), shown: 1., trail: vec![] } }
    pub fn lead(mut self, el: impl IntoElement) -> Self { self.lead = Some(el.into_any_element()); self }
    pub fn trail(mut self, el: impl IntoElement) -> Self { self.trail.push(el.into_any_element()); self }
    pub fn title_shown(mut self, shown: f32) -> Self { self.shown = shown; self }
}
impl RenderOnce for TopBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let TopBar { lead, title, shown, trail } = self;
        // 标题按整栏居中，左右各让出 96，不压到两侧的玻璃按钮
        div().relative().h(px(BAR_H)).flex_none().flex().items_center().gap(px(GLASS_GAP)).px(px(EDGE))
            .child(div().absolute().inset_0().px(px(96.)).flex().items_center().justify_center().opacity(shown)
                .child(div().truncate().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(tone::title()).child(crate::ui::ui_text(title))))
            .children(lead).child(div().flex_1()).children(trail)
    }
}

/// How much of a `page`'s column the status bar and the top bar cover: the column starts with this
/// much room so its first line sits clear of the bar until it is scrolled.
pub fn bar_room(safe_top: f32) -> f32 { safe_top + BAR_H }

/// A phone page: `bar` floats in glass over `column` (the scrolling column `scroll` follows, starting
/// with `bar_room` of room), the status bar included. What scrolls up goes under it blurred, and the
/// blur thins out below the bar the further the column has left its top, so nothing is cut off at
/// a hard edge. `ground` is the page's colour, toward which the glass washes.
pub fn page(ground: Hsla, safe_top: f32, bar: TopBar, scroll: &ScrollHandle, column: impl IntoElement) -> Div {
    crate::app::glass_page_on(ground, div().pt(px(safe_top)).child(bar), bar_room(safe_top), Some(scroll.clone()), column).bg(ground)
}

/// A page's large title: 34pt bold on a 41pt line, `EDGE` in.
pub fn large_title(s: impl Into<SharedString>) -> Div {
    div().flex_none().px(px(EDGE)).pt(px(4.)).pb(px(12.)).text_size(px(34.)).line_height(px(41.)).font_weight(FontWeight::BOLD).text_color(tone::title()).truncate().child(label(s.into()))
}

/// A group's heading (我的 iPhone): 15pt semibold caption colour, lined up with the rows' text.
pub fn section_header(s: impl Into<SharedString>) -> Div {
    div().flex_none().pl(px(GROUP_X + ROW_PX)).pr(px(GROUP_X)).pt(px(22.)).pb(px(8.)).text_size(px(sized(15.))).line_height(px(sized(20.))).font_weight(FontWeight::SEMIBOLD)
        .text_color(tone::caption()).truncate().child(label(s.into()))
}

/// Explanatory text below a `ListGroup`: 13pt caption colour, lined up with the rows' text, wrapping.
pub fn section_footer(s: impl Into<SharedString>) -> Div {
    div().flex_none().pl(px(GROUP_X + ROW_PX)).pr(px(GROUP_X + ROW_PX)).pt(px(8.)).text_size(px(sized(13.))).line_height(px(sized(18.)))
        .text_color(tone::caption()).child(crate::ui::ui_para(s.into()))
}

/// A line under the title (3 篇文档): 15pt caption colour.
pub fn caption(s: impl Into<SharedString>) -> Div {
    div().flex_none().px(px(GROUP_X)).pb(px(10.)).text_size(px(sized(15.))).line_height(px(sized(20.))).text_color(tone::caption()).truncate().child(label(s.into()))
}

/// Rows on one rounded face (iOS's inset group): `GROUP_X` in from each side, `GROUP_R` corners.
#[derive(IntoElement)]
pub struct ListGroup { base: Stateful<Div> }
element!(ListGroup, parent);
impl ListGroup {
    pub fn new(id: impl Into<ElementId>) -> Self { ListGroup { base: div().id(id) } }
}
impl RenderOnce for ListGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        under(self.base, |d| d.flex_none().mx(px(GROUP_X)).rounded(px(GROUP_R)).bg(tone::row()).overflow_hidden().flex().flex_col())
    }
}

/// A `ListRow`'s height at the reader's text size: 12 above and below its lines, 2 between them.
pub fn row_height(subtitle: bool) -> f32 { if subtitle { 24. + sized(22.) + 2. + sized(20.) } else { ROW_H.max(sized(22.) + 30.) } }

/// A row in a `ListGroup`: an icon (or any `leading` element) in a 28pt slot, a title and an optional
/// line under it, a value at the right (`detail`), then what the caller adds and a chevron. The rule
/// under it starts at the text, as UIKit's does. Pressed or `selected`: the neutral fill; otherwise
/// it shows the group's face (GPUI doesn't clip children to round corners, so `ends` rounds its own).
/// It sets no width: the column it sits in stretches it, so a swiped row's `mr` can shrink it.
#[derive(IntoElement)]
pub struct ListRow {
    base: Stateful<Div>,
    leading: Option<AnyElement>,
    title: SharedString,
    subtitle: Option<SharedString>,
    detail: Option<SharedString>,
    label_size: f32,
    trailing: Vec<AnyElement>,
    chevron: bool,
    strong: bool,
    selected: bool,
    rule: bool,
    destructive: bool,
    interactive: bool,
    ends: (bool, bool),
}
impl Styled for ListRow { fn style(&mut self) -> &mut StyleRefinement { gpui::Styled::style(&mut self.base) } }
impl InteractiveElement for ListRow { fn interactivity(&mut self) -> &mut Interactivity { self.base.interactivity() } }
impl StatefulInteractiveElement for ListRow {}
impl ParentElement for ListRow { fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.trailing.extend(elements) } }
impl ListRow {
    pub fn new(id: impl Into<ElementId>) -> Self {
        ListRow { base: div().id(id), leading: None, title: "".into(), subtitle: None, detail: None, label_size: 17., trailing: vec![], chevron: false, strong: false, selected: false, rule: false, destructive: false, interactive: true, ends: (false, false) }
    }
    /// A glyph in the icon slot, monochrome (`tone::title`) unless `color` says.
    pub fn icon(mut self, glyph: &str, color: Option<Hsla>) -> Self { self.leading = Some(super::icon(glyph, 24., color.unwrap_or_else(tone::title)).into_any_element()); self }
    /// Anything in the icon slot (a document's own icon).
    pub fn leading(mut self, el: impl IntoElement) -> Self { self.leading = Some(el.into_any_element()); self }
    pub fn title(mut self, s: impl Into<SharedString>) -> Self { self.title = s.into(); self }
    pub fn subtitle(mut self, s: Option<impl Into<SharedString>>) -> Self { self.subtitle = s.map(Into::into); self }
    pub fn detail(mut self, s: impl Into<SharedString>) -> Self { self.detail = Some(s.into()); self }
    /// The title and detail size before system font scaling.
    pub fn label_size(mut self, size: f32) -> Self { self.label_size = size; self }
    pub fn chevron(mut self) -> Self { self.chevron = true; self }
    /// A document's or folder's title: semibold (UIKit's headline).
    pub fn strong(mut self) -> Self { self.strong = true; self }
    pub fn selected(mut self, on: bool) -> Self { self.selected = on; self }
    /// A rule under the row (every row but a group's last).
    pub fn rule(mut self, on: bool) -> Self { self.rule = on; self }
    pub fn destructive(mut self, on: bool) -> Self { self.destructive = on; self }
    /// A static info row (no press highlight).
    pub fn passive(mut self) -> Self { self.interactive = false; self }
    /// The group's first and last row: their fill (pressed, picked) rounds with the group's corners.
    pub fn ends(mut self, first: bool, last: bool) -> Self { self.ends = (first, last); self }
}
impl RenderOnce for ListRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let ListRow { base, leading, title, subtitle, detail, label_size, trailing, chevron, strong, selected, rule, destructive, interactive, ends } = self;
        let label_size = px(sized(label_size));
        let text_x = ROW_PX + if leading.is_some() { ICON_SLOT + ICON_GAP } else { 0. };
        let h = row_height(subtitle.is_some());
        let ink = if destructive { tone::danger() } else { tone::title() };
        let d = under(base, |d| d.relative().flex_none().min_h(px(h)).px(px(ROW_PX)).flex().items_center()
            .when(selected, |d| d.bg(tone::pressed())).when(ends.0, |d| d.rounded_t(px(GROUP_R))).when(ends.1, |d| d.rounded_b(px(GROUP_R)))
            .when(interactive, |d| d.active(|s| s.bg(tone::pressed()))));
        d.when_some(leading, |d, el| d.child(div().flex_none().w(px(ICON_SLOT)).mr(px(ICON_GAP)).flex().items_center().justify_center().child(el)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(label_size).line_height(px(sized(22.))).text_color(ink).when(strong, |d| d.font_weight(FontWeight::SEMIBOLD)).truncate().child(label(title)))
                .when_some(subtitle, |d, s| d.child(div().text_size(px(sized(15.))).line_height(px(sized(20.))).text_color(tone::caption()).truncate().child(label(s)))))
            .when_some(detail, |d, s| d.child(div().flex_none().ml(px(8.)).text_size(label_size).text_color(tone::caption()).child(label(s))))
            .children(trailing.into_iter().map(|el| div().flex_none().ml(px(8.)).flex().items_center().child(el)))
            .when(chevron, |d| d.child(super::icon("chevron-right", 16., tone::chevron()).flex_none().ml(px(8.))))
            .when(rule, |d| d.child(div().absolute().bottom_0().left(px(text_x)).right(px(ROW_PX)).h(px(0.5)).bg(tone::hairline())))
    }
}

/// The search capsule at the page's foot: a glass face 48 tall, a glyph and the placeholder.
#[derive(IntoElement)]
pub struct SearchPill { base: Stateful<Div>, placeholder: SharedString }
element!(SearchPill, parent);
impl SearchPill {
    pub fn new(id: impl Into<ElementId>, placeholder: impl Into<SharedString>) -> Self { SearchPill { base: div().id(id), placeholder: placeholder.into() } }
}
impl RenderOnce for SearchPill {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let p = self.placeholder;
        under(self.base, |d| d.flex_1().min_w_0().h(px(DOCK_H)).pl(px(20.)).pr(px(16.)).rounded_full().bg(tone::glass()).shadow(glass_shadow()).flex().items_center().gap(px(10.)).cursor_control()
            .active(|s| s.bg(tone::pressed())))
            .child(super::icon("search", 20., tone::title()).flex_none())
            .child(div().min_w_0().truncate().text_size(px(17.)).text_color(tone::placeholder()).child(label(p)))
    }
}

/// The foot of a list page: `search` (a `SearchPill`) and, where the page can make things, a 48pt
/// compose button, `bottom` (the safe area or the keyboard) plus `DOCK_LIFT` up.
pub fn dock(search: impl IntoElement, compose: Option<AnyElement>, bottom: f32) -> Div {
    div().absolute().left(px(DOCK_X)).right(px(DOCK_X)).bottom(px(bottom + DOCK_LIFT)).flex().items_center().gap(px(GLASS_GAP)).child(search).children(compose)
}

/// The room a list leaves at its foot so its last row clears the dock.
pub fn dock_room(bottom: f32) -> f32 { bottom + DOCK_LIFT + DOCK_H + 16. }

/// A swipe action (iOS 26): a coloured pill with a white glyph, its name under it.
#[derive(IntoElement)]
pub struct SwipePill { base: Stateful<Div>, glyph: SharedString, name: SharedString, fill: Hsla }
element!(SwipePill, parent);
impl SwipePill {
    pub fn new(id: impl Into<ElementId>, glyph: impl Into<SharedString>, name: impl Into<SharedString>, fill: Hsla) -> Self {
        SwipePill { base: div().id(id), glyph: glyph.into(), name: name.into(), fill }
    }
}
impl RenderOnce for SwipePill {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let SwipePill { base, glyph, name, fill } = self;
        under(base, |d| d.flex_none().w(px(PILL_W)).flex().flex_col().items_center().gap(px(4.)).cursor_control().active(|s| s.opacity(0.7)))
            .child(div().w(px(PILL_W)).h(px(PILL_H)).rounded_full().bg(fill).flex().items_center().justify_center().child(super::icon(&glyph, 20., tone::on_accent())))
            .child(div().text_size(px(12.)).line_height(px(16.)).text_color(tone::caption()).whitespace_nowrap().child(label(name)))
    }
}

/// An empty list's line, centred in what's left of the page.
pub fn empty(s: impl Into<SharedString>) -> Div {
    div().flex_1().flex().items_center().justify_center().px(px(40.)).text_size(px(sized(17.))).text_color(tone::caption()).child(label(s.into()))
}

/// iOS-style toggle switch: 51×31 pill track in `tone::accent` when on, white 27pt thumb.
#[derive(IntoElement)]
pub struct Switch { on: bool }
impl Switch {
    pub fn new(on: bool) -> Self { Switch { on } }
}
impl RenderOnce for Switch {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let thumb_shadow = vec![BoxShadow { color: crate::theme::rgbaf(0, 0, 0, 0.16), offset: point(px(0.), px(2.)), blur_radius: px(4.), spread_radius: px(0.), inset: false }];
        div().flex_none().w(px(51.)).h(px(31.)).p(px(2.)).rounded_full()
            .bg(if self.on { tone::accent() } else { tone::switch_off() })
            .flex().items_center().when(self.on, |d| d.justify_end())
            .child(div().size(px(27.)).rounded_full().bg(gpui::white()).shadow(thumb_shadow))
    }
}

/// iOS-style stepper: `− | value | +` in a pill capsule, 34pt tall.
#[derive(IntoElement)]
pub struct Stepper {
    id: SharedString,
    value: SharedString,
    can_minus: bool,
    can_plus: bool,
    on_minus: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_plus: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}
impl Stepper {
    pub fn new(id: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Stepper { id: id.into(), value: value.into(), can_minus: true, can_plus: true, on_minus: None, on_plus: None }
    }
    pub fn can_minus(mut self, on: bool) -> Self { self.can_minus = on; self }
    pub fn can_plus(mut self, on: bool) -> Self { self.can_plus = on; self }
    pub fn on_minus(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self { self.on_minus = Some(Box::new(f)); self }
    pub fn on_plus(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self { self.on_plus = Some(Box::new(f)); self }
}
impl RenderOnce for Stepper {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let btn = |id: SharedString, glyph: &'static str, enabled: bool, on: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>| {
            div().id(id).flex_none().w(px(40.)).h(px(34.)).rounded_full().flex().items_center().justify_center()
                .text_size(px(19.)).font_weight(FontWeight::MEDIUM)
                .text_color(if enabled { tone::title() } else { tone::placeholder() })
                .when(enabled, |d| d.cursor_control().active(|s| s.bg(tone::pressed())))
                .when_some(enabled.then_some(on).flatten(), |d, f| d.on_click(move |ev, w, cx| f(ev, w, cx)))
                .child(glyph)
        };
        div().flex_none().h(px(34.)).rounded_full().bg(tone::grouped()).flex().items_center()
            .child(btn(SharedString::from(format!("{}-minus", self.id)), "−", self.can_minus, self.on_minus))
            .child(div().w(px(0.5)).h(px(16.)).bg(tone::hairline()))
            .child(div().min_w(px(44.)).px(px(6.)).flex().items_center().justify_center().text_size(px(sized(15.))).font_weight(FontWeight::MEDIUM).text_color(tone::title()).child(label(self.value)))
            .child(div().w(px(0.5)).h(px(16.)).bg(tone::hairline()))
            .child(btn(SharedString::from(format!("{}-plus", self.id)), "+", self.can_plus, self.on_plus))
    }
}
