//! Embed the 开始指南 (shared-mock/library, built by shared-mock/guides/build.py)
//! into `guides` (src/guides.rs): the app and `quiet` both bring them along.

use std::fmt::Write;
use std::path::Path;

fn main() {
    // `cfg(mobile)`: a phone or tablet build (iOS, Android), for what both have in common.
    println!("cargo::rustc-check-cfg=cfg(mobile)");
    if matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("ios" | "android")) { println!("cargo::rustc-cfg=mobile"); }
    // The web build gets them after its first screen, in the app's assets-late.bin (its build.rs).
    let web = std::env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|f| f.split(',').any(|f| f == "wasm"));
    embed("../../shared-mock/library", "guides.rs", web);
    embed("../../shared-mock/library-zh", "guides_zh.rs", web);
    embed("../../shared-mock/library-zh-tw", "guides_zh_tw.rs", web);
}

fn embed(source: &str, output: &str, web: bool) {
    // Read at run time: a compile-time path goes stale when the checkout moves.
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join(source);
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = vec![];
    if !web { collect(&root, &root, &mut files); }
    files.sort();
    let mut out = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for (rel, abs) in files { writeln!(out, "    ({rel:?}, include_bytes!({abs:?})),").unwrap(); }
    out.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join(output), out).unwrap();
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() { collect(root, &p, out); continue; }
        out.push((p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), p.to_string_lossy().into_owned()));
    }
}
