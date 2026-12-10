//! What changes on disk, from the system (#497): FSEvents on macOS, ReadDirectoryChangesW on
//! Windows. A loop that used to look at the disk every couple of seconds waits here instead and
//! looks only when something changed, or after a long fallback. Linux, the web build, and on
//! Windows a removable or network drive (an open handle there would stop "Safely remove", and
//! shares report changes unreliably) keep looking every couple of seconds: `Watch::covers` says
//! which. The look itself stays what it was (`FolderShape::poll` and the rest): an event only says
//! when to look, never what changed, so a missed or merged event costs latency, not correctness.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::task::{Poll, Waker};
use std::time::Duration;
use std::{cell::RefCell, rc::{Rc, Weak}};

/// Set by the system's callback (any thread), taken by the waiting loop.
#[derive(Default)]
struct Signal { hit: AtomicBool, waker: Mutex<Option<Waker>>, paths: Mutex<Paths> }

/// The paths the system reported since they were last taken (`Watch::take_paths`); `lost` once
/// more came than are kept.
#[derive(Default)]
struct Paths { list: Vec<PathBuf>, lost: bool }
const PATHS_KEPT: usize = 4096;

impl Signal {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn reported(&self, path: &Path) {
        let Ok(mut p) = self.paths.lock() else { return };
        if p.list.len() >= PATHS_KEPT { p.lost = true } else if !p.list.iter().any(|x| x == path) { p.list.push(path.to_path_buf()); }
    }
    fn fire(&self) {
        self.hit.store(true, Ordering::Release);
        if let Some(w) = self.waker.lock().ok().and_then(|mut w| w.take()) { w.wake(); }
    }
    fn poll(&self, cx: &mut std::task::Context<'_>) -> Poll<()> {
        if self.hit.swap(false, Ordering::AcqRel) { return Poll::Ready(()) }
        if let Ok(mut w) = self.waker.lock() { *w = Some(cx.waker().clone()); }
        // one that fired while the waker was being stored
        if self.hit.swap(false, Ordering::AcqRel) { Poll::Ready(()) } else { Poll::Pending }
    }
}

/// The folders a loop follows: each with everything under it (`deep`), or only its own entries.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Target { pub path: PathBuf, pub deep: bool }

pub struct Watch {
    signal: Arc<Signal>,
    held: Rc<RefCell<Held>>,
    covered: bool,
}

/// What a watch follows and the system's streams for it (none once `let_go` dropped them).
#[derive(Default)]
struct Held { targets: Vec<Target>, os: Option<os::Streams> }

thread_local! {
    static WATCHES: RefCell<Vec<std::sync::Weak<Signal>>> = const { RefCell::new(Vec::new()) };
    static HELD: RefCell<Vec<Weak<RefCell<Held>>>> = const { RefCell::new(Vec::new()) };
}

/// What the windows follow changed (a top-level folder added, removed, renamed or back; a document
/// opened from outside them): every window's loop looks again and follows the new set.
pub fn look_again() {
    WATCHES.with(|w| w.borrow_mut().retain(|s| s.upgrade().map(|s| s.fire()).is_some()));
}

/// Before the folder at `path` is renamed or moved away: on Windows an open handle on it or on a
/// folder inside it stops that (os error 5, a top-level folder's 重命名 and a twin put away failed
/// from 0.2.2 to 0.2.3), so every watch on the main thread drops its streams that hold one. They
/// come back at the next look (`look_again`, which the caller sends once it's done, moved or not).
pub fn let_go(path: &Path) { if cfg!(windows) { drop_under(path) } }

/// Every watch's streams on the main thread that follow `path` or a folder inside it, dropped.
fn drop_under(path: &Path) {
    HELD.with(|h| h.borrow_mut().retain(|held| {
        let Some(held) = held.upgrade() else { return false };
        let Ok(mut held) = held.try_borrow_mut() else { return true };
        if held.targets.iter().any(|t| t.path.starts_with(path)) { held.os = None; }
        true
    }));
}

impl Default for Watch {
    fn default() -> Self {
        let signal = Arc::new(Signal::default());
        WATCHES.with(|w| w.borrow_mut().push(Arc::downgrade(&signal)));
        let held = Rc::new(RefCell::new(Held::default()));
        HELD.with(|h| h.borrow_mut().push(Rc::downgrade(&held)));
        Watch { signal, held, covered: false }
    }
}

impl Watch {
    /// Follows `targets` from now on (the same set again changes nothing).
    pub fn follow(&mut self, targets: Vec<Target>) {
        let mut held = self.held.borrow_mut();
        if targets == held.targets && (held.os.is_some() || targets.is_empty()) { return }
        held.os = None;
        held.targets = targets;
        let (os, covered) = os::Streams::start(&held.targets, self.signal.clone());
        held.os = os;
        self.covered = covered && !held.targets.is_empty();
    }

