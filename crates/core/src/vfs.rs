//! File access for the engine and the app. Desktop builds use the real file
//! system (`std::fs` re-exported as is); the web build (wasm32, the site's
//! live demo) keeps a library in memory, seeded from a bundle at startup, and
//! forgets edits on reload.
//!
//! Path queries go through [`PathExt`] (`p.fs_exists()` for `p.exists()`, and
//! so on) and kinds through [`KindExt`], since `Path`'s own methods always ask
//! the real file system.

use std::io;
use std::path::{Path, PathBuf};

#[cfg(not(target_family = "wasm"))]
pub use std::fs::*;

#[cfg(target_family = "wasm")]
pub use mem::*;

/// `file.sync_all()`, which on Apple systems is F_FULLFSYNC: it waits for the drive's own cache and
/// queues behind every other writer on the device, tens of milliseconds a call when tests run side by
/// side (it was most of core's test time). Core's own tests simulate crashes rather than cut the power,
/// so there it stops at fsync(2), which still reports the errors a real sync would.
pub fn sync_all(file: &File) -> io::Result<()> {
    #[cfg(all(test, target_vendor = "apple"))]
    {
        use std::os::fd::AsRawFd;
        unsafe extern "C" { fn fsync(fd: i32) -> i32; }
        // SAFETY: the descriptor is `file`'s own and open.
        if unsafe { fsync(file.as_raw_fd()) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
    #[cfg(not(all(test, target_vendor = "apple")))]
    file.sync_all()
}

/// Whether `path` is a placeholder whose contents are still only in the
/// cloud (iCloud's optimized storage, #406): reading it blocks until it is
/// downloaded, so nothing reads one on the main thread or in a background
/// scan; stat and listing a folder don't download. macOS: the stat flag
/// `SF_DATALESS`; false elsewhere. The one place that decides it (sync 1d
/// may ask the file provider instead, and Windows' RECALL_ON_DATA_ACCESS).
pub fn is_dataless(path: &Path) -> bool {
    #[cfg(test)]
    if DATALESS.with(|d| d.borrow().iter().any(|p| p == path)) { return true }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const SF_DATALESS: u32 = 0x4000_0000;
        std::fs::symlink_metadata(path).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
    }
    #[cfg(not(target_os = "macos"))]
    { let _ = path; false }
}

#[cfg(test)]
thread_local! {
    /// Files this test treats as cloud-only placeholders.
    static DATALESS: std::cell::RefCell<Vec<std::path::PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Treat `path` as a cloud-only placeholder in this test thread (or no longer).
#[cfg(test)]
pub fn set_dataless(path: &Path, on: bool) {
    DATALESS.with(|d| { let mut d = d.borrow_mut(); d.retain(|p| p != path); if on { d.push(path.to_path_buf()); } });
}

pub trait PathExt {
    fn fs_exists(&self) -> bool;
    fn fs_try_exists(&self) -> io::Result<bool>;
    fn fs_is_dir(&self) -> bool;
    fn fs_is_file(&self) -> bool;
    fn fs_metadata(&self) -> io::Result<Metadata>;
    fn fs_symlink_metadata(&self) -> io::Result<Metadata>;
    fn fs_canonicalize(&self) -> io::Result<PathBuf>;
    fn fs_read_dir(&self) -> io::Result<ReadDir>;
    /// `is_absolute()`, which is false for every path on wasm32-unknown-unknown.
    fn fs_is_absolute(&self) -> bool;
}

impl PathExt for Path {
    fn fs_exists(&self) -> bool { metadata(self).is_ok() }
    fn fs_try_exists(&self) -> io::Result<bool> {
        match metadata(self) { Ok(_) => Ok(true), Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false), Err(e) => Err(e) }
    }
    fn fs_is_dir(&self) -> bool { metadata(self).map(|m| m.is_dir()).unwrap_or(false) }
    fn fs_is_file(&self) -> bool { metadata(self).map(|m| m.is_file()).unwrap_or(false) }
    fn fs_metadata(&self) -> io::Result<Metadata> { metadata(self) }
    fn fs_symlink_metadata(&self) -> io::Result<Metadata> { symlink_metadata(self) }
    fn fs_canonicalize(&self) -> io::Result<PathBuf> { canonicalize(self) }
    fn fs_read_dir(&self) -> io::Result<ReadDir> { read_dir(self) }
    fn fs_is_absolute(&self) -> bool { if cfg!(target_family = "wasm") { self.has_root() } else { self.is_absolute() } }
}

/// `is_dir` / `is_file` on metadata and entry kinds, named like [`PathExt`]'s
/// so one rename covers both.
pub trait KindExt {
    fn fs_is_dir(&self) -> bool;
    fn fs_is_file(&self) -> bool;
}
impl KindExt for Metadata {
    fn fs_is_dir(&self) -> bool { self.is_dir() }
    fn fs_is_file(&self) -> bool { self.is_file() }
}
impl KindExt for FileType {
    fn fs_is_dir(&self) -> bool { self.is_dir() }
    fn fs_is_file(&self) -> bool { self.is_file() }
}

/// `std::env::temp_dir()`; the web build has `/tmp` in memory (std panics there).
pub fn temp_dir() -> PathBuf {
    #[cfg(not(target_family = "wasm"))] { std::env::temp_dir() }
    #[cfg(target_family = "wasm")] { PathBuf::from("/tmp") }
}

/// `std::process::id()`, which panics in the browser.
pub fn process_id() -> u32 {
    #[cfg(not(target_family = "wasm"))] { std::process::id() }
    #[cfg(target_family = "wasm")] { 1 }
}

/// When the file at `path` was made and last changed, in unix seconds, for
/// an import to keep. Made: its creation time where the system keeps one
/// (macOS, Windows; Linux on file systems with statx), else the change time,
/// and never later than that (a copied file is made after its last change).
/// None in the web build, or when neither can be read.
pub fn file_times(path: &Path) -> Option<(u64, u64)> {
    #[cfg(not(target_family = "wasm"))] {
        let m = std::fs::metadata(path).ok()?;
        let secs = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs());
        let modified = m.modified().ok().and_then(secs)?;
        let made = m.created().ok().and_then(secs).unwrap_or(modified).min(modified);
        Some((made, modified))
    }
    #[cfg(target_family = "wasm")] { let _ = path; None }
}

