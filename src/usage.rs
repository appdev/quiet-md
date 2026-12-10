//! Desktop usage: daily open counts sent to TelemetryDeck, under a hashed install ID.
//! The current day is sent too, so an install opened just once counts as active.

use fdl_core::telemetry::{self, STATE_VERSION, utc_day};
use gpui::App;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

/// Days kept waiting to be sent (a computer offline for longer loses the oldest).
const KEEP: usize = 31;
const DESKTOP: bool = cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux", target_os = "freebsd"));
/// A sender may finish while a new open is being counted or the switch is turned off.
static STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn file() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("QUIET_APP_TELEMETRY_FILE") { return Some(PathBuf::from(p)); }
    Some(dirs::data_local_dir()?.join("quiet-md").join("app-usage.json"))
}

/// Whether this run may count: the switch on, and a real copy in real use.
fn on() -> bool {
    if !DESKTOP { return false }
    let set = |k: &str| std::env::var(k).is_ok_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    if set("DO_NOT_TRACK") || set("QUIET_NO_TELEMETRY") || set("CI") { return false }
    // Scripted runs and test libraries (harness, self-test, screenshots), development
    // and preview builds; a test that names its own file (QUIET_APP_TELEMETRY_FILE) counts.
    if std::env::var_os("QUIET_APP_TELEMETRY_FILE").is_none() {
        if std::env::var_os("FDL_SCRIPT").is_some() || std::env::var_os("QUIET_MD_HOME").is_some() || cfg!(debug_assertions) || cfg!(feature = "devtools") { return false }
        if std::env::current_exe().is_ok_and(|e| e.to_string_lossy().contains("dist-preview")) { return false }
    }
    let p = crate::settings::prefs();
    p.usage_stats.unwrap_or(p.auto_update)
}

fn read() -> Value {
    // Counts collected for the old receiver aren't transferred to TelemetryDeck.
    file().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|v| v["v"] == STATE_VERSION).unwrap_or_else(|| json!({ "v": STATE_VERSION }))
}

fn write(v: &Value) {
    let Some(path) = file() else { return };
    if let Some(dir) = path.parent() { let _ = std::fs::create_dir_all(dir); }
    let tmp = path.with_extension(format!("tmp{}", fdl_core::vfs::process_id()));
    if std::fs::write(&tmp, serde_json::to_vec_pretty(v).unwrap_or_default()).is_ok() { let _ = std::fs::rename(&tmp, &path); }
}

/// When an open was last counted: coming back within half an hour is the same use.
static LAST: std::sync::Mutex<Option<web_time::Instant>> = std::sync::Mutex::new(None);

/// Quiet was launched or came to the front: one more open today, unless
/// it was counted less than half an hour ago.
pub fn opened() {
    if !on() { return }
    {
        let mut last = LAST.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(1800)) { return }
        *last = Some(web_time::Instant::now());
    }
    let _state = STATE.lock().unwrap();
    let mut v = read();
    let o = v.as_object_mut().unwrap();
    if !o.get("id").is_some_and(Value::is_string) { o.insert("id".into(), json!(uuid::Uuid::new_v4().to_string())); }
    let days = o.entry("days").or_insert_with(|| json!({})).as_object_mut().unwrap();
    let d = days.entry(utc_day(fdl_core::time::now())).or_insert_with(|| json!({ "opens": 0 }));
    let opens = d["opens"].as_u64().unwrap_or(0) + 1;
    d["opens"] = json!(opens);
    let mut keys: Vec<String> = days.keys().cloned().collect();
    keys.sort();
    for k in keys.iter().take(keys.len().saturating_sub(KEEP)) { days.remove(k); }
    write(&v);
    // The day's first open: send it soon, so a try that is never repeated still counts.
    if opens == 1 { std::thread::spawn(|| { std::thread::sleep(Duration::from_secs(10)); send() }); }
}

/// The switch turned off: the id and the waiting days go.
pub fn forget() {
    *LAST.lock().unwrap() = None;
    let _state = STATE.lock().unwrap();
    if let Some(f) = file() { let _ = std::fs::remove_file(f); }
}

/// Opens of a day already accepted by the server.
fn sent(d: &Value) -> u64 { d.get("sent").and_then(Value::as_u64).unwrap_or(0) }

/// One send at a time (the first open's and the timer's may meet).
static SENDING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Days with opens the server has not accepted yet, today's count so far included.
fn pending(v: &Value) -> Vec<(&str, u64)> {
    v["days"].as_object().into_iter().flatten().filter_map(|(day, d)| {
        let n = d["opens"].as_u64()?;
        (n > sent(d)).then_some((day.as_str(), n))
    }).collect()
}

fn post(id: &Value, days: &[(&str, u64)]) -> Option<std::process::Child> {
    let user = telemetry::client_user(id)?;
    let (url, testing) = telemetry::endpoint(std::env::var_os("QUIET_APP_TELEMETRY_FILE").is_some())?;
    let signals = days.iter().map(|&(day, opens)| telemetry::signal(&user, day, env!("CARGO_PKG_VERSION"), "App.dailyActive", opens)).collect();
    telemetry::post(crate::update::curl_command(testing), &url, testing, signals).ok()
}

/// Post every day with opens not yet accepted; remember what went out and forget the
/// past days that are complete. Runs off the main thread.
fn send() {
    if !on() { return }
    let Ok(_one) = SENDING.try_lock() else { return };
    let today = utc_day(fdl_core::time::now());
    let v = read();
    let out = pending(&v);
    if !out.is_empty() && (!on() || !post(&v["id"], &out).is_some_and(telemetry::accepted)) { return }
    // Accepted: note what went out (opens counted meanwhile go next time); a past day all sent goes.
    let _state = STATE.lock().unwrap();
    let mut now = read();
    if now.get("id") != v.get("id") { return }
    let Some(days) = now.get_mut("days").and_then(Value::as_object_mut) else { return };
    for &(k, n) in &out { if let Some(d) = days.get_mut(k) { d["sent"] = json!(n); } }
    let before = days.len();
    days.retain(|k, d| k.as_str() >= today.as_str() || d["opens"].as_u64().is_some_and(|n| n > sent(d)));
    if !out.is_empty() || days.len() != before { write(&now); }
}

/// Quitting: what is not sent yet goes out without waiting, so quitting is no slower
/// (curl finishes on its own). Nothing is marked sent: the next launch sends it again,
/// which the dashboard can deduplicate by taking the maximum for the install/day.
pub fn quitting() {
    if !on() { return }
    let Ok(_one) = SENDING.try_lock() else { return };
    let v = read();
    let out = pending(&v);
    if !out.is_empty() { let _ = post(&v["id"], &out); }
}

/// Counts this launch; sends what grew a minute after launch, then every six hours.
pub fn init(cx: &mut App) {
    if !DESKTOP { return }
    opened();
    cx.spawn(async |cx| {
        cx.background_executor().timer(Duration::from_secs(60)).await;
        loop {
            let _ = cx.background_executor().spawn(async { send() }).await;
            cx.background_executor().timer(Duration::from_secs(6 * 3600)).await;
        }
    }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetrydeck_sends_only_growing_open_counts() {
        let day = "2026-12-09";
        let mut v = json!({ "days": { day: { "opens": 9, "sent": 8 } } });
        assert_eq!(pending(&v), vec![(day, 9)]);
        v["days"][day]["sent"] = json!(9);
        assert!(pending(&v).is_empty());
    }
}
