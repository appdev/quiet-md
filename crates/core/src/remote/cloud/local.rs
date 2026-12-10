//! The former Quiet sync device layout and its protocol implementation.
//! The native app uses the layout to remove retired configuration on upgrade.
//!
//! `<app data>/cloud/<api host>/`: `config.json` (the account, this device's
//! id, which top-level folders sync with which library), `folders/<key>/`
//! (the engine's [`State`], the last status), `objects/<user>/` (trees and
//! commits). The session token is in the system keychain, or in `session`
//! there for test runs (`QUIET_MD_HOME`, `QUIET_CLOUD_HOME`), which never
//! touch the real app data nor the keychain.

use super::api::{self, FileVersion, Libraries, Library, Log, Me, NewLibrary, SignedIn, User};
use super::conflict;
use super::status::{Phase, Reason, SyncState};
use super::{QuietCloud, Session, now};
use super::super::engine::{self, Dir, First, Folder, Local, Options, Outcome, State};
use super::super::{Entry, Error, Http, Request, Result, SyncRemote, safe_path};
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
use super::super::UreqHttp;
use crate::vfs::PathExt;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const DEFAULT_API: &str = "https://api.quiet.md";
/// A first upload commits this many files at most at a time (§6.4) …
pub const BATCH_FILES: usize = if cfg!(test) { 50 } else { 500 };
/// … or this many bytes.
pub const BATCH_BYTES: u64 = 200 * 1024 * 1024;
#[cfg(not(target_family = "wasm"))]
const KEYCHAIN_SERVICE: &str = "md.quiet.cloud";

/// The service: `QUIET_CLOUD_API`, else the one the build was made for (`QUIET_CLOUD_API` at
/// compile time: a phone build for staging, which an app on a phone can't be told at launch), else
/// `https://api.quiet.md`; no trailing `/`.
pub fn api_base() -> String {
    let clean = |s: &str| Some(s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty());
    std::env::var("QUIET_CLOUD_API").ok().and_then(|s| clean(&s)).or_else(|| option_env!("QUIET_CLOUD_API").and_then(clean)).unwrap_or_else(|| DEFAULT_API.into())
}

/// `api.quiet.md` from `https://api.quiet.md`, a name for a folder.
pub fn host(base: &str) -> String {
    let h = base.split_once("://").map_or(base, |(_, r)| r);
    h.split('/').next().unwrap_or(h).replace(':', "_")
}

/// The website beside the service: `app.quiet.md` for `api.quiet.md`, `staging.app…` for `staging.api…`.
pub fn web_base(base: &str) -> String {
    if base.contains("://api.") || base.contains(".api.") { base.replacen("api.", "app.", 1) } else { base.to_string() }
}

/// `macos`, `windows`, `linux`, `ios` or `android`; `web` in the browser.
pub fn platform() -> &'static str {
    if cfg!(target_family = "wasm") { return "web" }
    match std::env::consts::OS { "macos" => "macos", "windows" => "windows", "ios" => "ios", "android" => "android", _ => "linux" }
}

/// `Quiet-App`: `<version>/<platform>` (the CLI says `cli`).
pub fn app_header(platform: &str) -> String { format!("{}/{platform}", env!("CARGO_PKG_VERSION")) }

/// HTTP for `base`, through `proxy` (`http://host:port`, the system's) when given; plain `http://` only for a local `wrangler dev`.
/// iOS brings its own (NSURLSession, which follows the system's proxy and network settings by itself).
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub fn http_for(base: &str, proxy: Option<&str>) -> Arc<dyn Http + Send + Sync> {
    if base.starts_with("http://") { Arc::new(UreqHttp::local()) } else { Arc::new(UreqHttp::new(proxy)) }
}

fn local(p: &Path, e: impl std::fmt::Display) -> Error { Error::Local(format!("{}: {e}", p.display())) }

// ------------------------------------------------------------ what this device keeps

/// One top-level folder synced with one library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// The top-level folder's key (`folders.json`) and where it is.
    pub key: String,
    pub path: PathBuf,
    pub library: String,
    /// The person chose to put the folder and the library together (`First::Merge`) on the first sync.
    #[serde(default)]
    pub merge: bool,
    /// A first upload or download the person paused.
    #[serde(default)]
    pub paused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// The id the service knows this device by (FORMAT 6's, or a fresh one for a test home).
    #[serde(default)]
    pub device_id: String,
    /// Who is signed in; None signed out.
    #[serde(default)]
    pub user: Option<User>,
    /// The service refused the session: sign in again (folders stay linked).
    #[serde(default)]
    pub expired: bool,
    #[serde(default)]
    pub folders: Vec<Link>,
    /// The library each folder synced with before sync was turned off for it, by folder key:
    /// turning it back on joins that library again instead of making a second one.
    #[serde(default)]
    pub former: std::collections::BTreeMap<String, String>,
    /// The Worker a server of the person's own runs as (written by the self-hosted sync on the branch
    /// feat/cloud-selfhost); kept as it is, nothing here reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
}

impl Config {
    pub fn link(&self, key: &str) -> Option<&Link> { self.folders.iter().find(|l| l.key == key) }
    /// Folder `key` stops syncing; its library is remembered in `former`.
    pub fn unlink(&mut self, key: &str) -> Option<Link> {
        let l = self.link(key).cloned();
        self.folders.retain(|x| x.key != key);
        if let Some(l) = &l { self.former.insert(key.into(), l.library.clone()); }
        l
    }
    pub fn link_mut(&mut self, key: &str) -> Option<&mut Link> { self.folders.iter_mut().find(|l| l.key == key) }
}

/// This device as the service and commits name it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device { pub id: String, pub name: String }

/// Where this device keeps its cloud state for one service.
#[derive(Clone, Debug)]
pub struct Home {
    /// The app data folder (`quiet-md/`): conflict records go in `roots/` there.
    pub data: PathBuf,
    pub base: String,
    /// The token goes in the system keychain (the real app data), else in a file here.
    keychain: bool,
    /// Contents the browser's worker fetched ahead for its libraries' first downloads ([`super::Ahead`]).
    pub ahead: super::Ahead,
}

impl Home {
    /// This computer's, for the service `QUIET_CLOUD_API` names: `QUIET_CLOUD_HOME`
    /// when set (each test device its own), else the app data (temporary for scripted runs).
    pub fn new() -> Home {
        let base = api_base();
        match std::env::var_os("QUIET_CLOUD_HOME").filter(|v| !v.is_empty()) {
            Some(d) => Home { data: PathBuf::from(d), base, keychain: false, ahead: Default::default() },
            None => Home { data: crate::store::local_data_dir(), base, keychain: !cfg!(test) && std::env::var_os("QUIET_MD_HOME").is_none(), ahead: Default::default() },
        }
    }

