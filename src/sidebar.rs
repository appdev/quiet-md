//! Left pane: document list with search. Rows, sections and footer, sunken:
//! no panel, border or shadow, straight on the window surface (only the note
//! floats). 30pt rows 1pt apart (`ROW_GAP`), selection pill radius 9.

use crate::app::{Confirm, RowMenu, View, Workspace};
use crate::settings::display_title;
use crate::store::Entry;
use crate::theme::{self, Theme};
use crate::design::{Button, ButtonSize, MenuItem, MenuLabel, MenuSeparator, Popover};
use crate::design::Pointer;
use crate::ui::{TipExt, TitleBarExt, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};

/// Row "…" menu geometry (`design::menu`): rows, separators, padding.
const ROW_MENU_W: f32 = crate::design::menu_w::SM;
const ROW_ITEM: f32 = crate::design::menu::ROW_H;
const ROW_DIVIDER: f32 = crate::design::menu::SEP_H;
const ROW_ITEMS: usize = 11;
const ROW_DIVIDERS: usize = 2;
const DOWNLOAD_INDEX: usize = 7;
const DIVIDERS_BEFORE_DOWNLOAD: usize = 1;

const fn row_menu_height(items: usize, dividers: usize) -> f32 {
    crate::design::menu::PAD * 2. + items as f32 * ROW_ITEM + dividers as f32 * ROW_DIVIDER
}

const fn row_sub_top(menu_top: f32) -> f32 {
    menu_top + DOWNLOAD_INDEX as f32 * ROW_ITEM + DIVIDERS_BEFORE_DOWNLOAD as f32 * ROW_DIVIDER
}

const _: () = assert!(row_menu_height(ROW_ITEMS, ROW_DIVIDERS) == 377.);
const _: () = assert!(row_sub_top(0.) == 232.5);

/// Sidebar geometry (measured from the window edge), shared by the
/// document sidebar and 设置's: selection pills start 14pt in, every row is
/// 30pt with radius 9, `ROW_GAP` (1) apart, glyphs (18pt) centre at 37pt and
/// labels start at 54pt; groups are 16pt apart, a section header is 34pt
/// (6 above its 28pt label).
pub(crate) const SB_X: f32 = 14.;

/// The sidebar button's glyph: a phone's drawer opens and closes on the
/// three bars, the desktop's panel on its show / hide pair.
pub(crate) fn toggle_glyph(_open: bool) -> &'static str {
    if crate::design::touch() { "menu" } else { "sidebar" }
}

/// Where the sidebar button starts on a touch screen: its glyph centred on
/// the nav's icon column (`SB_X` + a row's 6 + half its 20pt icon box).
pub(crate) const TOUCH_BUTTON_X: f32 = SB_X + 6. + 10. - crate::design::T.tool_h / 2.;
/// 44pt on touch (the HIG's smallest target).
pub(crate) const ROW_H: f32 = if crate::design::touch() { 44. } else { 30. };

/// How far each level of the tree steps in (rows, and dragging a row across levels): 14 (the
/// maintainer's pick, 2026-11-25, after trying 12, 14 and 18).
pub(crate) const INDENT: f32 = 14.;

const DOC_ROW_H: f32 = ROW_H;
pub(crate) const ROW_R: f32 = 9.;
pub(crate) const ROW_GAP: f32 = crate::design::G.sidebar_gap;
pub(crate) const ROW_ICON: f32 = if crate::design::touch() { 22. } else { 18. };
pub(crate) const GROUP_GAP: f32 = 16.;
/// Room above each top-level folder's heading after the first: the groups stand apart.
pub(crate) const TOP_GAP: f32 = 12.;
/// How far the list tucks up under the window's header, its first heading that much nearer the
/// traffic lights (a centre 35pt below theirs, as in macOS 26's Notes).
pub(crate) const LIST_LIFT: f32 = 4.;
pub(crate) const SECTION_H: f32 = 34.;
pub(crate) const SECTION_TOP: f32 = 6.;
/// 我的文档's heading is a row like the others: a `ROW_H` wash, `ROW_GAP` above the first row.
pub(crate) const LIBRARY_H: f32 = SECTION_TOP + ROW_H + ROW_GAP;

/// 批量操作 caps at 50 pages.
pub(crate) const BATCH_LIMIT: usize = 50;

/// The footer row: like a row of the list (same pill, glyph and label columns) under
/// the footer line, so the bottom corner mirrors the top.
pub(crate) fn footer_row(id: &'static str, glyph: &'static str, label: &'static str) -> crate::design::focus::Focusable {
    crate::design::focus::focusable(div()
        .id(id)
        .h(px(ROW_H))
        .pl(px(6.))
        .pr(px(4.))
        .flex()
        .items_center()
        .rounded(px(ROW_R))
        .cursor_default()
        .text_size(px(theme::ui_font()))
        .line_height(px(20.))
        .text_color(Theme::sidebar_text())
        .hover(|s| s.bg(Theme::sidebar_hover()))
        .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().mr(px(9.)).child(icon(glyph, ROW_ICON, Theme::icon())))
        .child(label), ROW_R)
        .relative().children(crate::devtools::row_probe(label))
}