    /// Whether the system reports every change under the targets, so a look after a long
    /// fallback is enough; otherwise the caller keeps looking every couple of seconds.
    pub fn covers(&self) -> bool { self.covered }

    /// The paths the system reported under the targets since the last call, each once: files
    /// and folders changed, made, removed or renamed, by anyone (this app too). None when the
    /// system doesn't say which (`covers` false: Linux, a network drive; Windows reports only
    /// that something changed) or more came than are kept.
    pub fn take_paths(&self) -> Option<Vec<PathBuf>> {
        let p = self.signal.paths.lock().ok().map(|mut p| std::mem::take(&mut *p))?;
        (self.covered && cfg!(target_os = "macos") && !p.lost).then_some(p.list)
    }

    /// Until something changed (or `poke`), or `fallback` passed, if given.
    pub async fn wait(&self, fallback: Option<Duration>, bg: &gpui::BackgroundExecutor) {
        let signal = self.signal.clone();
        let mut timer = fallback.map(|d| Box::pin(bg.timer(d)));
        std::future::poll_fn(move |cx| {
            if signal.poll(cx).is_ready() { return Poll::Ready(()) }
            match timer.as_mut() { Some(t) => t.as_mut().poll(cx).map(|_| ()), None => Poll::Pending }
        }).await
    }
}

/// Whether `event` (a path the system reported) concerns `t`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn concerns(t: &Target, event: &Path) -> bool {
    if t.deep { event.starts_with(&t.path) || t.path.starts_with(event) } else { event == t.path || event.parent() == Some(&t.path) || t.path.starts_with(event) }
}

#[cfg(target_os = "macos")]
mod os {
    //! One FSEvents stream for every target, its callbacks on a background dispatch queue.
    //! FSEvents always watches whole trees: a shallow target keeps only events for itself and
    //! its own entries (`concerns`). `WatchRoot` also reports a target renamed, moved or deleted.
    use super::{Signal, Target, concerns};
    use core_foundation::{array::CFArray, base::TCFType, string::CFString};
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::Arc;

    type StreamRef = *mut c_void;
    #[repr(C)]
    struct Context { version: isize, info: *mut c_void, retain: *const c_void, release: Option<extern "C" fn(*const c_void)>, copy_description: *const c_void }
    type Callback = extern "C" fn(StreamRef, *mut c_void, usize, *mut c_void, *const u32, *const u64);
    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn FSEventStreamCreate(alloc: *const c_void, cb: Callback, ctx: *mut Context, paths: *const c_void, since: u64, latency: f64, flags: u32) -> StreamRef;
        fn FSEventStreamSetDispatchQueue(s: StreamRef, q: *mut c_void);
        fn FSEventStreamStart(s: StreamRef) -> u8;
        fn FSEventStreamStop(s: StreamRef);
        fn FSEventStreamInvalidate(s: StreamRef);
        fn FSEventStreamRelease(s: StreamRef);
    }
    unsafe extern "C" { fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void; }
    const SINCE_NOW: u64 = u64::MAX;
    const NO_DEFER: u32 = 0x2;
    const WATCH_ROOT: u32 = 0x4;
    const QOS_CLASS_UTILITY: isize = 0x11;

    struct Shared { signal: Arc<Signal>, targets: Vec<Target> }

    pub struct Streams { stream: StreamRef }

    /// FSEvents lets go of `Shared` itself once the stream is gone and no callback can run any
    /// more: one queued on the dispatch queue may still come after `Drop` stopped the stream.
    extern "C" fn release(info: *const c_void) { drop(unsafe { Box::from_raw(info as *mut Shared) }); }

    extern "C" fn callback(_: StreamRef, info: *mut c_void, n: usize, paths: *mut c_void, _: *const u32, _: *const u64) {
        let shared = unsafe { &*(info as *const Shared) };
        let paths = paths as *const *const c_char;
        let mut hit = false;
        for i in 0..n {
            let p = unsafe { CStr::from_ptr(*paths.add(i)) }.to_string_lossy();
            let p = std::path::Path::new(p.trim_end_matches('/'));
            if shared.targets.iter().any(|t| concerns(t, p)) { shared.signal.reported(p); hit = true; }
        }
        if hit { shared.signal.fire(); }
    }

    impl Streams {
        pub fn start(targets: &[Target], signal: Arc<Signal>) -> (Option<Self>, bool) {
            if targets.is_empty() { return (None, false) }
            // FSEvents reports paths as the system resolves them (/private/var for /var, say).
            let targets: Vec<Target> = targets.iter().map(|t| Target { path: t.path.canonicalize().unwrap_or_else(|_| t.path.clone()), deep: t.deep }).collect();
            let paths = CFArray::from_CFTypes(&targets.iter().map(|t| CFString::new(&t.path.to_string_lossy())).collect::<Vec<_>>());
            let shared = Box::into_raw(Box::new(Shared { signal, targets }));
            let mut ctx = Context { version: 0, info: shared as *mut c_void, retain: std::ptr::null(), release: Some(release), copy_description: std::ptr::null() };
            unsafe {
                // 0.1 s: a burst of writes (a sync, an agent saving often) is one look.
                let stream = FSEventStreamCreate(std::ptr::null(), callback, &mut ctx, paths.as_concrete_TypeRef() as *const c_void, SINCE_NOW, 0.1, NO_DEFER | WATCH_ROOT);
                if stream.is_null() { drop(Box::from_raw(shared)); return (None, false) }
                FSEventStreamSetDispatchQueue(stream, dispatch_get_global_queue(QOS_CLASS_UTILITY, 0));
                if FSEventStreamStart(stream) == 0 {
                    FSEventStreamInvalidate(stream);
                    FSEventStreamRelease(stream);
                    return (None, false);
                }
                (Some(Streams { stream }), true)
            }
        }
    }

    impl Drop for Streams {
        fn drop(&mut self) {
            unsafe {
                // `Shared` goes with the stream (`release`), not here.
                FSEventStreamStop(self.stream);
                FSEventStreamInvalidate(self.stream);
                FSEventStreamRelease(self.stream);
            }
        }
    }
}

