#!/bin/zsh
# The Xcode project's build phase (project.yml): builds the app's Rust binary for the device and
# puts it in the bundle as its executable, with its dSYM beside it.
set -e
cd "$SRCROOT/../.."
export IPHONEOS_DEPLOYMENT_TARGET=17.0
# Xcode's environment points the C toolchain at its own SDK settings; cargo picks its own.
unset SDKROOT LLVM_TARGET_TRIPLE_SUFFIX
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6}
nice -n 10 cargo build -p quiet_md --target aarch64-apple-ios --profile ${CARGO_PROFILE:-release} --locked
bin=target/aarch64-apple-ios/${CARGO_PROFILE:-release}/quiet_md
dest="$TARGET_BUILD_DIR/$EXECUTABLE_PATH"
mkdir -p "${dest:h}"
cp "$bin" "$dest"
if [[ -n $DWARF_DSYM_FOLDER_PATH && -n $DWARF_DSYM_FILE_NAME ]]; then
  mkdir -p "$DWARF_DSYM_FOLDER_PATH"
  dsymutil "$dest" -o "$DWARF_DSYM_FOLDER_PATH/$DWARF_DSYM_FILE_NAME"
fi
# Symbols live in the dSYM; the shipped binary goes without them.
[[ $CONFIGURATION == Release ]] && strip -x "$dest"
exit 0