impl Workspace {
    /// The web client's footer row (cloud-sync.md §12), shadcn's NavUser (sidebar-07): the avatar,
    /// the name over the email and ChevronsUpDown, opening a menu with 设置, 账号 and 退出登录;
    /// signed out, one 登录 row, which goes to Google.
    fn account_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        use fdl_core::remote::cloud::status::AccountState;
        let who = match &crate::cloud::Cloud::status(cx).account {
            AccountState::SignedIn { email, name, picture } => Some((name.clone(), email.clone(), picture.clone())),
            _ => None,
        };
        let open = self.account_menu.is_some();
        let row = div().id("ft-account").pl(px(6.)).pr(px(4.)).flex().items_center().rounded(px(ROW_R)).cursor_default()
            .text_size(px(theme::ui_font())).text_color(Theme::sidebar_text()).hover(|s| s.bg(Theme::sidebar_hover()))
            .when(open, |d| d.bg(Theme::sidebar_hover()));
        match who {
            Some((name, email, picture)) => {
                let (record, lookup) = (self.more_bounds.clone(), self.more_bounds.clone());
                row.h(px(ACCOUNT_H)).relative()
                    .child(account_who(&name, &email, picture, ACCOUNT_AVATAR))
                    .child(icon("chevrons-up-down", 16., Theme::icon()).flex_none().ml(px(8.)))
                    .child(canvas(move |b, _, _| { record.borrow_mut().insert(ACCOUNT_SLOT.into(), b); }, |_, _, _, _| {}).absolute().inset_0())
                    // The menu's outside-press has closed it on this press already: a press on the row
                    // closes it rather than reopening it. Where it opens comes from the row (`account_menu`).
                    .on_mouse_down(MouseButton::Left, cx.listener(move |w, _: &MouseDownEvent, _, cx| { cx.stop_propagation(); w.account_menu = if open { None } else { lookup.borrow().get(ACCOUNT_SLOT).copied() }; cx.notify(); }))
            }
            // One action, as ChatGPT's or Linear's signed-out sidebars: the whole row is 登录, the
            // person in the avatar's place, so nothing moves when it turns into the account.
            None => row.h(px(ACCOUNT_H)).gap(px(8.)).line_height(px(18.))
                .child(div().size(px(ACCOUNT_AVATAR)).flex_none().flex().items_center().justify_center().child(icon("ft-person", ROW_ICON, Theme::icon())))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(crate::settings::tr("登录", "Sign in")))
                .on_click(cx.listener(|_, _, _, cx| crate::cloud::Cloud::sign_in(cx))),
        }
    }

    #[cfg(mobile)]
    fn qy_drawer_account(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        use crate::qingyu::{QingYu, SyncPhase};
        let v = QingYu::view(cx).clone();
        let row = div().id("ft-qingyu").h(px(ACCOUNT_H)).pl(px(6.)).pr(px(8.)).flex().items_center().gap(px(8.)).rounded(px(ROW_R))
            .text_size(px(theme::ui_font())).text_color(Theme::sidebar_text()).active(|s| s.bg(Theme::sidebar_hover()))
            .on_click(cx.listener(|w, _, _, cx| { w.sidebar_open = false; w.open_settings(crate::settings::Page::Sync, cx); }));
        let trailing: Option<AnyElement> = match &v.sync {
            SyncPhase::Syncing => Some(crate::design::Spinner::new(14.).id("ft-qy-spin").into_any_element()),
            SyncPhase::Error(_) => Some(crate::design::StatusDot::new().size(px(7.)).into_any_element()),
            _ if !v.conflicts.is_empty() => Some(crate::design::StatusDot::new().size(px(7.)).into_any_element()),
            _ => None,
        };
        if let Some(p) = v.profile {
            let who = if !p.display_name.is_empty() { p.display_name } else if !p.name.is_empty() { p.name } else { p.email.clone() };
            let sub = if !v.key_unlocked { crate::settings::tr("需解锁密钥", "Key locked").to_string() } else { p.email };
            return row.child(account_who(&who, &sub, None, ACCOUNT_AVATAR)).children(trailing);
        }
        if let Some((bucket, endpoint)) = v.bucket {
            let sub = if !v.key_unlocked { crate::settings::tr("需解锁密钥", "Key locked").to_string() } else { endpoint };
            return row
                .child(div().size(px(ACCOUNT_AVATAR)).flex_none().flex().items_center().justify_center().child(icon("server", ROW_ICON, Theme::icon())))
                .child(div().flex_1().min_w_0().flex().flex_col().line_height(px(18.))
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(Theme::text()).child(bucket))
                    .child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(Theme::text_caption()).child(sub)))
                .children(trailing);
        }
        row.child(div().size(px(ACCOUNT_AVATAR)).flex_none().flex().items_center().justify_center().child(icon("cloud", ROW_ICON, Theme::icon())))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(crate::settings::tr("登录轻羽云", "Sign in to QingYu Cloud")))
    }

    /// The account row's menu, hung off the row's measured bounds (side top, align start, sideOffset 4,
    /// flipped and kept in the window as `hang` does), as wide as the row and no narrower than
    /// shadcn's min-w-56; its label repeats who is signed in.
    fn account_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use fdl_core::remote::cloud::status::AccountState;
        let b = self.account_menu?;
        let AccountState::SignedIn { email, name, picture } = crate::cloud::Cloud::status(cx).account.clone() else { return None };
        let item = |id: &'static str, label: &'static str| MenuItem::new(id).label(label);
        let menu_h = 2. * crate::design::menu::PAD + ACCOUNT_LABEL_H + 3. * ROW_ITEM + 2. * ROW_DIVIDER;
        let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, Some(menu_h));
        let menu = Popover::new("account-menu").menu().w(px(f32::from(b.size.width).max(224.)))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| { w.account_menu = None; cx.notify(); }))
            .child(div().h(px(ACCOUNT_LABEL_H)).px(px(4.)).flex().items_center().child(account_who(&name, &email, picture, 32.)))
            .child(MenuSeparator::new())
            .child(item("am-settings", crate::settings::tr("设置", "Settings")).on_click(cx.listener(|w, _, _, cx| { w.account_menu = None; w.show_view(View::Settings, cx); })))
            .child(item("am-account", crate::settings::tr("账号", "Account")).on_click(cx.listener(|w, _, _, cx| { w.account_menu = None; w.open_settings(crate::settings::Page::Sync, cx); cx.notify(); })))
            .child(MenuSeparator::new())
            .child(item("am-sign-out", crate::settings::tr("退出登录", "Sign out")).on_click(cx.listener(|w, _, _, cx| { w.account_menu = None; crate::cloud::Cloud::sign_out(cx); cx.notify(); })));
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(px(crate::design::menu::EDGE)).child(menu)).with_priority(2).into_any_element())
    }
}

/// The account row's height (NavUser's size lg, h-12, held to the sidebar's scale) and avatar.
const ACCOUNT_H: f32 = 44.;
const ACCOUNT_AVATAR: f32 = 28.;
/// The account menu's label: a 32 avatar, py-1.5 round it.
const ACCOUNT_LABEL_H: f32 = 44.;
const ACCOUNT_SLOT: &str = "account-row";

/// The avatar (the picture, else the initial), and the name over the email (one line when they're
/// the same, or no name): NavUser's `grid text-sm leading-tight`, the email in text-xs.
fn account_who(name: &str, email: &str, picture: Option<String>, avatar: f32) -> Div {
    let shown = if name.is_empty() { email } else { name };
    div().flex_1().min_w_0().flex().items_center().gap(px(8.))
        .child(crate::design::Avatar::new(shown).sized(avatar).picture(picture))
        .child(div().flex_1().min_w_0().flex().flex_col().line_height(px(18.))
            .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(Theme::text()).child(shown.to_string()))
            .when(!name.is_empty() && name != email, |d| d.child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(Theme::text_caption()).child(email.to_string()))))
}

