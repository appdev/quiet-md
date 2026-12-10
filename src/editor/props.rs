//! 属性: the page's front matter as a panel under the title
//! (docs/design/front-matter.md). Rows of name and value, drawn as the data
//! table's 记录详情 draws a record's fields; a name's menu changes its type,
//! renames or removes it; 源码 edits the YAML itself. Every change is one
//! `Core::set_props` (one undo step); the text it writes comes from
//! `fdl_core::props`, which rewrites only the lines of the property changed.

use super::overlays::at;
use super::view::{Editor, Menu};
use crate::design::{Badge, Button, ButtonSize, Checkbox, MenuItem, MenuSeparator, Popover, color, geo, icon};
use crate::editor_theme::Theme;
use crate::input::{TextField, TextFieldEvent};
use fdl_core::props::{self, Kind, Value};
use gpui::{prelude::FluentBuilder, *};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A row's height (the design system's small field).
fn row_h() -> f32 { geo().field_sm_h }
/// The name column (icon, name), as wide as 记录详情's.
const KEY_W: f32 = 148.;

/// What is being typed into the panel.
#[derive(Clone, Debug, PartialEq)]
pub enum PropEdit {
    /// The value of the property named so.
    Value(String),
    /// A property's new name.
    Key(String),
    /// The name of one being added.
    NewKey,
    /// The next item of a list.
    Item(String),
    /// The YAML itself.
    Source,
}

#[derive(Default)]
pub struct PropsUi {
    /// 属性 folded away (this page, while it's open).
    pub folded: bool,
    pub edit: Option<(PropEdit, Entity<TextField>, Subscription)>,
    /// Where each name was drawn (last frame), for its menu.
    pub key_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// Where each value was drawn, for a date's calendar.
    pub val_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
}

/// A name as typed, without the `:` (or `：`) a YAML habit puts after it.
fn key_typed(s: &str) -> &str { s.trim().trim_end_matches([':', '：']).trim_end() }

/// A list item's chip colour: the same words, the same colour, on every page.
pub(crate) fn slot(s: &str) -> usize { s.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)) % 9 }

impl Editor {
    fn props_src(&self) -> String { self.core.doc.props.clone().unwrap_or_default() }

    /// Whether the panel shows: there are properties, or one is being added.
    pub(super) fn has_props_panel(&self) -> bool {
        !props::parse(&self.props_src()).is_empty() || matches!(self.props_ui.edit, Some((PropEdit::NewKey | PropEdit::Source, ..)))
    }

    /// Writes `yaml` as the page's properties: one undo step.
    fn write_props(&mut self, yaml: String, window: &mut Window, cx: &mut Context<Self>) {
        self.core.set_props(yaml);
        self.changed_preserving_viewport(window, cx);
    }

