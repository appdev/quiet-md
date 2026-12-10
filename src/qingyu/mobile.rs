use super::runtime;
use super::s3_form::S3Form;
use super::ui::QingYuDialog;
use super::QingYu;
use crate::app::Workspace;
use crate::design::{Button, color, icon};
use crate::phone::{Haptic, haptic};
use crate::settings::{self, Page, tr};
use fdl_core::app_url::Target;
use fdl_core::remote::qingyu::sync::KeyState;
use gpui::{prelude::FluentBuilder, *};

pub(super) const TARGET_FILE: &str = ".quiet/qingyu-target";

fn scan_hint() -> &'static str {
    tr("在电脑的「设置 › 同步 › 轻羽云」中点击「添加设备」，即可显示二维码。",
        "On your computer, go to Settings › Sync › QingYu Cloud and select Add Device to show the QR code.")
}

impl Workspace {
    fn finish_welcome(&mut self, cx: &mut Context<Self>) {
        if !settings::prefs().welcomed {
            let mut p = settings::prefs();
            p.welcomed = true;
            if let Err(e) = settings::save(&p) {
                self.show_toast_kind(crate::design::ToastTone::Error, &e.to_string(), cx);
            }
        }
        cx.notify();
    }

    /// 收到设备链接：App 内扫到的（`scanned`）直接登录，其余来路先停在确认页，等用户点「登录」。
    pub(crate) fn qy_accept_link(&mut self, code: String, scanned: bool, cx: &mut Context<Self>) {
        let view = QingYu::view(cx);
        if view.busy { return; }
        if view.connected() {
            self.show_toast_kind(crate::design::ToastTone::Info, tr("已经登录了轻羽云。要换账号，先在「设置 › 同步」退出登录。",
                "You’re already signed in to QingYu Cloud. To switch accounts, sign out in Settings › Sync first."), cx);
            return;
        }
        if settings::prefs().welcomed { self.open_settings(Page::Sync, cx); }
        if !scanned {
            self.qingyu.dialog = Some(QingYuDialog::Scan(Some(code)));
            cx.notify();
            return;
        }
        self.qy_redeem(code, cx);
    }

    fn qy_redeem(&mut self, code: String, cx: &mut Context<Self>) {
        if QingYu::view(cx).busy { return; }
        self.qingyu.dialog = Some(QingYuDialog::Scan(None));
        self.qingyu.auto_bind = true;
        runtime::redeem_link(code, self.window, cx);
        cx.notify();
    }

