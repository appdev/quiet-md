//! A folder's Git history from the command line (docs/design/agent-safety-net.md):
//! `qingyu git on|off|always on|off|status`, `qingyu log [DOC]`, `qingyu revert COMMIT`.
//! The recording itself happens in `Session::commit`.

use fdl_core::git_history::{Change, Choices, Decision, History};
use serde_json::{Value, json};

use crate::fail::{R, fail};
use crate::session::Session;

/// The top-level folders a command is about: the one `--in` / DOC names, else all.
fn folders(s: &Session, only: Option<&str>) -> Vec<(String, std::path::PathBuf, String)> {
    s.tops.folders.iter().filter(|r| r.store.is_some())
        .filter(|r| only.is_none_or(|o| r.key == o))
        .map(|r| (r.key.clone(), r.path.clone(), r.store.as_ref().map(|s| s.library_id()).unwrap_or_default()))
        .filter(|f| !f.2.is_empty()).collect()
}

fn name(path: &std::path::Path) -> String { path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() }

/// `qingyu git on|off|status [--in FOLDER]`, `qingyu git always on|off`.
pub fn git(s: &mut Session, pos: &[String], only: Option<&str>) -> R<Value> {
    let io = |e: anyhow::Error| fail("io", format!("{e:#}"));
    match pos.first().map(String::as_str) {
        Some("always") => {
            let on = match pos.get(1).map(String::as_str) { Some("on") => true, Some("off") => false, _ => return Err(fail("usage", "qingyu git always on|off")) };
            Choices::set_always(on).map_err(io)?;
            Ok(json!({ "always": on }))
        }
        Some(w @ ("on" | "off")) => {
            let on = w == "on";
            let mut done = vec![];
            for (_, path, id) in folders(s, only) {
                Choices::set_folder(&id, on).map_err(io)?;
                if on { History::init(&path, &id, false).map_err(io)?; }
                done.push(json!({ "folder": name(&path), "history": on }));
            }
            Ok(json!(done))
        }
        None | Some("status") => {
            let c = Choices::load();
            let list: Vec<Value> = folders(s, only).into_iter().map(|(_, path, id)| {
                let place = fdl_core::git_history::find(&path, &id).map(|p| match p {
                    fdl_core::git_history::Place::Theirs { .. } => "your repository",
                    fdl_core::git_history::Place::Inside(_) => "in the folder (.git)",
                    fdl_core::git_history::Place::Outside(_) => "on this computer (cloud folder)",
                });
                json!({ "folder": name(&path), "history": place.is_some(), "where": place, "answer": c.folders.get(&id) })
            }).collect();
            Ok(json!({ "always": c.always, "folders": list }))
        }
        Some(x) => Err(fail("usage", format!("qingyu git {x}: say on, off, always on|off or status"))),
    }
}

/// The history of every folder (or of DOC), newest first.
pub fn log(s: &mut Session, doc: Option<&str>, limit: usize) -> R<Value> {
    let (only, path) = match doc {
        Some(d) => { let (top, rel) = s.top_and_rel(d)?; (Some(top), Some(rel)) }
        None => (None, None),
    };
    let mut all = vec![];
    for (_, folder, id) in folders(s, only.as_deref()) {
        let Some(h) = History::open(&folder, &id).map_err(|e| fail("io", format!("{e:#}")))? else { continue };
        for c in h.log(limit, path.as_deref()).map_err(|e| fail("io", format!("{e:#}")))? {
            let files: Vec<Value> = h.changes(&c.id).unwrap_or_default().into_iter().map(|f| json!({ "path": f.path, "change": match f.change { Change::Added => "added", Change::Modified => "modified", Change::Deleted => "deleted" } })).collect();
            all.push(json!({ "commit": &c.id[..12], "author": c.author, "time": c.time, "date": crate::session::date(c.time.max(0) as u64), "message": c.message.lines().next().unwrap_or(""), "folder": name(&folder), "ours": c.ours, "reverts": c.reverts, "files": files }));
        }
    }
    all.sort_by(|a, b| b["time"].as_i64().cmp(&a["time"].as_i64()));
    all.truncate(limit);
    Ok(json!(all))
}

/// `qingyu revert COMMIT`: undo that commit in whichever folder has it.
pub fn revert(s: &mut Session, commit: &str, take: &[String], dry: bool) -> R<Value> {
    let author = fdl_core::git_history::author_of(&fdl_core::provenance::actor());
    for (_, folder, id) in folders(s, None) {
        let Ok(Decision::Record(h)) = fdl_core::git_history::decide(&folder, &id, false) else { continue };
        let Ok(files) = h.changes(commit) else { continue };
        if dry { return Ok(json!({ "commit": commit, "folder": name(&folder), "would_revert": files.iter().map(|f| f.path.clone()).collect::<Vec<_>>() })) }
        let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
        let _ = h.commit_paths("你", &fdl_core::git_history::outside_message(), &paths);
        let r = h.revert(commit, &author, take).map_err(|e| fail("io", format!("{e:#}")))?;
        return Ok(json!({ "commit": commit, "folder": name(&folder), "restored": r.restored, "conflicts": r.conflicts, "revert": r.commit }));
    }
    Err(fail("not_found", format!("no commit {commit} in any folder's history")).hint("`qingyu log` lists them"))
}
