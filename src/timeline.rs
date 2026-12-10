//! 改动记录 in the app (docs/design/agent-safety-net.md): the question 「用 Git 记录这个文件夹的改动？」
//! after an agent wrote to a folder nobody answered for, the user's own edits committed as 「你」 once
//! the typing stops a while, the page that lists each round with 撤回这次改动, the bars for a revert's
//! files changed again since, and a save that merged a change made outside.
//! The history itself is `fdl_core::git_history`; this file only asks, schedules and shows.

#![cfg_attr(target_family = "wasm", allow(dead_code))]

use crate::app::Workspace;
#[cfg(not(target_family = "wasm"))]
use crate::design::{Avatar, Button, ButtonSize, Dialog, R, color, geo, scrim};
#[cfg(not(target_family = "wasm"))]
use crate::settings::tr;
#[cfg(not(target_family = "wasm"))]
use fdl_core::git_history::{self, Change, Choices, History, Kind};
#[cfg(not(target_family = "wasm"))]
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

/// How long the typing stops before the user's edits become one commit.
const IDLE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct State {
    /// The one-shot timer for the user's commit, reset by each save (no polling).
    idle: Option<Task<()>>,
    /// Saved since the last 「你」 commit: folder → its library id and the files.
    dirty: Dirty,
    /// Folders with a history, by library id (`git_history::find`), looked at once.
    known: HashMap<String, bool>,
    /// Asked about this run already (once a folder a session).
    asked: HashSet<String>,
    /// `git-history.json` as last read (its modified time): the question is looked for only when it changed.
    choices_seen: Option<web_time::SystemTime>,
    /// The question on screen.
    pub ask: Option<Ask>,
    /// 改动记录: the rounds, newest first, as the page last read them.
    pub rows: Vec<Row>,
    /// The round whose files are shown, and their diffs.
    pub open: Option<String>,
    pub files: Vec<FileRow>,
    /// A revert's files changed again since: (commit, folder, path), each with its bar.
    pub conflicts: Vec<(String, PathBuf, String, String)>,
    /// Some folder has a history: 设置 lists 改动记录.
    pub any: bool,
    busy: bool,
}

#[derive(Clone)]
pub struct Ask { pub library: String, pub folder: PathBuf, pub name: String, pub agent: String }

#[derive(Clone)]
pub struct Row {
    pub id: String,
    pub author: String,
    pub message: String,
    pub time: i64,
    pub folder: PathBuf,
    pub library: String,
    pub files: usize,
    /// What it did (`git_history::Kind`), and the one file it changed, if one: the title is worded from these.
    #[cfg(not(target_family = "wasm"))]
    pub kind: fdl_core::git_history::Kind,
    pub one: Option<String>,
    /// That file's document title, looked up once the list is read.
    pub doc: Option<String>,
    /// Ours (not the user's own `git commit`): 撤回这次改动 is offered.
    pub ours: bool,
    /// Already undone by a later commit.
    pub reverted: bool,
}

