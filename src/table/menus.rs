//! The chrome around the view: the bar (the views, the tools), 表内搜索, the bar for ticked rows, and every menu
//! that is a plain list (field, cell, view, table, 统计, more). Forms and
//! panels are `fields` and `panels`; cell editors are `editors`.

use super::style::*;
use super::*;
use crate::ui::{ui_text, TipExt};

fn label(s: &str) -> String { crate::settings::label(s) }

/// The tools of a view as icons (a set one blue with its count), each with its tip:
/// 添加记录 when `add`, then 字段配置, 筛选, 分组, 排序, 行高 and 填色.
fn tool_icons(v: &TableView, t: &Table, view: &View, add: bool, cx: &Context<TableView>) -> Div {
    let o = &view.opts;
    let hidden = o.hidden.iter().filter(|f| t.field(**f).is_some()).count();
    let mut tools: Vec<(&'static str, &'static str, &'static str, usize, panels::Kind)> = vec![
        ("tb-t-fields", "view-settings", "字段配置", hidden, panels::Kind::Fields), ("tb-t-filter", "text-search", "筛选", o.filter.conds.len(), panels::Kind::Filter),
        ("tb-t-group", "view-list", "分组", o.groups.len(), panels::Kind::Group), ("tb-t-sort", "sort-down", "排序", o.sorts.len(), panels::Kind::Sort)];
    tools.push(("tb-t-height", "list", "行高", 0, panels::Kind::RowHeight));
    tools.push(("tb-t-color", "palette", "填色", o.colors.len(), panels::Kind::Color));
    // the pane's bar (`add`) has room to name its main tools; a page's one line keeps to icons
    let named = |id: &str| add && matches!(id, "tb-t-fields" | "tb-t-filter" | "tb-t-group" | "tb-t-sort" | "tb-t-height" | "tb-t-color");
    let mut row = div().flex_none().flex().items_center().gap(px(4.));
    for (id, glyph, tip, n, kind) in tools {
        let b = if named(id) {
            let name = crate::settings::label(tip);
            crate::design::Button::ghost(id).icon(glyph).has_popup().selected(n > 0).label(if n > 0 { format!("{name} {n}") } else { name.to_string() })
        } else { tool_btn(id, glyph, n).tip_above(crate::settings::text(tip), None) };
        // hung from the button (at the bar's right: its right edges lined up), its height kept to the window
        // pressed again while its panel is open, it shuts it (Radix's trigger toggles)
        let was = v.popup_open_from(id);
        row = row.child(b.relative().child(v.anchor(id))
            .on_click(cx.listener(move |v, _, window, cx| if was { v.close_popup(window, cx) } else { v.hang_popup(id, crate::design::Align::End, |v, pos| panels::open(v, kind, pos, window, cx)) })));
    }
    row
}

/// A square tool of the bar (`design::Button`, ghost, 28); `off` greys it out and makes it inert.
fn icon_button(id: &'static str, glyph: &'static str, off: bool) -> crate::design::Button { crate::design::Button::ghost(id).icon(glyph).disabled(off) }

