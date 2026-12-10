//! Public snapshots, independent of the encrypted sync vault.

use super::{api::{ApiClient, ApiError}, crypto::sha256_hex};
use crate::{share_theme::ShareTheme, markdown, model::Document, remote::{Http, Request}, store};
use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap, fs, io::ErrorKind, path::{Path, PathBuf}, sync::{Mutex, MutexGuard}};
use uuid::Uuid;

pub(super) const SITE: &str = "https://share.qynotes.com";
pub(super) const FILE_LIMIT: u64 = 10 * 1024 * 1024;
pub(super) const ATTACHMENT_LIMIT: usize = 20;
pub(super) const TOTAL_LIMIT: u64 = 100 * 1024 * 1024;
pub(super) const MD_LIMIT: usize = 256 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub slug: String,
    pub url: String,
    pub version: u64,
    #[serde(default = "import_allowed")]
    pub importable: bool,
    #[serde(default)]
    pub likes: u64,
    #[serde(default)]
    pub imports: u64,
    #[serde(default)]
    author: String,
    source_id: String,
    title: String,
    markdown: String,
    #[serde(default)]
    theme_hash: Option<String>,
}

fn import_allowed() -> bool { true }

impl Record {
    fn validate(self, source: &str) -> Result<Self> {
        ensure!(self.source_id == source && self.version > 0 && self.slug.len() == 43
            && self.slug.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            && self.url == format!("{SITE}/n/{}", self.slug), "Invalid share record");
        Ok(self)
    }

