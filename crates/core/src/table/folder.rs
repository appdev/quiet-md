//! 文件夹表 (DATA_TABLE_V2 2.4, front-matter.md 第三期): a folder's pages as
//! a table, as Notion's databases and Obsidian's Bases show them. A row is a
//! page right in the folder (a Markdown file or a Quiet document), the 标题
//! column its title, a column per property (front matter) any page has,
//! typed as its values read: 文本 text, 列表 多选, 数字, 复选框, 日期 (with
//! the time when one has it). The engine is the same; only where the rows
//! come from and go to differs.
//!
//! `load` reads the folder into a `Base` and a `Folder` that remembers each
//! row's file and each column's property, and the cells as read. `plan`
//! turns what a `Doc` changed into `Change`s: a page's properties (applied
//! here, by `apply`, to the file as it is then: only the lines of what
//! changed), and what the library does itself (a new page, a renamed one,
//! one to the trash), so a page keeps its id, history and place.

use super::*;
use crate::props::{self, Kind, Value as PV};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where a folder table's rows and columns came from.
#[derive(Clone, Debug, Default)]
pub struct Folder {
    pub dir: PathBuf,
    pub table: TableId,
    /// The 标题 column.
    pub title: FieldId,
    pub rows: HashMap<RecId, Row>,
    /// Each property column's key, as last written.
    pub cols: HashMap<FieldId, String>,
    /// The locked cells (`Base::locked`) as their pages have them: their lines, key and all, put
    /// back as they were when the property comes back (a deleted column's undo).
    pub raw: HashMap<(RecId, FieldId), String>,
}

/// A page in the folder, and its cells as last read or written.
#[derive(Clone, Debug)]
pub struct Row {
    /// The file's name in the folder.
    pub file: String,
    pub title: String,
    /// Its properties as its file has them, by column, as the table writes them (an option by its
    /// name, a locked cell by its lines): what `plan` compares a row with.
    pub props: HashMap<FieldId, PV>,
}

/// One thing a change in the table asks of the folder.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A page's properties: set (None: remove), and renamed (old key, new key), in that order.
    Props { file: PathBuf, renames: Vec<(String, String)>, sets: Vec<(String, Option<PV>)> },
    /// A new row: a new page in the folder, titled so, with these properties (a row put back by
    /// undo after `Trash`: its page back from the 回收站).
    Create { rec: RecId, title: String, sets: Vec<(String, PV)> },
    /// A row's title changed: the page is renamed.
    Rename { file: PathBuf, title: String },
    /// A row deleted: its page goes to the trash.
    Trash { rec: RecId, file: PathBuf },
}

/// The pages a folder table lists: Markdown files and Quiet documents right in `dir`, by name.
pub fn page_files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && page_kind(n).is_some())
        .collect();
    v.sort_by(|a, b| crate::natural::cmp(a, b));
    v
}

/// Markdown (`true`) or a Quiet document (`false`), by the file's name.
fn page_kind(name: &str) -> Option<bool> {
    let l = name.to_ascii_lowercase();
    if l.ends_with(".md") || l.ends_with(".markdown") { Some(true) } else if l.ends_with(".xml") { Some(false) } else { None }
}

/// A page's title and properties (YAML), read from its file.
pub fn read_page(path: &Path) -> std::io::Result<(String, String)> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let text = std::fs::read_to_string(path)?;
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s).to_string();
    Ok(match page_kind(name) {
        Some(false) => {
            let doc = crate::docxml::parse(&text).map_err(|e| std::io::Error::other(e.to_string()))?;
            let t = doc.title.text.trim().to_string();
            (if t.is_empty() { stem } else { t }, doc.props.unwrap_or_default())
        }
        _ => (stem, crate::markdown::front_yaml(crate::markdown::front_matter(text.trim_start_matches('\u{feff}')).0).to_string()),
    })
}

/// The property column for `key`: a field id that stays the same each time the folder is read.
fn col_id(key: &str, taken: &HashSet<u64>) -> FieldId { stable_id(IdKind::Field, hash(key), 0, 0, |x| taken.contains(&x)) }
fn rec_id(file: &str, taken: &HashSet<u64>) -> RecId { stable_id(IdKind::Record, hash(file), 0, 0, |x| taken.contains(&x)) }
fn opt_id(field: FieldId, name: &str, taken: &HashSet<u64>) -> OptId { stable_id(IdKind::Option, hash(name), field, 0, |x| taken.contains(&x)) }
fn hash(s: &str) -> u64 { s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)) }

/// What a property's value is, for its column: its kind, None for YAML the panel doesn't edit.
fn class(v: &PV, key: &str) -> Option<FieldType> {
    Some(match v.kind(key)? { Kind::Text => FieldType::Text, Kind::List => FieldType::MultiSelect, Kind::Number => FieldType::Number, Kind::Checkbox => FieldType::Checkbox, Kind::Date | Kind::DateTime => FieldType::Date })
}

/// The table type a property's values ask for: the one most of them have (text when it's a
/// tie), and whether a date column keeps times. The values of another kind stay as they are,
/// shown and never written (`fits`).
fn column_type(values: &[&PV], key: &str) -> (FieldType, bool) {
    let mut n: Vec<(FieldType, usize)> = vec![];
    for v in values { if let Some(c) = class(v, key) { match n.iter_mut().find(|(t, _)| *t == c) { Some(e) => e.1 += 1, None => n.push((c, 1)) } } }
    let most = n.iter().map(|e| e.1).max().unwrap_or(0);
    let ty = if most == 0 || n.iter().any(|e| e.0 == FieldType::Text && e.1 == most) { FieldType::Text } else { n.iter().find(|e| e.1 == most).map_or(FieldType::Text, |e| e.0) };
    (ty, ty == FieldType::Date && values.iter().any(|v| matches!(v, PV::DateTime(_))))
}

