//! 轻羽云同步在「设置 › 同步」中的区块与弹窗（桌面端登录、注册、密钥、激活码、添加设备均走弹窗；移动端登录/注册/密钥走页面内流程 `flow.rs`）。

use super::{QingYu, SyncPhase, View};
use crate::app::Workspace;
use crate::design::{
    Avatar, Button, ButtonSize, Card, Dialog, Field, Item, Notice, Progress, Separator,
    Spinner, color, geo, icon, scrim,
};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::{group, tr};
use crate::ui::TipExt;
use fdl_core::remote::qingyu::model::{API_ORIGIN, KeyState};
use gpui::prelude::FluentBuilder;
use gpui::*;
#[cfg(not(any(target_family = "wasm", mobile)))]
use std::time::Duration;
#[cfg(not(target_family = "wasm"))]
use web_time::Instant;

pub struct State {
    #[cfg(not(target_family = "wasm"))]
    pub tab: Option<SyncTab>,
    #[cfg(not(target_family = "wasm"))]
    pub(super) s3_form: Option<super::s3_form::S3Form>,
    pub dialog: Option<QingYuDialog>,
    #[cfg(mobile)]
    pub(super) auto_bind: bool,
    /// 登录中点了「取消」：请求回来后丢掉结果（已登录就退出）。
    #[cfg(mobile)]
    pub(super) discard: bool,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SyncTab { QingYu, CustomS3 }

impl Workspace {
    /// 绑定了轻羽云的顶层文件夹 `top` 旁的小标记，和 Quiet 云同步的标记一个样子：同步中转一个 12pt
    /// 的细圈，出错时一个琥珀色圆点（点它打开「设置 › 同步」），平时什么都不显示。`slot` 是点击区边长。
    pub(crate) fn qingyu_mark(&self, top: &str, slot: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = QingYu::view(cx);
        if v.folder.as_ref()?.key != top { return None }
        let custom_s3 = v.bucket.is_some();
        let id = SharedString::from(format!("qy-mark-{top}"));
        let base = || div().id(id.clone()).size(px(slot)).flex_none().flex().items_center().justify_center();
        Some(match &v.sync {
            SyncPhase::Syncing => base().child(Spinner::new(12.).id(SharedString::from(format!("{id}-spin"))))
                .tip(if custom_s3 { tr("正在与自定义 S3 同步…", "Syncing with custom S3…") }
                    else { tr("正在与轻羽云同步…", "Syncing with QingYu Cloud…") }, None).into_any_element(),
            SyncPhase::Error(_) => base().cursor_pointer().rounded(px(5.)).hover(|s| s.bg(crate::theme::Theme::sidebar_hover()))
                .child(crate::design::StatusDot::new().size(px(7.)))
                .tip(if custom_s3 { tr("自定义 S3 同步出错，点按查看", "Custom S3 sync failed. Click for details.") }
                    else { tr("轻羽云同步出错，点按查看", "QingYu sync failed. Click for details.") }, None)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |w, _, _, cx| {
                    cx.stop_propagation();
                    #[cfg(not(target_family = "wasm"))]
                    { w.qingyu.tab = Some(if custom_s3 { SyncTab::CustomS3 } else { SyncTab::QingYu }); }
                    w.open_settings(crate::settings::Page::Sync, cx);
                }))
                .into_any_element(),
            _ => {
                #[cfg(not(target_family = "wasm"))]
                if !v.conflicts.is_empty() {
                    let count = v.conflicts.len();
                    return Some(base().cursor_pointer().rounded(px(5.)).hover(|s| s.bg(crate::theme::Theme::sidebar_hover()))
                        .child(crate::design::StatusDot::new().size(px(7.)))
                        .tip(&crate::localized_format!("有 {} 处同步冲突待处理，点按查看", "{} sync conflicts to review. Click for details.", count), None)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |w, _, _, cx| {
                            cx.stop_propagation();
                            w.qingyu.tab = Some(if custom_s3 { SyncTab::CustomS3 } else { SyncTab::QingYu });
                            w.open_settings(crate::settings::Page::Sync, cx);
                        }))
                        .into_any_element());
                }
                return None;
            }
        })
    }
}

impl Default for State {
    fn default() -> Self {
        Self { #[cfg(not(target_family = "wasm"))] tab: None, #[cfg(not(target_family = "wasm"))] s3_form: None,
            dialog: None, #[cfg(mobile)] auto_bind: false, #[cfg(mobile)] discard: false }
    }
}

pub enum QingYuDialog {
    #[cfg(not(target_family = "wasm"))]
    Account(super::account::AccountForm),
    Login {
        email: Entity<TextField>,
        password: Entity<TextField>,
        error: Option<String>,
    },
    Unlock {
        password: Entity<TextField>,
        confirm: Option<Entity<TextField>>,
        is_new: bool,
        error: Option<String>,
    },
    #[cfg(not(target_family = "wasm"))]
    Redeem {
        code: Entity<TextField>,
        error: Option<String>,
    },
    #[cfg(not(target_family = "wasm"))]
    #[cfg_attr(mobile, allow(dead_code))]
    DeviceLink {
        _ticker: Task<()>,
    },
    #[cfg(target_family = "wasm")]
    ServerDeviceCode(Entity<TextField>),
    #[cfg(target_family = "wasm")]
    BindServer,
    #[cfg(mobile)]
    S3(super::s3_form::S3Form),
    #[cfg(mobile)]
    Scan(Option<String>),
}

fn fmt_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

impl Workspace {
    pub(crate) fn qingyu_tab_body(&self, cx: &mut Context<Self>) -> Div {
        let v = QingYu::view(cx).clone();
        let g = geo();
        let mut col = div().w_full().flex().flex_col().gap(px(g.section_gap));
        if v.bucket.is_some() {
            return col.child(Notice::new(tr("请先在「自定义 S3 服务器」断开连接，再登录轻羽云。", "Disconnect on the Custom S3 Server tab before signing in to QingYu Cloud.")));
        }

        if let Some(ref err) = v.error {
            col = col.child(
                Notice::new(err.clone()).action(
                    Button::outline("qy-dismiss-err")
                        .sized(ButtonSize::Sm)
                        .label(tr("知道了", "OK"))
                        .on_click(cx.listener(|_, _, _, cx| QingYu::dismiss_message(cx))),
                ),
            );
        }
        if let Some(ref msg) = v.notice {
            col = col.child(
                Notice::new(msg.clone()).plain().action(
                    Button::ghost("qy-dismiss-msg")
                        .sized(ButtonSize::Sm)
                        .label(tr("关闭", "Dismiss"))
                        .on_click(cx.listener(|_, _, _, cx| QingYu::dismiss_message(cx))),
                ),
            );
        }

        if v.profile.is_some() {
            col = col
                .child(self.qy_account_card(&v, cx))
                .child(self.qy_key_card(&v, cx))
                .child(self.qy_folder_card(&v, cx))
                .child(self.qy_footer(cx));
        } else {
            col = col.child(self.qy_signed_out(&v, cx));
        }

        col
    }