#[derive(Clone)]
pub struct FileRow { pub path: String, pub what: &'static str, pub lines: Vec<fdl_core::diff::Line> }

type Dirty = BTreeMap<PathBuf, (String, BTreeSet<String>)>;

/// The user's saved edits as one commit per folder, 「你」 the author (off the window's thread).
#[cfg(not(target_family = "wasm"))]
fn commit_dirty(dirty: Dirty) {
    for (dir, (lib, paths)) in dirty {
        let paths: Vec<String> = paths.into_iter().collect();
        if let Ok(Some(h)) = History::open(&dir, &lib) && let Err(e) = h.commit_paths("你", &git_history::edit_message(&paths), &paths) {
            crate::logging::write(&format!("history: committing {}: {e:#}", dir.display()));
        }
    }
}

/// The open folders: directory, key, library id.
#[cfg(not(target_family = "wasm"))]
fn folders(w: &Workspace) -> Vec<(PathBuf, String, String)> {
    w.store.top_keys_dirs().into_iter().filter_map(|(key, dir)| {
        let id = w.store.with(Some(&crate::shared_store::top_row(&key)), |s| Ok(s.library_id())).ok().filter(|i| !i.is_empty())
            .or_else(|| git_history::library_id(&dir))?;
        Some((dir, key, id))
    }).collect()
}

/// A row's title in the interface's language, from what the commit did and the document it changed;
/// the user's own `git commit` keeps its subject.
#[cfg(not(target_family = "wasm"))]
fn row_title(r: &Row) -> String {
    let (doc, n) = (r.doc.as_deref(), r.files);
    match (r.kind, doc) {
        (Kind::Start, _) => tr("开始记录这个文件夹的改动", "Started recording this folder’s changes").to_string(),
        (Kind::Edit, Some(d)) => crate::localized_format!("改了「{}」", "Changed “{}”", d),
        (Kind::Edit, None) if n == 0 => tr("改了这个文件夹", "Changed this folder").to_string(),
        (Kind::Edit, None) => crate::localized_count!(n, "改了 {} 篇", "Changed {} note", "Changed {} notes", n),
        (Kind::Outside, Some(d)) => crate::localized_format!("「{}」在轻羽之外改过", "“{}” changed outside QingYu", d),
        (Kind::Outside, None) => crate::localized_count!(n, "{} 篇在轻羽之外改过", "{} note changed outside QingYu", "{} notes changed outside QingYu", n),
        (Kind::Undo, Some(d)) => crate::localized_format!("撤回了对「{}」的改动", "Undid the change to “{}”", d),
        (Kind::Undo, None) => crate::localized_count!(n, "撤回了 {} 篇的改动", "Undid the change to {} note", "Undid the changes to {} notes", n),
        (Kind::Other, _) => r.message.clone(),
    }
}

/// An author as the interface names them: the agents by their own names, ours in its language.
#[cfg(not(target_family = "wasm"))]
fn author_name(author: &str) -> String {
    match author {
        "你" => tr("你", "You").to_string(),
        "命令行" => tr("命令行", "Command line").to_string(),
        "同步" => tr("同步", "Sync").to_string(),
        "其他程序" => tr("其他程序", "Another app").to_string(),
        a => a.to_string(),
    }
}

#[cfg(not(target_family = "wasm"))]
fn name(dir: &std::path::Path) -> String { dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }

#[cfg(not(target_family = "wasm"))]
impl Workspace {
    /// Whether some open folder has a history (设置's 改动记录 row), looked at again when asked.
    pub(crate) fn history_look(&mut self) -> bool {
        let list = folders(self);
        self.timeline.known = list.iter().map(|(dir, _, id)| (id.clone(), git_history::find(dir, id).is_some())).collect();
        self.timeline.any = self.timeline.known.values().any(|v| *v);
        self.timeline.any
    }

    /// A save of `id` went through: its folder's history, if it has one, gets the file in the
    /// user's next commit, made once the typing has stopped `IDLE`. Then the merge the save may
    /// have made with a change outside goes into the editor (`Store::take_outside_merge`).
    pub(crate) fn history_saved(&mut self, id: &str, cx: &mut Context<Self>) {
        self.take_outside_merge(id, cx);
        let Some(file) = self.store.file_path(id) else { return };
        let Some((dir, _, lib)) = folders(self).into_iter().filter(|(d, _, _)| file.starts_with(d)).max_by_key(|(d, _, _)| d.as_os_str().len()) else { return };
        let has = *self.timeline.known.entry(lib.clone()).or_insert_with(|| git_history::find(&dir, &lib).is_some());
        if !has { return }
        let Ok(rel) = file.strip_prefix(&dir) else { return };
        self.timeline.dirty.entry(dir.clone()).or_insert_with(|| (lib, BTreeSet::new())).1.insert(rel.to_string_lossy().replace('\\', "/"));
        self.timeline.idle = Some(cx.spawn(async move |w, cx| {
            cx.background_executor().timer(IDLE).await;
            let _ = w.update(cx, |w, cx| w.commit_mine(cx));
        }));
    }

    /// The user's saved edits as one commit per folder, 「你」 the author, off the window's thread.
    pub(crate) fn commit_mine(&mut self, cx: &mut Context<Self>) {
        let dirty = self.take_dirty();
        if dirty.is_empty() { return }
        cx.background_spawn(async move { commit_dirty(dirty) }).detach();
    }