/// The value can be a cell of a column of type `ty`, read and written back as it was.
fn fits(ty: FieldType, v: &PV) -> bool {
    match (ty, v) {
        (FieldType::Text, PV::Text(_)) | (FieldType::MultiSelect, PV::List(_)) | (FieldType::Checkbox, PV::Checkbox(_)) => true,
        (FieldType::Number, PV::Number(n)) => n.trim().parse::<f64>().is_ok(),
        (FieldType::Date, PV::Date(d) | PV::DateTime(d)) => date_ms(d).is_some(),
        _ => false,
    }
}

/// What `load` read of each page, by file name, with the size and time it was read at: a
/// page still so isn't read again (a folder of thousands, looked at again when one changes).
#[derive(Clone, Debug, Default)]
pub struct Cache(HashMap<String, (u64, String, String)>);

/// A file's size and time, as one number (`Cache`).
pub fn file_stamp(path: &Path) -> Option<u64> {
    let m = std::fs::metadata(path).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64;
    Some(t ^ m.len().rotate_left(48))
}

/// `dir`'s pages as a table named `name`. `views`: the views as `views_json` wrote them (None: one 表格视图).
pub fn load(dir: &Path, name: &str, views: Option<&str>) -> std::io::Result<(Base, Folder)> {
    load_with(dir, name, views, &mut Cache::default(), &std::sync::atomic::AtomicUsize::new(0))
}

/// `load`, reading only the pages `cache` doesn't hold as they are now (and keeping what it read
/// there), each page counted in `done` as it goes: a big folder shows how far along it is.
pub fn load_with(dir: &Path, name: &str, views: Option<&str>, cache: &mut Cache, done: &std::sync::atomic::AtomicUsize) -> std::io::Result<(Base, Folder)> {
    if !dir.is_dir() { return Err(std::io::Error::new(std::io::ErrorKind::NotFound, dir.display().to_string())) }
    let files = page_files(dir);
    let mut pages = vec![];
    for f in &files {
        let path = dir.join(f);
        let stamp = file_stamp(&path).unwrap_or(0);
        let read = match cache.0.get(f) { Some((s, t, y)) if *s == stamp && stamp != 0 => Some((t.clone(), y.clone())), _ => read_page(&path).ok() };
        done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // a page that can't be read is left out, not the whole folder
        let Some((title, yaml)) = read else { continue };
        cache.0.insert(f.clone(), (stamp, title.clone(), yaml.clone()));
        pages.push((f.clone(), title, props::parse(&yaml), yaml));
    }
    cache.0.retain(|f, _| files.contains(f));
    // columns in the order their keys first come, page by page
    let mut keys: Vec<String> = vec![];
    let mut values: HashMap<String, Vec<&PV>> = HashMap::new();
    for (_, _, ps, _) in &pages {
        for p in ps {
            if !keys.contains(&p.key) { keys.push(p.key.clone()) }
            if !(matches!(p.value, PV::Text(ref t) if t.is_empty())) { values.entry(p.key.clone()).or_default().push(&p.value) }
        }
    }
    let mut taken: HashSet<u64> = HashSet::new();
    let take = |id: u64, taken: &mut HashSet<u64>| { taken.insert(id); id };
    let table = take(stable_id(IdKind::Table, hash(name), 0, 0, |_| false), &mut taken);
    let title = take(col_id("\u{0}title", &taken), &mut taken);
    let mut t = Table { id: table, name: name.to_string(), next_auto: 1, ..Default::default() };
    t.fields.push(Field { id: title, name: "标题".into(), ty: FieldType::Text, opts: FieldOpts::default(), desc: String::new() });
    let mut folder = Folder { dir: dir.to_path_buf(), table, title, ..Default::default() };
    for k in &keys {
        let id = take(col_id(k, &taken), &mut taken);
        let (ty, time) = column_type(values.get(k).map_or(&[][..], Vec::as_slice), k);
        let mut opts = FieldOpts { time, ..Default::default() };
        if ty == FieldType::MultiSelect {
            let mut names: Vec<String> = vec![];
            for (_, _, ps, _) in &pages { for p in ps.iter().filter(|p| &p.key == k && matches!(p.value, PV::List(_))) { for i in p.value.items() { if !names.contains(&i) { names.push(i) } } } }
            for (n, nm) in names.into_iter().enumerate() {
                let oid = take(opt_id(id, &nm, &taken), &mut taken);
                opts.options.push(SelectOption { id: oid, name: nm, color: (n % 10) as u8 });
            }
        }
        t.fields.push(Field { id, name: k.clone(), ty, opts, desc: String::new() });
        folder.cols.insert(id, k.clone());
    }
    let mut locked = HashSet::new();
    let ords = order::keys_between(None, None, pages.len());
    for ((file, ttl, ps, yaml), ord) in pages.into_iter().zip(ords) {
        let id = take(rec_id(&file, &taken), &mut taken);
        let modified = std::fs::metadata(dir.join(&file)).and_then(|m| m.modified()).ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64 + crate::time::local_offset() * 1000);
        let mut r = Record { id, created: modified, modified, auto: t.next_auto, ord, ..Default::default() };
        t.next_auto += 1;
        r.cells.insert(title, Value::Text(ttl.clone()));
        for f in &t.fields[1..] {
            let Some(p) = ps.iter().find(|p| p.key == f.name) else { continue };
            if matches!(p.value, PV::Text(ref s) if s.is_empty()) { continue }
            let v = if fits(f.ty, &p.value) { cell_of(f, &p.value) } else {
                // another kind than its column's: shown as written, never changed
                locked.insert((id, f.id));
                folder.raw.insert((id, f.id), yaml[p.span.clone()].trim_end_matches(['\n', '\r']).to_string());
                Value::Text(p.value.display())
            };
            if !v.is_empty() || locked.contains(&(id, f.id)) { r.cells.insert(f.id, v); }
        }
        let props = written(&t, &locked, &folder.raw, &r);
        folder.rows.insert(id, Row { file, title: ttl, props });
        t.records.push(r);
    }
    let by_key: HashMap<&str, FieldId> = t.fields.iter().skip(1).map(|f| (f.name.as_str(), f.id)).collect();
    t.views = views.map(|j| views_from(j, title, &by_key)).filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![View { id: stable_id(IdKind::View, 1, table, 0, |x| taken.contains(&x)), name: "表格视图".into(), kind: ViewKind::Grid, opts: ViewOpts::default() }]);
    taken.extend(t.views.iter().map(|v| v.id));
    let mut base = Base { locked, ..Default::default() };
    base.ids.take(taken);
    base.tables.push(t);
    Ok((base, folder))
}

