"""Check for unused assets from Settings › Storage & Sync in a temporary library."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory(prefix="quiet-unused-assets-") as temporary:
    work = Path(temporary)
    source = work / "source"
    shutil.copytree(here / "lib_clean", source)
    (source / "assets" / "unused.png").write_bytes(b"\x89PNG" + b"0" * 5000)
    prefs = '{"language":"en","english":true,"usage_stats":false,"auto_update":false}'
    (source / ".quiet").mkdir(exist_ok=True)
    for directory in (source, source / ".quiet"): (directory / "preferences.json").write_text(prefs)
    script = work / "script.txt"
    script.write_text("wait 800\nkey cmd-,\nwait 500\nrow Storage & Sync\nwait 500\nwheel 800 650 650\nwait 400\nanchor workspace-unused\nwait 1500\nanchor confirm-ok\nwait 1000\n")
    out = work / "run"
    result = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)])
    assert not result.returncode, (out / "log").read_text()
    lib = out / "lib"
    assert not any((lib / d / "unused.png").exists() for d in ("assets", ".assets"))
    assert any("removed-assets" in path.parts for path in lib.rglob("unused*.png"))
    print("Unused asset found and moved from Storage settings")
