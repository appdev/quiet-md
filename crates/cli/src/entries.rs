//! What the sidebar and a folder page do to a document or a folder as a
//! whole: rename, move (into a folder of any top-level folder, or to a place
//! among its siblings, as a drag does), move to the trash, pin, copy. A
//! folder is named by its path or name (a trailing `/` says it is one); a
//! folder's 正文 stands for its folder, as the two are one row in the app.
//! Each is kept until commit, as every write is.

use serde_json::{Value, json};

use crate::fail::{R, fail};
use crate::session::{Pending, Session, arg, kind_of, need};

/// A document or folder a command names.
pub(crate) struct Item {
    pub(crate) id: String,
    pub(crate) top: String,
    pub(crate) path: String,
    pub(crate) kind: &'static str,
    pub(crate) title: String,
}

impl Session {
    /// The document or folder `spec` names. A document made in this run is
    /// `not_yet`; a top-level folder is `top_folder` (`qingyu folders` handles those).
    pub(crate) fn item_at(&mut self, spec: &str, rev: Option<&str>) -> R<Item> {
        let s = spec.trim();
        let folder_only = s.len() > 1 && s.ends_with('/');
        let doc = if folder_only { None } else if self.docs.iter().any(|d| d.key == s || d.path == s.trim_matches('/')) { Some(Ok(String::new())) } else { Some(self.find_entry(s)) };
        match doc {
            Some(Ok(id)) => {
                // A folder's 正文 is its folder's row.
                if let Some(f) = self.entries.iter().find(|e| !id.is_empty() && e.note.as_deref() == Some(id.as_str())).cloned() { return Ok(self.item_of(&f)); }
                let mut a = json!({ "doc": s });
                if let Some(r) = rev { a["rev"] = json!(r); }
                let i = self.doc_arg(&a)?;
                let id = self.saved_id(i)?;
                let d = &self.docs[i];
                Ok(Item { id, top: d.top.clone(), path: d.path.clone(), kind: d.kind, title: d.title.clone() })
            }
            Some(Err(e)) if !matches!(e.code.as_ref(), "not_found" | "not_a_document") => Err(e),
            doc => match self.locate(Some(s.trim_end_matches('/'))) {
                Ok(Some((_, Some(id)))) => { let e = self.entry_by_id(&id).cloned().ok_or_else(|| fail("not_found", format!("no folder {s:?}")))?; Ok(self.item_of(&e)) }
                Ok(Some((k, None))) => Err(fail("top_folder", format!("{} is a top-level folder", self.top_name(&k))).hint("`qingyu folders rename|remove|order` changes the top-level folders")),
                Ok(None) => Err(fail("bad_args", "主页 itself is no document or folder")),
                Err(f) => Err(match doc { Some(Err(e)) => e, _ => f }),
            },
        }
    }

    pub(crate) fn item(&mut self, a: &Value) -> R<Item> { let spec = need(a, "doc")?.to_string(); self.item_at(&spec, arg(a, "rev")) }

    pub(crate) fn item_of(&self, e: &fdl_core::store::Entry) -> Item {
        Item { id: e.id.clone(), top: e.top.clone(), path: self.label(e), kind: kind_of(e), title: e.title.clone() }
    }

    /// `rename`, `mv`, `trash`, `pin`/`unpin`, `duplicate`.
    pub(crate) fn entry_op(&mut self, op: &str, a: &Value) -> R<Value> {
        let it = self.item(a)?;
        let mut v = json!({ "path": it.path, "id": it.id, "kind": it.kind });
        match op {
            "rename" => {
                let title = need(a, "title")?.trim().to_string();
                if title.is_empty() { return Err(fail("bad_args", "a title cannot be empty")); }
                v["rename"] = json!(title);
                self.pending.push(Pending::Rename { id: it.id, title });
            }
            "trash" => { v["trash"] = json!(true); self.pending.push(Pending::Trash { id: it.id }); }
            "pin" | "unpin" => { v["pinned"] = json!(op == "pin"); self.pending.push(Pending::Pin { id: it.id, on: op == "pin" }); }
            "duplicate" => {
                // As the app names it: "<标题> 副本".
                let title = arg(a, "title").map(str::to_string).unwrap_or_else(|| format!("{} 副本", it.title));
                v["duplicate"] = json!(title);
                self.pending.push(Pending::Duplicate { id: it.id, title });
            }
            _ => return self.mv(it, a),
        }
        Ok(v)
    }