/// When the file or folder at `path` was made, in unix seconds, where the
/// system keeps that (macOS, Windows; Linux on file systems with statx).
pub fn made_time(path: &Path) -> Option<u64> {
    #[cfg(not(target_family = "wasm"))] { std::fs::metadata(path).ok()?.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs()) }
    #[cfg(target_family = "wasm")] { let _ = path; None }
}

/// Set the change time of the file at `path` to unix second `secs`, as a
/// copy that keeps it (the web build: as its copy elsewhere had it, so a sync
/// knows the file unchanged without reading it again).
pub fn set_modified(path: &Path, secs: u64) -> io::Result<()> {
    #[cfg(not(target_family = "wasm"))] {
        std::fs::File::options().write(true).open(path)?.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
    }
    #[cfg(target_family = "wasm")] { mem::set_time(path, web_time::UNIX_EPOCH + std::time::Duration::from_secs(secs)) }
}

/// Whether `path` is a lazy file still being fetched (web build): the UI shows
/// it as loading, not missing. Always false on the desktop.
pub fn pending(path: &Path) -> bool {
    #[cfg(target_family = "wasm")] { mem::pending(path) }
    #[cfg(not(target_family = "wasm"))] { let _ = path; false }
}

/// Whether `path` is a lazy file not fetched yet (web build), without starting
/// the fetch: a file that will be there once something shows it. Always false
/// on the desktop.
pub fn lazy(path: &Path) -> bool {
    #[cfg(target_family = "wasm")] { mem::lazy(path) }
    #[cfg(not(target_family = "wasm"))] { let _ = path; false }
}

/// Natively nothing is noted: `f` as it is (the web build's [`mem::unjournaled`]).
#[cfg(not(target_family = "wasm"))]
pub fn unjournaled<R>(f: impl FnOnce() -> R) -> R { f() }

#[cfg(target_family = "wasm")]
pub use mem::{add_lazy, finish_lazy, set_fetcher, lazy_under, lazy_url, journal, take_journal, unjournaled, set_loader, seed_backed, evict};

/// Puts a file into the in-memory library (web build), creating its folders.
#[cfg(target_family = "wasm")]
pub fn seed(path: &Path, bytes: Vec<u8>) {
    if let Some(dir) = path.parent() { let _ = create_dir_all(dir); }
    let _ = write(path, bytes);
}

// Also built for the tests on the desktop, which try it directly (`mem::tests`).
#[cfg(any(target_family = "wasm", test))]
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
mod mem {
        use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::path::{Component, Path, PathBuf};
    use std::sync::{Arc, LazyLock, Mutex};
    use web_time::SystemTime;

    /// `Backed`: a file whose bytes stay where the loader reads them (the sync worker's OPFS
    /// copy), `key` there, `len` long; read each time it's asked for, held only once written to.
    enum Node { Dir(SystemTime), File(Arc<Mutex<Vec<u8>>>, SystemTime), Backed { key: PathBuf, len: u64, at: SystemTime } }