    /// A home in `data` for `base`, the token kept in a file (tests).
    pub fn at(data: &Path, base: &str) -> Home { Home { data: data.into(), base: base.into(), keychain: false, ahead: Default::default() } }

    pub fn dir(&self) -> PathBuf { self.data.join("cloud").join(host(&self.base)) }
    fn config_file(&self) -> PathBuf { self.dir().join("config.json") }
    /// The engine's state and the last status of folder `key`.
    pub fn state_dir(&self, key: &str) -> PathBuf { self.dir().join("folders").join(key) }
    pub fn objects(&self, user: &str) -> PathBuf { self.dir().join("objects").join(user) }

    pub fn load(&self) -> Config {
        let mut c: Config = crate::vfs::read(self.config_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        for l in &mut c.folders { l.path = crate::paths::rehome(std::mem::take(&mut l.path)) }
        c
    }

    pub fn save(&self, c: &Config) -> Result<()> {
        let p = self.config_file();
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        crate::store::write_atomic(&p, &serde_json::to_vec_pretty(c).expect("config encodes")).map_err(|e| local(&p, e))
    }

    /// `f` on the config, read and written under a lock (the app and the CLI may both change it).
    pub fn update<T>(&self, f: impl FnOnce(&mut Config) -> T) -> Result<T> {
        let _l = self.lock_file("config.lock", true)?;
        let mut c = self.load();
        let r = f(&mut c);
        self.save(&c)?;
        Ok(r)
    }

    fn lock_file(&self, name: &str, wait: bool) -> Result<Option<crate::vfs::File>> {
        let p = self.dir().join(name);
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        let f = crate::vfs::OpenOptions::new().create(true).truncate(false).write(true).open(&p).map_err(|e| local(&p, e))?;
        if wait { f.lock().map_err(|e| local(&p, e))?; return Ok(Some(f)) }
        match f.try_lock() { Ok(()) => Ok(Some(f)), Err(std::fs::TryLockError::WouldBlock) => Ok(None), Err(std::fs::TryLockError::Error(e)) => Err(local(&p, e)) }
    }

    /// Folder `key`'s sync lock, waiting (`wait`) or None when another process holds it.
    pub fn folder_lock(&self, key: &str, wait: bool) -> Result<Option<crate::vfs::File>> { self.lock_file(&format!("folders/{key}.lock"), wait) }

    /// This device: its id made once (FORMAT 6's own for the app data, the real one or a scripted
    /// run's; a home of its own, `QUIET_CLOUD_HOME`, is another device) and its name.
    pub fn device(&self) -> Result<Device> {
        let d = crate::store::device();
        let own = self.keychain || (!cfg!(test) && self.data == crate::store::local_data_dir());
        let id = self.update(|c| {
            if c.device_id.is_empty() { c.device_id = if own { d.id.clone() } else { uuid::Uuid::new_v4().to_string() } }
            c.device_id.clone()
        })?;
        Ok(Device { id, name: d.label() })
    }

    // ------------------------------------------------------------ the session

    fn token_file(&self) -> PathBuf { self.dir().join("session") }

    #[cfg(target_os = "ios")]
    fn entry(&self) -> Option<keyring_core::Entry> {
        static STORE: std::sync::OnceLock<Option<Arc<keyring_core::CredentialStore>>> = std::sync::OnceLock::new();
        if !self.keychain { return None }
        let store = STORE.get_or_init(|| apple_native_keyring_store::protected::Store::new().ok().map(|s| s as Arc<keyring_core::CredentialStore>));
        keyring_core::Entry::new_in_store(store.as_ref()?, KEYCHAIN_SERVICE, &host(&self.base)).ok()
    }
    /// Android: the Keystore-backed store the app set as keyring-core's default (src/android.rs).
    #[cfg(target_os = "android")]
    fn entry(&self) -> Option<keyring_core::Entry> { if self.keychain { keyring_core::Entry::new(KEYCHAIN_SERVICE, &host(&self.base)).ok() } else { None } }
    #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
    fn entry(&self) -> Option<keyring::Entry> { if self.keychain { keyring::Entry::new(KEYCHAIN_SERVICE, &host(&self.base)).ok() } else { None } }
    /// The browser keeps the session in an HttpOnly cookie: no token here at all.
    #[cfg(target_family = "wasm")]
    fn entry(&self) -> Option<NoKeychain> { None }

    /// The session token, if signed in.
    pub fn token(&self) -> Option<String> {
        if let Some(e) = self.entry() && let Ok(t) = e.get_password() && !t.is_empty() { return Some(t) }
        crate::vfs::read_to_string(self.token_file()).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    }

    /// Keeps the token in the keychain; where there is none (Linux without a
    /// Secret Service), in a file only this user can read.
    pub fn set_token(&self, token: &str) -> Result<()> {
        if let Some(e) = self.entry() && e.set_password(token).is_ok() { let _ = crate::vfs::remove_file(self.token_file()); return Ok(()) }
        let p = self.token_file();
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        crate::store::write_atomic(&p, token.as_bytes()).map_err(|e| local(&p, e))?;
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)); }
        Ok(())
    }

    pub fn forget_token(&self) {
        if let Some(e) = self.entry() { let _ = e.delete_credential(); }
        let _ = crate::vfs::remove_file(self.token_file());
    }

    /// Drop native accounts and folder bindings. Recovery records and object data can still contain edits.
    #[cfg(not(target_family = "wasm"))]
    pub fn remove_native_configuration(&self) -> Result<()> {
        fn remove(path: &Path) -> Result<()> {
            match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(local(path, e)),
            }
        }

        let cloud = self.data.join("cloud");
        match std::fs::symlink_metadata(&cloud) {
            Ok(m) if m.is_dir() => {},
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(local(&cloud, e)),
        }
        for item in std::fs::read_dir(&cloud).map_err(|e| local(&cloud, e))? {
            let item = item.map_err(|e| local(&cloud, e))?;
            if !item.file_type().map_err(|e| local(&item.path(), e))?.is_dir() { continue }
            let name = item.file_name();
            let Some(base) = name.to_str().filter(|name| host(name) == *name) else { continue };
            let home = Self { data: self.data.clone(), base: base.into(), keychain: self.keychain, ahead: Default::default() };
            let config = home.config_file();
            let session = home.token_file();
            if home.keychain && config.is_file() && let Some(entry) = home.entry() {
                #[cfg(any(target_os = "android", target_os = "ios"))]
                use keyring_core::Error::NoEntry;
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                use keyring::Error::NoEntry;
                match entry.delete_credential() {
                    Ok(()) | Err(NoEntry) => {},
                    Err(e) => return Err(local(&config, e)),
                }
            }
            remove(&session)?;
            remove(&config)?;
        }
        remove(&cloud.join("twins.json"))
    }

    /// The account calls with this home's session.
    pub fn api(&self, http: Arc<dyn Http + Send + Sync>, platform: &str) -> Api { Api { http, base: self.base.clone(), token: self.token(), app: app_header(platform) } }

    // ------------------------------------------------------------ status kept per folder

    /// The last status a sync left for folder `key` (the CLI shows what the app's runtime saw).
    pub fn last_state(&self, key: &str) -> Option<SyncState> {
        crate::vfs::read(self.state_dir(key).join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    pub fn set_last_state(&self, key: &str, s: &SyncState) {
        let d = self.state_dir(key);
        // Only what the sidebar says (synced at …), written after every round: never torn, but not
        // worth a full flush of the disk each time.
        if crate::vfs::create_dir_all(&d).is_ok() { let _ = crate::store::write_atomic_with(&d.join("status.json"), &serde_json::to_vec(s).expect("status encodes"), false, crate::store::Flush::Ordered); }
    }

    /// Whether folder `key` also syncs with GitHub (`<app data>/sync/<key>/github.json`): one or the other (§6.6).
    pub fn other_sync(&self, key: &str) -> bool { crate::vfs::metadata(self.data.join("sync").join(key).join("github.json")).is_ok() }

    /// Conflict records waiting in folder `key`.
    pub fn conflicts(&self, key: &str) -> usize { conflict::count(&self.data, key) }
}

impl Default for Home { fn default() -> Self { Home::new() } }

#[cfg(target_family = "wasm")]
struct NoKeychain;
#[cfg(target_family = "wasm")]
impl NoKeychain {
    fn get_password(&self) -> std::result::Result<String, ()> { Err(()) }
    fn set_password(&self, _: &str) -> std::result::Result<(), ()> { Err(()) }
    fn delete_credential(&self) -> std::result::Result<(), ()> { Err(()) }
}

// ------------------------------------------------------------ the account

/// The account's calls (QuietCloud does a library's).
pub struct Api { pub http: Arc<dyn Http + Send + Sync>, pub base: String, pub token: Option<String>, pub app: String }

/// `s` for a query string.
pub fn query(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

impl Api {
    fn call<T: serde::de::DeserializeOwned>(&self, method: &str, path: &str, body: Option<serde_json::Value>) -> Result<T> {
        let mut headers = vec![(api::H_PROTOCOL.into(), api::PROTOCOL.to_string()), (api::H_APP.into(), self.app.clone())];
        if let Some(t) = &self.token && !t.is_empty() { headers.push(("Authorization".into(), format!("Bearer {t}"))) }
        if body.is_some() { headers.push(("Content-Type".into(), "application/json".into())) }
        let r = self.http.send(Request { method: method.into(), url: format!("{}{path}", self.base), headers, body: body.map(|b| b.to_string().into_bytes()) })?;
        if !(200..300).contains(&r.status) { return Err(api::error_from(r.status, &r.body, now() / 1000)) }
        let body = if r.body.is_empty() { b"null".to_vec() } else { r.body };
        serde_json::from_slice(&body).map_err(|e| Error::Other(format!("{path}: {e}")))
    }

    /// Google's id token (or a test one: `test:<secret>:<email>` on staging, `fake:<email>` with [`super::FakeCloud`]) for a session.
    pub fn sign_in(&self, id_token: &str, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::GoogleSignIn { id_token: id_token.into(), code: None, device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/google", Some(serde_json::to_value(b).expect("encodes")))
    }
    /// Signs in with the code from Google's page, for the service to trade ([`api::GoogleCode`]).
    pub fn sign_in_code(&self, code: &api::GoogleCode, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::GoogleSignIn { id_token: String::new(), code: Some(code.clone()), device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/google", Some(serde_json::to_value(b).expect("encodes")))
    }
    /// Sign in with Apple's answer (`fake:<email>` as the identity token with [`super::FakeCloud`]).
    pub fn sign_in_apple(&self, a: &Apple, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::AppleSignIn { identity_token: a.identity_token.clone(), authorization_code: a.authorization_code.clone(), nonce: a.nonce.clone(), name: a.name.clone(), device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/apple", Some(serde_json::to_value(b).expect("encodes")))
    }
    pub fn status(&self) -> Result<api::Status> { self.call("GET", "/v1/status", None) }
    /// Sends a sign-in code to `email` (`fake:` addresses with [`super::FakeCloud`] get `123456`).
    pub fn email_start(&self, email: &str) -> Result<api::EmailSent> {
        self.call("POST", "/v1/auth/email/start", Some(serde_json::to_value(api::EmailStart { email: email.into() }).expect("encodes")))
    }
    /// The code sent to `email`, for a session.
    pub fn sign_in_email(&self, email: &str, code: &str, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::EmailSignIn { email: email.into(), code: code.into(), device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/email/verify", Some(serde_json::to_value(b).expect("encodes")))
    }
    pub fn logout(&self) -> Result<()> { self.call::<serde_json::Value>("POST", "/v1/auth/logout", None).map(|_| ()) }
    pub fn me(&self) -> Result<Me> { self.call("GET", "/v1/me", None) }
    /// Adds a way to sign in to this account; the ways it has now.
    pub fn link(&self, b: &api::LinkSignIn) -> Result<Vec<api::SignInMethod>> {
        self.call::<api::SignIns>("POST", "/v1/me/sign-ins", Some(serde_json::to_value(b).expect("encodes"))).map(|s| s.sign_ins)
    }
    /// Takes a way to sign in away (`google`, `apple`); never the last one.
    pub fn unlink(&self, provider: &str) -> Result<Vec<api::SignInMethod>> { self.call::<api::SignIns>("DELETE", &format!("/v1/me/sign-ins/{provider}"), None).map(|s| s.sign_ins) }
    /// Where the account is signed in, most recently used first.
    pub fn sessions(&self) -> Result<Vec<api::Session>> { self.call::<api::Sessions>("GET", "/v1/sessions", None).map(|s| s.sessions) }
    /// Signs one device out (`id` from [`Self::sessions`]), or every one, this one too (None).
    pub fn revoke(&self, id: Option<&str>) -> Result<api::Revoked> {
        self.call("DELETE", &id.map_or_else(|| "/v1/sessions".into(), |i| format!("/v1/sessions/{i}")), None)
    }
    pub fn libraries(&self) -> Result<Vec<Library>> { self.call::<Libraries>("GET", "/v1/libraries", None).map(|l| l.libraries) }
    pub fn create(&self, name: &str) -> Result<Library> { self.call("POST", "/v1/libraries", Some(serde_json::to_value(NewLibrary { name: name.into(), format: api::FORMAT }).expect("encodes"))) }
    pub fn remove(&self, id: &str) -> Result<()> { self.call::<serde_json::Value>("DELETE", &format!("/v1/libraries/{id}"), None).map(|_| ()) }
    /// The library's name, on every device that names its folder after it (the web, a phone's first download).
    pub fn rename(&self, id: &str, name: &str) -> Result<Library> { self.call("PATCH", &format!("/v1/libraries/{id}"), Some(serde_json::to_value(api::RenameLibrary { name: name.into() }).expect("encodes"))) }
    /// Libraries removed in the last 30 days, newest first.
    pub fn deleted(&self) -> Result<Vec<api::DeletedLibrary>> { self.call::<api::DeletedLibraries>("GET", "/v1/libraries?deleted=1", None).map(|l| l.libraries) }
    pub fn undelete(&self, id: &str) -> Result<Library> { self.call("POST", &format!("/v1/libraries/{id}/undelete"), None) }
    /// Where the account's space goes, by folder (管理空间).
    pub fn space(&self) -> Result<api::Space> { self.call("GET", "/v1/me/space", None) }
    /// 清除历史版本: only the folder's current files stay; the space is freed within minutes.
    pub fn clear_history(&self, id: &str) -> Result<api::Space> { self.call("POST", &format!("/v1/libraries/{id}/history/clear"), None) }
    /// 永久删除 a folder removed from the cloud, not waiting for its 30 days.
    pub fn purge(&self, id: &str) -> Result<api::Space> { self.call("POST", &format!("/v1/libraries/{id}/purge"), None) }
    /// Starts an export of every folder (with every older version when `history`); one at a time.
    pub fn start_export(&self, history: bool) -> Result<api::Export> { self.call("POST", "/v1/me/export", Some(serde_json::to_value(api::NewExport { history }).expect("encodes"))) }
    /// The account's exports, newest first; a ready one's `url` comes from [`Api::export`].
    pub fn exports(&self) -> Result<Vec<api::Export>> { self.call::<api::Exports>("GET", "/v1/me/export", None).map(|e| e.exports) }
    pub fn export(&self, id: &str) -> Result<api::Export> { self.call("GET", &format!("/v1/me/export/{id}"), None) }
    /// Deletes the account and everything in the cloud (`confirm`: its email); the files on computers stay.
    pub fn delete_account(&self, confirm: &str) -> Result<()> { self.call::<serde_json::Value>("DELETE", "/v1/me", Some(serde_json::to_value(api::DeleteAccount { confirm: confirm.into() }).expect("encodes"))).map(|_| ()) }
    /// A file's versions, newest first.
    pub fn history(&self, library: &str, path: &str) -> Result<Vec<FileVersion>> {
        // In the body: addresses end up in the service's logs, file names mustn't.
        self.call::<api::History>("POST", &format!("/v1/libraries/{library}/history"), Some(serde_json::json!({ "path": path }))).map(|h| h.versions)
    }
    pub fn log(&self, library: &str, limit: usize) -> Result<Log> { self.call("GET", &format!("/v1/libraries/{library}/log?limit={limit}"), None) }
}

/// What Sign in with Apple's sheet gave (the identity token and code as text, the raw nonce).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Apple { pub identity_token: String, pub authorization_code: String, pub nonce: String, pub name: Option<String> }

/// Signs in with `id_token` and keeps the session; returns who it is.
pub fn sign_in(home: &Home, http: Arc<dyn Http + Send + Sync>, id_token: &str, platform: &str) -> Result<User> {
    let device = home.device()?;
    let s = home.api(http, platform).sign_in(id_token, &device, platform)?;
    keep(home, s)
}

/// Signs in with the code from Google's desktop page and keeps the session; returns who it is.
/// The service trades the code (so this computer needn't reach Google, which a proxy may keep it
/// from); one that can't yet ([`traded_here`]) gets the id token traded here with `exchange`.
pub fn sign_in_code(home: &Home, http: Arc<dyn Http + Send + Sync>, code: &api::GoogleCode, exchange: &dyn Fn() -> Result<String>, platform: &str) -> Result<User> {
    let device = home.device()?;
    let api = home.api(http, platform);
    let s = match api.sign_in_code(code, &device, platform) {
        Err(e) if traded_here(&e) => api.sign_in(&exchange()?, &device, platform)?,
        r => r?,
    };
    keep(home, s)
}

/// Whether the service turned Google's code away for this computer to trade itself: an older
/// service asks for the id token, one without the desktop client's secret for no code.
pub fn traded_here(e: &Error) -> bool { matches!(e, Error::Other(m) if m == "id_token" || m == "code") }

/// Signs in with Sign in with Apple's answer and keeps the session; returns who it is.
pub fn sign_in_apple(home: &Home, http: Arc<dyn Http + Send + Sync>, a: &Apple, platform: &str) -> Result<User> {
    let device = home.device()?;
    let s = home.api(http, platform).sign_in_apple(a, &device, platform)?;
    keep(home, s)
}

/// Signs in with the code sent to `email` and keeps the session; returns who it is.
pub fn sign_in_email(home: &Home, http: Arc<dyn Http + Send + Sync>, email: &str, code: &str, platform: &str) -> Result<User> {
    let device = home.device()?;
    let s = home.api(http, platform).sign_in_email(email, code, &device, platform)?;
    keep(home, s)
}

/// What a person types for a code: full-width digits (a Chinese input method) as ASCII, spaces,
/// dashes and anything else that isn't a digit left out (as pasted from the email).
pub fn clean_code(s: &str) -> String {
    s.chars().filter_map(|c| match c { '0'..='9' => Some(c), '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32), _ => None }).collect()
}

fn keep(home: &Home, s: SignedIn) -> Result<User> {
    home.set_token(&s.token)?;
    let user = s.user.clone();
    home.update(|c| { c.user = Some(user); c.expired = false })?;
    Ok(s.user)
}

/// Signs out: the session ends at the service (when reachable) and leaves the keychain; folders stay on disk, unlinked.
pub fn sign_out(home: &Home, http: Arc<dyn Http + Send + Sync>, platform: &str) -> Result<()> {
    let api = home.api(http, platform);
    if api.token.is_some() { let _ = api.logout(); }
    home.forget_token();
    home.update(|c| { c.user = None; c.expired = false; c.folders.clear(); c.former.clear() })
}

// ------------------------------------------------------------ one sync of a folder

/// How a sync ended (an error aside).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Synced,
    /// The person paused a first upload after `done` of `total` files.
    Paused { done: u64, total: u64 },
    /// First sync with files on both sides: nothing was done (`Reason::FirstChoice`).
    NeedsChoice,
}

/// What a sync needs besides the folder: the service, the session, this device.
pub struct Run<'a> {
    pub home: &'a Home,
    pub http: Arc<dyn Http + Send + Sync>,
    pub token: String,
    pub user: String,
    pub device: Device,
    pub app: String,
    /// The person's pause: set, requests under way are given up at once (a first upload or download stops in a second).
    pub stop: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl Run<'_> {
    pub fn remote(&self, library: &str) -> QuietCloud {
        let s = Session { base: self.home.base.clone(), token: self.token.clone(), device_id: self.device.id.clone(), device_name: self.device.name.clone(), app: self.app.clone() };
        let c = QuietCloud::new(self.http.clone(), s, library).with_cache(self.home.objects(&self.user)).with_stop(self.stop.clone());
        // Contents fetched ahead waiting (a browser's step): taken first, and nothing fetched ahead
        // here besides; none (a computer, a phone): the next batch is fetched while one is written.
        if self.home.ahead.bytes() > 0 { c.with_ahead(self.home.ahead.clone()) } else { c }
    }
    fn api(&self) -> Api { Api { http: self.http.clone(), base: self.home.base.clone(), token: Some(self.token.clone()), app: self.app.clone() } }
}

/// The folder as a first upload's batch sees it: the files not yet let in
/// are not there. Writing one of them (another device made a file of the same
/// name meanwhile) stops the batch, and the folder is synced whole instead.
struct Gate<'a> { inner: &'a dyn Folder, hidden: HashSet<String> }

const GATED: &str = "a held-back file changed remotely";

impl Folder for Gate<'_> {
    fn list(&self) -> Result<Vec<Local>> { Ok(self.inner.list()?.into_iter().filter(|f| !self.hidden.contains(&f.path)).collect()) }
    fn read(&self, path: &str) -> Result<Vec<u8>> { self.inner.read(path) }
    fn write(&self, path: &str, bytes: &[u8]) -> Result<()> { if self.hidden.contains(path) { return Err(Error::Other(GATED.into())) } self.inner.write(path, bytes) }
    fn remove(&self, path: &str) -> Result<()> { if self.hidden.contains(path) { return Err(Error::Other(GATED.into())) } self.inner.remove(path) }
    fn exists(&self, path: &str) -> bool { self.inner.exists(path) }
}

fn absorb(all: &mut Outcome, o: Outcome) {
    all.uploaded.extend(o.uploaded); all.downloaded.extend(o.downloaded); all.merged.extend(o.merged); all.conflicts.extend(o.conflicts);
    all.too_large.extend(o.too_large); all.large.extend(o.large); all.skipped = o.skipped;
    if o.commit.is_some() { all.commit = o.commit }
}

/// One sync of `link`'s folder (§6.3, §6.4): under the folder's lock; a big
/// first upload in batches with progress, stopping between batches when
/// `paused()` says so; conflicts become records (§6.5). `progress(phase, done, total, bytes)`: files, and bytes (done, all) where known.
/// The head is asked together with what changed since the last sync (one request).
pub fn sync_folder(run: &Run, link: &Link, paused: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    sync_in(run, link, &Dir(link.path.clone()), false, paused, progress)
}

/// [`sync_folder`] after an edit here: the head is taken to be where the
/// last sync left it, so the edit goes up in one request. Safe when it has
/// moved: the push is refused with the head and the sync goes on from there.
/// When there turns out to be nothing to push, the head is asked after all.
pub fn sync_edit(run: &Run, link: &Link, paused: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    sync_in(run, link, &Dir(link.path.clone()), true, paused, progress)
}

/// [`sync_folder`] (or [`sync_edit`], `assume`) through `folder`, which
/// stands for the link's folder: the web client's notes what each write replaces.
pub fn sync_in(run: &Run, link: &Link, folder: &dyn Folder, assume: bool, paused: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    // Paused in the middle of a request (given up, `Run::stop`): paused where the progress was, not a failure.
    let at = std::cell::Cell::new((0u64, 0u64));
    // The bar never goes back: files added meanwhile grow the total, not shrink what's done.
    let shown = std::cell::Cell::new((Phase::Checking, 0f64));
    let told = |p: Phase, done: u64, total: u64, bytes: Option<(u64, u64)>| {
        let first = matches!(p, Phase::FirstUpload | Phase::FirstDownload);
        if first { at.set((done, total)) }
        let bytes = bytes.map(|(b, all)| {
            if !first || all == 0 { return (b, all) }
            let (q, f) = shown.get();
            let f = if q == p { f.max(b as f64 / all as f64) } else { b as f64 / all as f64 };
            shown.set((p, f.min(1.)));
            (((f.min(1.)) * all as f64) as u64, all)
        });
        progress(p, done, total, bytes)
    };
    match sync_inner(run, link, folder, assume, paused, &told) {
        Err(_) if paused() => { let (done, total) = at.get(); Ok((Done::Paused { done, total }, Outcome::default())) }
        r => { if r.is_ok() { settle_reversed(run, link, folder) } r }
    }
}

/// This device's reversed records whose blocks are back in the file (`conflict::settled`: the
/// device that kept its own over them picked 都保留 since) go: else the folder kept saying a
/// change of its waited to be looked at, the other way round from what happened.
fn settle_reversed(run: &Run, link: &Link, folder: &dyn Folder) {
    for (f, c) in conflict::all(&run.home.data, &link.key) {
        if c.reverse && folder.read(&c.path).is_ok_and(|b| conflict::settled(&c, &b)) { let _ = conflict::resolve(&f); }
    }
}

fn sync_inner(run: &Run, link: &Link, folder: &dyn Folder, assume: bool, paused: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    let _lock = run.home.folder_lock(&link.key, true)?;
    if !link.path.fs_is_dir() { return Err(Error::Local(format!("{} is not there", link.path.display()))) }
    // A folder inside another library: what its pages take from that one's pictures goes along.
    let lent = Borrowing { inner: folder, extra: borrowed(&link.path, folder)? };
    let folder: &dyn Folder = if lent.extra.is_empty() { folder } else { &lent };
    let dir = run.home.state_dir(&link.key);
    let mut state = State::load(&dir)?;
    // A new link (or the folder linked to another library): start over.
    if state.repo != link.library { state = State::new(&link.library, "main"); state.save(&dir)? }
    let remote = run.remote(&link.library);
    let api = run.api();
    let theirs_device = std::cell::OnceCell::new();
    // Conflicts become records here, not copies in the folder. The other side is whoever made the
    // head theirs came from; when that is this device (its own push pulled back), nothing to decide.
    let record = |f: &engine::Found| {
        let (id, name): &(String, String) = theirs_device.get_or_init(|| f.commit.and_then(|c| remote.author(c).ok())
            .unwrap_or_else(|| (String::new(), api.log(&link.library, 1).ok().and_then(|l| l.commits.into_iter().next()).map(|c| c.device_name).unwrap_or_default())));
        if *id == run.device.id { return Ok(()) }
        conflict::save(&run.home.data, &link.key, &conflict::Conflict { reverse: f.reverse, theirs_device_id: id.clone(), ..conflict::from_found(f.path, f.merged, f.theirs, f.places, name, now()) }).map(|_| ())
    };
    let copy = |p: &str| format!("{p}.conflict");
    let message = |paths: &[String]| engine::titles(paths).join("、");
    // A first upload, the push under way: the files and bytes before it, its bytes, all the files and bytes.
    // Each of its requests moves the progress on (files counted, the bar by bytes).
    let window = std::cell::Cell::new((0u64, 0u64, 0u64, 0u64, 0u64));
    let on_sent = |s: crate::remote::Sent| {
        let (files, bytes, these, all_files, all_bytes) = window.get();
        let part = if s.bytes.1 == 0 { these } else { (these as u128 * s.bytes.0.min(s.bytes.1) as u128 / s.bytes.1 as u128) as u64 };
        progress(Phase::FirstUpload, (files + s.files.0).min(all_files), all_files, Some(((bytes + part).min(all_bytes), all_bytes)));
    };
    let mut o = Options::new(&copy, &message);
    o.record_conflict = Some(&record);
    // This device's own metadata, by the id its library files go by (FORMAT 6's).
    let own = crate::store::device().id;
    o.own = Some(&own);
    o.first = if link.merge { First::Merge } else { First::Ask };
    o.retries = 5;
    o.too_large = api::MAX_FILE_BYTES;
    o.large = api::MAX_FILE_BYTES;

    progress(Phase::Checking, 0, 0, None);
    let mut pending: Vec<Local> = folder.list()?.into_iter().filter(|f| engine::synced(&f.path) && !state.files.contains_key(&f.path)).collect();
    pending.sort_by(|a, b| a.path.cmp(&b.path));
    let bytes: u64 = pending.iter().map(|f| f.size).sum();
    let small = pending.len() <= BATCH_FILES && bytes <= BATCH_BYTES;
    let assumed = assume && small && state.commit.is_some();
    let head = if assumed { state.commit.clone() } else { remote.head_since(state.commit.as_deref())? };
    remote.prime_head(head.clone());
    // A first download (or one cut short, its files here already): how much is coming, for the progress,
    // which each file taken moves on.
    // The bar goes by bytes, the words by files.
    let first_total = match &head {
        Some(h) if state.commit.is_none() && (pending.is_empty() || link.merge) => {
            let tree: Vec<_> = remote.tree(h)?.into_iter().filter(|e| engine::synced(&e.path)).collect();
            let (total, all) = (tree.len() as u64, tree.iter().map(|e| e.size).sum::<u64>());
            progress(Phase::FirstDownload, (pending.len() as u64).min(total), total, Some((bytes.min(all), all)));
            Some((total, all))
        }
        _ => None,
    };
    let here = pending.len() as u64;
    let on_file = |n: u64, b: u64| if let Some((total, all)) = first_total { progress(Phase::FirstDownload, (here + n).min(total), total, Some(((bytes + b).min(all), all))) };
    if first_total.is_some() { o.on_file = Some(&on_file) }
    o.stop = Some(paused);
    // Batches only up to an empty or known remote: a first sync into files already there merges in one go.
    let batched = !small && (head.is_none() || state.commit.is_some());
    let mut all = Outcome::default();
    if batched {
        // The plan follows the folder: before each batch, what is still to go is read again, so a
        // file removed meanwhile drops out (and the total with it), one added or changed goes up as
        // it is now; the commit is always of the folder as it is.
        let mut given: HashSet<String> = HashSet::new();
        let (mut done, mut sent) = (0u64, 0u64);
        o.on_sent = Some(&on_sent);
        progress(Phase::FirstUpload, 0, pending.len() as u64, Some((0, bytes)));
        loop {
            let st = State::load(&dir)?;
            let mut rest: Vec<Local> = folder.list()?.into_iter().filter(|f| engine::synced(&f.path) && !st.files.contains_key(&f.path) && !given.contains(&f.path)).collect();
            rest.sort_by(|a, b| a.path.cmp(&b.path));
            let (total, all_bytes) = (done + rest.len() as u64, sent + rest.iter().map(|f| f.size).sum::<u64>());
            if paused() { return Ok((Done::Paused { done, total }, all)) }
            if rest.is_empty() { break }
            let (mut n, mut size) = (0, 0u64);
            while n < rest.len() && n < BATCH_FILES && (n == 0 || size + rest[n].size <= BATCH_BYTES) { size += rest[n].size; n += 1 }
            let gate = Gate { inner: folder, hidden: rest[n..].iter().map(|f| f.path.clone()).collect() };
            window.set((done, sent, size, total, all_bytes));
            match engine::sync(&gate, &remote, &dir, &o) {
                Ok(out) if out.needs_choice => return Ok((Done::NeedsChoice, out)),
                Ok(out) => absorb(&mut all, out),
                Err(Error::Other(m)) if m == GATED => break,
                Err(e) => return Err(e),
            }
            given.extend(rest[..n].iter().map(|f| f.path.clone()));
            (done, sent) = (done + n as u64, sent + size);
            progress(Phase::FirstUpload, done, total, Some((sent, all_bytes)));
        }
        // What changed in files already sent, or was removed, meanwhile: one more pass, as the folder is now.
        if !paused() {
            o.on_sent = None;
            let out = engine::sync(folder, &remote, &dir, &o)?;
            if out.needs_choice { return Ok((Done::NeedsChoice, out)) }
            absorb(&mut all, out);
            return Ok((Done::Synced, all))
        }
    }
    if state.commit.is_none() && first_total.is_none() && !pending.is_empty() {
        window.set((0, 0, bytes, here, bytes));
        o.on_sent = Some(&on_sent);
        progress(Phase::FirstUpload, 0, here, Some((0, bytes)));
    }
    let mut out = engine::sync(folder, &remote, &dir, &o)?;
    if out.stopped { return Ok((Done::Paused { done: here + out.downloaded.len() as u64, total: first_total.map_or(0, |t| t.0) }, out)) }
    // Nothing went up, so the assumed head was never checked: ask, and sync from it
    // (that first pass changed nothing here: with the head where it was, there is nothing to take).
    if assumed && out.commit.is_none() && !out.needs_choice {
        let h = remote.head_since(State::load(&dir)?.commit.as_deref())?;
        remote.prime_head(h);
        out = engine::sync(folder, &remote, &dir, &o)?;
    }
    if out.needs_choice { return Ok((Done::NeedsChoice, out)) }
    absorb(&mut all, out);
    Ok((Done::Synced, all))
}

/// A folder inside another library goes to the cloud whole (`Store::borrowed_assets_at`): the
/// pictures and attachments its pages take from that library's asset folder are, to sync, its own
/// `.assets/<name>`, read from where they are. Nothing is added here:
/// - one coming down as it is there (the same bytes) is taken as here, not written;
/// - with other bytes (changed elsewhere) it is written, and from then on is this folder's own;
/// - one removed elsewhere stays where it is, and goes up again while a page names it;
/// - changed or removed in the outer library, or no page naming it any more, the cloud follows
///   at the next sync (its size and time are the outer file's; gone, it is gone from the list).
///
/// A file of the folder's own by that name always wins. The outer library is never touched.
struct Borrowing<'a> { inner: &'a dyn Folder, extra: BTreeMap<String, PathBuf> }

impl Folder for Borrowing<'_> {
    fn list(&self) -> Result<Vec<Local>> {
        let mut out = self.inner.list()?;
        let own: HashSet<String> = out.iter().map(|f| f.path.clone()).collect();
        for (path, from) in &self.extra {
            if own.contains(path) { continue }
            let Ok(m) = crate::vfs::metadata(from) else { continue };
            let modified = m.modified().ok().and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            out.push(Local { path: path.clone(), size: m.len(), modified });
        }
        Ok(out)
    }
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        match self.borrowed(path) {
            Some(from) => crate::vfs::read(from).map_err(|e| Error::Local(format!("{}: {e}", from.display()))),
            None => self.inner.read(path),
        }
    }
    fn write(&self, path: &str, bytes: &[u8]) -> Result<()> {
        if let Some(from) = self.borrowed(path) && crate::vfs::read(from).is_ok_and(|b| b == bytes) { return Ok(()) }
        self.inner.write(path, bytes)
    }
    fn remove(&self, path: &str) -> Result<()> {
        if self.borrowed(path).is_some() { return Ok(()) }
        self.inner.remove(path)
    }
    fn exists(&self, path: &str) -> bool { self.borrowed(path).is_some() || self.inner.exists(path) }
}

impl Borrowing<'_> {
    /// Where `path` is read from when it is borrowed: not the folder's own, and still there.
    fn borrowed(&self, path: &str) -> Option<&PathBuf> {
        self.extra.get(path).filter(|from| !self.inner.exists(path) && from.fs_is_file())
    }
}

