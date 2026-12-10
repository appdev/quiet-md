use super::{copy, share_divider, share_hint, share_secondary};
use crate::{app::Workspace, design::{Button, ButtonSize, Dialog, Field, Spinner, Switch, color, scrim, shadow}, input::{TextField, TextFieldEvent}, qingyu::{QingYu, queue_share_update, share_request}, settings::{Page, tr}, shared_store::SharedStore};
use fdl_core::{model::Document, remote::qingyu::{api::ApiError, share::{self, Action, SavedNote, State}}};
use gpui::{prelude::FluentBuilder, *};
use std::{sync::{Arc, mpsc::{Receiver, TryRecvError}}, time::Duration};

enum Confirm { Publish { importable: bool, author: Entity<TextField> }, Revoke }

#[derive(Default)]
pub(super) struct WebPanel {
    account: Option<String>,
    loaded: Option<State>,
    busy: bool,
    publishing: bool,
    uploading: Option<share::Revision>,
    request: Option<Arc<()>>,
    confirm: Option<Confirm>,
    error: Option<String>,
}

fn account(cx: &App) -> Option<&str> {
    QingYu::view(cx).profile.as_ref().map(|p| p.id.as_str()).filter(|id| !id.is_empty())
}

fn share_source(store: &SharedStore, id: &str) -> String {
    let library = store.share_library_id(id).unwrap_or_default();
    share::source_id(&format!("{library}\0{id}"))
}

fn saved_note(store: &SharedStore, id: &str, doc: &Document) -> Option<SavedNote> {
    let base = store.file_path(id).or_else(|| store.local_path(id)).and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    let root = store.top_of(id).and_then(|k| store.top_path(&k)).or_else(|| base.clone())?;
    Some(SavedNote { doc: doc.clone(), base: base.unwrap_or_else(|| root.clone()), root, theme: crate::themes::share_theme() })
}

pub(crate) fn queue_web_share_update(store: &SharedStore, id: &str, doc: &Document, cx: &App) {
    let Some(account) = account(cx) else { return };
    let Some(note) = saved_note(store, id, doc) else { return };
    queue_share_update(account.into(), share_source(store, id), note, cx);
}

async fn receive(reply: Receiver<anyhow::Result<State>>, cx: &mut AsyncApp, mut waiting: impl FnMut(&mut AsyncApp)) -> anyhow::Result<State> {
    loop {
        match reply.try_recv() {
            Ok(value) => return value,
            Err(TryRecvError::Disconnected) => anyhow::bail!("The sharing service is unavailable"),
            Err(TryRecvError::Empty) => {
                waiting(cx);
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }
        }
    }
}

fn message(error: &anyhow::Error) -> String {
    if let Some(e) = error.downcast_ref::<ApiError>() {
        if e.is_auth_expired() { return tr("登录已过期，请重新登录轻羽账号。", "Your session expired. Sign in to QingYu again.").into(); }
        if e.status == 0 { return tr("网络请求未确认。请刷新状态后重试。", "The request outcome is unknown. Refresh before retrying.").into(); }
        return crate::settings::diagnostic(&e.message);
    }
    crate::settings::diagnostic(&error.to_string())
}

