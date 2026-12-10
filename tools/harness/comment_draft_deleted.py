"""A new comment whose words are deleted under it (0.2.4, Baikal and Fawn): the app used to panic and quit.

A comment is started on words of the first paragraph and something written in it; the caret goes back to the
page and the whole line is deleted. The draft's selection then pointed past the text and slicing it for the
card's quote panicked. The run must end on its own `quit`, with no PANIC in the log. Build with --release
--features devtools, then run this file. FDL_BIN selects another build. Only a scratch library is used.
"""
from pathlib import Path
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-comment-draft-"))
source = work / "source"
(source / "Inbox").mkdir(parents=True)
(source / "Inbox" / "草稿.xml").write_text("<title>草稿</title>\n<p>第一段里有一句要评论的话，后面还有更多的字。</p>\n<p>第二段。</p>\n")
script = work / "script.txt"
# the first paragraph's line sits at window y 213 (1100 × 800)
script.write_text("\n".join([
    "resize 1100 800", "wait 1500", "row 草稿", "wait 800",
    "dclick 430 213", "wait 300", "key cmd-alt-m", "wait 500", "type 看看", "wait 300",
    "click 400 213", "wait 300", "key cmd-right", "key shift-cmd-left", "wait 200", "key backspace", "wait 800",
    "shot deleted", "quit", ""]))
out = work / "run"
code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode
log = (out / "log").read_text(errors="replace")
assert code == 0 and "PANIC" not in log, f"the app crashed with the comment's words deleted; see {out / 'log'}"
print(f"comment draft: its words deleted under it, no crash ({out})")
