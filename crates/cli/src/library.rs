//! Undoing and bringing in: a document's 版本历史 (every save keeps the
//! text before it), the 回收站, and files from outside the library.

use std::path::{Path, PathBuf};

use fdl_core::store::Store;
use serde_json::{Value, json};

use crate::fail::{R, fail};
use crate::session::{Pending, Session, VersionOp, arg, date_ms, diff_lines, flag, need};

/// Bigger files are not documents (as the app's 导入).
const IMPORT_LIMIT: u64 = 32 * 1024 * 1024;

impl Session {
    /// The version `spec` names among `id`'s: its file name, or `1` for the
    /// newest, `2` the one before…
    fn version(&mut self, id: &str, spec: &str) -> R<fdl_core::versions::Version> {
        let list = self.lib_of(id)?.versions(id);
        let s = spec.trim().trim_start_matches('@');
        let hit = match s.parse::<usize>() {
            Ok(n) if n >= 1 && n <= list.len() && s.len() < 6 => list.get(n - 1).cloned(),
            _ => list.iter().find(|v| v.name == s || v.label.as_deref() == Some(s)).cloned(),
        };
        hit.ok_or_else(|| fail("not_found", format!("no version {spec:?} ({} kept)", list.len())).hint("`qingyu history DOC` lists them; 1 is the newest"))
    }

    /// Versions of a document, newest first; with `version`, what changed from it to now.
    pub(crate) fn history(&mut self, a: &Value) -> R<Value> {
        let i = self.doc_arg(a)?;
        let id = self.saved_id(i)?;
        let path = self.docs[i].path.clone();
        if let Some(spec) = arg(a, "version") {
            let v = self.version(&id, spec)?;
            let lines = self.lib_of(&id)?.version_diff(&id, &v.name, None).map_err(|e| fail("io", format!("{e:#}")))?;
            return Ok(json!({ "path": path, "version": v.name, "time": date_ms(v.ms), "label": v.label, "diff": diff_lines(&lines) }));
        }
        // What the save after each version changed: from it to the next newer one (or now).
        let store = self.lib_of(&id)?;
        let all = store.versions(&id);
        let list: Vec<Value> = all.iter().enumerate().map(|(n, v)| {
            let newer = n.checked_sub(1).map(|k| all[k].name.as_str());
            let lines = store.version_diff(&id, &v.name, newer).unwrap_or_default();
            let (add, del) = lines.iter().fold((0, 0), |(a, d), l| match l.kind { fdl_core::diff::Kind::Added => (a + 1, d), fdl_core::diff::Kind::Removed => (a, d + 1), _ => (a, d) });
            json!({ "n": n + 1, "version": v.name, "time": date_ms(v.ms), "size": v.size, "label": v.label, "then": format!("+{add} -{del}") })
        }).collect();
        Ok(json!({ "path": path, "versions": list }))
    }

    /// Put a document back as it was at a version; the text it has now is kept as a version first.
    pub(crate) fn restore(&mut self, a: &Value) -> R<Value> {
        let i = self.doc_arg(a)?;
        let id = self.saved_id(i)?;
        let v = self.version(&id, need(a, "version")?)?;
        if self.docs[i].kind == "table" {
            self.pending.push(Pending::RestoreTable { id, version: v.name.clone() });
            return Ok(json!({ "path": self.docs[i].path, "restore": v.name, "time": date_ms(v.ms) }));
        }
        let doc = self.lib_of(&id)?.version_document(&id, &v.name).map_err(|e| fail("io", format!("{e:#}")))?;
        let d = &mut self.docs[i];
        if d.doc != doc { d.doc = doc; d.dirty = true; d.keep_version = true; }
        Ok(json!({ "path": d.path, "restore": v.name, "time": date_ms(v.ms) }))
    }

    /// Every top-level folder's 回收站 (each top-level folder keeps its own), as (top-level folder key, entry).
    fn all_trash(&mut self) -> Vec<(String, fdl_core::store::TrashEntry)> {
        self.tops.folders.iter_mut().filter_map(|r| Some((r.key.clone(), r.store.as_mut()?)))
            .flat_map(|(k, s)| s.list_trash().into_iter().map(move |t| (k.clone(), t))).collect()
    }

