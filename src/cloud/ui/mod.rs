//! Cloud sync's interface (docs/design/cloud-sync.md §0.1, §7): Settings › Sync ([`page`]), the
//! sidebar's status icons and their explanations ([`sidebar`]), a top-level folder's three menu
//! entries, the conflict bar over a document's blocks ([`conflict`]) and cloud versions in the
//! version drawer (`history.rs`).
//!
//! The pieces are built from plain data ([`CloudStatus`] and friends) and report what the person
//! asked for as an [`Act`] through a handler, so the 组件库 panel draws every state from made-up
//! data and the app routes the acts to [`super::Cloud`] and the window ([`Workspace::cloud_act`]).
//! Words follow §0.3: nothing about commits, pushes, branches or device ids — folders, this
//! computer, the cloud.

pub mod conflict;
pub mod email;
pub mod mobile;
pub mod page;
pub mod sidebar;

use super::Cloud;
use crate::app::Workspace;
use crate::settings::tr;
use fdl_core::remote::cloud::status::*;
use gpui::*;
use std::path::PathBuf;
use std::rc::Rc;

/// What the person asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    SignIn,
    SignInApple,
    /// A code sent to the email (the app's dialog; app.quiet.md's page on the web).
    SignInEmail,
    /// Sign in again after the session ran out, the way the account signed in (Google when unknown).
    SignInAgain,
    /// Add a way to sign in to the account (`google`, `apple`, `email`): its page, sheet or dialog, then the service.
    AddSignIn(String),
    /// Stop waiting for the one being added.
    CancelAdd,
    /// Take a way to sign in away (never the last).
    RemoveSignIn(String),
    CancelSignIn,
    SignOut,
    /// Every device of the account, this one too.
    SignOutEverywhere,
    /// Another device (its session id).
    SignOutDevice(String),
    /// Settings › Sync, where the account's space is (from a folder's full-space message).
    ManageAccount,
    /// 管理空间: where the account's space goes, by folder.
    ManageSpace,
    /// Ask, then clear a cloud folder's version history (library id, name, the bytes it holds).
    ClearHistory(String, String, u64),
    /// Ask, then delete a folder removed from the cloud for good (library id, name).
    PurgeLibrary(String, String),
    /// Ask, then empty a top-level folder's 回收站 (key, name); its unused assets are checked after.
    EmptyTrashOf(String, String),
    /// A top-level folder's 检查未使用资源 (key).
    CheckUnused(String),
    /// Bring back a folder removed from the cloud (library id).
    Restore(String),
    /// Pack every folder in the cloud into a zip (true: with version history).
    StartExport(bool),
    /// Download a ready export (its id).
    DownloadExport(String),
    /// Ask, then delete the account and everything in the cloud.
    DeleteAccount,
    /// Sync on or off for a top-level folder (key).
    Toggle(String, bool),
    /// A library from the cloud into a new folder here (library id, its name): pick where.
    /// Pick where, then bring the cloud folder here (a folder that also has files of its own).
    Download(String, String),
    /// Bring the cloud folder here, in 文稿, in one click.
    SyncHere(String, String),
    /// A phone's folder that no longer syncs (key, name): off the list, its files stay in the Files app.
    RemoveHere(String, String),
    /// Pause (true) or resume a first upload or download.
    Pause(String, bool),
    SyncNow(String),
    /// First sync with files on both sides: put the two together.
    Merge(String),
    /// A file in a top-level folder (key, path in it) shown in the file manager.
    Reveal(String, String),
    /// Get the new version of Quiet.
    Update,
    /// Sync with QingYu Cloud (vault-v2 E2EE).
    #[cfg(not(target_family = "wasm"))]
    #[cfg_attr(mobile, allow(dead_code))]
    UseQingYu,
    #[cfg(not(target_family = "wasm"))]
    #[cfg_attr(mobile, allow(dead_code))]
    UseS3,
}

/// Where a piece sends its acts.
pub type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// A click handler that sends `act`.
pub fn send<E>(on: &OnAct, act: Act) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    let on = on.clone();
    move |_, window, cx| on(act.clone(), window, cx)
}

// ---- words

