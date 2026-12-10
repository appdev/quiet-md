//! Quiet account views kept as component-gallery samples.

pub mod ui;

/// Who vouches for the person when signing in: Google, Apple, or a code sent to their email
/// (asked for and typed in the app, `ui::email`; the web client's own pages on app.quiet.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider { Google, Apple, Email }

impl Provider {
    pub fn parse(s: &str) -> Option<Provider> { match s { "google" => Some(Provider::Google), "apple" => Some(Provider::Apple), "email" => Some(Provider::Email), _ => None } }
}

use fdl_core::remote::cloud::api::{FileVersion, Library, Usage};
use fdl_core::remote::cloud::status::*;
use gpui::{App, Global, Task};
use std::path::PathBuf;

/// Which side a conflict bar's button keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Keep { Mine, Theirs, Both }

pub struct Cloud {
    status: CloudStatus,
}

impl Global for Cloud {}

pub fn init(cx: &mut App) {
    cx.set_global(Cloud { status: CloudStatus::default() });
}

pub const fn sync_first() -> bool { false }
pub const fn web_client() -> bool { false }

// The interface (src/cloud/ui, its own line of work) is what calls most of these.
#[allow(dead_code)]
impl Cloud {
    pub fn status(cx: &App) -> &CloudStatus { &cx.global::<Cloud>().status }

    /// The folder's sync, if sync is on for it.
    pub fn folder<'a>(key: &str, cx: &'a App) -> Option<&'a FolderSync> { Self::status(cx).folders.iter().find(|f| f.key == key && f.library.is_some()) }

    // The legacy views are read-only. Gallery buttons use their own preview handler.
    pub fn sign_in(_: &mut App) {}
    pub fn sign_in_apple(_: &mut App) {}
    pub fn sign_in_with(_: Provider, _: &mut App) {}
    pub fn add_sign_in(_: Provider, _: &mut App) {}
    pub fn cancel_add(_: &mut App) {}
    pub fn remove_sign_in(_: &str, _: &mut App) {}
    pub fn email_send(_: String, _: &mut App) -> Task<Result<u64, String>> { Task::ready(Err("unavailable".into())) }
    pub fn email_verify(_: String, _: String, _: bool, _: &mut App) -> Task<Result<(), String>> { Task::ready(Err("unavailable".into())) }
    pub fn ready(_: &App) -> bool { true }
    pub fn sign_in_error(_: &App) -> Option<String> { None }
    pub fn cancel_sign_in(_: &mut App) {}
    pub fn sign_out(_: &mut App) {}
    pub fn sign_out_everywhere(_: &mut App) {}
    pub fn export_unsynced(_: &mut App) {}
    pub fn forget_browser(_: &mut App) {}
    pub fn revoke_session(_: &str, _: &mut App) {}
    pub fn set_folder(_: &str, _: bool, _: &mut App) {}
    pub fn join(_: &str, _: &str, _: &mut App) {}
    pub fn sync_now(_: Option<&str>, _: &mut App) {}
    pub fn pause(_: &str, _: bool, _: &mut App) {}
    pub fn download(_: &str, _: PathBuf, _: &mut App) {}
    pub fn restore(_: &str, _: &mut App) {}
    pub fn start_export(_: bool, _: &mut App) {}
    pub fn download_export(_: &str, _: &mut App) {}
    pub fn delete_account(_: &mut App) {}
    pub fn load_space(_: &mut App) {}
    pub fn clear_history(_: &str, _: &mut App) {}
    pub fn purge_library(_: &str, _: &mut App) {}
    pub fn merge_first(_: &str, _: &mut App) {}
    pub fn moved(_: &str, _: &std::path::Path, _: &mut App) {}
    pub fn focused(_: &mut App) {}
    pub fn history(_: &str, _: &str, _: &mut App) -> Task<anyhow::Result<Vec<FileVersion>>> { Task::ready(Ok(vec![])) }
    pub fn version(_: &str, _: &str, _: &mut App) -> Task<anyhow::Result<Vec<u8>>> { Task::ready(Ok(vec![])) }
    pub fn version_at(_: &str, _: &str, _: &str, _: &mut App) -> Task<anyhow::Result<Vec<u8>>> { Task::ready(Ok(vec![])) }

    /// Sample state for the component gallery.
    pub fn sample(state: &str) -> CloudStatus { fake_status(state) }
}

