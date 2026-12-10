//! 自动更新. A copy installed from a release package reads
//! `https://download.qynotes.com/quiet-md/latest/update-<platform>.json` (written last by
//! scripts/publish-downloads.sh) 10s after launch and every 12h while
//! 自动检查更新 is on; 检查更新… asks at once. A newer version downloads in the
//! background without a word (no progress, no toast): the package is fetched
//! with `curl`, its minisign signature checked against packaging/update-key.pub
//! (the trusted comment must be the package's own file name, so an old signed
//! package cannot pose as a newer version), and on macOS the unpacked app must
//! also carry this copy's code signature team. Only then does the sidebar's
//! 更新 pill appear; one click quits through the usual save path and a detached
//! helper waits for this process to exit, then swaps the bundle (macOS) or runs
//! the Inno installer silently (Windows), or replaces the AppImage (Linux), then
//! restarts.
//!
//! Staging (`updates/<version>/`): the verified package and its manifest stay
//! across launches, so a later launch shows the pill at once, even offline,
//! and nothing downloads twice; a launch removes versions it no longer needs.
//! A failed download stays quiet and is tried again later ([`backoff`]); a
//! package that fails verification is deleted. The automatic check skips a
//! metered or offline connection (`network`). With 自动检查更新 off, 检查更新…
//! does the same once: download quietly, then the pill.
//!
//! The manifest itself is not signed, so what it may say is narrowed (#41): the
//! package must come from download.qynotes.com/quiet-md over HTTPS, and
//! its signature's trusted comment must name that package, version and all.
//!
//! 强制更新 (docs/UPDATES.md): `latest/policy.json`, signed with the same key,
//! may say this version is too old (`min_version`, per platform if need be).
//! It is read at launch and hourly whether or not 自动检查更新 is on; when it
//! applies, the newest package downloads at once (same verification) and a
//! dialog that cannot be dismissed offers 立即重启更新. Until the package is
//! there (offline, a failed download) only a banner shows and the notes stay
//! usable; it retries every few minutes. A policy that fails verification,
//! asks for no newer version, or names a version the manifest does not offer
//! yet forces nothing. Copies before this one never read the file.
//!
//! `QUIET_MD_UPDATE_URL` points the check at another folder (testing; it also
//! enables the check in unsigned builds, and allows http and any host). The public key can be replaced at
//! build time with `QUIET_MD_UPDATE_PUBKEY`.

use gpui::{prelude::FluentBuilder, *};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const BASE: &str = "https://download.qynotes.com/quiet-md/latest";
/// Where every package lives (`v<version>/<name>`); a manifest naming any
/// other host is refused.
const PACKAGES: &str = "https://download.qynotes.com/quiet-md/";
const KEY: &str = match option_env!("QUIET_MD_UPDATE_PUBKEY") { Some(k) => k, None => include_str!("../packaging/update-key.pub") };

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    pub size: u64,
    /// The `.minisig` file's text.
    pub signature: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    /// This copy cannot update itself (a development build, an unsigned app, another platform).
    Unsupported,
    Checking,
    Current,
    /// On offer, not fetched: only a required update's banner passes through here.
    Available(Manifest),
    /// Fetched in the background; only 关于 and a required update's banner say so.
    Downloading(Manifest),
    /// Verified package: the new `.app`, Windows installer, or Linux AppImage.
    Ready(Manifest, PathBuf),
    /// The helper waits for this process to exit (a failed save may have kept it open).
    Installing(Manifest),
    Failed(String),
}

/// `last`: when the latest automatic check started; `next`: when the next is
/// due (12h on, sooner after `failures` in a row: [`backoff`]); `busy`: a
/// package is being fetched (behind a staged one, too). `forced`: what the
/// signed policy requires of this copy; `policy_last` / `policy_busy`: its check.
pub struct Updater { pub state: State, last: Option<web_time::Instant>, next: Option<web_time::Instant>, failures: u32, busy: bool, forced: Option<Forced>, policy_last: Option<web_time::Instant>, policy_busy: bool }
impl Global for Updater {}

pub fn state(cx: &App) -> State { cx.try_global::<Updater>().map_or(State::Idle, |u| u.state.clone()) }

fn set(state: State, cx: &mut App) {
    cx.global_mut::<Updater>().state = state;
    cx.refresh_windows();
}

/// How often the automatic check runs.
const EVERY: Duration = Duration::from_secs(12 * 3600);
const LOOK_EVERY: Duration = Duration::from_secs(300);

/// The wait before trying again after `failures` failed checks or downloads
/// in a row: 10 minutes, then longer, at most the usual 12h.
fn backoff(failures: u32) -> Duration {
    const STEPS: [u64; 5] = [10, 30, 60, 180, 720];
    Duration::from_secs(60 * STEPS[(failures.max(1) as usize - 1).min(STEPS.len() - 1)])
}

/// Starts the periodic check, and shows a package an earlier launch staged.
pub fn init(cx: &mut App) {
    cx.set_global(Updater { state: State::Idle, last: None, next: None, failures: 0, busy: false, forced: None, policy_last: None, policy_busy: false });
    let staged = cx.background_executor().spawn(async { if !supported() { return None } tidy(); staged() });
    cx.spawn(async move |cx| {
        let Some((m, path)) = staged.await else { return };
        cx.update(|cx| if matches!(state(cx), State::Idle | State::Current) && !cx.global::<Updater>().busy { set(State::Ready(m, path), cx) });
    }).detach();
    // #497: both are due every ten minutes at the soonest (`backoff`, POLICY_RETRY), so a look every
    // five is enough; coming forward also looks (`check_if_stale`).
    cx.spawn(async |cx| {
        cx.background_executor().timer(Duration::from_secs(10)).await;
        loop {
            cx.update(|cx| if crate::settings::prefs().auto_update && due(cx) { check(false, cx) });
            cx.background_executor().timer(LOOK_EVERY).await;
        }
    }).detach();
    #[cfg(target_os = "macos")]
    cx.background_executor().spawn(async { tidy_renamed() }).detach();
    // The policy, regardless of 自动检查更新: soon after launch, then whenever it is due.
    cx.spawn(async |cx| {
        cx.background_executor().timer(Duration::from_secs(3)).await;
        loop {
            cx.update(|cx| if policy_due(cx) { check_policy(cx) });
            cx.background_executor().timer(LOOK_EVERY).await;
        }
    }).detach();
}

fn due(cx: &App) -> bool {
    let u = cx.global::<Updater>();
    !u.busy && u.next.is_none_or(|t| web_time::Instant::now() >= t)
}

/// A window came to the front: check again if the last check is over an
/// hour old, so a copy left open learns of a release within hours, not 12.
/// Not while failures back off: the timer has those.
pub fn check_if_stale(cx: &mut App) {
    let Some(u) = cx.try_global::<Updater>() else { return };
    // Before the first check (10s after launch) the timer has it.
    if !crate::settings::prefs().auto_update || u.busy || u.failures > 0 || u.last.is_none_or(|t| t.elapsed() < Duration::from_secs(3600)) { return }
    check(false, cx);
}

/// Asks the server for the newest version and fetches it in the background.
/// `manual` (检查更新…) also reports failures and an up-to-date copy and goes
/// ahead on a metered connection; the automatic check says nothing at all.
pub fn check(manual: bool, cx: &mut App) {
    match state(cx) {
        State::Checking | State::Downloading(_) | State::Installing(_) => return,
        // A staged package waits for its pill; the automatic check still looks for a newer one.
        State::Ready(..) if manual => return,
        State::Unsupported if !manual => return,
        _ => {}
    }
    if cx.global::<Updater>().busy { return }
    let now = web_time::Instant::now();
    if manual { set(State::Checking, cx); } else { let u = cx.global_mut::<Updater>(); u.last = Some(now); u.next = Some(now + EVERY); }
    let task = cx.background_executor().spawn(async move {
        // Offline or metered: no request at all, and no failure counted.
        let net = if manual { network::Net::Free } else { network::state() };
        if net != network::Net::Free { return Ok(Err(net)) }
        fetch_manifest().map(Ok)
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(Ok(Some(m))) => fetch(m, manual, cx),
            Ok(Ok(None)) => {
                { let u = cx.global_mut::<Updater>(); u.failures = 0; u.next = Some(web_time::Instant::now() + EVERY); }
                if !matches!(state(cx), State::Ready(..)) { set(State::Current, cx) }
            }
            Ok(Err(net)) => {
                crate::logging::write(&format!("update check skipped: {net:?} connection"));
                cx.global_mut::<Updater>().next = Some(web_time::Instant::now() + if net == network::Net::Metered { Duration::from_secs(3600) } else { Duration::from_secs(600) });
            }
            Err(Error::Unsupported) => set(State::Unsupported, cx),
            Err(Error::Failed(e)) => {
                crate::logging::write(&format!("update check failed: {e}"));
                failed(cx);
                if manual { set(State::Failed(e), cx) }
            }
        });
    }).detach();
}

/// One more failure in a row: the next automatic try waits longer.
fn failed(cx: &mut App) {
    let u = cx.global_mut::<Updater>();
    u.failures += 1;
    u.next = Some(web_time::Instant::now() + backoff(u.failures));
}

/// How much of `m` has arrived, 0–1, read off the partial file.
pub fn progress(m: &Manifest) -> f32 {
    let Some(platform) = platform() else { return 0. };
    let part = updates_dir().join(&m.version).join(part_name(&package_name(&m.version, platform)));
    let got = std::fs::metadata(part).map_or(0, |d| d.len());
    if m.size == 0 { 0. } else { (got as f32 / m.size as f32).clamp(0., 1.) }
}

/// Downloads and verifies the version on offer (关于's 下载更新, a required update).
pub fn download(cx: &mut App) {
    let State::Available(m) = state(cx) else { return };
    fetch(m, true, cx);
}