/// A property's value as a cell of `f`.
fn cell_of(f: &Field, v: &PV) -> Value {
    match (f.ty, v) {
        (FieldType::MultiSelect, v) => Value::Select(v.items().iter().filter_map(|i| f.opts.options.iter().find(|o| &o.name == i).map(|o| o.id)).collect()),
        (FieldType::Number, PV::Number(n)) => n.trim().parse::<f64>().map_or(Value::Text(n.clone()), Value::Number),
        (FieldType::Checkbox, PV::Checkbox(b)) => Value::Bool(*b),
        (FieldType::Date, PV::Date(d) | PV::DateTime(d)) => date_ms(d).map_or(Value::Text(d.clone()), Value::Date),
        (_, PV::Raw(_)) => Value::Text(v.display()),
        _ => Value::Text(v.display()),
    }
}

/// `YYYY-MM-DD[THH:MM…]` as the table's wall-clock milliseconds.
fn date_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    let (d, t) = s.split_once(['T', ' ']).unwrap_or((s, ""));
    let mut p = d.splitn(3, '-');
    let (y, m, dd) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    let mut q = t.split(':');
    let (h, mi) = (q.next().and_then(|x| x.parse().ok()).unwrap_or(0), q.next().and_then(|x| x.get(..2)).and_then(|x| x.parse().ok()).unwrap_or(0));
    Some(field::date_ms(y, m, dd, h, mi))
}

