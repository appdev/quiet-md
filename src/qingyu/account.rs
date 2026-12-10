//! Native signup and password recovery for QingYu Cloud.

use super::{AccountHttp, QingYu, account_api, ui::QingYuDialog};
use crate::app::Workspace;
use crate::design::{Button, Field, Notice, Spinner, color, geo};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use fdl_core::remote::qingyu::api::{ApiClient, ApiError};
use gpui::{prelude::FluentBuilder, *};
use std::time::{Duration, Instant};

pub struct AccountForm {
    email: Entity<TextField>,
    password: Entity<TextField>,
    confirm: Entity<TextField>,
    code: Option<Entity<TextField>>,
    domains: Vec<String>,
    domain: usize,
    resend_at: Option<Instant>,
    busy: bool,
    error: Option<String>,
}

fn email_address(text: &str) -> Option<String> {
    let text = text.trim();
    let (name, domain) = text.split_once('@')?;
    (!name.is_empty() && domain.contains('.') && !domain.contains('@') && !text.chars().any(char::is_whitespace))
        .then(|| text.to_string())
}

fn signup_email(prefix: &str, domain: &str) -> Option<String> {
    let prefix = prefix.trim();
    (!prefix.is_empty() && !prefix.contains('@') && !prefix.chars().any(char::is_whitespace))
        .then(|| format!("{prefix}@{domain}"))
}

pub(super) fn field(id: &'static str, label: &'static str, input: &Entity<TextField>, window: &Window, cx: &App) -> Div {
    div().flex().flex_col().gap(px(4.))
        .child(div().text_size(px(geo().text_xs)).text_color(color::muted_foreground()).child(label))
        .child(Field::new(id).focused(input.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(input.clone())))
}

