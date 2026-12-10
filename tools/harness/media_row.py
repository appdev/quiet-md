"""Pictures side by side, the default width of new pictures and a video's cover (group report, 2026-12-09:
「插入视频无法播放，也显示不出预览封面」「一行无法插入多张图片，图片大小无法预设」).

In a scratch library with 设置 › 编辑 › 插入图片的默认宽度 at 页宽的一半: a picture dragged in from the Finder
onto another's right edge makes a row of two (a grid, each in a column), the new one half the page wide; one
dropped between paragraphs comes in half the page wide too; a picture pressed and dragged by itself (not its
handle) onto the row's right edge makes it three. The video's card shows its first frame (macOS: Quick Look's
thumbnail), the play button and what a click does (shots `video`). Build with --release --features devtools,
then run this file. Needs Pillow and ffmpeg. SHOTS_DIR keeps the screenshots.
"""
from pathlib import Path
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

from PIL import Image, ImageDraw

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-media-row-"))
src, drop = work / "source", work / "drop"
(src / ".assets").mkdir(parents=True)
(src / ".quiet").mkdir()
drop.mkdir()
im = Image.new("RGB", (600, 300), (70, 130, 200)); ImageDraw.Draw(im).ellipse((200, 50, 400, 250), fill=(250, 200, 60)); im.save(src / ".assets" / "a.png")
im = Image.new("RGB", (400, 300), (200, 80, 90)); ImageDraw.Draw(im).rectangle((100, 80, 300, 220), fill=(240, 240, 240)); im.save(drop / "b.png")
Image.new("RGB", (1600, 900), (60, 170, 110)).save(drop / "wide.png")
subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=640x360:rate=25:duration=3", "-c:v", "libx264", "-pix_fmt", "yuv420p", str(src / ".assets" / "clip.mp4")], check=True)
(src / ".quiet" / "preferences.json").write_text(json.dumps({"theme": "craft", "appearance": "light", "english": False, "seen_version": "9.9.9",
                                                             "auto_update": False, "quick_hotkey": False, "image_width": "half"}))
(src / "媒体.xml").write_text('<title>媒体</title>\n<p>上面一段文字。</p>\n<img path=".assets/a.png" align="left"/>\n<p>中间一段文字。</p>\n'
                            '<figure view-type="Preview" align="left"><source path=".assets/clip.mp4" name="record_20261209_143726_145.mp4"/></figure>\n<p>最后一段。</p>\n<p></p>\n')


def run(name, source, steps):
    script = work / f"{name}.txt"
    script.write_text("resize 1280 800\nwait 2500\nrow 媒体\nwait 3000\nmove 1260 780\n" + steps + "\nkey cmd-s\nwait 1500\nquit\n")
    out = work / name
    assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
    return out, (out / "lib" / "媒体.xml").read_text()


# At 1280 × 800 the picture spans about x 370–970, y 240–540; the page is 820 wide.
first, xml = run("drop", src, f"""filedrag 950 380 {drop / 'b.png'}
filedrop 950 380
wait 2500
filedrag 500 760 {drop / 'wide.png'}
filedrop 500 760
wait 2500
move 1260 780
shot row
click 1000 216
wheel 800 500 900
wait 300
wheel 800 500 900
wait 2500
move 1260 780
wait 500
shot video""")
fails = []
grid = re.search(r"<grid>(.*?)</grid>", xml, re.S)
if not grid or grid.group(1).count("<column") != 2 or not re.search(r"<column[^>]*>\s*<img path=\".assets/a.png\".*?<column[^>]*>\s*<img src=\"[^\"]*b.png\" width=\"410\"", grid.group(1), re.S):
    fails.append(f"a picture dropped on the other's right edge isn't beside it, half the page wide:\n{xml}")
if not re.search(r"<img src=\"[^\"]*wide.png\" width=\"410\"", xml):
    fails.append(f"a dropped picture doesn't come in half the page wide:\n{xml}")
# The cover: the video's card is not just a dark box (testsrc's colour bars).
v = Image.open(first / "video.png").convert("RGB")
w, h = v.size
colours = {v.getpixel((x, y)) for x in range(w * 3 // 10, w * 9 // 10, w // 40) for y in range(h // 10, h // 2, h // 40)}
if len(colours) < 6:
    fails.append(f"the video shows no cover ({first}/video.png)")

body = work / "body"
shutil.copytree(first / "lib", body)
second, xml2 = run("body", body, """move 780 700
wait 300
down 780 700
dragto 790 690
wait 100
dragto 900 600
wait 100
dragto 1100 450
wait 100
dragto 1175 400
wait 600
shot dragging
up 1175 400
wait 1500
move 1260 780
wait 500
shot three""")
grid2 = re.search(r"<grid>(.*?)</grid>", xml2, re.S)
if not grid2 or grid2.group(1).count("<column") != 3 or "wide.png" not in grid2.group(1):
    fails.append(f"a picture dragged by itself onto the row's edge didn't join it:\n{xml2}")
if os.environ.get("SHOTS_DIR"):
    for out in (first, second):
        for p in out.glob("*.png"):
            shutil.copy(p, Path(os.environ["SHOTS_DIR"]) / p.name)
assert not fails, "\n".join(fails)
print(f"media row: pictures side by side, new pictures half the page wide, the video's cover ({work})")
