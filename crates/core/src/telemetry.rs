//! TelemetryDeck's daily signal format, shared by the app and CLI.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::process::{Child, Command, Stdio};

const APP_ID: &str = "FD2AA2A4-4112-43B3-AEBE-8C240A77E048";
pub const URL: &str = "https://nom.telemetrydeck.com/v2/namespace/qynotes.com/";
pub const STATE_VERSION: u64 = 2;

pub fn utc_day(secs: u64) -> String {
    let z = (secs / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

pub fn client_user(id: &Value) -> Option<String> {
    let id = uuid::Uuid::parse_str(id.as_str()?).ok()?;
    let hash = Sha256::digest(format!("{APP_ID}:{id}"));
    Some(format!("{hash:x}"))
}

pub fn signal(user: &str, day: &str, version: &str, kind: &str, count: u64) -> Value {
    json!({
        "appID": APP_ID, "clientUser": user, "type": kind, "floatValue": count,
        "receivedAt": format!("{day}T00:00:00Z"),
        "payload": {
            "QingYu.Usage.day": day,
            "TelemetryDeck.AppInfo.version": version,
            "TelemetryDeck.Device.platform": std::env::consts::OS,
            "TelemetryDeck.Device.architecture": std::env::consts::ARCH,
        },
    })
}

/// The local test transport requires both a private state file and a loopback endpoint.
pub fn endpoint(custom_state: bool) -> Option<(String, bool)> {
    match (custom_state, std::env::var_os("QUIET_TELEMETRY_URL")) {
        (false, None) => Some((URL.into(), false)),
        (true, Some(url)) => {
            let url: url::Url = url.to_str()?.parse().ok()?;
            let loopback = match url.host()? { url::Host::Ipv4(ip) => ip.is_loopback(), url::Host::Ipv6(ip) => ip.is_loopback(), _ => false };
            (loopback && url.scheme() == "http").then(|| (url.to_string(), true))
        }
        _ => None,
    }
}

pub fn post(mut command: Command, url: &str, testing: bool, signals: Vec<Value>) -> std::io::Result<Child> {
    let body = serde_json::to_vec(&signals)?;
    command.args(["-fsS", "--max-redirs", "0", "--max-time", "20", "--write-out", "\n%{http_code}",
        "--proto", if testing { "=http" } else { "=https" }, "-H", "content-type: application/json; charset=utf-8",
        "--data-binary", "@-", url]);
    if testing { command.args(["--noproxy", "*"]); }
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn()?;
    if let Err(error) = child.stdin.take().map_or(Ok(()), |mut stdin| stdin.write_all(&body)) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

pub fn accepted(child: Child) -> bool {
    child.wait_with_output().is_ok_and(|o| o.status.success() && o.stdout.ends_with(b"\n200"))
}