    fn qy_signed_out(&self, v: &View, cx: &mut Context<Self>) -> Card {
        let g = geo();
        // 手机能扫电脑上的二维码登录
        #[cfg(mobile)]
        let scan = Some(Button::outline("qy-scan").icon("qr-code").label(tr("扫码登录", "Scan to sign in")).disabled(v.busy)
            .on_click(cx.listener(|w, _, _, cx| w.qy_scan(true, cx))));
        #[cfg(not(mobile))]
        let scan: Option<Button> = None;
        #[cfg(not(target_family = "wasm"))]
        let extra = [
            Button::outline("qy-signup").label(tr("注册账号", "Sign up")).disabled(v.busy)
                .on_click(cx.listener(|w, _, window, cx| w.open_qy_account(false, window, cx))),
            Button::outline("qy-forget").label(tr("找回密码", "Forgot password")).disabled(v.busy)
                .on_click(cx.listener(|w, _, window, cx| w.open_qy_account(true, window, cx))),
        ];
        #[cfg(target_family = "wasm")]
        let extra = [
            Button::outline("qy-server-device-code").label(tr("使用轻羽设备码", "Use a QingYu device code")).disabled(!v.ready || v.busy)
                .on_click(cx.listener(|w, _, window, cx| w.open_qy_server_code(window, cx))),
        ];
        Card::new("qy-intro")
            .w_full()
            .items_center()
            .px(px(32.))
            .py(px(36.))
            .gap(px(12.))
            .child(
                div()
                    .size(px(48.))
                    .rounded_full()
                    .bg(color::muted())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("cloud", 22., color::foreground())),
            )
            .child(
                div()
                    .pt(px(4.))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color::foreground())
                    .child(tr("使用轻羽云同步你的笔记", "Sync your notes with QingYu Cloud")),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_size(px(g.text))
                    .line_height(px(g.text * 1.5))
                    .text_color(color::muted_foreground())
                    .child(crate::ui::ui_para(SharedString::from(tr(
                        "笔记在你的各台设备间自动同步。内容经过端到端加密，除了你，没有人能看到。",
                        "Your notes sync automatically across your devices. They're end-to-end encrypted, so no one but you can read them.",
                    )))),
            )
            .child(
                div()
                    .pt(px(8.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Button::primary("qy-open-login")
                            .label(if v.busy {
                                tr("正在登录…", "Signing in…")
                            } else {
                                tr("登录轻羽账号", "Sign in to QingYu")
                            })
                            .disabled(!v.ready || v.busy)
                            .on_click(cx.listener(|w, _, window, cx| w.open_qy_login("", window, cx))),
                    )
                    .children(scan)
                    .children(extra),
            )
    }

