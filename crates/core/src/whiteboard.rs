//! Whiteboard file access for local document exports.
pub use fdl_document::whiteboard::*;

/// `svg` with images read from the library at `root` (or their data URL).
pub fn svg_in(board: &Board, root: &std::path::Path) -> String {
    use base64::Engine;
    let href = |f: &crate::board::types::FileData| -> Option<String> {
        if let Some(u) = &f.data_url { return Some(u.clone()); }
        let p = crate::store::export_path_in(root, f.path.as_deref()?)?;
        let bytes = crate::store::read_bounded(&p, crate::store::EXPORT_FILE_LIMIT).ok()?;
        Some(format!("data:{};base64,{}", f.mime_type, base64::engine::general_purpose::STANDARD.encode(bytes)))
    };
    board.svg(&ApproxMeasure, &href)
}
