//! Share a snapshot of the open note, including edits still in the editor.

use crate::app::{View, Workspace};
use crate::design::{Align, Button, ButtonSize, Popover, Segment, Segmented, color};
use crate::settings::tr;
use gpui::{prelude::FluentBuilder, *};

const MAX_PANEL_WIDTH: f32 = 316.;
const PANEL_INSET: f32 = 15.;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub(crate) mod picture;
#[cfg(not(target_family = "wasm"))]
mod web;
#[cfg(not(target_family = "wasm"))]
mod import;
#[cfg(not(target_family = "wasm"))]
pub(crate) use import::ImportDialog;
#[cfg(not(target_family = "wasm"))]
pub(crate) use web::queue_web_share_update;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab { Send, Web, #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))] Picture }

pub(crate) struct SharePanel {
    id: String,
    focus: FocusHandle,
    tab: Tab,
    #[cfg(not(target_family = "wasm"))]
    title: String,
    #[cfg(not(target_family = "wasm"))]
    excerpt: String,
    text: String,
    #[cfg(not(target_family = "wasm"))]
    web: web::WebPanel,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    picture: Picture,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    picture_background: picture::PictureBackground,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    picture_dark: bool,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    picture_mark: bool,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    picture_render: Option<Task<()>>,
    /// The note as it was when the 图片 tab opened, laid out once; background, look and
    /// mark changes draw it again without measuring.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    picture_job: Option<picture::PictureJob>,
    /// The full-size PNG, made on the first copy, save or share for this look.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    picture_png: Option<(picture::CardLook, std::sync::Arc<Image>)>,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    picture_exporting: bool,
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
enum Picture {
    Idle,
    Rendering,
    Ready { preview: Entity<std::sync::Arc<RenderImage>>, fades: bool, selected: bool },
    Failed(&'static str),
}

fn copy(text: String, cx: &mut App) {
    let mut fake = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap();
    if let Some(f) = fake.as_mut() { *f = crate::clipboard::FakeClipboard { text, ..Default::default() }; return; }
    drop(fake);
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

impl Workspace {
    pub(crate) fn share_open(&self) -> bool {
        self.view == View::Doc && self.share_panel.as_ref().is_some_and(|p| self.current.as_ref() == Some(&p.id))
    }

    pub(crate) fn close_doc_share(&mut self, cx: &mut Context<Self>) {
        self.share_panel = None;
        cx.notify();
    }

    pub(crate) fn toggle_doc_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.share_open() { self.close_doc_share(cx); return; }
        let (Some(id), Some(editor)) = (&self.current, &self.editor) else { return };
        let editor = editor.read(cx);
        let doc = &editor.core.doc;
        let text = if editor.markdown { doc.plain_text() } else { crate::docinfo::doc_text(doc) };
        #[cfg(not(target_family = "wasm"))]
        let body = if editor.markdown { text.as_str() } else { text.strip_prefix(&doc.title.text).unwrap_or(&text) };
        let focus = cx.focus_handle();
        self.share_panel = Some(SharePanel {
            #[cfg(not(target_family = "wasm"))]
            excerpt: body.trim().chars().take(240).collect(),
            id: id.clone(), text: text.trim().into(), tab: Tab::Send,
            #[cfg(not(target_family = "wasm"))]
            title: crate::settings::display_title(&doc.title.text),
            focus: focus.clone(),
            #[cfg(not(target_family = "wasm"))]
            web: web::WebPanel::default(),
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            picture: Picture::Idle,
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            picture_background: picture::PictureBackground::current(),
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            picture_dark: crate::settings::prefs().share_picture_dark.unwrap_or_else(crate::theme::dark),
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            picture_mark: crate::settings::prefs().share_picture_mark,
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            picture_render: None,
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            picture_job: None,
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            picture_png: None,
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            picture_exporting: false,
        });
        self.doc_menu = false;
        self.doc_sub = None;
        crate::design::focus::took(&focus, window.focused(cx), window);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn render_doc_share(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.share_open() { return None; }
        #[cfg(not(target_family = "wasm"))]
        if let Some(dialog) = self.render_web_confirmation(window, cx) { return Some(dialog); }
        let p = self.share_panel.as_ref()?;
        let bounds = self.folder_page.anchor("doc-share")?;
        let (mut at, anchor) = crate::design::hang(bounds, Align::Start, None);
        let above = anchor == Anchor::BottomLeft;
        at.y += px(if above { -8. } else { 8. });
        let tabs = [
            (Tab::Send, "share-send-tab", tr("发送", "Send")),
            (Tab::Web, "share-web-tab", tr("网页", "Web")),
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            (Tab::Picture, "share-picture-tab", tr("图片", "Image")),
        ];
        let viewport = window.viewport_size().width;
        let width = px((f32::from(viewport) - 16.).clamp(160., MAX_PANEL_WIDTH));
        at.x = (bounds.center().x - width / 2.).clamp(px(8.), (viewport - width - px(8.)).max(px(8.)));
        let pointer = (bounds.center().x - at.x).clamp(px(20.), width - px(20.));
        let panel = Popover::new("doc-share-panel").padded().w_full().px(px(PANEL_INSET)).pt(px(12.)).pb(px(PANEL_INSET))
            .gap(px(10.)).rounded(px(crate::design::R + 8.)).inset(PANEL_INSET)
            .fit(crate::design::room(at, anchor)).track_focus(&p.focus)
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                if !bounds.contains(&ev.position) { w.close_doc_share(cx); }
            }))
            .child(share_tabs().named("share-tabs").children(tabs.map(|(tab, id, label)| {
                share_segment(id, label).selected(p.tab == tab).on_click(cx.listener(move |w, _, _window, cx| {
                    let Some(p) = &mut w.share_panel else { return };
                    p.tab = tab;
                    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
                    if tab == Tab::Picture && matches!(p.picture, Picture::Idle) { w.prepare_share_picture(_window, cx); }
                    #[cfg(not(target_family = "wasm"))]
                    if tab == Tab::Web { w.inspect_web_share(_window, cx); }
                    cx.notify();
                }))
            })))
            .child(match p.tab {
                Tab::Send => self.share_send(cx),
                Tab::Web => self.share_web(cx),
                #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
                Tab::Picture => self.share_picture(f32::from(width) - 2. * PANEL_INSET, cx),
            });
        let panel = div().relative().w(width).child(panel).child(share_pointer(pointer, above));
        Some(deferred(anchored().anchor(anchor).position(at).snap_to_window_with_margin(px(8.)).child(panel))
            .with_priority(2).into_any_element())
    }

    fn share_send(&self, cx: &mut Context<Self>) -> Div {
        let p = self.share_panel.as_ref().unwrap();
        let controls = div().flex().flex_col().gap(px(8.))
            .child(share_hint(tr("发送笔记此刻的内容，之后的修改不会同步给收件人。", "Send a snapshot of this note. Later edits stay with you.")));
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let controls = controls.child(Button::primary("share-send").sized(ButtonSize::Tool).w_full().label(tr("分享…", "Share…")).disabled(p.text.is_empty())
            .on_click(cx.listener(|w, _, window, cx| {
                let Some(p) = w.share_panel.as_ref() else { return };
                let text = p.text.clone();
                #[cfg(target_os = "windows")]
                let title = p.title.clone();
                w.close_doc_share(cx);
                #[cfg(target_os = "macos")]
                if let Some(bounds) = w.folder_page.anchor("doc-share") { mac::share_text(window, bounds, &text); }
                #[cfg(target_os = "windows")]
                w.share_windows_text(window, title, text, cx);
            })));
        controls.child(share_divider())
            .child(Button::ghost("share-copy-text").w_full().px(px(2.)).justify_start().label(tr("复制为纯文本", "Copy as plain text")).disabled(p.text.is_empty())
            .on_click(cx.listener(|w, _, _, cx| {
                let Some(p) = w.share_panel.take() else { return };
                copy(p.text, cx);
                w.show_toast(tr("已复制为纯文本", "Copied as plain text"), cx);
            })))
    }

    #[cfg(target_family = "wasm")]
    fn share_web(&self, _: &mut Context<Self>) -> Div {
        share_hint(tr("请在轻羽客户端发布网页分享。", "Publish public links in the QingYu app."))
    }
}

fn share_hint(text: impl Into<SharedString>) -> Div {
    div().text_size(px(crate::design::text::XS)).line_height(px(crate::design::text::XS_LINE))
        .text_color(color::muted_foreground()).child(crate::ui::ui_para(text))
}

fn share_divider() -> Div { div().w_full().h(px(0.5)).flex_none().bg(color::border()) }

fn share_tabs() -> Segmented {
    Segmented::new().h(px(28.)).p(px(2.)).rounded_full().bg(crate::design::alpha(color::foreground(), 0.09))
}

fn share_segment(id: &'static str, label: &'static str) -> Segment {
    Segment::new(id, label).h(px(24.)).rounded_full().font_weight(FontWeight::MEDIUM)
}

#[cfg(not(target_family = "wasm"))]
fn share_secondary(id: &'static str) -> Button {
    Button::secondary(id).sized(ButtonSize::Tool)
        .when(crate::theme::dark(), |b| b.bg(color::accent()))
}

fn share_pointer(x: Pixels, above: bool) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let (base, tip) = if above { (bounds.top(), bounds.bottom()) } else { (bounds.bottom(), bounds.top()) };
        let (left, tip, right) = (point(bounds.left(), base), point(bounds.center().x, tip), point(bounds.right(), base));
        let mut fill = PathBuilder::fill();
        fill.move_to(left);
        fill.line_to(tip);
        fill.line_to(right);
        fill.close();
        if let Ok(path) = fill.build() { window.paint_path(path, color::popover()); }
        let mut edge = PathBuilder::stroke(px(0.5));
        edge.move_to(left);
        edge.line_to(tip);
        edge.line_to(right);
        if let Ok(path) = edge.build() { window.paint_path(path, color::border()); }
    }).absolute().left(x - px(7.)).w(px(14.)).h(px(7.))
        .map(|d| if above { d.bottom(px(-6.)) } else { d.top(px(-6.)) })
}
