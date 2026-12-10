//! 移动端「设置 › 同步」里登录、注册、解锁密钥这几步：在页面里一步步走，页面标题换成这一步的
//! 名字，顶栏的返回退回上一步。手机首次打开的欢迎页也用同一套表单。桌面端仍走弹窗（`ui.rs`）。

use super::QingYu;
use super::account::field;
use super::ui::QingYuDialog;
use crate::app::Workspace;
use crate::design::{Button, Notice, Spinner, color, icon};
use crate::phone::{Haptic, haptic};
use crate::settings::{self, tr};
use gpui::{prelude::FluentBuilder, *};

pub(super) fn terms() -> Div {
    let link = |id: &'static str, label: &'static str, url: &'static str| {
        div().id(id).cursor_pointer().text_color(color::foreground()).child(label)
            .on_click(move |_, _, cx| cx.open_url(url))
    };
    div().flex().flex_wrap().justify_center().pt(px(20.))
        .when(!matches!(settings::lang(), settings::Lang::Zh | settings::Lang::ZhTw | settings::Lang::Ja), |d| d.gap_x(px(4.)))
        .text_size(px(12.)).line_height(px(17.)).text_color(color::muted_foreground())
        .child(tr("继续即表示你同意", "By continuing you agree to the"))
        .child(link("qy-terms", tr("服务条款", "Terms of Service"), "https://qynotes.com/terms/"))
        .child(tr("和", "and"))
        .child(link("qy-privacy", tr("隐私政策", "Privacy Policy"), "https://qynotes.com/privacy/"))
}

