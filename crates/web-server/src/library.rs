use anyhow::{Context, Result, ensure};
use axum::{http::StatusCode, response::{IntoResponse, Response}};
use base64::{Engine, engine::general_purpose::STANDARD};
use fdl_core::web_library::{Change, Contents, Save, Saved, Snapshot, visible};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata},
    io::{self, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const INTERNAL: &str = ".quiet-server";

#[derive(Debug)]
pub enum Error {
    Forbidden,
    Invalid,
    Conflict,
    Disk(anyhow::Error),
}

impl From<anyhow::Error> for Error { fn from(error: anyhow::Error) -> Self { Self::Disk(error) } }
impl From<io::Error> for Error { fn from(error: io::Error) -> Self { Self::Disk(error.into()) } }

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (code, message) = match self {
            Self::Forbidden => (StatusCode::FORBIDDEN, "access denied"),
            Self::Invalid => (StatusCode::BAD_REQUEST, "invalid library change"),
            Self::Conflict => (StatusCode::CONFLICT, "the server library has changed"),
            Self::Disk(error) => {
                eprintln!("QingYu library: {error:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, "the library could not be read or saved")
            }
        };
        (code, message).into_response()
    }
}

#[derive(Serialize, Deserialize)]
struct Transaction {
    id: String,
    dirs: BTreeSet<String>,
    files: BTreeMap<String, usize>,
    deletes: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
struct Receipt { id: String, revision: String }

type Entries = BTreeMap<String, Metadata>;

pub struct Library {
    root: PathBuf,
    state: PathBuf,
    _lock: File,
}

impl Library {
    pub fn open(root: &Path) -> Result<Self> {
        let root = root.canonicalize().with_context(|| format!("opening library {}", root.display()))?;
        ensure!(root.is_dir(), "the library must be an existing directory");
        let state = root.join(INTERNAL);
        match fs::symlink_metadata(&state) {
            Ok(meta) => ensure!(meta.is_dir(), "invalid library state directory"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&state)?,
            Err(error) => return Err(error.into()),
        }
        let lock = state.join("lock");
        ensure!(!fs::symlink_metadata(&lock).is_ok_and(|m| !m.is_file()), "invalid library lock");
        let lock = File::options().write(true).create(true).truncate(false).open(lock)?;
        lock.try_lock().context("another server is using this library")?;
        let mut library = Self { root, state, _lock: lock };
        library.recover()?;
        Ok(library)
    }

    pub fn root(&self) -> &Path { &self.root }
    pub fn state_dir(&self) -> &Path { &self.state }

    pub fn sync_qingyu(&mut self, store: &dyn fdl_core::remote::qingyu::s3::ObjectStore, key: &fdl_core::remote::qingyu::crypto::SyncKey)
        -> Result<fdl_core::remote::qingyu::sync::SyncReport> {
        self.recover()?;
        fdl_core::remote::qingyu::sync::sync_folder(&self.root, store, key).map_err(anyhow::Error::msg)
    }

    fn entries(&self) -> Result<Entries> {
        fn walk(dir: &Path, prefix: &str, entries: &mut Entries) -> Result<()> {
            for item in fs::read_dir(dir)? {
                let item = item?;
                let name = item.file_name();
                let Some(name) = name.to_str() else { continue };
                let path = prefix.to_owned() + name;
                if !visible(&path) { continue }
                let meta = fs::symlink_metadata(item.path())?;
                if meta.is_dir() { walk(&item.path(), &(path.clone() + "/"), entries)?; }
                if meta.is_file() || meta.is_dir() { entries.insert(path, meta); }
            }
            Ok(())
        }
        let mut entries = Entries::new();
        walk(&self.root, "", &mut entries)?;
        Ok(entries)
    }

    pub fn snapshot(&mut self) -> Result<Snapshot, Error> {
        self.recover()?;
        let entries = self.entries()?;
        let revision = revision(&entries);
        let files = entries.into_iter().map(|(path, meta)| {
            let value = if meta.is_dir() { Contents::Directory }
                else { Contents::File(STANDARD.encode(fs::read(self.checked(&path)?)?)) };
            Ok(Change { path, value })
        }).collect::<Result<Vec<_>>>()?;
        if revision != self.revision()? { return Err(Error::Conflict) }
        Ok(Snapshot { revision, files })
    }

    pub fn revision(&self) -> Result<String> { Ok(revision(&self.entries()?)) }