/// What `root`'s pages borrow from an outer library (`Borrowing`), as `.assets/<name>`: looked up
/// again only when the folder's files or the outer asset folders have changed (names, sizes, times).
fn borrowed(root: &Path, folder: &dyn Folder) -> Result<BTreeMap<String, PathBuf>> {
    static LAST: std::sync::Mutex<Vec<(PathBuf, u64, BTreeMap<String, PathBuf>)>> = std::sync::Mutex::new(Vec::new());
    let library = |d: &Path| d.join(".quiet").join("format.json").fs_is_file();
    let outer: Vec<&Path> = root.ancestors().skip(1).filter(|d| library(d)).collect();
    if outer.is_empty() { return Ok(BTreeMap::new()) }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in folder.list()? { std::hash::Hash::hash(&(&f.path, f.size, f.modified), &mut h) }
    for d in &outer {
        let dir = crate::store::Store::assets_in(d);
        for f in Dir(dir).list().unwrap_or_default() { std::hash::Hash::hash(&(&f.path, f.size, f.modified), &mut h) }
    }
    let print = std::hash::Hasher::finish(&h);
    if let Some((_, _, b)) = LAST.lock().unwrap().iter().find(|(p, v, _)| p == root && *v == print) { return Ok(b.clone()) }
    let assets = crate::store::Store::assets_in(root);
    let base = crate::paths::portable_in(&assets, root).unwrap_or_else(|| ".assets".into());
    let found: BTreeMap<String, PathBuf> = crate::store::Store::borrowed_assets_at(root).map_err(|e| Error::Local(format!("{e:#}")))?
        .into_iter().map(|(n, from)| (format!("{base}/{n}"), from)).collect();
    let mut last = LAST.lock().unwrap();
    last.retain(|(p, _, _)| p != root);
    last.push((root.to_path_buf(), print, found.clone()));
    Ok(found)
}

