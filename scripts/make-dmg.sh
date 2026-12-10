#!/bin/bash
# make-dmg.sh <Quiet.app> <out.dmg>: the disk image people install from (release.sh calls it; it
# signs and notarizes the result). One window, laid out once by Finder and kept in the image's
# .DS_Store: a white background with an arrow (packaging/macos/dmg-background.svg, rendered to the
# .tiff beside it), Quiet on the left, the Applications link on the right, 128 pt icons, no
# toolbar, sidebar or status bar. LZMA-compressed (ULMO, macOS 10.15+). Finder lays out the window
# through Apple Events: the first run asks to let the terminal control Finder. DMG_PLAIN=1 skips the
# layout (an undecorated window), and so does a failed layout on an ad-hoc (CI) package.
set -euo pipefail
cd "$(dirname "$0")/.."
app=$1 dmg=$2
work=$(mktemp -d "${TMPDIR:-/tmp}/quiet-md-dmg.XXXXXX")
trap 'rm -rf "$work"' EXIT
stage="$work/root"
mkdir -p "$stage/.background"
ditto --norsrc --noextattr --noqtn "$app" "$stage/Quiet.app"
ln -s /Applications "$stage/Applications"
cp packaging/macos/dmg-background.tiff "$stage/.background/background.tiff"
# Window geometry matches the background: 640×400 pt of content under a 32 pt title bar, icons
# centred on the arrow's ends.
layout() {
  # Laid out under a name of its own: Finder finds disks by name, and another "Quiet" may be
  # mounted (an earlier download). Renamed afterwards; the window keeps its background.
  local rw="$work/rw.dmg" name="Quiet layout $$" mount dev
  hdiutil create -quiet -volname "$name" -srcfolder "$stage" -fs HFS+ -format UDRW "$rw"
  mount=$(hdiutil attach -readwrite -noverify -noautoopen "$rw" 2>/dev/null | sed -n 's|^/dev/.*\(/Volumes/.*\)$|\1|p')
  [ -d "$mount" ] || return 1
  local ok=0
  osascript - "$mount" <<'APPLESCRIPT' || ok=1
on run argv
  set theDisk to (POSIX file (item 1 of argv)) as alias
  set bgPicture to (POSIX file ((item 1 of argv) & "/.background/background.tiff")) as alias
  tell application "Finder"
    open theDisk
    set w to container window of theDisk
    set current view of w to icon view
    set toolbar visible of w to false
    set statusbar visible of w to false
    set sidebar width of w to 0
    set bounds of w to {200, 120, 840, 552}
    set o to icon view options of w
    set arrangement of o to not arranged
    set icon size of o to 128
    set text size of o to 13
    set shows item info of o to false
    set shows icon preview of o to true
    set background picture of o to bgPicture
    set position of item "Quiet.app" of theDisk to {170, 190}
    set position of item "Applications" of theDisk to {470, 190}
    update theDisk without registering applications
    delay 1
    close w
  end tell
end run
APPLESCRIPT
  # Finder writes .DS_Store lazily; wait for it before detaching.
  for _ in $(seq 20); do [ -f "$mount/.DS_Store" ] && break; sleep 0.5; done
  [ -f "$mount/.DS_Store" ] || ok=1
  rm -rf "$mount/.fseventsd" "$mount/.Trashes"
  dev=$(df "$mount" | awk 'NR==2 {print $1}')
  diskutil rename "$dev" "QingYu" >/dev/null || ok=1
  mount=$(df "$dev" | awk 'NR==2 {for (i=9; i<=NF; i++) printf "%s%s", $i, (i<NF ? " " : "")}')
  sync
  hdiutil detach -quiet "$mount" || { sleep 2; hdiutil detach -quiet -force "$mount"; }
  [ $ok = 0 ] || return 1
  rm -f "$dmg"
  hdiutil convert -quiet "$rw" -format ULMO -o "$dmg"
}
if [ -z "${DMG_PLAIN:-}" ] && layout; then :
elif [ -z "${DMG_PLAIN:-}" ] && [ "${SIGNING_IDENTITY:-}" != - ]; then
  echo "Finder could not lay out the disk image window (allow the terminal to control Finder, or DMG_PLAIN=1)" >&2; exit 1
else
  [ -n "${DMG_PLAIN:-}" ] || echo "Disk image window left plain: Finder could not lay it out (ad-hoc package)." >&2
  # hdiutil now and then fails with "Resource busy" on CI runners; a retry gets through.
  for try in 1 2 3; do
    rm -f "$dmg"
    hdiutil create -quiet -volname "QingYu" -srcfolder "$stage" -fs HFS+ -format ULMO "$dmg" && break
    [ $try = 3 ] && exit 1; sleep 5
  done
fi
