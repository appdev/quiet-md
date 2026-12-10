//! A file written into the library from outside (a model writing a note, say) joins it without
//! going away and back. One look for the whole app, whatever the number of windows (#497):
//! one watch over what all the windows show (`disk_watch`), each top-level folder's shape compared
//! once, and those that changed listed again once, off the main thread (`Workspace::relist`), for
//! every window to take. Each window's open document or 画板 is looked at for that window: a
//! clean editor takes in what another program (the `quiet` CLI, an agent drawing) wrote to it; a
//! file caught half written is read again next time. What changed goes to `on_external_change`.
use crate::app::Workspace;
use crate::disk_watch::{Target, Watch};
use crate::shared_store::SharedStore;
use crate::store::FolderShape;
use gpui::{App, AsyncApp, EntityId, WindowHandle};
use std::{cell::Cell, collections::HashMap, path::PathBuf, time::Duration};

/// A top-level folder whose files changed since the last look.
#[derive(Clone, Debug)]
#[allow(dead_code, reason = "read by what follows a change (`on_external_change`)")]
pub struct ChangedFolder {
    pub key: String,
    pub path: PathBuf,
    /// This app wrote into it since the last look (a save, a sync, an import, a move): the change
    /// may be its own. Only a hint: another program writing in the same couple of seconds looks
    /// the same, so compare `Changes::paths` with what the app wrote where that matters.
    pub wrote_here: bool,
}

/// What a look at the disk found changed.
#[derive(Clone, Debug, Default)]
pub struct Changes {
    /// The top-level folders listed again for it (every window's rows follow once that listing,
    /// off the main thread, is done).
    pub folders: Vec<ChangedFolder>,
    /// The files and folders the system reported under what the windows show, since the last
    /// change was passed on (resolved as the system writes them: /private/var for /var), by
    /// anyone, this app too. None when the system doesn't say which (`Watch::take_paths`).
    pub paths: Option<Vec<PathBuf>>,
    /// Documents open in a window that changed on disk and were read again there.
    pub open_files: Vec<PathBuf>,
}

/// Every external change, once for the app, after the windows took it in. The hook for what
/// follows a change made outside (`timeline`'s 用 Git 记录？ is to go here).
pub fn on_external_change(_cx: &mut App, changes: &Changes) {
    #[cfg(feature = "devtools")]
    eprintln!("disk-poll: folders {:?}, open files {:?}, paths {:?}", changes.folders.iter().map(|f| (&f.key, f.wrote_here)).collect::<Vec<_>>(), changes.open_files, changes.paths.as_ref().map(Vec::len));
    #[cfg(not(feature = "devtools"))]
    let _ = changes;
}

thread_local! { static RUNNING: Cell<bool> = const { Cell::new(false) }; }

/// A window shown again: look now.
pub fn poke() { crate::disk_watch::look_again(); }

/// With each window; the look runs while one is open and stops with the last.
pub fn start(cx: &mut App) {
    if RUNNING.replace(true) { return }
    cx.spawn(async |cx: &mut AsyncApp| { run(cx).await; RUNNING.set(false); }).detach();
}

fn windows(cx: &App) -> Vec<WindowHandle<Workspace>> { cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()).collect() }

/// Every open top-level folder, and each window's open document's own folder (it may be outside them).
fn targets(cx: &mut App, windows: &[WindowHandle<Workspace>]) -> Vec<Target> {
    let mut t: Vec<Target> = cx.global::<SharedStore>().top_keys_dirs().into_iter().map(|(_, path)| Target { path, deep: true }).collect();
    for w in windows {
        let Ok(dir) = w.read_with(cx, |w, _| w.current.as_ref().and_then(|id| w.store.file_path(id)).and_then(|p| p.parent().map(|d| d.to_path_buf()))) else { continue };
        if let Some(dir) = dir && !t.iter().any(|x| dir.starts_with(&x.path)) { t.push(Target { path: dir, deep: false }); }
    }
    t
}

