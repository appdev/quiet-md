"""Check real note exports on a 2× display, with an optional timed long-note run."""

import argparse
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from PIL import Image, ImageChops


HERE = Path(__file__).resolve().parent


def library(root, title, body, mode, theme="craft"):
    root.mkdir()
    (root / ".assets").mkdir()
    (root / ".quiet").mkdir()
    prefs = {"appearance": mode, "theme": theme, "feishu": theme == "feishu", "hide_outline": True,
             "spell_check": False, "grammar_check": False, "remote_images": True}
    (root / ".quiet/preferences.json").write_text(json.dumps(prefs))
    (root / f"{title}.xml").write_text(f"<title>{title}</title>\n{body}", encoding="utf-8")


def export(root, case, title, mode="light", parity=False, mark=True):
    steps = root / f"{case}.txt"
    width = "picturewidth\n" if parity else ""
    suffix = "" if mark else " unmarked"
    steps.write_text(f"wait 400\n{width}row {title}\nwait 300\nframe\nnotepicture {mode} export{suffix}\n")
    output = root / case
    env = dict(os.environ, FDL_FRAMES="1", FDL_NOBLINK="1")
    runner = """
import resource, runpy, sys
sys.argv = sys.argv[1:]
runpy.run_path(sys.argv[0], run_name='__main__')
peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
print(peak / (1024 ** (2 if sys.platform == 'darwin' else 1)))
"""
    result = subprocess.run([sys.executable, "-c", runner, str(HERE / "run.py"), str(steps),
                             str(root / f"{case}-notes"), str(output)], env=env, check=True, capture_output=True, text=True)
    log = (output / "log").read_text()
    match = re.search(r"note-picture editor=(\S+) scale=(\S+) body=(\S+) preview=(\d+)x(\d+) fades=(\w+) elapsed-ms=(\S+)", log)
    assert match, log
    width, scale, body, pw, ph, fades, elapsed = match.groups()
    width, scale, body = float(width), float(scale), float(body)
    pixels_per_unit = body / 352 * scale
    busy = re.findall(r"busy share-picture-(?:tile|layout) at \S+ (\S+)", log)
    image = Image.open(output / "export.png")
    assert abs(image.width - round(480 * pixels_per_unit)) <= 1
    assert round(360 * pixels_per_unit) - 1 <= image.height <= round(600 * pixels_per_unit) + 1
    assert 0 < int(pw) <= 608 and 0 < int(ph) <= 370 and (int(pw) == 608 or int(ph) == 370)
    assert abs(int(ph) - image.height * int(pw) / image.width) <= 1
    print(f"{case:12} {image.width}×{image.height:<6} preview {pw}×{ph:<4} "
          f"{float(elapsed):7.1f} ms  longest render pass {max(map(float, busy), default=0):5.1f} ms"
          f"  {float(result.stdout):.1f} MiB peak RSS  fades={fades}", flush=True)
    return output, image, log, (width, scale, body, fades == "true")


def ink(image, mode, box):
    return image.crop(box).convert("L").point(lambda v: 255 if (v < 150 if mode == "light" else v > 130) else 0)


def parity(root, mode):
    text = "The quick brown fox wraps at the same width in the editor and shared picture. " * 9
    library(root / f"{mode}-notes", "Picture parity", f"<p>{text}最后一行。</p>", mode)
    output, image, log, (width, scale, body_width, fades) = export(root, mode, "Picture parity", mode, parity=True, mark=False)
    assert abs(width - body_width) < 0.01 and abs(body_width - 419) < 1 and scale == 2 and not fades, (width, body_width, scale, fades)
    body = re.search(r"picture-body (\S+) (\S+) (\S+) (\S+)", log)
    assert body, log
    x, y, w, h = (round(2 * float(v)) for v in body.groups())
    with Image.open(output / "editor.png") as live:
        expected = ink(live, mode, (x, y, x + w, y + h))
    inset = round(body_width / 352 * 64 * scale)
    actual = ink(image, mode, (inset, inset, image.width - inset, image.height - inset - 1))
    rows = [y for y in range(actual.height) if actual.crop((0, y, actual.width, y + 1)).getbbox()]
    # The title's 24pt bottom padding exceeds every gap between the wrapped body lines.
    start = next(y for a, y in zip(rows, rows[1:]) if y - a > 32)
    actual = actual.crop((0, start, actual.width, actual.height))
    expected = expected.crop(expected.getbbox())
    actual = actual.crop(actual.getbbox())
    assert expected.size == actual.size, (expected.size, actual.size)
    difference = ImageChops.difference(expected, actual)
    difference.save(output / "ink-diff.png")
    assert difference.getbbox() is None, f"{mode}: {difference.histogram()[255]} different text pixels"