    /// The edits waiting for the user's commit, the timer stopped: for a task that commits them
    /// itself before its own commit (two writers of our reference at once would race for it).
    fn take_dirty(&mut self) -> Dirty {
        self.timeline.idle = None;
        std::mem::take(&mut self.timeline.dirty)
    }

    /// An agent wrote to a folder nobody answered for (`Choices::asks`, written by the CLI and MCP):
    /// the question, once a folder a session. Writes nobody can name (a sync, iCloud, an import)
    /// leave no ask, so they never bring it up. Cheap when nothing changed: one look at the file's time.
    pub(crate) fn history_maybe_ask(&mut self, cx: &mut Context<Self>) {
        if self.timeline.ask.is_some() { return }
        let stamp = fdl_core::vfs::metadata(Choices::path()).ok().and_then(|m| m.modified().ok());
        if stamp.is_none() || stamp == self.timeline.choices_seen { return }
        self.timeline.choices_seen = stamp;
        let c = Choices::load();
        if c.always { return }
        for (dir, _, lib) in folders(self) {
            if self.timeline.asked.contains(&lib) || c.folders.contains_key(&lib) { continue }
            let Some((agent, _)) = c.asks.get(&lib) else { continue };
            self.timeline.asked.insert(lib.clone());
            self.timeline.ask = Some(Ask { library: lib, name: name(&dir), folder: dir, agent: agent.clone() });
            cx.notify();
            return
        }
    }

    /// The question's answer: 初始化 starts the folder's history (its first commit off the
    /// window's thread), 不用 is remembered, 总是初始化 turns the setting on and starts this one.
    pub(crate) fn history_answer(&mut self, init: bool, always: bool, cx: &mut Context<Self>) {
        let Some(a) = self.timeline.ask.take() else { return };
        if always && let Err(e) = Choices::set_always(true) { crate::logging::write(&format!("history: {e:#}")); }
        if let Err(e) = Choices::set_folder(&a.library, init || always) { crate::logging::write(&format!("history: {e:#}")); }
        self.timeline.choices_seen = fdl_core::vfs::metadata(Choices::path()).ok().and_then(|m| m.modified().ok());
        if init || always { self.history_start(a.folder, a.library, cx); }
        cx.notify();
    }

    /// Start recording a folder: the repository (in the folder, or beside it in the app's data
    /// for a cloud folder) and a first commit of what is there.
    pub(crate) fn history_start(&mut self, dir: PathBuf, lib: String, cx: &mut Context<Self>) {
        let synced = self.store.top_keys_dirs().into_iter().find(|(_, d)| *d == dir).is_some_and(|(k, _)| crate::cloud::Cloud::folder(&k, cx).is_some());
        let task = cx.background_spawn(async move {
            let h = History::init(&dir, &lib, synced)?;
            h.commit("你", &git_history::start_message())?;
            anyhow::Ok(())
        });
        cx.spawn(async move |w, cx| {
            let r = task.await;
            let _ = w.update(cx, |w, cx| {
                match r {
                    Ok(()) => { w.history_look(); w.show_toast_kind(crate::ui::ToastKind::Success, tr("已开始记录改动", "Recording changes"), cx); }
                    Err(e) => w.show_toast_with(crate::design::Toast::new(crate::ui::ToastKind::Error, tr("没能开始记录改动", "Couldn't start recording changes")).description(crate::settings::diagnostic(&format!("{e:#}"))), cx),
                }
                cx.notify();
            });
        }).detach();
    }

    /// 「用 Git 记录这个文件夹的改动？」 (an `AlertDialog`).
    pub(crate) fn render_history_ask(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.timeline.ask.as_ref()?;
        let who = crate::localized_format!("{} 刚改了「{}」里的文档。Agent 的每次改动都能查看和撤回。", "{} just changed notes in “{}”. Every change an agent makes can be looked at and undone.", a.agent, a.name);
        let footer = div().flex().justify_end().gap(px(8.))
            .child(Button::outline("history-ask-no").label(tr("不用", "No thanks")).on_click(cx.listener(|w, _, _, cx| w.history_answer(false, false, cx))))
            .child(Button::outline("history-ask-always").label(tr("总是初始化", "Always set up")).on_click(cx.listener(|w, _, _, cx| w.history_answer(true, true, cx))))
            .child(Button::primary("history-ask-yes").label(tr("初始化", "Set up")).on_click(cx.listener(|w, _, _, cx| w.history_answer(true, false, cx))));
        let dialog = Dialog::alert("history-ask").title(tr("用 Git 记录这个文件夹的改动？", "Record this folder's changes with Git?")).description(who)
            .keys(&self.dialog_focus, { let v = cx.entity().downgrade(); move |_, cx| { let _ = v.update(cx, |w, cx| w.history_answer(false, false, cx)); } },
                Some({ let v = cx.entity().downgrade(); move |_: &mut Window, cx: &mut App| { let _ = v.update(cx, |w, cx| w.history_answer(true, false, cx)); } }))
            .footer(footer);
        Some(deferred(scrim().id("history-ask-mask").child(dialog)).with_priority(3).into_any_element())
    }

