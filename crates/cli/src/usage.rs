//! How much `qingyu` is used, for TelemetryDeck: per UTC day, how many
//! commands ran, which ones (by name only), and how many failed, under a
//! random id for this computer. Nothing about the library, the documents or
//! the arguments is kept or sent.
//!
//! A run only counts, in `<data dir>/quiet-md/cli-usage.json`; finished days
//! go out at most once an hour, in a background `qingyu` that posts them with
//! `curl` (as the app's update check fetches) and forgets them once accepted.
//! Off with `qingyu telemetry off`, `DO_NOT_TRACK` or `QUIET_NO_TELEMETRY`,
//! in CI, and when 匿名使用统计 is off in the app's 设置 › 网络与隐私 (untouched, it
//! follows 自动检查更新): then nothing is written either.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fdl_core::telemetry::{self, STATE_VERSION, utc_day};
use serde_json::{Value, json};

use crate::fail::{R, fail};

/// Days kept waiting to be sent (a computer offline for longer loses the oldest).
const KEEP: usize = 31;
/// The commands counted by name; anything else counts as `other`.
const NAMES: &[&str] = &["ls", "find", "outline", "read", "blocks", "links", "path", "check", "new", "mkdir", "insert", "replace", "delete", "move", "set",
    "rename", "mv", "rm", "table", "table add", "table update", "table delete", "table import", "table field", "table view", "table new", "table rename", "table remove", "board", "board add", "board rm", "history", "restore", "trash",
    "untrash", "import", "run", "call", "skill", "help", "telemetry", "mcp", "folders", "folders add", "folders remove", "open", "pin", "unpin", "duplicate", "guide import",
    "folders rename", "folders order", "trash purge", "trash empty", "settings", "assets", "assets clean", "history save", "history label", "history delete", "history copy",
    "info", "props", "convert", "export", "replace-text", "tidy-spacing", "table duplicate", "table move", "board set", "board duplicate", "board front", "board back",
    "board forward", "board backward", "board group", "board ungroup", "board align", "board distribute", "board flip", "board lock", "board unlock", "batch"];

const NOTICE: &str = "qingyu sends daily usage counts to QingYu's TelemetryDeck app (command names and counts, with a hashed random install ID). Turn it off with `qingyu telemetry off` or in Settings › Network & Privacy › Anonymous usage statistics. `qingyu telemetry status` shows what is counted.";

fn file() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("QUIET_TELEMETRY_FILE") { return Some(PathBuf::from(p)); }
    Some(dirs::data_local_dir()?.join("quiet-md").join("cli-usage.json"))
}

fn set(v: &str) -> bool { !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false") }

/// Why counting is off, if it is; the file's own switch aside.
fn blocked() -> Option<&'static str> {
    let env = |k: &str| std::env::var(k).is_ok_and(|v| set(&v));
    if env("DO_NOT_TRACK") { return Some("DO_NOT_TRACK is set"); }
    if env("QUIET_NO_TELEMETRY") { return Some("QUIET_NO_TELEMETRY is set"); }
    if env("CI") { return Some("running in CI"); }
    // The app's 设置 › 网络与隐私 › 匿名使用统计 off; untouched, it follows
    // 自动检查更新 (off: the user wants the app to stay offline).
    // 应用级设置 since there are several top-level folders; before, the library's `.quiet/`.
    let prefs = [fdl_core::store::Store::settings_dir(), fdl_core::store::Store::legacy_dir().join(".quiet")].map(|d| d.join("preferences.json"));
    if let Some(p) = prefs.iter().find_map(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
        match p.get("usage_stats").and_then(Value::as_bool) {
            Some(false) => return Some("匿名使用统计 (Anonymous usage statistics) is off in QingYu's settings"),
            None if p.get("auto_update").and_then(Value::as_bool) == Some(false) => return Some("自动检查更新 (Check for updates automatically) is off in QingYu"),
            _ => {}
        }
    }
    None
}

fn read(path: &Path) -> Value {
    let v: Value = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Take the opt-out forward, but leave the old receiver's ID and queue behind.
    if v["v"] == STATE_VERSION { v }
    else { json!({ "v": STATE_VERSION, "enabled": v["enabled"].as_bool().unwrap_or(true) }) }
}

