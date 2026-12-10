//! Cloud sync on a phone or tablet (iOS, Android): nothing works without it, as in the web client. Signed
//! out, [`Workspace::render_sign_in`] fills the screen (the app's mark, one sentence, a button per
//! provider, [`PROVIDERS`]: Sign in with Apple first, in Apple's black (white in dark mode), then Google); signed in, the app opens on a
//! top-level folder's page, as on the desktop: there is no page above them, the sidebar (the phone's
//! drawer) switches between them. Every folder of the account comes down by itself
//! (`desktop::join_all`); while one does, its page shows skeleton cards and its sidebar row shimmers.
//! With no folder on the device yet, the desktop's empty page holds that page's place. The account sits where the desktop's would, at the foot of the
//! sidebar (the phone's drawer): avatar and name, opening 设置 › 同步 (space, sign out, delete).
//!
//! The words follow docs/design/cloud-sync.md §0.3.

use super::*;
use crate::design::{Spinner, color, icon};
use crate::phone::{Haptic, haptic, text};
use gpui::prelude::FluentBuilder;

/// A way to sign in, shown as one button on the sign-in page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider { Apple, Google, Email }

/// The providers offered, in order: Sign in with Apple first (App Review 4.8 asks for it beside
/// any other account sign-in; its sheet in `ios_apple`, its token to the service's `/v1/auth/apple`).
#[cfg(not(target_os = "android"))]
pub const PROVIDERS: &[Provider] = &[Provider::Apple, Provider::Google, Provider::Email];
/// Android: Google first (the system's account sheet); Apple after it, through the browser, for an
/// account made on an iPhone.
#[cfg(target_os = "android")]
pub const PROVIDERS: &[Provider] = &[Provider::Google, Provider::Apple, Provider::Email];

impl Provider {
    fn label(self) -> &'static str {
        match self { Provider::Apple => tr("通过 Apple 登录", "Sign in with Apple"), Provider::Google => tr("用 Google 登录", "Sign in with Google"), Provider::Email => tr("用邮箱登录", "Sign in with Email") }
    }
    fn id(self) -> &'static str { match self { Provider::Apple => "sign-in-apple", Provider::Google => "sign-in-google", Provider::Email => "sign-in-email" } }
    /// Its mark, in its own colours (the providers' branding asks for them): Apple's logo in the button's text colour.
    fn mark(self, fg: Hsla) -> AnyElement {
        match self {
            Provider::Apple => svg().path("branding/apple-logo.svg").size(px(20.)).flex_none().text_color(fg).into_any_element(),
            Provider::Google => img("branding/google-g.svg").size(px(20.)).flex_none().into_any_element(),
            Provider::Email => icon("mail", 20., fg).flex_none().into_any_element(),
        }
    }
    /// Apple's button is black on a light page and white on a dark one (its guidelines); Google's is the page's.
    fn colors(self) -> Option<(Hsla, Hsla)> {
        match self { Provider::Apple => Some(if crate::theme::dark() { (white(), black()) } else { (black(), white()) }), Provider::Google | Provider::Email => None }
    }
    fn start(self, cx: &mut App) {
        match self {
            Provider::Apple => Cloud::sign_in_apple(cx),
            Provider::Google => Cloud::sign_in(cx),
            // opened by the page itself (`Workspace::open_email_login`)
            Provider::Email => {}
        }
    }
}

thread_local! {
    /// The skeletons' light runs from here.
    static SHIMMER: web_time::Instant = web_time::Instant::now();
}

/// The skeletons' light, 0 to 1, `k` steps behind the first one's (the light sweeps in reading order).
pub(crate) fn shimmer(k: f32) -> f32 {
    let t = SHIMMER.with(|s| s.elapsed().as_secs_f32());
    0.5 + 0.5 * (std::f32::consts::TAU * (t * 0.6 - k * 0.12)).cos()
}

impl Workspace {
    /// Whether the sign-in page covers the app: on iOS, signed out or signing in, once the runtime
    /// has read the keychain (until then the window shows only its background, not a flash of it).
    pub(crate) fn sign_in_gate(&self, cx: &App) -> Option<bool> {
        if !super::super::sync_first() { return None }
        if !Cloud::ready(cx) { return Some(false) }
        matches!(Cloud::status(cx).account, AccountState::SignedOut | AccountState::SigningIn).then_some(true)
    }

