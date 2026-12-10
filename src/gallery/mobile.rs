//! 移动端: a phone's list pieces in the 飞书 look (`design::mobile`), first put together as a folder
//! page and Settings on a 402pt phone, then each one alone in its states. Made-up rows; a tap picks
//! a row, opens a row's pills or says what it would do.

use super::*;
use crate::design::mobile::{self, GlassButton, GlassGroup, GlassItem, ListGroup, ListRow, SearchPill, Stepper, SwipePill, Switch, tone};

type Cx<'a> = Context<'a, Gallery>;

const DOCS: [(&str, &str, &str); 4] = [("doc", "周报 · 第 47 周", "3 分钟前"), ("folder", "读书笔记", "12 项"), ("folder", "旅行", "4 项"), ("doc", "把周末留给海边", "昨天")];
const SETTINGS: [(&str, &str, Option<&str>); 5] = [("settings-gear", "通用", None), ("palette", "外观", Some("跟随系统")), ("keyboard", "快捷键", None), ("cloud", "同步", Some("未开启")), ("bin", "回收站", None)];

/// A phone's screen: 402 wide, the grouped ground, the status bar's room at the top.
fn phone(id: &'static str, h: f32) -> Stateful<Div> {
    div().id(id).relative().w(px(402.)).h(px(h)).flex_none().overflow_hidden().rounded(px(36.)).bg(tone::grouped()).shadow(crate::design::shadow::frame()).pt(px(54.)).flex().flex_col()
}

/// The bar (`TopBar`): a glass circle, then a capsule of two; the title waits for the large one to
/// scroll under it.
fn bar(lead: &'static str, g: &Gallery, cx: &mut Cx) -> mobile::TopBar {
    let view = g.is(("mview", 0));
    mobile::TopBar::new("文档库").title_shown(0.)
        .lead(GlassButton::new(("mlead", lead.len()), lead).on_click(says(cx, "返回 / 抽屉")))
        .trail(GlassGroup::new("mgroup")
            .child(GlassItem::new("mview", if view { "view-grid" } else { "view-list" }).selected(view).on_click(tap(cx, |g, _, _| g.flip(("mview", 0)))))
            .child(GlassItem::new("mmore", "ellipsis").on_click(says(cx, "更多"))))
}

fn folder_page(g: &Gallery, cx: &mut Cx) -> Stateful<Div> {
    let picked = g.at(("mrow", 0));
    let swiped = g.is(("mswipe", 0));
    let mut rows = ListGroup::new("mrows");
    for (i, (glyph, title, sub)) in DOCS.iter().enumerate() {
        let folder = *glyph == "folder";
        let leading = if folder { icon("folder", 24., tone::title()).into_any_element() } else { icon("doc", 24., tone::title()).into_any_element() };
        let open = swiped && i == 0;
        let row = ListRow::new(("mrow", i)).leading(leading).title(*title).strong().subtitle(Some(*sub)).rule(i + 1 < DOCS.len()).ends(i == 0, i + 1 == DOCS.len())
            .selected(picked == i + 1).when(folder, |r| r.chevron()).when(open, |r| r.mr(px(156.)))
            .on_click(tap(cx, move |g, _, _| { g.pick.insert(("mrow", 0), i + 1); }));
        let mut wrap = div().relative().overflow_hidden().child(row);
        if open {
            wrap = wrap.child(div().absolute().top_0().bottom_0().right_0().w(px(156.)).pr(px(16.)).bg(tone::grouped()).flex().items_center().justify_end().gap(px(10.))
                .child(SwipePill::new("mpin", "pin", "置顶", tone::orange()).on_click(says(cx, "置顶")))
                .child(SwipePill::new("mdel", "bin", "删除", tone::danger()).on_click(says(cx, "删除"))));
        }
        rows = rows.child(wrap);
    }
    phone("mphone-folder", 760.)
        .child(bar("chevron-left", g, cx))
        .child(mobile::large_title("文档库"))
        .child(ListGroup::new("mscopes").child(ListRow::new("mfav").icon("star", Some(tone::star())).title("收藏").strong().subtitle(Some("2 项")).chevron().ends(true, true).on_click(says(cx, "收藏"))))
        .child(mobile::section_header("我的 iPhone"))
        .child(rows)
        .child(div().px(px(mobile::GROUP_X + mobile::ROW_PX)).pt(px(10.))
            .child(Button::ghost("mswipe").sized(ButtonSize::Sm).label(if swiped { "收起第一行" } else { "滑开第一行" }).on_click(tap(cx, |g, _, _| g.flip(("mswipe", 0))))))
        .child(mobile::dock(SearchPill::new("msearch", "搜索").on_click(says(cx, "搜索")),
            Some(GlassButton::new("mnew", "plus").sized(mobile::DOCK_H).on_click(says(cx, "新建")).into_any_element()), 34.))
}

