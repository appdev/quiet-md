//! Git sync without git (docs/design/sync.md §2.1, way a): the library folder
//! is not a work tree; a GitHub repository is the remote, reached through its
//! REST API, and every sync is pull → merge here → push one commit whose
//! parent is the remote's head. History stays linear and nothing is rewritten.
//!
//! - [`Http`]: one request, one response. [`CurlHttp`] runs the system curl
//!   on desktop; iOS will bring its own (NSURLSession).
//! - [`SyncRemote`]: what sync needs of a remote. [`GitHub`] is the real one,
//!   [`FakeRemote`] an in-memory one for tests and UI work.
//! - [`engine`]: one [`sync`](engine::sync) of a folder against a remote.
//! - [`cloud`]: Quiet's own hosted sync (docs/design/cloud-sync.md): the
//!   object format, the API's types, [`cloud::QuietCloud`] and an in-memory
//!   server, [`cloud::FakeCloud`].

pub mod cloud;
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
mod curl;
pub mod engine;
pub mod qingyu;
mod fake;
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub mod proxy;
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
mod ureq_http;
mod github;
mod tar;

#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub use curl::CurlHttp;
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub use ureq_http::UreqHttp;
pub use fake::FakeRemote;
pub use github::GitHub;

/// A commit's or blob's id: 40 hex digits.
pub type Sha = String;

/// Why a remote call failed, sorted by what the person can do about it, so
/// the interface can say it in plain words instead of showing HTTP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No network, the host could not be found or reached, or it timed out.
    Offline(String),
    /// The sign-in is missing, expired or revoked, or lacks the permission.
    Auth(String),
    /// The repository or what was asked of it is not there (or is hidden from this sign-in).
    NotFound(String),
    /// The branch moved since the commit's parent: pull, merge, push again.
    Rejected,
    /// Too many requests; `reset` is when it lifts (Unix seconds), when known.
    RateLimited { reset: Option<u64> },
    /// The account's space or a size limit is used up (cloud sync): the
    /// message says which, for the interface to put in plain words.
    Quota(String),
    /// The service no longer speaks this app's protocol: update Quiet.
    Upgrade,
    /// The folder on this device could not be read or written.
    Local(String),
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Offline(m) => write!(f, "offline: {m}"),
            Error::Auth(m) => write!(f, "not signed in or not allowed: {m}"),
            Error::NotFound(m) => write!(f, "not found: {m}"),
            Error::Rejected => write!(f, "the branch moved: pull first"),
            Error::RateLimited { reset: Some(t) } => write!(f, "rate limited until {t}"),
            Error::RateLimited { reset: None } => write!(f, "rate limited"),
            Error::Quota(m) => write!(f, "out of space: {m}"),
            Error::Upgrade => write!(f, "update Quiet to keep syncing"),
            Error::Local(m) => write!(f, "this device: {m}"),
            Error::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// A header's value, by its name in any case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// HTTP for the remote. `send` fails only when no response came
/// ([`Error::Offline`] / [`Error::Other`]); any status is a response.
pub trait Http {
    fn send(&self, req: Request) -> Result<Response>;
    /// [`send`](Self::send), told how many bytes of the body have gone out as they go (where the client can tell; else all at the end).
    fn send_counted(&self, req: Request, sent: &dyn Fn(u64)) -> Result<Response> {
        let n = req.body.as_ref().map_or(0, |b| b.len() as u64);
        let r = self.send(req)?;
        sent(n);
        Ok(r)
    }
    /// [`send_counted`](Self::send_counted), given up as soon as `stop` is set (the person paused):
    /// where the client can, in the middle of the body going out or coming in.
    fn send_until(&self, req: Request, sent: &dyn Fn(u64), stop: &std::sync::Arc<std::sync::atomic::AtomicBool>) -> Result<Response> {
        if stop.load(std::sync::atomic::Ordering::SeqCst) { return Err(Error::Offline(PAUSED.into())) }
        self.send_counted(req, sent)
    }
}

/// The error of a request given up because the person paused ([`Http::send_until`]).
pub const PAUSED: &str = "paused";