    /// `mv ITEM FOLDER` into another folder (any top-level folder: the files go
    /// over, links follow), and/or among its siblings: `before`/`after` one,
    /// `to: start|end`, as a drag in the sidebar or a folder page's 手动排序 does.
    fn mv(&mut self, it: Item, a: &Value) -> R<Value> {
        let anchor = ["before", "after"].into_iter().find_map(|k| arg(a, k).map(|s| (k, s.to_string())));
        let sib = match &anchor { Some((_, s)) => Some(self.item_at(s, None)?), None => None };
        let to = arg(a, "to");
        if let Some(t) = to && !matches!(t, "start" | "end") { return Err(fail("bad_args", format!("to: {t:?}; use start or end"))); }
        let (top, folder) = match (arg(a, "folder"), &sib) {
            (Some(f), _) => match self.locate(Some(f))? {
                None => return Err(fail("bad_args", "a document or folder goes in a top-level folder, not beside them").hint(format!("move it to the top of one: `qingyu mv … {}`", self.top_name(&it.top)))),
                Some(t) => t,
            },
            (None, Some(s)) => (s.top.clone(), self.entry_by_id(&s.id).and_then(|e| e.meta.parent.clone())),
            (None, None) if to.is_some() => (it.top.clone(), self.entry_by_id(&it.id).and_then(|e| e.meta.parent.clone())),
            (None, None) => return Err(fail("usage", "mv needs a folder, or a place among the siblings: --before/--after ITEM, --start, --end")),
        };
        if folder.as_deref() == Some(it.id.as_str()) { return Err(fail("bad_place", "a folder cannot go into itself")); }
        // The siblings there in the sidebar's order (`Meta::place`), less what moves.
        let mut kids: Vec<&fdl_core::store::Entry> = self.entries.iter().filter(|e| e.top == top && e.meta.parent == folder && e.id != it.id && !e.meta.local()).collect();
        kids.sort_by(|x, y| (x.meta.place(), &x.id).cmp(&(y.meta.place(), &y.id)));
        let before = match (&anchor, &sib) {
            (Some((k, _)), Some(s)) => {
                let Some(n) = kids.iter().position(|e| e.id == s.id) else {
                    if s.id == it.id { return Err(fail("bad_place", "an item cannot go next to itself")); }
                    return Err(fail("bad_place", format!("{} is not in that folder", s.path)).hint("--before/--after name a sibling in the folder it goes to"));
                };
                if *k == "before" { Some(s.id.clone()) } else { kids.get(n + 1).map(|e| e.id.clone()) }
            }
            _ if to == Some("start") => kids.first().map(|e| e.id.clone()),
            _ => None,
        };
        let shown = self.full_path(&top, &self.folder_rel(folder.as_deref()));
        let placed = anchor.is_some() || to.is_some();
        self.pending.push(Pending::Move { id: it.id.clone(), top: top.clone(), folder, before, placed });
        let mut v = json!({ "path": it.path, "id": it.id, "kind": it.kind, "to": shown });
        if top != it.top { v["across"] = json!(true); }
        Ok(v)
    }

    /// 新建子文档: where a new document under `spec` goes (checked now, made at commit).
    pub(crate) fn child_parent(&mut self, spec: &str) -> R<(String, String)> {
        let it = self.item_at(spec, None)?;
        let ok = self.lib(&it.top)?.can_have_children(&it.id);
        if !ok { return Err(fail("bad_place", format!("{} cannot hold child pages", it.path)).hint("a QingYu document (not a Markdown file, 画板 or 数据库) or a folder with a 正文 can")); }
        Ok((it.top, it.id))
    }
}