    /// 添加属性 (the header's entry, the panel's last row): a name to type.
    pub(super) fn add_prop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.props_ui.folded = false;
        self.start_prop_edit(PropEdit::NewKey, "", window, cx);
    }

    /// Starts typing `what`, the field holding `text`.
    fn start_prop_edit(&mut self, what: PropEdit, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let source = what == PropEdit::Source;
        let placeholder = match &what {
            PropEdit::NewKey | PropEdit::Key(_) => crate::settings::text("属性名称"),
            PropEdit::Item(_) => crate::settings::text("添加…"),
            PropEdit::Source => "key: value",
            PropEdit::Value(_) => crate::settings::text("空"),
        };
        let f = cx.new(|cx| {
            let mut f = TextField::new(placeholder, cx);
            f.size = crate::table::style::text_sm();
            f.line_height = row_h() - 8.;
            f.color = Theme::text();
            if source { f.multiline = true; f.wrap = true; f.mono = true; f.line_height = 22.; }
            f.set_text(text, cx);
            f.select_all_text(cx);
            f
        });
        let sub = cx.subscribe_in(&f, window, |e, _, ev: &TextFieldEvent, window, cx| e.on_prop_field(*ev, window, cx));
        window.focus(&f.focus_handle(cx), cx);
        self.props_ui.edit = Some((what, f, sub));
        cx.notify();
    }

    fn on_prop_field(&mut self, ev: TextFieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((what, f, _)) = &self.props_ui.edit else { return };
        let (what, f) = (what.clone(), f.clone());
        match ev {
            TextFieldEvent::Cancel => { self.props_ui.edit = None; self.close_date_menu(); self.refocus_page(window, cx); }
            // a list takes item after item; ⏎ on an empty one ends it
            TextFieldEvent::Submit if matches!(what, PropEdit::Item(_)) && !f.read(cx).text.trim().is_empty() => {
                self.commit_prop_edit(window, cx);
                f.update(cx, |f, cx| f.set_text("", cx));
                if let PropEdit::Item(k) = what { self.start_prop_edit(PropEdit::Item(k), "", window, cx) }
            }
            TextFieldEvent::Submit if what == PropEdit::Source => {}
            TextFieldEvent::Submit | TextFieldEvent::Tab => { self.commit_prop_edit(window, cx); if self.props_ui.edit.is_none() { self.refocus_page(window, cx) } }
            TextFieldEvent::BackspaceEmpty => if let PropEdit::Item(k) = &what {
                let src = self.props_src();
                if let Some(p) = props::get(&src, k) {
                    let mut items = p.value.items();
                    if items.pop().is_some() { self.write_props(props::set(&src, k, &Value::List(items)), window, cx) }
                }
            },
            _ => {}
        }
    }

    /// The page takes the keyboard back, the caret where it was.
    fn refocus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// What was typed goes into the properties; the field closes (but for a
    /// new property's name, which moves on to its value).
    pub(super) fn commit_prop_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((what, f, _)) = self.props_ui.edit.take() else { return };
        self.close_date_menu();
        let text = f.read(cx).text.clone();
        let src = self.props_src();
        match what {
            PropEdit::Value(k) => {
                let kind = props::get(&src, &k).and_then(|p| p.value.kind(&k)).unwrap_or(Kind::Text);
                self.write_props(props::set(&src, &k, &Value::typed(kind, &text)), window, cx);
            }
            PropEdit::Key(k) => self.write_props(props::rename(&src, &k, key_typed(&text)), window, cx),
            PropEdit::NewKey => {
                let k = key_typed(&text).to_string();
                if k.is_empty() { cx.notify(); return }
                if props::get(&src, &k).is_none() {
                    let v = if props::LIST_KEYS.contains(&k.as_str()) { Value::List(vec![]) } else { Value::Text(String::new()) };
                    self.write_props(props::set(&src, &k, &v), window, cx);
                }
                let list = props::get(&self.props_src(), &k).is_some_and(|p| p.value.kind(&k) == Some(Kind::List));
                let what = if list { PropEdit::Item(k) } else { PropEdit::Value(k) };
                let text = match &what { PropEdit::Value(k) => props::get(&self.props_src(), k).map(|p| p.value.display()).unwrap_or_default(), _ => String::new() };
                self.start_prop_edit(what, &text, window, cx);
            }
            PropEdit::Item(k) => {
                let mut items = props::get(&src, &k).map(|p| p.value.items()).unwrap_or_default();
                items.extend(text.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from));
                self.write_props(props::set(&src, &k, &Value::List(items)), window, cx);
            }
            PropEdit::Source => {
                let yaml = if props::is_empty(&text) { String::new() } else if text.ends_with('\n') { text } else { format!("{text}\n") };
                self.write_props(yaml, window, cx);
            }
        }
        cx.notify();
    }

    /// Each frame: a field the pointer or keyboard left is done with (gpui's
    /// blur listeners don't reach fields in list rows; `tick_image_ui` does the same).
    pub(super) fn tick_props_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, f, _)) = &self.props_ui.edit else { return };
        if !f.read(cx).is_focused(window) { self.commit_prop_edit(window, cx) }
    }

    fn set_prop(&mut self, key: &str, v: Value, window: &mut Window, cx: &mut Context<Self>) {
        let src = self.props_src();
        self.write_props(props::set(&src, key, &v), window, cx);
    }

    fn close_date_menu(&mut self) { if matches!(self.menu, Some(Menu::PropDate { .. })) { self.menu = None } }

    /// A date or date-time value clicked: typed into where it is, a calendar under it.
    fn open_date(&mut self, key: String, shown: String, window: &mut Window, cx: &mut Context<Self>) {
        self.start_prop_edit(PropEdit::Value(key.clone()), &shown, window, cx);
        let t = crate::design::calendar::today();
        let month = if props::is_date(shown.get(..10).unwrap_or("")) { (shown[..4].parse().unwrap_or(t.0), shown[5..7].parse().unwrap_or(t.1)) } else { (t.0, t.1) };
        self.menu = Some(Menu::PropDate { key, month });
        cx.notify();
    }

    /// A day picked in the calendar (None: 清除): the value, a date-time keeping its time.
    fn pick_date(&mut self, key: &str, day: Option<crate::design::calendar::Day>, window: &mut Window, cx: &mut Context<Self>) {
        self.props_ui.edit = None;
        self.menu = None;
        let src = self.props_src();
        let Some(p) = props::get(&src, key) else { return };
        let v = match (p.value.kind(key), day) {
            (Some(Kind::DateTime), Some((y, m, d))) => {
                let time = match &p.value { Value::DateTime(s) if s.len() >= 16 => s[11..16].to_string(), _ => "00:00".into() };
                Value::DateTime(format!("{y:04}-{m:02}-{d:02}T{time}"))
            }
            (Some(Kind::DateTime), None) => Value::DateTime(String::new()),
            (_, Some((y, m, d))) => Value::Date(format!("{y:04}-{m:02}-{d:02}")),
            (_, None) => Value::Date(String::new()),
        };
        self.write_props(props::set(&src, key, &v), window, cx);
        self.refocus_page(window, cx);
    }

    /// shadcn's DatePicker under a date's value: the calendar, 今天 and 清除.
    pub(super) fn prop_date_menu(&self, key: &str, month: (i64, u32), cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.props_ui.val_bounds.borrow().get(key).copied()?;
        // the day typed so far, else the value's
        let typed = self.props_ui.edit.as_ref().map(|(_, f, _)| f.read(cx).text.trim().to_string()).unwrap_or_default();
        let day = typed.get(..10).filter(|d| props::is_date(d)).map(|d| (d[..4].parse().unwrap_or(0), d[5..7].parse().unwrap_or(1), d[8..10].parse().unwrap_or(1)));
        let me = cx.entity().downgrade();
        let (k1, k2, k3, k4) = (key.to_string(), key.to_string(), key.to_string(), key.to_string());
        let (w1, w2, w3, w4) = (me.clone(), me.clone(), me.clone(), me);
        let cal = crate::design::Calendar::new("prop-cal", month.0, month.1).selected(day)
            .on_pick(move |d, window, cx| { let k = k1.clone(); let _ = w1.update(cx, |e, cx| e.pick_date(&k, Some(d), window, cx)); })
            .on_month(move |y, m, _, cx| { let k = k2.clone(); let _ = w2.update(cx, |e, cx| { e.menu = Some(Menu::PropDate { key: k, month: (y, m) }); cx.notify() }); });
        let foot = div().px(px(12.)).pb(px(12.)).flex().justify_between()
            .child(Button::outline("prop-cal-today").sized(ButtonSize::Xs).label(crate::settings::text("今天"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| { let k = k3.clone(); let _ = w3.update(cx, |e, cx| e.pick_date(&k, Some(crate::design::calendar::today()), window, cx)); }))
            .child(Button::ghost("prop-cal-clear").sized(ButtonSize::Xs).label(crate::settings::text("清除"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| { let k = k4.clone(); let _ = w4.update(cx, |e, cx| e.pick_date(&k, None, window, cx)); }));
        let pop = Popover::new("prop-date").p(px(0.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(cal).child(foot);
        let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, None);
        Some(at(self.rel(pos), corner, pop))
    }

    fn open_prop_menu(&mut self, key: String, cx: &mut Context<Self>) {
        self.menu = if matches!(&self.menu, Some(Menu::Prop { key: k }) if *k == key) { None } else { Some(Menu::Prop { key }) };
        cx.notify();
    }

    /// The panel under the title (None: nothing to show).
    pub(super) fn props_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_props_panel() { return None }
        let src = self.props_src();
        let ro = self.read_only;
        let editing = self.props_ui.edit.as_ref().map(|(w, f, _)| (w.clone(), f.clone()));
        let folded = self.props_ui.folded && editing.is_none();
        let source = matches!(editing, Some((PropEdit::Source, _)));
        let muted = color::muted_foreground();
        let text_sm = crate::table::style::text_sm();
        let hov = |id: ElementId| div().id(id).h(px(row_h())).px(px(8.)).flex().items_center().rounded(px(geo().field_sm_r)).cursor_default()
            .when(!ro, |d| d.hover(|s| s.bg(color::accent())));
        // 属性 ▾ ……… 源码
        let head = div().group("props-head").h(px(row_h())).flex().items_center().gap(px(2.))
            .child(hov("props-fold".into()).ml(px(-8.)).gap(px(4.)).text_size(px(text_sm)).text_color(muted)
                .child(icon("chevron-down", 14., muted).with_transformation(Transformation::rotate(percentage(if folded { -0.25 } else { 0. }))))
                .child(crate::settings::text("属性"))
                .on_click(cx.listener(|e, _, _, cx| { e.props_ui.folded = !e.props_ui.folded; cx.notify() })))
            .child(div().flex_1())
            .when(!ro, |d| d.child(Button::ghost("props-source").sized(ButtonSize::Xs).icon("code").label(crate::settings::text(if source { "完成" } else { "源码" })).text_color(muted)
                .when(!source, |b| b.opacity(0.).group_hover("props-panel", |s| s.opacity(1.)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |e, _, window, cx| if source { e.commit_prop_edit(window, cx); e.refocus_page(window, cx) } else { let s = e.props_src(); e.start_prop_edit(PropEdit::Source, &s, window, cx) }))));
        let mut panel = div().group("props-panel").relative().mt(px(4.)).pb(px(8.)).flex().flex_col().child(head)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if folded { return Some(panel.into_any_element()) }
        if source {
            let f = editing.map(|(_, f)| f).unwrap();
            let el = div().mt(px(2.)).px(px(10.)).py(px(8.)).rounded(px(geo().field_r)).border_1().border_color(color::ring()).bg(color::background()).text_size(px(13.)).child(f);
            return Some(panel.child(el).into_any_element());
        }
        let bounds = self.props_ui.key_bounds.clone();
        bounds.borrow_mut().clear();
        self.props_ui.val_bounds.borrow_mut().clear();
        let mut seen = std::collections::HashSet::new();
        for p in props::parse(&src) {
            if !seen.insert(p.key.clone()) { continue }
            let key = p.key.clone();
            let kind = p.value.kind(&key);
            let glyph = kind.map_or("braces", Kind::glyph);
            let menu_open = matches!(&self.menu, Some(Menu::Prop { key: k }) if *k == key);
            let key_cell = match &editing {
                Some((PropEdit::Key(k), f)) if *k == key => div().w(px(KEY_W)).flex_none().h(px(row_h())).px(px(8.)).flex().items_center().rounded(px(geo().field_sm_r)).border_1().border_color(color::ring()).child(f.clone()).into_any_element(),
                _ => {
                    let rec = bounds.clone();
                    let k = key.clone();
                    hov(SharedString::from(format!("prop-key-{key}")).into()).w(px(KEY_W)).flex_none().gap(px(6.))
                        .when(menu_open, |d| d.bg(color::accent()))
                        .child(icon(glyph, 14., muted))
                        .child(div().min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(text_sm)).text_color(muted).child(key.clone()))
                        .child(canvas(move |b, _, _| { rec.borrow_mut().insert(k.clone(), b); }, |_, _, _, _| {}).absolute().inset_0())
                        .when(!ro, |d| { let k = key.clone(); d.on_click(cx.listener(move |e, _, _, cx| e.open_prop_menu(k.clone(), cx))) })
                        .into_any_element()
                }
            };
            let rec = self.props_ui.val_bounds.clone();
            let k = key.clone();
            let value_cell = div().flex_1().min_w_0().flex().relative().child(self.prop_value_el(&key, &p.value, kind, editing.as_ref(), cx))
                .child(canvas(move |b, _, _| { rec.borrow_mut().insert(k.clone(), b); }, |_, _, _, _| {}).absolute().inset_0());
            panel = panel.child(div().flex().items_start().gap(px(4.)).child(key_cell).child(value_cell));
        }
        if !ro {
            panel = panel.child(match &editing {
                Some((PropEdit::NewKey, f)) => div().w(px(KEY_W)).h(px(row_h())).px(px(8.)).flex().items_center().rounded(px(geo().field_sm_r)).border_1().border_color(color::ring()).child(f.clone()).into_any_element(),
                _ => hov("props-add".into()).w(px(KEY_W)).gap(px(6.)).text_size(px(text_sm)).text_color(muted)
                    .child(icon("plus", 14., muted)).child(crate::settings::text("添加属性"))
                    .on_click(cx.listener(|e, _, window, cx| e.add_prop(window, cx))).into_any_element(),
            });
        }
        Some(panel.into_any_element())
    }

    /// A value's cell: what it is, by its type; a field while it's typed in.
    fn prop_value_el(&self, key: &str, v: &Value, kind: Option<Kind>, editing: Option<&(PropEdit, Entity<TextField>)>, cx: &mut Context<Self>) -> AnyElement {
        let ro = self.read_only;
        let text_sm = crate::table::style::text_sm();
        let cell = |id: String| div().id(SharedString::from(id)).flex_1().min_w_0().min_h(px(row_h())).px(px(8.)).flex().items_center().rounded(px(geo().field_sm_r)).cursor_default()
            .text_size(px(text_sm)).text_color(Theme::text());
        let typing = |w: &PropEdit| matches!(editing, Some((e, _)) if e == w);
        let field = |f: &Entity<TextField>| f.clone();
        let k = key.to_string();
        match kind {
            Some(Kind::Checkbox) => {
                let on = matches!(v, Value::Checkbox(true));
                cell(format!("prop-val-{key}")).when(!ro, |d| d.hover(|s| s.bg(color::accent())).on_click(cx.listener(move |e, _, window, cx| e.set_prop(&k, Value::Checkbox(!on), window, cx))))
                    .child(Checkbox::new(on)).into_any_element()
            }
            Some(Kind::List) => {
                let items = v.items();
                let adding = typing(&PropEdit::Item(key.to_string()));
                let mut d = cell(format!("prop-val-{key}")).flex_wrap().gap(px(4.)).py(px(4.));
                for (i, it) in items.iter().enumerate() {
                    let chip = Badge::chip(it.clone(), slot(it)).when(adding, |b| b.closable());
                    let k = k.clone();
                    d = d.child(div().id(SharedString::from(format!("prop-item-{key}-{i}"))).child(chip)
                        .when(adding, |c| c.on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            let src = e.props_src();
                            let mut items = props::get(&src, &k).map(|p| p.value.items()).unwrap_or_default();
                            if i < items.len() { items.remove(i); }
                            e.write_props(props::set(&src, &k, &Value::List(items)), window, cx);
                        }))
                        // a tag (not being edited): the pages with it, in 搜索
                        .when(!adding && matches!(key, "tags" | "tag"), |c| { let t = it.clone(); c.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(super::view::EditorEvent::Search(format!("tag:{}", t.trim_start_matches('#'))));
                        })) })));
                }
                if let Some((_, f)) = editing.filter(|_| adding) {
                    d = d.child(div().min_w(px(80.)).flex_1().child(field(f)));
                } else if items.is_empty() {
                    d = d.child(div().text_color(color::placeholder()).child(crate::settings::text("空")));
                }
                d.when(!ro && !adding, |d| d.hover(|s| s.bg(color::accent())).on_click(cx.listener(move |e, _, window, cx| e.start_prop_edit(PropEdit::Item(k.clone()), "", window, cx))))
                    .when(adding, |d| d.border_1().border_color(color::ring()))
                    .into_any_element()
            }
            None => {
                // YAML the panel doesn't edit: shown as it is, edited in 源码.
                cell(format!("prop-val-{key}")).child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(crate::editor_theme::mono_font()).text_size(px(13.)).text_color(color::muted_foreground()).child(v.display()))
                    .when(!ro, |d| d.hover(|s| s.bg(color::accent())).on_click(cx.listener(|e, _, window, cx| { let s = e.props_src(); e.start_prop_edit(PropEdit::Source, &s, window, cx) })))
                    .into_any_element()
            }
            Some(_) => {
                if let Some((_, f)) = editing.filter(|_| typing(&PropEdit::Value(key.to_string()))) {
                    return cell(format!("prop-val-{key}")).border_1().border_color(color::ring()).child(div().flex_1().child(field(f))).into_any_element();
                }
                let shown = v.display();
                let empty = shown.is_empty();
                let hint = match kind { Some(Kind::Date) => "YYYY-MM-DD", Some(Kind::DateTime) => "YYYY-MM-DDTHH:MM", Some(Kind::Number) => "0", _ => crate::settings::text("空") };
                cell(format!("prop-val-{key}"))
                    .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().when(empty, |d| d.text_color(color::placeholder())).child(if empty { hint.to_string() } else { shown.clone() }))
                    .when(!ro, |d| d.hover(|s| s.bg(color::accent())).on_click(cx.listener(move |e, _, window, cx| {
                        if matches!(kind, Some(Kind::Date | Kind::DateTime)) { e.open_date(k.clone(), shown.clone(), window, cx) } else { e.start_prop_edit(PropEdit::Value(k.clone()), &shown, window, cx) }
                    })))
                    .into_any_element()
            }
        }
    }

    /// A name's menu: its type, 重命名, 删除 (Radix's DropdownMenu, hung from the name).
    pub(super) fn prop_menu(&self, key: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.props_ui.key_bounds.borrow().get(key).copied()?;
        let src = self.props_src();
        let p = props::get(&src, key)?;
        let kind = p.value.kind(key);
        let muted = color::muted_foreground();
        let stop = |i: MenuItem| i.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let mut menu = Popover::new("prop-menu").menu().w(px(crate::design::menu_w::SM)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if kind.is_some() {
            menu = menu.child(crate::design::MenuLabel::new(crate::settings::text("属性类型")));
            for k in Kind::ALL {
                let (key, value) = (key.to_string(), p.value.clone());
                menu = menu.child(stop(MenuItem::new(SharedString::from(format!("prop-kind-{}", k.label()))).leading(icon(k.glyph(), 16., muted)).label(crate::settings::text(k.label())).checked(kind == Some(k)))
                    .on_click(cx.listener(move |e, _, window, cx| { e.menu = None; e.set_prop(&key, value.convert(k), window, cx) })));
            }
            menu = menu.child(MenuSeparator::new());
        } else {
            menu = menu.child(stop(MenuItem::new("prop-source").leading(icon("code", 16., muted)).label(crate::settings::text("在源码中编辑")))
                .on_click(cx.listener(|e, _, window, cx| { let s = e.props_src(); e.start_prop_edit(PropEdit::Source, &s, window, cx) })));
        }
        let k = key.to_string();
        menu = menu.child(stop(MenuItem::new("prop-rename").leading(icon("pen-line", 16., muted)).label(crate::settings::text("重命名")))
            .on_click(cx.listener(move |e, _, window, cx| e.start_prop_edit(PropEdit::Key(k.clone()), &k, window, cx))));
        let k = key.to_string();
        menu = menu.child(stop(MenuItem::new("prop-remove").leading(icon("trash-2", 16., color::destructive())).label(crate::settings::text("删除属性")).destructive(true))
            .on_click(cx.listener(move |e, _, window, cx| {
                e.menu = None;
                let src = e.props_src();
                e.write_props(props::remove(&src, &k), window, cx);
            })));
        let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, None);
        Some(at(self.rel(pos), corner, menu))
    }
}