/// The footer's divider and padding around `row`.
pub(crate) fn footer_slot(row: impl IntoElement) -> Div {
    div().pt(px(6.)).pb(px(10.)).px(px(SB_X)).child(row)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Check {
    Off,
    Partial,
    On,
}

/// The batch checkbox: `design::Checkbox`, with 部分选中 as its indeterminate state.
pub(crate) fn checkbox(state: Check, disabled: bool) -> crate::design::Checkbox {
    crate::design::Checkbox::new(state == Check::On).partial(state == Check::Partial).disabled(disabled)
}

impl Workspace {
    /// The sidebar shown or hidden by hand: new main windows open as it was left (#510). A window
    /// too narrow for it, 专注模式 and a rename revealing a row change it for the moment only.
    pub(crate) fn set_sidebar(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.standalone() && self.view == View::Doc { return }
        self.sidebar_open = open;
        // a file opened on its own lists the files beside it: shown or hidden there only, not for the main windows
        if self.alone { cx.notify(); return }
        if crate::settings::prefs().sidebar_closed == open { self.set_pref(|p| p.sidebar_closed = !open, cx) } else { cx.notify() }
    }

    /// Sidebar width for the current window.
    pub(crate) fn sidebar_w(&self, window: &Window) -> f32 {
        let vw = f32::from(window.viewport_size().width);
        // A phone's drawer: most of the width, for its 17pt rows.
        if self.drawer(window) { return (vw * 0.8).min(300.) }
        let max = theme::SIDEBAR_MAX.min(vw - theme::SIDEBAR_MIN_CONTENT).max(theme::SIDEBAR_MIN);
        self.sidebar_width.clamp(theme::SIDEBAR_MIN, max)
    }

    /// A phone (`theme::compact`): the sidebar is a drawer over the note
    /// instead of a column beside it.
    pub(crate) fn drawer(&self, window: &Window) -> bool { theme::compact(f32::from(window.viewport_size().width)) }

    /// What the sidebar takes from the pane's width: nothing when closed or a drawer.
    pub(crate) fn sidebar_room(&self, window: &Window) -> f32 {
        if self.sidebar_open && !self.drawer(window) { self.sidebar_w(window) } else { 0. }
    }

    /// The drawer: the sidebar over the note, a scrim behind it that closes it when tapped.
    pub(crate) fn render_drawer(&self, sidebar: AnyElement, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        div().absolute().inset_0()
            .child(div().id("drawer-scrim").absolute().inset_0().bg(crate::design::color::overlay()).occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| { cx.stop_propagation(); w.sidebar_open = false; cx.notify(); })))
            .child(div().id("drawer").absolute().top_0().left_0().h_full().w(px(self.sidebar_w(window))).flex()
                .bg(Theme::window()).shadow(crate::design::shadow::dialog()).occlude()
                // The window's own press tracking sits behind the scrim: a row's tap opens it here.
                .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, window, cx| w.track_sidebar_press(ev, window, cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(|w, _, window, cx| {
                    // A document tapped closes the drawer even when it is the one open.
                    let doc = w.pressed_row().is_some_and(|id| w.entries.iter().any(|e| e.id == id && e.meta.folder.is_none()));
                    w.finish_sidebar_click(window, cx);
                    if doc { w.sidebar_open = false; cx.notify(); }
                }))
                .child(sidebar))
            .into_any_element()
    }

    /// The window's header over the sidebar (macOS Notes): clear of the traffic lights, then
    /// room to drag the window by, and at the sidebar's right end `first` (添加文件夹; 设置's and
    /// 回收站's 返回) and the toggle that hides the sidebar, HEADER_ACTIONS_GAP apart like a folder
    /// page's header buttons. The toggle sits in the same spot in every sidebar; hidden, it waits
    /// by the traffic lights.
    /// Windows and Linux have no traffic lights (their caption buttons are at the right): the
    /// toggle starts the row at the window's left padding, where it also waits with the sidebar
    /// hidden, 添加文件夹 after it, the 更新 pill after that. A phone's drawer has no `first`.
    pub(crate) fn sidebar_header(&self, first: Option<impl IntoElement>, cx: &mut Context<Self>) -> Div {
        let toggle = crate::ui::header_icon("collapse-sidebar", toggle_glyph(true))
            .tip(crate::settings::tr("收起侧栏", "Hide sidebar"), Some(crate::shortcuts::hint("workspace::ToggleSidebar", "⌘ + ⌥ + B")))
            .on_click(cx.listener(|w, _, _, cx| w.set_sidebar(false, cx)));
        let head = div()
            .h(px(crate::app::HEADER_H))
            .mb(px(-LIST_LIFT))
            .flex_none()
            .flex()
            .items_center()
            .title_bar();
        if crate::design::touch() { return head.pl(px(TOUCH_BUTTON_X)).pr(px(SB_X + 4.)).child(div().flex_1())
            .child(div().flex_none().flex().items_center().gap(px(crate::app::HEADER_ACTIONS_GAP)).children(first).child(toggle)); }
        if !theme::traffic_lights() {
            return head.pl(px(theme::traffic_lights_w() + 4.)).pr(px(SB_X + 4.))
                .child(div().flex_none().flex().items_center().gap(px(crate::app::HEADER_ACTIONS_GAP)).child(toggle).children(first))
                .children(crate::settings::update_pill(cx).map(|p| div().ml(px(crate::app::HEADER_ACTIONS_GAP)).flex().child(p)))
                .child(div().flex_1());
        }
        head.pl(px(theme::traffic_lights_w()))
            .pr(px(SB_X + 4.))
            .child(div().flex_1())
            .children(crate::settings::update_pill(cx))
            .child(div().flex_none().flex().items_center().gap(px(crate::app::HEADER_ACTIONS_GAP))
                .children(first)
                .child(toggle))
    }

    pub(crate) fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.tree_lit = self.tree_ring(window);
        self.more_bounds.borrow_mut().clear();
        self.settle_sidebar_drop(cx);
        crate::devtools::rows_begin(window);

        // Not in a phone's drawer: folders aren't added there.
        let add = (!crate::local_folders::single_workspace() && (cfg!(mobile) || !self.drawer(window))).then(|| crate::ui::header_icon("section-add", "folder-plus").tip(crate::settings::tr("新建文件夹", "New Folder"), Some(crate::shortcuts::hint("workspace::OpenFolder", "⌘ + ⇧ + O")))
            .on_click(cx.listener(|w, _: &ClickEvent, window, cx| w.open_folder_dialog(window, cx))));
        let header = self.sidebar_header(add, cx);

        let nav = div().flex_none();

        // 置顶 and 我的文档's heading stand still above the list, as 我的文档's own header (the
        // maintainer, 2026-11-25): the rows scroll under it, and so does the scrollbar's track.
        let mut fixed = div().flex_none().flex().flex_col().px(px(SB_X));
        let mut list = div().flex().flex_col().px(px(SB_X)).pb(px(8.));
        // Pinned docs are shortcuts: they stay in 我的文档 too.
        // 置顶 has an order of its own, dragged by hand (`fdl_core::pins`, `pin_drag`), whatever
        // the lists below are sorted by. Only the pinned are sorted: copying and sorting every
        // entry each frame cost 3 ms in a big library.
        let pinned: Vec<Entry> = fdl_core::pins::sorted(self.entries.iter()).into_iter().cloned().collect();
        if !pinned.is_empty() {
            fixed = fixed.child(self.section(0, crate::settings::text("置顶"), cx));
            if !self.folded[0] {
                let ids: Vec<String> = pinned.iter().map(|e| e.id.clone()).collect();
                let offsets = self.pin_offsets(&ids, window);
                let mut rows = div().flex().flex_col()
                    .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, window, cx| {
                        if w.folder_drag.pins.active.as_ref().is_some() { w.move_pin_drag(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx); }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|w, _, window, cx| w.finish_pin_click(window, cx)));
                for (e, off) in pinned.iter().zip(offsets) {
                    rows = rows.child(self.pin_row(&e.id, off, self.doc_row(e, "pinned", 0, false, cx)));
                }
                // Keep the shortcuts above the main list, with room for the main rows
                // and the footer even when there are more pins than fit in the window.
                let scroll = window.use_keyed_state("sidebar-pinned-scroll", cx, |_, _| ScrollHandle::new()).read(cx).clone();
                fixed = fixed.child(div().id("sidebar-pinned").max_h(window.viewport_size().height / 3.)
                    .overflow_y_scroll().track_scroll(&scroll).child(rows)
                    .child(crate::design::scroll::bar("sidebar-pinned", &scroll, 0.)));
            }
            fixed = fixed.child(div().h(px(GROUP_GAP - SECTION_TOP)));
        }
        // Every top-level folder a group heading under 我的文档; none: a way to open one.
        // of the tree there; none, a way to open one.
        let tops = self.store.shown_tops();
        if tops.is_empty() {
            list = list.child(self.empty_sidebar(cx));
        } else {
            // No 我的文档 heading: the first folder's heading is the sidebar's first row, right under
            // the window's header where 我的文档's was. 批量操作's 已选 N 项 takes the top.
            let first = pinned.is_empty();
            let in_batch = self.batch.is_some();
            if in_batch { fixed = fixed.child(div().when(first, |d| d.mt(px(-SECTION_TOP))).child(self.section(1, crate::settings::text("我的文档"), cx))); }
            list = list.child(self.render_folder_rows(window, cx));
        }
        // The first listing still running: grey rows in place of the tree, fading out over it once it is here.
        let load = if crate::loading::adding(cx) { crate::loading::Phase::Gone } else { crate::loading::phase(cx) };
        if load.loading() { list = div().flex().flex_col().px(px(SB_X)).pb(px(8.)).child(crate::loading::sidebar_rows(load, crate::loading::t(cx))); }
        // The sidebar sits on the window's glass: nothing can cover the rows, so they fade in as the grey ones fade out.
        else if load.moving() { list = div().relative().child(list.opacity(1. - load.cover())).child(crate::loading::sidebar_rows(load, crate::loading::t(cx)).absolute().top_0().left(px(SB_X)).right(px(SB_X))); }
        // The footer holds one row: 设置 (存储管理 and 回收站 live in 设置).
        // The 批量操作 toolbar: ghost icon buttons.
        let footer_btn = |id: &'static str, name: &'static str, tip: &'static str, enabled: bool, on: bool| {
            Button::ghost(id).w(px(36.)).h(px(32.)).icon(if on { format!("{name}-filled") } else { name.to_string() }).selected(on).disabled(!enabled).tip(tip, None)
        };
        let some = self.batch.as_ref().is_some_and(|b| !b.is_empty());
        // The web client and iOS: who is signed in, shadcn's NavUser, 设置 in its menu (`account_row`).
        let nav_user = crate::cloud::web_client() || crate::cloud::sync_first();
        // 设置; in 设置 the same row reads 返回 (`settings.rs`), so one spot toggles.
        let footer = div()
            .flex_none()
            .flex()
            .flex_col()
            .when(self.batch.is_none() && !nav_user, |d| {
                #[cfg(mobile)]
                let d = d.child(div().pt(px(6.)).px(px(SB_X)).child(self.qy_drawer_account(cx)));
                d.child(footer_slot(
                    footer_row("ft-settings", "settings-gear", crate::settings::tr("设置", "Settings"))
                        .on_click(cx.listener(|w, _, _, cx| w.show_view(View::Settings, cx))),
                ))
            })
            // The web client and iOS: who is signed in (设置 is in their menu), or 登录.
            .when(self.batch.is_none() && nav_user, |d| d.child(footer_slot(self.account_row(cx))).children(self.account_menu(cx)))
            // 批量操作 toolbar: 创建副本 | 移动到 | 删除, minus the cloud ones.
            .when(self.batch.is_some(), |d| {
                d.child(
                    div().h(px(46.)).mx(px(SB_X + 6. + 10. - 18.)).flex().items_center().gap(px(4.))
                        .child(footer_btn("bt-copy", "copy", crate::settings::text("创建副本"), some, false).on_click(cx.listener(|w, _, window, cx| w.batch_copy(window, cx))))
                        .child(footer_btn("bt-move", "folder-input", crate::settings::text("移动到"), some, false).on_click(cx.listener(|w, _, window, cx| w.batch_move(window, cx))))
                        .child(footer_btn("bt-delete", "bin", crate::settings::text("删除"), some, false).on_click(cx.listener(|w, _, _, cx| w.ask_batch_delete(cx)))),
                )
            });

        div()
            .w(px(self.sidebar_w(window)))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .child(nav)
            .child(fixed)
            .child(self.sidebar_drop_zone(div().id("doc-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.list_scroll).child(list).child(crate::design::scroll::bar("doc-list", &self.list_scroll, 0.)), cx))
            // A phone's drawer leaves the notes out: iOS tells what is new on the App Store.
            .when(!self.drawer(window), |d| d.children(crate::changelog::card(cx.listener(|_, _, _, cx| cx.notify()))))
            .child(footer)
            .into_any_element()
    }

    /// Width handle: a 15px hit strip straddling the sidebar edge (6px inside,
    /// 9px over the note's margin). Borderless like the sidebar: only the
    /// cursor changes, and a faint line shows while dragging.
    pub(crate) fn render_resize_handle(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let w = self.sidebar_w(window);
        let dragging = self.sidebar_drag;
        div()
            .id("sidebar-resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(w - 6.))
            .w(px(15.))
            .group("sidebar-resize")
            .cursor(CursorStyle::ResizeLeftRight)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(5.))
                    .w(px(2.))
                    .rounded(px(1.))
                    .when(dragging, |d| d.bg(Theme::primary()))
                    .group_hover("sidebar-resize", |s| s.bg(Theme::primary())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ws, _, window, cx| {
                    cx.stop_propagation();
                    ws.sidebar_width = ws.sidebar_w(window);
                    ws.sidebar_drag = true;
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// While dragging, a transparent full-window layer keeps the resize cursor
    /// and follows the mouse.
    pub(crate) fn render_resize_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.sidebar_drag {
            return None;
        }
        let end = |ws: &mut Workspace, cx: &mut Context<Workspace>| {
            ws.sidebar_drag = false;
            let mut s = ws.store.settings();
            s.sidebar_width = Some(ws.sidebar_width);
            let _ = ws.store.save_settings(&s);
            cx.notify();
        };
        Some(
            deferred(
                div()
                    .id("sidebar-resize-overlay")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(move |ws, ev: &MouseMoveEvent, window, cx| {
                        // The release can land before this layer exists.
                        if ev.pressed_button != Some(MouseButton::Left) {
                            return end(ws, cx);
                        }
                        ws.sidebar_width = f32::from(ev.position.x);
                        ws.sidebar_width = ws.sidebar_w(window);
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(move |ws, _, _, cx| end(ws, cx)))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(move |ws, _, _, cx| end(ws, cx))),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    /// Section header: the title folds the list (an arrow appears on hover);
    /// 我的文档's is a row that opens its page, with 批量操作 and "+" on the
    /// right, laid out so the last one lines up with the rows' "…".
    fn section(&self, idx: usize, title: impl AsRef<str>, cx: &mut Context<Self>) -> Div {
        let title = crate::settings::label(title);
        let group = SharedString::from(format!("section-{idx}"));
        let folded = self.folded[idx];
        let trigger = |id: &'static str, name: &'static str| Button::ghost(id).sized(ButtonSize::Xs).on_wash().icon(name);
        let row = div().h(px(if idx == 1 { LIBRARY_H } else { SECTION_H })).pl(px(4.)).pt(px(SECTION_TOP)).flex().items_center().group(group.clone());
        if let (1, Some(sel)) = (idx, self.batch.as_ref()) {
            let n = sel.len();
            // the tree's rows, in its order: a folder's 正文 is its row, a 本机文件 is not in it
            let scope: Vec<String> = crate::tree::Tree::new(&self.entries).rows(|_| true).into_iter().filter(|(e, _)| self.in_batch_scope(&e.id)).take(BATCH_LIMIT).map(|(e, _)| e.id.clone()).collect();
            let all = n > 0 && n >= scope.len();
            return row
                .child(
                    div()
                        .id("batch-all")
                        .ml(px(6.))
                        .size(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_control()
                        .group("batch-all")
                        .child(checkbox(if all { Check::On } else if n > 0 { Check::Partial } else { Check::Off }, false))
                        .on_click(cx.listener(move |w, _, _, cx| {
                            let ids = if all { vec![] } else { scope.clone() };
                            w.batch = Some(ids);
                            cx.notify();
                        })),
                )
                .child(div().flex_1().min_w_0().ml(px(8.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).text_color(Theme::text()).child(crate::localized_format!("已选 {n} 项", "Selected: {n}")))
                .child(
                    trigger("batch-exit", "x").ml(px(8.)).mr(px(4.))
                        .tip(crate::settings::text("退出批量操作"), None)
                        .on_click(cx.listener(|w, _, _, cx| {
                            w.batch = None;
                            w.row_menu = None;
                            cx.notify();
                        })),
                );
        }
        row.child(
            div()
                // Keyed by state so the tooltip is rebuilt after a toggle.
                .id(SharedString::from(format!("section-title-{idx}-{folded}")))
                .relative().children(crate::devtools::row_probe(title.clone()))
                .px(px(4.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .cursor_control()
                .hover(|s| s.bg(Theme::sidebar_hover()))
                .tip(if folded { crate::settings::text("点击展开") } else { crate::settings::text("点击折叠") }, None)
                .child(div().pr(px(4.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::sidebar_section()).child(title))
                .child(
                    div()
                        .when(!folded, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                        .child(icon(if folded { "chevron-right" } else { "chevron-down" }, 10., Theme::icon())),
                )
                .on_click(cx.listener(move |w, _, _, cx| {
                    w.folded[idx] = !w.folded[idx];
                    cx.notify();
                })),
        )
    }

    /// Check or uncheck a 我的文档 row (entering 批量操作 if needed); false
    /// when the 50-page limit blocks it.
    /// A row 批量管理 can check: not a heading, and in the top-level folder it was entered from.
    pub(crate) fn in_batch_scope(&self, id: &str) -> bool {
        if crate::shared_store::top_of_row(id).is_some() { return false; }
        if self.batch.is_none() { return true; }
        self.batch_top.as_ref().is_none_or(|k| self.entries.iter().any(|e| e.id == id && &e.top == k))
    }

    pub(crate) fn toggle_check(&mut self, id: &str) -> bool {
        if crate::shared_store::top_of_row(id).is_some() { return false; }
        if self.batch.is_none() { self.batch_top = None; }
        let sel = self.batch.get_or_insert_with(Vec::new);
        if let Some(i) = sel.iter().position(|x| x == id) {
            sel.remove(i);
        } else if sel.len() < BATCH_LIMIT {
            sel.push(id.to_string());
        } else {
            return false;
        }
        true
    }

    /// The checked rows, in list order.
    fn checked(&self) -> Vec<String> {
        let Some(sel) = &self.batch else { return vec![] };
        self.entries.iter().filter(|e| sel.contains(&e.id)).map(|e| e.id.clone()).collect()
    }

    /// 批量创建副本: a "… 副本" of each checked row, folders with everything in them; leaves 批量操作.
    pub(crate) fn batch_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.checked();
        if !ids.is_empty() { self.copy_docs(&ids, false, crate::settings::tr("批量创建副本", "Duplicate selection"), window, cx); }
    }

    pub(crate) fn batch_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.checked();
        if !ids.is_empty() {
            self.open_move(ids, window, cx);
        }
    }

    pub(crate) fn ask_batch_delete(&mut self, cx: &mut Context<Self>) {
        let ids = self.checked();
        if !ids.is_empty() {
            self.confirm = Some(Confirm::Delete { ids, batch: true });
            self.row_menu = None;
            cx.notify();
        }
    }

    fn row_base(&self, e: &Entry, key: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = e.id.clone();
        let id2 = e.id.clone();
        let (in_lib, pinned) = (key == "doc", key == "pinned");
        div()
            .id(SharedString::from(format!("{key}-{}", e.id)))
            .group("doc-row")
            .mb(px(ROW_GAP))
            .rounded(px(ROW_R))
            .cursor_default()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                    if w.rename.as_ref().is_some_and(|r| r.id == id) {
                        return;
                    }
                    w.row_menu = None;
                    // In 批量操作 a click checks the row; Shift-click enters it.
                    if in_lib && (w.batch.is_some() || ev.modifiers.shift) && w.in_batch_scope(&id) {
                        w.toggle_check(&id);
                        cx.notify();
                        return;
                    }
                    w.folder_drag.tab_press = ev.modifiers.secondary(cx);
                    if in_lib { w.arm_folder_drag(&id, ev.position, cx); }
                    // A 置顶 row opens when let go without moving, else it is dragged (`pin_drag`).
                    else if pinned { w.arm_pin_drag(&id, ev.position, cx); }
                }),
            )
            // a middle click: in a tab of its own, behind (tabs.rs)
            .on_mouse_up(MouseButton::Middle, cx.listener({ let id = id2.clone(); move |w, _, window, cx| { let to = w.note_or(&id); w.open_in_new_tab(&to, false, window, cx) } }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |w, ev: &MouseDownEvent, window, cx| {
                    let batch = in_lib && w.batch.is_some();
                    if batch && !w.batch.as_ref().is_some_and(|b| b.contains(&id2)) && !w.toggle_check(&id2) {
                        return;
                    }
                    w.row_menu = Some(RowMenu { id: id2.clone(), pos: ev.position, corner: Anchor::TopLeft, sub: false, batch, from: None });
                    // the keys go to the sidebar: ⌘Z after what the menu does undoes that, not the page's typing
                    window.focus(&w.focus, cx);
                    cx.notify();
                }),
            )
    }

    fn more_button(&self, e: &Entry, key: &str, cx: &mut Context<Self>) -> Button {
        let id = e.id.clone();
        let slot = format!("{key}-{}", e.id);
        let slot2 = slot.clone();
        let record = self.more_bounds.clone();
        let lookup = self.more_bounds.clone();
        let from = format!("sidebar:{slot}");
        let open = self.row_menu.as_ref().is_some_and(|m| m.id == e.id && m.from.as_ref() == Some(&from));
        let (kid, kslot, klookup, kfrom) = (id.clone(), slot.clone(), self.more_bounds.clone(), from.clone());
        // 我的文档 rows fade their buttons in with the hover wash.
        let reveal = (key == "doc").then(|| self.folder_drag.reveal(&e.id));
        Button::ghost(SharedString::from(format!("more-{slot}")))
            .sized(ButtonSize::Xs)
            .on_wash()
            .relative()
            .mr(px(4.))
            .icon("ellipsis")
            .when(!open, |d| match reveal { Some(a) => d.opacity(a), None => d.opacity(0.).group_hover("doc-row", |s| s.opacity(1.)) })
            .has_popup().selected(open)
            .child(canvas(move |b, _, _| record.borrow_mut().insert(slot.clone(), b), |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |w, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    // The row menu's outside-click handler has already closed it on this press, so
                    // a press on its own button closes it rather than reopening it (see `open`).
                    if open { w.row_menu = None; cx.notify(); return; }
                    // Hung from the measured button, never the pointer; above it when there's no room below.
                    let Some(b) = lookup.borrow().get(&slot2).copied() else { return };
                    let menu_h = row_menu_height(ROW_ITEMS + usize::from(w.takes_children(&id)), ROW_DIVIDERS);
                    let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, Some(menu_h));
                    w.row_menu = Some(RowMenu { id: id.clone(), pos, corner, sub: false, batch: false, from: Some(from.clone()) });
                    window.focus(&w.focus, cx);
                    cx.notify();
                }),
            )
            // ↩ or Space on the focused button: the same menu, the keys in it (`Popover::keyboard`)
            .on_click(crate::design::focus::keyboard_click(cx.listener(move |w, _, _, cx| {
                if open { w.row_menu = None; cx.notify(); return; }
                let Some(b) = klookup.borrow().get(&kslot).copied() else { return };
                let menu_h = row_menu_height(ROW_ITEMS + usize::from(w.takes_children(&kid)), ROW_DIVIDERS);
                let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, Some(menu_h));
                w.row_menu = Some(RowMenu { id: kid.clone(), pos, corner, sub: false, batch: false, from: Some(kfrom.clone()) });
                cx.notify();
            })))
    }

    /// Creation inside a folder: "+" opens the same 新建 menu as 我的文档's, hung
    /// from the button; 文件夹 is its last entry, so a folder needs no own button.
    fn add_button(&self, e: &Entry, key: &str, cx: &mut Context<Self>) -> Button {
        let id = e.id.clone();
        let slot = format!("add-{key}-{}", e.id);
        let (record, lookup) = (self.more_bounds.clone(), self.more_bounds.clone());
        let anchor = |b: Bounds<Pixels>| crate::design::hang(b, crate::design::Align::Start, None).0;
        let open = self.create_menu.as_ref().is_some_and(|m| m.2.as_ref() == slot.as_str());
        Button::ghost(SharedString::from(format!("add-{key}-{}", e.id)))
            .sized(ButtonSize::Xs)
            .on_wash()
            .relative()
            .opacity(if open { 1. } else { self.folder_drag.reveal(&e.id) })
            .has_popup().selected(open)
            .icon("plus")
            .child({ let slot = slot.clone(); canvas(move |b, _, _| { record.borrow_mut().insert(slot.clone(), b); }, |_, _, _, _| {}).absolute().inset_0() })
            .tip(crate::settings::tr("新建", "New"), None)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |w, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                w.row_menu = None;
                let Some(pos) = lookup.borrow().get(&slot).copied().map(anchor) else { return };
                w.set_create_menu(if open { None } else { Some((Some(id.clone()), pos, slot.clone().into())) }, window, cx);
            }))
    }

    pub(crate) fn doc_row(&self, e: &Entry, key: &str, depth: usize, _kids: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let drop_target = self.folder_drop_target(&e.id);
        // 我的文档 rows float their buttons over the row's right end instead of reserving
        // the room: at rest the name runs to the edge, and it gives way as they fade in.
        // A folder with a 正文 is that document with child pages (#357): a page's face and buttons.
        // A document row has no "+": 新建子文档 is only in its "…" menu, so child pages stay a
        // side feature rather than the habit for making pages.
        let note = e.note.as_deref();
        let folder = e.meta.folder.is_some() && note.is_none();
        // A top-level folder's row is a group heading (VS Code's roots of a multi-folder workspace):
        // no folder glyph, its chevron always shown, its name as the sidebar's headings are set.
        let heading = key == "doc" && crate::shared_store::top_of_row(&e.id).is_some();
        let lib_batch = self.batch.is_some() && key == "doc";
        let float = key == "doc" && !lib_batch && self.rename.as_ref().is_none_or(|r| r.id != e.id);
        let menu_open = self.row_menu.as_ref().is_some_and(|m| m.id == e.id && !m.batch && m.from.as_deref().is_some_and(|f| f.starts_with("sidebar:"))) || (folder && self.create_menu.as_ref().is_some_and(|(p, _, _)| p.as_deref() == Some(e.id.as_str())));
        // Touch: a long press is the row's menu (`phone.rs`), so "…" goes; a folder keeps its "+".
        let touch = crate::design::touch();
        let pulled = if touch && key == "doc" { self.swiped(&e.id, true) } else { 0. };
        let reveal = if menu_open { 1. } else { self.folder_drag.reveal(&e.id) };
        let give = if float { (if folder && !touch { 52. } else if touch && !folder { 0. } else { 28. }) * reveal } else { 0. };
        let count = (folder && float && !touch && reveal < 1.).then(|| self.folder_drag.doc_count(&e.id).to_string());
        let selected = (self.view == View::Doc && (self.current.as_deref() == Some(e.id.as_str()) || (note.is_some() && self.current.as_deref() == note))) || (self.view == View::Folder && self.folder_current.as_deref() == Some(e.id.as_str()))
            // the open page is inside this folded folder (`here_row`, #556)
            || (key == "doc" && self.sidebar_here.as_deref() == Some(e.id.as_str()));
        let renaming = self.rename.as_ref().filter(|r| r.id == e.id).map(|r| r.field.clone());
        let title = match renaming {
            // The field opens with the text exactly where the name was (2 + 1 + 6 = the
            // label's 9): a white well with a thin edge, wrapped in a soft focus ring.
            // The ring is its own 3px band, not a box-shadow, so its corner is drawn at
            // the well's radius + 3 — inner 圆角 + padding = outer 圆角, corners parallel.
            // Both layers overflow without taking layout space, and fade in together.
            Some(field) => {
                let a = self.folder_drag.rename_in(&e.id);
                let r = ROW_R - 2.;
                div()
                    // a heading's name starts 8 in, with no icon before it
                    .ml(px(if heading { -4. } else { 2. }))
                    .mr(px(4.))
                    .flex_1()
                    .min_w_0()
                    .h(px(26.))
                    .relative()
                    .child(div().absolute().inset(px(-3.)).rounded(px(r + 3.)).bg(Theme::sidebar_field_ring().opacity(a)))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .rounded(px(r))
                            .bg(crate::theme::raised(Theme::bg_body()).opacity(a))
                            .border_1()
                            .border_color(Theme::sidebar_field_edge().opacity(a))
                            .text_size(px(theme::ui_font()))
                            .child(field),
                    )
                    .into_any_element()
            }
            None => div()
                .pl(px(9.))
                .flex_1()
                .min_w_0()
                .text_size(px(theme::ui_font()))
                .line_height(px(DOC_ROW_H))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .mr(px(give))
                .text_color(if heading { Theme::sidebar_section() } else if drop_target || selected { Theme::sidebar_text_on() } else { Theme::sidebar_text() })
                .when(heading, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(ui_text(display_title(&e.title)))
                .into_any_element(),
        };
        // A group heading stands out to the left of its rows (Codex's Projects): its name starts
        // where 我的文档's does, left of every row's icon, with a small chevron right after it
        // that only folds (the name opens the folder's page).
        let title = if heading && self.rename.as_ref().is_none_or(|r| r.id != e.id) {
            let open = self.expanded.contains(&e.id);
            let fold_id = e.id.clone();
            // cloud sync: the name says where the folder's sync stands; a mark after the chevron when it isn't plainly up to date
            let top = crate::shared_store::top_of_row(&e.id).map(str::to_string);
            let sync_tip = top.as_deref().and_then(|k| crate::cloud::Cloud::folder(k, cx)).and_then(crate::cloud::ui::sidebar::tip);
            let mark = top.as_deref().and_then(|k| self.cloud_mark(k, cx));
            // 轻羽云同步的文件夹：同步中和出错时也有同样的标记
            #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
            let mark = mark.or_else(|| top.as_deref().and_then(|k| self.qingyu_mark(k, crate::cloud::ui::sidebar::SLOT, cx)));
            // on its first download: the name shimmers as the page's skeleton cards do, until it is here
            let coming = top.as_deref().and_then(|k| crate::cloud::Cloud::folder(k, cx))
                .is_some_and(|f| matches!(f.state, fdl_core::remote::cloud::status::SyncState::Syncing { phase: fdl_core::remote::cloud::status::Phase::FirstDownload, .. }));
            let name = div().pl(px(2.)).min_w_0().flex_shrink(1.).text_size(px(theme::ui_font())).line_height(px(DOC_ROW_H))
                .overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(Theme::sidebar_section()).font_weight(FontWeight::SEMIBOLD)
                .when(coming, |d| d.opacity(0.35 + 0.5 * crate::cloud::ui::mobile::shimmer(0.))
                    .child(canvas(|_, _, _| {}, |_, _, window, _| window.request_animation_frame()).absolute().size_0()))
                .child(ui_text(display_title(&e.title)));
            div().flex_1().min_w_0().mr(px(give)).flex().items_center()
                .child(match sync_tip { Some(t) => name.id(SharedString::from(format!("sync-name-{}", e.id))).tip(&t, None).into_any_element(), None => name.into_any_element() })
                // Others of the same name (several `Notes`): where each is, faint, after the name (#561).
                .children(crate::shared_store::top_of_row(&e.id).and_then(|k| self.store.top_hint(k)).map(|hint| div().pl(px(6.)).min_w_0().flex_shrink(2.).text_size(px(theme::ui_font() - 1.)).line_height(px(DOC_ROW_H))
                    .overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(Theme::text_placeholder()).child(ui_text(hint))))
                .when(!crate::local_folders::single_workspace(), |d| d.child(div().id(SharedString::from(format!("fold-{}", e.id))).ml(px(2.)).size(px(18.)).flex_none().flex().items_center().justify_center()
                    .rounded(px(5.)).cursor_control().hover(|s| s.bg(Theme::sidebar_hover()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |w, ev: &ClickEvent, _, cx| {
                        let all = matches!(ev, ClickEvent::Mouse(mouse) if mouse.down.modifiers.alt);
                        w.row_menu = None;
                        w.set_sidebar_folder_open(&fold_id, !w.expanded.contains(&fold_id), all, cx);
                    }))
                    .child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., Theme::sidebar_chevron()))))
                .children(mark)
                .into_any_element()
        } else { title };
        let renaming = self.rename.as_ref().is_some_and(|r| r.id == e.id);
        // 批量操作: 我的文档 rows get a checkbox and lose "…"; checked rows are tinted.
        let batch = self.batch.as_ref().filter(|_| key == "doc" && self.in_batch_scope(&e.id));
        let checked = batch.is_some_and(|b| b.contains(&e.id));
        let blocked = batch.is_some_and(|b| !checked && b.len() >= BATCH_LIMIT);
        // Touch: a long press lifts a 我的文档 row, as a press and a move does with the mouse.
        let hold = (key == "doc" && batch.is_none() && !renaming).then(|| self.sidebar_row_hold(&e.id, cx));
        // Touch: pulled left, the row gives up its right end to 置顶 / 删除 (glyphs alone), its icon
        // and name staying where they are, as a list's row does (`phone.rs`).
        let swipe = (touch && hold.is_some()).then(|| self.drawer_row_swipe(&e.id, cx));
        let strip = (pulled > 0.).then(|| self.swipe_strip(e, pulled, cx));
        self.row_base(e, key, cx)
            .h(px(DOC_ROW_H))
            .w_full()
            .relative()
            // the keyboard's cursor row (`tree_keys`)
            .when(key == "doc" && self.tree_lit.as_deref() == Some(e.id.as_str()), |d| d.child(crate::design::focus::ring(ROW_R)))
            .children(hold)
            .children(swipe)
            .when(pulled > 0., |d| d.pr(px(pulled)))

            .children(crate::devtools::row_probe(display_title(&e.title)))
            .flex()
            .items_center()
            // In 我的文档 the selection pill and the hover wash are drawn under the row (`sidebar_drag.rs`).
            .when(checked || (selected && key != "doc"), |d| d.bg(Theme::sidebar_selected()))
            .when(!selected && !checked && !drop_target && key != "doc", |d| d.hover(|s| s.bg(Theme::sidebar_hover())))
            .pl(px(6. + INDENT * depth as f32))
            .when(batch.is_some(), |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("check-{}", e.id)))
                        .size(px(20.))
                        .mr(px(4.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(blocked, |d| d.tip(crate::settings::text("无法选中，选择的页面数已到达上限"), None))
                        .child(checkbox(if checked { Check::On } else { Check::Off }, blocked)),
                )
            })
            .when(!heading, |d| d.child({
                // A folder with something in it folds from its icon, the way Notion's
                // pages do: hovering the row turns the icon into a chevron (pointing
                // down when open), and a press on it folds instead of opening the page.
                let toggle = e.meta.folder.is_some() && key == "doc" && !drop_target && (heading || self.folder_drag.has_children(&e.id));
                let chevron = if heading { 1. } else if toggle { self.folder_drag.reveal(&e.id) } else { 0. };
                let open = self.expanded.contains(&e.id);
                div().size(px(20.)).flex_none().flex().items_center().justify_center().relative()
                    .when(toggle, |d| d.rounded(px(5.)).hover(|s| s.bg(Theme::sidebar_hover()))
                        .on_mouse_down(MouseButton::Left, cx.listener(|w, ev: &MouseDownEvent, _, _| {
                            w.folder_drag.icon_press = true;
                            w.folder_drag.icon_alt = ev.modifiers.alt;
                        })))
                    .map(|d| match &e.icon {
                    _ if folder => {
                        let s = if key == "doc" { self.folder_drag.pop(&e.id) } else { 1. };
                        d.child(div().absolute().inset_0().flex().items_center().justify_center().opacity(1. - chevron)
                            .child(icon(if drop_target { "folder-input" } else { "folder" }, ROW_ICON, Theme::icon())
                                .with_transformation(Transformation::scale(size(s, s)))))
                        .when(chevron > 0.005, |d| d.child(div().absolute().inset_0().flex().items_center().justify_center().opacity(chevron)
                            .child(icon("disclosure", ROW_ICON, Theme::icon())
                                .with_transformation(Transformation::rotate(radians(if open { std::f32::consts::FRAC_PI_2 } else { 0. }))))))
                    }
                    // A document with children: its own icon, turning into the chevron on hover like a folder's.
                    _ if note.is_some() => {
                        let face = div().absolute().inset_0().flex().items_center().justify_center().opacity(1. - chevron);
                        d.child(match &e.icon {
                            Some(em) if !e.meta.markdown => face.text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).child(em.clone()),
                            _ => face.child(icon(crate::search::file_glyph(&e.meta), ROW_ICON, Theme::icon())),
                        })
                        .when(chevron > 0.005, |d| d.child(div().absolute().inset_0().flex().items_center().justify_center().opacity(chevron)
                            .child(icon("disclosure", ROW_ICON, Theme::icon())
                                .with_transformation(Transformation::rotate(radians(if open { std::f32::consts::FRAC_PI_2 } else { 0. }))))))
                    }
                    _ if e.meta.named_by_file() => d.child(icon(crate::search::file_glyph(&e.meta), ROW_ICON, Theme::icon())),
                    Some(em) => d.text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).child(em.clone()),
                    None => d.child(icon("doc", ROW_ICON, Theme::icon())),
                })
            }))
            .child(title)
            .when_some(count, |d, count| d.child(div().flex_none().mr(px(8. * (1. - reveal)))
                .max_w(px((theme::ui_font() * 0.65 * count.len() as f32 + 2.) * (1. - reveal))).overflow_hidden()
                .opacity(1. - reveal).text_size(px(theme::ui_font() - 2.)).text_color(Theme::text_caption()).child(count)))
            // A folder's "…" and "+" sit in the same columns as the header's 批量操作
            // and 新建: "…" manages the folder, "+" makes things in it (文件夹 is the
            // menu's last entry, so a separate new-folder button would be a third entry).
            .when(float, |d| {
                let end = div().absolute().top_0().bottom_0().right_0().flex().items_center();
                d.child(if folder && touch { end.child(self.add_button(e, key, cx).mr(px(4.))) }
                    else if folder { end.child(self.more_button(e, key, cx).mr(px(0.))).child(self.add_button(e, key, cx).ml(px(2.)).mr(px(4.))) }
                    else if touch { end }
                    else { end.child(self.more_button(e, key, cx)) })
            })
            .children(strip)
            .when(!renaming && key != "doc" && batch.is_none(), |d| d.child(self.more_button(e, key, cx)))
    }

    pub(crate) fn render_row_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(m) = self.row_menu.clone() else { return vec![] };
        if let Some(key) = crate::shared_store::top_of_row(&m.id).map(str::to_string) { return self.top_row_menu(&key, m, cx); }
        if !m.batch && self.entries.iter().any(|e| e.id == m.id && e.meta.folder.is_some() && e.note.is_none()) { return self.folder_row_menu(m, cx); }
        // A document with children (a folder with a 正文, #357): the document's menu, its
        // file for what concerns the page, the folder for 移动到, 重命名 and 删除.
        let doc = self.note_or(&m.id);
        let child = !m.batch && self.takes_children(&m.id);
        let Some((pinned, kind, markdown)) = self.entries.iter().find(|e| e.id == doc).map(|e| (e.meta.pinned, e.meta.kind, e.meta.markdown)) else { return vec![] };
        // 转换为 Markdown / 转换为 Quiet 文档: documents only, not a 画板, a 数据表 or a folder's 正文.
        let convertible = !m.batch && kind.is_doc() && doc == m.id;
        let item = |id: &'static str, ic: &'static str, label: &'static str| MenuItem::new(id).icon(ic).label(crate::settings::label(label));
        let divider = MenuSeparator::new;
        if m.batch {
            // Right-click in 批量操作: the batch menu minus 添加快捷方式到, 转移所有权.
            let n = self.batch.as_ref().map_or(0, |b| b.len());
            let menu = Popover::new("batch-menu")
                .menu()
                .w(px(ROW_MENU_W))
                .on_mouse_down_out(cx.listener(|w, _, _, cx| {
                    w.row_menu = None;
                    cx.notify();
                }))
                .keyboard(crate::docmenu::on_ws(cx, |w, cx| { w.row_menu = None; cx.notify(); }))
                .child(MenuLabel::new(crate::localized_format!("已选 {n} 项", "Selected: {n}")))
                .child(item("bm-copy", "copy", crate::settings::text("创建副本")).on_click(cx.listener(|w, _, window, cx| w.batch_copy(window, cx))))
                .child(item("bm-move", "folder-input", crate::settings::text("移动到")).on_click(cx.listener(|w, _, window, cx| w.batch_move(window, cx))))
                .child(item("bm-delete", "bin", crate::settings::text("删除")).destructive(true).on_click(cx.listener(|w, _, _, cx| w.ask_batch_delete(cx))));
            return vec![
                deferred(anchored().anchor(m.corner).position(m.pos).snap_to_window_with_margin(px(8.)).child(menu.fit(crate::design::window_room())))
                    .with_priority(2)
                    .into_any_element(),
            ];
        }
        let dl_bounds = window.use_keyed_state("row-dl-bounds", cx, |_, _| std::rc::Rc::new(std::cell::Cell::new(None::<Bounds<Pixels>>))).read(cx).clone();
        let dl_rec = dl_bounds.clone();
        // Hovering 下载 opens its submenu; hovering any other item closes it.
        let set_sub = |open: bool| {
            crate::design::sub_hover(cx.listener(move |w: &mut Workspace, hovered: &bool, _, cx| {
                if let Some(m) = w.row_menu.as_mut().filter(|m| *hovered && m.sub != open) {
                    m.sub = open;
                    cx.notify();
                }
            }))
        };
        let (dup, mv, path, pin, dl, ren, del) = (doc.clone(), m.id.clone(), doc.clone(), doc.clone(), doc.clone(), m.id.clone(), m.id.clone());
        let pdf = doc.clone();
        let new_window = doc.clone();
        let sub_doc = m.id.clone();
        let conv = doc.clone();
        let sub_bounds = self.row_sub_bounds.clone();
        // The row menu leaves out the cloud entries 在新标签页打开, 分享,
        // 复制链接, 添加快捷方式到, 转移所有权, 设置密级.
        let menu = Popover::new("row-menu")
            .menu()
            .w(px(ROW_MENU_W))
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                if sub_bounds.get().is_none_or(|b| !b.contains(&ev.position)) {
                    w.row_menu = None;
                    cx.notify();
                }
            }))
            .keyboard(crate::docmenu::on_ws(cx, |w, cx| { w.row_menu = None; cx.notify(); }))
            .when(child, |d| d.child(
                item("rm-child", "plus", crate::settings::tr("新建子文档", "New child page"))
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, window, cx| { w.row_menu = None; w.new_child(&sub_doc, window, cx); })),
            ))
            // in this window: a tab of its own, or a pane to the right (tabs.rs)
            .child(item("rm-tab", "plus", crate::settings::tr("在新标签页中打开", "Open in New Tab")).on_hover(set_sub(false))
                .on_click(cx.listener({ let id = new_window.clone(); move |w, _, window, cx| { w.row_menu = None; w.open_in_new_tab(&id, true, window, cx) } })))
            .child(item("rm-side", "page-width", crate::settings::tr("在右侧打开", "Open to the Side")).on_hover(set_sub(false))
                .on_click(cx.listener({ let id = new_window.clone(); move |w, _, window, cx| { w.row_menu = None; w.open_to_side(&id, window, cx) } })))
            // the web and a phone have one window and no file manager: neither of these
            .when(!cfg!(any(target_family = "wasm", mobile)), |d| d.child(
                item("rm-window", "copy", crate::settings::text("在新窗口中打开"))
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, window, cx| w.open_in_new_window(new_window.clone(), window, cx))),
            ))
            .when(crate::quick_note::STANDALONE_SUPPORTED && kind.is_doc(), |d| d.child(
                item("rm-standalone", "copy", crate::quick_note::standalone_label())
                    .on_hover(set_sub(false))
                    .on_click(cx.listener({ let id = doc.clone(); move |w, _, _, cx| w.open_in_standalone_window(id.clone(), cx) })),
            ))
            .child(
                item("rm-copy", "copy", crate::settings::text("创建副本"))
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, window, cx| w.duplicate_doc(&dup, window, cx))),
            )
            .child(
                item("rm-move", "folder-input", crate::settings::text("移动到"))
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, window, cx| w.open_move(vec![mv.clone()], window, cx))),
            )
            .when(crate::local_folders::can_reveal(), |d| d.child(
                // the file (or folder) picked out in Finder, as a 本机文件夹's row offers
                item("rm-reveal", "folder", crate::local_folders::show_in_files())
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        w.row_menu = None;
                        if let Some(path) = w.store.file_path(&path) { cx.reveal_path(&path); }
                        cx.notify();
                    })),
            ))
            // 复制路径, 复制相对路径 (#549): the file an AI tool opens
            .children(crate::copy_path::items(&m.id, true, cx).into_iter().map(|i| i.on_hover(set_sub(false))))
            .child(
                item("rm-pin", if pinned { "pin-off" } else { "pin" }, if pinned { crate::settings::text("从“置顶”移除") } else { crate::settings::text("添加到“置顶”") })
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, _, cx| w.toggle_pin(&pin, cx))),
            )
            .child(divider())
            .child(
                item("rm-download", "export", crate::settings::text("下载"))
                    .submenu(true)
                    .open(m.sub)
                    .child(canvas(move |b, _, _| dl_rec.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                    .on_hover(set_sub(true))
                    .opens(crate::docmenu::on_ws(cx, |w, cx| { if let Some(m) = w.row_menu.as_mut() { m.sub = true; } cx.notify(); })),
            )
            .when(convertible, |d| d.child(
                item("rm-convert", if markdown { "doc" } else { "doc-md" }, if markdown { crate::settings::tr("转换为轻羽文档", "Convert to QingYu Document") } else { crate::settings::tr("转换为 Markdown", "Convert to Markdown") })
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, window, cx| w.ask_convert(&conv, !markdown, window, cx))),
            ))
            .child(
                item("rm-rename", "pen-line", crate::settings::text("重命名"))
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, window, cx| w.start_rename(&ren, window, cx))),
            )
            .child(divider())
            .child(
                item("rm-del", "bin", crate::settings::text("删除")).destructive(true)
                    .on_hover(set_sub(false))
                    .on_click(cx.listener(move |w, _, _, cx| w.ask_delete(&del, cx))),
            );
        let extra = usize::from(child) + usize::from(convertible);
        let menu_h = row_menu_height(ROW_ITEMS + extra, ROW_DIVIDERS);
        // From the "…" button: where `design::hang` put it (under the button, or above when there's no
        // room below). From a right-click: at the pointer.
        let (origin, corner) = (m.pos, m.corner);
        // From a button: capped to its side so the menu never covers it. From a right-click: the full
        // window height so `snap_to_window_with_margin` shifts the menu up instead of clipping it.
        let room = if m.from.is_some() { crate::design::room(origin, corner) } else { crate::design::window_room() };
        let scrolled = window.use_keyed_state("row-menu-scroll", cx, |_, _| ScrollHandle::new()).read(cx).clone();
        let menu_top = match corner {
            Anchor::BottomLeft | Anchor::BottomRight => f32::from(origin.y) - menu_h.min(room),
            _ => f32::from(origin.y),
        } + f32::from(scrolled.offset().y);
        let mut out = vec![
            deferred(anchored().anchor(corner).position(origin).snap_to_window_with_margin(px(8.)).child(menu.fit(room).scroll(&scrolled)))
                .with_priority(2)
                .into_any_element(),
        ];
        if m.sub {
            let record = self.row_sub_bounds.clone();
            record.set(None);
            let pad = px(crate::design::menu::PAD);
            let span = if let Some(row) = dl_bounds.get() {
                Bounds::new(point(row.left() - pad, row.top() - pad), size(row.size.width + pad * 2., px(0.)))
            } else {
                // Level the submenu's first item with 下载: only 新建子文档 comes before it
                // (转换为 Markdown is after it).
                let top = row_sub_top(menu_top + usize::from(child) as f32 * ROW_ITEM);
                let left = match corner {
                    Anchor::TopRight | Anchor::BottomRight => origin.x - px(ROW_MENU_W),
                    _ => origin.x,
                };
                Bounds::new(point(left, px(top)), size(px(ROW_MENU_W), px(0.)))
            };
            out.push(
                deferred(
                    // on the right, 4 off the menu; on its left when the right has no room
                    crate::design::beside(span, 4., false).child(
                        Popover::new("rm-download-menu")
                            .menu()
                            .submenu()
                            .keyboard(crate::docmenu::on_ws(cx, |w, cx| { if let Some(m) = w.row_menu.as_mut() { m.sub = false; } cx.notify(); }))
                            .w(px(crate::design::menu_w::SM))
                            .child(canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                            .when(crate::printing::SUPPORTED, |d| d.child(crate::docmenu::sub_item("rm-pdf", "PDF").on_click(cx.listener(move |w, _, window, cx| w.export_pdf(&pdf, window, cx)))))
                            .child(crate::docmenu::sub_item("rm-md", "Markdown").on_click(cx.listener(move |w, _, _, cx| w.open_export_md(&dl, cx)))),
                    ),
                )
                .with_priority(2)
                .into_any_element(),
            );
        } else {
            self.row_sub_bounds.set(None);
        }
        out
    }
}

