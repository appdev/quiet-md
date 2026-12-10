#!/bin/zsh
# The 108 dp adaptive launcher layer, transparent Android 12+ splash icon and 512 px store icon
# from assets/branding/app-icon.png. Keep the feather inside the launcher and splash masks.
set -e
root=${0:A:h}/../..; res=${0:A:h}/app/src/main/res; src=$root/assets/branding/app-icon.png
python3 - "$src" "$res" <<'PY'
import os, sys
from PIL import Image
src, res = sys.argv[1], sys.argv[2]
art = Image.open(src).convert("RGBA")
def layer(px, inner, background):
    im = Image.new("RGBA", (px, px), background)
    a = art.resize((inner, inner), Image.LANCZOS)
    im.alpha_composite(a, ((px - inner) // 2,) * 2)
    return im
for name, k in [("mdpi", 1), ("hdpi", 1.5), ("xhdpi", 2), ("xxhdpi", 3), ("xxxhdpi", 4)]:
    d = f"{res}/mipmap-{name}"; os.makedirs(d, exist_ok=True)
    layer(round(108 * k), round(96 * k), "white").convert("RGB").save(f"{d}/ic_launcher_background.png", optimize=True)
    sp = layer(round(240 * k), round(160 * k), (0, 0, 0, 0))
    os.makedirs(f"{res}/drawable-{name}", exist_ok=True)
    sp.save(f"{res}/drawable-{name}/splash_icon.png", optimize=True)
layer(512, 512, "white").convert("RGB").save(f"{res}/../../../../store-icon-512.png", optimize=True)
PY