    pub(crate) fn trash_list(&mut self) -> R<Value> {
        let list: Vec<Value> = self.all_trash().iter().map(|(k, t)| json!({ "id": t.id, "title": t.title, "folder": self.top_name(k), "deleted": date_ms(t.deleted * 1000) })).collect();
        let days = self.tops.folders.iter().find_map(|r| r.store.as_ref()).map_or(fdl_core::store::TRASH_DAYS, |s| s.settings().trash_days());
        Ok(json!({ "days": days, "items": list }))
    }

    /// Bring a document back from the 回收站 (by title or id), when the command or script ends.
    pub(crate) fn untrash(&mut self, a: &Value) -> R<Value> {
        // Back into the top-level folder whose 回收站 it is in.
        let (k, t) = self.trashed(need(a, "name")?)?;
        self.pending.push(Pending::Untrash { top: k.clone(), id: t.id.clone(), title: t.title.clone() });
        Ok(json!({ "title": t.title, "id": t.id, "folder": self.top_name(&k), "untrash": true }))
    }

    /// The 回收站's items `spec` names (title or id; a part of a title when nothing else matches).
    fn trashed(&mut self, spec: &str) -> R<(String, fdl_core::store::TrashEntry)> {
        let spec = spec.trim();
        let list = self.all_trash();
        let hits: Vec<_> = list.iter().filter(|(_, t)| t.id == spec || t.title == spec).collect();
        let hits = if hits.is_empty() { list.iter().filter(|(_, t)| t.title.to_lowercase().contains(&spec.to_lowercase())).collect() } else { hits };
        match hits.as_slice() {
            [(k, t)] => Ok((k.clone(), t.clone())),
            [] => Err(fail("not_found", format!("nothing called {spec:?} in the trash")).hint("`qingyu trash` lists it")),
            many => Err(fail("ambiguous", format!("{} items match {spec:?}: {}", many.len(), many.iter().map(|(k, t)| format!("{} ({}, in {})", t.title, t.id, self.top_name(k))).collect::<Vec<_>>().join(", "))).hint("pass the id")),
        }
    }

    /// 彻底删除 (`name`) or 清空回收站 (`all`): gone for good at commit, so `force` must say so.
    pub(crate) fn trash_purge(&mut self, a: &Value) -> R<Value> {
        let items: Vec<(String, fdl_core::store::TrashEntry)> = if flag(a, "all") { self.all_trash() } else { vec![self.trashed(need(a, "name")?)?] };
        if !flag(a, "force") && !flag(a, "dry_run") {
            return Err(fail("confirm", format!("this deletes {} item(s) for good: {}", items.len(), items.iter().map(|(_, t)| t.title.as_str()).take(10).collect::<Vec<_>>().join(", "))).hint("add --force to delete them, or --dry-run to see what would go"));
        }
        let out: Vec<Value> = items.iter().map(|(k, t)| json!({ "id": t.id, "title": t.title, "folder": self.top_name(k) })).collect();
        for (k, t) in items { self.pending.push(Pending::Purge { top: k, id: t.id, title: t.title }); }
        Ok(json!({ "purge": out }))
    }