/// Fetches and stages `m` unless a package as new is staged already. Behind a
/// staged package the pill stays until the newer one is ready. `manual`: a
/// failure is reported, and the progress (关于, the banner) redrawn.
fn fetch(m: Manifest, manual: bool, cx: &mut App) {
    if let State::Ready(r, _) = state(cx) && !newer(&m.version, &r.version) { return }
    if cx.global::<Updater>().busy { return }
    cx.global_mut::<Updater>().busy = true;
    if !matches!(state(cx), State::Ready(..)) { set(State::Downloading(m.clone()), cx) }
    // Redraw the progress (read off the partial file) while the download runs.
    if manual {
        cx.spawn(async |cx| loop {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            if !cx.update(|cx| if matches!(state(cx), State::Downloading(_)) { cx.refresh_windows(); true } else { false }) { break }
        }).detach();
    }
    let task = cx.background_executor().spawn({ let m = m.clone(); async move { fetch_package(&m) } });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            cx.global_mut::<Updater>().busy = false;
            let downloading = matches!(state(cx), State::Downloading(_));
            match result {
                Ok(path) => {
                    { let u = cx.global_mut::<Updater>(); u.failures = 0; u.next = Some(web_time::Instant::now() + EVERY); }
                    if !matches!(state(cx), State::Installing(_)) { set(State::Ready(m, path), cx) }
                }
                Err(e) => {
                    crate::logging::write(&format!("update {}: {e}", m.version));
                    failed(cx);
                    if downloading { set(if manual { State::Failed(e) } else { State::Idle }, cx) }
                }
            }
        });
    }).detach();
}

/// Hands the downloaded version to a helper that installs it once this
/// process has exited, then quits (asking first if a document did not save).
/// A failure says so in a toast with the way round it: the website.
pub fn install(cx: &mut App) {
    let State::Ready(m, path) = state(cx) else { return };
    match start_installer(&path) {
        // After the click's window update: the quit asks every window to save.
        Ok(()) => { set(State::Installing(m), cx); cx.defer(crate::app::quit); }
        // A required update keeps its package and says why in the banner
        // (the dialog would otherwise come straight back, blocking the notes).
        Err(e) if cx.global::<Updater>().forced.is_some() => {
            if let Some(f) = cx.global_mut::<Updater>().forced.as_mut() { f.error = Some(e) }
            cx.refresh_windows();
        }
        Err(e) => {
            crate::logging::write(&format!("update {} could not start: {e}", m.version));
            set(State::Failed(e.clone()), cx);
            install_failed(&e, cx);
        }
    }
}

/// Where a copy that cannot update itself gets the new version.
const WEBSITE: &str = "https://qynotes.com";

fn install_failed(e: &str, cx: &mut App) {
    use crate::settings::tr;
    let t = crate::design::Toast::new(crate::ui::ToastKind::Error, tr("无法完成更新", "Couldn't finish the update")).description(e.to_string())
        .action(tr("下载新版本", "Download"), |_, cx| { crate::editor::open_link(cx, WEBSITE); }).close_button();
    let window = cx.active_window().or_else(|| cx.windows().first().copied()).and_then(|w| w.downcast::<crate::app::Workspace>());
    if let Some(w) = window { let _ = w.update(cx, |ws, _, cx| ws.show_toast_with(t, cx)); }
}

// ---- 强制更新

/// `latest/policy.json`: the policy text exactly as signed, and the `.minisig`
/// text whose trusted comment is [`policy_comment`] of it.
#[derive(Deserialize)]
struct SignedPolicy { policy: String, signature: String }

/// What the signed text says. Unknown fields are ignored, missing ones empty,
/// so later policies can say more without breaking this reader.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// Copies older than this must update; empty: none must.
    pub min_version: String,
    /// In place of `min_version` for a platform (`macos-arm64`, `windows-x64`, …).
    pub platforms: HashMap<String, String>,
    pub message_zh: String,
    pub message_en: String,
}

/// A required update this copy has learnt of.
#[derive(Clone, Debug, PartialEq)]
pub struct Forced {
    /// The lowest acceptable version.
    pub min: String,
    message_zh: String,
    message_en: String,
    /// Why 立即重启更新 failed (a read-only Applications folder…): the banner says so.
    pub error: Option<String>,
}

impl Forced {
    /// The policy's note in the interface language (Chinese for both Chinese
    /// interfaces, English otherwise), or the other one when that is empty.
    pub fn message(&self) -> Option<&str> {
        use crate::settings::Lang;
        let zh = matches!(crate::settings::lang(), Lang::Zh | Lang::ZhTw);
        let (a, b) = if zh { (&self.message_zh, &self.message_en) } else { (&self.message_en, &self.message_zh) };
        [a, b].into_iter().map(|s| s.trim()).find(|s| !s.is_empty())
    }
}

pub fn forced(cx: &App) -> Option<Forced> { cx.try_global::<Updater>().and_then(|u| u.forced.clone()) }

/// The dialog that cannot be dismissed is up: the package is verified and
/// waits. Keys stay out of the window beneath it.
pub fn blocking(cx: &App) -> bool {
    let Some(u) = cx.try_global::<Updater>() else { return false };
    u.forced.as_ref().is_some_and(|f| f.error.is_none() && matches!(&u.state, State::Ready(m, _) if !newer(&f.min, &m.version)))
}

/// How often the policy is read: hourly, or every few minutes while a
/// required update could not be fetched yet (offline, a failed download).
const POLICY_EVERY: Duration = Duration::from_secs(3600);
const POLICY_RETRY: Duration = Duration::from_secs(600);

fn policy_due(cx: &App) -> bool {
    let Some(u) = cx.try_global::<Updater>() else { return false };
    let waiting = u.forced.is_some() && !matches!(u.state, State::Downloading(_) | State::Ready(..) | State::Installing(_));
    !u.policy_busy && u.policy_last.is_none_or(|t| t.elapsed() >= if waiting { POLICY_RETRY } else { POLICY_EVERY })
}

/// 重试 in the banner: read the policy again now.
pub fn retry_forced(cx: &mut App) {
    if let State::Ready(..) = state(cx) { return install(cx) }
    if cx.try_global::<Updater>().is_some_and(|u| !u.policy_busy) { check_policy(cx) }
}

/// What the server says this copy must do.
enum Required {
    None,
    /// Update to at least `min`; `manifest`: the newest package, when it could be read.
    Update { min: String, policy: Policy, manifest: Option<Manifest> },
}

/// Reads the policy and, when it applies, starts on the required update.
fn check_policy(cx: &mut App) {
    { let u = cx.global_mut::<Updater>(); u.policy_busy = true; u.policy_last = Some(web_time::Instant::now()); }
    let task = cx.background_executor().spawn(async { fetch_required() });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            cx.global_mut::<Updater>().policy_busy = false;
            match result {
                Ok(Required::None) => { if cx.global_mut::<Updater>().forced.take().is_some() { cx.refresh_windows(); } }
                Ok(Required::Update { min, policy, manifest }) => {
                    let error = cx.global::<Updater>().forced.as_ref().filter(|f| f.min == min).and_then(|f| f.error.clone());
                    cx.global_mut::<Updater>().forced = Some(Forced { min: min.clone(), message_zh: policy.message_zh, message_en: policy.message_en, error });
                    let start = match state(cx) {
                        State::Downloading(_) | State::Installing(_) => false,
                        // Already downloaded, unless it is a version the policy no longer accepts.
                        State::Ready(m, _) => newer(&min, &m.version),
                        _ => true,
                    };
                    if let (true, Some(m)) = (start, manifest) {
                        set(State::Available(m), cx);
                        download(cx);
                    }
                    cx.refresh_windows();
                }
                // Not this copy's business (a development build…), or offline:
                // whatever was known stays, and the next check retries.
                Err(_) => {}
            }
        });
    }).detach();
}

