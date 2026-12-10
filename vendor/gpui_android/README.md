# gpui_android

GPUI's Android backend, the platform layer Quiet's Android app runs on (docs/design/android.md).

Source: [holool/gpui_android](https://github.com/holool/gpui_android) at `7f1bc62e` (2026-10-27), Apache-2.0 (`LICENSE-APACHE`, `NOTICE`). It is built against the GPUI in `vendor/zed/crates` (the same pinned Zed snapshot as the desktop), so `Cargo.toml` points at those path crates instead of Holool's GPUI fork.

What it does: the Activity (`android/.../GpuiActivity.kt`) owns the run loop (Choreographer frames) and hosts one `SurfaceView`; Rust renders into it through `gpui_wgpu` (Vulkan, GLES as fallback), shapes text with cosmic-text, and talks to the Activity over JNI (`src/ffi.rs`): touches, keys, the input method (`InputConnection` ↔ `PlatformInputHandler`, `src/input.rs`), insets and the keyboard's height, lifecycle, back, accessibility.

## Local changes

Each is marked with a `quiet.md:` comment.

| Where | Change | Why |
|---|---|---|
| `Cargo.toml` | GPUI and `gpui_wgpu` from `vendor/zed/crates` | One GPUI for every platform |
| `src/backend.rs` | Text system `CosmicTextSystem::new_android` (vendor patch in `gpui_wgpu`) with the system's language | The system fonts (Roboto, Noto CJK by language) instead of bundled ones |
| `src/backend.rs`, `src/ffi.rs`, `GpuiActivity.kt` | Light and dark from the system, live (`appearance`) | Upstream always reported light |
| `src/backend.rs`, `GpuiActivity.kt` | `set_system_bars_light`, `haptic`, `font_scale` | Status bar icons follow the app's theme; haptics; the system's text size |
| `src/ffi.rs` | A committed `"\n"` from the input method is the Enter key | Gboard and most input methods send return as text: a paragraph splits instead of taking a newline (iOS does the same, vendor patch 0040) |
| `GpuiActivity.kt` | Never `TYPE_TEXT_FLAG_NO_SUGGESTIONS` | Several Chinese, Japanese and Korean input methods take it as a field without composition and type raw letters; GPUI's default configuration has suggestions off, which would ask it of every field |
| `GpuiActivity.kt` | The system splash stays until the first frame (2 s at most) | No white flash between the splash and the app |
| `src/backend.rs`, `GpuiActivity.kt` | Back the app doesn't take sends it to the background (`toBackground`) instead of finishing the Activity | Android 12+'s behaviour; the app and its state are kept |
| `src/backend.rs`, `GpuiActivity.kt` | `open_with_system` goes to `openWithSystem` (the app shares the file) instead of `openUrl` with a bare path | A path isn't a URL Android can open |
| `src/backend.rs`, `src/ffi.rs`, `GpuiActivity.kt` | `prompt_for_paths` and `prompt_for_new_path` through the system's document picker (Storage Access Framework): picked documents, or a folder with everything in it, are copied into the cache and given as paths; a save target is a path in the cache whose finished writes are copied to the chosen document (for 10 minutes) | Upstream returned an error; the app imports, exports and saves by path |
| `src/backend.rs`, `src/ffi.rs`, `GpuiActivity.kt` | An `ACTION_VIEW` intent's link (at launch, or `onNewIntent` while running) goes to `on_open_urls` (`openUrl`), held until GPUI has started | Upstream ignored `on_open_urls`; the app opens `quietmd://` links |
| `src/backend.rs`, `GpuiActivity.kt` | The input configuration's `numeric` (vendor patch 0065) asks for `TYPE_CLASS_NUMBER` | A sign-in code field gets the number keyboard |
| `src/lib.rs` | logcat tag `GPUI`; unused import removed | Clippy |