/// A file is one table with one view: the pane's chrome is one line. Left, 添加记录; right, 撤销 and
/// 重做, the view's tools (字段配置 … 填色), 表内搜索, the 「…」 menu (and, for a page's table opened
/// full, back to the page).
pub(crate) fn bar(v: &TableView, t: &Table, view: &View, cx: &Context<TableView>) -> AnyElement {
    let (can_undo, can_redo) = { let d = &v.state.read(cx).doc; (d.can_undo(), d.can_redo()) };
    let divider = || div().flex_none().w(px(1.)).h(px(16.)).mx(px(4.)).bg(line());
    let more_open = v.popup_open_from("tb-more");
    let left = crate::design::Button::ghost("tb-add").icon("plus").label(crate::settings::label("添加记录")).on_click(cx.listener(|v, _, window, cx| v.add_record(None, window, cx)));
    let right = div().flex_none().flex().items_center().gap(px(4.))
        .child(icon_button("tb-undo", "undo", !can_undo).on_click(cx.listener(|v, _, _, cx| v.undo(cx))))
        .child(icon_button("tb-redo", "redo", !can_redo).on_click(cx.listener(|v, _, _, cx| v.redo(cx))))
        .child(divider())
        .child(tool_icons(v, t, view, true, cx))
        .child(divider())
        .child(icon_button("tb-find", "search", false).on_click(cx.listener(|v, _, window, cx| v.open_find(window, cx))))
        .child(icon_button("tb-more", "ellipsis", false).has_popup().relative().child(v.anchor("tb-more")).on_click(cx.listener(move |v, _, window, cx| if more_open { v.close_popup(window, cx) } else { v.hang_popup("tb-more", crate::design::Align::End, |v, pos| v.open_popup(pos, Popup::More, cx)) })))
        .when(!v.standalone, |d| d.child(icon_button("tb-collapse", "x", false).tip_above(crate::settings::text("退出全屏"), None).on_click(cx.listener(|_, _, _, cx| cx.emit(TableEvent::Close)))));
    div().id("tb-bar").flex_none().h(px(BAR_H)).flex().items_center().justify_between().gap(px(8.)).px(px(12.)).border_b_1().border_color(line())
        .child(left).child(right)
        .into_any_element()
}

/// A table in a page: one line. Left, the data table's mark and its name (a library file's name, or the
/// table's for one made inside the page, which can be renamed here); right, while the pointer is over the
/// block (or a panel of theirs is open), the tools as icons and 全屏.
pub(crate) fn inline_header(v: &TableView, t: &Table, view: &View, cx: &Context<TableView>) -> AnyElement {
    let o = &view.opts;
    let tid = t.id;
    // a library file goes by its name (rename it in the sidebar); one made inside a page sits in .assets under an id, and goes by its table's
    let (name, own) = { let p = &v.state.read(cx).path; if p.components().any(|c| c.as_os_str() == ".assets") { (t.name.clone(), true) } else { (p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), false) } };
    let renaming = matches!(v.rename, Some(Rename::Table(id)) if id == tid);
    let left = div().flex_none().flex().items_center().gap(px(6.)).px(px(4.)).group("tb-in-name")
        .child(img("illus/kinds/datatable.svg").flex_none().size(px(16.)))
        .child(if renaming { rename_box(v, cx).into_any_element() } else {
            div().id("tb-in-name").max_w(px(260.)).h(px(28.)).flex().items_center().overflow_hidden().whitespace_nowrap().text_ellipsis().font_weight(FontWeight::MEDIUM).child(ui_text(name))
                .when(own, |d| d.cursor_text().on_click(cx.listener(move |v, ev: &ClickEvent, window, cx| if ev.click_count() >= 2 { v.begin_rename(Rename::Table(tid), window, cx); })))
                .into_any_element() })
        .when(own && !renaming, |d| d.child(div().id("tb-in-rename").flex_none().size(px(24.)).rounded(px(4.)).flex().items_center().justify_center().cursor_control()
            .invisible().group_hover("tb-in-name", |s| s.visible()).hover(|s| s.bg(Theme::fill_hover()))
            .child(icon("pen-line", 14., Theme::text_caption())).tip_above(crate::settings::text("重命名"), None)
            .on_click(cx.listener(move |v, _, window, cx| v.begin_rename(Rename::Table(tid), window, cx)))));
    let open = v.popup.is_some();
    let right = div().flex_none().flex().items_center().gap(px(4.)).when(!open, |d| d.invisible().group_hover("tb-block", |s| s.visible()))
        .child(tool_icons(v, t, view, false, cx))
        .child(div().flex_none().w(px(1.)).h(px(16.)).mx(px(4.)).bg(line()))
        .child(icon_button("tb-in-full", "maximize", false).tip_above(crate::settings::text("全屏"), None).on_click(cx.listener(|_, _, _, cx| cx.emit(TableEvent::Expand))));
    // an active filter / sort / group shows even at rest: the rows are not all there
    let hint = (!open && (!o.filter.conds.is_empty() || !o.sorts.is_empty() || !o.groups.is_empty())).then(|| div().flex_none().group_hover("tb-block", |s| s.invisible())
        .size(px(6.)).rounded_full().bg(crate::design::color::foreground()));
    // the dot sits where the tools will appear, at the right end
    div().id("tb-inline-head").flex_none().h(px(INLINE_HEAD_H)).flex().items_center().justify_between()
        .child(left).child(div().relative().flex_none().flex().items_center().child(right).children(hint.map(|h| div().absolute().right(px(4.)).top(px(11.)).child(h))))
        .into_any_element()
}