/// "just now", "5 minutes ago", "3 hours ago", then the day and time (milliseconds since 1970).
pub fn ago(ms: u64) -> String {
    let secs = ms / 1000;
    let ago = crate::time::now().saturating_sub(secs);
    match ago {
        0..60 => tr("刚刚", "just now").to_string(),
        60..3600 => crate::localized_count!(ago / 60, "{} 分钟前", "{} minute ago", "{} minutes ago", ago / 60),
        3600..86_400 => crate::localized_count!(ago / 3600, "{} 小时前", "{} hour ago", "{} hours ago", ago / 3600),
        _ => crate::ui::format_time(secs),
    }
}

/// A size as people read it: "312 MB", "1.9 GB" (decimal units below a GB are whole).
pub fn size(n: u64) -> String {
    const K: f64 = 1024.;
    let f = n as f64;
    if f < K * K { format!("{:.0} KB", (f / K).max(if n > 0 { 1. } else { 0. })) }
    else if f < K * K * K { format!("{:.0} MB", f / K / K) }
    else { let g = f / K / K / K; if (g - g.round()).abs() < 0.05 { format!("{:.0} GB", g) } else { format!("{:.1} GB", g) } }
}

fn count(n: u64) -> String { crate::loading::grouped(n as usize) }

/// The line under a folder's name: where its sync stands.
pub fn state_line(f: &FolderSync) -> String {
    let base = match &f.state {
        SyncState::Off => tr("只在这台电脑上", "Only on this computer").to_string(),
        SyncState::Synced { at } => crate::localized_format!("已同步 · {}", "Synced · {}", ago(*at)),
        SyncState::Syncing { phase: Phase::Checking, .. } => tr("正在检查…", "Checking…").to_string(),
        // Changes seen, how many not yet counted: no "0 of 0".
        SyncState::Syncing { phase: Phase::Uploading | Phase::FirstUpload, total: 0, bytes: None, .. } => tr("正在上传…", "Uploading…").to_string(),
        SyncState::Syncing { phase, done, total, bytes } => {
            let up = matches!(phase, Phase::Uploading | Phase::FirstUpload);
            // A first upload or download counts files, and says how far by bytes (the bar's);
            // a download of one large file counts bytes.
            let first = matches!(phase, Phase::FirstUpload | Phase::FirstDownload);
            let (a, b) = match bytes { Some((a, b)) if !up && !first => (size(*a), size(*b)), _ => (count(*done), count(*total)) };
            let line = if up { crate::localized_format!("正在上传 {} / {}", "Uploading {} of {}", a, b) } else { crate::localized_format!("正在下载 {} / {}", "Downloading {} of {}", a, b) };
            match bytes { Some((a, b)) if first && *b > 0 => format!("{line} · {}%", (*a as u128 * 100 / *b as u128).min(99)), _ => line }
        }
        // no network, or the service's own trouble (a 5xx): either way it passes and sync goes on
        SyncState::Offline => tr("暂时连不上云端 · 改动稍后自动补传", "Can’t reach the cloud right now · changes upload automatically").to_string(),
        SyncState::Paused { done, total } => crate::localized_format!("已暂停 · {} / {}", "Paused · {} of {}", count(*done), count(*total)),
        SyncState::Attention(_) => tr("需要处理", "Needs attention").to_string(),
    };
    if f.conflicts > 0 && matches!(f.state, SyncState::Synced { .. }) {
        format!("{base} · {}", crate::localized_count!(f.conflicts, "{} 处改动待确认", "{} edit to review", "{} edits to review", f.conflicts))
    } else { base }
}

/// The share of a first upload or download done, while one runs (None otherwise).
pub fn progress(state: &SyncState) -> Option<f32> {
    match state {
        SyncState::Syncing { phase: Phase::FirstUpload | Phase::FirstDownload, done, total, bytes } => Some(match bytes { Some((a, b)) => *a as f32 / (*b).max(1) as f32, None => *done as f32 / (*total).max(1) as f32 }),
        SyncState::Paused { done, total } => Some(*done as f32 / (*total).max(1) as f32),
        _ => None,
    }
}

/// A button under a sentence: its words, what it does, whether it is the one to press.
pub struct Fix { pub label: String, pub act: Act, pub primary: bool }

fn fix(label: &str, act: Act, primary: bool) -> Fix { Fix { label: label.to_string(), act, primary } }

