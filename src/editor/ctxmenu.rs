//! 右键菜单: what a right-click in the page offers for 正文 (a selection, or
//! the caret) and for 表格 cells.
//!
//! Every row dispatches the action the keyboard runs — never a second
//! implementation — so a click and a shortcut cannot drift apart. The few
//! items with no action (table rows and columns, 转换为) call the same core
//! operations the toolbars do.
//!
//! Three groups at most, destructive items last in red, no shortcut hints
//! (Apple HIG: a context menu *is* the shortcut; the menu bar carries the
//! key equivalents).

use super::keymap as k;
use super::menus::{TURN_ITEMS, TurnItem};
use super::overlays::{MENU_W, at, row, separator_h};
use super::table::{CellSel, CellSelKind};
use super::view::{BlockAct, CtxKind, CtxSub, Editor, Menu};
use crate::model::BlockKind;
use crate::design::menu::{PAD as MENU_PAD_Y, ROW_H as MENU_ROW_H, SEP_H};
use crate::design::{MenuItem, Popover};
use gpui::{prelude::FluentBuilder, *};

/// How far a submenu sits right of its menu.
const SUB_DX: f32 = 4.;

/// The menu being built: rows and group rules, one child at a time.
struct Panel {
    div: Popover,
}

impl Panel {
    fn new() -> Self {
        Self { div: Popover::new("ctx-menu").menu().w(px(MENU_W)) }
    }

    fn push(mut self, el: impl IntoElement) -> Self {
        self.div = self.div.child(el);
        self
    }

    fn rule(mut self) -> Self {
        self.div = self.div.child(separator_h());
        self
    }

    fn when(self, on: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if on { f(self) } else { self }
    }
}

/// A submenu panel, to hang at `top` beside the main one (`hang_sub`).
fn sub_menu(id: &'static str) -> Popover {
    Popover::new(id).menu().submenu().w(px(MENU_W))
}

/// `sub` beside the main menu, its top at `top`: on the right, or on the left when the right
/// has no room (Radix's collision handling, `design::beside`).
fn hang_sub(top: f32, sub: Popover) -> AnyElement {
    crate::design::beside_in(MENU_W, top, SUB_DX, sub)
}

fn item(id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>) -> MenuItem {
    row(id, icon_name, label, false, false)
}

/// A destructive row: red label and glyph.
fn danger_row(id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>) -> MenuItem {
    MenuItem::new(id).icon(icon_name).label(crate::settings::label(label.into())).destructive(true)
}

/// A click: close the menu, then run `a` exactly as its shortcut would.
fn fire<A: Action + Clone + 'static>(cx: &Context<Editor>, a: A) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        e.menu = None;
        window.dispatch_action(Box::new(a.clone()), cx);
        cx.notify();
    })
}

/// A click that calls the editor directly, for the items with no action.
fn act<F>(cx: &Context<Editor>, f: F) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static
where
    F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
{
    cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        e.menu = None;
        f(e, window, cx);
        cx.notify();
    })
}

/// Hovering a row opens (`Some`) or closes (`None`) its submenu.
fn hover(s: Option<CtxSub>, cx: &Context<Editor>) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
    crate::design::sub_move(cx.listener(move |e: &mut Editor, _: &MouseMoveEvent, _, cx| {
        if let Some(Menu::Ctx { sub, .. }) = &mut e.menu
            && *sub != s
        {
            *sub = s;
            cx.notify();
        }
    }))
}

/// A row that runs an action.
fn fire_row<A: Action + Clone + 'static>(cx: &Context<Editor>, id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>, a: A) -> MenuItem {
    item(id, icon_name, label).on_mouse_move(hover(None, cx)).on_mouse_down(MouseButton::Left, fire(cx, a))
}

/// A row of the open submenu `s`: hovering it keeps that submenu (a main row's `hover(None)`
/// would shut it under the pointer, #567).
fn sub_fire<A: Action + Clone + 'static>(cx: &Context<Editor>, s: CtxSub, id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>, a: A) -> MenuItem {
    item(id, icon_name, label).on_mouse_move(hover(Some(s), cx)).on_mouse_down(MouseButton::Left, fire(cx, a))
}