    // ---- 改动记录

    /// Read the rounds of every folder with a history (the page opened, or a revert made one).
    pub(crate) fn load_changes(&mut self, cx: &mut Context<Self>) {
        let list = folders(self);
        let task = cx.background_spawn(async move {
            let mut rows = vec![];
            for (dir, _, lib) in list {
                let Ok(Some(h)) = History::open(&dir, &lib) else { continue };
                let Ok(log) = h.log(200, None) else { continue };
                let undone: HashSet<String> = log.iter().filter_map(|c| c.reverts.clone()).collect();
                for c in log {
                    let changed = h.changes(&c.id).unwrap_or_default();
                    let one = match changed.as_slice() { [f] => Some(f.path.clone()), _ => None };
                    let kind = if c.ours { Kind::of(&c.message) } else { Kind::Other };
                    rows.push(Row { reverted: undone.iter().any(|u| c.id.starts_with(u.as_str()) || u.starts_with(&c.id)), id: c.id, author: c.author, message: c.message.lines().next().unwrap_or("").to_string(), time: c.time, folder: dir.clone(), library: lib.clone(), files: changed.len(), kind, one, doc: None, ours: c.ours });
                }
            }
            rows.sort_by_key(|r| std::cmp::Reverse(r.time));
            rows
        });
        cx.spawn(async move |w, cx| { let rows = task.await; let _ = w.update(cx, |w, cx| { w.timeline.rows = rows; w.name_changes(); cx.notify() }); }).detach();
    }

    /// The title of the document at `rel` in `dir`, else the file's name without its extension.
    fn doc_title(&self, dir: &std::path::Path, rel: &str) -> String {
        let file = dir.join(rel);
        self.entries.iter().find(|e| self.store.file_path(&e.id).is_some_and(|p| p == file)).map(|e| crate::settings::display_title(&e.title))
            .unwrap_or_else(|| std::path::Path::new(rel).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| rel.to_string()))
    }