fn policy_comment(policy: &str) -> String {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(policy.as_bytes());
    format!("quiet-md-policy sha256:{}", hash.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// `bytes` (a `policy.json`) carry a policy signed by `key` whose trusted
/// comment names that very text by hash: a package's signature cannot pass
/// for a policy, nor a policy's for a package.
fn verify_policy(bytes: &[u8], key: &minisign_verify::PublicKey) -> Option<Policy> {
    let signed: SignedPolicy = serde_json::from_slice(bytes).ok()?;
    let sig = minisign_verify::Signature::decode(&signed.signature).ok()?;
    if sig.trusted_comment() != policy_comment(&signed.policy) || key.verify(signed.policy.as_bytes(), &sig, false).is_err() { return None }
    serde_json::from_str(&signed.policy).ok()
}

/// The version `platform` must reach when it runs `current`, if any: never
/// one that is not newer (no downgrades), never a malformed one.
fn required_version(policy: &Policy, platform: &str, current: &str) -> Option<String> {
    let min = policy.platforms.get(platform).unwrap_or(&policy.min_version).trim();
    let valid = !min.is_empty() && min.split('.').all(|p| p.parse::<u64>().is_ok());
    (valid && newer(min, current)).then(|| min.to_string())
}

/// The newest version on offer satisfies `min`; else the policy is a mistake
/// (published before the packages) and forces nothing.
fn offers(manifest: &Manifest, min: &str) -> bool { !newer(min, &manifest.version) }

/// The last policy that verified, for a launch without a connection.
fn policy_cache() -> PathBuf { updates_dir().with_file_name("policy.json") }

fn fetch_required() -> Result<Required, Error> {
    if !supported() { return Err(Error::Unsupported) }
    let platform = platform().unwrap();
    let key = public_key().ok_or(Error::Unsupported)?;
    let base = override_url().unwrap_or_else(|| BASE.into());
    let policy = match curl(&["--max-time", "20", &format!("{}/policy.json", base.trim_end_matches('/'))]) {
        Ok(bytes) => {
            let policy = verify_policy(&bytes, &key);
            if policy.is_some() && let Some(dir) = policy_cache().parent() { let _ = std::fs::create_dir_all(dir); let _ = std::fs::write(policy_cache(), &bytes); }
            else { crate::logging::write("update policy: not signed by the release key; ignored"); }
            policy
        }
        // Offline: the last policy that verified, verified again.
        Err(e) => Some(std::fs::read(policy_cache()).ok().and_then(|b| verify_policy(&b, &key)).ok_or(Error::Failed(e))?),
    };
    let Some(policy) = policy else { return Ok(Required::None) };
    let Some(min) = required_version(&policy, platform, env!("CARGO_PKG_VERSION")) else { return Ok(Required::None) };
    let manifest = match read_manifest(platform) {
        Ok(m) if !offers(&m, &min) => {
            crate::logging::write(&format!("update policy: requires {min} but the newest package is {}; nothing forced", m.version));
            return Ok(Required::None);
        }
        Ok(m) => Some(m),
        Err(_) => None,
    };
    Ok(Required::Update { min, policy, manifest })
}

/// The required update in a window: the dialog once the package is ready
/// ([`blocking`]), else a banner at the foot of the window that leaves the
/// notes usable (downloading, offline, a failed download or install).
pub fn prompt(window: &mut Window, cx: &mut Context<crate::app::Workspace>) -> Option<AnyElement> {
    use crate::{settings::tr, theme::{self, craft}, ui};
    use crate::design::{Button, ButtonSize, Dialog, Popover, color, scrim};
    let f = forced(cx)?;
    let state = state(cx);
    if blocking(cx) {
        let State::Ready(m, _) = &state else { return None };
        let body = crate::localized_format!("这个版本需要更新后才能继续使用。{} 已下载好，重启即可完成更新，打开的文档会先保存。", "This version must be updated before you continue. Version {} is downloaded; QingYu restarts to finish, and open documents are saved first.", m.version);
        let dialog = Dialog::alert("forced-update-dialog").title(tr("需要更新轻羽", "QingYu needs to update"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex().flex_col().gap(px(8.))
                .children(f.message().map(|t| div().child(ui::ui_para(t.to_string()))))
                .child(div().text_color(color::muted_foreground()).child(ui::ui_para(body))))
            .footer(div().flex().justify_end()
                .child(Button::primary("forced-update-restart").label(tr("立即重启更新", "Restart and Update")).on_click(|_, _, cx| install(cx))));
        return Some(deferred(scrim().id("forced-update-mask").occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(dialog)).with_priority(4).into_any_element());
    }
    let (text, retry): (String, bool) = match (&state, &f.error) {
        (State::Installing(_), _) => return None,
        (State::Ready(..), Some(e)) => (crate::localized_format!("无法完成必需的更新：{}", "Couldn't finish a required update: {}", e), true),
        (State::Downloading(m), _) => (crate::localized_format!("正在下载必需的更新 {}… {:.0}%", "Downloading a required update ({})… {:.0}%", m.version, progress(m) * 100.), false),
        _ => (crate::localized_format!("这个版本需要更新到 {} 或更高。暂时无法下载，联网后会自动重试。", "This version must be updated to {} or later. The download retries automatically once you're online.", f.min), true),
    };
    let width = (f32::from(window.viewport_size().width) - 32.).clamp(200., 560.);
    let card = Popover::new("forced-update-banner").w(px(width)).flex().items_start().gap(px(10.)).px(px(14.)).py(px(10.))
        .child(div().relative().mt(px(2.)).size(px(16.)).flex_none().flex().items_center().justify_center()
            .child(ui::icon("circle-filled", 16., theme::c(craft::O400)).absolute().top_0().left_0())
            .child(ui::icon("info-mark", 12., gpui::white())))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(ui::ui_para(text))
            .children(f.message().map(|t| div().text_size(px(12.)).line_height(px(18.)).text_color(color::muted_foreground()).truncate().child(t.to_string()))))
        .when(retry, |d| d.child(Button::outline("forced-update-retry").sized(ButtonSize::Tool).label(tr("重试", "Retry")).on_click(|_, _, cx| retry_forced(cx))));
    Some(deferred(div().absolute().left_0().right_0().bottom(px(16.)).flex().justify_center().child(card)).with_priority(2).into_any_element())
}

// ---- the server

enum Error { Unsupported, Failed(String) }

pub(crate) fn platform() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) { Some("macos-arm64") }
    else if cfg!(all(target_os = "macos", target_arch = "x86_64")) { Some("macos-x86_64") }
    else if cfg!(all(target_os = "windows", target_arch = "x86_64")) { Some("windows-x64") }
    else if cfg!(all(target_os = "linux", target_arch = "x86_64")) { Some("linux-x86_64") }
    else { None }
}

pub(crate) fn package_name(version: &str, platform: &str) -> String {
    if platform.starts_with("windows") { format!("quiet-md-{version}-{platform}-setup.exe") }
    else if platform == "linux-x86_64" { format!("quiet-md-{version}-x86_64.AppImage") }
    else { format!("quiet-md-{version}-{platform}.zip") }
}

/// The release self-test's local server and download folder (`selftest.rs`).
static REDIRECT: std::sync::OnceLock<(String, PathBuf)> = std::sync::OnceLock::new();
pub(crate) fn redirect(url: String, dir: PathBuf) { let _ = REDIRECT.set((url, dir)); }

fn override_url() -> Option<String> { REDIRECT.get().map(|r| r.0.clone()).or_else(|| std::env::var("QUIET_MD_UPDATE_URL").ok().filter(|u| !u.is_empty())) }

fn public_key() -> Option<minisign_verify::PublicKey> {
    minisign_verify::PublicKey::decode(KEY.trim()).ok().or_else(|| minisign_verify::PublicKey::from_base64(KEY.trim()).ok())
}

/// `a` is a later version than `b` (dotted numbers; a missing part is 0; a
/// `-rc.1` suffix comes before the release it leads up to, and two candidates
/// of the same release do not replace each other).
pub(crate) fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Option<(Vec<u64>, bool)> {
        let (numbers, suffix) = v.split_once('-').unwrap_or((v, ""));
        let numbers = numbers.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u64>>>()?;
        Some((numbers, suffix.is_empty()))
    };
    let (Some((mut a, a_released)), Some((mut b, b_released))) = (parts(a), parts(b)) else { return false };
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    (a, a_released) > (b, b_released)
}

/// This copy can replace itself: an installed, release-signed build.
fn supported() -> bool {
    if platform().is_none() || public_key().is_none() { return false }
    if override_url().is_some() { return true }
    // The bundled key belongs to the upstream release. QingYu releases provide their own key.
    if option_env!("QUIET_MD_UPDATE_PUBKEY").is_none() { return false }
    if crate::devtools::scripted() { return false }
    #[cfg(target_os = "macos")]
    { app_bundle().is_some_and(|app| team(&app).is_some()) }
    #[cfg(target_os = "windows")]
    { std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("unins000.exe").is_file())).unwrap_or(false) }
    #[cfg(target_os = "linux")]
    { appimage().is_some() }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    { false }
}

/// The newest version when it is later than this one.
fn fetch_manifest() -> Result<Option<Manifest>, Error> {
    if !supported() { return Err(Error::Unsupported) }
    let m = read_manifest(platform().unwrap()).map_err(Error::Failed)?;
    Ok(newer(&m.version, env!("CARGO_PKG_VERSION")).then_some(m))
}

/// The newest version on offer, validated, whichever it is.
fn read_manifest(platform: &str) -> Result<Manifest, String> {
    let url = format!("{}/update-{platform}.json", override_url().as_deref().unwrap_or(BASE).trim_end_matches('/'));
    // Past any cache: an older manifest would point at an older package.
    let body = curl(&[NO_CACHE, &["--max-time", "20", &url]].concat())?;
    let m: Manifest = serde_json::from_slice(&body).map_err(|e| format!("{}: {e}", crate::settings::tr("更新信息无法识别", "Unrecognised update information")))?;
    validate(&m, platform, override_url().is_some())?;
    Ok(m)
}

/// The manifest names this platform's package for its version, over HTTPS,
/// with a signature for that very file.
fn validate(m: &Manifest, platform: &str, testing: bool) -> Result<(), String> {
    let name = package_name(&m.version, platform);
    let bad = |what: &str| Err(format!("{}: {what}", crate::settings::tr("更新信息无效", "Invalid update information")));
    if m.version.split('.').any(|p| p.parse::<u64>().is_err()) { return bad("version") }
    if !(m.url.starts_with(PACKAGES) || testing) || !m.url.ends_with(&format!("/{name}")) { return bad("url") }
    if m.size == 0 || m.size > 1 << 30 { return bad("size") }
    match minisign_verify::Signature::decode(&m.signature) { Ok(sig) if sig.trusted_comment() == name => Ok(()), _ => bad("signature") }
}

/// `bytes` carry a signature by `key` whose trusted comment is the package name.
pub(crate) fn signed(bytes: &[u8], signature: &str, name: &str, key: &minisign_verify::PublicKey) -> bool {
    minisign_verify::Signature::decode(signature).is_ok_and(|sig| sig.trusted_comment() == name && key.verify(bytes, &sig, false).is_ok())
}

/// One folder for every copy (macOS, Windows and Linux alike): what one copy
/// staged, the next launch reuses. Each version in a folder of its own.
fn updates_dir() -> PathBuf {
    if let Some((_, dir)) = REDIRECT.get() { return dir.clone() }
    let base = dirs::cache_dir().unwrap_or_else(fdl_core::vfs::temp_dir);
    if cfg!(target_os = "macos") { base.join("com.s1dashu.quietmd").join("updates") }
    else { base.join("quiet.md").join("updates") }
}

/// This process's partial download: copies running side by side never write
/// into each other's.
fn part_name(name: &str) -> String { format!("{name}.part-{}", fdl_core::vfs::process_id()) }

