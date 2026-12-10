#!/usr/bin/env python3
"""Send QingYu's public distribution totals to TelemetryDeck."""

import argparse
from datetime import datetime, timedelta, timezone
import json
import os
from pathlib import Path
import re
import sys
from urllib.request import Request, urlopen

REPO = "appdev/QingYu"
SITE = "qynotes.com"
DOWNLOAD = "download.qynotes.com"
APP_ID = "FD2AA2A4-4112-43B3-AEBE-8C240A77E048"
GITHUB = f"https://api.github.com/repos/{REPO}"
CLOUDFLARE = "https://api.cloudflare.com/client/v4/graphql"
INGEST = "https://nom.telemetrydeck.com/v2/namespace/qynotes.com/"
ASSET = re.compile(r"QingYu_\d+\.\d+\.\d+_(?:darwin_(?:aarch64|x64)\.dmg|"
                   r"windows_x64-setup\.exe|linux_amd64\.(?:AppImage|deb)|android_arm64\.apk|docker_linux_(?:amd64|arm64)\.tar\.gz)")
CDN_ASSET = re.compile(r"/download/files/[0-9a-f]{64}/" + ASSET.pattern)
GPUI_ASSET = re.compile(r"/quiet-md/(?:latest|v\d+\.\d+\.\d+(?:-r\d+)?)/quiet-md-(?:\d+\.\d+\.\d+-)?"
                        r"(?:macos-(?:arm64|x86_64)\.(?:dmg|zip)|windows-x64-setup\.exe|x86_64\.AppImage|android-arm64\.apk)")
UPDATE = re.compile(r"/quiet-md/latest/update-(macos-arm64|macos-x86_64|windows-x64|linux-x86_64)\.json")
QUERY = """query Distribution($zone: String!, $host: String!, $from: Time!, $to: Time!) {
  viewer { zones(filter: {zoneTag: $zone}) {
    httpRequestsAdaptiveGroups(limit: 5000, filter: {
      datetime_geq: $from, datetime_lt: $to, clientRequestHTTPHost: $host,
      clientRequestHTTPMethodName: "GET", requestSource: "eyeball"
    }) {
      count
      dimensions {clientRequestPath edgeResponseStatus}
    }
  } }
}"""