/// The rename box: the name, all of it selected, in `rename_frame`.
pub(crate) fn rename_box(v: &TableView, cx: &Context<TableView>) -> Div {
    rename_frame(div().flex_none().w(px(160.)).h(px(28.)).px(px(8.)), cx).child(div().flex_1().child(v.aux.clone()))
}

/// The edge of a rename box: a ring drawn as two shadows (a 1pt line and a faint halo) rather than a
/// border, so a box that lands on half a pixel in a page shows the same weight on all four sides.
/// A press anywhere outside it keeps the name typed and ends renaming.
fn rename_frame(d: Div, cx: &Context<TableView>) -> Div {
    let ring = |a: f32, spread: f32, blur: f32| { let mut c = Theme::primary(); c.a = a; BoxShadow { color: c, offset: point(px(0.), px(0.)), blur_radius: px(blur), spread_radius: px(spread), inset: false } };
    d.flex().items_center().rounded(px(crate::design::geo().tool_r)).bg(Theme::bg_body()).shadow(vec![ring(0.9, 1., 0.5), ring(0.15, 3., 1.)])
        .on_mouse_down_out(cx.listener(|v, _, _, cx| v.finish_rename(true, cx)))
}


/// 表内搜索: a box at the top right of the view, with the match count and ‹ ›.
pub(crate) fn find_bar(v: &TableView, cx: &Context<TableView>) -> Option<AnyElement> {
    let f = v.find.as_ref()?;
    let n = f.hits.len();
    let empty = v.find_input.read(cx).text.is_empty();
    let step = |id: &'static str, glyph: &'static str, by: i32| mini_btn(id, glyph).on_click(cx.listener(move |v, _, _, cx| v.find_step(by, cx)));
    Some(div().absolute().top(px(8.)).right(px(16.)).child(crate::design::Popover::new("tb-findbar").occlude().h(px(40.)).w(px(320.)).px(px(10.)).flex().items_center().gap(px(6.))
        .child(icon("search", 14., Theme::text_placeholder()))
        .child(div().flex_1().min_w_0().child(v.find_input.clone()))
        .child(div().flex_none().text_size(px(12.)).text_color(Theme::text_caption()).child(if empty { String::new() } else if n == 0 { label("无结果") } else { format!("{}/{n}", f.at + 1) }))
        .child(step("tb-find-prev", "chevron-left", -1)).child(step("tb-find-next", "chevron-right", 1))
        .child(mini_btn("tb-find-close", "x").on_click(cx.listener(|v, _, window, cx| v.close_find(window, cx))))).into_any_element())
}

/// Rows are ticked: how many, and what can be done with them.
pub(crate) fn selection_bar(v: &TableView, _t: &Table, cx: &Context<TableView>) -> Option<AnyElement> {
    let n = v.rows_sel.len();
    if n == 0 { return None; }
    let btn = |id: &'static str, glyph: &'static str, text: &str, danger: bool| ghost_btn(id, glyph, label(text)).variant(if danger { crate::design::ButtonVariant::Destructive } else { crate::design::ButtonVariant::Ghost });
    Some(div().absolute().bottom(px(16.)).left_0().right_0().flex().justify_center().child(crate::design::Popover::new("tb-selbar").occlude().h(px(44.)).px(px(12.)).flex().items_center().gap(px(8.))
        .child(div().text_color(Theme::text()).child(crate::localized_count!(n, "已选 {n} 条记录", "{n} record selected", "{n} records selected")))
        .child(div().w(px(1.)).h(px(16.)).bg(Theme::line_divider()))
        .child(btn("tb-sel-dup", "copy", "创建副本", false).on_click(cx.listener(|v, _, _, cx| { let (tid, ids) = (v.table, v.rows_sel.iter().copied().collect::<Vec<_>>()); v.edit(cx, |d| d.duplicate_records(tid, &ids)); })))
        .child(btn("tb-sel-del", "bin", "删除", true).on_click(cx.listener(|v, _, window, cx| delete_rows(v, window, cx))))
        .child(btn("tb-sel-none", "x", "取消选择", false).on_click(cx.listener(|v, _, _, cx| { v.rows_sel.clear(); cx.notify(); })))).into_any_element())
}