    pub(crate) fn qy_mobile_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = QingYu::view(cx).clone();
        if self.qingyu.discard && !view.busy {
            self.qingyu.discard = false;
            QingYu::dismiss_message(cx);
            if view.connected() { QingYu::logout(self.window, cx); }
            return;
        }
        if !view.ready || view.busy || !view.connected() { return; }
        if !settings::prefs().welcomed { self.qingyu.auto_bind = true; }
        if !view.key_unlocked {
            if self.qingyu.auto_bind && !matches!(self.qingyu.dialog, Some(QingYuDialog::Unlock { .. }))
                && let Some(key @ (KeyState::Locked | KeyState::New)) = view.key_state
            {
                self.open_qy_unlock(key == KeyState::New, window, cx);
            }
            return;
        }
        if matches!(self.qingyu.dialog, Some(QingYuDialog::Unlock { .. })) { self.qingyu.dialog = None; window.blur(cx); }
        if !std::mem::take(&mut self.qingyu.auto_bind) { return; }
        let folder = if let Some(folder) = view.folder {
            Some(folder.key)
        } else {
            let name = tr("轻羽笔记", "QingYu Notes");
            let tops = self.store.top_folders();
            let key = tops.iter().find(|(_, title, path, err)| {
                err.is_none() && match std::fs::read_to_string(path.join(TARGET_FILE)) {
                    Ok(marker) => view.target.as_deref() == Some(marker.as_str()),
                    Err(e) => e.kind() == std::io::ErrorKind::NotFound && (title == name || title == "QingYu Notes" || title == "轻羽笔记"),
                }
            })
                .map(|(key, ..)| key.clone()).or_else(|| self.make_mobile_folder(name, window, cx));
            if let Some(key) = &key && let Some(path) = self.store.top_path(key) {
                QingYu::bind_folder(key.clone(), self.folder_name(key), path, cx);
            }
            key
        };
        self.qingyu.dialog = None;
        self.finish_welcome(cx);
        if let Some(key) = folder { self.open_folder(&crate::shared_store::top_row(&key), window, cx); }
    }

    pub(super) fn qy_scan(&mut self, check_clipboard: bool, cx: &mut Context<Self>) {
        QingYu::dismiss_message(cx);
        let code = if check_clipboard {
            cx.read_from_clipboard().and_then(|item| item.text())
                .and_then(|link| match Target::parse(link.trim()) { Ok(Target::QingYuLink { code }) => Some(code), _ => None })
        } else { None };
        // Android 直接进扫码页，取消就回到原来的页面；扫到的链接经深链回来再显示进度（qy_accept_link）
        #[cfg(target_os = "android")]
        if code.is_none() { crate::android::scan_qingyu(scan_hint()); return; }
        self.qingyu.dialog = Some(QingYuDialog::Scan(code));
        cx.notify();
    }

    pub(crate) fn qy_choices(&self, in_settings: bool, cx: &mut Context<Self>) -> Div {
        let busy = QingYu::view(cx).busy;
        let login_title = tr("登录轻羽云", "Sign in to QingYu Cloud");
        let scan_title = tr("扫码登录", "Scan to sign in");
        let s3_title = tr("使用自定义 S3", "Use custom S3");
        let login = cx.listener(|w, _, window, cx| { haptic(Haptic::Light); QingYu::dismiss_message(cx); w.open_qy_login("", window, cx); });
        let scan = cx.listener(|w, _, _, cx| { haptic(Haptic::Light); w.qy_scan(true, cx); });
        let s3 = cx.listener(|w, _, _, cx| {
            haptic(Haptic::Light);
            QingYu::dismiss_message(cx);
            w.qingyu.dialog = Some(QingYuDialog::S3(S3Form::new(cx)));
            cx.notify();
        });
        if in_settings {
            use crate::design::mobile::{ListRow, tone};
            let row = |id, glyph, title, color| ListRow::new(id).icon(glyph, color).title(title).chevron()
                .when(busy, |r| r.passive().opacity(0.5));
            return settings::phone_group("qy-sync-choices", None, None, vec![
                row("qy-sync-login", "cloud", login_title, Some(tone::accent())).strong().when(!busy, |r| r.on_click(login)),
                row("qy-sync-scan", "qr-code", scan_title, None).when(!busy, |r| r.on_click(scan)),
                row("qy-sync-s3", "server", s3_title, None).when(!busy, |r| r.on_click(s3)),
            ]);
        }
        let option = |id, glyph, label, primary| {
            let (bg, fg) = if primary { (color::foreground(), color::background()) } else { (color::background(), color::foreground()) };
            div().id(id).w_full().h(px(52.)).flex_none().rounded(px(14.)).flex().items_center().justify_center().gap(px(10.))
                .bg(bg).text_color(fg).text_size(px(17.)).font_weight(FontWeight::SEMIBOLD)
                .when(!primary, |d| d.border_1().border_color(color::border()).shadow(crate::design::shadow::frame()))
                .when(busy, |d| d.opacity(0.5)).when(!busy, |d| d.active(|s| s.opacity(0.6)).cursor_pointer())
                .child(icon(glyph, 20., fg)).child(label)
        };
        div().w_full().flex().flex_col().gap(px(12.))
            .child(option("qy-welcome-login", "cloud", login_title, true).when(!busy, |d| d.on_click(login)))
            .child(option("qy-welcome-scan", "qr-code", scan_title, false).when(!busy, |d| d.on_click(scan)))
            .child(option("qy-welcome-s3", "server", s3_title, false).when(!busy, |d| d.on_click(s3)))
    }

    /// 扫码登录这一步：外部送来的设备码先确认；失败了说清原因、重新扫；iOS 没有 App 内扫码，说明怎么用系统相机。
    pub(super) fn qy_scan_form(&self, col: Div, top: f32, code: Option<String>, v: &super::View, cx: &mut Context<Self>) -> Div {
        if let Some(code) = code {
            return col.child(Self::qy_center(top, icon("qr-code", 40., color::muted_foreground()).into_any_element(),
                    tr("用这个设备码登录？", "Sign in with this device code?"),
                    Some(tr("只有刚扫了你自己电脑上的二维码时才继续。", "Continue only if you just scanned the QR code on your own computer.").into()))
                    .child(div().w_full().pt(px(12.)).flex().flex_col().gap(px(10.))
                        .child(Button::primary("qy-use-link").label(tr("登录", "Sign in"))
                            .on_click(cx.listener(move |w, _, _, cx| w.qy_redeem(code.clone(), cx))))
                        .when(cfg!(target_os = "android"), |d| d.child(Button::outline("qy-scan-camera-instead").label(tr("打开相机扫码", "Scan with Camera"))
                            .on_click(cx.listener(|w, _, _, cx| { haptic(Haptic::Light); w.qy_scan(false, cx); }))))))
                .child(super::flow::terms());
        }
        if v.error.is_some() {
            return col.child(Self::qy_center(top, icon("cloud-slash", 40., color::muted_foreground()).into_any_element(),
                tr("没能登录", "Couldn’t sign in"), v.error.clone())
                .child(div().w_full().pt(px(12.)).flex().flex_col()
                    .child(Button::primary("qy-rescan").label(tr("重新扫码", "Scan again"))
                        .on_click(cx.listener(|w, _, _, cx| { haptic(Haptic::Light); w.qy_scan(false, cx); })))));
        }
        col.child(Self::qy_center(top, icon("qr-code", 40., color::muted_foreground()).into_any_element(),
            tr("扫电脑上的二维码", "Scan the code on your computer"), Some(scan_hint().into()))
            .when(cfg!(target_os = "ios"), |d| d.child(div().text_size(px(15.)).text_color(color::muted_foreground())
                .child(tr("用系统相机扫电脑上的二维码", "Scan the computer’s QR code with the system Camera.")))
                .child(div().w_full().pt(px(12.)).flex().flex_col().child(Button::outline("qy-paste-link")
                    .label(tr("从剪贴板粘贴链接", "Paste link from clipboard"))
                    .on_click(cx.listener(|w, _, _, cx| { haptic(Haptic::Light); w.qy_scan(true, cx); })))))
            .when(cfg!(target_os = "android"), |d| d.child(div().w_full().pt(px(12.)).flex().flex_col().child(Button::primary("qy-open-camera")
                .label(tr("打开相机", "Open Camera"))
                .on_click(cx.listener(|w, _, _, cx| { haptic(Haptic::Light); w.qy_scan(false, cx); }))))))
    }

    /// 欢迎页的表单：正在走的那一步，已登录时的密钥和退出，否则三个选项。
    fn qy_welcome_form(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if let Some(form) = self.qy_flow_form(true, window, cx) { return form }
        let v = QingYu::view(cx).clone();
        let col = div().w_full().flex().flex_col().gap(px(12.));
        if v.connected() {
            return col.child(self.qy_key_card(&v, cx))
                .child(Button::outline("qy-welcome-logout").label(tr("退出登录", "Sign out")).disabled(v.busy)
                    .on_click(cx.listener(|w, _, _, cx| QingYu::logout(w.window, cx))));
        }
        col.child(self.qy_choices(false, cx))
    }

    pub(crate) fn render_qy_welcome(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let insets = window.insets();
        let keyboard = f32::from(insets.ime.bottom);
        let w = (f32::from(window.viewport_size().width) - 48.).clamp(1., 380.);
        let view = QingYu::view(cx).clone();
        let base = div().id("qy-welcome").size_full().bg(color::background()).occlude()
            .font_family(crate::theme::ui_family()).text_color(color::foreground());
        if !view.ready { return base.into_any_element(); }
        let form = self.qingyu.dialog.is_some() || view.connected();
        let cover = div().flex().flex_col().items_center().child(img(settings::about_icon()).size(px(88.)).flex_none())
            .child(div().pt(px(20.)).text_size(px(34.)).line_height(px(41.)).font_weight(FontWeight::BOLD).child(crate::settings::app_name()))
            .child(div().pt(px(8.)).text_center().text_size(px(17.)).line_height(px(24.)).text_color(color::muted_foreground())
                .child(crate::ui::ui_para(tr("用轻羽云在手机和电脑之间同步笔记，端到端加密，也能和轻羽 App 互通。",
                    "Sync notes between your phone and computer with QingYu Cloud, end-to-end encrypted and shared with the QingYu app."))));
        base.pt(insets.safe_area.top).pb(px(f32::from(insets.safe_area.bottom).max(16.).max(keyboard) + 8.))
            .px(px(24.)).flex().flex_col().items_center()
            .when(!form, |d| d.child(div().flex_1().min_h(px(24.))).child(cover.w(px(w)))
                .child(if self.phone(window) { div().flex_1().min_h(px(32.)) } else { div().h(px(40.)).flex_none() }))
            .child(div().id("qy-welcome-scroll").w(px(w)).min_h_0().overflow_y_scroll()
                .when(form, |d| d.flex_1())
                .child(self.qy_welcome_form(window, cx)))
            // 「不登录使用」只在三个选项的页面出现
            .when(!form, |d| d.child(div().id("qy-skip").mt(px(12.)).h(px(44.)).px(px(16.)).flex().items_center()
                .cursor_pointer().active(|s| s.opacity(0.5)).text_size(px(15.)).text_color(color::muted_foreground())
                .child(tr("不登录使用", "Continue without signing in"))
                .on_click(cx.listener(|w, _, window, cx| {
                    haptic(Haptic::Light);
                    w.qingyu.dialog = None;
                    w.qingyu.auto_bind = false;
                    window.blur(cx);
                    w.finish_welcome(cx);
                    w.show_toast_kind(crate::design::ToastTone::Info, tr("先在本机写着，想同步时到「设置 › 同步」登录轻羽云。",
                        "Notes stay on this device for now. Sign in to QingYu Cloud any time in Settings › Sync."), cx);
                }))))
            .into_any_element()
    }
}
