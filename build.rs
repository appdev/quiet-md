//! Embed the files under assets/ that the app reads into the binary (see
//! src/assets.rs); SKIP lists the rest. The guides are core's (crates/core/build.rs).

use std::fmt::Write;
use std::path::Path;

fn main() {
    // `cfg(mobile)`: a phone or tablet build (iOS, Android), for what both have in common.
    println!("cargo::rustc-check-cfg=cfg(mobile)");
    if matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("ios" | "android")) { println!("cargo::rustc-cfg=mobile"); }
    // The bundled emoji font is for Linux only: macOS and Windows have color emoji fonts GPUI draws.
    let linux = matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("linux" | "freebsd"));
    // Xiaolai (14 MB) is fetched the first time a board needs it (src/font_downloads.rs);
    // `embed-xiaolai` (with `devtools`) keeps it in for tests and screenshots. The
    // site's live demo never has it: boards there draw CJK with the fallbacks.
    let web = std::env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|f| f.split(',').any(|f| f == "wasm"));
    let xiaolai = std::env::var_os("CARGO_FEATURE_EMBED_XIAOLAI").is_some() && !web;
    let desktop = matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("macos" | "windows" | "linux"));
    let skip: Vec<&str> = SKIP.iter().copied().chain((!linux).then_some("fonts/emoji/"))
        .chain((!xiaolai).then_some("fonts/excalidraw/Xiaolai-Regular.ttf.zlib"))
        .chain((!desktop).then_some("note-picture/")).collect();
    // On the web the heavy files that the first screen doesn't draw (boards' and math's fonts,
    // cover pictures, the large app icon) come after it, in assets-late.bin beside the page
    // (src/assets.rs; web/build.sh copies it from beside the binary).
    let late: &[&str] = if web { LATE } else { &[] };
    // …and so do the guides, which core embeds everywhere else (crates/core/build.rs).
    let guides: Vec<(String, String)> = if web { [("shared-mock/library", "guides/"), ("shared-mock/library-zh", "guides-zh/"), ("shared-mock/library-zh-tw", "guides-zh-tw/")].iter().flat_map(|(dir, prefix)| {
        let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join(dir);
        println!("cargo:rerun-if-changed={}", root.display());
        let mut files = vec![];
        collect(&root, &root, &mut files);
        files.into_iter().map(move |(rel, abs)| (format!("{prefix}{rel}"), abs))
    }).collect() } else { vec![] };
    embed("assets", "assets.rs", &skip, late, guides);
    // rc.exe comes with the MSVC toolchain; the windows-gnu target is only type-checked (CI's quick job), never shipped.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") { windows_resources(); }
}

fn windows_resources() {
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let icon = root.join("assets/branding/app-icon.ico").to_string_lossy().replace('\\', "/");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    // FILEVERSION and PRODUCTVERSION take four numbers; a release candidate's
    // `-rc.2` suffix belongs in the text fields below, since rc.exe rejects it.
    let mut numbers: Vec<&str> = version.split('-').next().unwrap_or(&version).split('.').collect();
    numbers.resize(4, "0");
    let numbers = numbers.join(",");
    let rc = format!(r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "QingYu\0"
      VALUE "FileVersion", "{version}\0"
      VALUE "ProductName", "QingYu\0"
      VALUE "ProductVersion", "{version}\0"
      VALUE "OriginalFilename", "quiet_md.exe\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#);
    let source = out.join("quiet-md.rc");
    let resource = out.join("quiet-md.res");
    std::fs::write(&source, rc).unwrap();
    let status = std::process::Command::new("rc.exe").arg("/nologo").arg("/fo").arg(&resource).arg(&source).status().expect("Windows SDK rc.exe is required; build from a Visual Studio developer shell");
    assert!(status.success(), "Windows resource compilation failed");
    println!("cargo:rustc-link-arg-bin=quiet_md={}", resource.display());
}

/// Files under assets/ the binary never reads: source art, the preview's dev
/// icon (scripts/preview.sh), the Windows icon (linked as a resource below and
/// used by the installer), themes (`include_str!` in src/themes.rs) and notes.
/// What the web build loads after its first screen (prefixes ending in `/`, or whole paths).
const LATE: &[&str] = &["fonts/excalidraw/", "fonts/katex/", "covers/", "branding/app-icon.png"];

const SKIP: &[&str] = &["branding/hamster-source.png", "branding/quiet-q/", "branding/app-icon-dev.png", "branding/app-icon.ico", "themes/"];

fn embed(source: &str, output: &str, skip: &[&str], late: &[&str], extra_late: Vec<(String, String)>) {
    // Read at run time: a compile-time path goes stale when the checkout moves.
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join(source);
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = vec![];
    collect(&root, &root, &mut files);
    let matches = |list: &[&str], rel: &str| list.iter().any(|s| if s.ends_with('/') { rel.starts_with(s) } else { rel == *s });
    files.retain(|(rel, _)| !matches(skip, rel));
    files.sort();
    // The late ones: `[u32 name length][name][u32 length][bytes]…`, little-endian.
    let (mut later, now): (Vec<_>, Vec<_>) = files.into_iter().partition(|(rel, _)| matches(late, rel));
    later.extend(extra_late);
    later.sort();
    let files = now;
    let mut bundle = vec![];
    for (rel, abs) in &later {
        let b = std::fs::read(abs).unwrap();
        bundle.extend((rel.len() as u32).to_le_bytes()); bundle.extend(rel.as_bytes());
        bundle.extend((b.len() as u32).to_le_bytes()); bundle.extend(b);
    }
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // Beside the binary too (target/<target>/<profile>/), where web/build.sh picks it up.
    if !later.is_empty() && let Some(dir) = out_dir.ancestors().nth(3) { std::fs::write(dir.join("assets-late.bin"), &bundle).unwrap(); }
    std::fs::write(out_dir.join("assets-late.bin"), bundle).unwrap();
    let mut out = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for (rel, abs) in files {
        writeln!(out, "    ({rel:?}, include_bytes!({abs:?})),").unwrap();
    }
    out.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join(output);
    std::fs::write(dest, out).unwrap();
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(root, &p, out);
        } else {
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            out.push((rel, p.to_string_lossy().into_owned()));
        }
    }
}