/// The unpacked app (macOS) is this process's to move into place.
#[cfg(target_os = "macos")]
fn unpacked_name() -> String { format!("app-{}", fdl_core::vfs::process_id()) }

/// Only this user may swap the package between its check and its install.
fn private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)); }
    Ok(())
}

/// `file` is `m`'s package: its size, and its signature by `key` under `name`.
fn verified(file: &Path, m: &Manifest, name: &str, key: &minisign_verify::PublicKey) -> bool {
    std::fs::metadata(file).is_ok_and(|d| d.len() == m.size) && std::fs::read(file).is_ok_and(|b| signed(&b, &m.signature, name, key))
}

/// Downloads (unless staged already, or `download` is false), checks the
/// signature and (macOS) unpacks; the path to install. A package that fails
/// is deleted.
fn fetch_package(m: &Manifest) -> Result<PathBuf, String> { stage(m, true) }

fn stage(m: &Manifest, download: bool) -> Result<PathBuf, String> {
    let platform = platform().ok_or("platform")?;
    let name = package_name(&m.version, platform);
    let dir = updates_dir().join(&m.version);
    private_dir(&updates_dir())?;
    let failed = |what: &str| format!("{}: {what}", crate::settings::tr("更新包校验失败", "The update package failed verification"));
    let key = public_key().ok_or_else(|| failed("key"))?;
    let file = stage_package(m, &dir, &name, &key, download)?;
    let discard = || { let _ = std::fs::remove_file(&file); let _ = std::fs::remove_file(dir.join("manifest.json")); };
    #[cfg(target_os = "macos")]
    {
        let unpacked = dir.join(unpacked_name());
        let _ = std::fs::remove_dir_all(&unpacked);
        let app = (|| {
            run(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&file).arg(&unpacked)).map_err(|e| failed(&e))?;
            // Quiet.app from 0.2.1 on; the zip keeps the old quiet.md.app so 0.2.0 and earlier still update.
            let app = ["Quiet.app", "quiet.md.app"].map(|n| unpacked.join(n)).into_iter().find(|a| a.is_dir()).ok_or_else(|| failed("bundle"))?;
            run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&app)).map_err(|_| failed("codesign"))?;
            // Signed by the same team as this copy (unsigned only against unsigned, when testing).
            let mine = app_bundle().and_then(|a| team(&a));
            if team(&app) != mine || mine.is_none() && override_url().is_none() { return Err(failed("team")) }
            Ok(app)
        })();
        if app.is_err() { let _ = std::fs::remove_dir_all(&unpacked); discard(); }
        app
    }
    #[cfg(not(target_os = "macos"))]
    { let _ = discard; Ok(file) }
}

/// `m`'s package in `dir` under `name`, verified: the one there already, else
/// (when `download`) a fresh download, and the manifest beside it for later
/// launches. What fails verification is deleted.
fn stage_package(m: &Manifest, dir: &Path, name: &str, key: &minisign_verify::PublicKey, download: bool) -> Result<PathBuf, String> {
    private_dir(dir)?;
    let file = dir.join(name);
    if !verified(&file, m, name, key) {
        let _ = std::fs::remove_file(&file);
        if !download {
            let _ = std::fs::remove_file(dir.join("manifest.json"));
            return Err(format!("{}: staged", crate::settings::tr("更新包校验失败", "The update package failed verification")));
        }
        let part = dir.join(part_name(name));
        let got = download_verified(m, name, key, &part);
        if got.is_err() { let _ = std::fs::remove_file(&part); }
        got?;
        // Another copy may have staged the same package meanwhile (Windows will not rename over it).
        if let Err(e) = std::fs::rename(&part, &file) {
            let _ = std::fs::remove_file(&part);
            if !verified(&file, m, name, key) { return Err(e.to_string()) }
        }
    }
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec(m).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(file)
}

/// A package an earlier launch (or another copy) staged for a version newer
/// than this one, checked as if it had just arrived: ready to install, no
/// download, no connection needed.
fn staged() -> Option<(Manifest, PathBuf)> {
    let platform = platform()?;
    let m = newest_staged(&updates_dir(), env!("CARGO_PKG_VERSION"))?;
    validate(&m, platform, override_url().is_some()).ok()?;
    stage(&m, false).ok().map(|path| (m, path))
}

/// The newest manifest under `root` for a version later than `current`.
fn newest_staged(root: &Path, current: &str) -> Option<Manifest> {
    std::fs::read_dir(root).ok()?.flatten()
        .filter_map(|e| serde_json::from_slice::<Manifest>(&std::fs::read(e.path().join("manifest.json")).ok()?).ok().filter(|m| e.file_name() == *m.version))
        .filter(|m| newer(&m.version, current))
        .max_by(|a, b| if newer(&a.version, &b.version) { std::cmp::Ordering::Greater } else if newer(&b.version, &a.version) { std::cmp::Ordering::Less } else { std::cmp::Ordering::Equal })
}

/// At launch: only the newest version later than this one stays; in it, and
/// everywhere, what a copy no longer running left (partial downloads, an
/// unpacked app) goes. A running copy's own files stay, whatever their version.
fn tidy() { tidy_in(&updates_dir(), env!("CARGO_PKG_VERSION"), alive) }

fn tidy_in(root: &Path, current: &str, alive: impl Fn(u32) -> bool) {
    let keep = newest_staged(root, current).map(|m| m.version);
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for e in entries.flatten() {
        let path = e.path();
        // Before per-version folders (0.2.1): the package and app straight in here.
        if !path.is_dir() || e.file_name() == "app" { let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) }; continue }
        let stays = keep.as_deref().is_some_and(|k| e.file_name() == k);
        let Ok(files) = std::fs::read_dir(&path) else { continue };
        for f in files.flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            let owner = n.rsplit_once("-").and_then(|(head, pid)| (head == "app" || head.ends_with(".part")).then(|| pid.parse::<u32>().ok()).flatten());
            let gone = match owner { Some(pid) => !alive(pid), None => !stays };
            if gone { let _ = if f.path().is_dir() { std::fs::remove_dir_all(f.path()) } else { std::fs::remove_file(f.path()) }; }
        }
        let _ = std::fs::remove_dir(&path);
    }
}

/// A process with this id is running (another copy, or this one).
fn alive(pid: u32) -> bool {
    if pid == fdl_core::vfs::process_id() { return true }
    #[cfg(unix)]
    { Command::new("/bin/kill").args(["-0", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) }
    #[cfg(not(unix))]
    { command("tasklist").args(["/NH", "/FI", &format!("PID eq {pid}")]).stdin(Stdio::null()).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().any(|w| w == pid.to_string())) }
}

/// curl's headers asking every cache on the way for a fresh copy.
const NO_CACHE: &[&str] = &["-H", "Cache-Control: no-cache", "-H", "Pragma: no-cache"];

/// Downloads `m`'s package into `part` and checks its size and its signature
/// by `key` under `name`. A package that does not match is fetched once more
/// past every cache (the headers, and a query no cache has seen): a package
/// replaced under the same URL can linger in a CDN's `immutable` cache while
/// the manifest is new (0.1.14).
fn download_verified(m: &Manifest, name: &str, key: &minisign_verify::PublicKey, part: &Path) -> Result<(), String> {
    let wrong = |bytes: &[u8]| if bytes.len() as u64 != m.size { Some("size") } else if !signed(bytes, &m.signature, name, key) { Some("signature") } else { None };
    let mut what = "";
    for fresh in [false, true] {
        // curl gets no path: a Windows curl.exe reads its arguments in the ANSI
        // code page, which cannot spell every user folder name (中文 included).
        let url = if fresh { uncached(&m.url) } else { m.url.clone() };
        let args = [if fresh { NO_CACHE } else { &[] }, &["--max-time", "900", &url]].concat();
        curl_to(&args, &|| std::fs::File::create(part).map(Stdio::from).map_err(|e| e.to_string()))?;
        let bytes = std::fs::read(part).map_err(|e| e.to_string())?;
        match wrong(&bytes) { None => return Ok(()), Some(w) => what = w }
    }
    Err(format!("{} ({what})", crate::settings::tr("下载到的安装包和预期不一致，可能是网络缓存造成的。可以到官网下载最新版直接安装。", "The downloaded update doesn't match what was expected, possibly because of a network cache. You can download the latest version from the website and install it directly.")))
}

/// `url` with a query no cache has seen.
fn uncached(url: &str) -> String { format!("{url}{}nocache={}", if url.contains('?') { '&' } else { '?' }, uuid::Uuid::new_v4().simple()) }

fn curl(args: &[&str]) -> Result<Vec<u8>, String> { curl_to(args, &|| Ok(Stdio::piped())) }

/// `stdout`: piped (returned) or a file to download into, made afresh for each try.
/// A system proxy that can't be reached (5: its name, 7: no connection, 97: its handshake) is passed over once, directly.
fn curl_to(args: &[&str], stdout: &dyn Fn() -> Result<Stdio, String>) -> Result<Vec<u8>, String> {
    let testing = override_url().is_some() || cfg!(test);
    let proxy = curl_proxy();
    let run = |p: Option<&CurlProxy>| -> Result<std::process::Output, String> {
        curl_via(testing, p).args(["--max-redirs", "0"]).args(args).stdin(Stdio::null()).stdout(stdout()?).stderr(Stdio::piped()).output().map_err(|e| format!("curl: {e}"))
    };
    let mut out = run(proxy.as_ref())?;
    if matches!(out.status.code(), Some(5 | 7 | 97)) && proxy.as_ref().is_some_and(|p| p.direct) { out = run(None)? }
    if out.status.success() { return Ok(out.stdout) }
    let msg = String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("curl: ").to_string();
    Err(format!("{}: {msg}", crate::settings::tr("无法连接更新服务器", "Could not reach the update server")))
}