    /// The rows that changed one document take its title (one pass over the pages, the list read).
    fn name_changes(&mut self) {
        let wanted: HashMap<PathBuf, usize> = self.timeline.rows.iter().enumerate().filter_map(|(i, r)| r.one.as_ref().map(|p| (r.folder.join(p), i))).collect();
        if wanted.is_empty() { return }
        let mut found: Vec<(usize, String)> = vec![];
        for e in self.entries.iter() {
            if let Some(i) = self.store.file_path(&e.id).and_then(|p| wanted.get(&p)) { found.push((*i, crate::settings::display_title(&e.title).to_string())) }
        }
        // several rows may name one file: each looks it up by path
        let titles: HashMap<PathBuf, String> = found.into_iter().map(|(i, t)| (self.timeline.rows[i].folder.join(self.timeline.rows[i].one.as_deref().unwrap_or_default()), t)).collect();
        for r in &mut self.timeline.rows {
            r.doc = r.one.as_ref().map(|p| titles.get(&r.folder.join(p)).cloned().unwrap_or_else(|| std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone())));
        }
    }

    /// A round picked: its files and what changed in each.
    fn open_change(&mut self, id: String, cx: &mut Context<Self>) {
        if self.timeline.open.as_deref() == Some(id.as_str()) { self.timeline.open = None; self.timeline.files.clear(); cx.notify(); return }
        let Some(row) = self.timeline.rows.iter().find(|r| r.id == id).cloned() else { return };
        self.timeline.open = Some(id.clone());
        self.timeline.files.clear();
        let task = cx.background_spawn(async move {
            let Ok(Some(h)) = History::open(&row.folder, &row.library) else { return vec![] };
            h.changes(&row.id).unwrap_or_default().into_iter().take(50).map(|f| {
                let text = |b: &Option<String>| b.as_deref().and_then(|b| h.blob(b).ok()).map(|v: Vec<u8>| String::from_utf8_lossy(&v).into_owned()).unwrap_or_default();
                let md = !f.path.ends_with(".xml");
                FileRow { lines: fdl_core::diff::diff(&text(&f.before), &text(&f.after), md), path: f.path, what: match f.change { Change::Added => tr("新建", "Added"), Change::Modified => tr("修改", "Changed"), Change::Deleted => tr("删除", "Deleted") } }
            }).collect()
        });
        cx.spawn(async move |w, cx| { let files = task.await; let _ = w.update(cx, |w, cx| if w.timeline.open.as_deref() == Some(id.as_str()) { w.timeline.files = files; cx.notify() }); }).detach();
    }

    /// 撤回这次改动: what is typed is saved, the files the round left untouched since go back,
    /// and the rest wait on a bar each (保留现在的 / 还原到改动前).
    fn revert_change(&mut self, id: String, cx: &mut Context<Self>) {
        if self.timeline.busy { return }
        let Some(row) = self.timeline.rows.iter().find(|r| r.id == id).cloned() else { return };
        if !self.flush(cx) { return }
        let dirty = self.take_dirty();
        self.timeline.busy = true;
        let task = cx.background_spawn(async move {
            commit_dirty(dirty);
            let h = History::open(&row.folder, &row.library)?.ok_or_else(|| anyhow::anyhow!("no history"))?;
            let paths: Vec<String> = h.changes(&row.id)?.into_iter().map(|f| f.path).collect();
            h.commit_paths("你", &git_history::outside_message(), &paths)?;
            anyhow::Ok((row, h.revert(&id, "你", &[])?))
        });
        cx.spawn(async move |w, cx| {
            let r = task.await;
            let _ = w.update(cx, |w, cx| {
                w.timeline.busy = false;
                match r {
                    Ok((row, done)) => {
                        for p in &done.conflicts { w.timeline.conflicts.push((row.id.clone(), row.folder.clone(), row.library.clone(), p.clone())); }
                        let t = if done.conflicts.is_empty() { tr("已撤回这次改动", "Change undone").to_string() }
                            else if done.restored.is_empty() { tr("这次改动的文件之后又改过，等你选", "Its files changed again since; pick for each").to_string() }
                            else { crate::localized_count!(done.conflicts.len(), "已撤回，{} 个文件之后又改过，等你选", "Undone; {} file changed since waits for you", "Undone; {} files changed since wait for you", done.conflicts.len()) };
                        w.show_toast_kind(crate::ui::ToastKind::Success, &t, cx);
                        w.load_changes(cx);
                    }
                    Err(e) => w.show_toast_with(crate::design::Toast::new(crate::ui::ToastKind::Error, tr("没能撤回", "Couldn't undo")).description(crate::settings::diagnostic(&format!("{e:#}"))), cx),
                }
                cx.notify();
            });
        }).detach();
    }

    /// A revert's bar picked: 还原到改动前 puts the file back as it was before the round all the
    /// same (a commit of its own); 保留现在的 leaves it.
    fn settle(&mut self, ix: usize, back: bool, cx: &mut Context<Self>) {
        if ix >= self.timeline.conflicts.len() { return }
        let (id, dir, lib, path) = self.timeline.conflicts.remove(ix);
        if back {
            if !self.flush(cx) { return }
            let dirty = self.take_dirty();
            cx.background_spawn(async move {
                commit_dirty(dirty);
                if let Ok(Some(h)) = History::open(&dir, &lib) && let Err(e) = h.take_back(&id, &path, "你") { crate::logging::write(&format!("history: {e:#}")); }
            }).detach();
        }
        cx.notify();
    }

    /// 设置 › 改动记录.
    /// 「你」 as the account shows the user (their picture when signed in); an agent on a solid circle
    /// of its own colour under its initial, the colour the comments give the same name.
    fn author_avatar(&self, author: &str, cx: &App) -> Avatar {
        use fdl_core::remote::cloud::status::AccountState;
        if author == "你" {
            let picture = match &crate::cloud::Cloud::status(cx).account { AccountState::SignedIn { picture, .. } => picture.clone(), _ => None };
            return Avatar::new(&author_name(author)).picture(picture).sized(24.)
        }
        Avatar::new(author).tinted(author).sized(24.)
    }

    pub(crate) fn changes_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let g = geo();
        let mut col = div().w_full().flex().flex_col().gap(px(g.section_gap));
        for (i, (_, dir, _, path)) in self.timeline.conflicts.iter().enumerate() {
            let path = self.doc_title(dir, path);
            col = col.child(div().id(("history-conflict", i)).w_full().px(px(14.)).py(px(10.)).rounded(px(R - 2.)).bg(color::warning_soft()).flex().flex_col().gap(px(8.))
                .child(div().flex().items_center().gap(px(8.)).child(crate::design::StatusDot::new())
                    .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(crate::localized_format!("「{}」在这次改动之后又改过，没有撤回", "“{}” changed again since, so it wasn’t undone", path))))
                .child(div().flex().gap(px(8.))
                    .child(Button::outline(("history-keep", i)).sized(ButtonSize::Sm).label(tr("保留现在的", "Keep it as it is")).on_click(cx.listener(move |w, _, _, cx| w.settle(i, false, cx))))
                    .child(Button::outline(("history-back", i)).sized(ButtonSize::Sm).label(tr("还原到改动前", "Put it back as before")).on_click(cx.listener(move |w, _, _, cx| w.settle(i, true, cx))))));
        }
        let mut list = crate::design::Card::new("history-list").w_full().overflow_hidden();
        if self.timeline.rows.is_empty() {
            list = list.child(div().p(px(24.)).flex().justify_center().text_color(color::muted_foreground()).child(tr("还没有改动", "No changes yet")));
        }
        let n = self.timeline.rows.len();
        for (i, r) in self.timeline.rows.iter().enumerate() {
            let open = self.timeline.open.as_deref() == Some(r.id.as_str());
            let id = r.id.clone();
            let id2 = r.id.clone();
            let can_undo = r.ours && !r.reverted && !matches!(r.kind, Kind::Start | Kind::Undo);
            let group = SharedString::from(format!("history-row-g-{}", r.id));
            let row = div().id(SharedString::from(format!("history-row-{}", r.id))).group(group.clone()).w_full().px(px(14.)).py(px(10.)).flex().items_center().gap(px(10.)).cursor_pointer()
                .hover(|s| s.bg(color::accent())).when(open, |d| d.bg(color::accent()))
                .on_click(cx.listener(move |w, _, _, cx| w.open_change(id.clone(), cx)))
                .child(self.author_avatar(&r.author, cx))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().text_size(px(g.text)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).truncate().child(row_title(r)))
                    .child(div().text_size(px(12.)).text_color(color::muted_foreground()).truncate()
                        .child(format!("{} · {} · {}", author_name(&r.author), name(&r.folder), crate::editor::comment_when(r.time.max(0) as u64 * 1000)))))
                .when(r.reverted, |d| d.child(div().flex_none().text_size(px(12.)).text_color(color::muted_foreground()).child(tr("已撤回", "Undone"))))
                // shown on the row the pointer is over, or the one picked: a button on every row weighs the list down
                .when(can_undo, |d| d.child(div().flex_none().when(!open, |d| d.invisible().group_hover(group.clone(), |s| s.visible()))
                    .child(Button::outline(SharedString::from(format!("history-undo-{}", r.id))).sized(ButtonSize::Sm).label(tr("撤回这次改动", "Undo this change")).disabled(self.timeline.busy)
                        .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.revert_change(id2.clone(), cx) })))))
                .child(crate::design::icon(if open { "chevron-down" } else { "chevron-right" }, 16., color::muted_foreground()));
            list = list.child(row);
            if open { list = list.child(self.change_files()); }
            if i + 1 < n { list = list.child(crate::design::Separator::new()); }
        }
        col.child(list).into_any_element()
    }

    fn change_files(&self) -> Div {
        let mut d = div().w_full().px(px(14.)).pb(px(12.)).flex().flex_col().gap(px(8.));
        for f in &self.timeline.files {
            let what = f.what;
            let (add, del) = fdl_core::diff::counts(&f.lines);
            let mut body = div().w_full().rounded(px(R - 4.)).bg(color::muted()).py(px(6.)).flex().flex_col().text_size(px(12.)).line_height(px(18.));
            // the changed lines and one either side
            let keep: Vec<bool> = (0..f.lines.len()).map(|i| (i.saturating_sub(1)..=(i + 1).min(f.lines.len().saturating_sub(1))).any(|j| f.lines[j].kind != fdl_core::diff::Kind::Same)).collect();
            let mut shown = 0;
            for (l, k) in f.lines.iter().zip(keep) {
                if !k || shown >= 80 { continue }
                shown += 1;
                let (mark, bg) = match l.kind { fdl_core::diff::Kind::Added => ("+", Some(crate::design::alpha(color::success(), 0.12))), fdl_core::diff::Kind::Removed => ("−", Some(color::destructive_soft())), _ => (" ", None) };
                body = body.child(div().px(px(10.)).flex().gap(px(8.)).when_some(bg, |d, b| d.bg(b)).child(div().flex_none().w(px(10.)).child(mark)).child(div().flex_1().min_w_0().whitespace_normal().child(l.text.clone())));
            }
            d = d.child(div().flex().items_center().gap(px(8.)).text_size(px(12.))
                .child(div().flex_none().text_color(color::muted_foreground()).child(what))
                .child(div().flex_1().min_w_0().truncate().text_color(color::foreground()).child(f.path.clone()))
                .child(div().flex_none().text_color(color::muted_foreground()).child(format!("+{add} −{del}"))));
            if shown > 0 { d = d.child(body); }
        }
        d
    }
}