    /// Settings › 文档库, per top-level folder: 自动删除 days of the 回收站 (the app sets them on
    /// every top-level folder at once) and 版本历史's versions kept per document. Read, or set at commit.
    pub(crate) fn settings(&mut self, a: &Value) -> R<Value> {
        let only = match arg(a, "folder") { Some(f) => match self.landing(Some(f))? { (k, None) => Some(k), _ => return Err(fail("usage", "settings belong to a top-level folder")).map_err(|f| f.hint("--in one of the folders `qingyu ls` lists")) }, None => None };
        let days = a.get("trash_days").and_then(Value::as_u64);
        let keep = a.get("history_limit").and_then(Value::as_u64);
        if let Some(d) = days && !(1..=fdl_core::store::TRASH_DAYS).contains(&d) { return Err(fail("bad_args", format!("trash days: 1 to {}", fdl_core::store::TRASH_DAYS))); }
        let (lo, hi) = (fdl_core::versions::clamp_limit(0), fdl_core::versions::clamp_limit(u32::MAX));
        if let Some(n) = keep && !(lo as u64..=hi as u64).contains(&n) { return Err(fail("bad_args", format!("history limit: {lo} to {hi} versions"))); }
        let keys: Vec<String> = self.tops.folders.iter().filter(|r| r.store.is_some() && only.as_ref().is_none_or(|k| *k == r.key)).map(|r| r.key.clone()).collect();
        let mut list = vec![];
        for k in &keys {
            let st = self.lib(k)?.settings();
            list.push(json!({ "folder": self.top_name(k), "key": k, "trash_days": st.trash_days(), "history_limit": st.history_limit() }));
            if days.is_some() || keep.is_some() { self.pending.push(Pending::Settings { top: k.clone(), trash_days: days, history_limit: keep.map(|n| n as u32) }); }
        }
        let quick = fdl_core::store::Store::settings_dir().join("preferences.json");
        let quick = std::fs::read(quick).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|p| p.get("quick_note_folder").and_then(Value::as_str).map(str::to_string)).filter(|k| !k.is_empty());
        let quick = self.tops.quick_note_folder(quick.as_deref().unwrap_or("")).map(|r| r.name());
        Ok(json!({ "folders": list, "quick_note_folder": quick }))
    }

    /// 版本历史's buttons: 保存当前版本 (`label`: named), 重命名版本, 删除版本, 另存副本.
    pub(crate) fn version_op(&mut self, op: &str, a: &Value) -> R<Value> {
        let i = self.doc_arg(a)?;
        let id = self.saved_id(i)?;
        let (path, title) = (self.docs[i].path.clone(), self.docs[i].title.clone());
        if op == "version_save" {
            if self.docs[i].dirty { return Err(fail("bad_args", "save the edits of this run first: a version keeps the file as it is on disk")); }
            self.pending.push(Pending::Version { id, what: VersionOp::Save(arg(a, "label").map(str::to_string)) });
            return Ok(json!({ "path": path, "save_version": true }));
        }
        let names: Vec<String> = match a.get("versions") { Some(Value::Array(l)) => l.iter().filter_map(Value::as_str).map(str::to_string).collect(), _ => vec![need(a, "version")?.to_string()] };
        let mut found = vec![];
        for n in &names { found.push(self.version(&id, n)?); }
        let v = &found[0];
        let what = match op {
            "version_label" => VersionOp::Label(v.name.clone(), arg(a, "label").map(str::trim).filter(|l| !l.is_empty()).map(str::to_string)),
            "version_copy" => {
                // As the app names it: the title, then the version's name or time.
                let tag = v.label.clone().unwrap_or_else(|| date_ms(v.ms).rsplit(' ').next().unwrap_or_default().to_string());
                VersionOp::Copy(v.name.clone(), arg(a, "title").map(str::to_string).unwrap_or_else(|| format!("{title}（{tag}）")))
            }
            _ => { for v in &found[1..] { self.pending.push(Pending::Version { id: id.clone(), what: VersionOp::Delete(v.name.clone()) }); } VersionOp::Delete(v.name.clone()) }
        };
        let mut out = json!({ "path": path, "version": v.name, "time": date_ms(v.ms) });
        match &what { VersionOp::Label(_, l) => out["label"] = json!(l), VersionOp::Copy(_, t) => out["copy"] = json!(t), VersionOp::Delete(_) => out["delete"] = json!(found.iter().map(|v| v.name.clone()).collect::<Vec<_>>()), VersionOp::Save(_) => {} }
        self.pending.push(Pending::Version { id, what });
        Ok(out)
    }

    /// 清理未使用的资源 (Settings › 文档库): pictures and files no document uses, moved out of
    /// `.assets/` (kept aside 30 days, as the app does); `names` limits it to those.
    pub(crate) fn assets_clean(&mut self, a: &Value) -> R<Value> {
        let unused = self.unused_assets()?;
        let want: Option<Vec<&str>> = match a.get("names") { Some(Value::Array(l)) => Some(l.iter().filter_map(Value::as_str).collect()), _ => None };
        if let Some(w) = &want && let Some(n) = w.iter().find(|n| !unused.iter().any(|(_, x, _)| x == **n)) { return Err(fail("not_found", format!("{n:?} is not an unused asset")).hint("`qingyu check` lists the unused ones")); }
        let mut out = vec![];
        let mut by_top: Vec<(String, Vec<String>)> = vec![];
        for (k, name, size) in unused.into_iter().filter(|(_, n, _)| want.as_ref().is_none_or(|w| w.contains(&n.as_str()))) {
            out.push(json!({ "path": self.full_path(&k, &format!("{}/{name}", fdl_core::store::ASSETS)), "size": size }));
            match by_top.iter_mut().find(|(t, _)| *t == k) { Some((_, l)) => l.push(name), None => by_top.push((k, vec![name])) }
        }
        for (top, names) in by_top { self.pending.push(Pending::CleanAssets { top, names }); }
        Ok(json!({ "unused": out }))
    }

    /// A file from outside the library, brought in when the command ends.
    pub(crate) fn import(&mut self, a: &Value) -> R<Value> {
        if self.sandbox { return Err(fail("sandbox", "a script cannot read files outside the library").hint("run `qingyu import FILE` from the shell")); }
        let path = std::path::absolute(need(a, "path")?).map_err(|e| fail("bad_args", e.to_string()))?;
        if !path.exists() { return Err(fail("not_found", format!("no file or folder {}", path.display()))); }
        // A 思源笔记 workspace, notebook or `.sy.zip`; a folder of notes (Obsidian, Typora, …); one file.
        let how = if fdl_core::siyuan::recognizes(&path) { "siyuan" } else if path.is_dir() { "folder" } else { kind_of_file(&path)?; "file" };
        if how == "folder" && scan(&path, 0).is_none_or(|t| t.files == 0) { return Err(fail("not_found", format!("no Markdown or DocxXML files in {}", path.display()))); }
        let (top, folder) = self.landing(arg(a, "folder"))?;
        let to = self.folder_rel(folder.as_deref());
        let shown = self.full_path(&top, &to);
        self.pending.push(Pending::Import { top, path: path.clone(), folder: Some(to).filter(|t| !t.is_empty()) });
        Ok(json!({ "path": path.display().to_string(), "import": how, "to": shown }))
    }
}