/// `curl` as every download here runs it (fonts too: font_downloads):
/// HTTPS only, redirects too, unless `testing` (a test server may be plain
/// http); the proxy from the environment, as curl reads it, else the one
/// Settings › Network & Privacy or the system names (a PAC script's too, `remote::proxy`).
pub(crate) fn curl_command(testing: bool) -> Command { curl_via(testing, curl_proxy().as_ref()) }

fn curl_via(testing: bool, proxy: Option<&CurlProxy>) -> Command {
    let proto = if testing { "=https,http" } else { "=https" };
    let mut c = command("curl");
    c.args(["-fsSL", "--proto", proto, "--proto-redir", proto, "--connect-timeout", "15"]);
    if let Some(p) = proxy { c.arg("-x").arg(&p.url).arg("--noproxy").arg(&p.bypass); }
    c
}

/// A proxy for curl's `-x`, the hosts that skip it (`--noproxy`), and whether to go
/// directly when it can't be reached (the system's, which a proxy client may have left
/// behind when it quit).
#[cfg_attr(any(target_family = "wasm", target_os = "ios"), allow(dead_code))]
struct CurlProxy { url: String, bypass: String, direct: bool }

/// None when the environment names a proxy (curl takes that one itself) or there is none.
fn curl_proxy() -> Option<CurlProxy> {
    #[cfg(any(target_family = "wasm", target_os = "ios"))]
    { None }
    #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
    {
        use fdl_core::remote::proxy;
        let r = proxy::route();
        if r.from == proxy::Source::Env { return None }
        r.proxies.first().map(|url| CurlProxy { url: url.clone(), bypass: r.bypass.clone(), direct: r.direct })
    }
}

/// Whether the automatic check may use the connection: not while offline,
/// nor on a metered one (a phone's hotspot, Low Data Mode, a data plan).
/// When the system cannot tell, the connection counts as free.
mod network {
    #[derive(Clone, Copy, Debug, PartialEq)]
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows", target_os = "linux")), allow(dead_code))]
    pub enum Net { Free, Metered, Offline }

    /// Network.framework's path monitor, started on first use; its handler keeps
    /// the latest answer (0: unknown yet, else a `Net` + 1).
    #[cfg(target_os = "macos")]
    pub fn state() -> Net {
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicU8, Ordering};
        static NOW: AtomicU8 = AtomicU8::new(0);
        static START: std::sync::Once = std::sync::Once::new();
        #[link(name = "Network", kind = "framework")]
        unsafe extern "C" {
            fn nw_path_monitor_create() -> *mut c_void;
            fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
            fn nw_path_monitor_set_update_handler(monitor: *mut c_void, handler: *const c_void);
            fn nw_path_monitor_start(monitor: *mut c_void);
            fn nw_path_get_status(path: *mut c_void) -> i32;
            fn nw_path_is_expensive(path: *mut c_void) -> bool;
            fn nw_path_is_constrained(path: *mut c_void) -> bool;
        }
        unsafe extern "C" {
            fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
            static _NSConcreteGlobalBlock: c_void;
        }
        // A block with nothing captured, laid out by hand (the Blocks ABI): global, never copied.
        #[repr(C)] struct Descriptor { reserved: usize, size: usize }
        #[repr(C)] struct Block { isa: *const c_void, flags: i32, reserved: i32, invoke: unsafe extern "C" fn(*const Block, *mut c_void), descriptor: *const Descriptor }
        unsafe extern "C" fn changed(_: *const Block, path: *mut c_void) {
            let net = unsafe {
                // nw_path_status_satisfied = 1
                if nw_path_get_status(path) != 1 { Net::Offline } else if nw_path_is_expensive(path) || nw_path_is_constrained(path) { Net::Metered } else { Net::Free }
            };
            NOW.store(net as u8 + 1, Ordering::Relaxed);
        }
        START.call_once(|| unsafe {
            static DESCRIPTOR: Descriptor = Descriptor { reserved: 0, size: std::mem::size_of::<Block>() };
            let block = Box::leak(Box::new(Block { isa: &raw const _NSConcreteGlobalBlock, flags: 1 << 28, reserved: 0, invoke: changed, descriptor: &DESCRIPTOR }));
            let monitor = nw_path_monitor_create();
            if monitor.is_null() { return }
            nw_path_monitor_set_queue(monitor, dispatch_get_global_queue(0, 0));
            nw_path_monitor_set_update_handler(monitor, block as *const Block as *const c_void);
            nw_path_monitor_start(monitor);
        });
        // The first answer comes at once, on another thread.
        for _ in 0..20 { if NOW.load(Ordering::Relaxed) != 0 { break } std::thread::sleep(std::time::Duration::from_millis(25)); }
        match NOW.load(Ordering::Relaxed) { 2 => Net::Metered, 3 => Net::Offline, _ => Net::Free }
    }

    /// The internet connection profile's cost: Fixed and Variable are metered,
    /// as are roaming and a plan over its limit; no profile, offline.
    #[cfg(target_os = "windows")]
    pub fn state() -> Net {
        use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return Net::Offline };
        let Ok(cost) = profile.GetConnectionCost() else { return Net::Free };
        let kind = cost.NetworkCostType().unwrap_or(NetworkCostType::Unknown);
        if kind == NetworkCostType::Fixed || kind == NetworkCostType::Variable || cost.Roaming().unwrap_or(false) || cost.OverDataLimit().unwrap_or(false) { Net::Metered } else { Net::Free }
    }

    /// NetworkManager's view, when it runs: Metered 1 (yes) or 3 (guessed yes);
    /// Connectivity 1 (none).
    #[cfg(target_os = "linux")]
    pub fn state() -> Net {
        let property = |name: &str| -> Option<u32> {
            let out = std::process::Command::new("busctl").args(["get-property", "org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager", "org.freedesktop.NetworkManager", name])
                .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
            String::from_utf8_lossy(&out.stdout).trim().strip_prefix("u ")?.parse().ok()
        };
        if property("Connectivity") == Some(1) { Net::Offline } else if matches!(property("Metered"), Some(1 | 3)) { Net::Metered } else { Net::Free }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    pub fn state() -> Net { Net::Free }
}

/// A command that opens no console window on Windows.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(target_os = "windows")]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c
}

#[cfg(target_os = "macos")]
fn run(c: &mut Command) -> Result<(), String> {
    let out = c.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

// ---- installing

/// The `.app` this process runs from.
#[cfg(target_os = "macos")]
fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// The code signature's team, None for ad-hoc and unsigned code.
#[cfg(target_os = "macos")]
fn team(app: &Path) -> Option<String> {
    let out = Command::new("/usr/bin/codesign").args(["-d", "-v"]).arg(app).stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stderr);
    let id = text.lines().find_map(|l| l.strip_prefix("TeamIdentifier="))?.trim();
    (id != "not set" && !id.is_empty()).then(|| id.to_string())
}

/// Waits for `pid` to exit, swaps the bundles (putting the old one back if the
/// new one cannot move in) and opens whichever is in place. The new bundle goes
/// in at `dest`: the running one's path, or Quiet.app beside an old quiet.md.app
/// (the app's name before 0.2.1). `open` starts apps without the caller's
/// environment, so a copy run with its own library (`QUIET_MD_HOME`) or update
/// folder gets them back through `--env`.
#[cfg(target_os = "macos")]
const SWAP: &str = r#"pid=$1 app=$2 new=$3 old=$4 dest=$5
shift 5
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
if mv "$app" "$old"; then
  if mv "$new" "$dest"; then rm -rf "$old"; else mv "$old" "$app"; dest=$app; fi
else dest=$app; fi
/usr/bin/open -n "$@" "$dest""#;

/// After the rename to Quiet.app (0.2.1), for a copy running as Quiet.app: links to
/// the CLI in a quiet.md.app beside it (Settings › Agent's, Homebrew's,
/// one made by hand) point here again, and that old copy, left beside a new
/// download, goes to the Trash unless it is running. Only a bundle of this app.
#[cfg(target_os = "macos")]
fn tidy_renamed() {
    use objc::runtime::{BOOL, Object};
    use objc::{class, msg_send, sel, sel_impl};
    let Some(me) = app_bundle() else { return };
    if renamed(&me) != me || me.file_name().is_some_and(|n| n.eq_ignore_ascii_case("quiet.md.app")) { return }
    let old = me.with_file_name("quiet.md.app");
    let links = [dirs::home_dir().map(|h| h.join(".local/bin/qingyu")), Some("/usr/local/bin/qingyu".into()),
        dirs::home_dir().map(|h| h.join(".local/bin/quiet")), Some("/usr/local/bin/quiet".into()), Some("/opt/homebrew/bin/quiet".into())];
    for link in links.into_iter().flatten() {
        let Some(name) = link.file_name() else { continue };
        let cli_path = Path::new("Contents/MacOS").join(name);
        let (old_cli, cli) = (old.join(&cli_path), me.join(&cli_path));
        if std::fs::read_link(&link).is_ok_and(|t| t == old_cli) && cli.exists() {
            let _ = std::fs::remove_file(&link).and_then(|_| std::os::unix::fs::symlink(&cli, &link));
        }
    }
    // Same name on a case-insensitive disk: this is the old copy (renamed() said so above).
    if !old.is_dir() || old.canonicalize().ok() == me.canonicalize().ok() { return }
    let id = Command::new("/usr/bin/plutil").args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"]).arg(old.join("Contents/Info.plist")).output();
    if !id.is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "com.s1dashu.quietmd") { return }
    let running = Command::new("/usr/bin/pgrep").arg("-f").arg(old.join("Contents/MacOS/quiet_md")).stdout(Stdio::null()).status();
    if running.is_ok_and(|s| s.success()) { return }
    let path = old.to_string_lossy().into_owned();
    unsafe {
        let ns: *mut Object = msg_send![class!(NSString), alloc];
        let ns: *mut Object = msg_send![ns, initWithBytes:path.as_ptr() length:path.len() encoding:4usize];
        let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath:ns];
        let fm: *mut Object = msg_send![class!(NSFileManager), defaultManager];
        let _: BOOL = msg_send![fm, trashItemAtURL:url resultingItemURL:std::ptr::null_mut::<*mut Object>() error:std::ptr::null_mut::<*mut Object>()];
        let _: () = msg_send![ns, release];
    }
}