/// What a folder shows after a sync (`prev` while it only waits to try again).
pub fn folder_state(prev: &SyncState, r: &Result<(Done, Outcome)>) -> SyncState {
    match r {
        Ok((Done::Paused { done, total }, _)) => SyncState::Paused { done: *done, total: *total },
        Ok((Done::NeedsChoice, _)) => SyncState::Attention(Reason::FirstChoice),
        Ok((Done::Synced, o)) if !o.too_large.is_empty() => SyncState::Attention(Reason::TooLarge { files: o.too_large.clone() }),
        Ok((Done::Synced, o)) if !o.skipped.is_empty() => SyncState::Attention(Reason::BadNames { files: o.skipped.clone() }),
        Ok((Done::Synced, _)) => SyncState::Synced { at: now() },
        Err(e) => match e {
            Error::Offline(_) => SyncState::Offline,
            Error::RateLimited { .. } | Error::Rejected => match prev { SyncState::Syncing { .. } | SyncState::Off => SyncState::Offline, p => p.clone() },
            Error::Quota(_) => SyncState::Attention(Reason::QuotaFull),
            Error::Upgrade => SyncState::Attention(Reason::Upgrade),
            Error::Auth(_) => SyncState::Attention(Reason::SignIn),
            Error::NotFound(_) => SyncState::Attention(Reason::LibraryGone),
            Error::Local(m) => SyncState::Attention(Reason::Local { message: m.clone() }),
            Error::Other(m) => SyncState::Attention(Reason::Other { message: m.clone() }),
        },
    }
}