async fn run(cx: &mut AsyncApp) {
    let bg = cx.background_executor().clone();
    let shape = |mut previous: HashMap<PathBuf, FolderShape>, dirs: Vec<(String, PathBuf)>| bg.spawn(async move {
        let mut next = HashMap::new();
        let mut shapes = Vec::with_capacity(dirs.len());
        for (key, dir) in dirs {
            let mut folder = previous.remove(&dir).unwrap_or_default();
            shapes.push((key, folder.poll(&dir)));
            next.insert(dir, folder);
        }
        (next, shapes)
    });
    let dirs = |cx: &mut AsyncApp| cx.update(|cx| cx.try_global::<SharedStore>().map(|s| s.top_keys_dirs()).unwrap_or_default());
    let writes = |cx: &mut AsyncApp| cx.update(|cx| cx.try_global::<SharedStore>().map(|s| s.top_keys_dirs().into_iter().map(|(k, _)| { let n = s.writes(&k); (k, n) }).collect()).unwrap_or_default());
    let (mut folders, mut last) = shape(HashMap::new(), dirs(cx)).await;
    let mut last_writes: HashMap<String, Option<u64>> = writes(cx);
    // Each window's open file as last looked at.
    let mut last_files: HashMap<EntityId, Option<(PathBuf, _, u64)>> = HashMap::new();
    let mut paths: Option<Vec<PathBuf>> = Some(vec![]);
    let mut watch = Watch::default();
    // A look put off (a write on its way, a rename open) is tried again soon.
    let mut soon = false;
    loop {
        let open = cx.update(|cx| windows(cx));
        if open.is_empty() { break }
        let t = cx.update(|cx| targets(cx, &open));
        watch.follow(t);
        // Reported changes leave a look every half minute for what the system can't report (a
        // folder's parent renamed, `folders.json` moves); without them, every couple of seconds
        // while a window is seen, every half minute while none is.
        let shown = cx.update(|cx| open.iter().any(|w| w.update(cx, |_, window, _| window.is_visible()).unwrap_or(false)));
        let fallback = Duration::from_secs(if soon || (shown && !watch.covers()) { 2 } else { 30 });
        watch.wait(Some(fallback), &bg).await;
        let open = cx.update(|cx| windows(cx));
        if open.is_empty() { break }
        let entities: Vec<_> = cx.update(|cx| open.iter().filter_map(|w| w.entity(cx).ok()).collect());
        let busy = cx.update(|cx| { let s = cx.global::<SharedStore>(); s.file_task_busy() || s.loading() || entities.iter().any(|w| w.read(cx).tree_writes_pending()) });
        soon = busy;
        // A top-level folder gone from the disk leaves the sidebar (and nothing is written there
        // any more); one that is back returns. The first window tells the others.
        if let Some(w) = entities.first() { cx.update(|cx| w.update(cx, |w, cx| { let _s = crate::devtools::span("check-folders"); w.check_folders(cx) })); }
        // each window's 用 Git 记录？ (`timeline`) after what an agent asked for meanwhile
        cx.update(|cx| for w in &entities { w.update(cx, |w, cx| w.history_maybe_ask(cx)); });
        let (next, now) = shape(folders, dirs(cx)).await;
        folders = next;
        match (paths.as_mut(), watch.take_paths()) { (Some(p), Some(more)) => p.extend(more), (_, None) => paths = None, _ => {} }
        // Each window's own open document.
        let mut open_files = vec![];
        last_files.retain(|id, _| entities.iter().any(|w| w.entity_id() == *id));
        for w in &entities {
            let path = cx.update(|cx| { let w = w.read(cx); w.current.as_ref()
                .filter(|id| !w.store.file_task_busy() && !w.tree_writes_pending() && w.store.kind(id) != crate::store::DocKind::Table)
                .and_then(|id| w.store.file_path(id)) });
            let file = bg.spawn(async move {
                let path = path?;
                let meta = fdl_core::vfs::metadata(&path).ok()?;
                Some((path, meta.modified().ok()?, meta.len()))
            }).await;
            let seen = last_files.entry(w.entity_id()).or_default();
            if file == *seen { continue }
            let settled = cx.update(|cx| w.update(cx, |w, cx| { let _s = crate::devtools::span("refresh-external"); w.refresh_external(None, cx) }));
            #[cfg(feature = "devtools")]
            eprintln!("disk-poll: window {:?} looked at {:?}, settled {settled}", w.entity_id(), file.as_ref().map(|f| &f.0));
            // the same document changed (not another one opened since)
            if let (Some((p, ..)), Some((q, ..))) = (&file, &*seen) && p == q && !open_files.contains(p) { open_files.push(p.clone()); }
            *seen = if settled { file } else { None };
            soon |= !settled;
        }
        let mut changes = Changes { open_files, ..Default::default() };
        // What the app wrote is counted from the last look that took the folders' changes in.
        let mut settled_writes = true;
        if now != last {
            // Only what changed; a top-level folder just added is listed as it is added.
            let changed: Vec<String> = now.iter().filter(|(k, s)| last.iter().any(|(l, t)| l == k && t != s)).map(|(k, _)| k.clone()).collect();
            // Not while a window has a rename open (the row under the field would be rebuilt) or a write on its way.
            let relisted = cx.update(|cx| {
                if entities.iter().any(|w| { let w = w.read(cx); w.rename.is_some() || w.move_dlg.is_some() || w.tree_writes_pending() }) { return false }
                let s = cx.global::<SharedStore>();
                if s.file_task_busy() || s.loading() { return false }
                entities.first().is_some_and(|w| w.update(cx, |w, cx| w.relist(changed.clone(), cx)))
            });
            settled_writes = relisted;
            if relisted {
                let wrote = writes(cx);
                let places: HashMap<String, PathBuf> = dirs(cx).into_iter().collect();
                changes.folders = changed.into_iter().map(|key| ChangedFolder {
                    wrote_here: wrote.get(&key) != last_writes.get(&key), path: places.get(&key).cloned().unwrap_or_default(), key,
                }).collect();
                last = now;
            } else { soon = true }
        }
        if settled_writes { last_writes = writes(cx); }
        // a 文件夹表 follows its pages' contents too, which change no folder's shape
        cx.update(|cx| crate::table::follow_folders(cx, &mut paths));
        if changes.folders.is_empty() && changes.open_files.is_empty() { continue }
        changes.paths = paths.replace(vec![]);
        cx.update(|cx| on_external_change(cx, &changes));
    }
}