impl Workspace {
    /// A save merged the editor's text with a change made outside (`Store::save_editor_since`):
    /// every view of the page takes the merge as one undo step, the bars come up for the places
    /// both changed, and a toast says whose change came in.
    pub(crate) fn take_outside_merge(&mut self, id: &str, cx: &mut Context<Self>) {
        let Ok(Some(m)) = self.store.with(Some(id), |s| Ok(s.take_outside_merge(id))) else { return };
        let install = |w: &mut Self, cx: &mut Context<Self>| if let Some(ed) = &w.editor { ed.update(cx, |e, cx| e.receive_external(&m.doc, cx)); };
        install(self, cx);
        // the same page in another pane or tab, here or in another window (tabs.rs), takes it too
        let mut parked = self.parked_editors(id);
        for peer in Self::other_workspaces(cx) {
            parked.extend(peer.read(cx).parked_editors(id));
            if peer.read(cx).current.as_deref().is_some_and(|c| self.store.same_file(c, id)) { peer.update(cx, install); }
        }
        for ed in parked { ed.update(cx, |e, cx| e.receive_external(&m.doc, cx)); }
        self.refresh_conflict_bars(id, cx);
        let by = crate::cloud::ui::conflict::outside_name(&m.by);
        let t = if m.conflicts == 0 { crate::localized_format!("已合并{}的改动", "Merged the change from {}", by) }
            else { crate::localized_format!("已合并{}的改动，有 {} 处两边都改了", "Merged the change from {}; {} places changed on both sides", by, m.conflicts) };
        self.show_toast_kind(crate::ui::ToastKind::Info, &t, cx);
    }
}

/// The web demo has no Git (gix doesn't build for wasm32): nothing is recorded or asked.
#[cfg(target_family = "wasm")]
impl Workspace {
    pub(crate) fn history_look(&mut self) -> bool { false }
    pub(crate) fn history_saved(&mut self, id: &str, cx: &mut Context<Self>) { self.take_outside_merge(id, cx); }
    pub(crate) fn history_maybe_ask(&mut self, _: &mut Context<Self>) {}
    pub(crate) fn render_history_ask(&self, _: &mut Context<Self>) -> Option<AnyElement> { None }
    pub(crate) fn load_changes(&mut self, _: &mut Context<Self>) {}
    pub(crate) fn changes_page(&self, _: &mut Context<Self>) -> AnyElement { div().into_any_element() }
}
