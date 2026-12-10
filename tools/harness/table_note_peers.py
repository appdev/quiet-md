"""A note open in two places at once keeps every word (#488, item 13 of its report).

A 数据表's 笔记 cell opens its note in 记录详情; the same note can be open as a page in another
window. The two are one document: what is typed in either shows in the other, and each save
writes what both hold. In turns, in a scratch library: the note opened in a window of its own
(在新窗口中打开), then in the main window's 记录详情, or the other way round; written in the
panel, then in the window, then in the panel again, each save landing before the next is typed.
The note's file must hold all three (the screenshots `page` and `panel` show each place).

Build with --release --features devtools (and the `quiet` CLI beside it), then run this file.
FDL_BIN selects another build; PEERS_CASES (window-first, panel-first) the cases.
"""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-table-note-peers-"))
source = work / "source"
(source / "docs").mkdir(parents=True)
(source / "index.json").write_text("{}")
(source / "preferences.json").write_text(json.dumps({"appearance": "light", "english": False, "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}))
db = sqlite3.connect(source / "书单.sqlite")
db.executescript("""CREATE TABLE "书单" ("书名" TEXT, "作者" TEXT); INSERT INTO "书单" VALUES ('三体','刘慈欣');""")
db.executescript("""CREATE TABLE _tables (id INTEGER PRIMARY KEY, name TEXT, position INTEGER, next_auto INTEGER);
CREATE TABLE _fields (id INTEGER PRIMARY KEY, table_id INTEGER, table_name TEXT, name TEXT, position INTEGER, type TEXT, options TEXT, description TEXT);
CREATE TABLE _views (id INTEGER PRIMARY KEY, table_id INTEGER, table_name TEXT, name TEXT, position INTEGER, type TEXT, config TEXT);
CREATE TABLE _meta (key TEXT PRIMARY KEY, value TEXT); INSERT INTO _meta VALUES ('format', '2'), ('app', 'Quiet.md');""")
db.commit()
db.close()

# as table_note.py: a 1300×850 window, light, Chinese
NOTE_1, NOTE_BODY = "845 141", "885 573"
PAGE_BODY = "700 400"          # below the text of the note as a page, in its own window


def run(name, commands, library):
    folder = work / name
    script = work / f"{name}.txt"
    script.write_text(f"resize 1300 850\nwait 1500\nmove 1200 800\n{commands}\nwait 600\nmove 1200 800\nshot end\nquit\n")
    subprocess.run([sys.executable, str(here / "run.py"), str(script), str(library), str(folder)], env=dict(os.environ, FDL_NOBLINK="1"), check=True, timeout=180)
    return folder


source = run("column", "row 书单\nwait 1200\n", source) / "lib"
cli = Path(os.environ.get("FDL_BIN") or here.parent.parent / "target" / "release" / "quiet_md").with_name("qingyu")
subprocess.run([str(cli), "table", "field", "add", "书单", "读书笔记", "--type", "note", "--after", "作者"], env=dict(os.environ, QUIET_MD_HOME=str(source)), check=True, capture_output=True)
# the note made from its empty cell (F2, then Enter on 新建笔记)
source = run("note", "row 书单\nwait 1200\nclick 845 141\nwait 200\nkey f2\nwait 600\nkey enter\nwait 1500\n", source) / "lib"
note = source / "书单 · 笔记" / "三体.xml"
assert note.exists(), sorted(str(p.relative_to(source)) for p in source.rglob("*.xml"))

PANEL = f"""window 0
click {NOTE_BODY}
key cmd-down
key enter
type {{}}
wait 1800
"""
PAGE = f"""window 1
click {PAGE_BODY}
key cmd-down
key enter
type {{}}
wait 1800
"""
WINDOW = """hoverrow 书单 · 笔记
wait 700
click 30 90
wait 1000
rrow 三体
wait 600
row 在新窗口中打开
wait 1500
windows 2
window 1
wait 500
showing 三体
"""
TABLE = f"""window 0
row 书单
wait 1200
dclick {NOTE_1}
wait 1200
"""
# the page's window first, then 记录详情; and 记录详情 first (written in), then the window
cases = {
    "window-first": WINDOW + TABLE + PANEL.format("面板第一段") + PAGE.format("窗口一段"),
    "panel-first": TABLE + PANEL.format("面板第一段") + WINDOW + PAGE.format("窗口一段"),
}
for name, first in [c for c in cases.items() if c[0] in os.environ.get("PEERS_CASES", ",".join(cases)).split(",")]:
    out = run(name, first + f"window 1\nmove 1200 800\nshot page\n{PANEL.format('面板第二段')}\nmove 1200 800\nshot panel\n", source)
    text = (out / "lib" / "书单 · 笔记" / "三体.xml").read_text()
    missing = [w for w in ("面板第一段", "窗口一段", "面板第二段") if w not in text]
    assert not missing, f"{name}: lost {missing}: {text!r} (see {out})"
print("table note peers ok:", work)
