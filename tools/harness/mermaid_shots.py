"""Mermaid diagrams in the app: one of each of the 13 types, light and dark, plus
a syntax error, a type Quiet does not draw, the code shown under a diagram
while the caret is in it, and a wide flowchart in a narrow window.

Build with --release --features devtools, then run this file. FDL_BIN selects
another build; MERMAID_CASES selects comma-separated cases (light, dark,
narrow, viewer). Libraries, scripts and screenshots stay in a temporary directory,
printed at the end; each run quits the app.
"""
import html
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-mermaid-"))
doc_id = "aaaaaaaa-0000-0000-0000-00000000aaaa"

DIAGRAMS = [
    ("Flowchart", "flowchart LR\n  A[Write] --> B{Ready?}\n  B -- Yes --> C[Publish]\n  B -- No --> D[Revise] --> B"),
    ("Sequence", "sequenceDiagram\n  participant U as You\n  U->>Quiet: Open a note\n  alt Cached\n    Quiet-->>U: Show it\n  else\n    Quiet-->>U: Read the file\n  end\n  Note over U,Quiet: Saved as you type"),
    ("Class", "classDiagram\n  class Note {\n    +String title\n    +save() void\n  }\n  Note <|-- Page\n  Note <|-- Board"),
    ("State", "stateDiagram-v2\n  [*] --> Draft\n  Draft --> Review : share\n  Review --> Draft : edit\n  Review --> [*] : publish"),
    ("Entity relationship", "erDiagram\n  FOLDER ||--o{ PAGE : contains\n  PAGE {\n    string title\n    date modified\n  }"),
    ("Gantt", "gantt\n  title Release plan\n  dateFormat YYYY-MM-DD\n  section Build\n  Renderer :a1, 2026-12-01, 5d\n  Guides   :after a1, 3d\n  section Ship\n  Release  :2026-12-10, 2d"),
    ("Pie", "pie title Time this week\n  \"Writing\" : 45\n  \"Reading\" : 30\n  \"Tidying\" : 25"),
    ("Mindmap", "mindmap\n  root((Quiet))\n    Write\n      Blocks\n      Tables\n    Draw\n      Boards\n      Diagrams"),
    ("Journey", "journey\n  title Writing a note\n  section Start\n    Open the app: 5: Me\n    Find the folder: 3: Me\n  section Write\n    Type: 5: Me"),
    ("Timeline", "timeline\n  title Quiet\n  2025 : First notes\n  2026 : Boards : Databases"),
    ("Git graph", "gitGraph\n  commit\n  branch draft\n  commit\n  commit\n  checkout main\n  merge draft\n  commit"),
    ("Quadrant chart", "quadrantChart\n  title Ideas\n  x-axis Low effort --> High effort\n  y-axis Low value --> High value\n  Outline: [0.3, 0.8]\n  Rewrite: [0.8, 0.7]\n  Typos: [0.2, 0.3]"),
    ("XY chart", "xychart-beta\n  title \"Words per day\"\n  x-axis [Mon, Tue, Wed, Thu, Fri]\n  y-axis \"Words\" 0 --> 2000\n  bar [800, 1200, 600, 1500, 1800]\n  line [700, 1000, 900, 1300, 1600]"),
]
EXTRA = [
    ("A syntax error", "flowchart TD\n  A --> B[[[ oops"),
    ("A type Quiet does not draw", "sankey-beta\n  A,B,10"),
    ("Only the header", "flowchart TD"),
    ("Emoji in labels", "flowchart LR\n  A[🖥️ 服务器] --> B[👩‍💻 开发者] --> C[🇨🇳 #️⃣ 完成 ✅]"),
    ("A long flowchart", "flowchart LR\n  " + " --> ".join(f"S{i}[Step number {i}]" for i in range(12))),
]


def run(name, body, steps, appearance="light", size=(1100, 2600)):
    source = work / (name + "-source")
    (source / "docs").mkdir(parents=True)
    (source / "index.json").write_text(json.dumps({doc_id: {"created": 1, "modified": 1, "opened": 1}}))
    (source / "preferences.json").write_text(json.dumps({
        "theme": "craft", "appearance": appearance, "english": True, "seen_version": "9.9.9",
        "auto_update": False, "quick_hotkey": False,
    }))
    (source / "docs" / f"{doc_id}.xml").write_text(body)
    folder = work / name
    script = work / (name + ".txt")
    script.write_text(f"resize {size[0]} {size[1]}\nwait 1500\nmove {size[0] - 40} {size[1] - 20}\n" + steps + "\nquit\n")
    subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(folder)],
                   env=dict(os.environ, FDL_NOBLINK="1"), check=True, timeout=180)
    return folder


def doc(title, items):
    xml = f"<title>{html.escape(title)}</title>\n<p>Mermaid code blocks draw their diagram.</p>\n"
    for heading, src in items:
        xml += f"<h3>{html.escape(heading)}</h3>\n<pre lang=\"mermaid\"><code>{html.escape(src, quote=False)}</code></pre>\n"
    return xml


def pages(look):
    """The 13 types over three tall pages, then the error cases with the caret in the first."""
    groups = [DIAGRAMS[0:4], DIAGRAMS[4:8], DIAGRAMS[8:13]]
    for i, g in enumerate(groups):
        f = run(f"{look}-{i + 1}", doc("Diagrams", g), "wait 2500\nshot diagrams\n", appearance=look)
        print("shot:", f / "diagrams.png")
    # The caret in the flowchart: its code shows above the diagram.
    f = run(f"{look}-errors", doc("Diagrams", [DIAGRAMS[0]] + EXTRA), "wait 2500\nkey cmd-f\ntype Ready\nkey escape\nwait 1500\nshot errors\n", appearance=look, size=(1100, 1500))
    print("shot:", f / "errors.png")


def case_light():
    pages("light")


def case_dark():
    pages("dark")


def case_narrow():
    wide = ("A wide flowchart", "flowchart LR\n  A[Collect notes] --> B[Sort by topic] --> C[Draft an outline] --> D[Write the piece] --> E[Publish]")
    for w in (1300, 640):
        f = run(f"narrow-{w}", doc("Diagrams", [wide]), "wait 2500\nshot narrow\n", size=(w, 1100))
        print("shot:", f / "narrow.png")


def case_viewer():
    """The diagram opened larger: hovered (the expand button), opened, zoomed in, then Esc."""
    steps = ("wait 2500\nmove 600 330\nwait 400\nshot hover\nclick 1003 346\nwait 800\nshot open\n"
             + "key up\n" * 4 + "wait 600\nshot zoomed\ndown 550 400\ndragto 350 300\nup 350 300\nwait 400\nshot panned\n"
             + "key escape\nwait 600\nshot closed\n")
    f = run("viewer", doc("Diagrams", [DIAGRAMS[0]]), steps, size=(1100, 800))
    print("shots:", f)


CASES = {n[5:]: f for n, f in globals().items() if n.startswith("case_")}

if __name__ == "__main__":
    picked = [c for c in os.environ.get("MERMAID_CASES", ",".join(CASES)).split(",") if c]
    for name in picked:
        CASES[name]()
        print("ok", name)
    print("done;", work)