/// Delete the ticked rows, or else the rows of the selected cells.
pub(crate) fn delete_rows(v: &mut TableView, window: &mut Window, cx: &mut Context<TableView>) {
    let ids = target_rows(v, None, cx);
    notes::remove_records(v, ids, window, cx);
}

/// The rows an action is about: the ticked ones, else those of the cell range, else `rec`.
fn target_rows(v: &TableView, rec: Option<RecId>, cx: &App) -> Vec<RecId> {
    if !v.rows_sel.is_empty() && rec.is_none_or(|r| v.rows_sel.contains(&r)) { return v.rows_sel.iter().copied().collect(); }
    let st = v.state.read(cx);
    let from_range = st.doc.base.table(v.table).and_then(|t| t.view(v.view).map(|view| (t, v.cols(t, view)))).map(|(t, cols)| v.sel_cells(t, &cols).iter().filter_map(|row| row.first().map(|c| c.0)).collect::<Vec<_>>()).unwrap_or_default();
    match rec {
        Some(r) if !from_range.contains(&r) => vec![r],
        _ if from_range.is_empty() => rec.into_iter().collect(),
        _ => from_range,
    }
}

pub(crate) fn add_field(v: &mut TableView, at: Option<usize>, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<TableView>) {
    v.commit_edit(true, window, cx);
    let form = fields::FieldForm::add(v, at, window, cx);
    v.open_popup(pos, Popup::FieldForm(form), cx);
}

pub(crate) fn edit_field(v: &mut TableView, fid: FieldId, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<TableView>) {
    v.commit_edit(true, window, cx);
    let Some(form) = fields::FieldForm::edit(v, fid, window, cx) else { return };
    v.open_popup(pos, Popup::FieldForm(form), cx);
}

fn shell(id: &'static str, w: f32, room: f32, cx: &Context<TableView>) -> crate::design::Popover {
    crate::design::Popover::new(id).occlude().w(px(w)).py(px(4.)).fit(room).on_mouse_down_out(cx.listener(|v, _, window, cx| if v.dropdown.is_none() { v.close_popup(window, cx) }))
}

/// The open popup, hung at its position.
pub(crate) fn popup(v: &TableView, base: &Base, t: &Table, view: &View, _window: &mut Window, cx: &Context<TableView>) -> Option<AnyElement> {
    let (pos, p) = v.popup.as_ref()?;
    let el = match p {
        Popup::FieldMenu(f) => field_menu(v, t, view, *f, *pos, cx),
        Popup::FieldForm(form) => fields::render(v, base, t, form, cx),
        Popup::CellMenu(r) => cell_menu(v, t, view, *r, cx),
        Popup::Select { rec, field, editing } => editors::select_popup(v, t, *rec, *field, *editing, cx),
        Popup::Date { rec, field, year, month } => editors::date_popup(v, t, *rec, *field, *year, *month, cx),
        Popup::Links { rec, field } => editors::links_popup(v, base, t, *rec, *field, cx),
        Popup::Files { rec, field } => editors::files_popup(v, t, *rec, *field, cx),
        Popup::NotePick { rec, field, new } => notes::pick_popup(v, *rec, *field, *new, cx),
        Popup::Panel(panel) => panels::render(v, base, t, view, panel, cx),
        Popup::More => more_menu(v, cx),
    };
    // hung from its button by the corner `hang` gave; at the pointer, by its top left
    Some(deferred(anchored().anchor(v.popup_corner.unwrap_or(Anchor::TopLeft)).position(*pos).snap_to_window_with_margin(px(8.)).child(el)).with_priority(5).into_any_element())
}