/// The file named in a path, for a sentence.
fn file_name(p: &str) -> &str { p.rsplit(['/', '\\']).next().unwrap_or(p) }

/// Why a folder needs the person, in one plain sentence, and what to do about it (`quota`: the
/// account's space, for the full-space sentence).
pub fn reason(f: &FolderSync, r: &Reason, quota: Option<u64>) -> (String, Vec<Fix>) {
    let key = f.key.clone();
    let again = || fix(tr("再试一次", "Try again"), Act::SyncNow(key.clone()), false);
    match r {
        Reason::QuotaFull => (
            crate::localized_format!("云空间已满（{}），新改动只保存在这台电脑上。", "Cloud storage is full ({}). New changes are kept on this computer only.", size(quota.unwrap_or(2 << 30))),
            vec![fix(tr("管理空间…", "Manage storage…"), Act::ManageAccount, true)],
        ),
        Reason::TooLarge { files } => (
            match files.as_slice() {
                [(p, _)] => crate::localized_format!("「{}」超过 1 GB，没有上传；其他文件照常同步。", "“{}” is larger than 1 GB and isn’t uploaded; everything else syncs.", file_name(p)),
                _ => crate::localized_count!(files.len(), "{} 个文件超过 1 GB，没有上传；其他文件照常同步。", "{} file is larger than 1 GB and isn’t uploaded; everything else syncs.", "{} files are larger than 1 GB and aren’t uploaded; everything else syncs.", files.len()),
            },
            files.first().filter(|_| crate::local_folders::can_reveal()).map(|(p, _)| fix(crate::local_folders::show_in_files(), Act::Reveal(key.clone(), p.clone()), false)).into_iter().collect(),
        ),
        Reason::BadNames { files } => (
            match files.as_slice() {
                [p] => crate::localized_format!("「{}」的名字在这台电脑上不能用，没有下载。在另一台电脑上给它改个名字就好。", "“{}” has a name this computer can’t use, so it wasn’t downloaded. Rename it on the other computer.", file_name(p)),
                _ => crate::localized_count!(files.len(), "{} 个文件的名字在这台电脑上不能用，没有下载。在另一台电脑上给它们改个名字就好。", "{} file has a name this computer can’t use, so it wasn’t downloaded. Rename it on the other computer.", "{} files have names this computer can’t use, so they weren’t downloaded. Rename them on the other computer.", files.len()),
            },
            vec![again()],
        ),
        Reason::SignIn => (
            tr("登录已过期。改动先保存在这台电脑上，重新登录后自动补传。", "Your sign-in has expired. Changes stay on this computer and upload once you sign in again.").to_string(),
            vec![fix(tr("重新登录", "Sign in again"), Act::SignIn, true)],
        ),
        Reason::Upgrade => (tr("请更新 Quiet 以继续同步。", "Update Quiet to keep syncing.").to_string(), vec![fix(tr("更新", "Update"), Act::Update, true)]),
        Reason::FirstChoice => (
            tr("这个文件夹和云端的同名文件夹里都有文件。可以把两边合到一起，也可以把云端的下载到一个新文件夹。", "This folder and the one in the cloud with the same name both have files. Put them together, or download the cloud one into a new folder.").to_string(),
            vec![fix(tr("合到一起", "Put them together"), Act::Merge(key.clone()), true),
                fix(tr("下载到新文件夹…", "Download into a new folder…"), Act::Download(f.library.clone().unwrap_or_default(), f.name.clone()), false)],
        ),
        // A phone: the device's copy is all there is of it here; upload it again, restore it, or take it off.
        Reason::LibraryGone if super::sync_first() => (
            tr("这个文件夹已在别的设备上从云端删除，不再同步。这台设备上的副本还在，30 天内也可以从云端找回。", "This folder was removed from the cloud on another device and no longer syncs. The copy on this device is still here, and it can be restored from the cloud for 30 days.").to_string(),
            vec![fix(tr("重新上传", "Upload again"), Act::Toggle(key.clone(), true), true), fix(tr("找回", "Restore"), Act::Restore(f.library.clone().unwrap_or_default()), false), fix(tr("移除", "Remove"), Act::RemoveHere(key.clone(), f.name.clone()), false)],
        ),
        Reason::LocalOnly => (
            tr("这个文件夹只在这台设备上，没有同步。上传到云端后，它会出现在你的所有设备上。", "This folder is only on this device and doesn’t sync. Upload it to the cloud and it’s on all your devices.").to_string(),
            vec![fix(tr("上传到云端", "Upload to Cloud"), Act::Toggle(key.clone(), true), true), fix(tr("移除", "Remove"), Act::RemoveHere(key.clone(), f.name.clone()), false)],
        ),
        Reason::LibraryGone => (
            tr("这个文件夹已从云端删除，30 天内可以找回。这台电脑上的文件都还在。", "This folder was removed from the cloud and can be restored for 30 days. The files on this computer are untouched.").to_string(),
            vec![fix(tr("找回", "Restore"), Act::Restore(f.library.clone().unwrap_or_default()), true), fix(tr("重新上传", "Upload again"), Act::Toggle(key.clone(), true), false)],
        ),
        Reason::OtherSync => (
            tr("这个文件夹也在用 GitHub 同步。一个文件夹只能用一种同步方式。", "This folder also syncs with GitHub. A folder can use only one kind of sync.").to_string(),
            vec![fix(tr("停止云同步", "Stop cloud sync"), Act::Toggle(key.clone(), false), false)],
        ),
        Reason::Local { message } => (crate::localized_format!("这台电脑读写不了这个文件夹：{}", "This folder can’t be read or written on this computer: {}", message), vec![again()]),
        // the server's own words aren't for people (they go to the log); it tries again by itself
        Reason::Other { message } => { log::warn!("sync: {message}"); (tr("同步遇到问题，正在自动重试。", "Sync ran into a problem and keeps retrying on its own.").to_string(), vec![again()]) }
    }
}