/// `sub_fire` for a row that runs editor code.
fn sub_act<F>(cx: &Context<Editor>, s: CtxSub, id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>, f: F) -> MenuItem
where
    F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
{
    item(id, icon_name, label).on_mouse_move(hover(Some(s), cx)).on_mouse_down(MouseButton::Left, act(cx, f))
}

/// A row that runs editor code.
fn act_row<F>(cx: &Context<Editor>, id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>, f: F) -> MenuItem
where
    F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
{
    item(id, icon_name, label).on_mouse_move(hover(None, cx)).on_mouse_down(MouseButton::Left, act(cx, f))
}

/// A destructive row that runs editor code.
fn danger_act<F>(cx: &Context<Editor>, id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>, f: F) -> MenuItem
where
    F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
{
    danger_row(id, icon_name, label).on_mouse_move(hover(None, cx)).on_mouse_down(MouseButton::Left, act(cx, f))
}

/// A row that opens a submenu.
fn sub_row(cx: &Context<Editor>, id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>, s: CtxSub, open: bool) -> MenuItem {
    row(id, icon_name, label, true, open).on_mouse_move(hover(Some(s), cx))
}

/// 拼写和语法's rows over a flagged word's menu: a grammar issue's explanation,
/// the corrections (each replaces the word), 学习拼写 and 忽略.
fn spell_rows(mut p: Panel, m: &super::proof::SpellMenu, cx: &Context<Editor>) -> Panel {
    use crate::spelling::Kind;
    use crate::design::color;
    if m.kind == Kind::Grammar && !m.detail.is_empty() {
        p = p.push(div().pl(px(36.)).pr(px(8.)).py(px(4.)).text_size(px(12.)).line_height(px(16.)).text_color(color::muted_foreground()).child(m.detail.clone()));
    }
    if m.guesses.is_empty() {
        let none = if m.kind == Kind::Grammar { crate::settings::tr("无语法建议", "No Grammar Suggestions") } else { crate::settings::tr("无拼写建议", "No Guesses Found") };
        p = p.push(MenuItem::new("ctx-sp-none").label(none).inset().disabled(true));
    }
    for (i, g) in m.guesses.iter().enumerate() {
        let g = g.clone();
        p = p.push(MenuItem::new(("ctx-sp-guess", i)).label(g.clone()).inset().on_mouse_move(hover(None, cx))
            .on_mouse_down(MouseButton::Left, act(cx, move |e, window, cx| e.spell_replace(&g, window, cx))));
    }
    p = p.rule();
    if m.kind == Kind::Spelling {
        p = p.push(act_row(cx, "ctx-sp-learn", "check", crate::settings::tr("学习拼写", "Learn Spelling"), |e, _, cx| e.spell_learn(cx)));
    }
    let ignore = if m.kind == Kind::Grammar { crate::settings::tr("忽略语法", "Ignore Grammar") } else { crate::settings::tr("忽略拼写", "Ignore Spelling") };
    p.push(act_row(cx, "ctx-sp-ignore", "eye", ignore, |e, _, cx| e.spell_ignore(cx)))
}

/// 转换为's rows: 正文 through 标题 3, lists, 引用, 代码块 (by kind, not label).
fn turn_items() -> impl Iterator<Item = (usize, &'static TurnItem)> {
    TURN_ITEMS.iter().enumerate().filter(|(_, t)| !t.action.is_empty() && !matches!((t.kind)(), BlockKind::Heading { level: 4.., .. }))
}

impl Editor {
    /// 删除评论, on commented words: the thread under the right-click gone (撤销 in its toast).
    fn ctx_comment_row(&self, cx: &Context<Self>) -> Option<MenuItem> {
        let id = self.cm.ctx_thread.clone()?;
        Some(danger_act(cx, "ctx-del-comment", "trash-2", crate::settings::tr("删除评论", "Delete comment"), move |e, window, cx| {
            e.delete_thread(&id, None, window, cx);
        }))
    }