/// A file a commit changed (compare `from...to`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub status: Status,
    /// The blob at `to`; None when removed.
    pub sha: Option<Sha>,
    /// Renamed: the path it had at `from`.
    pub previous: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status { Added, Modified, Removed, Renamed }

/// A file in a commit's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub sha: Sha,
    pub size: u64,
}

/// What sync needs of a remote: one branch of one repository, read and
/// moved forward a commit at a time. Paths are relative, with `/`.
/// How far a push has got: files whose contents are all up (or were there already), and bytes, each of all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent { pub files: (u64, u64), pub bytes: (u64, u64) }

pub trait SyncRemote {
    /// The branch's head; None when the branch (or the whole repository) is empty.
    fn head(&self, branch: &str) -> Result<Option<Sha>>;
    /// The files that differ between two commits.
    fn changed(&self, from: &str, to: &str) -> Result<Vec<Change>>;
    /// Every file in a commit (regular files only: no links, no submodules).
    fn tree(&self, commit: &str) -> Result<Vec<Entry>>;
    fn blob(&self, sha: &str) -> Result<Vec<u8>>;
    /// Every file in a commit with its contents, in one go (a small library's export; a
    /// first download goes by [`tree`](Self::tree) and [`blobs`](Self::blobs) instead).
    fn snapshot(&self, commit: &str) -> Result<Vec<(String, Vec<u8>)>>;
    /// Several small blobs at once (a first download's batch); one by one unless the remote can do better.
    fn blobs(&self, shas: &[Sha]) -> Result<std::collections::HashMap<Sha, Vec<u8>>> {
        shas.iter().map(|s| Ok((s.clone(), self.blob(s)?))).collect()
    }
    /// The batch a first download will ask [`blobs`](Self::blobs) for next, told as soon as the
    /// one before it has come: a remote that can fetches it while that one is being written.
    fn prefetch(&self, _shas: &[Sha]) {}
    /// A blob handed to `part` in pieces (a large file chunk by chunk, never whole in
    /// memory), checked against its id before the last piece returns.
    fn blob_parts(&self, sha: &str, part: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> { part(&self.blob(sha)?) }
    /// A commit on top of `parent` (None: the branch's first) with `changes`
    /// (contents, or None to remove) over the parent's files, and the branch
    /// moved to it without force. [`Error::Rejected`] when the branch is no
    /// longer at `parent`.
    fn commit(&self, branch: &str, parent: Option<&str>, changes: &[(String, Option<Vec<u8>>)], message: &str) -> Result<Sha>;
    /// [`commit`](Self::commit) in small requests, told after each how far the upload has got (a first upload's progress).
    fn commit_sent(&self, branch: &str, parent: Option<&str>, changes: &[(String, Option<Vec<u8>>)], message: &str, _sent: &dyn Fn(Sent)) -> Result<Sha> { self.commit(branch, parent, changes, message) }
    /// The messages of the commits after `from` up to `to`, newest first
    /// (for their trailers, [`engine::KEPT_MINE`]); empty where not known.
    fn messages(&self, _from: &str, _to: &str) -> Result<Vec<String>> { Ok(vec![]) }
    /// The id of the commit the last [`commit`](Self::commit) made (or tried to: its answer may
    /// have been lost after the remote took it), where the remote knows it before the answer.
    fn tried(&self) -> Option<Sha> { None }
    /// Whether `commit` is `head` or one of its ancestors, looking back no further than `since`
    /// (an ancestor of both); false where the remote can't tell.
    fn descends(&self, head: &str, commit: &str, _since: Option<&str>) -> Result<bool> { Ok(head == commit) }
}

/// Git's id for a file's contents (`git hash-object`), so a file on disk can
/// be compared with the remote's without fetching it.
pub use crate::sync_base::blob_sha;

/// A path from the remote that is safe to write under the folder: relative,
/// no `.` / `..` / empty parts, nothing Windows can't name.
pub fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|p| {
            !p.is_empty() && p != "." && p != ".." && !p.ends_with(['.', ' '])
                && !p.chars().any(|c| matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
        })
}

#[cfg(test)]
mod tests;