/// The list on top of a popup (a form's select boxes).
pub(crate) fn dropdown(v: &TableView, cx: &Context<TableView>) -> Option<AnyElement> {
    let d = v.dropdown.as_ref()?;
    let mut list = crate::design::Popover::new("tb-dropdown").occlude().w(px(d.width)).fit(crate::design::room(d.pos, d.corner).min(320.)).py(px(4.))
        .on_mouse_down_out(cx.listener(|v, _, _, cx| { v.dropdown = None; cx.notify(); }));
    for (i, it) in d.items.iter().enumerate() {
        let pick = d.pick.clone();
        list = list.child(list_row(("tb-drop", i))
            .when_some(it.glyph, |d, g| d.child(icon(g, 15., Theme::icon())))
            .child(match it.tag { Some(slot) => div().flex_1().min_w_0().flex().child(tag(&it.label, slot)), None => div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().when(it.on, |d| d.text_color(crate::design::color::foreground())).child(it.label.clone()) })
            .when(it.on, |d| d.child(icon("check", 14., crate::design::color::foreground())))
            .on_click(cx.listener(move |v, _, window, cx| { v.dropdown = None; pick(v, i, window, cx); cx.notify(); })));
    }
    Some(deferred(anchored().anchor(d.corner).position(d.pos).snap_to_window_with_margin(px(8.)).child(list)).with_priority(6).into_any_element())
}

