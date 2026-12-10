"""The pointer over every control (docs/design/DESIGN_SYSTEM.md「指针」): the hand on controls, the
arrow on rows and on what is disabled, the I-beam on text, a grab on what drags, a resize on edges.

Build with --release --features devtools (and the `quiet` CLI beside it: `cargo build --release
-p quiet_cli` or `scripts/check.sh` builds it), then run this file. FDL_BIN selects another build.
Each case draws a screen and maps the pointer the window asks for every 4 points (the `pointers`
step, GPUI patch 0049 `Window::cursor_style_at`, so nothing has to move the real mouse), then
paints the map over the screenshot: hand blue, I-beam green, grab orange, resize purple, anything
else red, the arrow left clear. It checks the probes below and leaves the maps in the printed folder.

  gallery   every page of the 组件库 (QUIET_MD_COMPONENTS)
  page      a page of the review document: sidebar, header, editor
  table     a 数据表 with a select, a checkbox and a rating column, its 筛选 panel open

Pass case names to run only those. A control found on the arrow fails the run; so does a row on the hand.
Requires Pillow.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from PIL import Image

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-pointers-"))
W, H = 1300, 850
STEP = 4
binary = os.environ.get("FDL_BIN") or str(here.parent.parent / "target" / "release" / "quiet_md")
TINT = {"h": (37, 99, 235), "i": (22, 163, 74), "g": (234, 88, 12), "G": (234, 88, 12), "r": (147, 51, 234), "x": (220, 38, 38)}
NAME = {".": "arrow", "h": "hand", "i": "I-beam", "g": "grab", "G": "grabbing", "r": "resize", "x": "other"}

# the 组件库's pages, in its list (src/gallery/mod.rs PAGES), and where the first one sits
GALLERY = ["按钮", "输入", "选择控件", "标签", "菜单", "对话框", "卡片", "提示", "面板", "工具栏", "表格", "记录详情", "单元格编辑器", "编辑器工具条"]
LIST_X, LIST_Y, LIST_DY = 31, 66, 36

# (case, shot, x, y, what is there, the pointer it must show)
PROBES = [
    ("gallery", "g00-按钮", 255, 211, "primary button", "h"),
    ("gallery", "g00-按钮", 1099, 819, "disabled button", "."),
    ("gallery", "g00-按钮", 1135, 26, "look segment", "h"),
    ("gallery", "g08-面板", 322, 284, "filter field select", "h"),
    ("gallery", "g08-面板", 627, 325, "filter value text field", "i"),
    ("gallery", "g08-面板", 482, 545, "field-config switch", "h"),
    ("gallery", "g08-面板", 621, 530, "colour swatch", "h"),
    ("table", "table", 436, 185, "text cell", "."),
    ("table", "table", 845, 149, "select cell", "."),
    ("table", "table", 1030, 149, "checkbox cell", "h"),
    ("table", "table-row", 1136, 149, "rating star", "h"),
    ("table", "table", 763, 257, "add record bar", "h"),
    ("table", "table", 582, 164, "column resize grip", "r"),
    ("table", "table", 766, 69, "toolbar Fields", "h"),
    ("table", "table", 109, 90, "sidebar row", "."),
    ("table", "table-row", 295, 149, "row drag grip", "g"),
    ("table", "table-row", 333, 149, "row expand", "h"),
    ("page", "page", 387, 553, "to-do checkbox", "h"),
    ("page", "page", 600, 327, "body text", "i"),
    ("page", "page", 1205, 24, "header + button", "h"),
    ("page", "page", 109, 90, "sidebar row", "."),
]

failures = []


def run(name, steps, lib, env_extra=None):
    out = work / name
    out.mkdir(parents=True, exist_ok=True)
    script = out / "s.txt"
    script.write_text(f"resize {W} {H}\nwait 300\nmove {W - 6} {H - 6}\nwait 1200\n" + steps + "\nquit\n")
    env = {"HOME": os.path.expanduser("~"), "QUIET_MD_HOME": str(lib), "FDL_SCRIPT": str(script), "FDL_SHOTS": str(out),
           "PATH": "/usr/bin:/bin", "FDL_NOBLINK": "1", **(env_extra or {})}
    log = out / "log"
    code = subprocess.run(binary, env=env, cwd=out, stdout=open(log, "w"), stderr=subprocess.STDOUT, timeout=300).returncode
    if code: sys.exit(f"{name}: quiet_md exited with {code}; see {log}")
    return out


def snap(name):
    """A screenshot and the pointer map of the screen as it is."""
    return f"wait 400\nshot {name}\npointers {name} {STEP}\n"


def overlay(out, name):
    im = Image.open(out / f"{name}.png").convert("RGB")
    head, *rows = (out / f"{name}.pointers").read_text().splitlines()
    step, w, h = float(head.split()[0]), int(head.split()[1]), int(head.split()[2])
    s = im.width / W
    tint = Image.new("RGB", im.size)
    mask = Image.new("L", im.size, 0)
    for r, line in enumerate(rows[:h]):
        for c, ch in enumerate(line[:w]):
            if ch in TINT:
                box = (round(c * step * s), round(r * step * s), round((c + 1) * step * s), round((r + 1) * step * s))
                tint.paste(TINT[ch], box)
                mask.paste(110, box)
    im.paste(tint, (0, 0), mask)
    im.save(out / f"{name}-pointers.png")
    return rows, step


def at(rows, step, x, y):
    r, c = int(y / step), int(x / step)
    return rows[r][c] if r < len(rows) and c < len(rows[r]) else "?"


def check(case, out):
    for (k, shot, x, y, what, want) in PROBES:
        if k != case: continue
        rows, step = overlay(out, shot) if not (out / f"{shot}-pointers.png").exists() else (None, None)
        if rows is None:
            head, *rows = (out / f"{shot}.pointers").read_text().splitlines()
            step = float(head.split()[0])
        got = at(rows, step, x, y)
        ok = got == want
        print(f"{'ok  ' if ok else 'FAIL'} {case}/{shot} {what} ({x},{y}): {NAME.get(got, got)}" + ("" if ok else f", want {NAME[want]}"))
        if not ok: failures.append(f"{case}/{shot} {what}")


def gallery():
    lib = work / "gallery-lib"
    lib.mkdir(exist_ok=True)
    steps = ""
    for i, page in enumerate(GALLERY):
        steps += f"click {LIST_X} {LIST_Y + i * LIST_DY}\nmove {W - 6} {H - 6}\n" + snap(f"g{i:02}-{page}")
    out = run("gallery", steps, lib, {"QUIET_MD_COMPONENTS": "1"})
    for i, page in enumerate(GALLERY): overlay(out, f"g{i:02}-{page}")
    check("gallery", out)
    return out


def page():
    lib = work / "page-lib" / "Quiet Notes"
    lib.parent.mkdir(exist_ok=True)
    subprocess.run(["cp", "-R", str(here / "lib_clean"), str(lib)], check=True)
    out = run("page", snap("page") + "hoverrow 全部 Block 样式审查\n" + snap("page-row"), lib)
    overlay(out, "page"); overlay(out, "page-row")
    check("page", out)
    return out


def table():
    lib = work / "table-lib"
    lib.mkdir(exist_ok=True)
    (lib / "preferences.json").write_text(json.dumps({"appearance": "light", "english": False, "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}))
    q = lambda *a: subprocess.run([str(Path(binary).with_name("qingyu")), *a], env=dict(os.environ, QUIET_MD_HOME=str(lib)), check=True, capture_output=True)
    q("new", "书单", "--kind", "table", "--fields", "书名,作者")
    q("table", "field", "add", "书单", "状态", "--type", "single_select", "--options", "想读,在读,读完")
    q("table", "field", "add", "书单", "读完", "--type", "checkbox")
    q("table", "field", "add", "书单", "评分", "--type", "rating")
    for row in (("三体", "刘慈欣", "读完", "true", "5"), ("球状闪电", "刘慈欣", "在读", "false", "4"), ("献给阿尔吉侬的花束", "丹尼尔·凯斯", "想读", "false", "")):
        q("table", "add", "书单", *[x for k, v in zip(("书名", "作者", "状态", "读完", "评分"), row) if v for x in ("--set", f"{k}={v}")])
    out = run("table", "row 书单\nwait 1500\n" + snap("table") + f"move 300 141\n" + snap("table-row"), lib)
    overlay(out, "table"); overlay(out, "table-row")
    check("table", out)
    return out


CASES = {"gallery": gallery, "page": page, "table": table}
for name in sys.argv[1:] or CASES:
    print(name, "maps:", CASES[name]())
print("maps in", work)
if failures: sys.exit("pointer checks failed: " + ", ".join(failures))