/// What `qingyu import` brings in at commit: a file, a folder of notes as a folder (its
/// sub-folders kept, each file's times kept), or 思源笔记 through `fdl_core::siyuan`.
/// The new item's id and what to report besides.
pub(crate) fn import_any(store: &mut Store, top: &Path, path: &Path, parent: Option<&str>) -> R<(String, Value)> {
    if fdl_core::siyuan::recognizes(path) {
        let src = fdl_core::siyuan::open(path).map_err(|e| fail("parse", format!("{}: {e:#}", path.display())))?;
        let zh = app_language_is_chinese();
        let tr = |z: &str, e: &str| if zh { z.to_string() } else { e.to_string() };
        let labels = fdl_core::siyuan::Labels { attributes: tr("思源笔记属性", "SiYuan attributes"), block: tr("块", "Block"), name: tr("属性", "Attribute"), value: tr("值", "Value"),
            document: tr("文档", "Document"), query: tr("思源笔记嵌入块（查询结果没有导入）：", "SiYuan embed (its query results were not imported):"),
            note: tr("文档", "Document"), end: tr("（结束）", " (end)"), links: tr("（链接）", " (links)") };
        let io = |e: anyhow::Error| fail("io", format!("{}: {e:#}", path.display()));
        // Several notebooks go inside one folder, as the app does.
        let wrap = if src.notebooks.len() > 1 {
            let id = store.create_folder(&tr("思源笔记", "SiYuan"), parent).map_err(io)?;
            if parent.is_some() { let _ = store.set_parent(&id, parent); }
            Some(id)
        } else { None };
        let r = fdl_core::siyuan::import(store, &src, wrap.as_deref().or(parent), &labels, &mut fdl_core::siyuan::DataTables).map_err(io)?;
        let id = wrap.or_else(|| r.folders.first().cloned()).ok_or_else(|| fail("not_found", format!("no notebook in {}", path.display())))?;
        let refs = |l: &[fdl_core::siyuan::Ref]| l.iter().map(|x| json!({ "doc": x.doc, "text": x.text })).collect::<Vec<_>>();
        let report = json!({ "notebooks": r.notebooks, "documents": r.docs, "failed": r.failed, "degraded": r.degraded, "block_refs": refs(&r.block_refs), "broken_refs": refs(&r.broken_refs),
            "embeds": r.embeds, "queries": r.queries, "databases": r.databases,
            "tables": r.tables.iter().map(|(id, names)| json!({ "id": id, "tables": names })).collect::<Vec<_>>(), "table_losses": r.table_losses, "missing_assets": r.missing_assets, "attributes": r.attributes, "flashcards": r.flashcards });
        return Ok((id, json!({ "siyuan": report })));
    }
    if path.is_dir() {
        let t = scan(path, 0).ok_or_else(|| fail("not_found", format!("no folder {}", path.display())))?;
        let mut failed = vec![];
        let id = import_tree(store, top, &t, &t.dir, parent, &mut failed).ok_or_else(|| fail("io", format!("{}: {}", path.display(), failed.first().cloned().unwrap_or_default())))?;
        return Ok((id, json!({ "documents": t.files - failed.len(), "failed": failed })));
    }
    let id = import_file(store, top, path, parent, None)?;
    keep_times(store, &id, path);
    Ok((id, json!({})))
}