def request(url, *, token=None, body=None):
    headers = {"User-Agent": "QingYu-Distribution-Analytics", "Accept": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    if body is not None:
        headers["Content-Type"] = "application/json; charset=utf-8"
    with urlopen(Request(url, data=None if body is None else json.dumps(body).encode(), headers=headers), timeout=25) as response:
        return response.status, response.read()


def signal(kind, day, value, **dimensions):
    return {
        "appID": APP_ID, "clientUser": "qingyu-distribution-collector",
        "type": f"Distribution.{kind}", "receivedAt": f"{day}T00:00:00Z", "floatValue": value,
        "payload": {"QingYu.Distribution.day": str(day),
                    **{f"QingYu.Distribution.{k}": v for k, v in dimensions.items()}},
    }


def github_signals(day, token):
    repo = json.loads(request(GITHUB, token=token)[1])
    if repo["full_name"] != REPO:
        raise ValueError("GitHub returned a different repository")
    result = [signal(kind, day, repo[key]) for kind, key in (
        ("githubStars", "stargazers_count"), ("githubForks", "forks_count"),
        ("githubWatchers", "subscribers_count"), ("githubOpenIssuesAndPulls", "open_issues_count"))]
    totals = {}
    for page in range(1, 11):
        releases = json.loads(request(f"{GITHUB}/releases?per_page=100&page={page}", token=token)[1])
        for release in releases:
            if release["draft"] or release["prerelease"]:
                continue
            for asset in release["assets"]:
                if ASSET.fullmatch(asset["name"]):
                    name = asset["name"].split("_", 2)[2]
                    totals[name] = totals.get(name, 0) + asset["download_count"]
        if len(releases) < 100:
            return result + [signal("githubDownloadsTotal", day, count, package=name)
                             for name, count in sorted(totals.items())]
    raise ValueError("GitHub release pagination limit reached")


def cloudflare_rows(host, start, end, zone, token):
    status, body = request(CLOUDFLARE, token=token, body={
        "query": QUERY,
        "variables": {"zone": zone, "from": start.isoformat(), "to": end.isoformat(), "host": host},
    })
    data = json.loads(body)
    if status != 200 or data.get("errors"):
        message = next((e["message"] for e in data.get("errors", []) if "message" in e), f"HTTP {status}")
        raise ValueError(f"Cloudflare Analytics rejected the query for {host}: {message}")
    zones = data["data"]["viewer"]["zones"]
    if len(zones) != 1:
        raise ValueError("Cloudflare did not return the configured zone")
    rows = zones[0]["httpRequestsAdaptiveGroups"]
    if len(rows) == 5000:
        if end - start <= timedelta(minutes=1):
            raise ValueError(f"Cloudflare results truncated for {host}")
        middle = start + (end - start) / 2
        return cloudflare_rows(host, start, middle, zone, token) + cloudflare_rows(host, middle, end, zone, token)
    return rows


def edge_signals(day, site, downloads):
    home = sum(row["count"] for row in site
               if row["dimensions"]["edgeResponseStatus"] == 200
               and row["dimensions"]["clientRequestPath"] in {"/", "/en/"})
    packages = updates = 0
    for row in downloads:
        path = row["dimensions"]["clientRequestPath"]
        status = row["dimensions"]["edgeResponseStatus"]
        if status in {200, 206} and (CDN_ASSET.fullmatch(path) or GPUI_ASSET.fullmatch(path)):
            packages += row["count"]
        if UPDATE.fullmatch(path):
            updates += row["count"]
    return [signal("siteHomeRequests", day, home), signal("cdnPackageRequests", day, packages),
            signal("gpuiUpdateManifestRequests", day, updates)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", choices=("all", "github", "edge"), default="all")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--send", action="store_true", help="write production signals")
    mode.add_argument("--test-mode", action="store_true", help="write signals in TelemetryDeck Test Mode")
    args = parser.parse_args()
    today = datetime.now(timezone.utc).date()
    end = datetime.combine(today, datetime.min.time(), tzinfo=timezone.utc)
    start = end - timedelta(days=1)
    batches = []
    if args.source in {"all", "github"}:
        batches.append(github_signals(today, os.environ.get("GITHUB_TOKEN")))
    if args.source in {"all", "edge"}:
        zone = os.environ.get("QINGYU_CF_ZONE_ID")
        token = os.environ.get("QINGYU_CF_ANALYTICS_TOKEN")
        if not token and os.environ.get("CREDENTIALS_DIRECTORY"):
            token = (Path(os.environ["CREDENTIALS_DIRECTORY"]) / "cloudflare-token").read_text().strip()
        if not zone or not re.fullmatch(r"[a-f0-9]{32}", zone) or not token:
            raise ValueError("Cloudflare requires QINGYU_CF_ZONE_ID and QINGYU_CF_ANALYTICS_TOKEN for qynotes.com")
        domains = json.loads(request(f"https://api.cloudflare.com/client/v4/zones/{zone}", token=token)[1])
        if domains["result"]["name"] != SITE:
            raise ValueError("Configured Cloudflare zone does not belong to qynotes.com")
        batches.append(edge_signals(start.date(), cloudflare_rows(SITE, start, end, zone, token),
                                    cloudflare_rows(DOWNLOAD, start, end, zone, token)))
    signals = [event for batch in batches for event in batch]
    if args.send or args.test_mode:
        for event in signals:
            event["isTestMode"] = args.test_mode
        status, response = request(INGEST, body=signals)
        if status != 200 or response.strip() != b"OK":
            raise ValueError(f"TelemetryDeck did not accept the batch (HTTP {status})")
        print(f"TelemetryDeck accepted {len(signals)} distribution signals")
    else:
        print(json.dumps(signals, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(str(error))
