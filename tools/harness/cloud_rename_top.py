"""A synced top-level folder renamed in the app syncs on from its new place (staging).

Build with --release --features devtools (and the `quiet` CLI beside it), then run with
QUIET_CLOUD_TEST_SECRET set (the staging test sign-in, docs/testing/cloud-sync-matrix.md).
A temporary folder Notes is signed in and turned on with the CLI (a session of its own in a
temporary QUIET_CLOUD_HOME, staging), the app opened on it renames it to 工作 from its heading's
「…」 and a line is typed into its page. Its sync thread watched the old place; now:

- the line reaches the cloud: a second device (another CLI home) clones the library and finds it;
- the library is called 工作 in the cloud too (the web and a phone name their folder after it);
- the app's log never says the folder isn't there.

Everything is in a temporary folder with a temporary HOME; the user's library and keychain are
not touched. The app window is parked at the screen's outer edge as every harness run.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import uuid

here = Path(__file__).resolve().parent
repo = here.parent.parent
secret = os.environ.get("QUIET_CLOUD_TEST_SECRET")
if not secret: sys.exit("QUIET_CLOUD_TEST_SECRET is needed (staging's test sign-in)")
API = os.environ.get("QUIET_CLOUD_API", "https://staging.api.quiet.md")
work = Path(tempfile.mkdtemp(prefix="quiet-cloud-rename-"))
PREFS = json.dumps({"appearance": "light", "english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False})
app = os.environ.get("FDL_BIN") or str(repo / "target" / "release" / "quiet_md")
cli = str(Path(app).with_name("qingyu"))
email = f"rename-{uuid.uuid4().hex[:10]}@test.quiet.md"

lib = work / "lib" / "Notes"
(lib / ".quiet").mkdir(parents=True)
(lib / ".quiet" / "preferences.json").write_text(PREFS)
(lib / "Page.md").write_text("# Page\n\nfirst line\n")
folders = work / "folders.json"
folders.write_text(json.dumps({"v": 1, "folders": [{"key": "k-notes", "path": str(lib), "added": 1}]}))
(work / "home").mkdir()
base = {"HOME": str(work / "home"), "PATH": "/usr/bin:/bin", "QUIET_CLOUD_API": API, "QUIET_CLOUD_HOME": str(work / "cloud"),
        "QUIET_MD_HOME": str(lib), "QUIET_MD_FOLDERS": str(folders), "QUIET_CLOUD_TEST_SECRET": secret, "QUIET_CLOUD_TEST_EMAIL": email}
if "TMPDIR" in os.environ: base["TMPDIR"] = os.environ["TMPDIR"]


def quiet(*args, env=base):
    r = subprocess.run([cli, *args], env=env, capture_output=True, text=True, timeout=120)
    assert r.returncode == 0, f"quiet {' '.join(args)}: {r.stdout}{r.stderr}"
    return r.stdout


quiet("sync", "login")
on = json.loads(quiet("sync", "on", str(lib), "--json").strip().splitlines()[-1])
library = on["library"]
print("library", library, "for", email)

script = "\n".join([
    "resize 1300 850", "wait 300", "move 700 500",
    # the first look at the folder (synced already by the CLI)
    "wait 4000",
    "rrow Notes", "wait 300", "row Rename", "wait 300", "key cmd-a", "type 工作", "key enter", "wait 2500",
    "row Page", "wait 800", "click 700 237", "wait 200", "key cmd-down", "key enter", "type typed after the rename", "wait 1500",
    # saved, and synced (1.5 s after the last edit; the live feed and a slow link aside)
    "wait 12000", "shot after", "quit",
]) + "\n"
(work / "s.txt").write_text(script)
env = dict(base, FDL_SCRIPT=str(work / "s.txt"), FDL_SHOTS=str(work), FDL_NOBLINK="1")
code = subprocess.run(app, env=env, cwd=work, stdout=open(work / "log", "w"), stderr=subprocess.STDOUT, timeout=240).returncode
log = (work / "log").read_text(errors="replace")
assert code == 0, f"exit {code}: {log[-1500:]}"
renamed = work / "lib" / "工作"
# (the run's own settings go to QUIET_MD_HOME, the old place, at quit: nothing of the folder's)
left = [p.relative_to(lib).as_posix() for p in lib.rglob("*") if p.is_file()] if lib.exists() else []
assert renamed.is_dir() and left in ([], [".quiet/settings.json"]), f"not renamed on disk: {left}"
assert "typed after the rename" in (renamed / "Page.md").read_text(), (renamed / "Page.md").read_text()
assert not re.search(r"is not there|isn't there|didn't sync", log), [l for l in log.splitlines() if "sync" in l][-10:]
# Still on (its threads stopped in the middle of a run once left it paused for good).
links = json.loads(next((work / "cloud").rglob("config.json")).read_text())["folders"]
assert [(Path(l["path"]).resolve(), l.get("paused", False)) for l in links if l["library"] == library] == [(renamed.resolve(), False)], links

# A second device: what the cloud has.
other = dict(base, QUIET_CLOUD_HOME=str(work / "cloud2"), QUIET_MD_HOME=str(work / "other"), QUIET_MD_FOLDERS=str(work / "folders2.json"))
(work / "other").mkdir()
(work / "folders2.json").write_text(json.dumps({"v": 1, "folders": []}))
quiet("sync", "login", env=other)
names = {l["id"]: l["name"] for l in json.loads(quiet("sync", "ls", "--json", env=other))["libraries"]}
assert names.get(library) == "工作", names
quiet("sync", "clone", library, str(work / "other" / "clone"), env=other)
got = (work / "other" / "clone" / "Page.md").read_text()
assert "typed after the rename" in got, got
print("ok: renamed to 工作, the edit after it reached the cloud, the library is called 工作;", work)
