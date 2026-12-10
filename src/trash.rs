//! 回收站 page and the confirmation dialogs (删除, 恢复, 彻底删除).
//! Deleted pages wait in the library's `trash/` for the 自动删除 days (1–30, the
//! header's dropdown); each row is a
//! deleted page together with the child pages that went with it.

use crate::app::{Confirm, ConfirmCancel, ConfirmOk, Workspace};
use crate::settings::display_title;
use crate::search::doc_icon_named;
use crate::store::{TRASH_DAYS, TrashEntry};
use crate::design::{MenuItem, MenuLabel, MenuSeparator, Popover};
pub(crate) use crate::ui::{ToastKind, list_header_text, row_hover, row_line};
use crate::design::{Button, ButtonSize, Checkbox, Dialog};
use crate::design::Pointer;
use crate::theme::{self, Theme};
use crate::ui::{ROW_RADIUS, TipExt, TitleBarExt, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};

pub const TRASH_MENU_W: f32 = crate::design::menu_w::SM;

struct ListedTrash { lists: Vec<(String, Vec<TrashEntry>)>, warnings: Vec<String> }
struct PurgedTrash { errors: Vec<String> }

/// 自动删除's choices; 自定义 steps through the days between them.
const DAY_CHOICES: [u64; 5] = [1, 3, 7, 14, 30];

/// A row's icon, the sidebar's for what it was: a folder's glyph, a file's
/// (Markdown, 画板, 数据表), else the page's emoji or the page glyph.
#[derive(Debug, PartialEq)]
enum RowIcon<'a> { Emoji(&'a str), Glyph(&'static str) }

fn row_icon(t: &TrashEntry) -> RowIcon<'_> {
    match &t.icon {
        _ if t.meta.folder.is_some() => RowIcon::Glyph("folder"),
        _ if t.meta.named_by_file() => RowIcon::Glyph(crate::search::file_glyph(&t.meta)),
        Some(e) => RowIcon::Emoji(e),
        None => RowIcon::Glyph("doc"),
    }
}

/// 剩余时间: whole days left before the automatic 彻底删除.
fn remaining(deleted: u64, days: u64) -> String {
    let end = deleted + days * 86_400;
    let left = end.saturating_sub(crate::time::now());
    if left < 86_400 { crate::settings::text("即将彻底删除").into() } else { crate::localized_count!(left.div_ceil(86_400), "{} 天", "{} day", "{} days", left.div_ceil(86_400)) }
}

