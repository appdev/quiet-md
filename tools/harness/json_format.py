"""Drive the JSON shortcuts in Quiet and keep the selections, saves and screenshots.

Run after `cargo build --release --features devtools`. FDL_BIN selects the build.
All documents and clipboard data belong to a temporary library.
"""
from html import escape
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET


HERE = Path(__file__).resolve().parent
# On the U.S. Mac layout Option–Shift–M / N carry the printable characters Â / ˜.
PRETTY_KEY = "alt-shift-m->Â" if sys.platform == "darwin" else "alt-shift-m"
COMPACT_KEY = "alt-shift-n->˜" if sys.platform == "darwin" else "alt-shift-n"
NATIVE_PRETTY = f"nkey {PRETTY_KEY}" if sys.platform == "darwin" else f"key {PRETTY_KEY}"
NATIVE_COMPACT = f"nkey {COMPACT_KEY}" if sys.platform == "darwin" else f"key {COMPACT_KEY}"
CODE_LOOSE = r'''{ "z" : 1.2300e+02, "a" : [ { "str" : "中文  \" } ",
"esc" : "\u4e2d" }, [ ], { } ], "z" : 900719925474099999999 }'''
CODE_PRETTY = r'''{
  "z": 1.2300e+02,
  "a": [
    {
      "str": "中文  \" } ",
      "esc": "\u4e2d"
    },
    [],
    {}
  ],
  "z": 900719925474099999999
}'''
CODE_COMPACT = r'{"z":1.2300e+02,"a":[{"str":"中文  \" } ","esc":"\u4e2d"},[],{}],"z":900719925474099999999}'
BODY_LOOSE = '{ "z": 1,\n\n "a": [ 2, 3 ] }'
BODY_PRETTY = '{\n  "z": 1,\n  "a": [\n    2,\n    3\n  ]\n}'
BODY_COMPACT = '{"z":1,"a":[2,3]}'
MARKDOWN_LOOSE = '{ "z": 1,\n "formula": "$x^2$", "urls": ["https://a.example/p", "www.b.example"] }'
MARKDOWN_PRETTY = '''{
  "z": 1,
  "formula": "$x^2$",
  "urls": [
    "https://a.example/p",
    "www.b.example"
  ]
}'''
MARKDOWN_COMPACT = '{"z":1,"formula":"$x^2$","urls":["https://a.example/p","www.b.example"]}'
PREFIX, SUFFIX = "Before ", " after"


def keys(key, count):
    """Walk a selection by graphemes using the real editor key handlers."""
    return "key " + " ".join([key] * count)


def selection(path):
    """Record the visible selection without touching the system clipboard."""
    return f"selection {path}"


def launch(work, name, source, commands):
    """Start Quiet against a disposable copy, leaving its script and log beside the results."""
    folder = work / name
    script = work / f"{name}.txt"
    script.write_text(f"resize 1200 850\nwait 900\nmove 1100 700\n{commands}\n", encoding="utf-8")
    subprocess.run([sys.executable, str(HERE / "run.py"), str(script), str(source), str(folder)],
                   env={**os.environ, "FDL_NOBLINK": "1"}, check=True, timeout=60)
    return folder / "lib"


def open_end(title):
    """Focus the body and go to its final text block."""
    # Collapse the previous selection so its floating toolbar cannot cover the sidebar row.
    return f"key right\nrow {title}\nwait 500\nshowing {title}\nclick 580 181\nkey cmd-down"


def xml(lib, title):
    return ET.fromstring("<doc>" + (lib / f"{title}.xml").read_text(encoding="utf-8") + "</doc>")