fn fake_status(state: &str) -> CloudStatus {
    let account = AccountState::SignedIn { email: "han.meimei@example.com".into(), name: "Han Meimei".into(), picture: None };
    let usage = Some(Usage { current: 312 << 20, history: 41 << 20, quota: 2 << 30 });
    let folder = |key: &str, name: &str, state: SyncState, on: bool| FolderSync { key: key.into(), name: name.into(), library: on.then(|| format!("lib-{key}")), state, conflicts: 0 };
    let now = fdl_core::remote::cloud::now();
    let device = |id: &str, kind: &str, name: &str, version: &str, last_seen: u64, current: bool| fdl_core::remote::cloud::api::Session { id: id.into(), kind: kind.into(), device_name: name.into(), platform: String::new(), app_version: version.into(), created: last_seen, last_seen, current };
    let elsewhere = vec![Library { id: "lib-x".into(), name: "Work".into(), format: 6, head: None, created: now, updated: now - 3_600_000, bytes: 120 << 20, files: 860 }];
    match state {
        "signed-out" => CloudStatus::default(),
        "closed-beta" => CloudStatus { sign_in_error: Some(fdl_core::remote::cloud::api::CLOSED_BETA.into()), ..Default::default() },
        "signing-in" => CloudStatus { account: AccountState::SigningIn, ..Default::default() },
        "syncing" => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Syncing { phase: Phase::FirstUpload, done: 312, total: 2048, bytes: None }, true),
            folder("k2", "Notes", SyncState::Synced { at: now - 120_000 }, true),
        ], elsewhere,
            export: Some(fdl_core::remote::cloud::api::Export { id: "x2".into(), status: "running".into(), history: true, created: now - 20_000, ready: None, expires: None, bytes: 0, files: 0, url: None }),
            ..Default::default() },
        "attention" => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Attention(Reason::TooLarge { files: vec![("videos/demo.mov".into(), 3 << 30)] }), true),
            folder("k2", "Notes", SyncState::Attention(Reason::FirstChoice), true),
            folder("k3", "Archive", SyncState::Off, false),
        ], elsewhere, ..Default::default() },
        "offline" => CloudStatus { account, usage, folders: vec![folder("k1", "Quiet.md", SyncState::Offline, true)], elsewhere: vec![], ..Default::default() },
        "full" => {
            // 管理空间 open: a folder whose deleted pages left their pictures behind, and one removed from the cloud
            use fdl_core::remote::cloud::api::{Amount, Kept, Kinds, LibrarySpace, Sized, Space};
            let am = |mb: u64, files: u64| Amount { bytes: mb << 20, files };
            let notes = LibrarySpace { id: "lib-k1".into(), name: "Quiet.md".into(), deleted: None, current: am(1900, 1331),
                kinds: Kinds { documents: am(1, 8), attachments: am(1897, 655), trash: am(2, 602), other: Amount { bytes: 40 << 10, files: 66 } },
                history: am(148, 37),
                largest: vec![Sized { path: ".assets/旅行视频.mov".into(), size: 210 << 20 }, Sized { path: ".assets/IMG_2041.HEIC".into(), size: 18 << 20 }, Sized { path: ".assets/扫描件.pdf".into(), size: 12 << 20 }],
                largest_history: vec![Kept { path: ".assets/旧封面.png".into(), bytes: 96 << 20, versions: 1, deleted: true }, Kept { path: "周报.md".into(), bytes: 2 << 20, versions: 14, deleted: false }] };
            let old = LibrarySpace { id: "lib-old".into(), name: "Old drafts".into(), deleted: Some(now - 2 * 86_400_000), current: am(3, 214), ..Default::default() };
            let usage = Usage { current: 1900 << 20, history: 148 << 20, quota: 2 << 30 };
            CloudStatus { account, usage: Some(usage), folders: vec![folder("k1", "Quiet.md", SyncState::Attention(Reason::QuotaFull), true)], elsewhere: vec![],
                space: Some(SpaceView { space: Some(Space { usage, libraries: vec![notes], deleted: vec![old] }), busy: None }), ..Default::default() }
        }
        _ => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Synced { at: now - 120_000 }, true),
            folder("k2", "Notes", SyncState::Off, false),
        ], elsewhere, devices: vec![
            device("d1", "app", "Han’s MacBook Pro", "0.2.1", now - 60_000, true),
            device("d2", "app", "Office PC", "0.2.1", now - 26 * 3_600_000, false),
            device("d3", "web", "Chrome on macOS", "", now - 3 * 86_400_000, false),
        ],
            deleted: vec![fdl_core::remote::cloud::api::DeletedLibrary {
                library: Library { id: "lib-old".into(), name: "Old drafts".into(), format: 6, head: None, created: now - 90 * 86_400_000, updated: now - 3 * 86_400_000, bytes: 3 << 20, files: 214 },
                deleted: now - 2 * 86_400_000, purge_at: now + 28 * 86_400_000 }],
            export: Some(fdl_core::remote::cloud::api::Export { id: "x1".into(), status: "ready".into(), history: false, created: now - 600_000, ready: Some(now - 300_000), expires: Some(now + 86_400_000 - 300_000), bytes: 48 << 20, files: 2310, url: None }),
            sign_ins: vec![fdl_core::remote::cloud::api::SignInMethod { provider: "google".into(), email: "han.meimei@example.com".into() }], ..Default::default() },
    }
}

/// Where a cloud folder named `name` goes by default: 文稿/<name>, or `<name> (2)`… when that is taken.
/// A folder of that name holding only the guides as seeded (`guides::pristine`), synced with
/// nothing, is not taken where it can be put away to be had back (`guides::put_away`): it makes way
/// for the cloud folder (a phone an older build gave a 「Quiet Notes」 of guides showed the
/// account's 「Quiet Notes」 as 「Quiet Notes (2)」).
pub(crate) fn default_place(name: &str, cx: &App) -> PathBuf {
    let docs = dirs::document_dir().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))).unwrap_or_default();
    let clean: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    let clean = if clean.trim().is_empty() { "Quiet".to_string() } else { clean.trim().to_string() };
    let first = docs.join(&clean);
    let synced = |p: &std::path::Path| {
        let store = cx.global::<crate::shared_store::SharedStore>();
        Cloud::status(cx).folders.iter().any(|f| f.library.is_some() && store.top_keys_dirs().iter().any(|(k, d)| *k == f.key && d == p))
    };
    if first.is_dir() && !synced(&first) && crate::guides::pristine(&first) {
        match crate::guides::put_away(&first) {
            Ok(()) => return first,
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {}
            Err(e) => crate::logging::write(&format!("cloud: {}: {e}", first.display())),
        }
    }
    (1..).map(|n| docs.join(if n == 1 { clean.clone() } else { format!("{clean} ({n})") }))
        .find(|p| !p.exists() || std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_none())).unwrap()
}