/// When to try again after `e` (milliseconds since 1970); None: not until something changes (the person acts, a sign-in).
pub fn retry_at(e: &Error, failures: u32) -> Option<u64> {
    let backoff = |base: u64| now() + (base << failures.min(6)).min(300_000);
    match e {
        Error::RateLimited { reset: Some(t) } => Some((t * 1000).max(now() + 1000)),
        Error::RateLimited { reset: None } | Error::Rejected => Some(backoff(5_000)),
        Error::Offline(_) => Some(backoff(5_000)),
        // The service's own trouble passes; a few tries before bothering the person.
        Error::Other(_) => Some(backoff(10_000)),
        Error::Quota(_) => Some(now() + 600_000),
        Error::Auth(_) | Error::Upgrade | Error::NotFound(_) | Error::Local(_) => None,
    }
}

// ------------------------------------------------------------ turning sync on and off

/// Links folder `key` at `path` with `join` (an existing library, chosen by
/// the person), else the library it synced with before sync was turned off
/// for it (if that is still in the cloud: put together with what the folder
/// has now), else — the folder empty — the cloud folder named `name` that
/// nothing here syncs with, else a new library named `name`.
pub fn turn_on(home: &Home, api: &Api, key: &str, path: &Path, name: &str, join: Option<&str>) -> Result<Link> {
    if home.other_sync(key) { return Err(Error::Local("this folder already syncs with GitHub".into())) }
    let c = home.load();
    if let Some(l) = c.link(key) { return Ok(l.clone()) }
    let libraries = api.libraries()?;
    let free = |l: &&Library| !c.folders.iter().any(|x| x.library == l.id);
    // A folder with nothing of its own yet (Quiet's `.quiet/` aside) and a cloud folder of the same name no
    // other folder here syncs with: that is the one meant, so it is joined, not uploaded as a second.
    let empty = || crate::remote::engine::Dir(path.to_path_buf()).list().is_ok_and(|l| l.iter().all(|f| f.path.starts_with(".quiet/")));
    // The library this folder last synced with here: its sync state outlives signing out (and the
    // account must still have it, a folder of nobody else's here).
    let last = State::load(&home.state_dir(key)).ok().map(|s| s.repo).filter(|r| !r.is_empty());
    let last = last.and_then(|r| libraries.iter().find(|l| l.id == r)).filter(free);
    let (library, merge) = match (join, c.former.get(key)) {
        (Some(id), _) => (libraries.iter().find(|l| l.id == id || l.name == id).ok_or_else(|| Error::NotFound(format!("no library {id}")))?.id.clone(), false),
        (None, Some(id)) if libraries.iter().any(|l| &l.id == id) => (id.clone(), true),
        (None, _) if let Some(l) = last => (l.id.clone(), true),
        (None, _) => match libraries.iter().find(|l| l.name == name && free(l)) {
            // …or one with files of its own that is that library's (the same marker: synced with it before).
            Some(l) if empty() || same_library(api, path, l) => (l.id.clone(), true),
            _ => (api.create(name)?.id, false),
        },
    };
    let link = Link { key: key.into(), path: path.into(), library, merge, paused: false };
    let l = link.clone();
    home.update(|c| { c.folders.retain(|x| x.key != key); c.former.remove(key); c.folders.push(l) })?;
    Ok(link)
}