    static NODES: LazyLock<Mutex<BTreeMap<PathBuf, Node>>> = LazyLock::new(|| Mutex::new(BTreeMap::from([(PathBuf::from("/"), Node::Dir(SystemTime::now()))])));

    fn norm(p: &Path) -> PathBuf {
        let mut out = PathBuf::from("/");
        for c in p.components() {
            match c {
                Component::Normal(s) => out.push(s),
                Component::ParentDir => { out.pop(); }
                _ => {}
            }
        }
        out
    }
    fn not_found(p: &Path) -> io::Error { io::Error::new(io::ErrorKind::NotFound, format!("{}: not found", p.display())) }
    fn with<R>(f: impl FnOnce(&mut BTreeMap<PathBuf, Node>) -> R) -> R { f(&mut NODES.lock().unwrap()) }
    static LOADER: Mutex<Option<fn(&Path) -> Option<Vec<u8>>>> = Mutex::new(None);
    /// Reads a backed file's bytes by its key, synchronously.
    pub fn set_loader(f: fn(&Path) -> Option<Vec<u8>>) { *LOADER.lock().unwrap() = Some(f); }
    fn load(key: &Path) -> io::Result<Vec<u8>> {
        let f = *LOADER.lock().unwrap();
        f.and_then(|f| f(key)).ok_or_else(|| io::Error::other(format!("{}: couldn't be read", key.display())))
    }
    /// A file left where the loader reads it (`key`, `len` bytes, changed at `ms` since 1970), unnoted.
    pub fn seed_backed(path: &Path, key: &Path, len: u64, ms: u64) {
        let p = norm(path);
        let at = web_time::UNIX_EPOCH + std::time::Duration::from_millis(ms);
        if let Some(d) = p.parent() { let _ = unjournaled(|| create_dir_all(d)); }
        with(|m| { m.insert(p.clone(), Node::Backed { key: key.to_path_buf(), len, at }); });
        arrived(&p);
    }
    /// A file held in memory, `len` long, now kept by the loader as `path`: let go of its bytes.
    /// Not if it changed meanwhile (another length) or is open. One backed already (moved here)
    /// is read from here from now on.
    pub fn evict(path: &Path, len: u64) -> bool {
        let p = norm(path);
        with(|m| {
            if let Some(Node::Backed { key, len: l, .. }) = m.get_mut(&p) { if *l != len { return false } *key = p.clone(); return true }
            let Some(Node::File(d, at)) = m.get(&p) else { return false };
            if Arc::strong_count(d) > 1 || d.lock().unwrap().len() as u64 != len { return false }
            let at = *at;
            m.insert(p.clone(), Node::Backed { key: p, len, at });
            true
        })
    }
    fn parent_is_dir(m: &BTreeMap<PathBuf, Node>, p: &Path) -> bool {
        p.parent().is_none_or(|d| matches!(m.get(d), Some(Node::Dir(_))))
    }
    fn children<'a>(m: &'a BTreeMap<PathBuf, Node>, dir: &'a Path) -> impl Iterator<Item = &'a PathBuf> + 'a {
        m.range(dir.to_path_buf()..).skip(1).take_while(move |(k, _)| k.starts_with(dir)).map(|(k, _)| k)
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct FileType { dir: bool }
    impl FileType {
        pub fn is_dir(&self) -> bool { self.dir }
        pub fn is_file(&self) -> bool { !self.dir }
        pub fn is_symlink(&self) -> bool { false }
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Permissions { readonly: bool }
    impl Permissions {
        pub fn readonly(&self) -> bool { self.readonly }
        pub fn set_readonly(&mut self, readonly: bool) { self.readonly = readonly }
    }

    #[derive(Clone, Debug)]
    pub struct Metadata { kind: FileType, len: u64, modified: SystemTime }
    impl Metadata {
        pub fn is_dir(&self) -> bool { self.kind.dir }
        pub fn is_file(&self) -> bool { !self.kind.dir }
        pub fn is_symlink(&self) -> bool { false }
        pub fn file_type(&self) -> FileType { self.kind }
        pub fn len(&self) -> u64 { self.len }
        pub fn modified(&self) -> io::Result<SystemTime> { Ok(self.modified) }
        pub fn created(&self) -> io::Result<SystemTime> { Ok(self.modified) }
        pub fn accessed(&self) -> io::Result<SystemTime> { Ok(self.modified) }
        pub fn permissions(&self) -> Permissions { Permissions { readonly: false } }
    }

    // Lazy files (pictures): known by path, fetched the first time something
    // asks about them. Until they arrive they don't exist (`pending` is true).
    enum Lazy { Remote(String), Loading(String) }
    static LAZY: LazyLock<Mutex<BTreeMap<PathBuf, Lazy>>> = LazyLock::new(Default::default);
    static FETCHER: Mutex<Option<fn(PathBuf, String)>> = Mutex::new(None);