/// `on`/`off` (true/false, yes/no) as a switch.
fn switch(a: &Value, k: &str) -> R<Option<bool>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(Value::String(s)) => match s.as_str() { "on" | "true" | "yes" | "1" | "show" => Ok(Some(true)), "off" | "false" | "no" | "0" | "hide" => Ok(Some(false)), x => Err(fail("bad_args", format!("{k}: {x:?}; use on or off"))) },
        Some(x) => Err(fail("bad_args", format!("{k}: {x}; use on or off"))),
    }
}

impl Session {
    /// 文档信息 (a folder's too): where it is, its times, 字数 and 字符数, its size.
    pub(crate) fn doc_info(&mut self, a: &Value) -> R<Value> {
        let it = self.item(a)?;
        let e = self.entry_by_id(&it.id).cloned().ok_or_else(|| fail("not_found", it.path.clone()))?;
        let mut v = json!({ "path": it.path, "id": it.id, "kind": it.kind, "title": it.title, "folder": self.top_name(&it.top),
            "created": crate::session::date_ms(e.meta.created * 1000), "modified": crate::session::date_ms(e.meta.modified * 1000), "pinned": e.meta.pinned });
        if let Some(i) = &e.icon { v["icon"] = json!(i); }
        if e.meta.folder.is_some() {
            let base = format!("{}/", e.meta.rel.trim_end_matches('/'));
            let inside: Vec<&fdl_core::store::Entry> = self.entries.iter().filter(|x| x.top == it.top && x.meta.rel.starts_with(&base)).collect();
            v["documents"] = json!(inside.iter().filter(|x| x.meta.folder.is_none()).count());
            v["folders"] = json!(inside.iter().filter(|x| x.meta.folder.is_some()).count());
            v["disk"] = json!(self.lib(&it.top)?.folder_dir(Some(&it.id)).map(|p| p.display().to_string()));
            if let Some(n) = &e.note { v["note"] = json!(self.entry_by_id(n).map(|x| self.label(x))); }
            return Ok(v);
        }
        let i = self.doc_arg(&json!({ "doc": it.id }))?;
        let text = fdl_core::doc_stats::doc_text(&self.docs[i].doc);
        let (words, chars, rev) = (fdl_core::doc_stats::word_count(&text), fdl_core::doc_stats::char_count(&text), self.docs[i].rev.clone());
        let doc = self.docs[i].doc.clone();
        let store = self.lib(&it.top)?;
        // When it was made as the app's 文档信息 row says it: the front matter's date first (`doc_stats::created`).
        v["created"] = json!(crate::session::date_ms(fdl_core::doc_stats::created(e.meta.created, doc.props.as_deref()) * 1000));
        v["words"] = json!(words);
        v["chars"] = json!(chars);
        v["size"] = json!(store.size_of(&it.id, &doc));
        v["disk"] = json!(store.file_path(&it.id).map(|p| p.display().to_string()));
        v["versions"] = json!(store.versions(&it.id).len());
        v["rev"] = json!(rev);
        Ok(v)
    }