    /// The whole window, signed out: the mark and name, one sentence, then the providers' buttons
    /// low on the screen under the thumb, and the terms under them.
    pub(crate) fn render_sign_in(&mut self, ready: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let vp = window.viewport_size();
        let insets = window.insets();
        let (top, bottom) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom));
        let page = div().id("sign-in-page").w(px(f32::from(vp.width))).h(px(f32::from(vp.height))).bg(color::background()).font_family(crate::theme::ui_family())
            .occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if !ready { return page.into_any_element() }
        let signing = matches!(Cloud::status(cx).account, AccountState::SigningIn);
        let error = Cloud::sign_in_error(cx).filter(|e| !e.contains("cancelled"));
        let col = (f32::from(vp.width) - 48.).min(380.);
        // A phone keeps the buttons under the thumb; a tablet's tall screen keeps them with the words, the whole centred.
        let phone = self.phone(window);
        // Chinese and Japanese run the links into the sentence; other languages space them.
        let spaced = !matches!(crate::settings::lang(), crate::settings::Lang::Zh | crate::settings::Lang::ZhTw | crate::settings::Lang::Ja);
        let button = |p: Provider, cx: &mut Context<Self>| {
            let (bg, fg) = p.colors().unwrap_or((color::background(), color::foreground()));
            div().id(p.id()).w(px(col)).h(px(52.)).flex_none().rounded(px(14.)).flex().items_center().justify_center().gap(px(10.))
            .bg(bg).when(p.colors().is_none(), |d| d.border_1().border_color(color::border()).shadow(crate::design::shadow::frame()))
            .text_size(px(text(17.))).font_weight(FontWeight::SEMIBOLD).text_color(fg)
            .when(!signing, |d| d.cursor_pointer().active(|s| s.opacity(0.6)).on_click(cx.listener(move |w, _, window, cx| { haptic(Haptic::Light); if p == Provider::Email { w.open_email_login(false, window, cx) } else { p.start(cx) } cx.notify(); })))
            .when(signing, |d| d.opacity(0.5))
            .child(p.mark(fg)).child(p.label())
        };
        let mut buttons = div().flex().flex_col().items_center().gap(px(12.));
        for &p in PROVIDERS { buttons = buttons.child(button(p, cx)); }
        // 用邮箱登录 open: its fields in the buttons' place, the page lifted over the keyboard
        let email = self.email_login_inline(col, window, cx);
        let keyboard = f32::from(insets.ime.bottom);
        let buttons = match email { Some(e) => e, None => buttons };
        let base = fdl_core::remote::cloud::local::web_base(&fdl_core::remote::cloud::local::api_base());
        let link = |id: &'static str, label: &'static str, url: String, cx: &mut Context<Self>| div().id(id).text_color(color::foreground()).cursor_pointer()
            .on_click(cx.listener(move |_, _, _, cx| { crate::editor::open_link(cx, &url); })).child(label);
        page.pt(px(top)).pb(px(bottom.max(16.).max(keyboard) + 8.)).px(px(24.)).flex().flex_col().items_center()
            .child(div().flex_1().min_h(px(24.)))
            .child(img(crate::settings::about_icon()).size(px(88.)).flex_none())
            .child(div().pt(px(20.)).text_size(px(34.)).line_height(px(41.)).font_weight(FontWeight::BOLD).text_color(color::foreground()).child(crate::settings::app_name()))
            .child(div().pt(px(8.)).max_w(px(col)).text_center().text_size(px(text(17.))).line_height(px(text(24.))).text_color(color::muted_foreground())
                .child(tr("登录后，你在电脑上同步的文件夹都在这里，改动随写随存，回到电脑上接着写。", "Sign in and the folders you sync on your computer are here. What you write saves as you go and is waiting back on your computer.")))
            .child(if phone { div().flex_1().min_h(px(32.)) } else { div().h(px(40.)).flex_none() })
            .when(signing, |d| d.child(div().pb(px(16.)).flex().items_center().gap(px(8.)).text_size(px(text(15.))).text_color(color::muted_foreground())
                .child(Spinner::new(16.).id("sign-in-spin")).child(tr("请在弹出的页面中完成登录", "Finish signing in on the page that opened"))))
            .children(error.map(|e| div().pb(px(16.)).max_w(px(col)).text_center().text_size(px(text(15.))).line_height(px(text(20.))).text_color(color::destructive())
                .child(if e == fdl_core::remote::cloud::api::CLOSED_BETA {
                    // Google or Apple: the account, not the provider
                    tr("Quiet 云同步正在封闭测试，这个账号还不在测试名单里。", "Quiet sync is in a closed beta, and this account isn’t on the list yet.").to_string()
                } else { super::page::unreachable_text(&e, false).unwrap_or_else(|| crate::localized_format!("没能登录：{}", "Couldn’t sign in: {}", e)) })))
            .child(buttons)
            .when(signing, |d| d.child(div().id("sign-in-cancel").mt(px(12.)).h(px(44.)).px(px(16.)).flex().items_center().cursor_pointer().active(|s| s.opacity(0.5))
                .text_size(px(text(17.))).text_color(color::foreground()).child(tr("取消", "Cancel"))
                .on_click(cx.listener(|_, _, _, cx| { Cloud::cancel_sign_in(cx); cx.notify(); }))))
            .child(div().pt(px(20.)).max_w(px(col)).flex().flex_wrap().justify_center().when(spaced, |d| d.gap_x(px(4.))).text_size(px(text(12.))).line_height(px(text(17.))).text_color(color::muted_foreground())
                .child(tr("继续即表示你同意", "By continuing you agree to the"))
                .child(link("sign-in-terms", tr("服务条款", "Terms of Service"), format!("{base}/terms"), cx))
                .child(tr("和", "and"))
                .child(link("sign-in-privacy", tr("隐私政策", "Privacy Policy"), format!("{base}/privacy"), cx)))
            .when(!phone, |d| d.child(div().flex_1().min_h(px(24.))))
            .into_any_element()
    }

    /// A top-level folder still on its first download (or `folder`, any folder in one).
    pub(crate) fn first_downloading(&self, folder: &str, cx: &App) -> bool {
        let Some(top) = self.entries.iter().find(|e| e.id == folder).map(|e| e.top.clone()).filter(|t| !t.is_empty()) else { return false };
        Cloud::folder(&top, cx).is_some_and(|f| matches!(f.state, SyncState::Syncing { phase: Phase::FirstDownload, .. }))
    }

    /// The skeleton cards a folder page shows while its folder comes down: `count` cards of the
    /// page's own grid (`cols` across, `col_w` × `card_h`, `gap` apart) on rows of their own, one
    /// light sweeping across them in reading order (`first`: the cards before them, for the sweep).
    pub(crate) fn skeleton_cards(&self, count: usize, first: usize, cols: usize, col_w: f32, card_h: f32, gap: f32, window: &Window) -> Div {
        window.request_animation_frame();
        let t = SHIMMER.with(|s| s.elapsed().as_secs_f32());
        let cols = cols.max(1);
        let mut grid = div().flex_none().flex().flex_col();
        for row in 0..count.div_ceil(cols) {
            let mut line = div().h(px(card_h + gap)).pb(px(gap)).flex().gap(px(gap));
            for k in row * cols..((row + 1) * cols).min(count) {
                let lit = 0.5 + 0.5 * (std::f32::consts::TAU * (t * 0.6 - (first + k) as f32 * 0.12)).cos();
                line = line.child(div().w(px(col_w)).h(px(card_h)).flex_none().child(crate::folder_card::folder_skeleton(col_w, card_h, lit)));
            }
            grid = grid.child(line);
        }
        grid
    }

    /// The first folder, made on the device: added, synced to a new cloud folder, opened.
    pub(crate) fn new_cloud_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A name no folder in the cloud has: an empty folder of a cloud folder's name would join that one
        // instead of making a new one.
        let s = Cloud::status(cx);
        let taken = |n: &str| s.elsewhere.iter().any(|l| l.name == n) || s.folders.iter().any(|f| f.name == n);
        let base = tr("笔记", "Notes");
        let name = (1..).map(|i| if i == 1 { base.to_string() } else { format!("{base} ({i})") }).find(|n| !taken(n)).unwrap_or_default();
        let dir = super::super::default_place(&name, cx);
        if std::fs::create_dir_all(&dir).is_err() { return }
        self.add_download_folder(&dir, window, cx);
        let Some(key) = cx.global::<crate::shared_store::SharedStore>().folder_of_path(&dir) else { return };
        Cloud::set_folder(&key, true, cx);
        let row = crate::shared_store::top_row(&key);
        cx.defer_in(window, move |w, window, cx| { w.open_folder(&row, window, cx); });
    }
}