    /// `path` will be fetched from `url` on first use, by the fetcher.
    pub fn add_lazy(path: &Path, url: String) { LAZY.lock().unwrap().insert(norm(path), Lazy::Remote(url)); }
    /// Fetches a lazy file, then calls `finish_lazy` with what came (or didn't).
    pub fn set_fetcher(f: fn(PathBuf, String)) { *FETCHER.lock().unwrap() = Some(f); }
    pub(super) fn pending(p: &Path) -> bool {
        let p = norm(p);
        let mut lazy = LAZY.lock().unwrap();
        let start = match lazy.get_mut(&p) {
            Some(l @ Lazy::Remote(_)) => { let Lazy::Remote(url) = l else { unreachable!() }; let url = url.clone(); *l = Lazy::Loading(url.clone()); Some(url) }
            Some(Lazy::Loading(_)) => None,
            None => return false,
        };
        drop(lazy);
        if let (Some(url), Some(fetch)) = (start, *FETCHER.lock().unwrap()) { fetch(p, url) }
        true
    }
    pub(super) fn set_time(p: &Path, at: SystemTime) -> io::Result<()> {
        let p = norm(p);
        with(|m| match m.get_mut(&p) { Some(Node::File(_, t) | Node::Dir(t) | Node::Backed { at: t, .. }) => { *t = at; Ok(()) } None => Err(not_found(&p)) })
    }
    pub(super) fn lazy(p: &Path) -> bool { LAZY.lock().unwrap().contains_key(&norm(p)) }
    /// Where a lazy file not here yet is fetched from.
    pub fn lazy_url(p: &Path) -> Option<String> { LAZY.lock().unwrap().get(&norm(p)).map(|(Lazy::Remote(u) | Lazy::Loading(u))| u.clone()) }
    fn arrived(p: &Path) { LAZY.lock().unwrap().remove(p); }
    /// A fetch of lazy file `path` from `url` settled, with its bytes or none when the browser couldn't get
    /// them: the picture then shows as missing instead of loading for good. A file written meanwhile, or the
    /// entry moved or fetched again from elsewhere, wins: false, and nothing changes.
    pub fn finish_lazy(path: &Path, url: &str, bytes: Option<Vec<u8>>) -> bool {
        let p = norm(path);
        if !matches!(LAZY.lock().unwrap().get(&p), Some(Lazy::Loading(u)) if u == url) { return false }
        match bytes {
            Some(b) => { if let Some(d) = p.parent() { let _ = create_dir_all(d); } let _ = write(&p, b); }
            None => { LAZY.lock().unwrap().remove(&p); }
        }
        true
    }
    /// The lazy files under `dir` (itself included), not fetched yet.
    pub fn lazy_under(dir: &Path) -> Vec<PathBuf> { let d = norm(dir); LAZY.lock().unwrap().keys().filter(|k| k.starts_with(&d)).cloned().collect() }