/// The drawer closes once another document or page opens from it. `from`:
/// what was shown when it opened (`None` while it is closed). True: it stays.
pub(crate) fn drawer_stays<K: Clone + PartialEq>(from: &mut Option<K>, open: bool, current: &K) -> bool {
    if !open { *from = None; return false }
    let stays = from.get_or_insert_with(|| current.clone()) == current;
    if !stays { *from = None; }
    stays
}

#[cfg(test)]
mod tests {
    use super::drawer_stays;

    #[test]
    fn the_drawer_closes_once_another_document_opens() {
        let (a, b) = (Some("a".to_string()), Some("b".to_string()));
        let mut from = None;
        assert!(!drawer_stays(&mut from, false, &a) && from.is_none());
        // Opened over a: stays while a is open, also after a frame or two.
        assert!(drawer_stays(&mut from, true, &a) && drawer_stays(&mut from, true, &a));
        // b chosen in it: closes, and forgets a.
        assert!(!drawer_stays(&mut from, true, &b) && from.is_none());
        // Opened again over b, or with nothing open, then a document chosen.
        assert!(drawer_stays(&mut from, true, &b));
        assert!(!drawer_stays(&mut from, false, &b) && from.is_none());
        assert!(drawer_stays(&mut from, true, &None) && !drawer_stays(&mut from, true, &a));
    }
}