/// Whether the folder at `path` is a copy of `library`: both have the same library id in their marker (`.quiet/format.json`).
fn same_library(api: &Api, path: &Path, library: &Library) -> bool {
    let id = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).ok().and_then(|v| v.get("id")?.as_str().map(str::to_string)).filter(|s| !s.is_empty());
    let Some(here) = crate::vfs::read(path.join(engine::FORMAT_FILE)).ok().and_then(|b| id(&b)) else { return false };
    let Some(head) = &library.head else { return false };
    let s = Session { base: api.base.clone(), token: api.token.clone().unwrap_or_default(), device_id: String::new(), device_name: String::new(), app: api.app.clone() };
    let remote = QuietCloud::new(api.http.clone(), s, &library.id);
    let Ok(tree) = remote.tree(head) else { return false };
    tree.iter().find(|e| e.path == engine::FORMAT_FILE).and_then(|e| remote.blob(&e.sha).ok()).and_then(|b| id(&b)) == Some(here)
}

/// Stops syncing folder `key`: its files stay, what this device knew of the library goes.
pub fn turn_off(home: &Home, key: &str) -> Result<Option<Link>> {
    let _lock = home.folder_lock(key, true)?;
    let link = home.update(|c| c.unlink(key))?;
    let _ = crate::vfs::remove_dir_all(home.state_dir(key));
    Ok(link)
}