impl Workspace {
    pub(super) fn open_qy_account(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        let email = cx.new(|cx| {
            let mut f = TextField::new(if reset { "name@example.com" } else { tr("邮箱前缀", "Email name") }, cx);
            f.max_len = Some(254);
            f
        });
        let password = cx.new(|cx| TextField::password(tr("至少 8 个字符，包含字母", "At least 8 characters and a letter"), cx));
        let confirm = cx.new(|cx| TextField::password(tr("再次输入密码", "Enter the password again"), cx));
        let code = reset.then(|| cx.new(|cx| {
            let mut f = TextField::new(tr("6 位验证码", "6-digit code"), cx);
            f.digits = true;
            f.max_len = Some(6);
            f
        }));
        if !reset {
            cx.subscribe(&email, |w, input, event: &TextFieldEvent, cx| {
                if *event != TextFieldEvent::Changed { return }
                let Some(QingYuDialog::Account(form)) = &mut w.qingyu.dialog else { return };
                let text = input.read(cx).text.trim();
                let Some((prefix, suffix)) = text.split_once('@') else { return };
                let Some(domain) = form.domains.iter().position(|d| d.eq_ignore_ascii_case(suffix)) else { return };
                let prefix = prefix.to_string();
                form.domain = domain;
                form.error = None;
                input.update(cx, |f, cx| f.set_text(&prefix, cx));
                cx.notify();
            }).detach();
        }
        for input in [&email, &password, &confirm].into_iter().chain(code.iter()) {
            cx.subscribe_in(input, window, |w, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => w.submit_qy_account(window, cx),
                TextFieldEvent::Cancel => { w.qy_flow_back(window, cx); }
                _ => {}
            }).detach();
        }
        self.qingyu.dialog = Some(QingYuDialog::Account(AccountForm {
            email, password, confirm, code, domains: vec![], domain: 0, resend_at: None, busy: false, error: None,
        }));
        if !reset { self.load_qy_signup_domains(window, cx); }
        cx.notify();
    }

    fn load_qy_signup_domains(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(QingYuDialog::Account(form)) = &mut self.qingyu.dialog else { return };
        form.busy = true;
        self.qy_account_request(window, cx, |api| api.signup_email_domains(), |w, result, _, cx| {
            let Some(QingYuDialog::Account(form)) = &mut w.qingyu.dialog else { return };
            form.domains = result.unwrap_or_default();
            form.busy = false;
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn close_qy_account(&mut self, cx: &mut Context<Self>) {
        self.pref_menu = None;
        self.qingyu.dialog = None;
        cx.notify();
    }

    fn qy_account_request<T: Send + 'static>(
        &self, window: &mut Window, cx: &mut Context<Self>,
        request: impl FnOnce(ApiClient<AccountHttp>) -> Result<T, ApiError> + Send + 'static,
        done: impl FnOnce(&mut Workspace, Result<T, ApiError>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(QingYuDialog::Account(form)) = &self.qingyu.dialog else { return };
        let id = form.email.entity_id();
        let task = cx.background_spawn(async move { request(account_api(None)) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                // The request belongs to this instance of the form.
                if matches!(&w.qingyu.dialog, Some(QingYuDialog::Account(f)) if f.email.entity_id() == id) {
                    done(w, result, window, cx);
                }
            });
        }).detach();
    }

    fn send_qy_reset_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(QingYuDialog::Account(form)) = &mut self.qingyu.dialog else { return };
        if form.code.is_none() || form.busy || form.resend_at.is_some_and(|at| Instant::now() < at) { return }
        let Some(email) = email_address(&form.email.read(cx).text) else {
            form.error = Some(tr("请输入有效的邮箱地址。", "Enter a valid email address.").into());
            cx.notify();
            return;
        };
        form.busy = true;
        form.error = None;
        form.resend_at = None;
        self.qy_account_request(window, cx, move |api| api.send_password_reset_code(&email), |w, result, window, cx| {
            let Some(QingYuDialog::Account(form)) = &mut w.qingyu.dialog else { return };
            form.busy = false;
            match result {
                Ok(()) => {
                    let wait = Duration::from_secs(60);
                    form.resend_at = Some(Instant::now() + wait);
                    if let Some(code) = &form.code { window.focus(&code.focus_handle(cx), cx); }
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }).detach();
                }
                Err(error) => form.error = Some(error.to_string()),
            }
            cx.notify();
        });
        cx.notify();
    }

    fn submit_qy_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(QingYuDialog::Account(form)) = &mut self.qingyu.dialog else { return };
        if form.busy { return }
        let reset = form.code.is_some();
        let text = &form.email.read(cx).text;
        let email = if reset { email_address(text) } else { form.domains.get(form.domain).and_then(|domain| signup_email(text, domain)) };
        let Some(email) = email else {
            form.error = Some(if reset { tr("请输入有效的邮箱地址。", "Enter a valid email address.") } else {
                tr("请输入邮箱前缀，并选择后缀。", "Enter the email name and select its domain.")
            }.into());
            cx.notify();
            return;
        };
        let code = form.code.as_ref().map(|f| f.read(cx).text.clone());
        let password = form.password.read(cx).text.clone();
        let error = if code.as_ref().is_some_and(|c| c.len() != 6 || !c.bytes().all(|b| b.is_ascii_digit())) {
            Some(tr("请输入邮件里的 6 位验证码。", "Enter the 6-digit code from the email."))
        } else if password.chars().count() < 8 || password.len() > 1024 || !password.chars().any(char::is_alphabetic) || password.contains('\0') {
            Some(tr("密码需至少 8 个字符，包含字母，且不超过 1024 字节。", "Use at least 8 characters and a letter, with a maximum of 1024 bytes."))
        } else if password != form.confirm.read(cx).text {
            Some(tr("两次输入的密码不一致。", "The passwords do not match."))
        } else { None };
        if let Some(error) = error {
            form.error = Some(error.into());
            cx.notify();
            return;
        }
        form.busy = true;
        form.error = None;
        self.pref_menu = None;
        let address = email.clone();
        self.qy_account_request(window, cx, move |api| match code {
            Some(code) => api.reset_password(&address, &code, &password),
            None => api.signup(&address, &password),
        }, move |w, result, window, cx| {
            match result {
                Ok(()) => {
                    let mut view = QingYu::view(cx).clone();
                    view.error = None;
                    view.notice = Some(if reset {
                        tr("密码已重设，请用新密码登录。", "Password reset. Sign in with your new password.")
                    } else {
                        tr("账号已注册，请登录。", "Account created. Sign in to continue.")
                    }.into());
                    QingYu::set(cx, view);
                    w.open_qy_login(&email, window, cx);
                }
                Err(error) => if let Some(QingYuDialog::Account(form)) = &mut w.qingyu.dialog {
                    form.busy = false;
                    form.error = Some(error.to_string());
                    cx.notify();
                },
            }
        });
        cx.notify();
    }

    /// 注册或找回密码这一步，在设置页里（`flow.rs`）。
    pub(super) fn render_qy_account(&self, form: &AccountForm, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let reset = form.code.is_some();
        let busy = form.busy;
        let cooldown = form.resend_at.is_some_and(|at| Instant::now() < at);
        let phone = self.settings_phone.get() || cfg!(mobile);
        let domain_w = if phone { 132. } else { 158. };
        let mut email_row = div().flex_none().flex().items_end().gap(px(8.))
            .child(field("qy-account-email", tr("邮箱", "Email"), &form.email, window, cx).flex_1().min_w_0());
        if !reset {
            email_row = if form.domains.is_empty() {
                email_row.child(Button::outline("qy-account-retry-domains").w(px(domain_w))
                    .label(if busy { tr("正在加载后缀…", "Loading domains…") } else { tr("重试加载后缀", "Retry loading domains") })
                    .disabled(busy).on_click(cx.listener(|w, _, window, cx| w.load_qy_signup_domains(window, cx))))
            } else {
                let picker = self.select("qy-account-domain", form.domains.iter().map(|d| format!("@{d}")).collect(), form.domain, |w, i, cx| {
                    if let Some(QingYuDialog::Account(form)) = &mut w.qingyu.dialog {
                        form.domain = i;
                        form.error = None;
                        cx.notify();
                    }
                }, cx);
                email_row.child(if phone {
                    div().h(px(44.)).px(px(8.)).flex().items_center().child(picker)
                } else {
                    div().w(px(domain_w)).child(picker)
                })
            };
        }
        let title = if reset { tr("找回轻羽账号密码", "Reset your QingYu password") } else { tr("注册轻羽账号", "Create a QingYu account") };
        let fields = div().id("qy-account-fields")
                .flex().flex_col().gap(px(10.))
                .child(email_row)
                .when_some(form.code.as_ref(), |d, code| d.child(div().flex_none().flex().items_end().gap(px(8.))
                    .child(field("qy-account-code", tr("邮箱验证码", "Email code"), code, window, cx).flex_1().min_w_0())
                    .child(Button::outline("qy-account-send-code").label(if cooldown { tr("暂不可重发", "Resend shortly") } else { tr("发送验证码", "Send code") })
                        .disabled(busy || cooldown).on_click(cx.listener(|w, _, window, cx| w.send_qy_reset_code(window, cx))))))
                .when(form.resend_at.is_some(), |d| d.child(Notice::new(tr("如果该邮箱已注册，请查收验证码邮件。", "If the address is registered, check your email for a code.")).plain()))
                .child(field("qy-account-password", if reset { tr("新密码", "New password") } else { tr("密码", "Password") }, &form.password, window, cx).flex_none())
                .child(field("qy-account-confirm", tr("确认密码", "Confirm password"), &form.confirm, window, cx).flex_none())
                .children(form.error.clone().map(Notice::new));
        let submit = Button::primary("qy-account-submit").label(if reset { tr("重设密码", "Reset password") } else { tr("注册账号", "Create account") })
            .disabled(busy || !reset && form.domains.is_empty()).on_click(cx.listener(|w, _, window, cx| w.submit_qy_account(window, cx)));
        let actions = if phone {
            div().flex().flex_col().gap(px(8.))
                .when(busy, |d| d.child(div().flex().justify_center().child(Spinner::new(16.).id("qy-account-busy"))))
                .child(submit.w_full())
        } else {
            div().flex().justify_end().items_center().gap(px(8.))
                .when(busy, |d| d.child(Spinner::new(16.).id("qy-account-busy")))
                .child(Button::outline("qy-account-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| w.close_qy_account(cx))))
                .child(submit)
        };
        div().w_full().flex().flex_col().gap(px(12.)).child(title)
            .child(div().text_color(color::muted_foreground()).child(if reset { tr("获取邮箱验证码后，设置一个新密码。", "Request a code by email, then choose a new password.") } else {
                tr("请使用能接收邮件的邮箱注册，便于找回密码。", "Use an email address you can access for password recovery.")
            }))
            .child(fields).child(actions).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn signup_uses_the_selected_suffix_and_recovery_uses_the_complete_address() {
        assert_eq!(signup_email(" note.user ", "outlook.com").as_deref(), Some("note.user@outlook.com"));
        assert_eq!(signup_email("note.user@qq.com", "outlook.com"), None);
        assert_eq!(signup_email(" ", "outlook.com"), None);
        assert_eq!(email_address(" note.user@qq.com ").as_deref(), Some("note.user@qq.com"));
    }
}