def main():
    work = Path(tempfile.mkdtemp(prefix="quiet-json-format-"))
    print(f"Artifacts: {work}", flush=True)
    source = work / "source"
    source.mkdir()
    (source / ".quiet").mkdir()
    (source / ".quiet" / "preferences.json").write_text(json.dumps({
        "appearance": "light", "language": "zh", "seen_version": "9.9.9", "auto_update": False, "usage_stats": False,
    }), encoding="utf-8")
    (source / "JSON code.xml").write_text(
        '<title>JSON code</title>\n<h2>Keep heading</h2>\n'
        f'<pre lang="json" caption="Payload"><code>{PREFIX}{SUFFIX}</code></pre>\n', encoding="utf-8")
    (source / "JSON body.xml").write_text(
        f'<title>JSON body</title>\n<h2>Keep heading</h2>\n<p>{PREFIX}{SUFFIX}</p>\n', encoding="utf-8")
    invalid = '{"bad": [1,]} '
    (source / "JSON invalid.xml").write_text(f'<title>JSON invalid</title>\n<p>{escape(invalid)}</p>\n', encoding="utf-8")
    (source / "JSON heading.xml").write_text('<title>JSON heading</title>\n<h2>{"z":</h2>\n<p>1}</p>\n', encoding="utf-8")
    (source / "JSON markdown.md").write_text(f"Keep paragraph\n\n```json\n{CODE_LOOSE}\n```\n", encoding="utf-8")
    (source / "JSON markdown body.md").write_text(f"Keep paragraph\n\n{PREFIX}{SUFFIX}\n", encoding="utf-8")
    for name, value in (("code", CODE_LOOSE), ("body", BODY_LOOSE), ("markdown", MARKDOWN_LOOSE)):
        (work / f"{name}-input.json").write_text(value, encoding="utf-8")

    edit = launch(work, "edit", source, f"""
{open_end('JSON code')}
{keys('left', len(SUFFIX))}
clip text {work / 'code-input.json'}
key cmd-v
{keys('shift-left', len(CODE_LOOSE))}
{NATIVE_PRETTY}
{selection(work / 'code-pretty.json')}
shot formatted-code
{NATIVE_COMPACT}
{selection(work / 'code-compact.json')}
key {COMPACT_KEY}
key cmd-z
{selection(work / 'code-undo.json')}
key cmd-shift-z
{selection(work / 'code-redo.json')}
key cmd-s
{open_end('JSON body')}
{keys('left', len(SUFFIX))}
clip text {work / 'body-input.json'}
key cmd-v
{keys('shift-left', len(BODY_LOOSE))}
key {COMPACT_KEY}
{selection(work / 'body-compact.json')}
key {PRETTY_KEY}
{selection(work / 'body-pretty.json')}
shot formatted-body
key cmd-s
{open_end('JSON invalid')}
{keys('shift-left', len(invalid))}
key {PRETTY_KEY}
{selection(work / 'invalid-copy.json')}
shot invalid-json
{open_end('JSON heading')}
{keys('shift-left', 8)}
key {COMPACT_KEY}
key cmd-s
{open_end('JSON markdown')}
{keys('shift-left', len(CODE_LOOSE))}
key {PRETTY_KEY}
key cmd-s
{open_end('JSON markdown body')}
{keys('left', len(SUFFIX))}
clip text {work / 'markdown-input.json'}
key cmd-shift-v
{keys('shift-left', len(MARKDOWN_LOOSE))}
key {PRETTY_KEY}
key cmd-s
""")
    reopened = launch(work, "reopen", edit, f"""
{open_end('JSON code')}
{keys('left', len(SUFFIX))}
{keys('shift-left', len(CODE_COMPACT))}
{selection(work / 'code-reopened.json')}
{open_end('JSON body')}
{keys('left', len(SUFFIX))}
{keys('shift-left', len(BODY_PRETTY))}
{selection(work / 'body-reopened.json')}
{open_end('JSON markdown')}
{keys('shift-left', len(CODE_PRETTY))}
{selection(work / 'markdown-reopened.json')}
{open_end('JSON markdown body')}
{keys('left', len(SUFFIX))}
{keys('shift-left', len(MARKDOWN_PRETTY))}
{selection(work / 'markdown-body-reopened.json')}
key {COMPACT_KEY}
{selection(work / 'markdown-body-recompact.json')}
""")

    checks = {}
    for name, expected in {
        "code-pretty": CODE_PRETTY, "code-compact": CODE_COMPACT, "code-undo": CODE_PRETTY,
        "code-redo": CODE_COMPACT, "body-compact": BODY_COMPACT, "body-pretty": BODY_PRETTY,
        "invalid-copy": invalid, "code-reopened": CODE_COMPACT, "body-reopened": BODY_PRETTY,
        "markdown-reopened": CODE_PRETTY, "markdown-body-reopened": MARKDOWN_PRETTY,
        "markdown-body-recompact": MARKDOWN_COMPACT,
    }.items():
        actual = (work / f"{name}.json").read_text(encoding="utf-8")
        assert actual == expected, f"{name}: expected {expected!r}, got {actual!r}"
        checks[name] = "passed"
    code = xml(reopened, "JSON code")
    pre = code.find("pre")
    assert pre is not None and pre.attrib == {"lang": "json", "caption": "Payload"}
    assert pre.findtext("code") == PREFIX + CODE_COMPACT + SUFFIX and code.findtext("h2") == "Keep heading"
    body = xml(reopened, "JSON body")
    assert body.findtext("h2") == "Keep heading"
    paragraph, = body.findall("p")
    assert all(br.tag == "br" for br in paragraph)
    assert paragraph.text + "".join("\n" + br.tail for br in paragraph) == PREFIX + BODY_PRETTY + SUFFIX
    for title in ("JSON invalid", "JSON heading"):
        assert (reopened / f"{title}.xml").read_bytes() == (source / f"{title}.xml").read_bytes()
    assert (reopened / "JSON markdown.md").read_text(encoding="utf-8") == f"Keep paragraph\n\n```json\n{CODE_PRETTY}\n```\n"
    checks.update({"preserved-surroundings": "passed", "rejected-unsafe-selection": "passed", "saved-markdown": "passed"})
    (work / "report.json").write_text(json.dumps(checks, indent=2) + "\n", encoding="utf-8")
    print(f"{len(checks)} checks passed. Report: {work / 'report.json'}", flush=True)


if __name__ == "__main__":
    main()