/// A library's contents at `commit` (its head when None) into `dest`, which
/// must be new or empty: a download that keeps no link (export).
pub fn download_to(run: &Run, library: &str, commit: Option<&str>, dest: &Path) -> Result<usize> {
    let remote = run.remote(library);
    let head = match commit { Some(c) => Some(c.to_string()), None => remote.head("main")? };
    let Some(head) = head else { return Ok(0) };
    let folder = Dir(dest.to_path_buf());
    let files: Vec<Entry> = remote.tree(&head)?.into_iter().filter(|e| safe_path(&e.path)).collect();
    // Small files a batch at a time, large ones in pieces: never the whole library in memory.
    let mut i = 0;
    while i < files.len() {
        let (mut j, mut size) = (i, 0u64);
        while j < files.len() && files[j].size <= 4 << 20 && j - i < 200 && (j == i || size + files[j].size <= 16 << 20) { size += files[j].size; j += 1 }
        if j == i {
            folder.write_parts(&files[i].path, &mut |put| remote.blob_parts(&files[i].sha, put))?;
            i += 1;
            continue;
        }
        let shas: Vec<String> = files[i..j].iter().map(|e| e.sha.clone()).collect();
        let got = remote.blobs(&shas)?;
        for e in &files[i..j] {
            match got.get(&e.sha) { Some(b) => folder.write(&e.path, b)?, None => folder.write(&e.path, &remote.blob(&e.sha)?)? }
        }
        i = j;
    }
    Ok(files.len())
}

/// A version of `path` in `library` (from [`Api::history`]), checked against its commit.
pub fn version(run: &Run, library: &str, commit: &str, path: &str) -> Result<Vec<u8>> {
    let remote = run.remote(library);
    let (_, item) = remote.files(commit)?.into_iter().find(|(p, _)| p == path).ok_or_else(|| Error::NotFound(format!("{path} at {commit}")))?;
    remote.blob(&item.sha)
}

/// `dest` is new or an empty folder.
pub fn empty_dest(dest: &Path) -> Result<()> {
    match crate::vfs::read_dir(dest) {
        Ok(mut rd) => if rd.next().is_some() { return Err(Error::Local(format!("{} is not empty", dest.display()))) },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => crate::vfs::create_dir_all(dest).map_err(|e| local(dest, e))?,
        Err(e) => return Err(local(dest, e)),
    }
    Ok(())
}

#[cfg(test)]
#[path = "local_tests.rs"]
mod tests;
