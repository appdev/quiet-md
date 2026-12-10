//! The sidebar's tree from the keyboard (WAI-ARIA's tree view, VS Code's Explorer): with the keys
//! on the sidebar (`Workspace::sidebar_keys`) a cursor row takes ↑ ↓ Home End Page Up / Down, → opens
//! a folder or goes to its first row, ← shuts it or goes to its parent, ↩ opens the row (the page
//! then has the keys), Space opens it and keeps them here, F2 renames, ⇧F10 or the menu key opens
//! its menu. F6 brings the keys here with the cursor on the open page's row. The cursor row shows
//! the focus ring while the keyboard moved last. See docs/design/FOCUS.md.
use crate::app::{RowMenu, Workspace};
use gpui::*;

/// Where `key` takes the cursor at `at` among rows of `depths`; `opens(i)` / `open(i)`: row `i` has
/// rows inside, and they show. `Err(true)`: open row `at`; `Err(false)`: shut it.
pub fn tree_step(depths: &[usize], at: Option<usize>, key: &str, opens: impl Fn(usize) -> bool, open: impl Fn(usize) -> bool) -> Option<Result<usize, bool>> {
    let n = depths.len();
    if n == 0 { return None }
    let Some(i) = at.filter(|&i| i < n) else { return Some(Ok(if key == "end" || key == "up" { n - 1 } else { 0 })) };
    const PAGE: usize = 10;
    Some(match key {
        "down" => Ok((i + 1).min(n - 1)),
        "up" => Ok(i.saturating_sub(1)),
        "home" => Ok(0),
        "end" => Ok(n - 1),
        "pagedown" => Ok((i + PAGE).min(n - 1)),
        "pageup" => Ok(i.saturating_sub(PAGE)),
        "right" if opens(i) && !open(i) => Err(true),
        "right" if opens(i) => Ok(if i + 1 < n && depths[i + 1] > depths[i] { i + 1 } else { i }),
        "right" => Ok(i),
        "left" if opens(i) && open(i) => Err(false),
        "left" => Ok((0..i).rev().find(|&j| depths[j] < depths[i]).unwrap_or(i)),
        _ => return None,
    })
}

impl Workspace {
    /// The row the cursor is on, among `rows`: where it was, else the open page's or folder's, else none.
    fn tree_at(&self, rows: &[(String, usize)]) -> Option<usize> {
        let pick = |id: &Option<String>| id.as_ref().and_then(|id| rows.iter().position(|r| &r.0 == id));
        pick(&self.tree_cursor).or_else(|| pick(&self.current)).or_else(|| pick(&self.folder_current))
    }

    /// F6 into the sidebar: the keys here, the cursor on the open page's row (or where it was).
    pub(crate) fn enter_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.tree_rows();
        let Some(i) = self.tree_at(&rows).or((!rows.is_empty()).then_some(0)) else { return false };
        self.tree_cursor = Some(rows[i].0.clone());
        self.tree_reveal(i);
        window.focus(&self.focus, cx);
        crate::design::focus::show(window);
        cx.notify();
        true
    }

    /// A key with the keys on the sidebar: true when the tree took it.
    pub(crate) fn tree_key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.sidebar_open || self.focus_mode.on() || self.rename.is_some() || self.row_menu.is_some() || self.create_menu.is_some() { return false }
        let m = &k.modifiers;
        let menu = (k.key == "f10" && m.shift && !m.platform && !m.control && !m.alt) || k.key == "menu";
        if !menu && (m.modified() && !(m.shift && k.key == "f10")) { return false }
        let rows = self.tree_rows();
        let at = self.tree_at(&rows);
        let id_at = |i: usize| rows[i].0.clone();
        match k.key.as_str() {
            "enter" | "space" | "f2" if at.is_some() => {
                let id = id_at(at.unwrap());
                match k.key.as_str() {
                    "f2" => self.start_rename(&id, window, cx),
                    "space" => { self.sidebar_click(&id, window, cx); window.focus(&self.focus, cx); }
                    _ => self.sidebar_click(&id, window, cx),
                }
                cx.notify();
                return true;
            }
            _ if menu => {
                let Some(i) = at else { return false };
                let Some(b) = self.tree_row_box(i) else { return false };
                let pos = point(b.left() + px(24.), b.bottom());
                self.row_menu = Some(RowMenu { id: id_at(i), pos, corner: Anchor::TopLeft, sub: false, batch: false, from: None });
                cx.notify();
                return true;
            }
            _ => {}
        }
        let depths: Vec<usize> = rows.iter().map(|r| r.1).collect();
        let Some(step) = tree_step(&depths, at, &k.key, |i| self.tree_opens(&rows[i].0), |i| self.expanded.contains(&rows[i].0)) else { return false };
        match step {
            Ok(i) => { self.tree_cursor = Some(id_at(i)); self.tree_reveal(i); }
            Err(open) => {
                let id = id_at(at.unwrap());
                if open { crate::folder_page::release_visits(Some(&id)); self.expanded.insert(id.clone()); }
                else if !(crate::local_folders::single_workspace() && crate::shared_store::top_of_row(&id).is_some()) { self.expanded.remove(&id); }
                self.tree_cursor = Some(id);
            }
        }
        cx.notify();
        true
    }

    /// The row the focus ring goes on this frame, if any.
    pub(crate) fn tree_ring(&self, window: &Window) -> Option<String> {
        (crate::design::focus::visible() && self.focus.is_focused(window)).then(|| self.tree_cursor.clone()).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::tree_step;

    #[test]
    fn arrows_walk_the_tree() {
        // a/ (open) ▸ a1, a2/ (shut) ; b
        let d = [0, 1, 1, 0];
        let opens = |i: usize| i == 0 || i == 2;
        let open = |i: usize| i == 0;
        assert_eq!(tree_step(&d, Some(0), "down", opens, open), Some(Ok(1)));
        assert_eq!(tree_step(&d, Some(3), "down", opens, open), Some(Ok(3)), "stays at the end");
        assert_eq!(tree_step(&d, Some(0), "right", opens, open), Some(Ok(1)), "an open folder: its first row");
        assert_eq!(tree_step(&d, Some(2), "right", opens, open), Some(Err(true)), "a shut one opens");
        assert_eq!(tree_step(&d, Some(0), "left", opens, open), Some(Err(false)), "an open one shuts");
        assert_eq!(tree_step(&d, Some(1), "left", opens, open), Some(Ok(0)), "inside: to the parent");
        assert_eq!(tree_step(&d, Some(3), "left", opens, open), Some(Ok(3)));
        assert_eq!(tree_step(&d, None, "down", opens, open), Some(Ok(0)));
        assert_eq!(tree_step(&d, None, "up", opens, open), Some(Ok(3)));
        assert_eq!(tree_step(&d, Some(1), "x", opens, open), None);
    }
}