/// 飞书's column menu.
fn field_menu(v: &TableView, t: &Table, view: &View, fid: FieldId, pos: Point<Pixels>, cx: &Context<TableView>) -> AnyElement {
    let Some(at) = t.fields.iter().position(|f| f.id == fid) else { return div().into_any_element() };
    let cols = v.cols(t, view);
    let col = cols.index(fid).unwrap_or(0);
    let primary = at == 0;
    let title = t.fields.first().map(|f| f.id);
    let picked: Vec<FieldId> = if v.col_sel.len() > 1 && v.col_sel.contains(&fid) { v.col_sel.clone() } else { vec![fid] }.into_iter().filter(|f| Some(*f) != title).collect();
    let folder = v.state.read(cx).folder.is_some();
    let frozen_here = cols.frozen == col + 1;
    // 自动换行 for this column, or all the selected ones with it (the title too)
    let wrap_cols: Vec<FieldId> = if v.col_sel.len() > 1 && v.col_sel.contains(&fid) { v.col_sel.clone() } else { vec![fid] };
    let wraps = !view.opts.nowrap.contains(&fid);
    let tid = t.id;
    let close = |v: &mut TableView, window: &mut Window, cx: &mut Context<TableView>| v.close_popup(window, cx);
    // a new field lands beside this one in the view, whatever the table's own order
    let insert = move |v: &mut TableView, after: bool, window: &mut Window, cx: &mut Context<TableView>| {
        v.popup = None;
        let form = fields::FieldForm::add(v, Some(at + after as usize), window, cx).beside(fid, after);
        v.swap_popup(pos, Popup::FieldForm(form), cx);
    };
    let sort = move |v: &mut TableView, desc: bool, window: &mut Window, cx: &mut Context<TableView>| { v.edit_view(cx, |view| view.opts.sorts = vec![SortBy { field: fid, desc }]); close(v, window, cx); };
    shell("tb-field-menu", crate::design::menu_w::SM, v.popup_room(), cx)
        .child(menu_item("tb-fm-edit", "pen-line", label("修改字段/列"), false).on_click(cx.listener(move |v, _, window, cx| { v.commit_edit(true, window, cx); let Some(form) = fields::FieldForm::edit(v, fid, window, cx) else { return }; v.swap_popup(pos, Popup::FieldForm(form), cx); })))
        .child(menu_item("tb-fm-dup", "copy", label("复制字段/列"), false).on_click(cx.listener(move |v, _, window, cx| { v.edit(cx, |d| d.duplicate_field(tid, fid)); close(v, window, cx); })))
        .child(menu_rule())
        .when(!primary, |d| d.child(menu_item("tb-fm-left", "indent-decrease", label("向左插入字段/列"), false).on_click(cx.listener(move |v, _, window, cx| insert(v, false, window, cx)))))
        .child(menu_item("tb-fm-right", "indent-increase", label("向右插入字段/列"), false).on_click(cx.listener(move |v, _, window, cx| insert(v, true, window, cx))))
        .child(menu_item("tb-fm-freeze", "pin", label(if frozen_here { "取消冻结" } else { "冻结至此字段/列" }), false).on_click(cx.listener(move |v, _, window, cx| {
            v.edit_view(cx, |view| view.opts.frozen = if frozen_here { 0 } else { col + 1 });
            v.scroll.x = 0.;
            close(v, window, cx);
        })))
        // a switch: flips in place, the menu stays open (as 标题行 in a page's table)
        .child(crate::design::MenuItem::new("tb-fm-wrap").editor_icon("wrap-text").label(label("自动换行")).switch(wraps).on_click(cx.listener(move |v, _, _, cx| {
            let ids = wrap_cols.clone();
            v.edit_view(cx, |view| for f in ids { if wraps { view.opts.nowrap.insert(f); } else { view.opts.nowrap.remove(&f); } });
            cx.notify();
        })))
        .child(menu_rule())
        .child(menu_item("tb-fm-asc", "sort-down", label("按 A 到 Z 排序"), false).on_click(cx.listener(move |v, _, window, cx| sort(v, false, window, cx))))
        .child(menu_item("tb-fm-desc", "sort-down", label("按 Z 到 A 排序"), false).on_click(cx.listener(move |v, _, window, cx| sort(v, true, window, cx))))
        .child(menu_item("tb-fm-filter", "text-search", label("按此字段筛选"), false).on_click(cx.listener(move |v, _, window, cx| {
            v.edit_view(cx, |view| view.opts.filter.conds.push(Cond { field: fid, op: FilterOp::Contains, value: String::new(), date: DateRef::Exact }));
            v.popup = None;
            panels::open(v, panels::Kind::Filter, pos, window, cx);
        })))
        .child(menu_item("tb-fm-group", "view-list", label("按此字段分组"), false).on_click(cx.listener(move |v, _, window, cx| { v.edit_view(cx, |view| view.opts.groups = vec![SortBy { field: fid, desc: false }]); close(v, window, cx); })))
        // with several columns selected (this one among them) hide and delete act on all of them but the title;
        // the title alone: delete shows, dimmed, saying why
        .child(menu_rule())
        .when(picked.is_empty(), |d| d.child(menu_item("tb-fm-del", "bin", label("删除字段/列"), true).disabled(true).description(label("主字段作为记录标题保留"))))
        .when(!picked.is_empty(), |d| { let (n, hide, del) = (picked.len(), picked.clone(), picked.clone()); d
            .child(menu_item("tb-fm-hide", "eye", if n > 1 { crate::localized_format!("隐藏 {n} 个字段", "Hide {n} fields") } else { label("隐藏字段/列") }, false)
                .on_click(cx.listener(move |v, _, window, cx| { let ids = hide.clone(); v.edit_view(cx, |view| view.opts.hidden.extend(ids)); v.col_sel.clear(); close(v, window, cx); })))
            // a 文件夹表's column is a property of its pages: hiding it leaves them be, this takes it out of every one
            .child(menu_item("tb-fm-del", "bin", match (folder, n > 1) {
                    (true, true) => crate::localized_format!("从所有文档删除这 {n} 个属性", "Delete these {n} properties from all documents"),
                    (true, false) => crate::settings::tr("从所有文档删除这个属性", "Delete this property from all documents").into(),
                    (false, true) => crate::localized_format!("删除 {n} 个字段", "Delete {n} fields"),
                    (false, false) => label("删除字段/列"),
                }, true)
                .on_click(cx.listener(move |v, _, window, cx| {
                    close(v, window, cx);
                    if !folder { return notes::remove_fields(v, del.clone(), window, cx) }
                    let (tid, ids) = (v.table, del.clone());
                    v.edit_pages(crate::settings::tr("从所有文档删除属性", "Delete from all documents"), true, cx, move |d| { d.remove_fields(tid, &ids); });
                }))) })
        .into_any_element()
}