/// Where an update of the bundle at `app` goes: Quiet.app in place of quiet.md.app
/// (renamed with the app, 0.2.1) unless a Quiet.app is there already; else `app`.
#[cfg(target_os = "macos")]
fn renamed(app: &Path) -> PathBuf {
    let dest = app.with_file_name("Quiet.app");
    let old = app.file_name().is_some_and(|n| n.eq_ignore_ascii_case("quiet.md.app"));
    if old && std::fs::symlink_metadata(&dest).is_err() { dest } else { app.to_path_buf() }
}

#[cfg(target_os = "macos")]
fn start_installer(new: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let app = app_bundle().ok_or_else(|| crate::settings::tr("找不到正在运行的应用", "Could not find the running app").to_string())?;
    let parent = app.parent().ok_or("parent")?;
    if app.to_string_lossy().contains("/AppTranslocation/") {
        return Err(crate::settings::tr("请先把轻羽移到「应用程序」文件夹，再更新", "Move QingYu to the Applications folder first, then update").into());
    }
    // The folder must take the new bundle (a standard user cannot write to /Applications).
    let probe = parent.join(format!(".quiet.md-update-{}", fdl_core::vfs::process_id()));
    if let Err(e) = std::fs::create_dir(&probe) {
        // Opened straight from the mounted .dmg (/Volumes/…, a read-only volume).
        if e.kind() == std::io::ErrorKind::ReadOnlyFilesystem {
            return Err(crate::settings::tr("轻羽正在安装盘里运行。请先把它拖到「应用程序」文件夹，从那里打开后再更新", "QingYu is running from the installer disk image. Drag it to the Applications folder, open it from there, then update").into());
        }
        return Err(crate::localized_format!("没有写入 {} 的权限，请从网站下载新版本", "No permission to write to {}. Download the new version from the website instead.", parent.display()));
    }
    let _ = std::fs::remove_dir(&probe);
    let old = parent.join(format!(".quiet.md-old-{}.app", fdl_core::vfs::process_id()));
    let env = ["QUIET_MD_HOME", "QUIET_MD_UPDATE_URL"].into_iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| ["--env".to_string(), format!("{k}={v}")])).flatten();
    Command::new("/bin/sh").arg("-c").arg(SWAP).arg("sh")
        .arg(fdl_core::vfs::process_id().to_string()).arg(&app).arg(new).arg(&old).arg(renamed(&app)).args(env)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .process_group(0).spawn().map(drop).map_err(|e| e.to_string())
}

/// PowerShell waits for this process, then runs the installer silently;
/// `/UPDATE=1` makes it start the app again (packaging/windows/quiet-md.iss).
#[cfg(target_os = "windows")]
fn start_installer(setup: &Path) -> Result<(), String> {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let script = format!(
        "Wait-Process -Id {} -ErrorAction SilentlyContinue; Start-Process -FilePath {} -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/CLOSEAPPLICATIONS','/UPDATE=1'",
        fdl_core::vfs::process_id(), quote(&setup.to_string_lossy()));
    command("powershell.exe").args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map(drop).map_err(|e| e.to_string())
}

/// The runtime supplies APPIMAGE and APPDIR; extracted tarballs and distro packages
/// remain managed by their installer. Never replace the executable inside a mount.
#[cfg(target_os = "linux")]
fn appimage() -> Option<PathBuf> {
    let image = PathBuf::from(std::env::var_os("APPIMAGE")?).canonicalize().ok()?;
    let appdir = PathBuf::from(std::env::var_os("APPDIR")?).canonicalize().ok()?;
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let payload = appdir.join("usr/bin/quiet_md").canonicalize().ok()?;
    (image.is_file() && exe == payload && !image.starts_with(&appdir)).then_some(image)
}

#[cfg(target_os = "linux")]
const SWAP_APPIMAGE: &str = r#"pid=$1 app=$2 stage=$3 identity=$4
shift 4
trap '' HUP
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
# Another running copy may have updated the same file while we waited.
if [ "$(stat -Lc '%d:%i' -- "$app")" != "$identity" ]; then rm -rf -- "$stage"; exit 0; fi
if ! mv -f -- "$stage/new.AppImage" "$app"; then
  rm -rf -- "$stage"
  exec "$app" "$@"
fi
"$app" "$@" &
child=$!
sleep 2
if ! kill -0 "$child" 2>/dev/null; then
  if ! wait "$child"; then
    # Only restore our own replacement, never overwrite a subsequent update.
    if [ "$(stat -Lc '%d:%i' -- "$app")" = "$(stat -Lc '%d:%i' -- "$stage/installed.AppImage")" ]; then
      mv -f -- "$stage/previous.AppImage" "$app" || exit 1
      "$app" "$@" &
    fi
  fi
fi
rm -rf -- "$stage""#;

