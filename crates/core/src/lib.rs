//! Quiet's document engine, free of any UI: the block model, DocxXML
//! reading and writing, the editing core with undo, the library on disk,
//! and Markdown / HTML import plus Markdown export.

// std calls that panic in a browser (clippy.toml); natively web_time is std, so only here.
#![cfg_attr(target_family = "wasm", deny(clippy::disallowed_methods))]

pub mod app_url;
pub mod block_ref;
pub mod board;
pub mod changes;
pub mod clip_html;
pub mod data_images;
pub mod diff;
pub mod doc_stats;
pub mod drop_later;
pub mod docxml;
pub mod editor;
pub mod file_ids;
pub mod find;
#[cfg(not(target_family = "wasm"))]
pub mod git_history;
#[cfg(test)]
mod format_fuzz_tests;
pub mod guides;
pub mod markdown;
pub mod merge;
pub mod merge_file;
pub mod natural;
pub mod paths;
pub mod pins;
pub mod proofing;
pub mod provenance;
pub mod share_markdown;
pub mod remote;
pub mod shown;
pub mod siyuan;
pub mod spacing;
pub mod spell;
pub mod store;
pub mod web_library;
pub mod sync_base;
pub mod table;
#[cfg(not(target_family = "wasm"))]
pub mod telemetry;
pub mod versions;
pub mod vfs;
pub mod whiteboard;
pub mod top_folders;

pub use fdl_document::{comments, emoji, lang, model, palette, paste, props, share_theme, time};