def remote_picture(root):
    encoded = io.BytesIO()
    pixel = (236, 31, 108)
    Image.new("RGB", (320, 120), pixel).save(encoded, format="PNG")
    requests = []

    class ImageServer(BaseHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            if self.path.startswith("/clipped-"):
                time.sleep(3)
                self.send_error(404)
                return
            until = time.monotonic() + 10
            run_log = root / "remote/log"
            while not (run_log.exists() and "devtools: frame " in run_log.read_text()):
                if time.monotonic() >= until:
                    self.send_error(504)
                    return
                time.sleep(0.02)
            # Keep the response pending through the first offscreen pass.
            time.sleep(0.5)
            body = encoded.getvalue()
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with ThreadingHTTPServer(("127.0.0.1", 0), ImageServer) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            url = f"http://127.0.0.1:{server.server_port}/delayed.png"
            library(root / "remote-notes", "Remote picture", f'<img src="{url}" width="320"/>', "light")
            _, image, log, _ = export(root, "remote", "Remote picture")
            assert sum(p[:3] == pixel for p in image.getdata()) > 10000
            assert requests == ["/delayed.png"], requests
            assert float(re.search(r"elapsed-ms=(\S+)", log).group(1)) > 250, log
            text = "\n".join(f"<p>Paragraph {index:02d} above the clipped images.</p>" for index in range(60))
            images = "\n".join(f'<img src="http://127.0.0.1:{server.server_port}/clipped-{index}.png" width="320"/>' for index in range(3))
            library(root / "remote-clipped-notes", "Clipped pictures", text + "\n" + images, "light")
            _, _, _, (_, _, _, fades) = export(root, "remote-clipped", "Clipped pictures")
            assert fades
            assert requests == ["/delayed.png"], f"Clipped pictures made HTTP requests: {requests}"
        finally:
            server.shutdown()


def benchmark(root):
    sizes = {}
    for case, count, theme, mark in (
        ("short", 3, "craft", True), ("medium", 175, "craft", True),
        ("long", 800, "craft", True), ("long-unmarked", 800, "craft", False),
        ("feishu", 800, "feishu", True),
    ):
        body = "\n".join(f"<p>Sample paragraph {i:04} · A note with text to render.</p>" for i in range(count))
        library(root / f"{case}-notes", "Picture benchmark", body, "light", theme=theme)
        _, image, _, (_, scale, body_width, fades) = export(root, case, "Picture benchmark", mark=mark)
        assert scale == 3 and fades == (case != "short"), (case, scale, fades)
        sizes[case] = image.size
        if fades:
            assert abs(image.height - round(600 * body_width / 352 * scale)) <= 1
    assert sizes["medium"] == sizes["long"] == sizes["long-unmarked"]
    assert sizes["feishu"][0] > sizes["long"][0]


def visible_diagram(root):
    chart = '<pre lang="mermaid"><code>flowchart TD\nA[First] --&gt; B[Second]\nstyle A fill:#ec1f6c</code></pre>'
    library(root / "diagram-notes", "Visible diagram", chart, "light")
    _, image, _, (_, _, _, fades) = export(root, "diagram", "Visible diagram")
    assert not fades
    assert sum(p[:3] == (236, 31, 108) for p in image.getdata()) > 2000, "Visible Mermaid was not drawn"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--benchmark", action="store_true", help="time short and long note cards, including a second theme")
    args = parser.parse_args()
    root = Path(tempfile.mkdtemp(prefix="quiet-picture-export-"))
    print(f"artifacts: {root}", flush=True)
    parity(root, "light")
    parity(root, "dark")
    remote_picture(root)
    visible_diagram(root)
    if args.benchmark:
        benchmark(root)


if __name__ == "__main__":
    main()