/// A folder to import: its documents and the sub-folders that hold some, by name.
pub(crate) struct Scanned { name: String, dir: PathBuf, dirs: Vec<Scanned>, docs: Vec<PathBuf>, files: usize }

/// As the app's 导入文件夹: hidden folders, `node_modules`, `target` and symlinks are skipped.
fn scan(dir: &Path, depth: usize) -> Option<Scanned> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let mut t = Scanned { name, dir: dir.to_path_buf(), dirs: vec![], docs: vec![], files: 0 };
    if depth > 32 { return Some(t); }
    let mut items: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
    items.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for e in items {
        let (p, n) = (e.path(), e.file_name().to_string_lossy().into_owned());
        let Ok(ft) = e.file_type() else { continue };
        if n.starts_with('.') || ft.is_symlink() { continue; }
        if ft.is_dir() {
            if matches!(n.as_str(), "node_modules" | "target") { continue; }
            if let Some(sub) = scan(&p, depth + 1) && sub.files > 0 { t.files += sub.files; t.dirs.push(sub); }
        } else if matches!(kind_of_file(&p), Ok(FileKind::Markdown | FileKind::DocxXml)) && p.extension().is_some_and(|x| !x.eq_ignore_ascii_case("txt")) {
            t.docs.push(p);
            t.files += 1;
        }
        if t.files > IMPORT_FOLDER_LIMIT { break; }
    }
    Some(t)
}

/// As many files as the app imports from one folder.
const IMPORT_FOLDER_LIMIT: usize = 20_000;

fn import_tree(store: &mut Store, top: &Path, t: &Scanned, root: &Path, parent: Option<&str>, failed: &mut Vec<String>) -> Option<String> {
    let id = match store.create_folder(&t.name, parent) {
        Ok(id) => id,
        Err(e) => { failed.push(format!("{}: {e:#}", t.dir.display())); return None; }
    };
    if parent.is_some() { let _ = store.set_parent(&id, parent); }
    let first = t.docs.iter().filter_map(|p| fdl_core::vfs::file_times(p).map(|(m, _)| m)).min();
    if let Some(made) = fdl_core::vfs::made_time(&t.dir).or(first) { let _ = store.update_meta(&id, |m| m.created = made); }
    for sub in &t.dirs { import_tree(store, top, sub, root, Some(&id), failed); }
    for p in &t.docs {
        match import_file(store, top, p, Some(&id), Some(root)) {
            Ok(doc) => keep_times(store, &doc, p),
            Err(e) => failed.push(format!("{}: {}", p.display(), e.message)),
        }
    }
    Some(id)
}