    /// A document's own settings the app keeps: 文档图标 and 封面 in the file; 页宽, 阅读模式,
    /// 显示引用列表, the pinned 目录 and the 文档信息 row in the library's index. Read, or set at commit.
    pub(crate) fn props(&mut self, a: &Value) -> R<Value> {
        let it = self.item(a)?;
        if it.kind == "folder" { return Err(fail("bad_args", format!("{} is a folder; these belong to a document", it.path))); }
        let i = self.doc_arg(&json!({ "doc": it.id }))?;
        let width = match arg(a, "width") {
            None => None,
            Some("standard" | "default" | "默认") => Some(fdl_core::store::PageWidth::Standard),
            Some("wide" | "较宽") => Some(fdl_core::store::PageWidth::Wide),
            Some("full" | "全宽") => Some(fdl_core::store::PageWidth::Full),
            Some(w) => return Err(fail("bad_args", format!("width {w:?}: use standard, wide or full"))),
        };
        let (reading, refs, outline) = (switch(a, "reading")?, switch(a, "refs")?, switch(a, "outline")?);
        let info = match arg(a, "info_row") {
            None => None,
            Some("off" | "hidden" | "hide") => Some(fdl_core::store::InfoRow { hidden: true, created: false, modified: false }),
            Some(list) => {
                let mut r = fdl_core::store::InfoRow { hidden: false, created: false, modified: false };
                for w in list.split(',').map(str::trim).filter(|w| !w.is_empty()) { match w { "created" => r.created = true, "modified" => r.modified = true, "on" | "default" => r = fdl_core::store::InfoRow::default(), x => return Err(fail("bad_args", format!("info row {x:?}: off, or created,modified"))) } }
                Some(r)
            }
        };
        // The file's own: an icon (an emoji) and a cover (a picture, copied in at commit).
        let icon = match arg(a, "icon") {
            None => None,
            Some("none" | "") => Some(None),
            Some(e) if fdl_core::emoji::is_emoji(e.trim()) => Some(Some(e.trim().to_string())),
            Some(e) => return Err(fail("bad_args", format!("icon {e:?} is not one emoji")).hint("pass one emoji, e.g. --icon 📝, or none")),
        };
        let cover = match arg(a, "cover") {
            None => None,
            Some("none" | "") => Some(None),
            Some(p) => {
                if self.sandbox { return Err(fail("sandbox", "a script cannot bring in a picture").hint("set the cover with `qingyu props DOC --cover FILE` from the shell")); }
                let dir = self.top_dir(&it.top);
                let assets = fdl_core::store::Store::assets_in(&dir);
                let path = std::path::absolute(p).map_err(|e| fail("bad_args", format!("{p}: {e}")))?;
                let (from, to) = crate::library::picture_copy(&dir, &assets, &path.to_string_lossy(), self.assets.len()).ok_or_else(|| fail("bad_args", format!("{p} is no picture (jpeg, png, gif, webp or bmp) outside the library")))?;
                self.assets.push((from, to.clone()));
                Some(Some(fdl_core::model::Cover { src: to.to_string_lossy().into_owned(), x: 0., y: 0. }))
            }
        };
        // 属性 (front matter): what the panel under the title does, one change after another
        let edits = props_edits(a)?;
        if !edits.is_empty() {
            let kind = self.docs[i].kind;
            if !matches!(kind, "doc" | "md") { return Err(fail("bad_args", format!("{} is a {kind}: only documents have properties", it.path))); }
            let d = &mut self.docs[i];
            let was = d.doc.props.clone().unwrap_or_default();
            let mut yaml = was.clone();
            for e in &edits { yaml = e.apply(&yaml)?; }
            if yaml != was { d.doc.props = Some(yaml); d.dirty = true; }
        }
        let at = |k: &str| a.get(k).and_then(Value::as_f64).map(|f| (f as f32).clamp(-1., 1.));
        let (cx, cy) = (at("cover_x"), at("cover_y"));
        let kind = self.docs[i].kind;
        if (icon.is_some() || cover.is_some() || cx.is_some() || cy.is_some()) && kind != "doc" { return Err(fail("bad_args", format!("{} is a {kind}: only a QingYu document has an icon and a cover", it.path))); }
        let d = &mut self.docs[i];
        if let Some(x) = icon && d.doc.icon != x { d.doc.icon = x; d.dirty = true; }
        if let Some(c) = cover && d.doc.cover != c { d.doc.cover = c; d.dirty = true; }
        if (cx.is_some() || cy.is_some()) && let Some(c) = &mut d.doc.cover {
            let was = (c.x, c.y);
            (c.x, c.y) = (cx.unwrap_or(c.x), cy.unwrap_or(c.y));
            if (c.x, c.y) != was { d.dirty = true; }
        }
        if width.is_some() || reading.is_some() || refs.is_some() || outline.is_some() || info.is_some() {
            self.pending.push(Pending::Props { id: it.id.clone(), width, reading, refs, outline, info });
        }
        let e = self.entry_by_id(&it.id).cloned().ok_or_else(|| fail("not_found", it.path.clone()))?;
        let d = &self.docs[i];
        let m = &e.meta;
        let w = width.or(m.width).unwrap_or_default();
        let row = info.unwrap_or(m.info);
        Ok(json!({ "path": it.path, "icon": d.doc.icon, "cover": d.doc.cover.as_ref().map(|c| json!({ "src": c.src, "x": c.x, "y": c.y })),
            "width": match w { fdl_core::store::PageWidth::Standard => "standard", fdl_core::store::PageWidth::Wide => "wide", fdl_core::store::PageWidth::Full => "full" },
            "reading": reading.unwrap_or(m.reading), "refs": refs.unwrap_or(!m.refs_hidden), "outline": outline.unwrap_or(!m.catalogue_closed),
            "info_row": if row.hidden { json!("off") } else { json!([row.created.then_some("created"), row.modified.then_some("modified")].into_iter().flatten().collect::<Vec<_>>()) },
            "properties": properties_json(d.doc.props.as_deref().unwrap_or_default()) }))
    }

