//! Reference to the data table a document block displays.

/// The block's default height in a page.
pub const DEFAULT_HEIGHT: f32 = 420.;

/// A 数据表 block: which file, and which of its tables and views shows.
/// The data itself lives in the file (`.sqlite`), not in the page.
#[derive(Clone, Debug, PartialEq)]
pub struct TableRef {
    /// Relative to the library (`.assets/<uuid>.sqlite`, or a table file's own path).
    pub src: String,
    /// The table and view shown, by name (None: the first).
    pub table: Option<String>,
    pub view: Option<String>,
    pub height: f32,
    /// Dragged wider or narrower than the text column, centred on it (None: the column's width).
    pub width: Option<f32>,
}

impl TableRef {
    pub fn new(src: impl Into<String>) -> Self { TableRef { src: src.into(), table: None, view: None, height: DEFAULT_HEIGHT, width: None } }
}