fn settings_page(g: &Gallery, cx: &mut Cx) -> Stateful<Div> {
    let picked = g.at(("mset", 0));
    let mut rows = ListGroup::new("msettings");
    for (i, (glyph, name, value)) in SETTINGS.iter().enumerate() {
        rows = rows.child(ListRow::new(("mset", i)).icon(glyph, None).title(*name).when_some(*value, |r, v| r.detail(v)).chevron()
            .rule(i + 1 < SETTINGS.len()).ends(i == 0, i + 1 == SETTINGS.len()).selected(picked == i + 1)
            .on_click(tap(cx, move |g, _, _| { g.pick.insert(("mset", 0), i + 1); })));
    }
    let sw = g.is(("mswitch", 0));
    let step_n = g.at(("mstep", 0)).clamp(1, 30);
    phone("mphone-settings", 760.)
        .child(mobile::TopBar::new("设置")
            .lead(GlassButton::new("mset-back", "chevron-left").on_click(says(cx, "返回")))
            .trail(GlassButton::new("mset-done", "check").primary(true).on_click(says(cx, "完成"))))
        .child(div().h(px(24.)))
        .child(rows)
        .child(mobile::section_header("编辑"))
        .child(ListGroup::new("mcontrols")
            .child(ListRow::new("msw-row").title("自动加空格").child(Switch::new(sw)).rule(true).ends(true, false)
                .on_click(tap(cx, |g, _, _| g.flip(("mswitch", 0)))))
            .child(ListRow::new("mstep-row").passive().title("版本历史").ends(false, true)
                .child(Stepper::new("mstep", step_n.to_string()).can_minus(step_n > 1).can_plus(step_n < 30)
                    .on_minus(tap(cx, move |g, _, _| { g.pick.insert(("mstep", 0), step_n.saturating_sub(1).max(1)); }))
                    .on_plus(tap(cx, move |g, _, _| { g.pick.insert(("mstep", 0), (step_n + 1).min(30)); })))))
        .child(mobile::section_footer("输入时在汉字和英文字母、数字之间自动加一个空格。"))
        .child(mobile::section_header("账号"))
        .child(ListGroup::new("mdanger").child(ListRow::new("mout").title("退出登录").destructive(true).ends(true, true).on_click(says(cx, "退出登录"))))
}

pub fn mobile(g: &mut Gallery, _w: &mut Window, cx: &mut Cx) -> Div {
    let live = row().child(item("文件夹页：玻璃按钮、大标题、分组列表（点行选中，「滑开第一行」看滑动操作）、底部搜索和新建", folder_page(g, cx)))
        .child(item("设置页：图标行、右侧值、完成按钮、危险行", settings_page(g, cx)));
    let ground = |el: AnyElement| div().p(px(16.)).rounded(px(16.)).bg(tone::grouped()).child(el);
    let still = div().flex().flex_col().gap(px(24.))
        .child(row()
            .child(item("GlassButton", ground(GlassButton::new("s-g1", "chevron-left").into_any_element())))
            .child(item("selected（菜单开着）", ground(GlassButton::new("s-g2", "ellipsis").selected(true).into_any_element())))
            .child(item("primary（完成）", ground(GlassButton::new("s-g3", "check").primary(true).into_any_element())))
            .child(item("GlassGroup · GlassItem", ground(GlassGroup::new("s-gg").child(GlassItem::new("s-gi1", "view-list").selected(true)).child(GlassItem::new("s-gi2", "search")).child(GlassItem::new("s-gi3", "ellipsis")).into_any_element()))))
        .child(row()
            .child(item("mobile::Switch（关 / 开）", ground(div().flex().gap(px(12.)).child(Switch::new(false)).child(Switch::new(true)).into_any_element())))
            .child(item("mobile::Stepper", ground(Stepper::new("s-step", "10").into_any_element())))
            .child(item("SearchPill（宽 320）", ground(div().w(px(320.)).flex().child(SearchPill::new("s-sp", "搜索文档")).into_any_element()))))
        .child(row().child(item("ListRow：常态 / selected / destructive / 只有标题", div().w(px(402.)).py(px(16.)).bg(tone::grouped()).rounded(px(16.)).child(ListGroup::new("s-rows")
            .child(ListRow::new("s-r1").icon("folder", None).title("读书笔记").strong().subtitle(Some("12 项")).chevron().rule(true).ends(true, false))
            .child(ListRow::new("s-r2").icon("folder", None).title("旅行").strong().subtitle(Some("4 项")).chevron().selected(true).rule(true))
            .child(ListRow::new("s-r3").title("删除文件夹").destructive(true).rule(true))
            .child(ListRow::new("s-r4").icon("cloud", None).title("同步").detail("未开启").chevron().ends(false, true))))));
    div().flex().flex_col().gap(px(32.)).child(group("可操作", live)).child(group("状态对照", still))
}