/// A cell of `f` as the property it writes (None: none, the cell is empty).
fn prop_of(f: &Field, v: &Value) -> Option<PV> {
    Some(match v {
        Value::Empty => return None,
        Value::Text(s) if s.is_empty() => return None,
        Value::Text(s) => PV::Text(s.clone()),
        Value::Number(n) => PV::Number(if n.fract() == 0. && n.abs() < 1e15 { format!("{}", *n as i64) } else { n.to_string() }),
        Value::Bool(b) => PV::Checkbox(*b),
        Value::Date(ms) => { let (y, m, d, h, mi) = field::date_parts(*ms); if f.opts.time { PV::DateTime(format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}")) } else { PV::Date(format!("{y:04}-{m:02}-{d:02}")) } }
        Value::Select(ids) => PV::List(ids.iter().filter_map(|i| f.option(*i).map(|o| o.name.clone())).collect()),
        // what a property can't hold (links, files, a formula's result) isn't written
        _ => return None,
    })
}

/// A record's properties as the table writes them (`Row::props`).
fn written(t: &Table, locked: &HashSet<(RecId, FieldId)>, raw: &HashMap<(RecId, FieldId), String>, r: &Record) -> HashMap<FieldId, PV> {
    t.fields[1..].iter().filter(|f| writable(f)).filter_map(|f| {
        let v = if locked.contains(&(r.id, f.id)) { raw.get(&(r.id, f.id)).map(|l| PV::Raw(l.clone())) } else { prop_of(f, r.get(f.id)) };
        v.map(|v| (f.id, v))
    }).collect()
}

/// The columns a property can be written from: not 标题, not computed.
fn writable(f: &Field) -> bool { !matches!(f.ty, FieldType::Formula | FieldType::Lookup | FieldType::AutoNumber | FieldType::CreatedTime | FieldType::ModifiedTime | FieldType::Link | FieldType::Attachment | FieldType::Note) }

/// What `dirty` (on `base`, read as `f` says) asks of the folder.
pub fn plan(f: &Folder, base: &Base, dirty: &Dirty) -> Vec<Change> {
    let Some(t) = base.table(f.table) else { return vec![] };
    let mut out = vec![];
    // columns renamed or gone: every page with the property
    let mut renames: Vec<(FieldId, String, String)> = vec![];
    let mut gone: Vec<(FieldId, String)> = vec![];
    if dirty.schema.contains(&f.table) {
        for (id, key) in &f.cols {
            match t.field(*id) { Some(fl) if fl.name != *key => renames.push((*id, key.clone(), fl.name.clone())), Some(_) => {}, None => gone.push((*id, key.clone())) }
        }
    }
    let rows = dirty.rows.get(&f.table);
    let removed = dirty.removed.get(&f.table);
    let mut files: BTreeMap<String, (Vec<(String, String)>, Vec<(String, Option<PV>)>)> = BTreeMap::new();
    for (id, row) in &f.rows {
        if removed.is_some_and(|r| r.contains(id)) { out.push(Change::Trash { rec: *id, file: f.dir.join(&row.file) }); continue }
        let e = files.entry(row.file.clone()).or_default();
        // only the pages that have it: the others aren't touched
        e.0 = renames.iter().filter(|r| row.props.contains_key(&r.0)).map(|r| (r.1.clone(), r.2.clone())).collect();
        e.1.extend(gone.iter().filter(|g| row.props.contains_key(&g.0)).map(|g| (g.1.clone(), None)));
        let Some(r) = t.record(*id) else { continue };
        if !rows.is_some_and(|s| s.contains(id)) && !dirty.schema.contains(&f.table) { continue }
        for fl in t.fields[1..].iter().filter(|fl| writable(fl)) {
            let was = row.props.get(&fl.id);
            // a locked cell is never rewritten from the table: back as it was, or left
            if base.locked.contains(&(*id, fl.id)) {
                if was.is_none() && let Some(lines) = f.raw.get(&(*id, fl.id)) { e.1.push((fl.name.clone(), Some(PV::Raw(lines.clone())))) }
                continue
            }
            // compared as written: an option renamed rewrites the pages that have it
            let now = prop_of(fl, r.get(fl.id));
            if now.as_ref() != was { e.1.push((fl.name.clone(), now)) }
        }
        if let Some(Value::Text(ttl)) = r.cells.get(&f.title).cloned().or(Some(Value::Text(String::new()))) && ttl.trim() != row.title && !ttl.trim().is_empty() {
            out.push(Change::Rename { file: f.dir.join(&row.file), title: ttl.trim().to_string() });
        }
    }
    for (file, (renames, sets)) in files { if !renames.is_empty() || !sets.is_empty() { out.insert(0, Change::Props { file: f.dir.join(file), renames, sets }) } }
    for r in &t.records {
        if f.rows.contains_key(&r.id) || !rows.is_some_and(|s| s.contains(&r.id)) { continue }
        let title = match r.get(f.title) { Value::Text(s) if !s.trim().is_empty() => s.trim().to_string(), _ => String::new() };
        let sets = t.fields[1..].iter().filter(|fl| writable(fl)).filter_map(|fl| prop_of(fl, r.get(fl.id)).map(|v| (fl.name.clone(), v))).collect();
        out.push(Change::Create { rec: r.id, title, sets });
    }
    out
}

/// A page's properties changed as `Props` says, in its file as it is now: only the lines of what
/// changed are rewritten (Markdown), or the document written again with them (a Quiet document).
pub fn apply(file: &Path, renames: &[(String, String)], sets: &[(String, Option<PV>)]) -> std::io::Result<bool> {
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let text = std::fs::read_to_string(file)?;
    let Some(out) = edit_page(name, &text, renames, sets)? else { return Ok(false) };
    // beside it, then over it: a reader never sees half a page
    let tmp = file.with_file_name(format!(".{name}.quiet-tmp"));
    std::fs::write(&tmp, out.as_bytes())?;
    std::fs::rename(&tmp, file)?;
    Ok(true)
}

/// Page `name`'s text `text` with its properties changed as `Props` says (None: nothing changes).
/// Only the lines of what changed are rewritten; the rest of the file stays byte for byte.
pub fn edit_page(name: &str, text: &str, renames: &[(String, String)], sets: &[(String, Option<PV>)]) -> std::io::Result<Option<String>> {
    let edit = |yaml: &str| {
        let mut y = yaml.to_string();
        for (a, b) in renames { if props::get(&y, a).is_some() && props::get(&y, b).is_none() { y = props::rename(&y, a, b) } }
        for (k, v) in sets {
            y = match v { Some(v) => props::set(&y, k, v), None if props::get(&y, k).is_some() => props::remove(&y, k), None => y };
        }
        y
    };
    let out = match page_kind(name) {
        Some(false) => {
            let mut doc = crate::docxml::parse(text).map_err(|e| std::io::Error::other(e.to_string()))?;
            let y = edit(doc.props.as_deref().unwrap_or_default());
            if doc.props.as_deref().unwrap_or_default() == y { return Ok(None) }
            doc.props = (!props::is_empty(&y)).then_some(y);
            crate::docxml::serialize(&doc)
        }
        _ => {
            // a byte-order mark stays where it is, before the front matter
            let bom = if text.starts_with('\u{feff}') { "\u{feff}" } else { "" };
            let (front, body) = crate::markdown::front_matter(&text[bom.len()..]);
            let was = crate::markdown::front_yaml(front);
            let y = edit(was);
            if y == was { return Ok(None) }
            format!("{bom}{}{body}", crate::markdown::framed_front(&y, front))
        }
    };
    Ok(Some(out))
}

/// A new page's Markdown: front matter holding `sets`, nothing else.
pub fn new_page(sets: &[(String, PV)]) -> String {
    let mut y = String::new();
    for (k, v) in sets { y = props::set(&y, k, v) }
    crate::markdown::framed_front(&y, "")
}

impl Folder {
    /// Row `rec` is page `file` again (back from the 回收站), its properties as the row has them:
    /// nothing to write for it.
    pub fn adopt(&mut self, base: &Base, rec: RecId, file: &str, title: &str) {
        let Some(r) = base.table(self.table).and_then(|t| t.record(rec)) else { return };
        let props = written(base.table(self.table).unwrap_or(&Table::default()), &base.locked, &self.raw, r);
        self.rows.insert(rec, Row { file: file.to_string(), title: title.trim().to_string(), props });
    }

    /// The table as now written: what `plan` compares with next time. `created` maps a new row
    /// to the file it was written to; `renamed` a row's file to its new name.
    pub fn settle(&mut self, base: &Base, created: &[(RecId, String)], renamed: &[(String, String)]) {
        let Some(t) = base.table(self.table) else { return };
        for (rec, file) in created { self.rows.insert(*rec, Row { file: file.clone(), title: String::new(), props: HashMap::new() }); }
        for (from, to) in renamed { for r in self.rows.values_mut() { if r.file == *from { r.file = to.clone() } } }
        self.rows.retain(|id, _| t.record(*id).is_some());
        for (id, row) in self.rows.iter_mut() {
            let Some(r) = t.record(*id) else { continue };
            row.props = written(t, &base.locked, &self.raw, r);
            if let Value::Text(s) = r.get(self.title) { row.title = s.trim().to_string() }
        }
        self.cols = t.fields[1..].iter().map(|f| (f.id, f.name.clone())).collect();
    }
}

/// How many pages have one of properties `keys` (by the table's cells): what deleting or renaming
/// those columns rewrites, to say before it does.
pub fn pages_with(f: &Folder, base: &Base, keys: &[String]) -> usize {
    let Some(t) = base.table(f.table) else { return 0 };
    let ids: Vec<FieldId> = t.fields[1..].iter().filter(|fl| keys.contains(&fl.name)).map(|fl| fl.id).collect();
    t.records.iter().filter(|r| f.rows.contains_key(&r.id) && ids.iter().any(|i| !r.get(*i).is_empty() || base.locked.contains(&(r.id, *i)))).count()
}

/// The table's views, to keep with the folder (its settings), and read back by `load`: each view's
/// id, name, kind and options, and the property each column id stood for, so a view finds its
/// columns by property even if their ids come out otherwise next time.
pub fn views_json(base: &Base, table: TableId) -> String {
    let Some(t) = base.table(table) else { return String::new() };
    let views: Vec<serde_json::Value> = t.views.iter().map(|v| serde_json::json!({ "id": v.id, "name": v.name, "kind": v.kind, "opts": v.opts })).collect();
    let cols: BTreeMap<String, &str> = t.fields.iter().enumerate().map(|(i, f)| (f.id.to_string(), if i == 0 { "\u{0}title" } else { f.name.as_str() })).collect();
    serde_json::json!({ "views": views, "cols": cols }).to_string()
}

/// `views_json`'s views, their columns found again by property.
fn views_from(j: &str, title: FieldId, by_key: &HashMap<&str, FieldId>) -> Vec<View> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(j) else { return vec![] };
    let mut moved: HashMap<FieldId, FieldId> = HashMap::new();
    if let Some(cols) = v.get("cols").and_then(|c| c.as_object()) {
        for (id, key) in cols {
            let (Ok(old), Some(key)) = (id.parse::<u64>(), key.as_str()) else { continue };
            let new = if key == "\u{0}title" { Some(title) } else { by_key.get(key).copied() };
            if let Some(n) = new && n != old { moved.insert(old, n); }
        }
    }
    v.get("views").and_then(|a| a.as_array()).into_iter().flatten().filter_map(|x| {
        let mut opts: ViewOpts = serde_json::from_value(x.get("opts")?.clone()).ok()?;
        ops::rename_fields(&mut opts, &moved);
        Some(View { id: x.get("id")?.as_u64()?, name: x.get("name")?.as_str()?.to_string(), kind: serde_json::from_value(x.get("kind")?.clone()).unwrap_or_default(), opts })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp { fn path(&self) -> &Path { &self.0 } }
    impl Drop for Tmp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    fn dir(files: &[(&str, &str)]) -> Tmp {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("quiet-folder-table-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (n, t) in files { std::fs::write(d.join(n), t).unwrap() }
        Tmp(d)
    }

    fn col(base: &Base, name: &str) -> FieldId { base.tables[0].field_named(name).unwrap().id }
    fn rec(base: &Base, f: &Folder, file: &str) -> RecId { base.tables[0].records.iter().find(|r| f.rows[&r.id].file == file).unwrap().id }

    fn write(f: &mut Folder, doc: &mut Doc) -> Vec<Change> {
        let changes = plan(f, &doc.base, &doc.dirty);
        for c in &changes { if let Change::Props { file, renames, sets } = c { apply(file, renames, sets).unwrap(); } }
        f.settle(&doc.base, &[], &[]);
        doc.dirty = Dirty::default();
        changes
    }

    #[test]
    fn a_folder_reads_as_a_table() {
        let d = dir(&[
            ("三体.md", "---\ntags:\n  - 科幻\n评分: 5\n读完: true\n日期: 2026-12-01\n---\n\n正文\n"),
            ("活着.md", "---\ntags: [小说]\n评分: 4.5\n---\n正文\n"),
            ("没有属性.md", "正文\n"),
            ("图片.png", "x"),
            (".隐藏.md", "x"),
        ]);
        let (base, f) = load(d.path(), "读书", None).unwrap();
        let t = &base.tables[0];
        assert_eq!(t.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["标题", "tags", "评分", "读完", "日期"]);
        assert_eq!(t.fields.iter().map(|f| f.ty).collect::<Vec<_>>(), [FieldType::Text, FieldType::MultiSelect, FieldType::Number, FieldType::Checkbox, FieldType::Date]);
        assert_eq!(t.records.len(), 3);
        let r = t.record(rec(&base, &f, "三体.md")).unwrap();
        assert_eq!(r.get(f.title), &Value::Text("三体".into()));
        assert_eq!(r.get(col(&base, "评分")), &Value::Number(5.));
        assert_eq!(r.get(col(&base, "读完")), &Value::Bool(true));
        let tags = t.field(col(&base, "tags")).unwrap();
        assert_eq!(tags.opts.options.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["科幻", "小说"]);
        // read again: the same ids
        let (again, f2) = load(d.path(), "读书", None).unwrap();
        assert_eq!(again.tables[0].fields.iter().map(|f| f.id).collect::<Vec<_>>(), t.fields.iter().map(|f| f.id).collect::<Vec<_>>());
        assert_eq!(rec(&again, &f2, "活着.md"), rec(&base, &f, "活着.md"));
    }

    #[test]
    fn edits_go_back_into_the_pages() {
        let d = dir(&[
            ("三体.md", "---\n# 读书\ntags:\n  - 科幻\n评分: 5\n---\n\n正文\n"),
            ("活着.md", "正文\n"),
        ]);
        let (base, mut f) = load(d.path(), "读书", None).unwrap();
        let mut doc = Doc::new(base);
        let t = f.table;
        let (sti, hz) = (rec(&doc.base, &f, "三体.md"), rec(&doc.base, &f, "活着.md"));
        let score = col(&doc.base, "评分");
        doc.set_cells(t, vec![(sti, score, Value::Number(4.)), (hz, score, Value::Number(3.5))]);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("三体.md")).unwrap(), "---\n# 读书\ntags:\n  - 科幻\n评分: 4\n---\n\n正文\n");
        assert_eq!(std::fs::read_to_string(d.path().join("活着.md")).unwrap(), "---\n评分: 3.5\n---\n正文\n");
        // a column renamed, one dropped, one new and filled
        let tags = col(&doc.base, "tags");
        let mut renamed = doc.base.tables[0].field(score).unwrap().clone();
        renamed.name = "得分".into();
        doc.change_field(t, renamed);
        doc.remove_fields(t, &[tags]);
        let done = doc.add_field(t, None, "读完", FieldType::Checkbox, FieldOpts::default()).unwrap();
        doc.set_cells(t, vec![(hz, done, Value::Bool(true))]);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("三体.md")).unwrap(), "---\n# 读书\n得分: 4\n---\n\n正文\n");
        assert_eq!(std::fs::read_to_string(d.path().join("活着.md")).unwrap(), "---\n得分: 3.5\n读完: true\n---\n正文\n");
        // emptied (an unticked box is empty to the table): the property goes, and with the last one the front matter
        doc.set_cells(t, vec![(hz, done, Value::Bool(false))]);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("活着.md")).unwrap(), "---\n得分: 3.5\n---\n正文\n");
        doc.set_cells(t, vec![(hz, col(&doc.base, "得分"), Value::Empty)]);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("活着.md")).unwrap(), "正文\n");
    }

    #[test]
    fn rows_made_renamed_and_deleted_are_the_librarys_to_do() {
        let d = dir(&[("一.md", "---\n状态: 在读\n---\n")]);
        let (base, f) = load(d.path(), "书", None).unwrap();
        let mut doc = Doc::new(base);
        let t = f.table;
        let one = rec(&doc.base, &f, "一.md");
        doc.set_cells(t, vec![(one, f.title, Value::Text("壹".into()))]);
        let new = doc.add_records(t, None, 1, &[])[0];
        doc.set_cells(t, vec![(new, f.title, Value::Text("二".into())), (new, col(&doc.base, "状态"), Value::Text("想读".into()))]);
        let changes = plan(&f, &doc.base, &doc.dirty);
        assert!(changes.contains(&Change::Rename { file: d.path().join("一.md"), title: "壹".into() }));
        assert!(changes.contains(&Change::Create { rec: new, title: "二".into(), sets: vec![("状态".into(), PV::Text("想读".into()))] }));
        assert_eq!(new_page(&[("状态".into(), PV::Text("想读".into()))]), "---\n状态: 想读\n---\n");
        doc.remove_records(t, &[one]);
        assert!(plan(&f, &doc.base, &doc.dirty).contains(&Change::Trash { rec: one, file: d.path().join("一.md") }));
    }

    #[test]
    fn a_quiet_document_keeps_its_properties_too() {
        let d = dir(&[("周报.xml", "<title>周报</title>\n<properties>\n  <property name=\"状态\">草稿</property>\n</properties>\n<p>正文</p>\n")]);
        let (base, mut f) = load(d.path(), "周报", None).unwrap();
        assert_eq!(base.tables[0].records[0].get(f.title), &Value::Text("周报".into()));
        let mut doc = Doc::new(base);
        let r = doc.base.tables[0].records[0].id;
        doc.set_cells(f.table, vec![(r, col(&doc.base, "状态"), Value::Text("定稿".into()))]);
        write(&mut f, &mut doc);
        let again = crate::docxml::parse(&std::fs::read_to_string(d.path().join("周报.xml")).unwrap()).unwrap();
        assert_eq!(again.props.as_deref(), Some("状态: 定稿\n"));
        assert_eq!(again.blocks.len(), 1);
    }

    /// An Obsidian-style folder, read and its table written with nothing changed: every file
    /// byte for byte as it was. One cell changed: only that line.
    #[test]
    fn nothing_changed_writes_nothing() {
        let files: [(&str, &str); 6] = [
            ("引号.md", "---\n# 读书清单\ntitle: \"三体\"\naliases: ['ST', \"三体\"]\ntags: [科幻, 小说]   # 流式\n评分: 5\ncreated: 2026-12-01T09:30\n---\n正文\n"),
            ("嵌套.md", "---\nauthor:\n  name: 刘慈欣\n  born: 1963\n评分: 4\n---\n\n正文\n"),
            ("回车.md", "---\r\n评分: 3\r\n状态: 在读\r\n---\r\n\r\n正文\r\n"),
            ("字节序.md", "\u{feff}---\n评分: 2\n---\n正文\n"),
            ("空.md", ""),
            ("无属性.md", "# 只有正文\n\n- [ ] 待办\n"),
        ];
        let d = dir(&files);
        let (base, mut f) = load(d.path(), "库", None).unwrap();
        let mut doc = Doc::new(base);
        assert!(plan(&f, &doc.base, &doc.dirty).is_empty());
        // a view changed (sorted, a width): still no page touched
        let (t, v) = (f.table, doc.base.tables[0].views[0].id);
        let score = col(&doc.base, "评分");
        doc.edit_view(t, v, |v| { v.opts.sorts.push(SortBy { field: score, desc: false }); v.opts.widths.insert(score, 200.); });
        assert!(write(&mut f, &mut doc).is_empty());
        for (n, text) in files { assert_eq!(std::fs::read(d.path().join(n)).unwrap(), text.as_bytes(), "{n}"); }
        // one cell: that line, the file's own line breaks, the rest as it was
        let (hui, bom) = (rec(&doc.base, &f, "回车.md"), rec(&doc.base, &f, "字节序.md"));
        doc.set_cells(t, vec![(hui, score, Value::Number(5.)), (bom, score, Value::Number(1.))]);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("回车.md")).unwrap(), "---\r\n评分: 5\r\n状态: 在读\r\n---\r\n\r\n正文\r\n");
        assert_eq!(std::fs::read_to_string(d.path().join("字节序.md")).unwrap(), "\u{feff}---\n评分: 1\n---\n正文\n");
        for (n, text) in files.iter().filter(|(n, _)| !["回车.md", "字节序.md"].contains(n)) { assert_eq!(std::fs::read(d.path().join(n)).unwrap(), text.as_bytes(), "{n}"); }
    }

    /// A page without properties gets front matter only when a value is put in for it.
    #[test]
    fn empty_cells_write_nothing() {
        let d = dir(&[("有.md", "---\n评分: 5\n---\n正文\n"), ("没有.md", "正文\n")]);
        let (base, mut f) = load(d.path(), "库", None).unwrap();
        let mut doc = Doc::new(base);
        let t = f.table;
        let done = doc.add_field(t, None, "读完", FieldType::Checkbox, FieldOpts::default()).unwrap();
        let note = doc.add_field(t, None, "备注", FieldType::Text, FieldOpts::default()).unwrap();
        let none = rec(&doc.base, &f, "没有.md");
        // filled and emptied again before the write: nothing
        doc.set_cells(t, vec![(none, note, Value::Text("x".into()))]);
        doc.set_cells(t, vec![(none, note, Value::Empty), (none, done, Value::Bool(false))]);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("没有.md")).unwrap(), "正文\n");
        assert_eq!(std::fs::read_to_string(d.path().join("有.md")).unwrap(), "---\n评分: 5\n---\n正文\n");
        doc.set_cells(t, vec![(none, note, Value::Text("想读".into()))]);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("没有.md")).unwrap(), "---\n备注: 想读\n---\n正文\n");
    }

    /// A property of several kinds: the column takes the kind most pages have; the others are
    /// shown as written, can't be changed in the table and are never written from it.
    #[test]
    fn values_of_another_kind_stay_as_they_are() {
        let d = dir(&[
            ("一.md", "---\n评分: 5\n作者:\n  名: 刘慈欣\n---\n"),
            ("二.md", "---\n评分: 4\n作者: 余华\n---\n"),
            ("三.md", "---\n评分: \"很好\"\n作者: 钱锺书\n---\n"),
        ]);
        let (base, mut f) = load(d.path(), "库", None).unwrap();
        let (score, author) = (col(&base, "评分"), col(&base, "作者"));
        assert_eq!((base.tables[0].field(score).unwrap().ty, base.tables[0].field(author).unwrap().ty), (FieldType::Number, FieldType::Text));
        let (one, three) = (rec(&base, &f, "一.md"), rec(&base, &f, "三.md"));
        assert_eq!(base.tables[0].record(three).unwrap().get(score), &Value::Text("很好".into()));
        assert!(base.locked.contains(&(three, score)) && base.locked.contains(&(one, author)));
        let mut doc = Doc::new(base);
        let t = f.table;
        // typed over, pasted over: refused
        assert!(!doc.set_cells(t, vec![(three, score, Value::Number(1.))]));
        let before = doc.base.tables[0].record(one).unwrap().get(author).clone();
        doc.paste(t, &[one], &[author], &[vec!["大刘".into()]]);
        assert_eq!(doc.base.tables[0].record(one).unwrap().get(author), &before);
        // the column made text: the number cells convert in the table, the locked ones are not written
        let mut text = doc.base.tables[0].field(score).unwrap().clone();
        text.ty = FieldType::Text;
        doc.change_field(t, text);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("三.md")).unwrap(), "---\n评分: \"很好\"\n作者: 钱锺书\n---\n");
        assert_eq!(std::fs::read_to_string(d.path().join("一.md")).unwrap(), "---\n评分: \"5\"\n作者:\n  名: 刘慈欣\n---\n");
    }

    /// A column deleted from every page comes back with one undo, its values as they were
    /// (the locked ones line for line); a rename goes back the same way.
    #[test]
    fn a_whole_column_comes_back_with_one_undo() {
        let d = dir(&[("一.md", "---\n作者:\n  名: 刘慈欣\n评分: 5\n---\n"), ("二.md", "---\n作者: 余华\n评分: 4\n---\n"), ("三.md", "正文\n")]);
        let (base, mut f) = load(d.path(), "库", None).unwrap();
        let mut doc = Doc::new(base);
        let t = f.table;
        let author = col(&doc.base, "作者");
        doc.remove_fields(t, &[author]);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("一.md")).unwrap(), "---\n评分: 5\n---\n");
        assert_eq!(std::fs::read_to_string(d.path().join("二.md")).unwrap(), "---\n评分: 4\n---\n");
        assert!(doc.undo());
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("一.md")).unwrap(), "---\n评分: 5\n作者:\n  名: 刘慈欣\n---\n");
        assert_eq!(std::fs::read_to_string(d.path().join("二.md")).unwrap(), "---\n评分: 4\n作者: 余华\n---\n");
        assert_eq!(std::fs::read_to_string(d.path().join("三.md")).unwrap(), "正文\n");
        let score = col(&doc.base, "评分");
        let mut renamed = doc.base.tables[0].field(score).unwrap().clone();
        renamed.name = "得分".into();
        doc.change_field(t, renamed);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("二.md")).unwrap(), "---\n得分: 4\n作者: 余华\n---\n");
        assert!(doc.undo());
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("二.md")).unwrap(), "---\n评分: 4\n作者: 余华\n---\n");
        assert_eq!(pages_with(&f, &doc.base, &["评分".into()]), 2);
    }

    /// An option renamed: every page with it says the new name; the others stay as they were.
    #[test]
    fn an_option_renamed_renames_it_in_every_page() {
        let d = dir(&[("一.md", "---\ntags: [科幻, 小说]\n---\n"), ("二.md", "---\ntags:\n  - 小说\n---\n"), ("三.md", "---\ntags: [散文]\n---\n")]);
        let (base, mut f) = load(d.path(), "库", None).unwrap();
        let mut doc = Doc::new(base);
        let tags = col(&doc.base, "tags");
        let mut fl = doc.base.tables[0].field(tags).unwrap().clone();
        for o in &mut fl.opts.options { if o.name == "小说" { o.name = "长篇".into() } }
        doc.change_field(f.table, fl);
        write(&mut f, &mut doc);
        assert_eq!(std::fs::read_to_string(d.path().join("一.md")).unwrap(), "---\ntags:\n  - 科幻\n  - 长篇\n---\n");
        assert_eq!(std::fs::read_to_string(d.path().join("二.md")).unwrap(), "---\ntags:\n  - 长篇\n---\n");
        assert_eq!(std::fs::read_to_string(d.path().join("三.md")).unwrap(), "---\ntags: [散文]\n---\n");
    }

    /// A page read once isn't read again while it is the same; one changed is.
    #[test]
    fn a_folder_read_again_reads_only_what_changed() {
        let d = dir(&[("一.md", "---\n评分: 5\n---\n"), ("二.md", "---\n评分: 4\n---\n")]);
        let mut cache = Cache::default();
        let n = std::sync::atomic::AtomicUsize::new(0);
        load_with(d.path(), "库", None, &mut cache, &n).unwrap();
        assert_eq!(n.load(std::sync::atomic::Ordering::Relaxed), 2);
        // a stale cache entry for 一.md would show here if it were used: it isn't, the file's time is different
        cache.0.get_mut("二.md").unwrap().2 = "评分: 9\n".into();
        std::fs::write(d.path().join("一.md"), "---\n评分: 6\n---\n").unwrap();
        let (base, f) = load_with(d.path(), "库", None, &mut cache, &n).unwrap();
        let score = col(&base, "评分");
        assert_eq!(base.tables[0].record(rec(&base, &f, "一.md")).unwrap().get(score), &Value::Number(6.));
        assert_eq!(base.tables[0].record(rec(&base, &f, "二.md")).unwrap().get(score), &Value::Number(9.), "the same file: read from the cache");
    }

    #[test]
    fn views_come_back_and_find_their_columns() {
        let d = dir(&[("一.md", "---
评分: 5
状态: 在读
---
")]);
        let (base, f) = load(d.path(), "书", None).unwrap();
        let mut doc = Doc::new(base);
        let (t, v) = (f.table, doc.base.tables[0].views[0].id);
        let score = col(&doc.base, "评分");
        doc.edit_view(t, v, |v| { v.opts.sorts.push(SortBy { field: score, desc: true }); v.opts.widths.insert(score, 180.5); });
        let j = views_json(&doc.base, t);
        let (again, _) = load(d.path(), "书", Some(&j)).unwrap();
        assert_eq!(again.tables[0].views[0].opts.sorts, [SortBy { field: score, desc: true }]);
        // more pages and properties since: the view still sorts by 评分
        std::fs::write(d.path().join("二.md"), "---\n作者: 某\n评分: 3\n---\n").unwrap();
        let (more, _) = load(d.path(), "书", Some(&j)).unwrap();
        assert_eq!(more.tables[0].views[0].opts.sorts, [SortBy { field: col(&more, "评分"), desc: true }]);
        assert_eq!(more.tables[0].views[0].opts.widths.get(&col(&more, "评分")), Some(&180.5));
    }
}