fn lock(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

fn write(path: &Path, v: &Value) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    std::fs::rename(tmp, path)
}

fn now() -> u64 { fdl_core::time::now() }

/// The command a command line is, by name: `table add`, `read`, `other`.
pub fn name(raw: &[String]) -> String {
    let pos: Vec<String> = crate::parse(raw.to_vec()).map(|a| a.pos).unwrap_or_default();
    let pos: Vec<&str> = pos.iter().map(String::as_str).collect();
    let two = pos.iter().take(2).copied().collect::<Vec<_>>().join(" ");
    if NAMES.contains(&two.as_str()) { return two; }
    match pos.first() { None => "help".into(), Some(c) => match *c { "cat" => "read".into(), "search" => "find".into(), "add" => "insert".into(), "guide" => "skill".into(), c if NAMES.contains(&c) => c.into(), _ => "other".into() } }
}

/// Count one run of `command`; `ok`: it succeeded. Says once, on stderr,
/// that it counts; starts a send when a finished day is waiting.
pub fn count(command: &str, ok: bool) {
    if blocked().is_some() { return; }
    let Some(path) = file() else { return };
    let Ok(guard) = lock(&path) else { return };
    let mut v = read(&path);
    if v.get("enabled").and_then(Value::as_bool) == Some(false) { return; }
    let o = v.as_object_mut().unwrap();
    if !o.get("id").is_some_and(Value::is_string) { o.insert("id".into(), json!(uuid::Uuid::new_v4().to_string())); }
    if o.get("noticed").and_then(Value::as_bool) != Some(true) { eprintln!("{NOTICE}"); o.insert("noticed".into(), json!(true)); }
    let today = utc_day(now());
    let days = o.entry("days").or_insert_with(|| json!({}));
    let d = days.as_object_mut().unwrap().entry(today.clone()).or_insert_with(|| json!({ "runs": 0, "errors": 0, "commands": {} }));
    d["runs"] = json!(d["runs"].as_u64().unwrap_or(0) + 1);
    if !ok { d["errors"] = json!(d["errors"].as_u64().unwrap_or(0) + 1); }
    let c = d["commands"].as_object_mut().unwrap();
    let n = c.get(command).and_then(Value::as_u64).unwrap_or(0) + 1;
    c.insert(command.to_string(), json!(n));
    // The oldest go first if the computer has been offline a long time.
    let days = o["days"].as_object_mut().unwrap();
    let mut keys: Vec<String> = days.keys().cloned().collect();
    keys.sort();
    for k in keys.iter().take(keys.len().saturating_sub(KEEP)) { days.remove(k); }
    let due = days.keys().any(|k| k < &today) && o.get("next_try").and_then(Value::as_u64).unwrap_or(0) <= now();
    if due { o.insert("next_try".into(), json!(now() + 3600)); }
    if write(&path, &v).is_err() { return }
    drop(guard);
    if due && let Ok(me) = std::env::current_exe() {
        let mut c = Command::new(me);
        c.arg("__send-usage").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000 | 0x0000_0008); } // no window, detached
        let _ = c.spawn();
    }
}