    pub fn save(&mut self, save: Save) -> Result<Saved, Error> {
        self.recover()?;
        if save.id.len() != 36 || !save.id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') || save.changes.is_empty() {
            return Err(Error::Invalid);
        }
        if let Some(receipt) = read_json::<Receipt>(&self.state.join("receipt"))?
            && receipt.id == save.id { return Ok(Saved { revision: receipt.revision }); }
        let entries = self.entries()?;
        if save.revision != revision(&entries) { return Err(Error::Conflict) }
        let mut tx = Transaction { id: save.id, dirs: BTreeSet::new(), files: BTreeMap::new(), deletes: BTreeSet::new() };
        let mut paths = BTreeSet::new();
        let stage = self.state.join("stage");
        fs::create_dir(&stage)?;
        let prepared = (|| -> Result<(), Error> {
            for (number, change) in save.changes.into_iter().enumerate() {
                let Change { path, value } = change;
                if !visible(&path) || !paths.insert(path.clone()) { return Err(Error::Invalid) }
                let target = self.checked(&path)?;
                match value {
                    Contents::Directory if entries.get(&path).is_none_or(|m| m.is_dir()) => { tx.dirs.insert(path); }
                    Contents::Delete if entries.contains_key(&path) => {
                        check_delete(&target, &path)?;
                        tx.deletes.insert(path);
                    }
                    Contents::Delete => {}
                    Contents::File(data) if entries.get(&path).is_none_or(|m| m.is_file()) => {
                        let data = STANDARD.decode(data).map_err(|_| Error::Invalid)?;
                        let staged = stage.join(number.to_string());
                        fs::write(&staged, data)?;
                        File::open(staged)?.sync_all()?;
                        tx.files.insert(path, number);
                    }
                    _ => return Err(Error::Invalid),
                }
            }
            for p in tx.dirs.iter().chain(tx.files.keys()) {
                if Path::new(p).ancestors().skip(1).filter_map(Path::to_str).any(|parent| {
                    tx.deletes.contains(parent) || tx.files.contains_key(parent) || entries.get(parent).is_some_and(|m| m.is_file())
                }) { return Err(Error::Invalid) }
            }
            // On a case-insensitive volume, publishing both names would overwrite a sibling.
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                let remaining = entries.keys().filter(|p| !Path::new(p).ancestors().filter_map(Path::to_str).any(|a| tx.deletes.contains(a)));
                let mut names = BTreeMap::new();
                for path in remaining.chain(tx.dirs.iter()).chain(tx.files.keys()) {
                    if names.insert(path.to_lowercase(), path).is_some_and(|old| old != path) { return Err(Error::Invalid) }
                }
            }
            if self.revision()? != save.revision { return Err(Error::Conflict) }
            Ok(())
        })();
        if let Err(error) = prepared {
            fs::remove_dir_all(stage)?;
            return Err(error);
        }
        sync_dir(&stage)?;
        atomic(&self.state.join("pending"), |out| Ok(serde_json::to_writer(out, &tx)?))?;
        Ok(Saved { revision: self.finish(&tx)? })
    }

    fn checked(&self, rel: &str) -> Result<PathBuf> {
        ensure!(visible(rel), "invalid path");
        let mut path = self.root.clone();
        for part in rel.split('/') {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Ok(meta) => ensure!(meta.is_dir() || meta.is_file(), "unsupported entry at {rel}"),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(path)
    }

    fn recover(&mut self) -> Result<()> {
        if let Some(tx) = read_json(&self.state.join("pending"))? { self.finish(&tx)?; }
        let stage = self.state.join("stage");
        if stage.exists() { fs::remove_dir_all(stage)?; }
        Ok(())
    }

    // Staging and the journal are flushed before publishing any path. Readers run
    // after recovery, so they never see an interrupted rename or half a save.
    fn finish(&self, tx: &Transaction) -> Result<String> {
        // Remove the old name first, including renames that only differ by case.
        for rel in tx.deletes.iter().rev() {
            let path = self.checked(rel)?;
            match fs::symlink_metadata(&path) {
                Ok(meta) => {
                    check_delete(&path, rel)?;
                    if meta.is_dir() { fs::remove_dir_all(&path)?; }
                    else { fs::remove_file(&path)?; }
                    sync_dir(path.parent().context("no parent")?)?;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        for rel in &tx.dirs { mkdir(&self.checked(rel)?)?; }
        for (rel, number) in &tx.files {
            let target = self.checked(rel)?;
            mkdir(target.parent().context("no parent")?)?;
            let mut input = File::open(self.state.join("stage").join(number.to_string()))?;
            atomic(&target, |out| { io::copy(&mut input, out)?; Ok(()) })?;
        }
        let revision = self.revision()?;
        atomic(&self.state.join("receipt"), |out| Ok(serde_json::to_writer(out, &Receipt { id: tx.id.clone(), revision: revision.clone() })?))?;
        fs::remove_file(self.state.join("pending"))?;
        sync_dir(&self.state)?;
        fs::remove_dir_all(self.state.join("stage"))?;
        Ok(revision)
    }
}

fn revision(entries: &Entries) -> String {
    let mut digest = Sha256::new();
    for (path, meta) in entries {
        digest.update(path.as_bytes());
        digest.update([0, u8::from(meta.is_file())]);
        if meta.is_file() {
            digest.update(meta.len().to_le_bytes());
            let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos());
            digest.update(modified.to_le_bytes());
        }
    }
    format!("{:x}", digest.finalize())
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match File::open(path) {
        Ok(file) => Ok(Some(serde_json::from_reader(file)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn check_delete(path: &Path, prefix: &str) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(meta.is_dir() || meta.is_file(), "cannot remove {prefix}");
    if meta.is_dir() {
        for item in fs::read_dir(path)? {
            let item = item?;
            let leaf = item.file_name();
            let rel = format!("{prefix}/{}", leaf.to_str().context("non-Unicode entry")?);
            ensure!(visible(&rel), "cannot remove a folder containing {rel}");
            check_delete(&item.path(), &rel)?;
        }
    }
    Ok(())
}

fn mkdir(path: &Path) -> Result<()> {
    if path.is_dir() { return Ok(()) }
    let parent = path.parent().context("no parent")?;
    mkdir(parent)?;
    fs::create_dir(path)?;
    sync_dir(parent)
}

fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub fn atomic(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let parent = path.parent().context("no parent")?;
    let mut file = tempfile::Builder::new().prefix(".quiet-tmp-").tempfile_in(parent)?;
    write(file.as_file_mut())?;
    file.as_file_mut().flush()?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    sync_dir(parent)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "7d8b859a-e603-46df-a139-180124781409";
    const SECOND: &str = "7d8b859a-e603-46df-a139-180124781410";

    fn body(path: &str, bytes: &[u8]) -> Change { Change { path: path.into(), value: Contents::File(STANDARD.encode(bytes)) } }

    #[test]
    fn moves_a_folder_and_rejects_stale_writes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut lib = Library::open(root).unwrap();
        let before = lib.snapshot().unwrap().revision;
        let saved = lib.save(Save { id: FIRST.into(), revision: before.clone(), changes: vec![
            body("folder/note.xml", b"<title>Note</title><p>Saved</p>"),
            body("folder/.assets/attachment.txt", b"attachment"),
        ] }).unwrap();
        assert_ne!(before, saved.revision);
        assert!(matches!(lib.save(Save { id: SECOND.into(), revision: before.clone(), changes: vec![body("folder/note.xml", b"stale")] }), Err(Error::Conflict)));
        let replay = lib.save(Save { id: FIRST.into(), revision: before, changes: vec![body("folder/note.xml", b"stale")] }).unwrap();
        assert_eq!(replay.revision, saved.revision);
        lib.save(Save { id: SECOND.into(), revision: saved.revision, changes: vec![
            body("renamed/note.xml", b"<title>Note</title><p>Saved</p>"),
            body("renamed/.assets/attachment.txt", b"attachment"),
            Change { path: "renamed/empty".into(), value: Contents::Directory },
            Change { path: "folder".into(), value: Contents::Delete },
        ] }).unwrap();
        assert!(!root.join("folder").exists());
        assert!(root.join("renamed/empty").is_dir());
        assert_eq!(fs::read(root.join("renamed/.assets/attachment.txt")).unwrap(), b"attachment");
        drop(lib);
        let mut restarted = Library::open(root).unwrap();
        assert!(restarted.snapshot().unwrap().files.iter().any(|c| c.path == "renamed/note.xml"));
    }

    #[test]
    fn recovers_a_staged_write_after_restart() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let lib = Library::open(root).unwrap();
        let stage = lib.state.join("stage");
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("0"), b"new text").unwrap();
        let tx = Transaction {
            id: FIRST.into(),
            dirs: BTreeSet::new(),
            files: BTreeMap::from([("new/note.md".into(), 0)]),
            deletes: BTreeSet::from(["old.md".into()]),
        };
        fs::write(root.join("old.md"), b"old text").unwrap();
        fs::write(lib.state.join("pending"), serde_json::to_vec(&tx).unwrap()).unwrap();
        drop(lib);
        let lib = Library::open(root).unwrap();
        assert_eq!(fs::read(root.join("new/note.md")).unwrap(), b"new text");
        assert!(!root.join("old.md").exists());
        assert!(!lib.state.join("pending").exists());
        assert_eq!(read_json::<Receipt>(&lib.state.join("receipt")).unwrap().unwrap().id, FIRST);
    }

    #[test]
    fn invalid_changes_leave_the_whole_batch_unapplied() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut lib = Library::open(root).unwrap();
        let revision = lib.snapshot().unwrap().revision;
        for invalid in ["../escaped.md", ".quiet-server/receipt", "/absolute.md", "nested/.git/config"] {
            let result = lib.save(Save { id: FIRST.into(), revision: revision.clone(), changes: vec![body("valid.md", b"not saved"), body(invalid, b"invalid")] });
            assert!(matches!(result, Err(Error::Invalid)));
            assert!(!root.join("valid.md").exists());
        }
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), root.join("outside")).unwrap();
            let result = lib.save(Save { id: FIRST.into(), revision, changes: vec![body("outside/evil.md", b"invalid")] });
            assert!(result.is_err());
            assert!(!outside.path().join("evil.md").exists());
        }
    }
}