#[cfg(target_os = "linux")]
fn start_installer(new: &Path) -> Result<(), String> {
    use std::os::unix::{fs::{MetadataExt, PermissionsExt}, process::CommandExt};
    let app = appimage().ok_or_else(|| crate::settings::tr("请使用 AppImage 版本更新", "Use the AppImage edition to update in the app").to_string())?;
    let parent = app.parent().ok_or("parent")?;
    let metadata = std::fs::metadata(&app).map_err(|e| e.to_string())?;
    let identity = format!("{}:{}", metadata.dev(), metadata.ino());
    let stage = parent.join(format!(".quiet-md-update-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&stage).map_err(|e| crate::localized_format!("无法在 {} 准备更新，请确认目录可写：{}", "Could not prepare the update in {}. Check directory permissions: {}", parent.display(), e))?;
    let result = (|| -> Result<(), String> {
        std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
        // Stage on the destination filesystem for an atomic rename after quitting.
        let staged = stage.join("new.AppImage");
        std::fs::copy(new, &staged).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        std::fs::File::open(&staged).and_then(|f| f.sync_all()).map_err(|e| e.to_string())?;
        std::fs::hard_link(&app, stage.join("previous.AppImage")).map_err(|e| e.to_string())?;
        std::fs::hard_link(&staged, stage.join("installed.AppImage")).map_err(|e| e.to_string())?;
        Command::new("/bin/sh").arg("-c").arg(SWAP_APPIMAGE).arg("sh")
            .arg(fdl_core::vfs::process_id().to_string()).arg(&app).arg(&stage).arg(identity).args(std::env::args_os().skip(1))
            .env_remove("APPIMAGE").env_remove("APPDIR").env_remove("ARGV0").env_remove("OWD").env_remove("XLOCALEDIR")
            .current_dir(parent).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .process_group(0).spawn().map(drop).map_err(|e| e.to_string())
    })();
    // The staged package stays: the new version's first launch removes it (`tidy`).
    if result.is_err() { let _ = std::fs::remove_dir_all(&stage); }
    result
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn start_installer(_: &Path) -> Result<(), String> { Err("unsupported".into()) }

#[cfg(test)]
mod tests {
    use super::{backoff, download_verified, newer, newest_staged, offers, part_name, policy_comment, required_version, signed, stage_package, tidy_in, uncached, validate, verified, verify_policy, Manifest, Policy};
    use std::time::Duration;

    #[test]
    fn versions_compare_numerically() {
        assert!(newer("0.1.10", "0.1.9"));
        assert!(newer("0.2", "0.1.9"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.1.3", "0.1.3"));
        assert!(!newer("0.1.3.0", "0.1.3"));
        assert!(!newer("0.1.2", "0.1.3"));
        assert!(!newer("0.1.x", "0.1.3"));
        // A release candidate comes before the release it leads up to, and
        // after the one before it.
        assert!(!newer("0.1.15-rc.1", "0.1.15-rc.1"));
        assert!(newer("0.1.15-rc.1", "0.1.14"));
        assert!(!newer("0.1.15-rc.2", "0.1.15-rc.1"));
        assert!(newer("0.1.15", "0.1.15-rc.1"));
        assert!(!newer("0.1.15-rc.1", "0.1.15"));
    }

    // A throwaway key (not the release key) and its signature of b"quiet.md" as quiet-md-0.2.0-macos-arm64.zip.
    const TEST_KEY: &str = "RWTh6tW62t9YuAQn7kot+dQgLqLst7Y75FmIEJTHVhcBtN0WXRpyTuPV";
    const TEST_SIG: &str = "untrusted comment: signature from minisign secret key
RUTh6tW62t9YuELfpasf2JJ5CdktflamMcMROwLwYH7Ps6KTTQ/OUvViqT/c+L9PB1Egk9FoQqb94hk+x00y66OvPsdZOwwMww4=
trusted comment: quiet-md-0.2.0-macos-arm64.zip
FuE4L1zQnqL1nA/5xffpEtZyK2ca882Q1joA5X11poZ1xezdAlEMfn/36MJc5C60clQFec4vQf66MoxPi+AZCA==
";

    fn manifest(version: &str, url: &str, comment: &str) -> Manifest {
        let signature = TEST_SIG.replace("trusted comment: quiet-md-0.2.0-macos-arm64.zip", &format!("trusted comment: {comment}"));
        Manifest { version: version.into(), url: url.into(), size: 8, signature }
    }

    #[test]
    fn packages_verify_only_under_their_own_name() {
        let key = minisign_verify::PublicKey::from_base64(TEST_KEY).unwrap();
        let name = "quiet-md-0.2.0-macos-arm64.zip";
        assert!(signed(b"quiet.md", TEST_SIG, name, &key));
        assert!(!signed(b"quiet.mD", TEST_SIG, name, &key));
        assert!(!signed(b"quiet.md", TEST_SIG, "quiet-md-0.9.0-macos-arm64.zip", &key));
        // Rewriting the trusted comment breaks the signature.
        let renamed = TEST_SIG.replace("0.2.0", "0.9.0");
        assert!(!signed(b"quiet.md", &renamed, "quiet-md-0.9.0-macos-arm64.zip", &key));
    }

    /// An http server on this machine answering one request per body, in
    /// turn; what it was asked (request line and headers), when it is done.
    fn serve(bodies: Vec<&'static [u8]>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v0.2.0/quiet-md-0.2.0-macos-arm64.zip", listener.local_addr().unwrap());
        let seen = std::thread::spawn(move || bodies.into_iter().map(|body| {
            let (mut conn, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(conn.try_clone().unwrap());
            let mut asked = String::new();
            loop { let mut line = String::new(); if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break } asked += &line; }
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            conn.write_all(body).unwrap();
            asked
        }).collect());
        (url, seen)
    }

    #[test]
    fn a_package_that_does_not_match_is_fetched_again_past_caches() {
        let key = minisign_verify::PublicKey::from_base64(TEST_KEY).unwrap();
        let name = "quiet-md-0.2.0-macos-arm64.zip";
        let dir = fdl_core::vfs::temp_dir().join(format!("quiet-update-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join(format!("{name}.part"));
        // A stale copy first (a cache's), then the real one.
        let (url, seen) = serve(vec![b"stale package", b"quiet.md"]);
        let m = manifest("0.2.0", &url, name);
        assert_eq!(download_verified(&m, name, &key, &part), Ok(()));
        assert_eq!(std::fs::read(&part).unwrap(), b"quiet.md");
        let asked = seen.join().unwrap();
        assert!(!asked[0].contains("nocache") && !asked[0].to_lowercase().contains("cache-control"), "the first try is a plain one: {}", asked[0]);
        assert!(asked[1].starts_with("GET /v0.2.0/quiet-md-0.2.0-macos-arm64.zip?nocache="), "{}", asked[1]);
        let low = asked[1].to_lowercase();
        assert!(low.contains("cache-control: no-cache") && low.contains("pragma: no-cache"), "{}", asked[1]);
        // Wrong twice (same size, not signed): the error says what to do.
        let (url, seen) = serve(vec![b"quiet.mD", b"quiet.mD"]);
        let err = download_verified(&manifest("0.2.0", &url, name), name, &key, &part).unwrap_err();
        assert_eq!(seen.join().unwrap().len(), 2);
        assert!(err.contains("network cache") || err.contains("网络缓存"), "{err}");
        assert!(err.ends_with("(signature)"), "{err}");
        assert_eq!(std::fs::read(&part).unwrap(), b"quiet.mD", "the second copy stays to look at (the next download clears it)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp() -> std::path::PathBuf {
        let dir = fdl_core::vfs::temp_dir().join(format!("quiet-update-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_staged_package_is_reused_and_a_bad_one_discarded() {
        let key = minisign_verify::PublicKey::from_base64(TEST_KEY).unwrap();
        let name = "quiet-md-0.2.0-macos-arm64.zip";
        let root = temp();
        let dir = root.join("0.2.0");
        // The first time: downloaded, staged with its manifest, no partial file left.
        let (url, seen) = serve(vec![b"quiet.md"]);
        let m = manifest("0.2.0", &url, name);
        assert_eq!(stage_package(&m, &dir, name, &key, true), Ok(dir.join(name)));
        assert_eq!(seen.join().unwrap().len(), 1);
        assert!(verified(&dir.join(name), &m, name, &key));
        assert!(!dir.join(part_name(name)).exists());
        assert_eq!(newest_staged(&root, "0.1.9"), Some(m.clone()), "a later launch finds it");
        assert_eq!(newest_staged(&root, "0.2.0"), None, "not once it runs that version");
        // Again (a later launch, the server gone): no request, the same file.
        assert_eq!(stage_package(&m, &dir, name, &key, true), Ok(dir.join(name)));
        assert_eq!(stage_package(&m, &dir, name, &key, false), Ok(dir.join(name)));
        // Tampered with on disk: discarded, manifest and all, rather than installed.
        std::fs::write(dir.join(name), b"quiet.mD").unwrap();
        assert!(stage_package(&m, &dir, name, &key, false).is_err());
        assert!(!dir.join(name).exists() && !dir.join("manifest.json").exists());
        assert_eq!(newest_staged(&root, "0.1.9"), None);
        // Signed by nobody we know, twice: nothing stays, not even the partial file.
        let (url, seen) = serve(vec![b"quiet.mD", b"quiet.mD"]);
        let err = stage_package(&manifest("0.2.0", &url, name), &dir, name, &key, true).unwrap_err();
        assert_eq!(seen.join().unwrap().len(), 2);
        assert!(err.ends_with("(signature)"), "{err}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn launches_keep_only_the_newest_staged_version() {
        let root = temp();
        let put = |path: &str, text: &str| { let p = root.join(path); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, text).unwrap(); };
        let m = |v: &str| serde_json::to_string(&manifest(v, &format!("https://download.qynotes.com/quiet-md/v{v}/quiet-md-{v}-macos-arm64.zip"), "x")).unwrap();
        put("0.2.0/manifest.json", &m("0.2.0"));
        put("0.2.0/quiet-md-0.2.0-macos-arm64.zip", "old");
        put("0.3.0/manifest.json", &m("0.3.0"));
        put("0.3.0/quiet-md-0.3.0-macos-arm64.zip", "superseded");
        put("0.3.0/app-41/Quiet.app/Contents/Info.plist", "a running copy's, about to install");
        put("0.4.0/manifest.json", &m("0.4.0"));
        put("0.4.0/quiet-md-0.4.0-macos-arm64.zip", "newest");
        put("0.4.0/quiet-md-0.4.0-macos-arm64.zip.part-41", "still downloading");
        put("0.4.0/quiet-md-0.4.0-macos-arm64.zip.part-42", "left by a crash");
        put("0.4.0/app-42/Quiet.app/Contents/Info.plist", "left by a copy that quit");
        // A folder named for another version than its manifest says is not trusted.
        put("0.9.0/manifest.json", &m("0.4.0"));
        // The layout before per-version folders.
        put("quiet-md-0.2.0-macos-arm64.zip", "loose");
        put("app/quiet.md.app/Contents/Info.plist", "loose");
        tidy_in(&root, "0.2.1", |pid| pid == 41);
        let mut left: Vec<String> = walkdir(&root);
        left.sort();
        assert_eq!(left, ["0.3.0/app-41/Quiet.app/Contents/Info.plist", "0.4.0/manifest.json", "0.4.0/quiet-md-0.4.0-macos-arm64.zip", "0.4.0/quiet-md-0.4.0-macos-arm64.zip.part-41"]);
        // Updated to 0.4.0: nothing staged is newer, so it all goes once its copy quits.
        tidy_in(&root, "0.4.0", |_| false);
        assert!(walkdir(&root).is_empty(), "{:?}", walkdir(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn walkdir(root: &std::path::Path) -> Vec<String> {
        fn go(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() { go(&e.path(), root, out) } else { out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")) }
            }
        }
        let mut out = vec![];
        go(root, root, &mut out);
        out
    }

    #[test]
    fn failures_back_off_up_to_the_usual_interval() {
        let mins: Vec<u64> = (1..=7).map(|n| backoff(n).as_secs() / 60).collect();
        assert_eq!(mins, [10, 30, 60, 180, 720, 720, 720]);
        assert_eq!(backoff(0), Duration::from_secs(600));
        assert!(backoff(u32::MAX) <= super::EVERY);
    }

    #[test]
    fn no_cache_queries_join_what_is_there() {
        assert!(uncached("https://download.qynotes.com/quiet-md/v1/a.zip").starts_with("https://download.qynotes.com/quiet-md/v1/a.zip?nocache="));
        assert!(uncached("https://x.example/a.zip?sig=1").starts_with("https://x.example/a.zip?sig=1&nocache="));
        assert_ne!(uncached("u"), uncached("u"));
    }

    #[test]
    fn manifests_must_name_the_signed_package() {
        let ok = manifest("0.2.0", "https://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-macos-arm64.zip", "quiet-md-0.2.0-macos-arm64.zip");
        assert_eq!(validate(&ok, "macos-arm64", false), Ok(()));
        assert!(validate(&ok, "macos-x86_64", false).is_err());
        let intel = manifest("0.2.0", "https://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-macos-x86_64.zip", "quiet-md-0.2.0-macos-x86_64.zip");
        assert_eq!(validate(&intel, "macos-x86_64", false), Ok(()));
        assert!(validate(&intel, "macos-arm64", false).is_err());
        // An older package's signature under a newer version number.
        let replay = manifest("0.9.0", "https://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-macos-arm64.zip", "quiet-md-0.2.0-macos-arm64.zip");
        assert!(validate(&replay, "macos-arm64", false).is_err());
        let renamed = manifest("0.9.0", "https://download.qynotes.com/quiet-md/v0.9.0/quiet-md-0.9.0-macos-arm64.zip", "quiet-md-0.2.0-macos-arm64.zip");
        assert!(validate(&renamed, "macos-arm64", false).is_err());
        let http = manifest("0.2.0", "http://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-macos-arm64.zip", "quiet-md-0.2.0-macos-arm64.zip");
        assert!(validate(&http, "macos-arm64", false).is_err());
        assert_eq!(validate(&http, "macos-arm64", true), Ok(()));
        // A genuine signature does not make another host acceptable.
        for url in ["https://download.quiet.md/v0.2.0/quiet-md-0.2.0-macos-arm64.zip",
            "https://download.qynotes.com.evil.example/quiet-md/quiet-md-0.2.0-macos-arm64.zip", "https://download.qynotes.com/not-quiet-md/quiet-md-0.2.0-macos-arm64.zip"] {
            assert!(validate(&manifest("0.2.0", url, "quiet-md-0.2.0-macos-arm64.zip"), "macos-arm64", false).is_err(), "{url}");
        }
        let windows = manifest("0.2.0", "https://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-windows-x64-setup.exe", "quiet-md-0.2.0-windows-x64-setup.exe");
        assert_eq!(validate(&windows, "windows-x64", false), Ok(()));
        assert!(validate(&windows, "macos-arm64", false).is_err());
        let linux = manifest("0.2.0", "https://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-x86_64.AppImage", "quiet-md-0.2.0-x86_64.AppImage");
        assert_eq!(validate(&linux, "linux-x86_64", false), Ok(()));
        assert!(validate(&linux, "windows-x64", false).is_err());
        let wrong_linux = manifest("0.2.0", "https://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-linux-x86_64.zip", "quiet-md-0.2.0-linux-x86_64.zip");
        assert!(validate(&wrong_linux, "linux-x86_64", false).is_err());
    }

    // Another throwaway key and a policy.json it signed (requires 0.2.0, 0.3.0 on Windows).
    const POLICY_KEY: &str = "RWTvwKTrlEuycFdZ1p3RqVyoclgLtHgZzMmNWy3cmLek9Q9QcUcl87Mg";
    const OTHER_KEY: &str = "RWS/jltwgkWSZi1xiI1u1/qE2OJj9UswI7SlTEaGdJnTie28IxU+EsMO";
    const POLICY: &str = r#"{"policy": "{\"message_en\":\"Fixes data loss.\",\"message_zh\":\"修复数据丢失。\",\"min_version\":\"0.2.0\",\"platforms\":{\"windows-x64\":\"0.3.0\"}}", "signature": "untrusted comment: signature from minisign secret key\nRUTvwKTrlEuycKrn7m4egRLvx4YtSR71nd4nWGkK5ywSBXN9dgPfEzUkRndz24uYYKMsQJWEMD5usm7TFtbwL4eWsanE/98rEQo=\ntrusted comment: quiet-md-policy sha256:ee553349d0473ae4478131f7fb7f00448d9cef47d746f9491f4536ab4e1b17a5\n0a/1ujlwXddCwk8fHJcgtW4PBcW542+Cz6N9eLSfoN4azkNX1epq4MywSXwDjZ0qJQqzfSv++1wat454TOpDBA==\n"}"#;

    #[test]
    fn policies_verify_only_as_signed() {
        let key = minisign_verify::PublicKey::from_base64(POLICY_KEY).unwrap();
        let p = verify_policy(POLICY.as_bytes(), &key).expect("genuine policy");
        assert_eq!(p.min_version, "0.2.0");
        assert_eq!(p.platforms.get("windows-x64").map(String::as_str), Some("0.3.0"));
        assert_eq!(p.message_zh, "修复数据丢失。");
        // Another key.
        assert!(verify_policy(POLICY.as_bytes(), &minisign_verify::PublicKey::from_base64(OTHER_KEY).unwrap()).is_none());
        // The text changed: the hash in the trusted comment no longer matches…
        let raised = POLICY.replace(r#"\"min_version\":\"0.2.0\""#, r#"\"min_version\":\"0.9.0\""#);
        assert_ne!(raised, POLICY);
        assert!(verify_policy(raised.as_bytes(), &key).is_none());
        // …and naming the new hash breaks the signature over the comment.
        let body: serde_json::Value = serde_json::from_str(&raised).unwrap();
        let rehashed = raised.replace("ee553349d0473ae4478131f7fb7f00448d9cef47d746f9491f4536ab4e1b17a5", policy_comment(body["policy"].as_str().unwrap()).trim_start_matches("quiet-md-policy sha256:"));
        assert!(verify_policy(rehashed.as_bytes(), &key).is_none());
        // A package's signature (trusted comment: its file name) is no policy, even over the same bytes.
        let package_sig = serde_json::json!({ "policy": "quiet.md", "signature": TEST_SIG }).to_string();
        assert!(verify_policy(package_sig.as_bytes(), &minisign_verify::PublicKey::from_base64(TEST_KEY).unwrap()).is_none());
        // Nor is the policy's signature a package's: its comment is no package name.
        let sig = serde_json::from_str::<serde_json::Value>(POLICY).unwrap()["signature"].as_str().unwrap().to_string();
        assert!(!signed(b"quiet.md", &sig, "quiet-md-0.2.0-macos-arm64.zip", &key));
        // Not JSON, or a manifest from before policies existed.
        assert!(verify_policy(b"<html>not found</html>", &key).is_none());
        let manifest = serde_json::json!({ "version": "0.2.0", "url": "https://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-macos-arm64.zip", "size": 8, "signature": TEST_SIG }).to_string();
        assert!(verify_policy(manifest.as_bytes(), &key).is_none());
    }

    #[test]
    fn policies_require_only_newer_versions() {
        let p: Policy = serde_json::from_str(r#"{"min_version":"0.2.0","platforms":{"windows-x64":"0.3.0"},"later":"ignored"}"#).unwrap();
        assert_eq!(required_version(&p, "macos-arm64", "0.1.14").as_deref(), Some("0.2.0"));
        assert_eq!(required_version(&p, "macos-arm64", "0.2.0"), None);
        assert_eq!(required_version(&p, "macos-arm64", "0.2.1"), None);
        assert_eq!(required_version(&p, "windows-x64", "0.2.0").as_deref(), Some("0.3.0"));
        assert_eq!(required_version(&p, "windows-x64", "0.3.0"), None);
        // Cleared, empty or malformed: nothing required.
        assert_eq!(required_version(&Policy::default(), "macos-arm64", "0.0.1"), None);
        assert_eq!(required_version(&serde_json::from_str::<Policy>("{}").unwrap(), "macos-arm64", "0.0.1"), None);
        let bad: Policy = serde_json::from_str(r#"{"min_version":"0.2.x"}"#).unwrap();
        assert_eq!(required_version(&bad, "macos-arm64", "0.1.0"), None);
        // Only one platform.
        let one: Policy = serde_json::from_str(r#"{"platforms":{"linux-x86_64":"0.2.0"}}"#).unwrap();
        assert_eq!(required_version(&one, "macos-arm64", "0.1.0"), None);
        assert_eq!(required_version(&one, "linux-x86_64", "0.1.0").as_deref(), Some("0.2.0"));
    }

    #[test]
    fn a_policy_ahead_of_the_packages_forces_nothing() {
        let m = manifest("0.2.0", "https://download.qynotes.com/quiet-md/v0.2.0/quiet-md-0.2.0-macos-arm64.zip", "quiet-md-0.2.0-macos-arm64.zip");
        assert!(offers(&m, "0.2.0"));
        assert!(offers(&m, "0.1.15"));
        assert!(!offers(&m, "0.2.1"));
        assert!(!offers(&m, "1.0"));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use super::SWAP_APPIMAGE;
    use std::{path::Path, process::{Command, Stdio}, time::Duration};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    #[test]
    fn appimage_swap_waits_preserves_arguments_and_recovers() {
        for case in ["success", "failed-launch", "concurrent", "missing-stage"] {
            let root = fdl_core::vfs::temp_dir().join(format!("quiet update 中文 {}", uuid::Uuid::new_v4()));
            let stage = root.join("stage with spaces");
            std::fs::create_dir_all(&stage).unwrap();
            let app = root.join("quiet $name.AppImage");
            let log = root.join("launch.log");
            let script = |name: &str, code: i32| format!("#!/bin/sh\nprintf '%s\\n' '{name}' \"$1\" >> \"$QUIET_UPDATE_TEST_LOG\"\nexit {code}\n");
            let write = |path: &Path, text: &str| {
                std::fs::write(path, text).unwrap();
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
            };
            let old = script("old", 0);
            write(&app, &old);
            let meta = std::fs::metadata(&app).unwrap();
            let identity = format!("{}:{}", meta.dev(), meta.ino());
            let new = script("new", if case == "failed-launch" { 1 } else { 0 });
            write(&stage.join("new.AppImage"), &new);
            std::fs::hard_link(&app, stage.join("previous.AppImage")).unwrap();
            std::fs::hard_link(stage.join("new.AppImage"), stage.join("installed.AppImage")).unwrap();
            if case == "missing-stage" { std::fs::remove_file(stage.join("new.AppImage")).unwrap(); }
            let mut running = Command::new("sleep").arg("30").spawn().unwrap();
            let argument = "notes with spaces $(touch should-not-exist) 中文";
            let mut helper = Command::new("/bin/sh").arg("-c").arg(SWAP_APPIMAGE).arg("sh")
                .arg(running.id().to_string()).arg(&app).arg(&stage).arg(identity).arg(argument)
                .env("QUIET_UPDATE_TEST_LOG", &log).stderr(Stdio::null()).spawn().unwrap();
            std::thread::sleep(Duration::from_millis(250));
            assert_eq!(std::fs::read_to_string(&app).unwrap(), old);
            assert!(!log.exists());
            if case == "concurrent" {
                write(&root.join("other.AppImage"), "another updater");
                std::fs::rename(root.join("other.AppImage"), &app).unwrap();
            }
            running.kill().unwrap();
            running.wait().unwrap();
            assert!(helper.wait().unwrap().success());
            // Rollback launches the previous image asynchronously.
            for _ in 0..100 {
                if log.exists() && (case != "failed-launch" || std::fs::read_to_string(&log).unwrap().contains("old")) { break; }
                if case == "concurrent" { break; }
                std::thread::sleep(Duration::from_millis(10));
            }
            let expected: &str = match case { "success" => &new, "concurrent" => "another updater", _ => &old };
            assert_eq!(std::fs::read_to_string(&app).unwrap(), expected);
            if case == "concurrent" { assert!(!log.exists()); }
            else { assert!(std::fs::read_to_string(&log).unwrap().contains(argument)); }
            assert!(!stage.exists());
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
