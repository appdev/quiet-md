//! 文件夹表: a change to a column (renamed, made another type, its options changed, deleted from
//! every page) rewrites the pages that have the property. It is tried on a copy first; when it
//! would rewrite any page, a question says how many, and 确定 makes it one undo step.

use super::*;
use crate::settings::tr;

pub(crate) struct PagesAsk {
    /// The pages it rewrites.
    n: usize,
    title: &'static str,
    /// Deleting (a destructive button) rather than changing.
    delete: bool,
    /// What it does, when it isn't rewriting `n` pages.
    body: Option<String>,
    run: Rc<dyn Fn(&mut Doc)>,
}

impl TableView {
    /// Run `run` on the document as one undo step; on a 文件夹表, asked first when it rewrites pages.
    pub(crate) fn edit_pages(&mut self, title: &'static str, delete: bool, cx: &mut Context<Self>, run: impl Fn(&mut Doc) + 'static) {
        let n = {
            let st = self.state.read(cx);
            st.folder.as_ref().map_or(0, |src| {
                let mut trial = st.doc.clone();
                run(&mut trial);
                fdl_core::table::folder::plan(&src.map, &trial.base, &trial.dirty).iter().filter(|c| matches!(c, fdl_core::table::folder::Change::Props { .. })).count()
            })
        };
        if n == 0 { self.edit(cx, run); return }
        self.pages_ask = Some(PagesAsk { n, title, delete, body: None, run: Rc::new(run) });
        cx.notify();
    }

    /// Ask `body` first, then run `run` as one undo step.
    pub(crate) fn ask_then(&mut self, title: &'static str, body: String, cx: &mut Context<Self>, run: impl Fn(&mut Doc) + 'static) {
        self.pages_ask = Some(PagesAsk { n: 0, title, delete: true, body: Some(body), run: Rc::new(run) });
        cx.notify();
    }
}

/// The question, over the window, as 删除字段/列 asks (Radix's AlertDialog: its buttons and Esc only).
pub(crate) fn render(v: &TableView, window: &mut Window, cx: &Context<TableView>) -> Option<AnyElement> {
    let a = v.pages_ask.as_ref()?;
    let body = a.body.clone().unwrap_or_else(|| crate::localized_format!("会修改 {} 篇文档。每篇改动前的样子留在它的版本历史里，撤销可以一次改回。", "This changes {} documents. Each keeps how it was in its version history, and undo puts them all back at once.", a.n));
    let run = a.run.clone();
    let ok = if a.delete { crate::design::Button::destructive("tb-pages-ok").label(tr("删除", "Delete")) } else { crate::design::Button::primary("tb-pages-ok").label(tr("确定", "OK")) };
    let buttons = div().flex().items_center().justify_end().gap(px(8.))
        .child(crate::design::Button::outline("tb-pages-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|v, _, _, cx| { v.pages_ask = None; cx.notify(); })))
        .child(ok.on_click(cx.listener(move |v, _, window, cx| {
            v.pages_ask = None;
            let run = run.clone();
            v.edit(cx, move |d| run(d));
            v.col_sel.clear();
            window.focus(&v.focus, cx);
            cx.notify();
        })));
    let vp = window.viewport_size();
    Some(deferred(anchored().position(point(px(0.), px(0.))).child(
        crate::design::scrim().id("tb-pages-scrim").occlude().relative().w(vp.width).h(vp.height)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(crate::design::Dialog::alert("tb-pages-ask").w(px(420.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .title(SharedString::from(a.title))
                .description(body)
                .footer(buttons)))).with_priority(7).into_any_element())
}