/// The cell's (row's) right-click menu.
fn cell_menu(v: &TableView, t: &Table, view: &View, rec: RecId, cx: &Context<TableView>) -> AnyElement {
    let tid = t.id;
    let n = target_rows(v, Some(rec), cx).len();
    let manual = view.opts.sorts.is_empty() && view.opts.groups.is_empty();
    let insert = move |v: &mut TableView, below: bool, window: &mut Window, cx: &mut Context<TableView>| {
        let (with, first) = { let st = v.state.read(cx); let t = st.doc.base.table(tid); (t.zip(t.and_then(|t| t.view(v.view))).map(|(t, view)| query::defaults_for(t, view, None)).unwrap_or_default(), t.and_then(|t| t.view(v.view).and_then(|view| t.visible_fields(view).first().map(|f| f.id)))) };
        // with a range (or rows ticked) the new row goes above the first of them or below the last, not beside the one clicked
        let rows = target_rows(v, Some(rec), cx);
        let ids = v.edit(cx, |d| {
            let at = d.base.table(tid).and_then(|t| { let at = rows.iter().filter_map(|r| t.index_of(*r)); if below { at.max() } else { at.min() } }).map(|i| i + below as usize);
            d.add_records(tid, at, 1, &with)
        });
        if let (Some(id), Some(f)) = (ids.first(), first) { v.sel = Some(Sel { anchor: (*id, f), head: (*id, f) }); }
        v.close_popup(window, cx);
    };
    shell("tb-cell-menu", crate::design::menu_w::SM, v.popup_room(), cx)
        .when(manual, |d| d
            .child(menu_item("tb-cm-up", "plus", label("向上插入 1 行"), false).on_click(cx.listener(move |v, _, window, cx| insert(v, false, window, cx))))
            .child(menu_item("tb-cm-down", "plus", label("向下插入 1 行"), false).on_click(cx.listener(move |v, _, window, cx| insert(v, true, window, cx))))
            .child(menu_rule()))
        .child(menu_item("tb-cm-open", "expand", label("查看详情"), false).on_click(cx.listener(move |v, _, window, cx| { v.popup = None; record::open(v, rec, window, cx); })))
        // on a 笔记 cell: point it at a note the library has
        .when_some(v.sel.map(|s| s.head).filter(|c| c.0 == rec && t.field(c.1).is_some_and(|f| f.ty == FieldType::Note) && notes::allowed(v, cx)), |d, cell| {
            let at = v.popup.as_ref().map(|p| p.0).unwrap_or_default();
            d.child(menu_item("tb-cm-note", "link", label("指向已有笔记"), false).on_click(cx.listener(move |v, _, window, cx| notes::open_pick(v, cell, at, false, window, cx))))
        })
        .child(menu_item("tb-cm-copy", "copy", label("复制"), false).on_click(cx.listener(|v, _, window, cx| { keys::copy(v, false, cx); v.close_popup(window, cx); })))
        .child(menu_item("tb-cm-paste", "file-text", label("粘贴"), false).on_click(cx.listener(|v, _, window, cx| { keys::paste(v, cx); v.close_popup(window, cx); })))
        .child(menu_item("tb-cm-dup", "copy", label("创建副本"), false).on_click(cx.listener(move |v, _, window, cx| { let ids = target_rows(v, Some(rec), cx); v.edit(cx, |d| d.duplicate_records(tid, &ids)); v.close_popup(window, cx); })))
        .child(menu_rule())
        .child(menu_item("tb-cm-del", "bin", if n > 1 { crate::localized_format!("删除 {n} 条记录", "Delete {n} records") } else { label("删除记录") }, true).on_click(cx.listener(move |v, _, window, cx| {
            let ids = target_rows(v, Some(rec), cx);
            v.close_popup(window, cx);
            notes::remove_records(v, ids, window, cx);
        })))
        .into_any_element()
}

fn more_menu(v: &TableView, cx: &Context<TableView>) -> AnyElement {
    shell("tb-more-menu", crate::design::menu_w::SM, v.popup_room(), cx)
        .child(menu_item("tb-mm-export", "export", label("导出为 CSV"), false).on_click(cx.listener(|v, _, window, cx| { v.close_popup(window, cx); keys::export_csv(v, window, cx); })))
        .child(menu_item("tb-mm-md", "copy", label("复制为 Markdown 表格"), false).on_click(cx.listener(|v, _, window, cx| { keys::copy(v, true, cx); v.close_popup(window, cx); })))
        .into_any_element()
}