/// The document `id` made from `src` keeps its times: its front matter's (or those 思源 wrote
/// in its attribute list), else the file's; made never after changed. As the app's import.
fn keep_times(store: &mut Store, id: &str, src: &Path) {
    let md = matches!(kind_of_file(src), Ok(FileKind::Markdown));
    let mut front = if store.is_markdown(id) { fdl_core::markdown::front_matter_times(&store.front_matter_of(id)) } else { (None, None) };
    if front == (None, None) && md { front = fdl_core::store::read_bounded(src, IMPORT_LIMIT).map(|b| fdl_core::siyuan::markdown_times(&String::from_utf8_lossy(&b))).unwrap_or_default(); }
    let file = fdl_core::vfs::file_times(src);
    if file.is_none() && front == (None, None) { return; }
    let now = fdl_core::time::now();
    let (file_made, file_changed) = file.unwrap_or((now, now));
    let changed = front.1.unwrap_or(file_changed);
    let made = front.0.unwrap_or(file_made.min(changed));
    let changed = changed.max(made);
    if let Some(p) = store.file_path(id) { let _ = fdl_core::vfs::set_modified(&p, changed); }
    let _ = store.update_meta(id, |m| { m.created = made; m.modified = changed; });
}

impl Session {
    /// `qingyu guide import`: this build's 开始指南 as a new folder (numbered when the name is
    /// taken) at the top of the top-level folder `--in` names, else the one Quiet first put
    /// them in (the default library), else the first; in `--lang zh|en`, else Quiet's language.
    pub(crate) fn guide_import(&mut self, a: &Value) -> R<Value> {
        let top = match arg(a, "folder") {
            Some(spec) => match self.landing(Some(spec))? {
                (top, None) => top,
                _ => return Err(fail("usage", "the guide goes to the top of a top-level folder")).map_err(|f| f.hint("pass one of the folders `qingyu ls` lists, e.g. --in \"Quiet Notes\"")),
            },
            None => { let home = Store::legacy_dir(); match self.tops.folders.iter().find(|r| r.store.is_some() && r.path == home) { Some(r) => r.key.clone(), None => self.landing(None)?.0 } }
        };
        use fdl_core::guides::Language;
        let language = match arg(a, "lang") {
            Some(l) => Language::from_code(l).ok_or_else(|| fail("usage", format!("no guide in {l:?}")).hint("--lang en, zh or zh-TW"))?,
            None => app_guide_language(),
        };
        self.pending.push(Pending::ImportGuides { top: top.clone(), language });
        Ok(json!({ "path": self.full_path(&top, language.folder_name()), "guide": language.code() }))
    }
}

fn app_language_is_chinese() -> bool {
    app_guide_language() == fdl_core::guides::Language::Zh
}

fn app_guide_language() -> fdl_core::guides::Language {
    use fdl_core::guides::Language;
    let prefs = [Store::settings_dir(), Store::legacy_dir().join(".quiet")].map(|d| d.join("preferences.json"));
    let Some(p) = prefs.iter().find_map(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return Language::En };
    match p.get("language").and_then(Value::as_str).filter(|l| !l.is_empty()) {
        Some(l) => Language::from_code(l).unwrap_or(Language::En),
        None if p.get("english").and_then(Value::as_bool) == Some(false) => Language::Zh,
        None => Language::En,
    }
}

enum FileKind { Markdown, DocxXml, Csv, Board }

