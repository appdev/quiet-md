#!/bin/zsh
# Build Quiet for the iOS simulator, install it on a booted simulator and
# launch it (docs/design/mobile.md). Not a release path: no Xcode project,
# ad-hoc signed, debug unless PROFILE=release.
#
#   packaging/ios/simulator.sh [device]
#
# The device is a simulator name or UDID (default: the booted one). Console
# output goes to $LOG (default: target/ios/console.log).
#
set -e
cd "$(git rev-parse --show-toplevel)"
dev=${1:-booted}
profile=${PROFILE:-debug}
flag=(); [[ $profile == release ]] && flag=(--release)
# Only the app: the workspace's quiet CLI embeds QuickJS, which has no iOS bindings.
IPHONEOS_DEPLOYMENT_TARGET=17.0 nice -n 10 cargo build -p quiet_md --target aarch64-apple-ios-sim $flag
app=target/ios/$profile/Quiet.app
rm -rf target/ios/$profile/Quiet.md.app
mkdir -p $app
cp target/aarch64-apple-ios-sim/$profile/quiet_md $app/quiet_md
# Info.plist build variables, as in device.sh.
xc() { sed -n "s/^$1 *= *//p" packaging/ios/Config/Base.xcconfig | head -1 }
sed -e "s/\$(MARKETING_VERSION)/$(xc MARKETING_VERSION)/" -e "s/\$(CURRENT_PROJECT_VERSION)/${BUILD:-1}/" packaging/ios/Info.plist > $app/Info.plist
cp packaging/ios/PrivacyInfo.xcprivacy $app/
cp -R packaging/apple/*.lproj $app/
packaging/ios/icons.sh $app
codesign --force --sign - $app
xcrun simctl install $dev $app
log=${LOG:-target/ios/console.log}
mkdir -p ${log:h}
# simctl passes SIMCTL_CHILD_* to the app; an empty variable would name nothing.
for v in QUIET_MD_HOME QUIET_MD_LANG; do
  [[ -n ${(P)v} ]] && export SIMCTL_CHILD_$v=${(P)v}
done
SIMCTL_CHILD_RUST_BACKTRACE=1 xcrun simctl launch --console-pty --terminate-running-process $dev com.s1dashu.quietmd > $log 2>&1 &
echo "launched; console in $log"
