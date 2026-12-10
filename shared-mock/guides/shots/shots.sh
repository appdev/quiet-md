#!/bin/zsh
# Retake the 开始指南 screenshots (toolbar, slash) from the guides' own library and, given
# Han Meimei's notes as a folder (HM=), the README's (home, write, board) and the guides'
# home.jpg (the README's folder page). Every shot is offscreen (the window stays parked
# and never takes focus); compose.py puts it on the site's meadow with the glass rebuilt.
# usage: [GUIDE_LANG=en|zh|zh-TW] [HM=<folder>] shared-mock/guides/shots/shots.sh
#   Run after cargo build --release --features devtools.
#   HM: marketing/mock-users/han-meimei/vault copied to a folder named "Han Meimei", with
#   .obsidian/app.json {"attachmentFolderPath":".attachments"} and extras.py run on it.
set -e
cd "$(dirname "$0")/../../.."
here=shared-mock/guides/shots
work=$(mktemp -d /tmp/quiet-shots.XXXXXX)
compose() { /usr/bin/python3 $here/compose.py "$@"; }
ver=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
# Under QUIET_MD_HOME the settings live in the library's .quiet (Store::settings_dir);
# seen_version: no 已更新到 card over the sidebar; light whatever this Mac's appearance is.
prefs() { mkdir -p "$1/.quiet"; printf '{"language":"%s"%s,"appearance":"light","seen_version":"%s"}\n' "${3:-en}" "$2" "$ver" > "$1/.quiet/preferences.json"; printf '{"sidebar_width":240}\n' > "$1/.quiet/settings.json"; }
lang=${GUIDE_LANG:-en}
case "$lang" in
  en) brand=QingYu; suffix=; title='Weekend plans'
      lines=("This week's notes are organized. Time to write the review." "Select some text to reveal the formatting toolbar." "Share the first draft with the team before Friday.");;
  zh) brand=轻羽; suffix=-zh; title=周末计划
      lines=(整理好了这周的笔记，开始写回顾。 选中文字，显示格式工具栏。 周五前把初稿发给团队。);;
  zh-TW) brand=輕羽; suffix=-zh-tw; title=週末計畫
      lines=(整理好了這週的筆記，開始寫回顧。 選取文字，顯示格式工具列。 週五前把初稿發給團隊。);;
  *) echo "shots.sh: unknown guide language $lang" >&2; exit 1;;
esac
python3 shared-mock/guides/build.py --lang "$lang" "$work/lib" >/dev/null
if [[ "$lang" != en ]]; then
  mkdir -p "$work/lib/.assets"
  cp -R shared-mock/library/.assets/guides "$work/lib/.assets/"
fi
prefs "$work/lib" ',"theme":"feishu","feishu":true' "$lang"
printf '<title>%s</title>\n' "$title" > "$work/lib/$title.xml"
printf '<p>%s</p>\n' "${lines[@]}" >> "$work/lib/$title.xml"
sed "s/@TITLE@/$title/g" $here/steps.txt > "$work/steps.txt"
FDL_LIB_NAME="$brand" python3 tools/harness/run.py "$work/steps.txt" "$work/lib" "$work/run"
for n in toolbar slash; do
  [ -f "$work/run/$n.png" ] || { echo "shots.sh: $n.png missing (see $work/run/log)" >&2; exit 1; }
  # 900×600 with 48pt of meadow around it
  compose "$work/run/$n.png" "$work/$n.png" --sidebar 480 --canvas 1992 1392 --at 96 96
  sips -Z 1600 -s format jpeg -s formatOptions 80 "$work/$n.png" --out "shared-mock/guides/assets/$n$suffix.jpg" >/dev/null
done
if [ -n "$HM" ]; then
  hm="$work/hm/Han Meimei"; mkdir -p "$work/hm"; cp -R "$HM" "$hm"; prefs "$hm"
  # The sidebar and the folder page list her folders newest first: these lead, the rest follow.
  python3 -c 'import os,sys,time; r=sys.argv[1]; t=time.time()-86400; o=sys.argv[2:]; o+=sorted(f for f in os.listdir(r) if f not in o and not f.startswith(".") and os.path.isdir(os.path.join(r,f))); [os.utime(os.path.join(r,f),(t-i*3600,)*2) for i,f in enumerate(o)]' "$hm" \
    Index Blue "Signals & Clocks" "Old Medicine" "Manuscripts & Murals" "Maps & Cities" Seeing "Natural History" Journal
  FDL_LIB_NAME="Han Meimei" python3 tools/harness/run.py $here/readme-steps.txt "$hm" "$work/hm-run" >/dev/null 2>&1 || true
  for n in home write board; do
    [ -f "$work/hm-run/readme-$n.png" ] || { echo "shots.sh: readme-$n.png missing (see $work/hm-run/log)" >&2; exit 1; }
  done
  # shot at 1344pt wide (four columns) and kept at its own 2x pixels: the canvas grows with it
  # (the 2400×1500 frame's margins ×1.344), so no text is resampled
  compose "$work/hm-run/readme-home.png" "$work/readme-home.png" --sidebar 480 --canvas 3226 2016 --at 269 181
  compose "$work/hm-run/readme-write.png" "$work/readme-write.png" --sidebar 480
  compose "$work/hm-run/readme-board.png" "$work/readme-board.png" --sidebar 480
  for n in home write board; do cwebp -quiet -q 82 "$work/readme-$n.png" -o "docs/images/readme-$n.webp"; done
  cwebp -quiet -q 92 "$work/readme-home.png" -o docs/images/readme-home.webp
  # exactly half (an even 2:1, so the text stays clean): still 2x for the page width a guide shows it at
  sips -Z 1613 -s format jpeg -s formatOptions 85 "$work/readme-home.png" --out shared-mock/guides/assets/home.jpg >/dev/null
fi
echo "$work"