    // What changed, for a copy kept elsewhere (the web client: the sync worker's copy and its
    // OPFS files): every path written, made, removed or renamed while the journal is on. Only
    // paths are kept; what each is now is read when the journal is taken.
    static JOURNAL: Mutex<Option<std::collections::BTreeSet<PathBuf>>> = Mutex::new(None);
    thread_local! { static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    fn note(p: &Path) {
        if QUIET.with(|q| q.get()) { return }
        if let Some(j) = JOURNAL.lock().unwrap().as_mut() { j.insert(p.to_path_buf()); }
    }
    /// Starts (or stops and forgets) noting changes.
    pub fn journal(on: bool) { *JOURNAL.lock().unwrap() = on.then(Default::default); }
    /// The paths changed since the last take, sorted (a folder before what is in it).
    pub fn take_journal() -> Vec<PathBuf> { JOURNAL.lock().unwrap().as_mut().map(|j| std::mem::take(j).into_iter().collect()).unwrap_or_default() }
    /// `f` without noting what it changes: files that came from the copy elsewhere.
    pub fn unjournaled<R>(f: impl FnOnce() -> R) -> R {
        let was = QUIET.with(|q| q.replace(true));
        let r = f();
        QUIET.with(|q| q.set(was));
        r
    }

    pub fn metadata<P: AsRef<Path>>(p: P) -> io::Result<Metadata> {
        let p = norm(p.as_ref());
        with(|m| match m.get(&p) {
            Some(Node::Dir(t)) => Ok(Metadata { kind: FileType { dir: true }, len: 0, modified: *t }),
            Some(Node::File(d, t)) => Ok(Metadata { kind: FileType { dir: false }, len: d.lock().unwrap().len() as u64, modified: *t }),
            Some(Node::Backed { len, at, .. }) => Ok(Metadata { kind: FileType { dir: false }, len: *len, modified: *at }),
            None => Err(not_found(&p)),
        })
    }
    pub fn symlink_metadata<P: AsRef<Path>>(p: P) -> io::Result<Metadata> { metadata(p) }
    pub fn exists<P: AsRef<Path>>(p: P) -> io::Result<bool> { Ok(metadata(p).is_ok()) }
    pub fn canonicalize<P: AsRef<Path>>(p: P) -> io::Result<PathBuf> {
        let p = norm(p.as_ref());
        metadata(&p).map(|_| p)
    }

    pub fn read<P: AsRef<Path>>(p: P) -> io::Result<Vec<u8>> {
        let p = norm(p.as_ref());
        let key = with(|m| match m.get(&p) {
            Some(Node::File(d, _)) => Err(Ok(d.lock().unwrap().clone())),
            Some(Node::Backed { key, .. }) => Ok(key.clone()),
            Some(Node::Dir(_)) => Err(Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory"))),
            None => Err(Err(not_found(&p))),
        });
        match key { Ok(k) => load(&k), Err(r) => r }
    }
    pub fn read_to_string<P: AsRef<Path>>(p: P) -> io::Result<String> {
        String::from_utf8(read(p)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
    pub fn write<P: AsRef<Path>, C: AsRef<[u8]>>(p: P, contents: C) -> io::Result<()> {
        let p = norm(p.as_ref());
        with(|m| {
            if !parent_is_dir(m, &p) { return Err(not_found(p.parent().unwrap_or(&p))) }
            if matches!(m.get(&p), Some(Node::Dir(_))) { return Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory")) }
            m.insert(p.clone(), Node::File(Arc::new(Mutex::new(contents.as_ref().to_vec())), SystemTime::now()));
            arrived(&p);
            note(&p);
            Ok(())
        })
    }
    pub fn create_dir<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        with(|m| {
            if m.contains_key(&p) { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "exists")) }
            if !parent_is_dir(m, &p) { return Err(not_found(&p)) }
            note(&p);
            m.insert(p, Node::Dir(SystemTime::now()));
            Ok(())
        })
    }
    pub fn create_dir_all<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        with(|m| {
            for a in p.ancestors().collect::<Vec<_>>().into_iter().rev() {
                match m.get(a) {
                    Some(Node::Dir(_)) => {}
                    Some(Node::File(..) | Node::Backed { .. }) => return Err(io::Error::new(io::ErrorKind::NotADirectory, "not a directory")),
                    None => { note(a); m.insert(a.to_path_buf(), Node::Dir(SystemTime::now())); }
                }
            }
            Ok(())
        })
    }
    pub fn remove_file<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        // One not fetched yet is gone too (and so goes from the copy elsewhere).
        let was_lazy = LAZY.lock().unwrap().remove(&p).is_some();
        with(|m| match m.get(&p) {
            Some(Node::File(..) | Node::Backed { .. }) => { m.remove(&p); note(&p); Ok(()) }
            None if was_lazy => { note(&p); Ok(()) }
            Some(Node::Dir(_)) => Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory")),
            None => Err(not_found(&p)),
        })
    }
    pub fn remove_dir<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        with(|m| {
            if !matches!(m.get(&p), Some(Node::Dir(_))) { return Err(not_found(&p)) }
            if children(m, &p).next().is_some() { return Err(io::Error::new(io::ErrorKind::DirectoryNotEmpty, "not empty")) }
            m.remove(&p);
            note(&p);
            Ok(())
        })
    }
    pub fn remove_dir_all<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        with(|m| {
            if !m.contains_key(&p) { return Err(not_found(&p)) }
            let gone: Vec<PathBuf> = children(m, &p).cloned().collect();
            for k in gone { m.remove(&k); }
            m.remove(&p);
            note(&p);
            LAZY.lock().unwrap().retain(|k, _| !k.starts_with(&p));
            Ok(())
        })
    }
    pub fn rename<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<()> {
        let (from, to) = (norm(from.as_ref()), norm(to.as_ref()));
        if from == to { return metadata(&from).map(|_| ()) }
        with(|m| {
            if !parent_is_dir(m, &to) { return Err(not_found(&to)) }
            // A file not fetched yet: it is fetched from where it was until the copy elsewhere has it here.
            if !m.contains_key(&from) {
                let mut lazy = LAZY.lock().unwrap();
                let Some(l) = lazy.remove(&from) else { return Err(not_found(&from)) };
                let url = match l { Lazy::Remote(u) | Lazy::Loading(u) => u };
                m.remove(&to);
                lazy.insert(to.clone(), Lazy::Remote(url));
                drop(lazy);
                note(&from);
                note(&to);
                return Ok(())
            }
            let mut moved: Vec<(PathBuf, Node)> = Vec::new();
            let keys: Vec<PathBuf> = std::iter::once(from.clone()).chain(children(m, &from).cloned()).collect();
            for k in keys {
                let node = m.remove(&k).unwrap();
                let rest = k.strip_prefix(&from).unwrap();
                moved.push((if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) }, node));
            }
            if let Some(Node::Dir(_)) = m.get(&to) {
                let gone: Vec<PathBuf> = children(m, &to).cloned().collect();
                for k in gone { m.remove(&k); }
            }
            for (k, n) in moved { m.insert(k, n); }
            // Lazy files go along, still fetched from where they were (`lazy_url`: the copy
            // elsewhere is told to take them from there, and then they are fetched from here).
            let mut lazy = LAZY.lock().unwrap();
            let keys: Vec<PathBuf> = lazy.keys().filter(|k| k.starts_with(&from)).cloned().collect();
            for k in keys {
                let rest = k.strip_prefix(&from).unwrap();
                let at = if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) };
                let url = match lazy.remove(&k).unwrap() { Lazy::Remote(u) | Lazy::Loading(u) => u };
                lazy.insert(at, Lazy::Remote(url));
            }
            drop(lazy);
            note(&from);
            note(&to);
            Ok(())
        })
    }
    pub fn copy<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<u64> {
        // A file not fetched yet: the copy is one too, from the same place (nothing read here).
        let (f, t) = (norm(from.as_ref()), norm(to.as_ref()));
        if !with(|m| m.contains_key(&f)) && let Some(url) = lazy_url(&f) {
            with(|m| { if !parent_is_dir(m, &t) { return Err(not_found(&t)) } m.remove(&t); Ok(()) })?;
            LAZY.lock().unwrap().insert(t.clone(), Lazy::Remote(url));
            note(&t);
            return Ok(0)
        }
        let data = read(from)?;
        let n = data.len() as u64;
        write(to, data)?;
        Ok(n)
    }
    pub fn hard_link<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<()> { copy(from, to).map(|_| ()) }
    pub fn set_permissions<P: AsRef<Path>>(p: P, _: Permissions) -> io::Result<()> { metadata(p).map(|_| ()) }

    pub struct DirEntry { path: PathBuf, kind: FileType }
    impl DirEntry {
        pub fn path(&self) -> PathBuf { self.path.clone() }
        pub fn file_name(&self) -> OsString { self.path.file_name().unwrap_or_default().to_owned() }
        pub fn file_type(&self) -> io::Result<FileType> { Ok(self.kind) }
        pub fn metadata(&self) -> io::Result<Metadata> { metadata(&self.path) }
    }
    pub struct ReadDir(std::vec::IntoIter<DirEntry>);
    impl Iterator for ReadDir {
        type Item = io::Result<DirEntry>;
        fn next(&mut self) -> Option<Self::Item> { self.0.next().map(Ok) }
    }
    pub fn read_dir<P: AsRef<Path>>(p: P) -> io::Result<ReadDir> {
        let p = norm(p.as_ref());
        with(|m| {
            if !matches!(m.get(&p), Some(Node::Dir(_))) { return Err(not_found(&p)) }
            let depth = p.components().count() + 1;
            let list = children(m, &p).filter(|k| k.components().count() == depth)
                .map(|k| DirEntry { path: k.clone(), kind: FileType { dir: matches!(m.get(k), Some(Node::Dir(_))) } })
                .collect::<Vec<_>>();
            Ok(ReadDir(list.into_iter()))
        })
    }

    #[derive(Clone, Debug, Default)]
    pub struct OpenOptions { read: bool, write: bool, append: bool, truncate: bool, create: bool, create_new: bool }
    impl OpenOptions {
        pub fn new() -> Self { Self::default() }
        pub fn read(&mut self, v: bool) -> &mut Self { self.read = v; self }
        pub fn write(&mut self, v: bool) -> &mut Self { self.write = v; self }
        pub fn append(&mut self, v: bool) -> &mut Self { self.append = v; self }
        pub fn truncate(&mut self, v: bool) -> &mut Self { self.truncate = v; self }
        pub fn create(&mut self, v: bool) -> &mut Self { self.create = v; self }
        pub fn create_new(&mut self, v: bool) -> &mut Self { self.create_new = v; self }
        pub fn open<P: AsRef<Path>>(&self, p: P) -> io::Result<File> {
            let p = norm(p.as_ref());
            // A backed file opened: held from now on (it may be written to).
            if let Some((key, at)) = with(|m| match m.get(&p) { Some(Node::Backed { key, at, .. }) => Some((key.clone(), *at)), _ => None }) {
                let bytes = if self.truncate { Vec::new() } else { load(&key)? };
                with(|m| { if matches!(m.get(&p), Some(Node::Backed { .. })) { m.insert(p.clone(), Node::File(Arc::new(Mutex::new(bytes)), at)); } });
            }
            let data = with(|m| -> io::Result<Arc<Mutex<Vec<u8>>>> {
                match m.get(&p) {
                    Some(Node::File(d, _)) => {
                        if self.create_new { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "exists")) }
                        if self.truncate { d.lock().unwrap().clear() }
                        Ok(d.clone())
                    }
                    Some(Node::Dir(_)) => Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory")),
                    Some(Node::Backed { .. }) => Err(io::Error::other("changed while opening")),
                    None if (self.create || self.create_new) && parent_is_dir(m, &p) => {
                        let d = Arc::new(Mutex::new(Vec::new()));
                        m.insert(p.clone(), Node::File(d.clone(), SystemTime::now()));
                        Ok(d)
                    }
                    None => Err(not_found(&p)),
                }
            })?;
            let pos = if self.append { data.lock().unwrap().len() as u64 } else { 0 };
            let writes = self.write || self.append || self.truncate || self.create || self.create_new;
            if writes { note(&p) }
            Ok(File { data, pos, append: self.append, path: writes.then_some(p) })
        }
    }

    /// `path`: set when opened to write, noted again when dropped (what was written by then).
    pub struct File { data: Arc<Mutex<Vec<u8>>>, pos: u64, append: bool, path: Option<PathBuf> }
    impl Drop for File { fn drop(&mut self) { if let Some(p) = &self.path { note(p) } } }
    impl File {
        pub fn open<P: AsRef<Path>>(p: P) -> io::Result<File> { OpenOptions::new().read(true).open(p) }
        pub fn create<P: AsRef<Path>>(p: P) -> io::Result<File> { OpenOptions::new().write(true).create(true).truncate(true).open(p) }
        pub fn options() -> OpenOptions { OpenOptions::new() }
        pub fn lock(&self) -> io::Result<()> { Ok(()) }
        pub fn lock_shared(&self) -> io::Result<()> { Ok(()) }
        pub fn try_lock(&self) -> Result<(), std::fs::TryLockError> { Ok(()) }
        pub fn unlock(&self) -> io::Result<()> { Ok(()) }
        pub fn sync_all(&self) -> io::Result<()> { Ok(()) }
        pub fn sync_data(&self) -> io::Result<()> { Ok(()) }
        pub fn set_len(&self, n: u64) -> io::Result<()> { self.data.lock().unwrap().resize(n as usize, 0); Ok(()) }
        pub fn metadata(&self) -> io::Result<Metadata> {
            Ok(Metadata { kind: FileType { dir: false }, len: self.data.lock().unwrap().len() as u64, modified: SystemTime::now() })
        }
    }
    impl Read for File {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let d = self.data.lock().unwrap();
            let start = (self.pos as usize).min(d.len());
            let n = buf.len().min(d.len() - start);
            buf[..n].copy_from_slice(&d[start..start + n]);
            self.pos += n as u64;
            Ok(n)
        }
    }
    impl Write for File {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut d = self.data.lock().unwrap();
            if self.append { self.pos = d.len() as u64 }
            let start = self.pos as usize;
            if d.len() < start + buf.len() { d.resize(start + buf.len(), 0) }
            d[start..start + buf.len()].copy_from_slice(buf);
            self.pos += buf.len() as u64;
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    impl Seek for File {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            let len = self.data.lock().unwrap().len() as i64;
            let at = match to { SeekFrom::Start(n) => n as i64, SeekFrom::End(n) => len + n, SeekFrom::Current(n) => self.pos as i64 + n };
            if at < 0 { return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before start")) }
            self.pos = at as u64;
            Ok(self.pos)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // The web's paths use `/`; joined on Windows here they come with `\`.
        fn loader(key: &Path) -> Option<Vec<u8>> { key.starts_with("/opfs-test").then(|| key.to_string_lossy().replace('\\', "/").into_bytes()) }

        /// A lazy fetch that failed settles (the picture is missing, not loading), a late answer doesn't
        /// overwrite a file written meanwhile, and one for an entry fetched from elsewhere since is ignored.
        #[test]
        fn lazy_fetches_settle() {
            let r = Path::new("/lazy-settle-test");
            create_dir_all(r).unwrap();
            let (gone, ok, mine) = (r.join("gone.png"), r.join("ok.png"), r.join("mine.png"));
            for (p, u) in [(&gone, "u/gone"), (&ok, "u/ok"), (&mine, "u/mine")] { add_lazy(p, u.into()) }
            assert!(pending(&gone) && pending(&ok) && pending(&mine));
            assert!(!finish_lazy(&ok, "u/elsewhere", Some(b"x".to_vec())) && pending(&ok));
            assert!(finish_lazy(&gone, "u/gone", None) && !pending(&gone) && metadata(&gone).is_err());
            assert!(finish_lazy(&ok, "u/ok", Some(b"ok".to_vec())) && read(&ok).unwrap() == b"ok");
            write(&mine, b"mine").unwrap();
            assert!(!finish_lazy(&mine, "u/mine", Some(b"late".to_vec())) && read(&mine).unwrap() == b"mine");
        }

        /// The web client's two kinds of files not held: backed (the worker's, read through the
        /// loader) and lazy (the page's, fetched when shown), through the moves the page makes.
        #[test]
        fn backed_and_lazy_files_move_without_being_read() {
            set_loader(loader);
            let r = Path::new("/opfs-test");
            create_dir_all(r.join("a/.assets")).unwrap();
            // Backed: its size and time without reading, its bytes from the loader each time.
            seed_backed(&r.join("a/.assets/p.png"), &r.join("a/.assets/p.png"), 20, 1_700_000_000_000);
            let m = metadata(r.join("a/.assets/p.png")).unwrap();
            assert_eq!((m.len(), m.modified().unwrap()), (20, web_time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)));
            assert_eq!(read(r.join("a/.assets/p.png")).unwrap(), b"/opfs-test/a/.assets/p.png");
            // Moved: still read from where it was kept, until kept here (`evict` with its length).
            rename(r.join("a/.assets/p.png"), r.join("a/.assets/q.png")).unwrap();
            assert_eq!(read(r.join("a/.assets/q.png")).unwrap(), b"/opfs-test/a/.assets/p.png");
            assert!(!evict(&r.join("a/.assets/q.png"), 3));
            assert!(evict(&r.join("a/.assets/q.png"), 20));
            assert_eq!(read(r.join("a/.assets/q.png")).unwrap(), b"/opfs-test/a/.assets/q.png");
            // Written: held, then let go of once kept; open for writing: held again.
            write(r.join("a/n.bin"), b"12345").unwrap();
            assert!(evict(&r.join("a/n.bin"), 5));
            assert_eq!(read(r.join("a/n.bin")).unwrap(), b"/opfs-test/a/n.bin");
            { let mut f = OpenOptions::new().append(true).open(r.join("a/n.bin")).unwrap(); f.write_all(b"!").unwrap(); }
            assert_eq!(read(r.join("a/n.bin")).unwrap(), b"/opfs-test/a/n.bin!");
            assert!(!evict(&r.join("a/n.bin"), 5));
            // Lazy: copied and moved without the bytes, each still fetched from where it is now.
            journal(true);
            add_lazy(&r.join("a/.assets/l.png"), "/opfs-test/a/.assets/l.png".into());
            assert!(!exists(r.join("a/.assets/l.png")).unwrap() && lazy(&r.join("a/.assets/l.png")));
            create_dir_all(r.join("b/.assets")).unwrap();
            copy(r.join("a/.assets/l.png"), r.join("b/.assets/l.png")).unwrap();
            assert_eq!(lazy_url(&r.join("b/.assets/l.png")).as_deref(), Some("/opfs-test/a/.assets/l.png"));
            rename(r.join("a"), r.join("c")).unwrap();
            assert_eq!(lazy_url(&r.join("c/.assets/l.png")).as_deref(), Some("/opfs-test/a/.assets/l.png"));
            assert_eq!(lazy_under(&r.join("c")), vec![r.join("c/.assets/l.png")]);
            rename(r.join("c/.assets/l.png"), r.join("c/.assets/m.png")).unwrap();
            assert_eq!(lazy_url(&r.join("c/.assets/m.png")).as_deref(), Some("/opfs-test/a/.assets/l.png"));
            // Removed before it was fetched: gone, and noted (the copy elsewhere removes it too).
            take_journal();
            remove_file(r.join("b/.assets/l.png")).unwrap();
            assert!(!lazy(&r.join("b/.assets/l.png")));
            assert_eq!(take_journal(), vec![r.join("b/.assets/l.png")]);
            // Fetched while loading: still where it is fetched from.
            assert!(pending(&r.join("c/.assets/m.png")));
            assert_eq!(lazy_url(&r.join("c/.assets/m.png")).as_deref(), Some("/opfs-test/a/.assets/l.png"));
            journal(false);
            remove_dir_all(r).unwrap();
        }
    }
}