    /// 转换为 Markdown / 转换为 Quiet 文档: what would be lost is listed first, and `force` goes ahead.
    pub(crate) fn convert(&mut self, a: &Value) -> R<Value> {
        let it = self.item(a)?;
        let markdown = match arg(a, "to") { Some("md" | "markdown") => true, Some("doc" | "quiet" | "xml") => false, x => return Err(fail("usage", format!("to: {x:?}; use md or doc"))) };
        if !matches!(it.kind, "doc" | "md") { return Err(fail("bad_args", format!("{} is a {}: only documents convert", it.path, it.kind))); }
        if (it.kind == "md") == markdown { return Ok(json!({ "path": it.path, "to": if markdown { "md" } else { "doc" }, "unchanged": true })); }
        let i = self.doc_arg(&json!({ "doc": it.id }))?;
        let lost: Vec<fdl_core::markdown::Loss> = if markdown { fdl_core::markdown::losses(&self.docs[i].doc) } else { vec![] };
        let names: Vec<String> = lost.iter().map(|l| snake(&format!("{l:?}"))).collect();
        if !names.is_empty() && !flag_of(a, "force") && !flag_of(a, "dry_run") {
            return Err(fail("confirm", format!("{} would lose: {}", it.path, names.join(", "))).hint("add --force to convert anyway (its text before is kept as a version)"));
        }
        self.pending.push(Pending::Convert { id: it.id.clone(), markdown });
        Ok(json!({ "path": it.path, "to": if markdown { "md" } else { "doc" }, "loses": names }))
    }
}

/// One change to a page's 属性, as `quiet props` takes them.
enum PropEdit { Yaml(String), Rename(String, String), Unset(String), Type(String, Kind), Set(String, String), Add(String, String), Remove(String, String) }

use fdl_core::props::{self, Kind, Value as PV};

/// The 属性 changes `a` asks for, in the order they apply: the YAML whole, renames, removals,
/// types, values, list items added, list items removed.
fn props_edits(a: &Value) -> R<Vec<PropEdit>> {
    let strs = |k: &str| -> Vec<String> { match a.get(k) { Some(Value::Array(v)) => v.iter().filter_map(|x| x.as_str().map(String::from)).collect(), Some(Value::String(s)) => vec![s.clone()], _ => vec![] } };
    let pair = |k: &str, s: &str| -> R<(String, String)> {
        let (key, v) = s.split_once('=').ok_or_else(|| fail("bad_args", format!("--{k} {s:?}: write KEY=VALUE")))?;
        let key = key.trim();
        if key.is_empty() { return Err(fail("bad_args", format!("--{k} {s:?}: the property has no name"))) }
        Ok((key.to_string(), v.to_string()))
    };
    let mut out = vec![];
    if let Some(y) = a.get("yaml").and_then(Value::as_str) { out.push(PropEdit::Yaml(y.to_string())) }
    for s in strs("rename") { let (k, v) = pair("rename", &s)?; out.push(PropEdit::Rename(k, v.trim().to_string())) }
    for s in strs("unset") { out.push(PropEdit::Unset(s.trim().to_string())) }
    for s in strs("type") {
        let (k, t) = pair("type", &s)?;
        let kind = match t.trim() { "text" => Kind::Text, "list" => Kind::List, "number" => Kind::Number, "checkbox" => Kind::Checkbox, "date" => Kind::Date, "datetime" => Kind::DateTime,
            x => return Err(fail("bad_args", format!("--type {k}={x}: text, list, number, checkbox, date or datetime"))) };
        out.push(PropEdit::Type(k, kind))
    }
    for s in strs("set") { let (k, v) = pair("set", &s)?; out.push(PropEdit::Set(k, v)) }
    for s in strs("add") { let (k, v) = pair("add", &s)?; out.push(PropEdit::Add(k, v)) }
    for s in strs("remove") { let (k, v) = pair("remove", &s)?; out.push(PropEdit::Remove(k, v)) }
    Ok(out)
}