fn kind_of_file(p: &Path) -> R<FileKind> {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    Ok(match ext.as_str() {
        "md" | "markdown" | "mark" | "txt" => FileKind::Markdown,
        "xml" => FileKind::DocxXml,
        "csv" | "tsv" => FileKind::Csv,
        "excalidraw" => FileKind::Board,
        _ => return Err(fail("unsupported", format!("cannot import .{ext} files")).hint("Markdown (.md, .txt), DocxXML (.xml), CSV/TSV and .excalidraw are imported")),
    })
}

/// `path` as a new document in folder `parent` (as the app's 导入): Markdown
/// stays Markdown with its pictures copied in, CSV becomes a 数据表.
pub(crate) fn import_file(store: &mut Store, top: &Path, path: &Path, parent: Option<&str>, root: Option<&Path>) -> R<String> {
    let bytes = fdl_core::store::read_bounded(path, IMPORT_LIMIT)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().trim().to_string();
    let made = match kind_of_file(path)? {
        FileKind::Markdown => {
            // Markdown 思源 exported: its attribute lists, references and embeds as plain Markdown.
            let siyuan = fdl_core::siyuan::markdown_text(text);
            let text = siyuan.as_deref().unwrap_or(text);
            let mut doc = fdl_core::markdown::parse_file(text, &stem, path.parent());
            if let Some(dir) = path.parent() { fdl_core::markdown::wiki_images(&mut doc.blocks, dir, root); }
            // Its pictures copied in, as the app's 导入 does.
            let assets = Store::assets_in(top);
            let mut n = 0;
            let mut failed = None;
            crate::blocks::each_block(&mut doc.blocks, &mut |b| {
                let fdl_core::model::BlockKind::Image { src, .. } = &mut b.kind else { return };
                let Some((from, to)) = picture_copy(top, &assets, src, n) else { return };
                n += 1;
                match to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::copy(&from, &to)) {
                    Ok(_) => *src = to.to_string_lossy().into_owned(),
                    Err(e) => { failed.get_or_insert(format!("{}: {e}", from.display())); }
                }
            });
            if let Some(e) = failed { return Err(fail("io", e)); }
            store.create_markdown_in(&doc, fdl_core::markdown::front_matter(text).0, parent)
        }
        FileKind::DocxXml => store.import_into(path, parent),
        FileKind::Csv => {
            let mut base = fdl_core::table::Base::default();
            let t = fdl_core::table::csv::import(&mut base, &stem, text);
            base.tables.push(t);
            store.create_table_in(&stem, &base, parent)
        }
        FileKind::Board => {
            let board = fdl_core::whiteboard::Board::from_file(text).map_err(|e| fail("parse", format!("{}: {e:#}", path.display())))?;
            store.create_board_in(&stem, &board, parent)
        }
    };
    made.map_err(|e| fail("io", format!("{}: {e:#}", path.display())))
}

/// A picture a block shows from outside the library (`src` an absolute path
/// or `file://` URL to an image that exists), and where its copy goes in
/// `assets`: `<8 hex>-<name>.<ext>`, as the app names them. `n` tells copies apart.
pub(crate) fn picture_copy(top: &Path, assets: &Path, src: &str, n: usize) -> Option<(PathBuf, PathBuf)> {
    let from = PathBuf::from(fdl_core::markdown::percent_decode(src.strip_prefix("file://").unwrap_or(src)));
    if !from.is_absolute() || from.starts_with(top) { return None; }
    let ext = from.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !["jpeg", "jpg", "png", "gif", "webp", "bmp"].contains(&ext.as_str()) || !from.is_file() { return None; }
    if from.metadata().map(|m| m.len()).unwrap_or(0) > IMPORT_LIMIT { return None; }
    let stem: String = from.file_stem().and_then(|s| s.to_str()).unwrap_or("image").chars().map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c }).take(80).collect();
    let stem = stem.trim().trim_start_matches('.');
    let tag = sha1_smol::Sha1::from(format!("{}\0{n}\0{}", from.display(), fdl_core::time::now_ms())).digest().to_string();
    Some((from.clone(), assets.join(format!("{}-{}.{ext}", &tag[..8], if stem.is_empty() { "image" } else { stem }))))
}
