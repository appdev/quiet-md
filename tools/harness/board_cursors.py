"""The board's pointers (group report, 2026-12-09): the hand tool shows an open hand over the
canvas and a closed one while it drags, the eraser hides the system pointer (`CursorStyle::None`,
GPUI patch 0101) and draws a ring at it instead, sized to what it erases, which goes over the
toolbar; the selection tool is back on the arrow. Windows draws the two hands itself (patch 0101):
this run checks what the window asks for, not the platform's picture.

Build with --release --features devtools, then run this file (FDL_BIN selects another build). The
`pointer` step logs what the window asks for at a point (patch 0049 `Window::cursor_style_at`),
nothing moves the real mouse. The ring itself is drawn only while the window is the active one
(macOS shows its own arrow over an inactive window), which a scripted window never is: check it by
hand, 10pt across at 100% and over the canvas only. The run's folder is printed at the end (or
BOARD_CURSORS_OUT).
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(os.environ.get("BOARD_CURSORS_OUT") or tempfile.mkdtemp(prefix="quiet-board-cursors-"))
work.mkdir(parents=True, exist_ok=True)
CANVAS, TOOLBAR = (520, 420), (520, 30)
# (step, what the window must ask for there)
PROBES = [
    ("hand-hover", "OpenHand"), ("hand-drag", "ClosedHand"), ("hand-up", "OpenHand"),
    ("eraser-hover", "None"), ("eraser-drag", "None"), ("eraser-toolbar", "!None"), ("select", "Arrow"),
]

x, y = CANVAS
steps = f"""resize 1040 760
wait 500
move 700 700
wait 1500
row lib
wait 800
anchor create-folder
wait 300
row Board
wait 1200
key cmd-\\
wait 600
origin board
key h
move {x} {y}
wait 200
pointer {x} {y}
down {x} {y}
dragto {x + 40} {y + 20}
wait 200
pointer {x + 40} {y + 20}
up {x + 40} {y + 20}
wait 200
pointer {x + 40} {y + 20}
key e
move {x} {y}
wait 300
pointer {x} {y}
down {x} {y}
dragto {x + 40} {y + 20}
wait 200
pointer {x + 40} {y + 20}
up {x + 40} {y + 20}
wait 200
pointer {TOOLBAR[0]} {TOOLBAR[1]}
key v
move {x} {y}
wait 200
pointer {x} {y}
quit
"""
lib = work / "source"
out = work / "run"
out.mkdir(exist_ok=True)
shutil.rmtree(lib, ignore_errors=True)
shutil.copytree(here / "lib_clean", lib)
(lib / "preferences.json").write_text(json.dumps({"appearance": "light", "english": True, "seen_version": "9.9.9"}))
(work / "script.txt").write_text(steps)
subprocess.run([sys.executable, str(here / "run.py"), str(work / "script.txt"), str(lib), str(out)], check=True, timeout=180)
log = (out / "log").read_text(errors="replace")
got = re.findall(r"devtools: pointer \S+ \S+ (\S+)", log)
fail = len(got) != len(PROBES)
for (name, want), have in zip(PROBES, got):
    ok = have != want[1:] if want.startswith("!") else have == want
    fail |= not ok
    print(f"{'ok  ' if ok else 'FAIL'} {name}: {have} (want {want})")

print(work)
sys.exit(1 if fail else 0)