impl PropEdit {
    fn apply(&self, yaml: &str) -> R<String> {
        let missing = |k: &str| fail("not_found", format!("no property {k:?}"));
        Ok(match self {
            PropEdit::Yaml(y) => if props::is_empty(y) { String::new() } else if y.ends_with('\n') { y.clone() } else { format!("{y}\n") },
            PropEdit::Rename(from, to) => {
                if props::get(yaml, from).is_none() { return Err(missing(from)) }
                if props::get(yaml, to).is_some() { return Err(fail("exists", format!("a property {to:?} is there already"))) }
                props::rename(yaml, from, to)
            }
            PropEdit::Unset(k) => { if props::get(yaml, k).is_none() { return Err(missing(k)) } props::remove(yaml, k) }
            PropEdit::Type(k, kind) => { let p = props::get(yaml, k).ok_or_else(|| missing(k))?; props::set(yaml, k, &p.value.convert(*kind)) }
            PropEdit::Set(k, v) => {
                // the type it has (a new one's: what the words look like, as YAML would read them)
                let value = match props::get(yaml, k).and_then(|p| p.value.kind(k)) {
                    Some(kind) => PV::typed(kind, v),
                    None if props::LIST_KEYS.contains(&k.as_str()) => PV::typed(Kind::List, v),
                    None => props::get(&format!("k: {}\n", v.trim()), "k").map(|p| p.value).filter(|v| !matches!(v, PV::Raw(_))).unwrap_or_else(|| PV::Text(v.trim().into())),
                };
                props::set(yaml, k, &value)
            }
            PropEdit::Add(k, v) => {
                let mut items = props::get(yaml, k).map(|p| p.value.items()).unwrap_or_default();
                items.extend(v.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from));
                props::set(yaml, k, &PV::List(items))
            }
            PropEdit::Remove(k, v) => {
                let p = props::get(yaml, k).ok_or_else(|| missing(k))?;
                let mut items = p.value.items();
                let n = items.len();
                items.retain(|i| i != v.trim());
                if items.len() == n { return Err(fail("not_found", format!("{k} has no item {v:?}"))) }
                props::set(yaml, k, &PV::List(items))
            }
        })
    }
}

/// A page's 属性 for `quiet props`: name, type, value (a list's items, a checkbox's bool, a
/// number as written; what the panel doesn't edit as `yaml`, its lines as they are).
fn properties_json(yaml: &str) -> Value {
    let mut seen = std::collections::HashSet::new();
    Value::Array(props::parse(yaml).into_iter().filter(|p| seen.insert(p.key.clone())).map(|p| {
        let ty = match p.value.kind(&p.key) { Some(Kind::Text) => "text", Some(Kind::List) => "list", Some(Kind::Number) => "number", Some(Kind::Checkbox) => "checkbox", Some(Kind::Date) => "date", Some(Kind::DateTime) => "datetime", None => "yaml" };
        let value = match &p.value {
            _ if ty == "list" => json!(p.value.items()),
            PV::Checkbox(b) => json!(b),
            PV::Raw(s) => json!(s),
            v => json!(v.display()),
        };
        json!({ "name": p.key, "type": ty, "value": value })
    }).collect())
}

