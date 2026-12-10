# Android

2026-12-05. Quiet on Android phones and tablets, the same app as everywhere else: the GPUI app built for `aarch64-linux-android` and drawn by GPUI's Android backend inside a thin Kotlin Activity. How we got here and what was tested: [android-spike.md](android-spike.md), [../testing/android-e2e.md](../testing/android-e2e.md). The phone and tablet behaviour (drawer, phone navigation, sign-in page, sync-first) is iOS's, shared through `cfg(mobile)`; see [mobile.md](mobile.md).

## 1. Pieces

| Piece | Where | What it does |
|---|---|---|
| GPUI backend | `vendor/gpui_android` (holool/gpui_android, adapted; its README lists the changes) | `PlatformApplication` and `PlatformWindow` for Android: Choreographer frames, wgpu (Vulkan, GLES fallback), cosmic-text with the system's fonts (vendor patch 0064), touches, keys, the input method (`InputConnection`), insets and the keyboard, Back, light and dark, clipboard, the document pickers |
| Host Activity | `vendor/gpui_android/android/.../GpuiActivity.kt` | Owns the run loop and the `SurfaceView`; calls into Rust through JNI (`GpuiNative`) |
| Quiet's Activity | `packaging/android/app/src/main/kotlin/.../QuietActivity.kt` | Extends GpuiActivity with what Quiet asks the system for: the device's name, Sign in with Google (Credential Manager), the share sheet (FileProvider), the network callback, and in debug builds the launch environment and the test input method |
| Rust side | `src/android.rs` | `GpuiNative.start`: HOME and TMPDIR become the app's private directories, the session store becomes the Android Keystore's (`android-native-keyring-store`), then the same `main` as on the desktop. Also Back, Google sign-in's answer, and back-online |
| Gradle project | `packaging/android` | `com.s1dashu.quietmd`, min SDK 29 (Android 10), target 36; version from the root `Cargo.toml` (0.2.3 → versionCode 2003) |

The root crate is a binary; rustc won't also make a cdylib of it, so `build-rust.sh` links the binary with `-shared` into `libquiet_md.so`, exporting the `Java_*` entry points, 16 KB pages (Android 15+).

## 2. Platform behaviour

- **Library**: `<files>/Documents/<folder>`, in the app's private storage. It isn't visible to other apps, and it's removed with the app. A phone holds the account's cloud folders (sync-first, as on iOS). Nothing is lost by uninstalling: the cloud has everything.
- **Session**: the token is in SharedPreferences encrypted by a Keystore key (`keyring-default.xml`), never in the config file. `allowBackup` is off, so it doesn't leave the device.
- **Back**: handled in this order:
  1. the keyboard is hidden;
  2. what Esc closes is closed (the editor's menus and selections first, then the window's);
  3. the drawer closes;
  4. the page goes back a level;
  5. at the top level the app goes to the background (it isn't finished).
- **Input method**: composition through `InputConnection`. A committed `"\n"` is the Enter key. Fields never carry `TYPE_TEXT_FLAG_NO_SUGGESTIONS`, which several CJK input methods take as "no composition".
- **Sign in**:
  - Google: the system's account sheet (`GetSignInWithGoogleOption`, server client = the web client the service accepts).
  - When the account sheet is unavailable (no Play services, or no account it can use), Google's page opens in the browser with a loopback redirect, as on the desktop; this needs `QUIET_GOOGLE_DESKTOP_SECRET` built in.
  - Apple: through the browser, for accounts made on an iPhone.
- **Files**: the system's document picker (Storage Access Framework):
  - **Open**: picked documents (or a folder, recursively) are copied into the cache and handed to the app as paths.
  - **Save**: the save target is a cache file whose finished writes are copied to the chosen document.
  - **Share**: 分享… sends the document's file to the share sheet through a FileProvider.
- **Sync**: as on the desktop. In addition, the network callback syncs at once when the device comes back online.
- **Links**: `qingyumd://` is registered on QuietActivity (`VIEW`, `BROWSABLE`). The link of an `ACTION_VIEW` intent, at launch or through `onNewIntent` while running, goes to GPUI's `on_open_urls` (`GpuiNative.openUrl`, held until GPUI has started), then to the same `open_link` as on the desktop and iOS.

## 3. Google OAuth clients

Project `quiet-516421`. Android clients are matched by package name and signing certificate. They only let Credential Manager hand out tokens for the web client; no secret is involved.

| Client | Key | SHA-1 |
|---|---|---|
| `314653000605-52q9mk478run3ru3urr57jpb4rh1grv2` | release (keychain `quiet-android-keystore`) | `39:F2:E3:3B:8A:47:D0:39:F9:EB:C8:30:7F:3C:CA:B6:F9:1E:FD:46` |
| `314653000605-6m3l852mt27f6r1jc0r0jm7k7hpus4iq` | the build machine's debug key | `A5:81:E0:75:34:E1:2A:CF:4A:39:CD:E3:E6:A1:F2:03:97:36:0B:5D` |

The id token's audience is the web client `314653000605-98hl6bdas5pa6t4ad6molvkcujpq9set`, which the service already accepts. A Google Play build is re-signed by Play's app signing key, whose SHA-1 needs a third Android client.

## 4. Build and release

Prerequisites: Android SDK (platform 36, build-tools 35+, NDK 27.1.12297006), JDK 17, `rustup target add aarch64-linux-android`.

```sh
packaging/android/build-rust.sh                     # release library into jniLibs (ABIS=x86_64 for an Intel emulator)
(cd packaging/android && ./gradlew assembleDebug)   # debug APK, debug-signed
packaging/android/apk.sh                            # the signed release APK → dist/android-<version>/
```

`apk.sh` builds the library with `PROFILE=dist`. It takes three things from the keychain, never printing or saving them:
- the keystore: `quiet-android-keystore` (the .p12 in base64);
- the keystore password: `quiet-android-keystore-password`;
- the Google desktop secret: `quiet-google-desktop-secret`.

It then builds Gradle's release APK, checks the signature (`apksigner`) and 16 KB alignment (`zipalign -P 16`), and writes the APK and its `.sha256`. Sign the APK with minisign as the other packages are; it goes into the GitHub Release's assets and onto download.quiet.md.

The keystore (PKCS12, alias `quiet`, RSA 4096, valid 100 years) also has an offline copy. Android only installs an update signed with the same key: lose it and every installed copy has to be uninstalled first.

CI (`.github/workflows/ci.yml`):
- every push to main runs "Android clippy" in the quick matrix;
- the full runs add an "Android build" job: clippy, the library, a debug APK checked for 16 KB alignment and uploaded as an artifact.

## 5. Size

`--profile dist`, arm64-v8a, 0.2.3: the library is 54.3 MB (25.0 MB gzipped), the APK 64.3 MB. The library is stored uncompressed in the APK (mapped in place, required for 16 KB alignment), so the download is about the library plus resources; storing it compressed (`useLegacyPackaging`) would bring the download to about 35 MB at the cost of an extracted copy on the device. Comparison with iOS: [android-spike.md](android-spike.md) §4.

## 6. Not yet

- Google Play: a developer account ($25, the account holder's identity check), then an App Bundle signed with an upload key, Play's SHA-1 added as an Android OAuth client, the data safety form and screenshots.
- x86_64 builds (Intel emulators, Chromebooks): `ABIS="arm64-v8a x86_64"` works, but the release ships arm64 only.
- Opening `.md` and `.xml` files from other apps (an `ACTION_VIEW` intent filter), and sharing text into Quiet (`ACTION_SEND`).
- Widgets, and a Quick Settings tile for a new note.
