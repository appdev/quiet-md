#!/bin/zsh
# The app's home-screen icons into the bundle $1, from the opaque 1024 px iOS AppIcon artwork:
# iPhone 60 pt (@2x, @3x), iPad 76 and 83.5 pt (@2x), named as Info.plist's CFBundleIcons lists them.
set -e
app=$1; src=${0:A:h}/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png
for spec in AppIcon60x60@2x:120 AppIcon60x60@3x:180 AppIcon76x76@2x~ipad:152 AppIcon83.5x83.5@2x~ipad:167; do
  sips -z ${spec#*:} ${spec#*:} "$src" --out "$app/${spec%:*}.png" >/dev/null
done