fn flag_of(a: &Value, k: &str) -> bool { a.get(k).and_then(Value::as_bool).unwrap_or(false) }

/// `IconCover` as `icon_cover`.
fn snake(s: &str) -> String { let mut o = String::new(); for (i, c) in s.chars().enumerate() { if c.is_uppercase() { if i > 0 { o.push('_'); } o.extend(c.to_lowercase()); } else { o.push(c); } } o }

impl Session {
    /// 下载为 → Markdown (仅文本, or 所有内容 with `all`: pictures, files and 画板 beside it in
    /// `<name>.assets/`); a 画板 as SVG or `.excalidraw`. Writes outside the library at once.
    pub(crate) fn export(&mut self, a: &Value) -> R<Value> {
        if self.sandbox { return Err(fail("sandbox", "a script cannot write files outside the library").hint("export from the shell: qingyu export DOC --to FILE")); }
        let it = self.item(a)?;
        let to = std::path::absolute(need(a, "to")?).map_err(|e| fail("bad_args", e.to_string()))?;
        let ext = to.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        let all = flag_of(a, "all");
        if to.exists() && !flag_of(a, "force") { return Err(fail("exists", format!("{} is there already", to.display())).hint("add --force to write over it")); }
        if to.parent().is_some_and(|p| !p.is_dir()) { return Err(fail("not_found", format!("no folder {}", to.parent().unwrap_or(&to).display()))); }
        let i = match it.kind {
            "doc" | "md" | "board" => self.doc_arg(&json!({ "doc": it.id }))?,
            "table" => return Err(fail("bad_args", format!("{} is a table", it.path)).hint("tables export as CSV: qingyu table export TABLE --csv FILE")),
            k => return Err(fail("bad_args", format!("{} is a {k}: export a document", it.path))),
        };
        let root = self.top_dir(&it.top);
        let doc = self.docs[i].doc.clone();
        let mut v = json!({ "path": it.path, "file": to.display().to_string() });
        let io = |e: anyhow::Error| fail("io", format!("{}: {e:#}", to.display()));
        match (it.kind, ext.as_str()) {
            ("board", "svg" | "excalidraw") => {
                let bd = fdl_core::whiteboard::board_of(&doc).cloned().unwrap_or_default();
                let text = if ext == "svg" { fdl_core::whiteboard::svg_in(&bd, &root) } else { bd.file_json() };
                fdl_core::vfs::write(&to, text).map_err(|e| io(e.into()))?;
                v["format"] = json!(ext);
            }
            ("board", _) => return Err(fail("bad_args", "a 画板 exports to FILE.svg or FILE.excalidraw")),
            (_, "md" | "markdown") => {
                // 子页面列表 shows the pages under it: a folder's 正文 lists the folder's.
                let folder = self.entries.iter().find(|e| e.note.as_deref() == Some(it.id.as_str())).map(|e| e.id.clone());
                let mut subs: Vec<&fdl_core::store::Entry> = folder.as_deref().map(|f| self.entries.iter().filter(|e| e.top == it.top && e.meta.parent.as_deref() == Some(f) && e.id != it.id).collect()).unwrap_or_default();
                subs.sort_by(|a, b| (a.meta.place(), &a.id).cmp(&(b.meta.place(), &b.id)));
                let subs: Vec<String> = subs.iter().map(|e| e.title.clone()).collect();
                let missing = fdl_core::markdown::export_to(&doc, &to, &subs, all, &root).map_err(io)?;
                v["format"] = json!("md");
                v["all"] = json!(all);
                v["missing"] = json!(missing);
                if all { v["assets"] = json!(to.with_file_name(format!("{}.assets", to.file_stem().and_then(|s| s.to_str()).unwrap_or("doc"))).display().to_string()); }
            }
            _ => return Err(fail("bad_args", format!("export to FILE.md: {ext:?} is not one QingYu writes")).hint("PDF and printing need the app (下载为 → PDF)")),
        }
        Ok(v)
    }
}