    /// The right-click menu at `pos` (page coordinates).
    pub(super) fn ctx_menu(&self, pos: Point<Pixels>, kind: CtxKind, sub: Option<CtxSub>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut p = Panel::new();
        // The caret menu's rows, top down: 粘贴 / 粘贴为纯文本 / 全选, a rule,
        // 插入, a rule, 转换为, 对齐, 上移块, 下移块. Each submenu hangs at its
        // own row, so these follow the same constants the panel is built from.
        let (insert_y, turn_y, align_y) = (MENU_PAD_Y + 3. * MENU_ROW_H + SEP_H, MENU_PAD_Y + 4. * MENU_ROW_H + 2. * SEP_H, MENU_PAD_Y + 5. * MENU_ROW_H + 2. * SEP_H);

        match kind {
            CtxKind::Selection => {
                if let Some(m) = self.spell_menu() { p = spell_rows(p, m, cx).rule() }
                p = p
                    .push(fire_row(cx, "ctx-cut", "scissors", crate::settings::text("剪切"), k::Cut))
                    .push(fire_row(cx, "ctx-copy", "copy", crate::settings::text("复制"), k::Copy))
                    .push(fire_row(cx, "ctx-paste", "import", crate::settings::text("粘贴"), k::Paste))
                    .push(fire_row(cx, "ctx-paste-plain", "baseline", crate::settings::text("粘贴为纯文本"), k::PastePlain))
                    .rule()
                    .push(fire_row(cx, "ctx-md", "export", crate::settings::text("复制为 Markdown"), k::CopyMarkdown))
                    .push(fire_row(cx, "ctx-all", "batch", crate::settings::text("全选"), k::SelectAll))
                    .rule()
                    .push(fire_row(cx, "ctx-link", "link", crate::settings::text("插入链接"), k::Link))
                    .push(fire_row(cx, "ctx-code", "code", crate::settings::text("行内代码"), k::InlineCode))
                    .push(fire_row(cx, "ctx-comment", "comment", crate::settings::text("评论"), k::AddComment));
                if let Some(r) = self.ctx_comment_row(cx) { p = p.push(r) }
                p = p
                    .push(
                        danger_row("ctx-delete", "trash-2", crate::settings::text("删除"))
                            .on_mouse_move(hover(None, cx))
                            .on_mouse_down(MouseButton::Left, fire(cx, k::Delete)),
                    );
            }
            CtxKind::ReadOnly { sel } => {
                if sel {
                    p = p
                        .push(fire_row(cx, "ctx-copy", "copy", crate::settings::text("复制"), k::Copy))
                        .push(fire_row(cx, "ctx-md", "export", crate::settings::text("复制为 Markdown"), k::CopyMarkdown))
                        // a comment is not an edit: reading mode takes it
                        .push(fire_row(cx, "ctx-comment", "comment", crate::settings::text("评论"), k::AddComment));
                }
                p = p.push(fire_row(cx, "ctx-all", "batch", crate::settings::text("全选"), k::SelectAll));
                if let Some(r) = self.ctx_comment_row(cx) { p = p.rule().push(r) }
            }
            CtxKind::Caret | CtxKind::Title => {
                p = p
                    .push(fire_row(cx, "ctx-paste", "import", crate::settings::text("粘贴"), k::Paste))
                    .push(fire_row(cx, "ctx-paste-plain", "baseline", crate::settings::text("粘贴为纯文本"), k::PastePlain))
                    .push(fire_row(cx, "ctx-all", "batch", crate::settings::text("全选"), k::SelectAll))
                    .rule()
                    .push(sub_row(cx, "ctx-insert", "plus", crate::settings::text("插入"), CtxSub::Insert, sub == Some(CtxSub::Insert)));
                if kind == CtxKind::Caret {
                    p = p
                        .rule()
                        // 转换为 / 对齐 / the two block moves: what a caret can do
                        // to its own paragraph.
                        .push(sub_row(cx, "ctx-turn", "type", crate::settings::text("转换为"), CtxSub::Turn, sub == Some(CtxSub::Turn)))
                        .when(!self.markdown, |p| p.push(sub_row(cx, "ctx-align", "align-left", crate::settings::text("对齐"), CtxSub::Align, sub == Some(CtxSub::Align))))
                        .push(fire_row(cx, "ctx-up", "caret-up", crate::settings::text("上移块"), k::MoveBlockUp))
                        .push(fire_row(cx, "ctx-down", "caret-down", crate::settings::text("下移块"), k::MoveBlockDown));
                    if let Some(r) = self.ctx_comment_row(cx) { p = p.rule().push(r) }
                }
            }
            CtxKind::Cell { block, row, col } => {
                // 合并 needs the cell selection the user made: right-clicking
                // inside it leaves it alone, so it is still there to merge.
                // Markdown tables have no merged cells.
                let merge = !self.markdown && self.core.cell_range().is_some_and(|(t, r)| {
                    t == block && r.contains(row, col) && self.core.selected_cells().len() >= 2
                });
                let split = self
                    .core
                    .table(block)
                    .and_then(|t| t.rows.get(row).and_then(|r| r.get(col)))
                    .is_some_and(|c| !self.markdown && (c.colspan > 1 || c.rowspan > 1));
                p = p
                    .push(act_row(cx, "ctx-row-above", "row-insert-above", crate::settings::text("上方插入行"), move |e, window, cx| {
                        e.core.table_insert(block, false, row);
                        e.changed(window, cx);
                    }))
                    .push(act_row(cx, "ctx-row-below", "row-insert-below", crate::settings::text("下方插入行"), move |e, window, cx| {
                        e.core.table_insert(block, false, row + 1);
                        e.changed(window, cx);
                    }))
                    .push(act_row(cx, "ctx-col-left", "col-insert-left", crate::settings::text("左侧插入列"), move |e, window, cx| {
                        e.core.table_insert(block, true, col);
                        e.changed(window, cx);
                    }))
                    .push(act_row(cx, "ctx-col-right", "col-insert-right", crate::settings::text("右侧插入列"), move |e, window, cx| {
                        e.core.table_insert(block, true, col + 1);
                        e.changed(window, cx);
                    }))
                    .rule();
                // 自动换行: this column's, or every selected column's when it is among them
                let cols = self.core.cell_range().filter(|(t, r)| *t == block && (r.left..=r.right).contains(&col)).map_or(col..col + 1, |(_, r)| r.left..r.right + 1);
                let wraps = !self.core.table(block).is_some_and(|t| t.nowrap(col));
                p = p.push(item("ctx-wrap", "wrap-text", crate::settings::text("自动换行")).switch(wraps).on_mouse_move(hover(None, cx)).on_mouse_down(MouseButton::Left, act(cx, move |e, window, cx| {
                    if e.core.table_set_nowrap(block, cols.clone(), wraps) { e.changed(window, cx); }
                })))
                .rule();
                if merge {
                    p = p.push(act_row(cx, "ctx-merge", "merge-cells", crate::settings::text("合并单元格"), move |e, window, cx| {
                        e.core.table_merge();
                        e.changed(window, cx);
                    }));
                }
                if split {
                    p = p.push(act_row(cx, "ctx-split", "split-cells", crate::settings::text("拆分单元格"), move |e, window, cx| {
                        let s = CellSel { table: block, anchor: (row, col), head: (row, col), kind: CellSelKind::Range };
                        e.core.select_cells(s);
                        e.core.table_unmerge();
                        e.changed(window, cx);
                    }));
                }
                p = p.push(act_row(cx, "ctx-clear", "minus", crate::settings::text("清空内容"), move |e, window, cx| {
                    // The core clears the cell selection, so select this one
                    // cell, clear it and put the old selection back.
                    let (sel, cells, blocks) = (e.core.sel, e.core.cell_sel, e.core.block_sel);
                    let s = CellSel { table: block, anchor: (row, col), head: (row, col), kind: CellSelKind::Range };
                    e.core.select_cells(s);
                    e.core.table_clear_cells();
                    (e.core.sel, e.core.cell_sel, e.core.block_sel) = (sel, cells, blocks);
                    e.changed(window, cx);
                }));
                p = p
                    .rule()
                    .push(danger_act(cx, "ctx-del-row", "trash-2", crate::settings::text("删除行"), move |e, window, cx| {
                        let s = CellSel { table: block, anchor: (row, 0), head: (row, 0), kind: CellSelKind::Rows };
                        e.core.select_cells(s);
                        e.core.table_delete_selected();
                        e.changed(window, cx);
                    }))
                    .push(danger_act(cx, "ctx-del-col", "trash-2", crate::settings::text("删除列"), move |e, window, cx| {
                        let s = CellSel { table: block, anchor: (0, col), head: (0, col), kind: CellSelKind::Cols };
                        e.core.select_cells(s);
                        e.core.table_delete_selected();
                        e.changed(window, cx);
                    }))
                    .push(danger_act(cx, "ctx-del-table", "trash-2", crate::settings::text("删除表格"), move |e, window, cx| {
                        e.block_menu_action(block, BlockAct::Delete, window, cx);
                    }));
            }
        }

        // The open submenu, hung beside the row that opened it.
        let sub_el: Option<AnyElement> = match (kind, sub) {
            (CtxKind::Caret | CtxKind::Title, Some(CtxSub::Insert)) => Some(hang_sub(
                insert_y,
                sub_menu("ctx-insert-sub")
                    .child(sub_fire(cx, CtxSub::Insert, "ctx-ins-link", "link", crate::settings::text("链接"), k::Link))
                    .child(sub_fire(cx, CtxSub::Insert, "ctx-ins-table", "table", crate::settings::text("表格"), k::InsertTable))
                    .child(sub_fire(cx, CtxSub::Insert, "ctx-ins-divider", "divider", crate::settings::text("分隔线"), k::InsertDivider))
                    // A Markdown file can't keep a reminder.
                    .when(!self.markdown, |m| m.child(sub_fire(cx, CtxSub::Insert, "ctx-ins-reminder", "reminder", crate::settings::text("提醒"), k::InsertReminder))),
            )),
            (CtxKind::Caret, Some(CtxSub::Turn)) => {
                // 正文 through 标题 3, lists, 引用, 代码块: 标题 4–9 and 高亮块
                // stay in the handle menu, which can hold a whole grid.
                let mut m = sub_menu("ctx-turn-sub");
                for (i, it) in turn_items() {
                    let kind = (it.kind)();
                    m = m.child(sub_act(cx, CtxSub::Turn, ("ctx-turn", i), it.icon, crate::settings::text(it.label), move |e, window, cx| {
                        e.turn(kind.clone(), false, window, cx);
                    }));
                }
                Some(hang_sub(turn_y, m))
            }
            (CtxKind::Caret, Some(CtxSub::Align)) => Some(hang_sub(
                align_y,
                sub_menu("ctx-align-sub")
                    .child(sub_fire(cx, CtxSub::Align, "ctx-al-left", "align-left", crate::settings::text("左对齐"), k::AlignLeft))
                    .child(sub_fire(cx, CtxSub::Align, "ctx-al-center", "align-center", crate::settings::text("居中对齐"), k::AlignCenter))
                    .child(sub_fire(cx, CtxSub::Align, "ctx-al-right", "align-right", crate::settings::text("右对齐"), k::AlignRight)),
            )),
            _ => None,
        };

        let el = div()
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(p.div)
            .children(sub_el);
        Some(at(pos, Anchor::TopLeft, el))
    }
}

#[cfg(test)]
mod tests {
    use super::{BlockKind, turn_items};

    #[test]
    fn turn_into_leaves_deep_headings_and_callouts_to_the_handle_menu() {
        let kinds: Vec<BlockKind> = turn_items().map(|(_, t)| (t.kind)()).collect();
        assert!(kinds.iter().any(|k| matches!(k, BlockKind::Heading { level: 3, .. })));
        assert!(!kinds.iter().any(|k| matches!(k, BlockKind::Heading { level: 4.., .. } | BlockKind::Callout { .. })));
        assert!(kinds.iter().any(|k| matches!(k, BlockKind::Code { .. })) && kinds.contains(&BlockKind::Quote));
    }
}