/// The page header, as tall as the document's so the header pills sit in
/// the same place: a 17pt semibold view title, and the open-sidebar
/// button (and a downloaded update's) when the sidebar is hidden.
pub(crate) fn page_header(ws: &Workspace, title: &'static str, left: f32, cx: &mut Context<Workspace>) -> Stateful<Div> {
    page_header_with(ws, div().text_size(px(17.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(crate::settings::label(title)), left, cx)
}

/// `page_header` with any title element (a folder page puts its breadcrumbs there).
pub(crate) fn page_header_with(ws: &Workspace, title: impl IntoElement, left: f32, cx: &mut Context<Workspace>) -> Stateful<Div> {
    // iOS: the drawer's button on its icon column (回收站's 展开侧栏 places its own)
    let ios = cfg!(mobile);
    div()
        .id("page-header")
        .h(px(crate::app::HEADER_H))
        .flex_none()
        .flex()
        .items_center()
        // Clear of the traffic lights, like the document header.
        .pl(if !ws.tabs.corner.get() { px(left) } else if ios && ws.view != crate::app::View::Trash { px(crate::sidebar::TOUCH_BUTTON_X) } else { px(theme::traffic_lights_w()) })
        .pr(px(crate::ui::header_right_inset()))
        .title_bar()
        // 回收站 (设置's sidebar): 展开侧栏, as 设置's own header; a folder's page: the toggle. Either
        // way then the document header's rule, so the text after it starts where a document's
        // path does (a plain title 4 further in: a path's links carry 4 of padding).
        .when(ws.tabs.corner.get() && ws.view == crate::app::View::Trash, |d| d.child(ws.header_navigation(cx))
            .child(div().ml(px(12.)).mr(px(16.)).child(crate::design::Separator::new().vertical().h(px(18.)))))
        .when(ws.tabs.corner.get() && ws.view != crate::app::View::Trash, |d| {
            d.child(
                if ios { Button::ghost("open-sidebar").no_drag().icon(crate::sidebar::toggle_glyph(false)) } else { crate::ui::sidebar_opener("open-sidebar").ml(px(4.)) }
                    .tip(crate::settings::tr("展开侧栏", "Show sidebar"), Some(crate::shortcuts::hint("workspace::ToggleSidebar", "⌘ + ⌥ + B")))
                    .on_click(cx.listener(|w, _, _, cx| w.set_sidebar(true, cx))),
            )
            // the sidebar's update button (a downloaded update), by its button while it is hidden, as on a document's header
            .children(if ios { None } else { crate::settings::update_pill(cx) }.map(|p| div().ml(px(crate::app::HEADER_ACTIONS_GAP)).flex().child(p)))
            .child(div().mx(px(12.)).child(crate::design::Separator::new().vertical().h(px(18.))))
        })
        .child(title)
        .child(div().flex_1())
}

/// Centred empty-state illustration and caption.
/// An illustration in the app's look: `illus/dark/…` beside `illus/…` holds the dark one (light greys
/// mirrored to deep ones), so a white bin doesn't glow on a dark page.
pub(crate) fn illus_for(path: &'static str) -> SharedString {
    if crate::theme::dark() && let Some(name) = path.strip_prefix("illus/") {
        let dark = format!("illus/dark/{name}");
        if crate::assets::get(&dark).is_some() { return dark.into() }
    }
    path.into()
}

pub(crate) fn empty_state(illus: &'static str, text: &'static str) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .pb(px(64.))
        .child(img(illus_for(illus)).size(px(120.)))
        .child(div().mt(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(Theme::text_caption()).child(text))
}

impl Workspace {
    /// Where a trashed page goes back to: its parent if that page is live, else the top-level
    /// folder whose 回收站 holds it (its row's name, as the sidebar shows it).
    fn trash_location(&self, t: &TrashEntry) -> String {
        if let Some(e) = t.parent.as_ref().and_then(|p| self.entries.iter().find(|e| &e.id == p)) { return display_title(&e.title) }
        let Some(key) = self.store.trash_top(&t.id) else { return crate::settings::label("我的文档") };
        let row = crate::shared_store::top_row(&key);
        self.entries.iter().find(|e| e.id == row).map(|e| display_title(&e.title))
            .or_else(|| self.store.top_path(&key).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())))
            .unwrap_or_else(|| crate::settings::label("我的文档"))
    }

    pub(crate) fn render_trash(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.phone(window) { return self.render_trash_phone(window, cx) }
        // 清空回收站: a labelled button, only when there is something to empty.
        let empty = (!self.trash.is_empty()).then(|| Button::ghost("trash-empty").no_drag().mr(px(8.)).icon("bin").label(crate::settings::text("清空回收站"))
            .on_click(cx.listener(|w, _, _, cx| { w.trash_menu = None; w.confirm = Some(Confirm::EmptyTrash); cx.notify(); })));
        // 自动删除: how long a page waits, a dropdown beside 清空回收站 (#410).
        let days = self.store.trash_days();
        let open = self.trash_days_menu;
        let auto = Button::ghost("trash-days").no_drag().mr(px(4.)).has_popup().selected(open)
            .label(crate::localized_count!(days, "{} 天后自动删除", "Delete after {} day", "Delete after {} days", days)).icon_end("chevron-down")
            .relative().child(self.folder_page.track("trash-days"))
            .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.trash_menu = None; w.trash_days_menu = !open; cx.notify(); }))
            .on_click(crate::design::focus::keyboard_click(cx.listener(move |w, _, _, cx| { w.trash_menu = None; w.trash_days_menu = !open; cx.notify(); })));
        let header = page_header(self, "回收站", 26., cx).child(auto).children(empty).child(
            crate::ui::header_icon("trash-search", "search").has_popup()
                .tip_label(crate::shortcuts::keys(crate::settings::text("搜索(⌘ + J)")).into(), crate::ui::TipSide::Below)
                .on_click(cx.listener(|_, _, window, cx| window.dispatch_action(Box::new(crate::app::FocusSearch), cx))),
        );
        if self.trash.is_empty() {
            return crate::app::glass_page(header, crate::app::HEADER_H, None, empty_state("illus/empty-trash.svg", crate::settings::text("回收站暂无内容")).pt(px(crate::app::HEADER_H))).into_any_element();
        }
        // 顶栏连表头一起浮在玻璃上
        const TOP: f32 = crate::app::HEADER_H + 33.;
        // The list: 13pt tertiary headers over a hairline,
        // 15pt titles, 13pt secondary cells.
        let col = |w: Option<f32>, label: &'static str| {
            div()
                .when_some(w, |d, w| d.w(px(w)).flex_none())
                .when(w.is_none(), |d| d.flex_1().min_w_0())
                .pl(px(20.))
                .text_size(px(13.))
                .line_height(px(24.))
                .text_color(list_header_text())
                .child(crate::settings::label(label))
        };
        // A row is lit while hovered or holding its menu; the lines touching it hide.
        let lit = |i: usize| self.trash.get(i).is_some_and(|t| {
            self.folder_page.list_hover.as_ref().is_some_and(|h| *h == format!("trash-row-{}", t.id))
                || self.trash_menu.as_ref().is_some_and(|(m, _, _)| *m == t.id)
        });
        let table_header = div()
            .h(px(33.))
            .flex_none()
            .mx(px(24.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(row_line(lit(0)))
            .child(col(None, "标题"))
            .child(col(Some(168.), "位置"))
            .child(col(Some(168.), "剩余时间"))
            .child(div().w(px(48.)).flex_none());
        let scroll = crate::design::scroll::handle("trash-list");
        let mut list = div().id("trash-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&scroll).px(px(24.)).pt(px(TOP)).pb(px(24.));
        for (i, t) in self.trash.iter().enumerate() {
            let (id, id2) = (t.id.clone(), t.id.clone());
            let menu_open = self.trash_menu.as_ref().is_some_and(|(m, _, _)| *m == t.id);
            let title = display_title(&t.title);
            let slot = format!("trash-more-{}", t.id);
            let (record, lookup, slot2) = (self.more_bounds.clone(), self.more_bounds.clone(), slot.clone());
            let more = Button::ghost(SharedString::from(slot.clone()))
                .sized(ButtonSize::Xs)
                .icon("ellipsis")
                .has_popup().selected(menu_open)
                .relative()
                .child(canvas(move |b, _, _| { record.borrow_mut().insert(slot.clone(), b); }, |_, _, _, _| {}).absolute().inset_0())
                .on_click(cx.listener(move |w, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    // hung from the measured button, never the pointer
                    let Some(b) = lookup.borrow().get(&slot2).copied() else { return };
                    let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None);
                    w.trash_menu = Some((id.clone(), pos, corner));
                    cx.notify();
                }));
            let key = SharedString::from(format!("trash-row-{}", t.id));
            list = list.child(
                div()
                    .id(key.clone())
                    .h(px(56.))
                    .flex()
                    .items_center()
                    .when(i > 0, |d| d.border_t_1().border_color(row_line(lit(i - 1) || lit(i))))
                    .hover(row_hover)
                    .on_hover(cx.listener(move |w, on: &bool, _, cx| if w.folder_page.hover_row(&key, *on) { cx.notify() }))
                    .when(menu_open, |d| d.bg(Theme::fill_hover()).rounded(px(ROW_RADIUS)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                            w.trash_menu = Some((id2.clone(), ev.position, Anchor::TopLeft));
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(24.))
                            .flex()
                            .items_center()
                            .child(match row_icon(t) {
                                RowIcon::Emoji(e) => div().size(px(24.)).mr(px(10.)).flex_none().flex().items_center().justify_center().text_size(px(18.)).child(e.to_string()),
                                RowIcon::Glyph(g) => doc_icon_named(g),
                            })
                            .child(div().min_w_0().text_size(px(15.)).line_height(px(22.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(title))),
                    )
                    .child(
                        div()
                            .w(px(168.))
                            .flex_none()
                            .pl(px(16.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon("folder", 16., Theme::icon()))
                            .child(div().min_w_0().text_size(px(13.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(self.trash_location(t)))),
                    )
                    .child(div().w(px(168.)).flex_none().pl(px(20.)).text_size(px(13.)).text_color(Theme::text_caption()).child(remaining(t.deleted, days)))
                    .child(div().w(px(48.)).flex_none().flex().justify_end().pr(px(12.)).child(more)),
            );
        }
        // the shared scrollbar, down to the window's corner (the rows keep 24 from the side: room enough)
        let top = div().flex_none().flex().flex_col().child(header).child(table_header);
        crate::app::glass_page(top, TOP, Some(scroll.clone()), list.child(crate::design::scroll::bar_corners("trash-list", &scroll, TOP, crate::design::scroll::WINDOW_R))).into_any_element()
    }

    /// 手机上的回收站：玻璃顶栏带返回，自动删除一行，删掉的页面一组（点开是恢复、彻底删除），清空回收站在最后。
    fn render_trash_phone(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        use crate::design::mobile::{self, GlassButton, ListGroup, ListRow, tone};
        let insets = window.insets();
        let (safe_top, bottom) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom));
        let days = self.store.trash_days();
        let open = self.trash_days_menu;
        let auto = ListRow::new("trash-days").title(crate::settings::tr("自动删除", "Auto-delete"))
            .detail(crate::localized_count!(days, "{} 天后", "After {} day", "After {} days", days)).chevron().selected(open).ends(true, true)
            .child(self.folder_page.track("trash-days"))
            .on_click(cx.listener(move |w, _, _, cx| { w.trash_menu = None; w.trash_days_menu = !open; cx.notify(); }));
        let n = self.trash.len();
        let mut rows = ListGroup::new("trash-rows");
        for (i, t) in self.trash.iter().enumerate() {
            let id = t.id.clone();
            let lead = match row_icon(t) {
                RowIcon::Emoji(e) => div().text_size(px(20.)).child(e.to_string()).into_any_element(),
                RowIcon::Glyph(g) => icon(g, 24., tone::title()).into_any_element(),
            };
            let line = format!("{} · {}", self.trash_location(t), remaining(t.deleted, days));
            let picked = self.trash_menu.as_ref().is_some_and(|(m, _, _)| *m == t.id);
            rows = rows.child(ListRow::new(SharedString::from(format!("trash-row-{}", t.id))).leading(lead).title(display_title(&t.title)).subtitle(Some(line))
                .selected(picked).rule(i + 1 < n).ends(i == 0, i + 1 == n)
                // 菜单从手指点的地方出来
                .on_click(cx.listener(move |w, ev: &ClickEvent, _, cx| {
                    w.trash_days_menu = false;
                    w.trash_menu = Some((id.clone(), ev.position(), Anchor::TopLeft));
                    cx.notify();
                })));
        }
        let empty_all = ListGroup::new("trash-empty-all").child(ListRow::new("trash-empty").title(crate::settings::text("清空回收站")).destructive(true).ends(true, true)
            .on_click(cx.listener(|w, _, _, cx| { w.trash_menu = None; w.confirm = Some(Confirm::EmptyTrash); cx.notify(); })));
        let scroll = crate::design::scroll::handle("trash-list");
        let room = mobile::bar_room(safe_top);
        let mut column = div().id("trash-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&scroll).flex().flex_col()
            .child(div().flex_none().h(px(room + 16.)))
            .child(ListGroup::new("trash-auto").child(auto))
            .child(mobile::section_footer(crate::settings::tr("删除的页面在回收站里保留这么久，到期后彻底删除。", "Deleted pages stay in the trash this long, then are deleted permanently.")));
        if self.trash.is_empty() {
            column = column.child(empty_state("illus/empty-trash.svg", crate::settings::text("回收站暂无内容")).min_h(px(360.)));
        } else {
            column = column.child(mobile::section_header(crate::localized_count!(n, "{} 项", "{} item", "{} items", n))).child(rows)
                .child(div().flex_none().h(px(20.))).child(empty_all);
        }
        column = column.child(div().flex_none().h(px(bottom + 32.)));
        let back = GlassButton::new("trash-back", "chevron-left").on_click(cx.listener(|w, _, _, cx| w.close_settings(cx)));
        mobile::page(tone::grouped(), safe_top, mobile::TopBar::new(crate::settings::text("回收站")).lead(back), &scroll, column)
            .text_color(tone::title()).font_family(theme::ui_family())
            .into_any_element()
    }

    pub(crate) fn render_trash_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.trash_days_menu { return self.render_trash_days_menu(cx) }
        let (id, pos, corner) = self.trash_menu.clone()?;
        let item = |key: &'static str, ic: &'static str, label: &'static str, danger: bool| crate::design::MenuItem::new(key).icon(ic).label(crate::settings::label(label)).destructive(danger);
        let (a, b) = (id.clone(), id);
        let menu = crate::design::Popover::new("trash-menu")
            .menu()
            // At least TRASH_MENU_W, wider when a label needs it (English
            // "Delete permanently" ran into the edge).
            .w(px(TRASH_MENU_W))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| {
                w.trash_menu = None;
                cx.notify();
            }))
            .keyboard(crate::docmenu::on_ws(cx, |w, cx| { w.trash_menu = None; cx.notify(); }))
            .child(item("tm-restore", "restore", crate::settings::text("恢复"), false).on_click(cx.listener(move |w, _, _, cx| {
                w.trash_menu = None;
                w.confirm = Some(Confirm::Restore(a.clone()));
                cx.notify();
            })))
            .child(item("tm-purge", "bin", crate::settings::text("彻底删除"), true).on_click(cx.listener(move |w, _, _, cx| {
                w.trash_menu = None;
                w.confirm = Some(Confirm::Purge(b.clone()));
                cx.notify();
            })));
        let room = if corner == Anchor::TopLeft { crate::design::window_room() } else { crate::design::room(pos, corner) };
        Some(
            deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu.fit(room)))
                .with_priority(2)
                .into_any_element(),
        )
    }

    /// 自动删除's menu: the usual days, then 自定义 a day at a time (1–30).
    fn render_trash_days_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.view.eq(&crate::app::View::Trash).then(|| self.folder_page.anchor("trash-days")).flatten()?;
        let days = self.store.trash_days();
        let set = |n: u64, close: bool| cx.listener(move |w: &mut Workspace, _: &ClickEvent, _: &mut Window, cx: &mut Context<Workspace>| {
            if w.store.set_trash_days(n).is_err() { w.show_toast(crate::settings::tr("设置保存失败", "Saving the setting failed"), cx); }
            if close { w.trash_days_menu = false; }
            w.trash = w.store.list_trash();
            cx.notify();
        });
        let mut menu = Popover::new("trash-days-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| { w.trash_days_menu = false; cx.notify(); }))
            .keyboard(crate::docmenu::on_ws(cx, |w, cx| { w.trash_days_menu = false; cx.notify(); }))
            .child(MenuLabel::new(crate::settings::tr("自动删除", "Auto-delete")));
        for n in DAY_CHOICES {
            menu = menu.child(MenuItem::new(SharedString::from(format!("trash-days-{n}"))).checked(days == n)
                .label(crate::localized_count!(n, "{} 天后", "After {} day", "After {} days", n)).on_click(set(n, true)));
        }
        let step = |id: &'static str, ic: &'static str, n: u64, on: bool| Button::ghost(id).sized(ButtonSize::Xs).icon(ic).disabled(!on).on_click(set(n, false));
        let custom = div().pl(px(12.)).pr(px(4.)).h(px(32.)).flex().items_center().gap(px(4.))
            .child(div().flex_1().text_size(px(theme::ui_font())).child(crate::settings::tr("自定义", "Custom")))
            .child(step("trash-days-minus", "minus", days.saturating_sub(1).max(1), days > 1))
            .child(div().w(px(56.)).flex().justify_center().text_size(px(theme::ui_font())).child(crate::localized_count!(days, "{} 天", "{} day", "{} days", days)))
            .child(step("trash-days-plus", "plus", (days + 1).min(TRASH_DAYS), days < TRASH_DAYS));
        menu = menu.child(MenuSeparator::new()).child(custom);
        let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None);
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu.fit(crate::design::room(pos, corner)))).with_priority(2).into_any_element())
    }

    pub(crate) fn restore_doc(&mut self, id: &str, cx: &mut Context<Self>) {
        let file_before = self.store.track_file_changes();
        match self.store.restore(id) {
            Ok(moved) => {
                let t = crate::design::Toast::new(crate::ui::ToastKind::Success, crate::settings::text("恢复成功"));
                // a page whose folder is gone came back to 我的文档
                self.show_toast_with(if moved { t.description(crate::settings::tr("原位置已删除的文档放在了“我的文档”", "Pages whose folder is gone are in My documents")) } else { t }, cx);
            }
            Err(e) => {
                let detail = e.chain().map(|cause| crate::settings::diagnostic(&cause.to_string())).collect::<Vec<_>>().join(": ");
                let msg = crate::localized_format!("恢复失败：{}", "Restoring the document failed: {}", detail);
                self.show_toast_kind(crate::ui::ToastKind::Error, &msg, cx);
                self.status = crate::app::SaveStatus::Failed(msg);
            }
        }
        self.entries.set(self.store.list());
        self.sort();
        self.sync_sub_pages(cx);
        self.trash = self.store.list_trash();
        self.show_store_warnings(cx);
        self.remember_files(file_before, crate::settings::tr("恢复", "Restore"));
    }

    fn purge_doc(&mut self, id: &str, cx: &mut Context<Self>) {
        let success = crate::settings::text("已彻底删除");
        self.purge_trash(vec![id.to_string()], success, None, cx);
    }

    /// 清空回收站: purges every trashed page; stops at the first failure.
    fn empty_trash(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.trash.iter().map(|t| t.id.clone()).collect();
        let success = crate::settings::text("已清空回收站");
        self.purge_trash(ids, success, None, cx);
    }

    /// 管理空间's 清空回收站 for one top-level folder (`key`); then 检查未使用资源 there, since the
    /// pictures only those pages used are unused now.
    fn empty_trash_of(&mut self, key: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.trash.iter().filter(|t| self.store.trash_top(&t.id).as_deref() == Some(key)).map(|t| t.id.clone()).collect();
        let root = self.store.top_keys_dirs().into_iter().find(|(k, _)| k == key).map(|(_, d)| d);
        if ids.is_empty() { if let Some(r) = root { self.check_unused(r, cx) } return }
        self.purge_trash(ids, crate::settings::text("已清空回收站"), root, cx);
    }

    /// `then`: a top-level folder to check for unused assets once the pages are gone.
    fn purge_trash(&mut self, ids: Vec<String>, success: &'static str, then: Option<std::path::PathBuf>, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy || ids.is_empty() { return; }
        let (later, after) = (ids.clone(), then.clone());
        if self.after_tree_writes(move |w, _, cx| w.purge_trash(later, success, after, cx)) { return; }
        let Some(task_guard) = self.store.begin_file_task() else { return };
        // Each top-level folder's 回收站 is its own: one writer, and one write, per top-level folder.
        let mut writers: Vec<(String, crate::store::Store, Vec<String>)> = vec![];
        for id in &ids {
            let Some(key) = self.store.trash_top(id) else { continue };
            match writers.iter_mut().find(|(k, _, _)| *k == key) {
                Some((_, _, v)) => v.push(id.clone()),
                None => if let Some(w) = self.store.top_writer(&key) { writers.push((key, w, vec![id.clone()])); },
            }
        }
        let task = cx.background_executor().spawn(async move {
            let (mut errors, mut lists, mut warnings) = (vec![], vec![], vec![]);
            for (key, mut writer, gone) in writers {
                // The 回收站's index is written once, not once a page.
                errors.extend(writer.purge_many(&gone).err().map(|e| e.to_string()));
                warnings.extend(writer.take_warnings());
                lists.push((key, writer.list_trash()));
            }
            (PurgedTrash { errors }, ListedTrash { lists, warnings })
        });
        // The rows go now; the 回收站 read back afterwards replaces this.
        let ids: std::collections::HashSet<String> = ids.into_iter().collect();
        self.trash.retain(|t| !ids.contains(&t.id));
        self.trash_menu = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let _task_guard = task_guard;
            let (done, listed) = task.await;
            let _ = this.update(cx, |w, cx| {
                for (key, trash) in listed.lists { w.trash = w.store.merge_trash(&key, trash); }
                let mut errors = done.errors;
                errors.extend(listed.warnings.iter().map(|s| crate::settings::diagnostic(s)));
                if errors.is_empty() {
                    w.show_toast(success, cx);
                    crate::qingyu::QingYu::saved(cx);
                    if let Some(root) = then { w.check_unused(root, cx) }
                } else {
                    let msg = errors.iter().map(|e| crate::localized_format!("删除失败：{}", "Deleting the document failed: {}", crate::settings::diagnostic(e))).collect::<Vec<_>>().join("；");
                    w.show_toast_kind(crate::ui::ToastKind::Error, &msg, cx);
                    w.status = crate::app::SaveStatus::Failed(msg);
                }
                cx.notify();
            });
        }).detach();
    }

    /// What the unused-asset sweep (#237) reads besides the library: the
    /// sources every open editor holds — this window's and the others',
    /// quick notes included — that the disk does not (unsaved text, the
    /// snapshots Undo can still bring back), and the files opened on their own,
    /// whose pasted pictures are copied into the library's assets too.
    pub(crate) fn sweep_inputs(&self, cx: &mut Context<Self>) -> (Vec<String>, Vec<std::path::PathBuf>) {
        let mut live: Vec<String> = self.editor.as_ref().map(|e| e.read(cx).core.asset_refs()).unwrap_or_default();
        // The other windows' documents. Not through their handles: this window may be on the stack
        // (a menu's click, 设置 › 同步's ⋯ › 检查未使用资源), and reading it aborts the app.
        for ws in Self::other_workspaces(cx) {
            if let Some(e) = &ws.read(cx).editor { live.extend(e.read(cx).core.asset_refs()); }
        }
        let outside = self.entries.iter().filter_map(|e| e.meta.path.as_ref().map(std::path::PathBuf::from)).collect();
        (live, outside)
    }

    pub(crate) fn sweep_failed(&mut self, e: &anyhow::Error, cx: &mut Context<Self>) {
        log::warn!("unused assets: {e:#}");
        self.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::settings::tr("读取文档库失败", "Reading the library failed"))
            .description(crate::localized_format!("文件都保持原样：{}", "Every file stays as it was: {}", e)), cx);
    }

    /// A folder's ⋯ › 检查未使用资源 (#237): take away the listed files that are
    /// still unused. The sweep runs again first, off the UI thread: a page
    /// restored or a picture brought back by Undo since the list was made
    /// keeps its file.
    pub(crate) fn remove_unused_assets(&mut self, root: std::path::PathBuf, names: Vec<(String, u64)>, cx: &mut Context<Self>) {
        let (live, outside) = self.sweep_inputs(cx);
        cx.spawn(async move |this, cx| {
            let gone = cx.background_executor().spawn(async move {
                let still = crate::store::Store::unused_assets_at(root.clone(), live, outside)?;
                let names: Vec<String> = names.into_iter().map(|(n, _)| n).filter(|n| still.iter().any(|(s, _)| s == n)).collect();
                anyhow::Ok(crate::store::Store::remove_unused_assets(&root, &names))
            }).await;
            let _ = this.update(cx, |w, cx| match gone {
                Ok(0) => w.show_toast_kind(ToastKind::Info, crate::settings::text("资源都在使用中"), cx),
                Ok(n) => {
                    crate::qingyu::QingYu::saved(cx);
                    w.show_toast_kind(ToastKind::Success, &crate::localized_format!("已移出 {} 个未使用资源", "Moved {} unused assets out of the asset folder", n), cx);
                }
                Err(e) => w.sweep_failed(&e, cx),
            });
        }).detach();
    }

    fn show_store_warnings(&mut self, cx: &mut Context<Self>) {
        self.show_store_warnings_from(&self.store.take_warnings(), cx);
    }

    pub(crate) fn show_store_warnings_from(&mut self, warnings: &[String], cx: &mut Context<Self>) {
        if !warnings.is_empty() {
            let msg = warnings.iter().map(|s| crate::settings::diagnostic(s)).collect::<Vec<_>>().join(crate::settings::tr("；", "; "));
            self.show_toast_kind(crate::ui::ToastKind::Error, &msg, cx);
            self.status = crate::app::SaveStatus::Failed(msg);
        }
    }

    /// The action button, and ↩ while the dialog is up.
    pub(crate) fn confirm_ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.confirm.take() else { return };
        match c {
            Confirm::Delete { ids, batch } => {
                if batch {
                    self.batch = None;
                }
                self.delete_docs(&ids, window, cx);
            }
            Confirm::Restore(id) => self.restore_doc(&id, cx),
            Confirm::Purge(id) => self.purge_doc(&id, cx),
            Confirm::EmptyTrash => self.empty_trash(cx),
            Confirm::EmptyTrashOf(key, _, _) => self.empty_trash_of(&key, cx),
            Confirm::ClearHistory(lib, _, _) => crate::cloud::Cloud::clear_history(&lib, cx),
            Confirm::PurgeLibrary(lib, _) => crate::cloud::Cloud::purge_library(&lib, cx),
            Confirm::HistoryOff => self.set_keeps_history(false, window, cx),
            Confirm::ClearLocalHistory(..) => self.clear_history(cx),
            Confirm::RemoveUnused(root, files) => self.remove_unused_assets(root, files, cx),
            Confirm::Refs { show, no_ask } => {
                if no_ask {
                    let mut s = self.store.settings();
                    s.refs_hide_no_ask = true;
                    let _ = self.store.save_settings(&s);
                }
                self.set_refs_hidden(!show, cx);
            }
            Confirm::SaveFailed => self.resolve_save_failed(true, window, cx),
            Confirm::Migrate(_) => self.migrate_library(window, cx),
            Confirm::RemoveFolder(key, _) => {
                // a phone's folder removed from the cloud elsewhere: its link goes too, so nothing waits on it
                if crate::cloud::sync_first() && crate::cloud::Cloud::folder(&key, cx).is_some() { crate::cloud::Cloud::set_folder(&key, false, cx) }
                self.remove_folder(&key, window, cx)
            }
            Confirm::ClearBrowser(_) => crate::cloud::Cloud::sign_in(cx),
            Confirm::DeleteAccount(_) => crate::cloud::Cloud::delete_account(cx),
            Confirm::Import { what, target } => self.import_dropped(what, target, window, cx),
            Confirm::Convert { id, markdown, .. } => self.convert_doc(&id, markdown, window, cx),
            Confirm::AddFolder(ask) => self.add_asked_folder(ask, window, cx),
            Confirm::NewFolder(f) => { let name = f.read(cx).text.clone(); self.make_top_folder(&name, window, cx) }
        }
        cx.notify();
    }

    /// 取消 and Esc: close the dialog, and drop what was waiting on a save.
    pub(crate) fn dismiss_confirm(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        self.after_save = None;
        cx.notify();
    }

    /// A dialog takes focus as it opens, so ↩ can't reach the document
    /// beneath, and gives it back where it was once it closes (unless what
    /// the dialog did moved it on).
    pub(crate) fn sync_confirm_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (self.confirm.is_some(), self.confirm_return.is_some()) {
            (true, false) => {
                self.confirm_return = Some(window.focused(cx).map(|f| f.downgrade()));
                // 新建文件夹's name is typed right away (its ↩ makes the folder)
                if let Some(Confirm::NewFolder(f)) = &self.confirm { let f = f.focus_handle(cx); window.focus(&f, cx); return }
                window.focus(&self.confirm_focus, cx);
                // then the button ↩ answers (`autofocus`: 取消 on a delete, else the action)
                crate::design::focus::enter_later(&self.confirm_focus, window);
            }
            (false, true) => {
                let back = self.confirm_return.take().flatten().and_then(|f| f.upgrade());
                if !self.confirm_focus.contains_focused(window, cx) { return }
                match back.or_else(|| self.editor.as_ref().map(|e| e.read(cx).focus.clone())) {
                    Some(f) => window.focus(&f, cx),
                    None => window.focus(&self.focus, cx),
                }
            }
            _ => {}
        }
    }

    /// The confirmation dialog: a `Dialog` with its title, one line of body,
    /// 取消 and the action button on the right.
    /// A phone's confirmation of a destructive step (HIG action sheet): the
    /// question small and centred over the red action, 取消 apart below it,
    /// both clear of the home indicator; the scrim cancels.
    fn action_sheet(&self, title: String, body: String, action: &str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let bottom = f32::from(window.insets().safe_area.bottom).max(8.);
        let card = || div().w_full().flex().flex_col().rounded(px(crate::design::R + 2.)).bg(crate::design::color::popover()).overflow_hidden();
        let row = |id: &'static str| div().id(id).h(px(56.)).w_full().flex().items_center().justify_center().text_size(px(19.)).cursor_pointer();
        let sheet = div().absolute().left(px(8.)).right(px(8.)).bottom(px(bottom)).flex().flex_col().gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(card()
                .child(div().px(px(16.)).py(px(14.)).flex().flex_col().items_center().gap(px(4.)).text_center()
                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(crate::design::color::muted_foreground()).child(ui_text(title)))
                    .child(div().text_size(px(13.)).line_height(px(18.)).text_color(crate::design::color::muted_foreground()).child(ui_text(body))))
                .child(div().h(px(0.5)).bg(crate::design::color::border()))
                .child(row("confirm-ok").text_color(crate::design::color::destructive()).child(ui_text(action.to_string()))
                    .on_click(cx.listener(|w, _, window, cx| w.confirm_ok(window, cx)))))
            .child(card().child(row("confirm-cancel").font_weight(FontWeight::SEMIBOLD).text_color(crate::design::color::foreground()).child(crate::settings::text("取消"))
                .on_click(cx.listener(|w, _, _, cx| w.dismiss_confirm(cx)))));
        deferred(
            crate::design::scrim().id("confirm-mask")
                .on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| { cx.stop_propagation(); w.dismiss_confirm(cx); }))
                .child(sheet),
        ).with_priority(3).into_any_element()
    }

    pub(crate) fn render_confirm(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.confirm.as_ref()?;
        let title_of = |id: &str| {
            self.entries
                .iter()
                .find(|e| e.id == id)
                .map(|e| display_title(&e.title))
                .or_else(|| self.trash.iter().find(|t| t.id == id).map(|t| display_title(&t.title)))
                .unwrap_or_default()
        };
        let (title, body, action, danger) = match c {
            Confirm::Delete { ids, batch } => (
                if *batch || ids.len() > 1 { crate::localized_count!(ids.len(), "是否删除所选的 {} 项？", "Delete the {} selected item?", "Delete the {} selected items?", ids.len()) } else { crate::localized_format!("是否删除：{}？", "Delete {}?", title_of(&ids[0])) },
                {
                    // A folder goes with what is in it: say how much (备忘录's 「其中的 N 条笔记也会删除」).
                    let m = crate::tree::Tree::new(&self.entries).docs_inside(ids);
                    let body = if m > 0 { crate::localized_count!(m, "包括其中的 {} 篇文档。删除的内容将进入回收站，30 天后自动彻底删除", "This includes the {} document inside. Deleted items will be moved to Trash and permanently deleted after 30 days.", "This includes the {} documents inside. Deleted items will be moved to Trash and permanently deleted after 30 days.", m) }
                    else { crate::settings::text("删除的内容将进入回收站，30 天后自动彻底删除").to_string() };
                    // A folder that is (or holds) a top-level folder of its own (workspaces.md 2.6): it leaves the sidebar too.
                    let dirs: Vec<std::path::PathBuf> = ids.iter().filter(|id| self.entries.iter().any(|e| e.id == **id && e.meta.folder.is_some())).filter_map(|id| self.store.folder_dir(Some(id))).collect();
                    match self.store.tops_within(&dirs).as_slice() {
                        [] => body,
                        [(_, name)] => format!("{} {}", crate::localized_format!("「{}」也是侧栏里的一个顶层文件夹，会一起从侧栏移除。", "“{}” is also a top-level folder in the sidebar and leaves it too.", name), body),
                        more => format!("{} {}", crate::localized_count!(more.len(), "其中有 {} 个也是侧栏里的顶层文件夹，会一起从侧栏移除。", "{} of them is also a top-level folder in the sidebar and leaves it too.", "{} of them are also top-level folders in the sidebar and leave it too.", more.len()), body),
                    }
                },
                crate::settings::text("删除"),
                true,
            ),
            Confirm::Restore(_) => (crate::settings::text("确认恢复？").to_string(), crate::settings::text("确认后将恢复至原位置").to_string(), crate::settings::text("恢复"), false),
            Confirm::EmptyTrash => (
                crate::settings::text("确认清空回收站？").to_string(),
                crate::localized_count!(self.trash.len(), "回收站中的 {} 项将被彻底删除，无法恢复", "The {} item in the Trash will be deleted permanently. This cannot be undone.", "The {} items in the Trash will be deleted permanently. This cannot be undone.", self.trash.len()),
                crate::settings::text("清空"),
                true,
            ),
            Confirm::EmptyTrashOf(_, name, n) => (
                crate::localized_format!("清空「{}」的回收站？", "Empty the Trash of “{}”?", name),
                format!("{} {}", crate::localized_count!(*n, "回收站中的 {} 项将被彻底删除，无法恢复。", "The {} item in its Trash will be deleted permanently. This cannot be undone.", "The {} items in its Trash will be deleted permanently. This cannot be undone.", *n),
                    crate::settings::tr("之后会检查哪些图片和附件不再被使用，由你决定是否移除。", "Afterwards, the pictures and attachments nothing uses any more are listed for you to remove.")),
                crate::settings::tr("清空", "Empty"),
                true,
            ),
            Confirm::ClearHistory(_, name, bytes) => (
                crate::localized_format!("清除「{}」的历史版本？", "Clear the version history of “{}”?", name),
                crate::localized_format!("云端会只保留这个文件夹现在的文件，旧版本和删掉的文件（{}）会立即删除，无法找回；各设备上的文件不受影响。", "The cloud keeps only the folder’s files as they are now; older versions and deleted files ({}) are removed at once and can’t be restored. Files on your devices are not affected.", crate::cloud::ui::size(*bytes)),
                crate::settings::tr("清除历史版本", "Clear History"),
                true,
            ),
            Confirm::PurgeLibrary(_, name) => (
                crate::localized_format!("永久删除「{}」？", "Delete “{}” permanently?", name),
                crate::settings::tr("云端的这个文件夹和它的历史版本会立即删除，无法找回；各设备上已有的文件不受影响。", "This folder and its version history are deleted from the cloud at once and can’t be restored. Files already on your devices are not affected.").to_string(),
                crate::settings::tr("永久删除", "Delete Permanently"),
                true,
            ),
            Confirm::HistoryOff => (
                crate::settings::tr("不再保存本机历史版本？", "Stop keeping versions on this computer?").to_string(),
                crate::settings::tr("以后改文档时，这台电脑不再记录旧版本。已经保存的版本会留着，可以在这里手动清除。云同步的历史版本照常保存，不受影响。",
                    "From now on, this computer won't keep earlier versions of your documents. The versions already kept stay, and you can clear them here. Cloud sync keeps its own history as before.").to_string(),
                crate::settings::tr("不再保存", "Stop keeping"),
                false,
            ),
            Confirm::ClearLocalHistory(n, bytes) => (
                crate::settings::tr("清除本机历史版本？", "Clear the versions on this computer?").to_string(),
                format!("{} {}", crate::localized_count!(*n, "{} 个版本（{}）将被删除，无法恢复。", "The {} version ({}) will be deleted. This cannot be undone.", "The {} versions ({}) will be deleted. This cannot be undone.", *n, crate::docinfo::format_size(*bytes)),
                    crate::settings::tr("文档本身和云同步的历史版本不变。", "Your documents and the cloud's history stay.")),
                crate::settings::tr("清除", "Clear"),
                true,
            ),
            Confirm::Purge(_) => (crate::settings::text("确认彻底删除？").to_string(), crate::settings::text("彻底删除后，该页面及其子页面将无法恢复").to_string(), crate::settings::text("删除"), true),
            Confirm::RemoveUnused(_, files) => (
                crate::settings::text("清理未使用资源").to_string(),
                crate::localized_format!("{} 个文件（{}）将移到文档库的 .quiet/removed-assets 文件夹，{} 天后自动删除；在此之前可以从那里拖回 .assets。", "{} files ({}) will be moved to .quiet/removed-assets in the library and deleted after {} days; until then they can be dragged back to .assets.",
                    files.len(), crate::docinfo::format_size(files.iter().map(|(_, n)| n).sum()), crate::store::TRASH_DAYS),
                crate::settings::text("移出"),
                true,
            ),
            Confirm::Refs { show: false, .. } => (
                crate::settings::text("是否隐藏引用列表？").to_string(),
                crate::settings::text("选择隐藏后，协作者将无法查看本文的引用列表。如需重新显示，可点击文档右上角的更多按钮“...”，打开“显示引用列表”开关。").to_string(),
                crate::settings::text("隐藏"),
                false,
            ),
            Confirm::Refs { show: true, .. } => (crate::settings::text("是否显示引用列表？").to_string(), crate::settings::text("选择显示后，协作者可再次查看本文的引用列表。").to_string(), crate::settings::text("显示"), false),
            Confirm::Migrate(reason) => {
                use crate::store::{ConsentReason, DeviceHint, SyncService};
                let why = match reason {
                    ConsentReason::Synced(SyncService::Provider(p)) => crate::localized_format!("文档库在 {p} 同步的文件夹里。", "The library is in a folder synced by {p}. "),
                    ConsentReason::Synced(_) => crate::settings::tr("文档库在 iCloud 云盘里。", "The library is in iCloud Drive. ").to_string(),
                    ConsentReason::OtherDevice(DeviceHint::MissingFile(p)) => crate::localized_format!("这个文档库可能也在别的电脑上使用（单独打开过的文件 {p} 不在这台电脑上）。", "This library may also be used on another computer (a file opened on its own, {p}, isn't on this one). "),
                    ConsentReason::OtherDevice(DeviceHint::SyncCopy(n)) => crate::localized_format!("这个文档库可能也在别的电脑上使用（同步留下了 {n}）。", "This library may also be used on another computer (sync left {n} behind). "),
                    ConsentReason::Restored => crate::settings::tr("你之前把文档库恢复成了原来的存放方式。", "You went back to the old layout before. ").to_string(),
                };
                (
                    crate::settings::tr("把文档库改为真实文件夹？", "Move the library to real folders?").to_string(),
                    why + if cfg!(target_os = "macos") { crate::settings::tr(
                        "改完后，在访达里看到的文件夹和文件就是侧栏里的样子，文件以标题命名。别的电脑上的旧版轻羽打不开改过的文档库，请先把它们更新到最新版本。原来的文件会在文档库的 .quiet 文件夹里保留 30 天。",
                        "Afterwards, Finder shows the same folders and files as the sidebar, each file named by its title. Older versions of QingYu on other computers can't open the moved library, so update them first. The old files are kept in the library's .quiet folder for 30 days.") }
                    else if cfg!(target_os = "windows") { crate::settings::tr(
                        "改完后，在文件资源管理器里看到的文件夹和文件就是侧栏里的样子，文件以标题命名。别的电脑上的旧版轻羽打不开改过的文档库，请先把它们更新到最新版本。原来的文件会在文档库的 .quiet 文件夹里保留 30 天。",
                        "Afterwards, File Explorer shows the same folders and files as the sidebar, each file named by its title. Older versions of QingYu on other computers can't open the moved library, so update them first. The old files are kept in the library's .quiet folder for 30 days.") }
                    else { crate::settings::tr(
                        "改完后，在文件管理器里看到的文件夹和文件就是侧栏里的样子，文件以标题命名。别的电脑上的旧版轻羽打不开改过的文档库，请先把它们更新到最新版本。原来的文件会在文档库的 .quiet 文件夹里保留 30 天。",
                        "Afterwards, your file manager shows the same folders and files as the sidebar, each file named by its title. Older versions of QingYu on other computers can't open the moved library, so update them first. The old files are kept in the library's .quiet folder for 30 days.") },
                    crate::settings::tr("改用文件夹", "Move"),
                    false,
                )
            }
            Confirm::RemoveFolder(_, name) if crate::cloud::sync_first() => (
                crate::localized_format!("移除「{}」？", "Remove “{}”?", name),
                crate::settings::tr("它会从列表里去掉，文件不会删除，仍可以在「文件」App 的「我的 iPhone › 轻羽」里找到。", "It leaves the list; nothing is deleted, and its files stay in the Files app under On My iPhone › QingYu.").to_string(),
                crate::settings::tr("移除", "Remove"),
                false,
            ),
            Confirm::RemoveFolder(_, name) => (
                crate::localized_format!("从侧栏移除「{}」？", "Remove “{}” from the sidebar?", name),
                crate::settings::tr("只是从侧栏去掉，文件夹里的文件不会删除。以后重新打开这个文件夹，置顶、历史版本和回收站都还在。", "It only leaves the sidebar; nothing in the folder is deleted. Open the folder again later and its pins, history and Trash are still there.").to_string(),
                crate::settings::tr("移除", "Remove"),
                false,
            ),
            Confirm::ClearBrowser(files) => {
                let names = files.iter().take(3).cloned().collect::<Vec<_>>().join(crate::settings::tr("、", ", "));
                let which = if files.len() > 3 { crate::localized_format!("{} 等 {} 个文件", "{} and others, {} files in all", names, files.len()) } else { names };
                (
                    crate::settings::tr("登录已失效", "You’ve been signed out").to_string(),
                    crate::localized_format!("这个浏览器里有改动还没上传到云端：{}。重新登录会接着上传；也可以先下载这些文件，再清除这个浏览器里的副本。", "Some changes in this browser haven’t reached the cloud: {}. Sign in again to upload them, or download these files and then clear this browser’s copies.", which),
                    crate::settings::tr("重新登录", "Sign in again"),
                    false,
                )
            }
            Confirm::DeleteAccount(email) if crate::cloud::sync_first() => (
                crate::settings::tr("注销账号？", "Delete your account?").to_string(),
                crate::localized_format!("{} 的账号和云端的所有文件夹、历史版本会立即删除，无法找回；用 Apple 登录的，也会解除对 Quiet 的授权。这台设备上的文件仍在「文件」App 里。", "The account {} and every folder and version in the cloud are deleted right away and can’t be restored; if you signed in with Apple, Quiet’s access is revoked too. Files on this device stay in the Files app.", email),
                crate::settings::tr("注销账号", "Delete Account"),
                true,
            ),
            Confirm::DeleteAccount(email) => (
                crate::settings::tr("注销账号？", "Delete your account?").to_string(),
                crate::localized_format!("{} 的账号和云端的所有文件夹、历史版本会立即删除，无法找回。这台电脑上的文件夹和文件都会保留。", "The account {} and every folder and version in the cloud are deleted right away and can’t be restored. Folders and files on this computer stay.", email),
                crate::settings::tr("注销账号", "Delete Account"),
                true,
            ),
            Confirm::Convert { markdown, losses, .. } => (
                if *markdown { crate::settings::tr("转换为 Markdown？", "Convert to Markdown?") } else { crate::settings::tr("转换为轻羽文档？", "Convert to a QingYu document?") }.to_string(),
                crate::localized_format!("转换后会丢失：{}。原文件会移到回收站，可以从那里恢复。", "Converting drops {}. The original file goes to the Trash, where you can restore it.",
                    losses.iter().map(|l| crate::docmenu::loss_label(*l)).collect::<Vec<_>>().join(crate::settings::tr("、", ", "))),
                crate::settings::tr("转换", "Convert"),
                false,
            ),
            Confirm::Import { what, target } => {
                let place = self.drop_place(target);
                let what_s = match what {
                    crate::app::DropImport::Files(p) if p.len() == 1 => crate::localized_format!("「{}」", "“{}”", p[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                    crate::app::DropImport::Files(p) => crate::localized_format!("这 {} 项", "these {} items", p.len()),
                };
                (
                    crate::localized_format!("是否将{}导入到「{}」？", "Import {} into “{}”?", what_s, place),
                    crate::settings::tr("会复制一份到文档库里，原文件不会改动。", "A copy goes into the library; the original file is left as it is.").to_string(),
                    crate::settings::tr("导入", "Import"),
                    false,
                )
            }
            Confirm::AddFolder(ask) => {
                let name = ask[0].0.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let why = crate::localized_format!("这个文件夹里有 {} 多个文件。", "This folder holds more than {} files. ", crate::loading::grouped(fdl_core::shown::SURVEY_LIMIT));
                let switch = crate::local_folders::single_workspace();
                (
                    if switch { crate::localized_format!("切换到「{}」？", "Switch to “{}”?", name) } else { crate::localized_format!("添加「{}」？", "Add “{}”?", name) },
                    why + if switch { crate::settings::tr("轻羽会原地使用这个文件夹，并在其中创建隐藏的 .quiet 文件夹。", "QingYu opens this folder in place and creates a hidden .quiet directory inside it.") } else { crate::settings::tr("轻羽只显示其中的 Markdown 文件和轻羽文档，不进入依赖、构建产物和 .gitignore 忽略的文件夹；添加后，文件夹里会多一个隐藏的 .quiet 文件夹。",
                        "QingYu shows only its Markdown files and QingYu documents, and skips dependencies, build output and what .gitignore leaves out. Adding it puts a hidden .quiet folder inside.") },
                    if switch { crate::settings::tr("切换", "Switch") } else { crate::settings::tr("添加", "Add") },
                    false,
                )
            }
            Confirm::NewFolder(_) => (
                crate::settings::tr("新建文件夹", "New Folder").to_string(),
                if cfg!(mobile) { crate::settings::tr("文件夹保存在这台设备上。", "The folder is stored on this device.") }
                else if matches!(crate::cloud::Cloud::status(cx).account, fdl_core::remote::cloud::status::AccountState::SignedIn { .. }) { crate::settings::tr("文件夹在云端，登录这个账号的设备都会同步它。", "The folder is in the cloud; every device signed in to this account syncs it.") }
                else { crate::settings::tr("文件夹只保存在这个浏览器里。", "The folder is kept in this browser only.") }.to_string(),
                crate::settings::text("新建"),
                false,
            ),
            Confirm::SaveFailed => (
                crate::settings::text("文档保存失败").to_string(),
                crate::localized_format!("{}。可以重试或另存副本；重新载入将放弃未保存的修改并载入磁盘内容。", "{}. Retry or save a copy. Reload discards unsaved changes and loads the document from disk.", self.save_error()),
                crate::settings::text("重试"),
                false,
            ),
        };
        let no_ask = match c {
            Confirm::Refs { show: false, no_ask } => Some(*no_ask),
            _ => None,
        };
        // A phone confirms a destructive step it started as iOS does: an action sheet up from the bottom.
        if danger && no_ask.is_none() && theme::compact(f32::from(window.viewport_size().width)) {
            return Some(self.action_sheet(title, body, action, window, cx));
        }
        // The focus goes to the button ↩ answers (`autofocus`): 取消 on one that deletes or empties (Radix's
        // AlertDialog focuses Cancel), so a stray ↩ never throws anything away; the action on the others.
        let ok = if danger { Button::destructive("confirm-ok") } else { Button::primary("confirm-ok") }.label(action).relative().children(crate::devtools::anchor_probe("confirm-ok"))
            .when(!danger, |b| b.autofocus());
        // The dialog holds focus while it is up (`sync_confirm_focus`): ↩ and Esc are its own keys, Tab stays inside;
        // ↩ on a button Tab moved to clicks that one.

        let dialog = Dialog::alert("confirm-dialog")
            .key_context("Confirm")
            .map(|d| crate::design::focus::trap(d, &self.confirm_focus))
            .on_action(cx.listener(move |w, _: &ConfirmOk, window, cx| if crate::design::focus::on_button(window) { cx.propagate() } else if danger { w.dismiss_confirm(cx) } else { w.confirm_ok(window, cx) }))
            .on_action(cx.listener(|w, _: &ConfirmCancel, _, cx| w.dismiss_confirm(cx)))
            .w(px({
                let w: f32 = if matches!(c, Confirm::SaveFailed | Confirm::Migrate(_) | Confirm::ClearBrowser(_)) { 520. } else { 400. };
                // A phone keeps 16pt clear on each side.
                let vw = f32::from(window.viewport_size().width);
                if theme::compact(vw) { w.min(vw - 32.) } else { w }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(title)
            .description(body)
            .when_some(match c { Confirm::NewFolder(f) => Some(f.clone()), _ => None }, |d, f| d.child(crate::design::Field::new("new-folder-name").child(div().flex_1().min_w_0().child(f))))
            .footer(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().children(no_ask.map(|on| {
                        crate::design::focus::focusable(div()
                            .id("confirm-no-ask")
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .cursor_control()
                            .on_click(cx.listener(|w, _, _, cx| {
                                if let Some(Confirm::Refs { no_ask, .. }) = &mut w.confirm {
                                    *no_ask = !*no_ask;
                                }
                                cx.notify();
                            }))
                            .child(Checkbox::new(on))
                            .child(ui_text(crate::settings::text("不再提示"))), 6.)
                    })))
                    .child(Button::outline("confirm-cancel").label(if matches!(c, Confirm::Migrate(_)) { crate::settings::tr("稍后", "Later") } else { crate::settings::text("取消") }).when(danger, |b| b.autofocus()).on_click(cx.listener(|w, _, _, cx| {
                        // 稍后 asks again in a week, not at every launch.
                        if matches!(w.confirm, Some(Confirm::Migrate(_))) { crate::settings::migrate_later(); }
                        w.dismiss_confirm(cx);
                    })))
                    .when(matches!(c, Confirm::ClearBrowser(_)), |d| {
                        d.child(Button::outline("confirm-download").label(crate::settings::tr("下载这些文件", "Download these files")).on_click(cx.listener(|_, _, _, cx| crate::cloud::Cloud::export_unsynced(cx))))
                        .child(Button::destructive("confirm-clear").label(crate::settings::tr("清除", "Clear")).on_click(cx.listener(|w, _, _, cx| {
                            w.confirm = None;
                            crate::cloud::Cloud::forget_browser(cx);
                            cx.notify();
                        })))
                    })
                    .when(matches!(c, Confirm::SaveFailed), |d| {
                        d.child(Button::outline("confirm-save-copy").label(crate::settings::tr("另存副本", "Save a copy")).on_click(cx.listener(|w, _, window, cx| {
                            w.save_failed_copy(window, cx);
                        })))
                        .child(Button::destructive("confirm-discard").label(crate::settings::tr("重新载入", "Reload")).on_click(cx.listener(|w, _, window, cx| {
                            w.confirm = None;
                            w.resolve_save_failed(false, window, cx);
                        })))
                    })
                    .child(ok.on_click(cx.listener(|w, _, window, cx| w.confirm_ok(window, cx)))),
            );
        Some(
            deferred(
                crate::design::scrim()
                    .id("confirm-mask")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(dialog),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{RowIcon, TrashEntry, row_icon};
    use crate::store::{DocKind, Meta};

    fn entry(meta: Meta, icon: Option<&str>) -> TrashEntry {
        TrashEntry { id: "x".into(), title: "t".into(), icon: icon.map(Into::into), deleted: 0, parent: None, meta }
    }

    #[test]
    fn rows_show_what_they_were() {
        let folder = Meta { folder: Some("夹".into()), ..Default::default() };
        assert_eq!(row_icon(&entry(folder, None)), RowIcon::Glyph("folder"));
        assert_eq!(row_icon(&entry(Meta::default(), None)), RowIcon::Glyph("doc"));
        assert_eq!(row_icon(&entry(Meta::default(), Some("🌱"))), RowIcon::Emoji("🌱"));
        assert_eq!(row_icon(&entry(Meta { markdown: true, ..Default::default() }, None)), RowIcon::Glyph("doc-md"));
        assert_eq!(row_icon(&entry(Meta { kind: DocKind::Board, ..Default::default() }, None)), RowIcon::Glyph("board"));
        assert_eq!(row_icon(&entry(Meta { kind: DocKind::Table, ..Default::default() }, None)), RowIcon::Glyph("doc-table"));
    }
}