impl Workspace {
    fn ask_web_publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.share_panel else { return };
        let default = QingYu::view(cx).profile.as_ref().map(|p| p.share_author().to_owned()).unwrap_or_default();
        let author = cx.new(|cx| {
            let mut field = TextField::new(tr("留空则不署名", "Leave blank for no byline"), cx);
            field.max_len = Some(80);
            field.set_text(&default, cx);
            field
        });
        cx.subscribe_in(&author, window, |w, _, event: &TextFieldEvent, _, cx| match event {
            TextFieldEvent::Changed => cx.notify(),
            TextFieldEvent::Cancel => w.cancel_web_confirmation(cx),
            _ => {}
        }).detach();
        panel.web.confirm = Some(Confirm::Publish { importable: true, author });
        cx.notify();
    }

    pub(super) fn inspect_web_share(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.request_web_share(Action::Inspect, window, cx);
    }

    fn request_web_share(&mut self, action: Action, window: &Window, cx: &mut Context<Self>) {
        let Some(account) = account(cx).map(str::to_owned) else { return };
        let Some(p) = &mut self.share_panel else { return };
        let inspect = matches!(action, Action::Inspect);
        let revoke = matches!(action, Action::Revoke(_));
        let publishing = matches!(action, Action::Publish { .. } | Action::Resume);
        if p.web.busy && !(revoke && p.web.uploading.is_some()) || !inspect && p.web.account.as_ref() != Some(&account) { return; }
        let source = share_source(&self.store, &p.id);
        let focus = p.focus.clone();
        let request = Arc::new(());
        p.web = WebPanel { account: Some(account.clone()), busy: true, publishing, request: Some(request.clone()), ..Default::default() };
        let (reply, control) = share_request(account.clone(), source.clone(), action, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut uploading = None;
            let result = receive(reply, cx, |cx| {
                if !publishing && !inspect { return; }
                let Some(revision) = control.uploading() else { return; };
                if uploading.as_ref() == Some(&revision) { return; }
                uploading = Some(revision.clone());
                let _ = this.update(cx, |w, cx| {
                    if let Some(p) = &mut w.share_panel && p.focus == focus && p.web.is_request(&request) {
                        p.web.uploading = Some(revision);
                        cx.notify();
                    }
                });
            }).await;
            if result.as_ref().is_err_and(share::upload_revoked) {
                let _ = this.update(cx, |w, cx| {
                    if let Some(p) = &mut w.share_panel && p.focus == focus && p.web.is_request(&request) {
                        p.web.loaded = Some(State::default());
                        p.web.busy = false;
                        p.web.uploading = None;
                        p.web.confirm = None;
                        cx.notify();
                    }
                });
                return;
            }
            let (state, error) = match result {
                Ok(state) => (Some(state), None),
                Err(error) => {
                    let state = if inspect || share::auth_error(&error) { None } else {
                        let reply = cx.update(|_, cx| share_request(account, source, Action::Inspect, cx)).ok();
                        if let Some((reply, _)) = reply { receive(reply, cx, |_| {}).await.ok() } else { None }
                    };
                    let confirmed = revoke && state.as_ref().is_some_and(|s| s.active.is_none() && !s.pending);
                    (state, (!confirmed).then(|| message(&error)))
                }
            };
            let _ = this.update(cx, |w, cx| {
                if let Some(p) = &mut w.share_panel && p.focus == focus {
                    if !p.web.is_request(&request) { return; }
                    p.web.loaded = state;
                    p.web.error = error;
                    p.web.busy = false;
                    p.web.uploading = None;
                    cx.notify();
                } else if publishing || revoke {
                    let notice = if let Some(error) = error { error }
                        else if revoke { tr("网页分享已撤销", "Public link revoked").into() }
                        else { tr("网页分享已发布", "Public link published").into() };
                    w.show_toast(&notice, cx);
                }
            });
        }).detach();
        cx.notify();
    }

    fn confirm_web_share(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.web_share_confirmation_open(cx) { return; }
        let Some(p) = &self.share_panel else { return };
        let action = match &p.web.confirm {
            Some(Confirm::Revoke) => { let Some(previous) = p.web.revoke_revision() else { return }; Action::Revoke(previous) }
            Some(Confirm::Publish { importable, author }) => {
                let Some(editor) = &self.editor else { return };
                let Some(note) = saved_note(&self.store, &p.id, &editor.read(cx).core.doc) else { return };
                Action::Publish { note, previous: None, importable: *importable, author: author.read(cx).text.trim().to_owned() }
            }
            None => return,
        };
        self.request_web_share(action, window, cx);
    }

    pub(crate) fn web_share_confirmation_open(&self, cx: &App) -> bool {
        self.share_open() && self.share_panel.as_ref().is_some_and(|p| {
            p.tab == super::Tab::Web && match &p.web.confirm {
                Some(Confirm::Revoke) => p.web.revoke_revision().is_some(),
                Some(Confirm::Publish { .. }) => !p.web.busy && p.web.loaded.is_some(),
                None => false,
            }
                && p.web.account.as_deref().is_some_and(|id| Some(id) == account(cx))
        })
    }

    fn cancel_web_confirmation(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.share_panel { p.web.confirm = None; }
        cx.notify();
    }

    pub(super) fn render_web_confirmation(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.web_share_confirmation_open(cx) { return None; }
        let p = self.share_panel.as_ref()?;
        let confirm = p.web.confirm.as_ref()?;
        let (title, detail, label) = match confirm {
            Confirm::Publish { .. } => (
                crate::localized_format!("公开分享「{}」？", "Share “{}” publicly?", p.title),
                tr("将公开整篇笔记和引用的附件，任何获得链接的人均可阅读。之后保存的修改会自动更新到同一网页，直至撤销分享。", "Anyone with the link can read the full note and its referenced attachments. Saved edits automatically update the same page until you revoke the link."),
                tr("确认公开发布", "Publish publicly"),
            ),
            Confirm::Revoke => (
                crate::localized_format!("撤销「{}」的网页分享？", "Revoke the public link for “{}”?", p.title),
                tr("撤销后，原链接的正文和附件都将无法访问。", "Revoking removes access to this link and its attachments."),
                tr("确认撤销", "Revoke link"),
            ),
        };
        let workspace = cx.entity().downgrade();
        let footer = div().flex().justify_end().gap(px(8.))
            .child(Button::outline("share-cancel-web").label(tr("取消", "Cancel")).autofocus()
                .on_click(cx.listener(|w, _, _, cx| w.cancel_web_confirmation(cx))))
            .child(Button::primary("share-confirm-web").label(label)
                .on_click(cx.listener(|w, _, window, cx| w.confirm_web_share(window, cx))));
        let mut dialog = Dialog::alert("web-share-confirmation").title(title).description(detail)
            .keys(&self.dialog_focus, move |_, cx| { let _ = workspace.update(cx, |w, cx| w.cancel_web_confirmation(cx)); }, None::<fn(&mut Window, &mut App)>);
        if let Confirm::Publish { importable, author } = confirm {
            let name = author.read(cx).text.trim();
            let byline = if name.is_empty() { tr("此分享将不署名。", "This share will have no byline.").into() }
                else { crate::localized_format!("将以「{}」署名。读者导入时会保留该署名。", "The byline will be “{}” and will be included in imported notes.", name) };
            dialog = dialog.child(div().flex().flex_col().gap(px(6.))
                .child(share_hint(tr("公开署名", "Public byline")))
                .child(Field::new("share-author").focused(author.read(cx).is_focused(window)).child(div().flex_1().min_w_0().child(author.clone())))
                .child(share_hint(byline))
                .child(Button::ghost("share-allow-import").w_full().justify_between()
                    .label(tr("允许他人导入", "Allow others to import")).child(Switch::new(*importable))
                    .on_click(cx.listener(|w, _, _, cx| {
                        if let Some(panel) = &mut w.share_panel && let Some(Confirm::Publish { importable, .. }) = &mut panel.web.confirm { *importable = !*importable; }
                        cx.notify();
                    }))));
        }
        let dialog = dialog.footer(footer);
        Some(deferred(scrim().child(dialog)).with_priority(3).into_any_element())
    }

    pub(super) fn share_web(&self, cx: &mut Context<Self>) -> Div {
        let p = self.share_panel.as_ref().unwrap();
        let web = &p.web;
        let controls = div().flex().flex_col().gap(px(8.));
        if web.busy && (web.publishing || web.uploading.is_some()) {
            return controls.child(div().flex().items_center().gap(px(8.)).child(Spinner::new(14.))
                .child(share_hint(tr("正在发布并上传附件…", "Publishing and uploading attachments…"))))
                .child(share_hint(tr("可关闭此弹窗，应用会继续在后台上传。", "You can close this panel. Uploads will continue in the app.")))
                .when(web.uploading.is_some() && web.account.as_deref() == account(cx), |d| d.child(Self::web_revoke_button(cx)))
                .child(share_secondary("share-close-upload").w_full().label(tr("关闭", "Close"))
                    .on_click(cx.listener(|w, _, _, cx| w.close_doc_share(cx))));
        }
        if !QingYu::view(cx).ready || web.busy {
            return controls.child(div().flex().items_center().gap(px(8.)).child(Spinner::new(14.))
                .child(share_hint(tr("正在读取或更新分享…", "Checking or updating sharing…"))));
        }
        let Some(account) = account(cx) else {
            return controls.child(share_hint(tr("登录轻羽账号后即可发布网页分享。", "Sign in to QingYu to publish a web link.")))
                .child(web_excerpt(&p.title, &p.excerpt))
                .child(Button::primary("share-account").sized(ButtonSize::Tool).w_full().label(tr("打开账号设置", "Open account settings"))
                    .on_click(cx.listener(|w, _, _, cx| { w.close_doc_share(cx); w.open_settings(Page::Sync, cx); })));
        };
        let refresh = || Button::ghost("share-refresh").w_full().px(px(2.)).justify_start().label(tr("刷新分享状态", "Refresh sharing status"))
            .on_click(cx.listener(|w, _, window, cx| w.inspect_web_share(window, cx)));
        if web.account.as_deref() != Some(account) { return controls.child(refresh()); }
        let controls = controls.when_some(web.error.clone(), |el, error| el.child(share_hint(error)));
        let Some(state) = &web.loaded else { return controls.child(refresh()); };
        let mut controls = controls.child(share_hint(if state.active.is_some() {
            tr("笔记保存后，网页会自动更新，分享链接保持不变。", "The public page updates automatically after the note is saved. The link stays the same.")
        } else {
            tr("发布后，保存的修改会自动更新到网页。", "Once published, saved edits automatically update the page.")
        }));
        if state.active.is_some() && let Some(error) = QingYu::view(cx).share_errors.get(&share_source(&self.store, &p.id)) {
            controls = controls.child(share_hint(error.clone()));
        }
        if state.pending {
            controls = controls.child(share_hint(tr("有一份已确认的快照待完成。继续发布会恢复这份快照及其附件。", "A confirmed snapshot is pending. Resume to publish that snapshot and its attachments.")))
                .child(Button::primary("share-resume").sized(ButtonSize::Tool).w_full().label(tr("继续发布", "Resume publishing"))
                    .on_click(cx.listener(|w, _, window, cx| w.request_web_share(Action::Resume, window, cx))))
                .when(state.can_discard, |d| d.child(Button::ghost("share-discard").label(tr("放弃待发布快照", "Discard pending snapshot"))
                    .on_click(cx.listener(|w, _, window, cx| w.request_web_share(Action::Discard, window, cx)))));
        } else if state.active.is_none() {
            controls = controls.child(web_excerpt(&p.title, &p.excerpt))
                .child(Button::primary("share-publish").sized(ButtonSize::Tool).w_full().label(tr("发布网页…", "Publish web page…"))
                .on_click(cx.listener(|w, _, window, cx| w.ask_web_publish(window, cx))));
        }
        if let Some(record) = &state.active {
            controls = controls.child(share_hint(crate::localized_format!("{} 个赞 · 导入 {} 次", "{} likes · {} imports", record.likes, record.imports))).child(refresh());
            if state.complete {
                let split = record.url.char_indices().rev().nth(19).map_or(0, |(i, _)| i);
                let (prefix, suffix) = record.url.split_at(split);
                controls = controls.child(share_divider())
                    .child(div().flex().text_size(px(crate::design::text::XS)).text_color(color::muted_foreground())
                        .child(div().min_w(px(0.)).truncate().child(prefix.to_owned()))
                        .child(div().flex_none().child(suffix.to_owned())))
                    .child(Button::primary("share-copy-link").sized(ButtonSize::Tool).w_full().label(tr("复制链接", "Copy link"))
                        .on_click(cx.listener(|w, _, _, cx| {
                            let Some(url) = w.public_share_url(cx) else { return };
                            copy(url, cx);
                            w.show_toast(tr("链接已复制", "Link copied"), cx);
                        })))
                    .child(Button::ghost("share-open-link").w_full().px(px(2.)).justify_start().icon("globe").label(tr("打开网页", "Open web page"))
                        .on_click(cx.listener(|w, _, _, cx| { if let Some(url) = w.public_share_url(cx) { cx.open_url(&url); } })));
            } else {
                controls = controls.child(share_hint(tr("正文已发布，部分附件尚不可用。", "The note is public. Some attachments are still unavailable.")));
            }
            controls = controls.child(share_divider()).child(Self::web_revoke_button(cx));
        }
        controls.child(refresh())
    }

    fn web_revoke_button(cx: &Context<Self>) -> Button {
        Button::ghost("share-stop").w_full().px(px(2.)).justify_start().text_color(color::destructive()).label(tr("撤销分享…", "Revoke link…"))
            .on_click(cx.listener(|w, _, _, cx| { if let Some(p) = &mut w.share_panel { p.web.confirm = Some(Confirm::Revoke); } cx.notify(); }))
    }

    fn public_share_url(&self, cx: &App) -> Option<String> {
        let web = &self.share_panel.as_ref()?.web;
        if web.account.as_deref()? != account(cx)? { return None; }
        let record = web.loaded.as_ref().filter(|s| s.complete)?.active.as_ref()?;
        Some(record.url.clone())
    }
}

impl WebPanel {
    fn is_request(&self, request: &Arc<()>) -> bool {
        self.request.as_ref().is_some_and(|active| Arc::ptr_eq(active, request))
    }

    fn revoke_revision(&self) -> Option<share::Revision> {
        if self.busy { return self.uploading.clone(); }
        self.loaded.as_ref()?.active.as_ref().map(|record| record.revision())
    }
}

fn web_excerpt(title: &str, text: &str) -> Div {
    div().h(px(116.)).flex_none().overflow_hidden().rounded(px(crate::design::R - 2.))
        .bg(color::background()).shadow(shadow::frame()).p(px(12.))
        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
        .child(share_hint(text.to_owned()).mt(px(4.)))
}
