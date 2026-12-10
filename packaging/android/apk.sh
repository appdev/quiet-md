#!/bin/zsh
# The signed release APK: builds the Rust library (PROFILE=dist, fat LTO, stripped; ABIS default
# arm64-v8a), then Gradle's release APK signed with Quiet's key, then checks the signature and the
# 16 KB alignment. Writes dist/android-<version>/quiet-md-<version>-android-arm64.apk and its .sha256
# (scripts/publish-downloads.sh takes it as it is).
#
# Explicit signing environment or a local signing file takes precedence over the login keychain.
# The keychain stores `quiet-android-keystore` (base64 PKCS12, alias "quiet") and its password
# as `quiet-android-keystore-password`. Android updates require the same signing key.
set -e
cd "${0:A:h}/../.."
source packaging/android/env.sh
abis=(${=ABIS:-arm64-v8a})
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ -n $SKIP_RUST ]] || ABIS="$abis" PROFILE=dist packaging/android/build-rust.sh

if [[ -z ${QUIET_ANDROID_KEYSTORE:-} && ! -f packaging/android/signing.local.properties ]]; then
  tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
  security find-generic-password -s quiet-android-keystore -w | base64 -d > $tmp/quiet.p12
  export QUIET_ANDROID_KEYSTORE=$tmp/quiet.p12 QUIET_ANDROID_KEY_ALIAS=quiet
  export QUIET_ANDROID_KEYSTORE_PASSWORD="$(security find-generic-password -s quiet-android-keystore-password -w)"
fi
(cd packaging/android && ./gradlew -q --no-daemon assembleRelease)

bt=$(ls -d $ANDROID_HOME/build-tools/* | sort -V | tail -1)
apk=packaging/android/app/build/outputs/apk/release/app-release.apk
$bt/zipalign -c -P 16 -v 4 $apk > /dev/null
certs=$("$bt/apksigner" verify --print-certs "$apk")
printf '%s\n' "$certs" | grep -E 'certificate (DN|SHA-256)'
out=dist/android-$version
mkdir -p $out
name=quiet-md-$version-android-${abis[1]/arm64-v8a/arm64}.apk
(( ${#abis} > 1 )) && name=quiet-md-$version-android.apk
cp $apk $out/$name
(cd $out && shasum -a 256 $name > $name.sha256)
ls -l $out/$name
