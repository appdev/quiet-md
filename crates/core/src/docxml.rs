//! Shared DocxXML, with the local library verification entry points.
pub use fdl_document::docxml::*;

#[cfg(test)]
mod tests {
    use super::*;

    /// `FDL_PERF_DOC=<file.xml> cargo test --release -- --ignored parse_and_serialize_speed --nocapture`
    #[test]
    #[ignore]
    fn parse_and_serialize_speed() {
        let path = std::env::var("FDL_PERF_DOC").expect("FDL_PERF_DOC");
        let xml = crate::vfs::read_to_string(path).unwrap();
        let t = web_time::Instant::now();
        let doc = parse(&xml).unwrap();
        let parsed = t.elapsed();
        let t = web_time::Instant::now();
        let out = serialize(&doc);
        let serialized = t.elapsed();
        let t = web_time::Instant::now();
        let copy = doc.clone();
        let cloned = t.elapsed();
        eprintln!("{} bytes: parse {parsed:?}, serialize {serialized:?}, clone {cloned:?}", out.len());
        drop(copy);
    }

    /// Round-trips every document of a real library (its folders too): FDL_ROUNDTRIP_DIR=<library> cargo test -- --ignored
    #[test]
    #[ignore]
    fn library_round_trips() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in crate::vfs::read_dir(dir).unwrap() {
                let path = e.unwrap().path();
                if path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) { continue; }
                if path.is_dir() { walk(&path, out); } else if path.extension().is_some_and(|x| x == "xml") { out.push(path); }
            }
        }
        let dir = std::env::var("FDL_ROUNDTRIP_DIR").expect("FDL_ROUNDTRIP_DIR");
        let mut files = vec![];
        walk(std::path::Path::new(&dir), &mut files);
        assert!(!files.is_empty(), "no documents under {dir}");
        for path in files {
            let src = crate::vfs::read_to_string(&path).unwrap();
            let doc = parse(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let x = serialize(&doc);
            let again = parse(&x).unwrap();
            assert_eq!(serialize(&again), x, "{} is not stable", path.display());
            assert_eq!(again.plain_text(), doc.plain_text(), "{} lost text", path.display());
        }
    }
}