impl Workspace {
    /// 正在走的那一步的标题；没在走时为 None。仅移动端在设置页内切换页面，桌面端用弹窗。
    pub(crate) fn qy_flow_title(&self) -> Option<&'static str> {
        #[cfg(not(mobile))]
        { return None; }
        #[cfg(mobile)]
        Some(match self.qingyu.dialog.as_ref()? {
            QingYuDialog::Login { .. } | QingYuDialog::Account(_) => tr("登录轻羽云", "Sign in to QingYu Cloud"),
            QingYuDialog::Unlock { .. } => tr("数据仓库密钥", "Vault password"),
            QingYuDialog::Scan(_) => tr("扫码登录", "Scan to sign in"),
            QingYuDialog::S3(_) => tr("自定义 S3", "Custom S3"),
            _ => return None,
        })
    }

    /// 退回上一步（关掉打开的下拉、弹窗或正在走的那一步）；什么都没开时返回 false，交给页面自己的返回。
    pub(crate) fn qy_flow_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.pref_menu.take().is_some() { cx.notify(); return true; }
        if self.qingyu.dialog.is_none() { return false; }
        if QingYu::view(cx).busy {
            // 解锁和注册不能中途取消；手机上的登录、扫码、连接存储可以，结果回来后丢掉
            if matches!(self.qingyu.dialog, Some(QingYuDialog::Unlock { .. } | QingYuDialog::Account(_))) { return true; }
            #[cfg(mobile)]
            { self.qingyu.discard = true; }
        }
        QingYu::dismiss_message(cx);
        self.qingyu.dialog = None;
        #[cfg(mobile)]
        { self.qingyu.auto_bind = false; }
        #[cfg(mobile)]
        window.blur(cx);
        #[cfg(not(mobile))]
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    /// 欢迎页自带的导航栏：高 44，左上角「‹ 返回」，标题居中。
    pub(super) fn qy_nav(&self, title: &'static str, cx: &mut Context<Self>) -> Div {
        div().relative().w_full().h(px(44.)).flex_none().flex().items_center()
            .child(div().absolute().inset_0().flex().items_center().justify_center()
                .text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().id("qy-back").h(px(44.)).pr(px(12.)).flex().items_center().gap(px(2.)).cursor_pointer()
                .active(|s| s.opacity(0.5)).text_size(px(17.)).text_color(color::foreground())
                .child(icon("chevron-left", 20., color::foreground())).child(tr("返回", "Back"))
                .on_click(cx.listener(|w, _, window, cx| { haptic(Haptic::Light); w.qy_flow_back(window, cx); })))
    }

    /// 页面中部的一块：图标或转圈、一行标题、一句说明，下面接按钮。
    pub(super) fn qy_center(top: f32, mark: AnyElement, title: &'static str, detail: Option<String>) -> Div {
        div().w_full().pt(px(top)).flex().flex_col().items_center().gap(px(12.)).text_center()
            .child(mark)
            .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .children(detail.map(|d| div().max_w(px(320.)).text_size(px(15.)).line_height(px(21.)).text_color(color::muted_foreground()).child(d)))
    }

    /// 正在走的那一步的表单；没在走时为 None。`nav`：欢迎页自带导航栏，设置页已有返回和标题，不再叠一层。
    pub(crate) fn qy_flow_form(&self, nav: bool, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let title = self.qy_flow_title()?;
        let v = QingYu::view(cx).clone();
        let dialog = self.qingyu.dialog.as_ref();
        // 中部内容离顶上约屏幕高度的五分之一；设置页里没有导航栏，往上提一些
        let top = (f32::from(window.viewport_size().height) * 0.2).round();
        let top = if nav { top } else { (top * 0.5).round() };
        let col = div().w_full().max_w(px(420.)).flex().flex_col().gap(px(12.)).when(nav, |d| d.child(self.qy_nav(title, cx)));

        // 登录中：转圈和一句话放在中部，下面「取消」（解锁、注册不能取消）
        if v.busy && !matches!(dialog, Some(QingYuDialog::Account(_))) {
            #[cfg(mobile)]
            let (text, cancel) = match dialog {
                Some(QingYuDialog::S3(_)) => (tr("正在连接你的存储…", "Connecting to your storage…"), true),
                Some(QingYuDialog::Unlock { .. }) => (tr("正在解锁…", "Unlocking…"), false),
                _ => (tr("正在登录轻羽云…", "Signing in to QingYu Cloud…"), true),
            };
            #[cfg(not(mobile))]
            let (text, cancel) = if matches!(dialog, Some(QingYuDialog::Unlock { .. })) { (tr("正在解锁…", "Unlocking…"), false) } else { (tr("正在登录轻羽云…", "Signing in to QingYu Cloud…"), false) };
            return Some(col.child(Self::qy_center(top, Spinner::new(24.).id("qy-flow-busy").into_any_element(), text, None)
                .when(cancel, |d| d.child(div().id("qy-cancel").mt(px(8.)).h(px(44.)).px(px(16.)).flex().items_center()
                    .cursor_pointer().active(|s| s.opacity(0.5)).text_size(px(17.)).text_color(color::foreground())
                    .child(tr("取消", "Cancel"))
                    .on_click(cx.listener(|w, _, window, cx| { haptic(Haptic::Light); w.qy_flow_back(window, cx); }))))));
        }

        Some(match dialog? {
            QingYuDialog::Login { email, password, error } => col
                .child(field("qy-flow-email", tr("邮箱", "Email"), email, window, cx))
                .child(field("qy-flow-password", tr("密码", "Password"), password, window, cx))
                .children(error.clone().or(v.error.clone()).map(Notice::new))
                .child(Button::primary("qy-flow-submit").label(tr("登录", "Sign in"))
                    .on_click(cx.listener(|w, _, _, cx| w.submit_qy_login(cx))))
                .child(div().flex().flex_wrap().justify_center().gap(px(8.))
                    .child(Button::ghost("qy-flow-register").label(tr("注册账号", "Create account"))
                        .on_click(cx.listener(|w, _, window, cx| w.open_qy_account(false, window, cx))))
                    .child(Button::ghost("qy-flow-reset").label(tr("找回密码", "Reset password"))
                        .on_click(cx.listener(|w, _, window, cx| w.open_qy_account(true, window, cx)))))
                .child(terms()),
            QingYuDialog::Account(form) => col.child(self.render_qy_account(form, window, cx)).child(terms()),
            QingYuDialog::Unlock { password, confirm, is_new, error } => col
                .when_some(v.profile.as_ref(), |d, p| d.child(div().text_color(color::muted_foreground()).child(p.email.clone())))
                .child(div().text_color(color::muted_foreground()).child(if *is_new {
                    tr("用于端到端加密云端笔记。请牢记此密钥，丢失后无法找回云端密文。", "Used to end-to-end encrypt your cloud vault. Remember this password; it cannot be recovered.")
                } else if v.bucket.is_some() {
                    tr("输入这个 S3 仓库的加密密钥。", "Enter the encryption key for this S3 vault.")
                } else {
                    tr("输入在轻羽 App 中设置的数据仓库密钥以解密并同步同一份笔记库。", "Enter the vault password set in QingYu to decrypt and sync the same vault.")
                }))
                .child(field("qy-flow-key", if *is_new { tr("设置数据仓库密钥", "Set vault password") } else { tr("输入数据仓库密钥", "Enter vault password") }, password, window, cx))
                .when_some(confirm.as_ref(), |d, f| d.child(field("qy-flow-key-confirm", tr("确认密码", "Confirm password"), f, window, cx)))
                .children(error.clone().or(v.error.clone()).map(Notice::new))
                .child(Button::primary("qy-unlock-ok").label(if *is_new { tr("保存并解锁", "Save & Unlock") } else { tr("解锁", "Unlock") })
                    .relative().children(crate::devtools::anchor_probe("qy-unlock-ok"))
                    .on_click(cx.listener(|w, _, _, cx| w.submit_qy_unlock(cx)))),
            #[cfg(mobile)]
            QingYuDialog::Scan(code) => self.qy_scan_form(col, top, code.clone(), &v, cx),
            #[cfg(mobile)]
            QingYuDialog::S3(form) => col.child(form.render(&v, window, cx)),
            _ => return None,
        })
    }
}