    pub fn revision(&self) -> Revision { Revision { slug: self.slug.clone(), version: self.version } }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Revision { slug: String, version: u64 }

#[derive(Clone, Debug, Default)]
pub struct State {
    pub active: Option<Record>,
    pub pending: bool,
    pub complete: bool,
    pub can_discard: bool,
}

#[derive(Deserialize, Serialize)]
struct Attachment { id: String, name: String }

#[derive(Deserialize, Serialize)]
struct Pending {
    previous: Option<Revision>,
    title: String,
    markdown: String,
    #[serde(default)]
    theme: Option<ShareTheme>,
    files: Vec<Attachment>,
    #[serde(default)]
    importable: Option<bool>,
    #[serde(default)]
    author: Option<String>,
}

impl Pending {
    fn payload(&self, source: &str) -> Value {
        let mut body = json!({"title":self.title,"markdown":self.markdown});
        if let Some(theme) = &self.theme { body["theme"] = json!(theme); }
        if let Some(importable) = self.importable { body["importable"] = json!(importable); }
        if let Some(author) = &self.author { body["author"] = json!(author); }
        if let Some(revision) = &self.previous { body["version"] = json!(revision.version); }
        else { body["sourceId"] = json!(source); }
        body
    }
}

pub enum Action {
    Inspect,
    Publish { note: SavedNote, previous: Option<Revision>, importable: bool, author: String },
    Sync(std::sync::Arc<SavedNote>),
    Resume,
    Revoke(Revision),
    Discard,
}

#[derive(Default)]
pub struct Control {
    mutation: Mutex<()>,
    uploading: Mutex<Option<Revision>>,
}

impl Control {
    pub fn uploading(&self) -> Option<Revision> { self.uploading.lock().unwrap().clone() }
}

pub struct SavedNote { pub doc: Document, pub root: PathBuf, pub base: PathBuf, pub theme: Option<ShareTheme> }

/// A note's existing library ID is stable over moves and is never sent as a source path.
pub fn source_id(id: &str) -> String { format!("quiet-{}", sha256_hex(id.as_bytes())) }

fn owner<H: Http>(api: &ApiClient<H>, source: &str) -> Result<Option<Record>> {
    let listing: Vec<Record> = api.authed("GET", "shares", None)?;
    let Some(row) = listing.into_iter().find(|r| r.source_id == source) else { return Ok(None) };
    let row = row.validate(source)?;
    match api.authed::<Record>("GET", &format!("shares/{}", row.slug), None) {
        Ok(detail) => Ok(Some(detail.validate(source)?)),
        Err(e) if e.status == 404 => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn refs(markdown: &str) -> impl Iterator<Item = String> + '_ {
    crate::share_markdown::references(markdown)
}

fn live_files<H: Http>(api: &ApiClient<H>, record: &Record) -> Result<BTreeMap<String, Value>> {
    let response = api.http.send(Request { method: "GET".into(), url: format!("{SITE}/api/public/v1/shares/{}", record.slug), ..Request::default() })
        .map_err(|_| ApiError::new(0, "network", "Could not check the public share"))?;
    if response.status == 429 || response.status >= 500 {
        return Err(ApiError::new(response.status, "unavailable", "Could not check the public share").into());
    }
    let reply: Value = serde_json::from_slice(&response.body)?;
    ensure!(response.status == 200 && reply["status"] == "ok", "Could not check the public share");
    Ok(serde_json::from_value(reply["data"]["files"].clone())?)
}

fn read_pending(dir: &Path) -> Result<Option<Pending>> {
    match fs::read(dir.join("publish.json")) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn clear(dir: &Path) -> Result<()> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn private_dir(dir: &Path, parents: bool) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(parents);
    #[cfg(unix)]
    { use std::os::unix::fs::DirBuilderExt; builder.mode(0o700); }
    builder.create(dir)?;
    Ok(())
}

fn name_ok(name: &str) -> bool { !name.is_empty() && name.len() <= 255 && !name.contains(['/', '\\', '\0', '\r', '\n']) }

fn snapshot(doc: &Document, theme: Option<&ShareTheme>, root: &Path, base: &Path, previous: Option<Revision>, dir: &Path, scope: &str) -> Result<Pending> {
    let title = crate::model::display_title(&doc.title.text);
    ensure!(title.chars().count() <= 300, "Share title exceeds 300 characters");
    let root = fs::canonicalize(root)?;
    let mut files = BTreeMap::<String, Attachment>::new();
    let mut total = 0;
    let add = RefCell::new(|src: &str, explicit: Option<&str>, register: bool| -> Result<Option<String>> {
        if crate::paste::link_ok(src) || explicit.is_none() && src.starts_with('#') { return Ok(Some(src.into())); }
        let src = if explicit.is_none() { src.split('#').next().unwrap_or(src) } else { src };
        if explicit.is_none() && !crate::paste::relative_link(src) && markdown::file_url(src).is_none() { return Ok(None); }
        let decoded = markdown::percent_decode(src);
        let url_path = markdown::file_url(src);
        let raw = url_path.as_deref().unwrap_or(Path::new(&decoded));
        if explicit.is_none() && raw.extension().and_then(|e| e.to_str()).is_none_or(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown" | "xml" | "sqlite" | "excalidraw")) { return Ok(None); }
        let key = if src.starts_with("data:image/") && explicit == Some("") {
            src.to_owned()
        } else {
            let relative = if raw.is_relative() && raw.starts_with(".assets") { root.join(raw) } else { base.join(raw) };
            let path = store::export_path_in(&root, &relative.to_string_lossy()).ok_or_else(|| anyhow!("A referenced attachment is missing or outside this note's library"))?;
            let rel = path.strip_prefix(&root)?;
            ensure!(!rel.components().any(|c| matches!(c.as_os_str().to_str(), Some(".quiet" | ".git"))), "A private library file cannot be attached");
            if explicit.is_none() && path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown" | "xml" | "sqlite" | "excalidraw")) { return Ok(None); }
            path.to_string_lossy().into_owned()
        };
        if let Some(file) = files.get(&key) { return Ok(Some(format!("pane-file:{}", file.id))); }
        if !register { return Ok(None); }
        ensure!(files.len() < 20, "A share can contain at most 20 attachments");
        let (bytes, basename) = if let Some(data) = key.strip_prefix("data:image/") {
            let (kind, encoded) = data.split_once(";base64,").ok_or_else(|| anyhow!("Unsupported embedded image"))?;
            ensure!(matches!(kind, "png" | "jpeg" | "gif" | "webp") && encoded.len() as u64 <= FILE_LIMIT.div_ceil(3) * 4, "Unsupported or oversized embedded image");
            (STANDARD.decode(encoded)?, format!("image.{kind}"))
        } else {
            let path = Path::new(&key);
            let bytes = store::read_bounded(path, FILE_LIMIT).map_err(|_| anyhow!("Could not read an attachment within the 10 MiB limit"))?;
            (bytes, path.file_name().and_then(|s| s.to_str()).unwrap_or("attachment").to_owned())
        };
        ensure!(!bytes.is_empty() && bytes.len() as u64 <= FILE_LIMIT, "An attachment must be between 1 byte and 10 MiB");
        total += bytes.len() as u64;
        ensure!(total <= 100 * 1024 * 1024, "Attachments exceed 100 MiB");
        let name = explicit.filter(|n| !n.is_empty()).unwrap_or(&basename).to_owned();
        ensure!(name_ok(&name), "An attachment has an invalid filename");
        // Keep unchanged attachments on the server when a text edit replaces the snapshot.
        let mut hash = Sha256::new();
        hash.update(scope.as_bytes());
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(&bytes);
        let id = uuid::Builder::from_random_bytes(hash.finalize()[..16].try_into().unwrap()).into_uuid().to_string();
        store::write_atomic(&dir.join(&id), &bytes).context("Could not save an attachment for retry")?;
        let target = format!("pane-file:{id}");
        files.insert(key, Attachment { id, name });
        Ok(Some(target))
    });
    let error = RefCell::new(None);
    let link = |src: &str, explicit: Option<&str>| match add.borrow_mut()(src, explicit, true) {
        Ok(url) => url,
        Err(err) => { error.borrow_mut().get_or_insert(err); None }
    };
    let output = markdown::export(doc, &markdown::Options { library_dir: Some(&root), share_link: Some(&link), ..Default::default() });
    if let Some(error) = error.into_inner() { return Err(error); }
    let layout_link = |src: &str, explicit: Option<&str>| add.borrow_mut()(src, explicit, false).ok().flatten();
    let markdown = crate::share_markdown::export_layout(doc, output.text, &root, &layout_link, MD_LIMIT);
    let referenced: std::collections::BTreeSet<_> = refs(&markdown).collect();
    let files: BTreeMap<_, _> = files.into_values().filter(|f| referenced.contains(&f.id)).map(|f| (f.id.clone(), f)).collect();
    ensure!(referenced.len() == files.len(), "The note contains an existing public attachment reference");
    ensure!(!markdown.trim().is_empty() && markdown.len() <= MD_LIMIT, "Markdown must be nonempty and at most 256 KiB");
    let theme = theme.filter(|theme| theme.valid()).cloned();
    Ok(Pending { previous, title, markdown, theme, files: files.into_values().collect(), importable: None, author: None })
}

fn matches_pending(current: &Record, pending: &Pending) -> bool {
    pending.previous.as_ref().map_or(current.version == 1, |v| {
        current.slug == v.slug && (current.version == v.version || v.version.checked_add(1) == Some(current.version))
    })
        && current.title == pending.title && current.markdown == pending.markdown
        && current.theme_hash == pending.theme.as_ref().map(ShareTheme::hash)
        && pending.importable.is_none_or(|value| current.importable == value)
        && pending.author.as_ref().is_none_or(|value| current.author == *value)
}

fn filename_header(name: &str) -> String {
    name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn resume<H: Http>(api: &ApiClient<H>, source: &str, dir: &Path, pending: Pending, current: Option<Record>,
    control: &Control, mutation: MutexGuard<'_, ()>) -> Result<Record> {
    let current = match current {
        Some(current) if matches_pending(&current, &pending) => current,
        current => {
            ensure!(current.as_ref().map(Record::revision) == pending.previous, "The published version changed. Reload it before updating.");
            let result = if let Some(old) = &pending.previous {
                api.authed::<Record>("PUT", &format!("shares/{}", old.slug), Some(&pending.payload(source)))
            } else {
                api.authed::<Record>("POST", "shares", Some(&pending.payload(source)))
            };
            match result {
                Ok(record) => record.validate(source)?,
                Err(e) if e.status == 0 || e.status >= 500 || matches!(e.code.as_str(), "already_shared" | "invalid_response" | "version_conflict") => {
                    owner(api, source)?.filter(|r| matches_pending(r, &pending)).ok_or(e)?
                }
                Err(e) => return Err(e.into()),
            }
        }
    };
    ensure!(matches_pending(&current, &pending), "The published snapshot does not match the confirmed version");
    if pending.files.is_empty() {
        clear(dir)?;
        return Ok(current);
    }
    // The link already exists. Release the mutation lock so DELETE can run during a file PUT.
    *control.uploading.lock().unwrap() = Some(current.revision());
    drop(mutation);
    let upload = || -> Result<()> {
        let uploaded = live_files(api, &current)?;
        for file in pending.files.iter().filter(|f| !uploaded.contains_key(&f.id)) {
            if control.uploading().is_none() { return Ok(()); }
            ensure!(name_ok(&file.name), "Invalid saved filename");
            ensure!(Uuid::parse_str(&file.id).is_ok_and(|id| id.to_string() == file.id), "Invalid saved attachment identifier");
            let bytes = store::read_bounded(&dir.join(&file.id), FILE_LIMIT)?;
            let path = format!("/api/client/v1/shares/{}/files/{}", current.slug, file.id);
            let _: Value = api.with_access(|token| api.request("PUT", &path, vec![
                ("Authorization".into(), format!("Bearer {token}")), ("Content-Type".into(), "application/octet-stream".into()),
                ("X-File-Name".into(), filename_header(&file.name)),
            ], Some(bytes.clone())))?;
        }
        if control.uploading().is_none() { return Ok(()); }
        let uploaded = live_files(api, &current)?;
        ensure!(pending.files.iter().all(|file| uploaded.contains_key(&file.id)), "Some attachments are still unavailable. Retry uploading them.");
        Ok(())
    };
    let result = upload();
    let _mutation = control.mutation.lock().unwrap();
    if control.uploading.lock().unwrap().take().is_none() {
        return Err(ApiError::new(404, "share_revoked", "分享已撤销").into());
    }
    result?;
    clear(dir)?;
    Ok(current)
}

pub fn run<H: Http>(api: &ApiClient<H>, local: &Path, account: &str, source: &str, action: Action, control: &Control) -> Result<State> {
    let root = local.join("public-share-drafts");
    let scope = sha256_hex(format!("{account}\n{source}").as_bytes());
    let dir = root.join(&scope);
    if matches!(action, Action::Inspect) {
        let current = owner(api, source)?;
        let pending = read_pending(&dir);
        // A corrupt upload journal must still leave an active link visible and revocable.
        let pending = if current.is_some() { pending.unwrap_or_default() } else { pending? };
        return Ok(state(api, current, pending.as_ref()));
    }
    let mutation = control.mutation.lock().unwrap();
    if let Action::Revoke(expected) = action {
        let path = format!("shares/{}", expected.slug);
        ensure!(expected.slug.len() == 43 && expected.slug.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)), "Invalid share link");
        let deleted = api.authed::<Value>("DELETE", &path, None);
        let missing = |e: &ApiError| e.status == 404 && e.code == "not_found";
        let clear_draft = match deleted {
            Ok(_) => true,
            Err(e) => {
                if !missing(&e) && !api.authed::<Record>("GET", &path, None).is_err_and(|e| missing(&e)) {
                    return Err(e.into());
                }
                // Another client may already have replaced the retired link.
                matches!(owner(api, source), Ok(None))
            }
        };
        let mut uploading = control.uploading.lock().unwrap();
        if uploading.as_ref().is_some_and(|r| r.slug == expected.slug) { uploading.take(); }
        drop(uploading);
        if clear_draft { let _ = clear(&dir); }
        return Ok(State::default());
    }
    let pending = read_pending(&dir)?;
    let current = owner(api, source)?;
    match action {
        Action::Inspect | Action::Revoke(_) => unreachable!(),
        Action::Publish { note, previous, importable, author } => {
            ensure!(pending.is_none(), "Resume or discard the pending snapshot first");
            ensure!(current.as_ref().map(Record::revision) == previous, "The published version changed. Reload it before updating.");
            publish(api, source, &dir, &scope, &note, current, Some((importable, &author)), control, mutation)
        }
        Action::Sync(note) => {
            // An automatic save can only update an existing public link. It may never create one.
            let Some(active) = current else { return Ok(state(api, None, pending.as_ref())) };
            publish(api, source, &dir, &scope, &note, Some(active), None, control, mutation)
        }
        Action::Resume => {
            let active = resume(api, source, &dir, pending.ok_or_else(|| anyhow!("No pending snapshot"))?, current, control, mutation)?;
            Ok(State { active: Some(active), pending: false, complete: true, can_discard: false })
        }
        Action::Discard => {
            ensure!(!current.as_ref().zip(pending.as_ref()).is_some_and(|(r, p)| matches_pending(r, p)), "Revoke the published snapshot before discarding its pending uploads");
            clear(&dir)?;
            Ok(state(api, current, None))
        }
    }
}

fn publish<H: Http>(api: &ApiClient<H>, source: &str, dir: &Path, scope: &str, note: &SavedNote, current: Option<Record>,
    confirmed: Option<(bool, &str)>, control: &Control, mutation: MutexGuard<'_, ()>) -> Result<State> {
    private_dir(dir.parent().unwrap(), true)?;
    let stage = dir.with_file_name(Uuid::new_v4().to_string());
    private_dir(&stage, false)?;
    let prepare = || {
        let mut pending = snapshot(&note.doc, note.theme.as_ref(), &note.root, &note.base, current.as_ref().map(Record::revision), &stage, scope)?;
        if let Some((importable, author)) = confirmed { pending.importable = Some(importable); pending.author = Some(author.into()); }
        if serde_json::to_vec(&pending.payload(source))?.len() > 1024 * 1024 {
            pending.theme = None;
            ensure!(serde_json::to_vec(&pending.payload(source))?.len() <= 1024 * 1024, "Share request exceeds 1 MiB");
        }
        let journal = serde_json::to_vec(&pending)?;
        if dir.is_dir() {
            // The previous draft stays recoverable until its replacement has all its files.
            for file in &pending.files {
                let target = dir.join(&file.id);
                if !target.exists() { fs::rename(stage.join(&file.id), target)?; }
            }
            store::write_atomic(&dir.join("publish.json"), &journal)?;
        } else {
            store::write_atomic(&stage.join("publish.json"), &journal)?;
            fs::rename(&stage, dir)?;
        }
        Ok::<_, anyhow::Error>(pending)
    };
    let pending = prepare();
    let _ = clear(&stage);
    let active = resume(api, source, dir, pending?, current, control, mutation)?;
    Ok(State { active: Some(active), pending: false, complete: true, can_discard: false })
}

fn state<H: Http>(api: &ApiClient<H>, active: Option<Record>, draft: Option<&Pending>) -> State {
    let pending = draft.is_some();
    let can_discard = draft.is_some_and(|p| active.as_ref().is_none_or(|r| !matches_pending(r, p)));
    let mut complete = false;
    if let Some(record) = &active {
        complete = if refs(&record.markdown).next().is_none() { true } else {
            match live_files(api, record) { Ok(files) => refs(&record.markdown).all(|id| files.contains_key(&id)), Err(_) => false }
        };
    }
    State { active, pending, complete, can_discard }
}

pub fn auth_error(error: &anyhow::Error) -> bool { error.downcast_ref::<ApiError>().is_some_and(ApiError::is_auth_expired) }
pub fn upload_revoked(error: &anyhow::Error) -> bool { error.downcast_ref::<ApiError>().is_some_and(|e| e.code == "share_revoked") }

/// A share slug is a capability. Keep it out of the optional HTTP trace.
pub fn trace_path(path: &str) -> &str {
    for prefix in ["/api/client/v1/shares", "/api/public/v1/shares"] {
        if path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/')) { return prefix; }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{Error, Response};

    #[derive(Default)]
    struct Service(RefCell<Server>);
    #[derive(Default)]
    struct Server {
        row: Option<Value>, files: BTreeMap<String, Value>, posts: usize, puts: usize, updates: usize,
        failed: bool, fail_update: bool, fail_create: bool,
        fail_delete_reply: bool, fail_listing_after_delete: bool,
    }

    fn theme_hash(body: &Value) -> Option<String> {
        serde_json::from_value::<ShareTheme>(body["theme"].clone()).ok().map(|theme| theme.hash())
    }

    fn theme() -> Option<ShareTheme> {
        Some(ShareTheme { css: ":root{--theme-base:feishu}".into(), doc_font: None, code_font: None, body_size: 16. })
    }

    impl Http for Service {
        fn send(&self, request: Request) -> crate::remote::Result<Response> {
            let mut s = self.0.borrow_mut();
            let body = || serde_json::from_slice::<Value>(request.body.as_deref().unwrap()).unwrap();
            let reply = |status, data| Ok(Response { status, body: serde_json::to_vec(&json!({ "status":"ok", "data":data })).unwrap(), ..Default::default() });
            let slug = "s".repeat(43);
            let base = "/api/client/v1/shares";
            if request.url.starts_with(SITE) {
                assert!(!request.headers.iter().any(|(key, _)| key == "Authorization"));
                return reply(200, json!({"files":s.files}));
            }
            assert!(request.headers.iter().any(|(key, value)| key == "Authorization" && value == "Bearer test-access"));
            let route = request.url.split_once(base).unwrap().1;
            let not_found = || Ok(Response { status: 404, body: br#"{"status":"error","code":"not_found","msg":"missing"}"#.to_vec(), ..Default::default() });
            match (request.method.as_str(), route) {
                ("GET", "") if s.row.is_none() && s.fail_listing_after_delete => Err(Error::Offline("listing unavailable".into())),
                ("GET", "") => reply(200, json!(s.row.iter().collect::<Vec<_>>())),
                ("GET", _) => s.row.clone().map_or_else(not_found, |row| reply(200, row)),
                ("POST", "") => {
                    s.posts += 1;
                    assert!(s.row.is_none());
                    if std::mem::take(&mut s.fail_create) { return Err(Error::Offline("create interrupted".into())); }
                    let body = body();
                    assert!(body.get("html").is_none());
                    s.row = Some(json!({"title": body["title"], "markdown":body["markdown"], "themeHash":theme_hash(&body), "sourceId":body["sourceId"], "slug":slug,
                        "url":format!("{SITE}/n/{slug}"), "version":1,"importable":body["importable"].as_bool().unwrap_or(true),"author":body["author"].as_str().unwrap_or("")}));
                    Err(Error::Offline("create reply lost".into()))
                }
                ("PUT", route) if route.contains("/files/") => {
                    s.puts += 1;
                    let id = route.rsplit('/').next().unwrap();
                    let Some(row) = s.row.as_ref() else { return not_found(); };
                    assert!(refs(row["markdown"].as_str().unwrap()).any(|r| r == id));
                    if s.puts == 2 && !s.failed { s.failed = true; return Err(Error::Offline("attachment interrupted".into())); }
                    assert!(request.headers.iter().any(|(key, value)| key == "X-File-Name" && ["photo.png", "%E9%99%84%E4%BB%B6.txt"].contains(&value.as_str())));
                    assert!(request.body.as_deref().is_some_and(|b| b == b"synthetic file" || b == b"synthetic image"));
                    s.files.insert(id.into(), json!({}));
                    reply(200, json!({"id":id}))
                }
                ("PUT", _) => {
                    if std::mem::take(&mut s.fail_update) { return Err(Error::Offline("update interrupted".into())); }
                    s.updates += 1;
                    let body = body();
                    let row = s.row.as_mut().unwrap();
                    assert_eq!(row["version"], body["version"]);
                    row["version"] = json!(row["version"].as_u64().unwrap() + 1);
                    row["title"] = body["title"].clone();
                    row["markdown"] = body["markdown"].clone();
                    row["themeHash"] = json!(theme_hash(&body));
                    for key in ["importable", "author"] { if let Some(value) = body.get(key) { row[key] = value.clone(); } }
                    let result = row.clone();
                    let keep: std::collections::BTreeSet<_> = refs(result["markdown"].as_str().unwrap()).collect();
                    s.files.retain(|id, _| keep.contains(id));
                    reply(200, result)
                }
                ("DELETE", _) => {
                    if s.row.take().is_none() { return not_found(); }
                    s.files.clear();
                    if s.fail_delete_reply { return Err(Error::Offline("delete reply lost".into())); }
                    reply(200, Value::Null)
                }
                _ => panic!("unexpected request: {} {route}", request.method),
            }
        }
    }

    #[test]
    fn revoke_during_upload_works_with_a_corrupt_draft_and_stops_remaining_files() {
        use std::{sync::mpsc, time::Duration};
        struct PausedFile {
            service: Mutex<Service>,
            started: mpsc::Sender<()>,
            resume: Mutex<mpsc::Receiver<()>>,
        }
        impl Http for PausedFile {
            fn send(&self, request: Request) -> crate::remote::Result<Response> {
                if request.method == "PUT" && request.url.contains("/files/") {
                    self.started.send(()).unwrap();
                    self.resume.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
                }
                self.service.lock().unwrap().send(request)
            }
        }
        let dir = std::env::temp_dir().join(format!("quiet-revoke-share-{}", Uuid::new_v4()));
        let assets = dir.join(".assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("photo.png"), b"synthetic image").unwrap();
        fs::write(assets.join("附件.txt"), b"synthetic file").unwrap();
        let doc = markdown::parse_file("![photo](.assets/photo.png)\n\n[附件](.assets/附件.txt)", "Synthetic", None);
        let (started_tx, started) = mpsc::channel();
        let (resume, resume_rx) = mpsc::channel();
        let api = ApiClient::new(PausedFile { service: Mutex::default(), started: started_tx, resume: Mutex::new(resume_rx) },
            Some(super::super::api::Tokens { access_token: "test-access".into(), refresh_token: "test-refresh".into(), expires_at: u64::MAX, session_expires_at: u64::MAX }));
        let control = Control::default();
        let source = source_id("revoke-during-upload");
        let perform = |action| run(&api, &dir, "owner", &source, action, &control);
        let draft = dir.join("public-share-drafts").join(sha256_hex(format!("owner\n{source}").as_bytes()));
        std::thread::scope(|scope| {
            let note = SavedNote { doc, root: dir.clone(), base: dir.clone(), theme: theme() };
            let perform = &perform;
            let publishing = scope.spawn(move || perform(Action::Publish { note, previous: None, importable: true, author: String::new() }));
            started.recv_timeout(Duration::from_secs(5)).unwrap();
            fs::write(draft.join("publish.json"), b"{corrupt").unwrap();
            let open = perform(Action::Inspect).unwrap().active.unwrap();
            assert_eq!(control.uploading(), Some(open.revision()));
            api.http.service.lock().unwrap().0.borrow_mut().fail_listing_after_delete = true;

            // A failing local cleanup also must not turn a confirmed DELETE into an error.
            fs::remove_dir_all(&draft).unwrap();
            fs::write(&draft, b"broken draft path").unwrap();
            let stopped = perform(Action::Revoke(open.revision())).unwrap();
            assert!(stopped.active.is_none() && !stopped.pending);
            assert!(control.uploading().is_none());
            resume.send(()).unwrap();
            assert!(upload_revoked(&publishing.join().unwrap().unwrap_err()));
            assert_eq!(api.http.service.lock().unwrap().0.borrow().puts, 1);
        });
        clear(&dir).unwrap();
    }

    #[test]
    fn lost_revoke_reply_is_success_when_the_exact_link_is_gone() {
        let dir = std::env::temp_dir().join(format!("quiet-revoke-share-{}", Uuid::new_v4()));
        let api = ApiClient::new(Service::default(), Some(super::super::api::Tokens {
            access_token: "test-access".into(), refresh_token: "test-refresh".into(), expires_at: u64::MAX, session_expires_at: u64::MAX,
        }));
        let control = Control::default();
        let source = source_id("lost-delete-reply");
        let perform = |action| run(&api, &dir, "owner", &source, action, &control);
        let doc = markdown::parse_file("Synthetic body", "Synthetic", None);
        private_dir(&dir, false).unwrap();
        let note = SavedNote { doc, root: dir.clone(), base: dir.clone(), theme: theme() };
        let active = perform(Action::Publish { note, previous: None, importable: true, author: String::new() }).unwrap().active.unwrap();
        api.http.0.borrow_mut().fail_delete_reply = true;
        api.http.0.borrow_mut().fail_listing_after_delete = true;
        assert!(perform(Action::Revoke(active.revision())).unwrap().active.is_none());
        assert!(perform(Action::Revoke(active.revision())).unwrap().active.is_none());
        clear(&dir).unwrap();
    }

    #[test]
    fn public_share_recovers_create_and_retries_only_unfinished_attachments() {
        let dir = std::env::temp_dir().join(format!("quiet-public-share-{}", Uuid::new_v4()));
        private_dir(&dir, false).unwrap();
        let assets = dir.join(".assets");
        fs::create_dir(&assets).unwrap();
        fs::write(assets.join("photo.png"), b"synthetic image").unwrap();
        fs::write(assets.join("附件.txt"), b"synthetic file").unwrap();
        let doc = markdown::parse_file("![photo](.assets/photo.png)\n\n[附件](.assets/附件.txt)\n\n[private](other.md)", "Synthetic", None);
        let api = ApiClient::new(Service::default(), Some(super::super::api::Tokens {
            access_token: "test-access".into(), refresh_token: "test-refresh".into(), expires_at: u64::MAX, session_expires_at: u64::MAX,
        }));
        let source = source_id("note-42");
        let control = Control::default();
        let perform = |account, action| run(&api, &dir, account, &source, action, &control);
        // what the app's HTML writer leaves for the snapshot to fill
        let publish = |doc, previous| Action::Publish { note: SavedNote { doc, root: dir.clone(), base: dir.clone(), theme: theme() }, previous, importable: true, author: String::new() };
        let missing = markdown::parse_file("[attachment](missing.pdf)", "Missing attachment", None);
        assert!(perform("account-a", publish(missing, None)).is_err());
        assert_eq!(api.http.0.borrow().posts, 0);
        assert!(perform("account-a", publish(doc, None)).is_err());
        let incomplete = perform("account-a", Action::Inspect).unwrap();
        assert!(incomplete.pending && !incomplete.complete && !incomplete.can_discard);
        let remote = incomplete.active.unwrap();
        assert!(remote.theme_hash.is_some());
        assert_eq!(refs(&remote.markdown).count(), 2);
        assert!(!remote.markdown.contains(".assets") && !remote.markdown.contains("other.md"));
        assert!(!perform("account-b", Action::Inspect).unwrap().pending);
        fs::remove_dir_all(&assets).unwrap();
        let finished = perform("account-a", Action::Resume).unwrap();
        assert!(finished.complete && !finished.pending);
        assert_eq!(api.http.0.borrow().posts, 1);
        assert_eq!(api.http.0.borrow().puts, 3);
        let original = finished.active.unwrap();
        let new = markdown::parse_file("Updated snapshot", "Synthetic", None);
        let updated = perform("account-a", publish(new.clone(), Some(original.revision()))).unwrap().active.unwrap();
        assert_eq!(updated.slug, original.slug);
        assert_eq!(updated.version, 2);
        assert!(api.http.0.borrow().files.is_empty());
        assert!(perform("account-a", publish(new, Some(original.revision()))).is_err());
        assert!(perform("account-a", Action::Revoke(updated.revision())).unwrap().active.is_none());
        clear(&dir).unwrap();
    }

    #[test]
    fn saved_notes_update_existing_links_only_and_keep_unmodified_attachments() {
        let dir = std::env::temp_dir().join(format!("quiet-public-share-{}", Uuid::new_v4()));
        private_dir(&dir, false).unwrap();
        fs::create_dir(dir.join(".assets")).unwrap();
        fs::write(dir.join(".assets/photo.png"), b"synthetic image").unwrap();
        let api = ApiClient::new(Service::default(), Some(super::super::api::Tokens {
            access_token: "test-access".into(), refresh_token: "test-refresh".into(), expires_at: u64::MAX, session_expires_at: u64::MAX,
        }));
        let source = source_id("autosave-test");
        let control = Control::default();
        let perform = |action| run(&api, &dir, "owner", &source, action, &control);
        let note = |text| SavedNote { doc: markdown::parse_file(text, "Autosave", None), root: dir.clone(), base: dir.clone(), theme: theme() };
        let sync = |text| perform(Action::Sync(std::sync::Arc::new(note(text))));
        let original = "Original\n\n![photo](.assets/photo.png)";
        assert!(sync(original).unwrap().active.is_none());
        assert_eq!(api.http.0.borrow().posts, 0);

        api.http.0.borrow_mut().fail_create = true;
        let created = perform(Action::Publish { note: note(original), previous: None, importable: true, author: "Confirmed Name".into() });
        assert!(created.is_err());
        let unstarted = sync("This save must not publish the draft").unwrap();
        assert!(unstarted.pending && unstarted.active.is_none());
        assert_eq!(api.http.0.borrow().posts, 1);
        let first = perform(Action::Resume).unwrap().active.unwrap();
        let first_files: Vec<_> = refs(&first.markdown).collect();
        assert_eq!(first_files.len(), 1);
        assert_eq!(api.http.0.borrow().puts, 1);

        let edited = "Saved edit\n\n![photo](.assets/photo.png)";
        api.http.0.borrow_mut().fail_update = true;
        assert!(sync("An earlier save\n\n![photo](.assets/photo.png)").is_err());
        let old = perform(Action::Inspect).unwrap();
        assert!(old.pending && old.complete);
        assert_eq!(old.active, Some(first.clone()));
        let updated = sync(edited).unwrap().active.unwrap();
        assert_eq!(updated.url, first.url);
        assert_eq!(updated.version, 2);
        assert!(updated.markdown.contains("Saved edit") && !updated.markdown.contains("An earlier save"));
        assert_eq!(refs(&updated.markdown).collect::<Vec<_>>(), first_files);
        assert_eq!(api.http.0.borrow().puts, 1);
        assert_eq!(sync(edited).unwrap().active, Some(updated));
        assert_eq!(api.http.0.borrow().updates, 1);

        // A version read before an automatic update still identifies the same link to revoke.
        assert!(perform(Action::Revoke(first.revision())).unwrap().active.is_none());
        assert!(sync("Edited after revocation").unwrap().active.is_none());
        assert_eq!(api.http.0.borrow().posts, 2);
        clear(&dir).unwrap();
    }
}