#[cfg(windows)]
mod os {
    //! A thread per target, blocked in a synchronous ReadDirectoryChangesW (no wakeups while
    //! nothing changes). Dropping cancels the read and joins the thread.
    use super::{Signal, Target};
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::IO::CancelSynchronousIo;
    use windows::core::PCWSTR;

    struct One { stop: Arc<AtomicBool>, thread: Option<std::thread::JoinHandle<()>> }
    pub struct Streams(Vec<One>);

    /// A removable or network drive is looked at instead (see the module's note).
    fn watchable(path: &std::path::Path) -> bool {
        let Some(std::path::Component::Prefix(p)) = path.components().next() else { return false };
        let root: Vec<u16> = std::ffi::OsStr::new(&format!("{}\\", p.as_os_str().to_string_lossy())).encode_wide().chain([0]).collect();
        let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        kind == 3 // DRIVE_FIXED (Win32_System_WindowsProgramming, a feature for one constant)
    }

    fn open(path: &std::path::Path) -> Option<HANDLE> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            CreateFileW(PCWSTR(wide.as_ptr()), FILE_LIST_DIRECTORY.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None,
                OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None).ok()
        }
    }

    impl Streams {
        pub fn start(targets: &[Target], signal: Arc<Signal>) -> (Option<Self>, bool) {
            let mut all = true;
            let mut ones = vec![];
            for t in targets {
                if !watchable(&t.path) { all = false; continue }
                let Some(h) = open(&t.path) else { all = false; continue };
                let (stop, deep, signal) = (Arc::new(AtomicBool::new(false)), t.deep, signal.clone());
                let h_raw = h.0 as isize;
                let s = stop.clone();
                let thread = std::thread::Builder::new().name("disk-watch".into()).spawn(move || {
                    let h = HANDLE(h_raw as _);
                    let mut buf = vec![0u32; 16 * 1024];
                    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
                    while !s.load(Ordering::Acquire) {
                        let mut n = 0u32;
                        let ok = unsafe { ReadDirectoryChangesW(h, buf.as_mut_ptr() as _, (buf.len() * 4) as u32, deep, filter, Some(&mut n), None, None) };
                        if s.load(Ordering::Acquire) { break }
                        // a change, an overflowed buffer (n == 0), or the folder gone: look either way
                        signal.fire();
                        if ok.is_err() { break }
                    }
                    unsafe { let _ = CloseHandle(h); }
                });
                match thread {
                    Ok(t) => ones.push(One { stop, thread: Some(t) }),
                    Err(_) => { unsafe { let _ = CloseHandle(h); } all = false; }
                }
            }
            (Some(Streams(ones)), all)
        }
    }

    impl Drop for Streams {
        fn drop(&mut self) {
            for one in &mut self.0 {
                one.stop.store(true, Ordering::Release);
                if let Some(t) = one.thread.take() {
                    // A cancel that lands before the read starts misses it: try again for a moment.
                    for _ in 0..50 {
                        unsafe { let _ = CancelSynchronousIo(HANDLE(t.as_raw_handle() as _)); }
                        if t.is_finished() { break }
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    if t.is_finished() { let _ = t.join(); }
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod os {
    use super::{Signal, Target};
    use std::sync::Arc;
    pub struct Streams;
    impl Streams { pub fn start(_: &[Target], _: Arc<Signal>) -> (Option<Self>, bool) { (None, false) } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shallow_target_ignores_what_changes_deeper_down() {
        let deep = Target { path: "/a/b".into(), deep: true };
        let shallow = Target { path: "/a/b".into(), deep: false };
        assert!(concerns(&deep, Path::new("/a/b/c/d")) && concerns(&deep, Path::new("/a/b")));
        assert!(concerns(&shallow, Path::new("/a/b")) && concerns(&shallow, Path::new("/a/b/c")));
        assert!(!concerns(&shallow, Path::new("/a/b/c/d")));
        // the folder itself renamed or removed (an event on a parent)
        assert!(concerns(&deep, Path::new("/a")) && concerns(&shallow, Path::new("/a")));
        assert!(!concerns(&deep, Path::new("/a/x")) && !concerns(&shallow, Path::new("/a/bc")));
    }

    /// The system reports a file written under a followed folder, and nothing for another.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_write_under_a_followed_folder_wakes_the_waiter() {
        let root = std::env::temp_dir().join(format!("quiet-watch-{}", uuid::Uuid::new_v4()));
        let (inside, outside) = (root.join("in/sub"), root.join("out"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let mut w = Watch::default();
        w.follow(vec![Target { path: root.join("in"), deep: true }]);
        assert!(w.covers());
        let fired = |w: &Watch| { let s = w.signal.clone(); (0..40).any(|_| { std::thread::sleep(Duration::from_millis(50)); s.hit.swap(false, Ordering::AcqRel) }) };
        std::thread::sleep(Duration::from_millis(300));
        w.signal.hit.store(false, Ordering::Release);
        std::fs::write(outside.join("a.md"), "x").unwrap();
        assert!(!fired(&w), "a write elsewhere");
        std::fs::write(inside.join("a.md"), "x").unwrap();
        assert!(fired(&w), "a write under the folder");
        drop(w);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A followed folder, and one holding a followed folder, can be renamed once let go (on
    /// Windows the watch's open handles refused it), and the next follow takes them up again.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_followed_folder_let_go_can_be_renamed() {
        let root = std::env::temp_dir().join(format!("quiet-watch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("top/.quiet")).unwrap();
        let mut w = Watch::default();
        let targets = |top: &str| vec![Target { path: root.join(top), deep: true }, Target { path: root.join(top).join(".quiet"), deep: false }];
        w.follow(targets("top"));
        drop_under(&root.join("top"));
        assert!(w.held.borrow().os.is_none());
        std::fs::rename(root.join("top"), root.join("renamed")).unwrap();
        w.follow(targets("renamed"));
        assert!(w.held.borrow().os.is_some() && w.covers());
        let_go(&root.join("renamed"));
        w.follow(targets("renamed"));
        assert!(w.held.borrow().os.is_some(), "followed again after letting go");
        drop(w);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A move that fails once let go (the name taken) still wakes the loop (`look_again`, sent
    /// either way), which follows the same folder again and hears what is written there next.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_failed_move_after_let_go_is_followed_again() {
        let root = std::env::temp_dir().join(format!("quiet-watch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("top")).unwrap();
        std::fs::create_dir_all(root.join("taken")).unwrap();
        std::fs::write(root.join("taken/x.md"), "x").unwrap();
        let mut w = Watch::default();
        let targets = vec![Target { path: root.join("top"), deep: true }];
        w.follow(targets.clone());
        drop_under(&root.join("top"));
        assert!(std::fs::rename(root.join("top"), root.join("taken")).is_err());
        w.signal.hit.store(false, Ordering::Release);
        look_again();
        assert!(w.signal.hit.swap(false, Ordering::AcqRel), "the loop wakes");
        w.follow(targets);
        assert!(w.held.borrow().os.is_some() && w.covers());
        std::thread::sleep(Duration::from_millis(300));
        w.signal.hit.store(false, Ordering::Release);
        std::fs::write(root.join("top/a.md"), "x").unwrap();
        let s = w.signal.clone();
        assert!((0..40).any(|_| { std::thread::sleep(Duration::from_millis(50)); s.hit.swap(false, Ordering::AcqRel) }), "a write after it is heard");
        drop(w);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