/// A folder's sentence and fixes when it needs the person.
pub fn attention(f: &FolderSync, quota: Option<u64>) -> Option<(String, Vec<Fix>)> {
    match &f.state { SyncState::Attention(r) => Some(reason(f, r, quota)), _ => None }
}

/// The buttons for `fixes`, sending through `on`.
pub fn fix_buttons(id: &str, fixes: Vec<Fix>, on: &OnAct) -> Vec<AnyElement> {
    use crate::design::{Button, ButtonSize};
    fixes.into_iter().enumerate().map(|(i, f)| {
        let b = if f.primary { Button::primary(SharedString::from(format!("{id}-fix-{i}"))) } else { Button::outline(SharedString::from(format!("{id}-fix-{i}"))) };
        b.sized(ButtonSize::Sm).label(f.label).on_click(send(on, f.act)).into_any_element()
    }).collect()
}

// ---- the app's end

impl Workspace {
    /// The handler the app's pieces send to.
    pub(crate) fn cloud_on(&self, cx: &mut Context<Self>) -> OnAct {
        let me = cx.entity().downgrade();
        Rc::new(move |act, window, cx| { let _ = me.update(cx, |w, cx| w.cloud_act(act, window, cx)); })
    }

    pub(crate) fn cloud_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud_pop = None;
        self.row_menu = None;
        match act {
            Act::SignIn => Cloud::sign_in(cx),
            Act::SignInApple => Cloud::sign_in_apple(cx),
            Act::SignInEmail => if crate::cloud::web_client() { Cloud::sign_in_with(crate::cloud::Provider::Email, cx) } else { self.open_email_login(false, window, cx) },
            Act::SignInAgain => match Cloud::status(cx).sign_ins.first().map(|m| m.provider.clone()).as_deref() {
                Some("apple") => Cloud::sign_in_apple(cx),
                Some("email") => return self.cloud_act(Act::SignInEmail, window, cx),
                _ => Cloud::sign_in(cx),
            },
            Act::AddSignIn(p) if p == "email" && !crate::cloud::web_client() => self.open_email_login(true, window, cx),
            Act::AddSignIn(p) => if let Some(p) = crate::cloud::Provider::parse(&p) { Cloud::add_sign_in(p, cx) },
            Act::CancelAdd => Cloud::cancel_add(cx),
            Act::RemoveSignIn(p) => Cloud::remove_sign_in(&p, cx),
            Act::CancelSignIn => Cloud::cancel_sign_in(cx),
            Act::SignOut => Cloud::sign_out(cx),
            Act::SignOutEverywhere => Cloud::sign_out_everywhere(cx),
            Act::SignOutDevice(id) => Cloud::revoke_session(&id, cx),
            Act::ManageAccount => { self.open_settings(crate::settings::Page::Sync, cx); Cloud::load_space(cx) }
            Act::ManageSpace => Cloud::load_space(cx),
            Act::ClearHistory(lib, name, bytes) => self.confirm = Some(crate::app::Confirm::ClearHistory(lib, name, bytes)),
            Act::PurgeLibrary(lib, name) => self.confirm = Some(crate::app::Confirm::PurgeLibrary(lib, name)),
            Act::EmptyTrashOf(key, name) => {
                let n = self.trash.iter().filter(|t| self.store.trash_top(&t.id).as_deref() == Some(key.as_str())).count();
                self.confirm = Some(crate::app::Confirm::EmptyTrashOf(key, name, n))
            }
            Act::CheckUnused(key) => if let Some((_, dir)) = self.store.top_keys_dirs().into_iter().find(|(k, _)| *k == key) { self.check_unused(dir, cx) },
            // signed out, the menu's 同步到云端 leads to signing in first
            Act::Toggle(key, on) => if on && !matches!(Cloud::status(cx).account, AccountState::SignedIn { .. }) { self.open_settings(crate::settings::Page::Sync, cx) } else { Cloud::set_folder(&key, on, cx) },
            Act::SyncHere(lib, name) => {
                // the web client opens it in this browser: nowhere to put it
                let into = if crate::cloud::web_client() { PathBuf::new() } else { crate::devtools::take_pick().and_then(|p| p.into_iter().next()).unwrap_or_else(|| super::default_place(&name, cx)) };
                Cloud::download(&lib, into, cx);
            }
            Act::Download(lib, name) => {
                let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
                let docs = dirs::document_dir().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))).unwrap_or_default();
                let prompt = picked.is_none().then(|| cx.prompt_for_new_path(&docs, Some(&name)));
                cx.spawn_in(window, async move |this, cx| {
                    let into = match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked };
                    let Some(into) = into else { return };
                    let _ = this.update(cx, |_, cx| Cloud::download(&lib, into, cx));
                }).detach();
            }
            Act::Restore(lib) => Cloud::restore(&lib, cx),
            Act::StartExport(history) => Cloud::start_export(history, cx),
            Act::DownloadExport(id) => Cloud::download_export(&id, cx),
            Act::DeleteAccount => if let AccountState::SignedIn { email, .. } = &Cloud::status(cx).account { self.confirm = Some(crate::app::Confirm::DeleteAccount(email.clone())) },
            Act::RemoveHere(key, name) => self.confirm = Some(crate::app::Confirm::RemoveFolder(key, name)),
            Act::Pause(key, paused) => Cloud::pause(&key, paused, cx),
            #[cfg(not(target_family = "wasm"))]
            Act::UseQingYu => { self.qingyu.tab = Some(crate::qingyu::ui::SyncTab::QingYu); cx.notify(); }
            #[cfg(not(target_family = "wasm"))]
            Act::UseS3 => self.open_s3_tab(cx),
            Act::SyncNow(key) => Cloud::sync_now(Some(&key), cx),
            Act::Merge(key) => Cloud::merge_first(&key, cx),
            Act::Reveal(key, path) => {
                if let Some((_, dir)) = self.store.top_keys_dirs().into_iter().find(|(k, _)| *k == key) {
                    let p = dir.join(&path);
                    if crate::devtools::scripted() { eprintln!("devtools: reveal {}", p.display()) } else { cx.reveal_path(if p.exists() { &p } else { &dir }); }
                }
            }
            Act::Update => {
                use crate::update::State;
                match crate::update::state(cx) {
                    State::Ready(..) => crate::update::install(cx),
                    State::Available(_) => crate::update::download(cx),
                    State::Downloading(_) | State::Installing(_) | State::Checking => {}
                    _ => crate::update::check(true, cx),
                }
                self.open_settings(crate::settings::Page::About, cx);
            }
        }
        cx.notify();
    }
}