/// `qingyu __send-usage` (started by `count`): post the finished days and forget the ones accepted.
pub fn send() -> i32 {
    if blocked().is_some() { return 0; }
    let Some(path) = file() else { return 0 };
    let Some((url, testing)) = telemetry::endpoint(std::env::var_os("QUIET_TELEMETRY_FILE").is_some()) else { return 0 };
    let v = read(&path);
    if v.get("enabled").and_then(Value::as_bool) == Some(false) { return 0; }
    let (Some(user), Some(days)) = (telemetry::client_user(&v["id"]), v["days"].as_object()) else { return 0 };
    let today = utc_day(now());
    let done: Vec<_> = days.iter().filter(|(k, _)| k.as_str() < today.as_str()).collect();
    if done.is_empty() { return 0; }
    let mut signals = vec![];
    for (day, counts) in &done {
        let signal = |kind, count| telemetry::signal(&user, day, env!("CARGO_PKG_VERSION"), kind, count);
        signals.push(signal("Cli.dailyUsage", counts["runs"].as_u64().unwrap_or(0)));
        signals.push(signal("Cli.errors", counts["errors"].as_u64().unwrap_or(0)));
        for (name, count) in counts["commands"].as_object().into_iter().flatten() {
            if (NAMES.contains(&name.as_str()) || name == "other") && let Some(count) = count.as_u64() {
                let mut event = signal("Cli.commandRuns", count);
                event["payload"]["QingYu.Usage.command"] = json!(name);
                signals.push(event);
            }
        }
    }
    let mut c = Command::new("curl");
    c.arg("-q");
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    if blocked().is_some() || read(&path)["id"] != v["id"] { return 0; }
    if !telemetry::post(c, &url, testing, signals).is_ok_and(telemetry::accepted) { return 1; }
    // Forget what was sent; days counted meanwhile (today) stay.
    let Ok(_guard) = lock(&path) else { return 1 };
    let mut now_v = read(&path);
    if now_v["id"] != v["id"] { return 0; }
    if let Some(days) = now_v.get_mut("days").and_then(Value::as_object_mut) {
        for (day, sent) in &done { if days.get(*day) == Some(*sent) { days.remove(*day); } }
    }
    i32::from(write(&path, &now_v).is_err())
}

/// `qingyu telemetry [on|off|status]`.
pub fn command(arg: Option<&str>) -> R<String> {
    let path = file().ok_or_else(|| fail("io", "no data folder to keep the counts in"))?;
    let io = |e| fail("io", format!("could not update usage counts: {e}"));
    let _guard = if matches!(arg, Some("on" | "off")) { Some(lock(&path).map_err(io)?) } else { None };
    let mut v = read(&path);
    match arg {
        Some("off") => {
            // Off forgets the id and what was waiting to be sent.
            write(&path, &json!({ "v": STATE_VERSION, "enabled": false, "noticed": true })).map_err(io)?;
            Ok("usage counting is off; nothing more is counted or sent\n".into())
        }
        Some("on") => {
            v["enabled"] = json!(true);
            v["noticed"] = json!(true);
            write(&path, &v).map_err(io)?;
            Ok(match blocked() { Some(why) => format!("usage counting is on, but nothing is counted while {why}\n"), None => "usage counting is on\n".into() })
        }
        None | Some("status") => {
            let on = v.get("enabled").and_then(Value::as_bool) != Some(false);
            let mut out = match (on, blocked()) {
                (false, _) => "usage counting: off (`qingyu telemetry on` turns it on)\n".to_string(),
                (true, Some(why)) => format!("usage counting: off while {why}\n"),
                (true, None) => "usage counting: on (`qingyu telemetry off` turns it off)\n".to_string(),
            };
            out += &format!("counts kept in {}\n", path.display());
            if let Some(id) = v.get("id").and_then(Value::as_str) { out += &format!("id {id}\n"); }
            for (k, d) in v.get("days").and_then(Value::as_object).into_iter().flatten() {
                out += &format!("  {k}: {} runs, {} failed  {}\n", d["runs"], d["errors"], d["commands"]);
            }
            out += "sent to QingYu's TelemetryDeck app: hashed installation ID, version, platform, architecture and the daily counts above\n";
            Ok(out)
        }
        Some(x) => Err(fail("usage", format!("telemetry {x}: use on, off or status"))),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_days() {
        assert_eq!(super::utc_day(0), "1970-01-01");
        assert_eq!(super::utc_day(951_782_400), "2000-02-29");
        assert_eq!(super::utc_day(1_795_320_000), "2026-11-22");
    }

    #[test]
    fn names_only() {
        let n = |s: &str| super::name(&s.split(' ').map(String::from).collect::<Vec<_>>());
        assert_eq!(n("table add 书单 --set a=1"), "table add");
        assert_eq!(n("--json read 周报#3"), "read");
        assert_eq!(n("cat x"), "read");
        assert_eq!(n("secret-thing"), "other");
    }
}
