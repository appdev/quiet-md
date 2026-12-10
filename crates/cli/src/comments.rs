//! 评论 from the CLI (docs/design/comments.md 6): list a page's or a folder's
//! threads, start one on a block or a phrase in it (or the whole page), reply,
//! edit a reply, solve, reopen, delete. Each goes through `editor::Core`, as
//! the app's buttons do; a Markdown page's go to its sidecar at commit.

use fdl_core::comments::{self, Thread};
use fdl_core::editor::core::{Pos, Selection};
use fdl_core::model::{Block, Document, RichText};
use serde_json::{Value, json};

use crate::blocks;
use crate::fail::{R, fail};
use crate::session::{Session, arg, flag, need};

/// Who writes: `author`, else `QUIET_AUTHOR`, else the account's name.
pub(crate) fn author(a: &Value) -> String {
    arg(a, "author").map(str::to_string).filter(|s| !s.trim().is_empty())
        .or_else(|| std::env::var("QUIET_AUTHOR").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(comments::system_author)
}

fn md(t: &RichText) -> String {
    let b = Block::new(fdl_core::model::BlockKind::Text, t.clone());
    fdl_core::markdown::clipboard(None, &[b], std::path::Path::new("")).trim_end().to_string()
}

/// One thread as JSON: where it is, what it says, every reply.
pub(crate) fn thread_json(doc: &Document, t: &Thread, anchored: &std::collections::HashSet<String>) -> Value {
    let spans: Vec<comments::Span> = comments::spans(doc).into_iter().filter(|s| s.id == t.id).collect();
    let mut refs: Vec<String> = vec![];
    for s in &spans { if let Some(p) = blocks::pin_of(doc, s.block) && !refs.contains(&p) { refs.push(p) } }
    let anchor = if t.whole { "page" } else if !anchored.contains(&t.id) { "deleted" } else if spans.iter().all(|s| s.range.is_none()) { "block" } else { "text" };
    let mut v = json!({
        "id": t.id, "status": if t.solved.is_some() { "solved" } else { "open" }, "anchor": anchor,
        "quote": t.quote, "refs": refs, "author": t.author(), "at": comments::iso(t.at()),
        "replies": t.replies.iter().map(|r| {
            let mut x = json!({ "id": r.id, "author": r.author, "at": comments::iso(r.at), "text": md(&r.text) });
            if let Some(e) = r.edited { x["edited"] = json!(comments::iso(e)); }
            let re = comments::reactions_of(r);
            if !re.is_empty() { x["reactions"] = json!(re.into_iter().map(|(e, who)| json!({ "emoji": e, "by": who })).collect::<Vec<_>>()); }
            x
        }).collect::<Vec<_>>(),
    });
    if let Some(s) = &t.solved { v["solved_by"] = json!(s.by); v["solved_at"] = json!(comments::iso(s.at)); }
    v
}

fn wanted(t: &Thread, status: &str) -> bool {
    match status { "solved" => t.solved.is_some(), "all" => true, _ => t.solved.is_none() }
}

impl Session {
    /// `comments [DOC] [--in FOLDER] [--status open|solved|all]`: a page's threads, or every page's
    /// with any in a folder (the whole library without one), oldest first.
    pub(crate) fn comments_list(&mut self, a: &Value) -> R<Value> {
        let status = arg(a, "status").unwrap_or("open");
        if !matches!(status, "open" | "solved" | "all") { return Err(fail("bad_args", format!("status {status:?}: open, solved or all"))); }
        if arg(a, "doc").is_some() {
            let i = self.doc_arg(a)?;
            let d = &self.docs[i];
            let anchored = comments::anchored(&d.doc);
            let list: Vec<Value> = d.doc.comments.iter().filter(|t| wanted(t, status)).map(|t| thread_json(&d.doc, t, &anchored)).collect();
            return Ok(json!({ "path": d.path, "rev": d.rev, "comments": list }));
        }
        let paths = self.doc_paths_in(arg(a, "folder"))?;
        let mut out = vec![];
        for p in paths {
            let Ok(i) = self.doc_index(&p) else { continue };
            let d = &self.docs[i];
            if d.doc.comments.is_empty() { continue }
            let anchored = comments::anchored(&d.doc);
            let list: Vec<Value> = d.doc.comments.iter().filter(|t| wanted(t, status)).map(|t| thread_json(&d.doc, t, &anchored)).collect();
            if !list.is_empty() { out.push(json!({ "path": d.path, "rev": d.rev, "comments": list })); }
        }
        Ok(json!({ "documents": out }))
    }

    /// `comment DOC[#REF] TEXT [--quote PHRASE] [--page]`: a new thread on a block (its words, or
    /// the block itself when it has none), on `quote` within it, or on the whole page.
    pub(crate) fn comment_add(&mut self, a: &Value) -> R<Value> {
        let i = self.doc_arg(a)?;
        let text = blocks::inline_text(need(a, "text")?, false);
        if text.is_empty() { return Err(fail("bad_args", "an empty comment")); }
        let who = author(a);
        let page = flag(a, "page");
        let at = match arg(a, "at") { Some(r) => Some(blocks::resolve(&self.docs[i].doc, r)?), None => None };
        if !page && at.is_none() { return Err(fail("usage", "a comment needs a block (DOC#REF) or --page").hint("refs come from `qingyu outline DOC` or `qingyu blocks DOC`")); }
        let quote = arg(a, "quote").map(str::to_string);
        let id = self.edit(i, |core| {
            if page { return Ok(core.add_page_comment(&who, text)) }
            let b = at.unwrap();
            let block = core.block(b).ok_or_else(|| fail("not_found", "no such block"))?.clone();
            match &quote {
                Some(q) => {
                    if !comments::marks_text(&block.kind) { return Err(fail("bad_args", format!("a {} block takes comments as a whole: leave out --quote", blocks::kind_name(&block.kind)))); }
                    let hits: Vec<usize> = block.text.text.match_indices(q.as_str()).map(|(k, _)| k).collect();
                    let k = match (hits.len(), arg(a, "occurrence").and_then(|n| n.parse::<usize>().ok())) {
                        (0, _) => return Err(fail("not_found", format!("{q:?} is not in that block"))),
                        (_, Some(n)) if n >= 1 && n <= hits.len() => hits[n - 1],
                        (1, _) => hits[0],
                        (n, _) => return Err(fail("ambiguous", format!("{q:?} is in that block {n} times")).hint("pick one with --occurrence N (from 1)")),
                    };
                    core.block_sel = None;
                    core.sel = Selection { anchor: Pos::new(b, k), head: Pos::new(b, k + q.len()) };
                }
                None if comments::marks_text(&block.kind) && !block.text.is_empty() => {
                    core.block_sel = None;
                    core.sel = Selection { anchor: Pos::new(b, 0), head: Pos::new(b, block.text.len()) };
                }
                None => core.select_block(b),
            }
            core.add_comment(&who, text).ok_or_else(|| fail("bad_args", "nothing there to comment on"))
        })?;
        let d = &self.docs[i];
        let t = d.doc.comments.iter().find(|t| t.id == id).unwrap();
        Ok(json!({ "path": d.path, "added": thread_json(&d.doc, t, &comments::anchored(&d.doc)) }))
    }

    /// `comment reply|edit|react|solve|reopen|delete DOC ID …`. `react` gives (or takes back) the
    /// author's emoji on a reply, the first one without `--reply`.
    pub(crate) fn comment_act(&mut self, op: &str, a: &Value) -> R<Value> {
        let i = self.doc_arg(a)?;
        let id = need(a, "id")?.to_string();
        if !self.docs[i].doc.comments.iter().any(|t| t.id == id) {
            return Err(fail("not_found", format!("no comment {id} in {}", self.docs[i].path)).hint("`qingyu comments DOC --status all` lists them"));
        }
        let who = author(a);
        let reply = arg(a, "reply").map(str::to_string);
        let text = arg(a, "text").map(|t| blocks::inline_text(t, false));
        let done = self.edit(i, |core| Ok(match op {
            "comment_reply" => { let t = text.clone().filter(|t| !t.is_empty()).ok_or_else(|| fail("bad_args", "a reply needs text"))?; core.reply_comment(&id, &who, t).map(|r| json!(r)) }
            "comment_edit" => {
                let r = reply.clone().ok_or_else(|| fail("usage", "which reply: --reply ID"))?;
                let t = text.clone().filter(|t| !t.is_empty()).ok_or_else(|| fail("bad_args", "edit needs the new text"))?;
                core.edit_reply(&id, &r, t).then(|| json!(r))
            }
            "comment_react" => {
                let e = arg(a, "text").map(str::trim).filter(|e| comments::valid_reaction(e)).ok_or_else(|| fail("bad_args", "react needs one emoji"))?.to_string();
                let r = match &reply { Some(r) => r.clone(), None => core.doc.comments.iter().find(|t| t.id == id).and_then(|t| t.replies.first()).map(|r| r.id.clone()).unwrap_or_default() };
                core.react_comment(&id, &r, &who, &e).then_some(json!(r))
            }
            "comment_solve" => core.solve_comment(&id, Some(&who)).then_some(json!(true)),
            "comment_reopen" => core.solve_comment(&id, None).then_some(json!(true)),
            "comment_delete" => match &reply { Some(r) => core.delete_reply(&id, r).then_some(json!(r)), None => core.delete_comment(&id).then_some(json!(true)) },
            _ => None,
        }))?;
        let done = done.ok_or_else(|| fail("not_found", "no such reply"))?;
        let d = &self.docs[i];
        let mut v = json!({ "path": d.path, "id": id, "done": done });
        if let Some(t) = d.doc.comments.iter().find(|t| t.id == id) { v["comment"] = thread_json(&d.doc, t, &comments::anchored(&d.doc)); } else { v["deleted"] = json!(true); }
        Ok(v)
    }
}