    fn qy_account_card(&self, v: &View, cx: &mut Context<Self>) -> Card {
        let g = geo();
        let p = v.profile.as_ref().unwrap();
        let who = if !p.display_name.is_empty() {
            p.display_name.clone()
        } else if !p.name.is_empty() {
            p.name.clone()
        } else {
            p.email.clone()
        };
        let sub_desc = match &v.subscription {
            Some(s) if s.active => {
                let kind = if s.paid { tr("付费套餐", "Paid plan") } else { tr("免费试用", "Free trial") };
                match &s.expires_at {
                    Some(exp) => format!("{kind} · {} {}", tr("到期", "Expires"), exp.split('T').next().unwrap_or(exp)),
                    None => kind.to_string(),
                }
            }
            Some(_) => tr("写入权益已到期（已有空间仍可读取）", "Write access expired (read-only)").to_string(),
            None => API_ORIGIN.to_string(),
        };

        let actions = div().flex_none().flex().items_center().gap(px(6.));
        #[cfg(not(any(target_family = "wasm", mobile)))]
        let actions = actions
            .child(
                Button::outline("qy-add-device").sized(ButtonSize::Sm).label(tr("添加设备", "Add Device"))
                    .disabled(v.busy).on_click(cx.listener(|w, _, _, cx| {
                        let ticker = cx.spawn(async move |weak, cx| loop {
                            cx.background_executor().timer(Duration::from_secs(1)).await;
                            if !weak.update(cx, |w, cx| {
                                if !matches!(w.qingyu.dialog, Some(QingYuDialog::DeviceLink { .. })) { return false }
                                if QingYu::view(cx).device_link_refresh_due(Instant::now()) { QingYu::create_device_link(cx); }
                                cx.notify();
                                true
                            }).unwrap_or(false) { break; }
                        });
                        w.qingyu.dialog = Some(QingYuDialog::DeviceLink { _ticker: ticker });
                        QingYu::create_device_link(cx);
                    })),
            );
        #[cfg(not(target_family = "wasm"))]
        let actions = actions
            .child(Button::outline("qy-redeem").sized(ButtonSize::Sm).label(tr("激活码", "Redeem")).disabled(v.busy)
                .on_click(cx.listener(|w, _, window, cx| w.open_qy_redeem(window, cx))));

        let actions = actions.child(Button::ghost("qy-refresh").sized(ButtonSize::Sm).label(tr("刷新", "Refresh"))
            .disabled(v.busy).on_click(cx.listener(|_, _, _, cx| QingYu::refresh_account(cx))));
        let names = div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(g.text)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).truncate().child(who.clone()))
            .child(div().text_size(px(g.text - 1.)).text_color(color::muted_foreground()).truncate().child(format!("{} · {}", p.email, sub_desc)));
        let head = div().w_full().flex().items_center().gap(px(12.)).child(Avatar::new(&who).sized(38.)).child(names);
        // 手机上三个按钮挤不下头像旁那一行，换到下一行
        let phone = self.settings_phone.get();
        let mut card = Card::new("qy-account")
            .w_full()
            .child(if phone {
                div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().flex_col().gap(px(12.)).child(head).child(actions.flex_wrap())
            } else {
                div().w_full().px(px(g.item_px)).py(px(g.item_py)).child(head.child(actions))
            });

        if let Some(ref u) = v.usage {
            let quota = u.quota_bytes.max(1) as f32;
            let ratio = (u.used_bytes as f32 / quota).clamp(0.0, 1.0);
            card = card.child(Separator::new()).child(
                div()
                    .w_full()
                    .px(px(g.item_px))
                    .py(px(g.item_py))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(g.text))
                                    .text_color(color::foreground())
                                    .child(tr("轻羽云空间", "QingYu storage")),
                            )
                            .child(
                                div()
                                    .text_size(px(g.text - 1.))
                                    .text_color(color::muted_foreground())
                                    .child(format!(
                                        "{} / {}",
                                        fmt_bytes(u.used_bytes),
                                        fmt_bytes(u.quota_bytes)
                                    )),
                            ),
                    )
                    .child(Progress::new(ratio))
                    .when(!cfg!(target_family = "wasm") && v.folder.is_some(), |d| {
                        let folder_path = v.folder.as_ref().map(|f| f.path.clone()).unwrap_or_default();
                        let trash_count = self.trash.len();
                        d.child(
                            div().flex().items_center().gap(px(8.)).pt(px(2.)).flex_wrap()
                                .child(
                                    Button::outline("qy-clean-unused")
                                        .sized(ButtonSize::Sm)
                                        .label(tr("清理未用资源", "Clean unused assets"))
                                        .on_click(cx.listener(move |w, _, _, cx| w.check_unused(folder_path.clone(), cx))),
                                )
                                .when(trash_count > 0, |row| {
                                    row.child(
                                        Button::outline("qy-empty-trash")
                                            .sized(ButtonSize::Sm)
                                            .label(crate::localized_format!("清空回收站（{}）", "Empty Trash ({})", trash_count))
                                            .on_click(cx.listener(|w, _, _, cx| {
                                                w.confirm = Some(crate::app::Confirm::EmptyTrash);
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                    }),
            );
        }
        card
    }

    pub(super) fn qy_key_card(&self, v: &View, cx: &mut Context<Self>) -> Card {
        let custom_s3 = v.bucket.is_some();
        let (desc, btn_label, is_new) = if v.key_unlocked {
            (
                tr("数据仓库密钥已解锁。", "Vault key unlocked."),
                tr("重新输入", "Change"),
                false,
            )
        } else {
            match v.key_state {
                Some(KeyState::New) => (
                    if custom_s3 { tr("请先设置数据仓库密钥。其他设备连接此仓库时需要输入同一密钥。", "Set an encryption key for this vault. Enter the same key on your other devices.") }
                    else { tr("云端尚未初始化密钥，请设置一个新的数据仓库密钥（与轻羽 App 保持一致）。", "No vault key on cloud yet. Set a new vault password.") },
                    tr("设置密钥", "Set key"),
                    true,
                ),
                Some(KeyState::MissingKey) => (
                    tr("云端存在清单但缺少密钥文件，已暂停同步以保护已有数据。", "Cloud manifest exists without key file; sync paused."),
                    tr("重试检查", "Retry"),
                    false,
                ),
                _ => (
                    if custom_s3 { tr("输入此 S3 仓库已有的数据仓库密钥以解锁同步。", "Enter the existing encryption key for this S3 vault to unlock sync.") }
                    else { tr("请输入你在轻羽 App 中设置的数据仓库密钥以解锁同步。", "Enter your QingYu vault password to unlock sync.") },
                    tr("输入密钥", "Unlock"),
                    false,
                ),
            }
        };

        Card::new("qy-key").w_full().child(
            Item::new(tr("数据仓库密钥", "Vault encryption key").to_string())
                .description(Some(desc.to_string()))
                .when(!(custom_s3 && v.key_state == Some(KeyState::V1Ready)), |i| i.child(
                    Button::outline("qy-unlock-btn")
                        .sized(ButtonSize::Sm)
                        .label(btn_label)
                        .relative().children(crate::devtools::anchor_probe("qy-unlock-btn"))
                        .disabled(v.busy)
                        .on_click(cx.listener(move |w, _, window, cx| {
                            if matches!(QingYu::view(cx).key_state, Some(KeyState::MissingKey)) {
                                QingYu::refresh_account(cx);
                            } else {
                                w.open_qy_unlock(is_new, window, cx);
                            }
                        })),
                )),
        )
    }

    pub(super) fn qy_folder_card(&self, v: &View, cx: &mut Context<Self>) -> Div {
        #[cfg(not(target_family = "wasm"))]
        let g = geo();
        let mut rows: Vec<AnyElement> = Vec::new();

        if let Some(ref f) = v.folder {
            let status_text = match &v.sync {
                SyncPhase::Idle if !v.key_unlocked => tr("请先解锁数据仓库密钥", "Unlock the vault key first").to_string(),
                SyncPhase::Idle => tr("已绑定，等待同步", "Linked, ready to sync").to_string(),
                SyncPhase::Syncing => tr("正在同步…", "Syncing…").to_string(),
                SyncPhase::Paused => tr("已暂停", "Paused").to_string(),
                SyncPhase::Synced { at, uploaded, downloaded, conflicts, skipped_non_md } => {
                    let mut parts = vec![format!("{} · {}", tr("已同步", "Synced"), crate::cloud::ui::ago(at.saturating_mul(1000)))];
                    if *uploaded > 0 {
                        parts.push(format!("{} {uploaded}", tr("上传", "Uploaded")));
                    }
                    if *downloaded > 0 {
                        parts.push(format!("{} {downloaded}", tr("下载", "Downloaded")));
                    }
                    if *conflicts > 0 {
                        parts.push(format!("{} {conflicts}", tr("冲突副本", "Conflicts")));
                    }
                    if *skipped_non_md > 0 {
                        parts.push(format!("{} {skipped_non_md}", tr("跳过非 MD 文件", "Skipped non-MD")));
                    }
                    parts.join(" · ")
                }
                SyncPhase::Error(e) => format!("{} · {e}", tr("同步失败", "Sync failed")),
            };
            #[cfg(not(target_family = "wasm"))]
            let status_text = if !v.conflicts.is_empty() && !matches!(v.sync, SyncPhase::Syncing) {
                format!("{} · {}", crate::localized_format!("有冲突 · {} 篇待处理", "Conflicts · {} to review", v.conflicts.len()), status_text)
            } else {
                status_text
            };
            let syncing = matches!(v.sync, SyncPhase::Syncing);
            let paused = v.paused;
            let folder_path_s3 = f.path.clone();
            rows.push(
                div()
                    .w_full()
                    .child(
                        Item::new(f.name.clone())
                            .description(Some(if cfg!(mobile) || f.path.as_os_str().is_empty() { status_text } else { format!("{}\n{}", f.path.display(), status_text) }))
                            .when(syncing, |i| i.child(Spinner::new(14.).id("qy-sync-spin")))
                            .when(!cfg!(target_family = "wasm") && v.bucket.is_some(), |i| {
                                let p = folder_path_s3.clone();
                                i.child(
                                    Button::outline("qy-s3-clean-unused")
                                        .sized(ButtonSize::Sm)
                                        .label(tr("清理未用资源", "Clean unused assets"))
                                        .disabled(syncing)
                                        .on_click(cx.listener(move |w, _, _, cx| w.check_unused(p.clone(), cx))),
                                )
                            })
                            .when(!cfg!(target_family = "wasm") && v.key_unlocked, |i| {
                                #[cfg(not(target_family = "wasm"))]
                                {
                                    i.child(
                                        Button::outline("qy-sync-pause")
                                            .sized(ButtonSize::Sm)
                                            .label(if paused { tr("继续", "Resume") } else { tr("暂停", "Pause") })
                                            .disabled(syncing)
                                            .on_click(cx.listener(move |_, _, _, cx| QingYu::pause(!paused, cx))),
                                    )
                                }
                                #[cfg(target_family = "wasm")]
                                { i }
                            })
                            .when(cfg!(mobile), |i| {
                                #[cfg(mobile)]
                                {
                                    i.child(
                                        Button::outline("qy-sync-unbind")
                                            .sized(ButtonSize::Sm)
                                            .label(tr("解绑", "Unbind"))
                                            .disabled(syncing)
                                            .on_click(cx.listener(|_, _, _, cx| QingYu::unbind_folder(cx))),
                                    )
                                }
                                #[cfg(not(mobile))]
                                { i }
                            })
                            .child(
                                Button::primary("qy-sync-now")
                                    .sized(ButtonSize::Sm)
                                    .label(tr("立即同步", "Sync now"))
                                    .disabled(syncing || !v.key_unlocked || cfg!(target_family = "wasm") && v.busy)
                                    .on_click(cx.listener(|_, _, _, cx| QingYu::sync_now(cx))),
                            ),
                    )
                    .into_any_element(),
            );
        } else {
            #[cfg(target_family = "wasm")]
            rows.push(Item::new(super::web::library_name().to_string())
                .child(Button::outline("qy-bind-server").sized(ButtonSize::Sm)
                    .label(tr("绑定此文件夹", "Bind folder")).disabled(!v.key_unlocked || v.busy)
                    .on_click(cx.listener(|w, _, _, cx| { w.qingyu.dialog = Some(QingYuDialog::BindServer); cx.notify(); })))
                .into_any_element());
            #[cfg(not(target_family = "wasm"))]
            {
            let tops = self.store.top_folders();
            if tops.is_empty() {
                rows.push(
                    div()
                        .w_full()
                        .px(px(g.item_px))
                        .py(px(g.item_py))
                        .text_size(px(g.text))
                        .text_color(color::muted_foreground())
                        .child(tr("请先选择本机笔记库。", "Choose a local note library first."))
                        .into_any_element(),
                );
            } else if crate::local_folders::single_workspace() {
                if let Some((_, name, path, _)) = tops.into_iter().next() {
                    let status_text = if v.key_unlocked {
                        tr("已绑定，等待同步", "Linked, ready to sync")
                    } else {
                        tr("请先解锁数据仓库密钥", "Unlock the vault key first")
                    };
                    rows.push(
                        div()
                            .w_full()
                            .child(
                                Item::new(name)
                                    .description(Some(format!("{}\n{}", path.display(), status_text)))
                                    .child(
                                        Button::primary("qy-sync-now")
                                            .sized(ButtonSize::Sm)
                                            .label(tr("立即同步", "Sync now"))
                                            .disabled(!v.key_unlocked || v.busy)
                                            .on_click(cx.listener(|_, _, _, cx| QingYu::sync_now(cx))),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
            } else {
                for (key, name, path, _) in tops {
                    let k = key.clone();
                    let n = name.clone();
                    let p = path.clone();
                    let button_id = SharedString::from(format!("qy-bind-{key}"));
                    rows.push(
                        div()
                            .w_full()
                            .child(
                                Item::new(name)
                                    .description((!cfg!(mobile)).then(|| path.display().to_string()))
                                    .child(
                                        Button::outline(button_id.clone())
                                            .sized(ButtonSize::Sm)
                                            .label(tr("绑定此文件夹", "Bind folder"))
                                            .relative().children(crate::devtools::anchor_probe(button_id))
                                            .disabled(v.bucket.is_some() && (!v.key_unlocked || v.busy))
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                QingYu::bind_folder(k.clone(), n.clone(), p.clone(), cx);
                                            })),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
            }
            }
        }

        let title = if v.bucket.is_some() { tr("同步文件夹（仅同步 Markdown 与图片）", "Sync Folder (Markdown & Images)") }
            else { tr("轻羽同步文件夹（仅同步 Markdown 与图片）", "QingYu Sync Folder (Markdown & Images)") };
        let folder_group = group("qy-folder-group", Some(title), rows);
        #[cfg(not(target_family = "wasm"))]
        if !v.conflicts.is_empty() && let Some(ref f) = v.folder {
            let folder_root = f.path.clone();
            let mut conflict_rows: Vec<AnyElement> = Vec::with_capacity(v.conflicts.len());
            for (idx, c) in v.conflicts.iter().enumerate() {
                let rel = c.conflict_rel.clone();
                let open_path = folder_root.join(&c.conflict_rel);
                let is_md = c.conflict_rel.ends_with(".md");
                let desc = if c.original_exists {
                    format!("{} · {}", c.conflict_rel, fmt_bytes(c.size))
                } else {
                    format!("{} · {} · {}", c.conflict_rel, fmt_bytes(c.size), tr("原文件已移除", "Original removed"))
                };
                let rel_local = rel.clone();
                let rel_remote = rel.clone();
                conflict_rows.push(
                    div().w_full().child(
                        Item::new(c.original_rel.clone())
                            .description(Some(desc))
                            .when(is_md, |i| i.child(
                                Button::ghost(SharedString::from(format!("qy-cf-open-{idx}")))
                                    .sized(ButtonSize::Sm)
                                    .label(tr("打开", "Open"))
                                    .on_click(cx.listener(move |w, _, window, cx| {
                                        w.open_paths(&[open_path.clone()], window, cx);
                                    })),
                            ))
                            .child(
                                Button::outline(SharedString::from(format!("qy-cf-local-{idx}")))
                                    .sized(ButtonSize::Sm)
                                    .label(tr("保留本机", "Keep local"))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        QingYu::resolve_conflict(rel_local.clone(), super::ConflictAction::KeepLocal, cx);
                                    })),
                            )
                            .child(
                                Button::outline(SharedString::from(format!("qy-cf-remote-{idx}")))
                                    .sized(ButtonSize::Sm)
                                    .label(tr("用云端覆盖", "Use cloud"))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        QingYu::resolve_conflict(rel_remote.clone(), super::ConflictAction::KeepRemote, cx);
                                    })),
                            ),
                    ).into_any_element(),
                );
            }
            return div().w_full().flex().flex_col().gap(px(g.section_gap))
                .child(folder_group)
                .child(group("qy-conflicts-group", Some(tr("待处理冲突", "Conflicts to Review")), conflict_rows));
        }
        folder_group
    }

    fn qy_footer(&self, cx: &mut Context<Self>) -> Div {
        group(
            "qy-footer",
            None,
            vec![
                div()
                    .w_full()
                    .child(
                        Item::new(tr("退出轻羽账号", "Sign out of QingYu").to_string())
                            .description(Some(
                                if cfg!(target_family = "wasm") {
                                    tr("服务器上的笔记会保留，只是停止与轻羽云同步。", "Notes stay on the server and stop syncing with QingYu.")
                                } else if cfg!(mobile) {
                                    tr("本机文件夹和笔记会保留，只是停止与轻羽云同步。", "Local folders and notes stay on this device; syncing with QingYu stops.")
                                } else {
                                    tr("本机文件夹和笔记会保留，只是停止与轻羽云同步。", "Local folders and notes stay on this computer; syncing with QingYu stops.")
                                }.to_string(),
                            ))
                            .child(
                                Button::outline("qy-sign-out")
                                    .sized(ButtonSize::Sm)
                                    .label(tr("退出登录", "Sign out"))
                                    .disabled(cfg!(target_family = "wasm") && QingYu::view(cx).busy)
                                    .on_click(cx.listener(|w, _, _, cx| QingYu::logout(w.window, cx))),
                            ),
                    )
                    .into_any_element(),
            ],
        )
    }

    // ---------- 弹窗打开与提交 ----------

    pub(super) fn open_qy_login(&mut self, prefill: &str, window: &mut Window, cx: &mut Context<Self>) {
        let email = cx.new(|cx| {
            let mut f = TextField::new("name@example.com", cx);
            f.set_text(prefill, cx);
            f.size = 14.;
            f
        });
        let password = cx.new(|cx| {
            let mut f = TextField::password(tr("请输入账号密码", "Password"), cx);
            f.size = 14.;
            f
        });
        for input in [&email, &password] {
            cx.subscribe_in(input, window, |w, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => w.submit_qy_login(cx),
                TextFieldEvent::Cancel => {
                    #[cfg(not(target_family = "wasm"))]
                    w.qy_flow_back(window, cx);
                    #[cfg(target_family = "wasm")]
                    { w.qingyu.dialog = None; window.focus(&w.focus, cx); cx.notify(); }
                }
                _ => {}
            })
            .detach();
        }
        let h = if prefill.is_empty() { email.focus_handle(cx) } else { password.focus_handle(cx) };
        window.focus(&h, cx);
        self.qingyu.dialog = Some(QingYuDialog::Login { email, password, error: None });
        cx.notify();
    }

    pub(super) fn submit_qy_login(&mut self, cx: &mut Context<Self>) {
        if QingYu::view(cx).busy { return; }
        let Some(QingYuDialog::Login { email, password, error }) = &mut self.qingyu.dialog
        else {
            return;
        };
        let e = email.read(cx).text.trim().to_string();
        let p = password.read(cx).text.clone();
        if e.is_empty() || !e.contains('@') {
            *error = Some(tr("请输入有效的轻羽注册邮箱。", "Enter a valid email address.").into());
            cx.notify();
            return;
        }
        if p.is_empty() {
            *error = Some(tr("请输入登录密码。", "Enter your password.").into());
            cx.notify();
            return;
        }
        #[cfg(mobile)]
        { self.qingyu.auto_bind = true; }
        #[cfg(not(mobile))]
        { self.qingyu.dialog = None; }
        QingYu::login(e, p, self.window, cx);
        cx.notify();
    }

    pub(super) fn open_qy_unlock(&mut self, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let password = cx.new(|cx| {
            let mut f = TextField::password(
                if is_new {
                    tr("设置数据仓库密钥", "Set vault password")
                } else {
                    tr("输入数据仓库密钥", "Enter vault password")
                },
                cx,
            );
            f.size = 14.;
            f
        });
        let confirm = is_new.then(|| cx.new(|cx| TextField::password(tr("确认密码", "Confirm password"), cx)));
        for input in std::iter::once(&password).chain(confirm.iter()) {
            cx.subscribe_in(input, window, |w, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => w.submit_qy_unlock(cx),
                TextFieldEvent::Cancel => {
                    #[cfg(not(target_family = "wasm"))]
                    w.qy_flow_back(window, cx);
                    #[cfg(target_family = "wasm")]
                    { w.qingyu.dialog = None; window.focus(&w.focus, cx); cx.notify(); }
                }
                _ => {}
            })
            .detach();
        }
        let h = password.focus_handle(cx);
        window.focus(&h, cx);
        self.qingyu.dialog = Some(QingYuDialog::Unlock { password, confirm, is_new, error: None });
        cx.notify();
    }

    pub(super) fn submit_qy_unlock(&mut self, cx: &mut Context<Self>) {
        if QingYu::view(cx).busy { return; }
        let Some(QingYuDialog::Unlock { password, confirm, error, .. }) = &mut self.qingyu.dialog else {
            return;
        };
        let p = password.read(cx).text.clone();
        if p.trim().is_empty() {
            *error = Some(tr("数据仓库密钥不能为空。", "Vault key cannot be empty.").into());
            cx.notify();
            return;
        }
        if confirm.as_ref().is_some_and(|f| f.read(cx).text != p) {
            *error = Some(tr("两次输入的密码不一致。", "The passwords do not match.").into());
            cx.notify();
            return;
        }
        #[cfg(not(mobile))]
        { self.qingyu.dialog = None; }
        QingYu::unlock(p, cx);
        cx.notify();
    }

    #[cfg(not(target_family = "wasm"))]
    fn open_qy_redeem(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = cx.new(|cx| {
            let mut f = TextField::new(tr("输入激活码", "Activation code"), cx);
            f.size = 14.;
            f
        });
        cx.subscribe_in(&code, window, |w, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => w.submit_qy_redeem(cx),
            TextFieldEvent::Cancel => { w.qy_flow_back(window, cx); }
            _ => {}
        })
        .detach();
        let h = code.focus_handle(cx);
        window.focus(&h, cx);
        self.qingyu.dialog = Some(QingYuDialog::Redeem { code, error: None });
        cx.notify();
    }

    #[cfg(not(target_family = "wasm"))]
    fn submit_qy_redeem(&mut self, cx: &mut Context<Self>) {
        let Some(QingYuDialog::Redeem { code, error }) = &mut self.qingyu.dialog else {
            return;
        };
        let c = code.read(cx).text.trim().to_string();
        if c.is_empty() {
            *error = Some(tr("请输入激活码。", "Enter an activation code.").into());
            cx.notify();
            return;
        }
        self.qingyu.dialog = None;
        QingYu::redeem(c, cx);
        cx.notify();
    }

    #[cfg(target_family = "wasm")]
    fn open_qy_server_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = cx.new(|cx| TextField::password(tr("输入轻羽设备码", "Enter a QingYu device code"), cx));
        cx.subscribe_in(&code, window, |w, _, ev: &TextFieldEvent, _, cx| match ev {
            TextFieldEvent::Submit => w.submit_qy_server_code(cx),
            TextFieldEvent::Cancel => { w.qingyu.dialog = None; cx.notify(); }
            _ => {}
        }).detach();
        window.focus(&code.focus_handle(cx), cx);
        self.qingyu.dialog = Some(QingYuDialog::ServerDeviceCode(code));
        cx.notify();
    }

    #[cfg(target_family = "wasm")]
    fn submit_qy_server_code(&mut self, cx: &mut Context<Self>) {
        if QingYu::view(cx).busy { return }
        let Some(QingYuDialog::ServerDeviceCode(code)) = &self.qingyu.dialog else { return };
        let code = code.read(cx).text.trim().to_owned();
        if code.is_empty() { return }
        self.qingyu.dialog = None;
        QingYu::link_device(code, cx);
        cx.notify();
    }

    pub(crate) fn render_qingyu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dlg = self.qingyu.dialog.as_ref()?;
        #[cfg(not(mobile))]
        let g = geo();
        match dlg {
            // 移动端这几步在设置页/欢迎页里走，不弹窗
            #[cfg(mobile)]
            QingYuDialog::Account(_) | QingYuDialog::Login { .. } | QingYuDialog::Unlock { .. } => None,
            #[cfg(not(any(target_family = "wasm", mobile)))]
            QingYuDialog::Account(form) => Some(
                scrim()
                    .child(
                        Dialog::new("qy-account-dialog")
                            .w(px(440.))
                            .closable(cx.listener(|w, _, _, cx| w.close_qy_account(cx)))
                            .child(self.render_qy_account(form, window, cx))
                            .child(super::flow::terms()),
                    )
                    .into_any_element(),
            ),
            #[cfg(target_family = "wasm")]
            QingYuDialog::ServerDeviceCode(code) => Some(scrim().child(Dialog::new("qy-server-code-dialog")
                .title(tr("使用轻羽设备码", "Use a QingYu device code"))
                .closable(cx.listener(|w, _, _, cx| { w.qingyu.dialog = None; cx.notify(); }))
                .child(Field::new("qy-device-code-field").focused(code.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(code.clone())))
                .footer(div().flex().justify_end().child(Button::primary("qy-device-code-ok")
                    .label(tr("连接设备", "Link device")).disabled(code.read(cx).text.trim().is_empty())
                    .on_click(cx.listener(|w, _, _, cx| w.submit_qy_server_code(cx)))))).into_any_element()),
            #[cfg(target_family = "wasm")]
            QingYuDialog::BindServer => Some(scrim().child(Dialog::new("qy-bind-server-dialog")
                .title(tr("绑定服务器笔记库", "Bind server library"))
                .description(tr("绑定后，服务器的 Markdown 笔记和图片将与当前轻羽云仓库双向同步。", "Binding enables two-way sync of Markdown notes and images with this QingYu vault."))
                .closable(cx.listener(|w, _, _, cx| { w.qingyu.dialog = None; cx.notify(); }))
                .footer(div().flex().justify_end().gap(px(8.))
                    .child(Button::outline("qy-bind-server-cancel").label(tr("取消", "Cancel"))
                        .on_click(cx.listener(|w, _, _, cx| { w.qingyu.dialog = None; cx.notify(); })))
                    .child(Button::primary("qy-bind-server-ok").label(tr("绑定", "Bind")).disabled(QingYu::view(cx).busy)
                        .on_click(cx.listener(|w, _, _, cx| { w.qingyu.dialog = None; QingYu::bind_server_library(cx); cx.notify(); }))))).into_any_element()),
            #[cfg(not(mobile))]
            QingYuDialog::Login { email, password, error } => Some(
                scrim()
                    .child(
                        Dialog::new("qy-login-dialog")
                            .w(px(420.))
                            .title(tr("登录轻羽账号", "Sign in to QingYu"))
                            .description(tr(
                                "使用轻羽注册邮箱和密码登录。",
                                "Sign in with your QingYu email and password.",
                            ))
                            .closable(cx.listener(|w, _, _, cx| {
                                w.qingyu.dialog = None;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .child(div().text_size(px(g.text_xs)).text_color(color::muted_foreground()).child(tr("注册邮箱", "Email")))
                                            .child(Field::new("qy-email-field").focused(email.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(email.clone()))),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .child(div().text_size(px(g.text_xs)).text_color(color::muted_foreground()).child(tr("登录密码", "Password")))
                                            .child(Field::new("qy-pass-field").focused(password.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(password.clone()))),
                                    )
                                    .children(error.clone().map(Notice::new)),
                            )
                            .footer(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div().flex().items_center().gap(px(4.))
                                            .when(!cfg!(target_family = "wasm"), |d| {
                                                #[cfg(not(target_family = "wasm"))]
                                                {
                                                    d.child(Button::ghost("qy-login-register").sized(ButtonSize::Sm)
                                                        .label(tr("注册账号", "Create account"))
                                                        .on_click(cx.listener(|w, _, window, cx| w.open_qy_account(false, window, cx))))
                                                    .child(Button::ghost("qy-login-reset").sized(ButtonSize::Sm)
                                                        .label(tr("找回密码", "Reset password"))
                                                        .on_click(cx.listener(|w, _, window, cx| w.open_qy_account(true, window, cx))))
                                                }
                                                #[cfg(target_family = "wasm")]
                                                { d }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .justify_end()
                                            .gap(px(8.))
                                            .child(
                                                Button::outline("qy-login-cancel")
                                                    .label(tr("取消", "Cancel"))
                                                    .on_click(cx.listener(|w, _, _, cx| {
                                                        w.qingyu.dialog = None;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Button::primary("qy-login-ok")
                                                    .label(tr("登录", "Sign in"))
                                                    .on_click(cx.listener(|w, _, _, cx| w.submit_qy_login(cx))),
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element(),
            ),
            #[cfg(not(mobile))]
            QingYuDialog::Unlock { password, confirm, is_new, error } => Some(
                scrim()
                    .child(
                        Dialog::new("qy-unlock-dialog")
                            .w(px(420.))
                            .title(if *is_new {
                                tr("设置数据仓库密钥", "Set Vault Key")
                            } else {
                                tr("解锁数据仓库密钥", "Unlock Vault Key")
                            })
                            .description(if *is_new {
                                tr(
                                    "用于端到端加密云端笔记（PBKDF2 + AES-256-GCM）。请牢记此密钥，丢失后无法找回云端密文。",
                                    "Used to end-to-end encrypt your cloud vault. Remember this password; it cannot be recovered.",
                                )
                            } else if QingYu::view(cx).bucket.is_some() {
                                tr("输入这个 S3 仓库的加密密钥。", "Enter the encryption key for this S3 vault.")
                            } else {
                                tr(
                                    "输入在轻羽 App 中设置的数据仓库密钥以解密并同步同一份笔记库。",
                                    "Enter the vault password set in QingYu to decrypt and sync the same vault.",
                                )
                            })
                            .closable(cx.listener(|w, _, _, cx| {
                                w.qingyu.dialog = None;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(Field::new("qy-key-field").focused(password.read(cx).is_focused(window)).relative()
                                        .children(crate::devtools::anchor_probe("qy-key-field")).child(div().flex_1().min_w_0().child(password.clone())))
                                    .when_some(confirm.as_ref(), |d, f| d.child(Field::new("qy-confirm-field").focused(f.read(cx).is_focused(window)).relative()
                                        .children(crate::devtools::anchor_probe("qy-confirm-field")).child(div().flex_1().min_w_0().child(f.clone()))))
                                    .children(error.clone().map(Notice::new)),
                            )
                            .footer(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(
                                        Button::outline("qy-unlock-cancel")
                                            .label(tr("取消", "Cancel"))
                                            .on_click(cx.listener(|w, _, _, cx| {
                                                w.qingyu.dialog = None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::primary("qy-unlock-ok")
                                            .label(if *is_new { tr("保存并解锁", "Save & Unlock") } else { tr("解锁", "Unlock") })
                                            .relative().children(crate::devtools::anchor_probe("qy-unlock-ok"))
                                            .on_click(cx.listener(|w, _, _, cx| w.submit_qy_unlock(cx))),
                                    ),
                            ),
                    )
                    .into_any_element(),
            ),
            #[cfg(not(target_family = "wasm"))]
            QingYuDialog::Redeem { code, error } => {
                let w = (f32::from(window.viewport_size().width) - 32.).clamp(240., 420.);
                Some(
                scrim()
                    .pb(window.insets().ime.bottom)
                    .child(
                        Dialog::new("qy-redeem-dialog")
                            .w(px(w))
                            .title(tr("兑换轻羽激活码", "Redeem Activation Code"))
                            .description(tr(
                                "输入轻羽套餐激活码以增加云存储空间与有效期。",
                                "Enter a QingYu activation code to add storage quota and duration.",
                            ))
                            .closable(cx.listener(|w, _, _, cx| {
                                w.qingyu.dialog = None;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(Field::new("qy-code-field").focused(code.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(code.clone())))
                                    .children(error.clone().map(Notice::new)),
                            )
                            .footer(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(
                                        Button::outline("qy-redeem-cancel")
                                            .label(tr("取消", "Cancel"))
                                            .on_click(cx.listener(|w, _, _, cx| {
                                                w.qingyu.dialog = None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::primary("qy-redeem-ok")
                                            .label(tr("兑换", "Redeem"))
                                            .on_click(cx.listener(|w, _, _, cx| w.submit_qy_redeem(cx))),
                                    ),
                            ),
                    )
                    .into_any_element(),
            ) },
            #[cfg(not(target_family = "wasm"))]
            QingYuDialog::DeviceLink { .. } => {
                fn qr_side(modules: usize, m: f32) -> Pixels { px((modules as f32 + 4.) * m + 2.) }
                fn qr(text: &str, m: f32) -> Div {
                    let rows = fdl_core::remote::qingyu::qr(text);
                    let n = rows.len() as f32;
                    div().flex_none().p(px(2. * m)).bg(gpui::white()).rounded(px(6.)).border_1().border_color(crate::design::alpha(color::foreground(), 0.1)).size(qr_side(rows.len(), m))
                        .child(div().size(px(n * m)).flex().flex_col().children(rows.into_iter().map(|r| div().h(px(m)).flex().children(r.into_iter().map(|on| div().size(px(m)).when(on, |d| d.bg(gpui::black())))))))
                }
                const MODULE: f32 = 4.;
                // The fixed-length base64url code determines the space the QR will need.
                static MODULES: std::sync::LazyLock<usize> = std::sync::LazyLock::new(|| {
                    let sample = fdl_core::app_url::Target::QingYuLink { code: "a".repeat(43) }.to_url();
                    fdl_core::remote::qingyu::qr(&sample).len()
                });
                let view = QingYu::view(cx);
                let code = view.device_link.as_ref().and_then(|result| result.as_ref().ok()).filter(|_| view.profile.is_some());
                let error = view.device_link.as_ref().and_then(|result| result.as_ref().err()).map(|failure| failure.message);
                let loading = view.busy && view.device_link.is_none();
                let remaining = code.map_or(0, |code| {
                    let left = code.deadline.saturating_duration_since(Instant::now());
                    left.as_secs() + u64::from(left.subsec_nanos() > 0)
                });
                let side = qr_side(*MODULES, MODULE);
                let picture = code.map(|code| qr(&code.url, MODULE).size(side).flex().items_center().justify_center()
                    .opacity(if remaining == 0 { 0.25 } else { 1. }));
                Some(scrim().child(Dialog::new("qy-device-link")
                    .title(tr("添加设备", "Add Device"))
                    .description(tr("在手机上打开轻羽，点「扫码登录」。", "Open QingYu on your phone and tap Scan to sign in."))
                    .closable(cx.listener(|w, _, _, cx| { w.qingyu.dialog = None; cx.notify(); }))
                    .child(div().flex().flex_col().items_center().gap(px(8.)).children(picture)
                        .when(loading, |d| d.child(div().size(side).rounded(px(6.)).bg(color::muted())
                            .flex().flex_col().items_center().justify_center().gap(px(8.))
                            .text_center().text_color(color::muted_foreground())
                            .child(Spinner::new(16.).id("qy-link-busy")).child(tr("正在生成…", "Generating…"))))
                        .when(remaining > 0, |d| d.child(div().text_color(color::muted_foreground())
                            .child(crate::localized_format!("{} 后过期", "Expires in {}", format!("{:02}:{:02}", remaining / 60, remaining % 60)))))
                        .children(error.map(Notice::new))
                        .child(div().pt(px(4.)).text_center().text_color(color::muted_foreground())
                            .child(tr("登录后，还要在手机上输入一次数据仓库密钥。", "After signing in, enter your vault password on the phone once.")))))
                    .into_any_element())
            }
            #[cfg(mobile)]
            QingYuDialog::S3(_) | QingYuDialog::Scan(_) => None,
        }
    }
}
