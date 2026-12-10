//! Models and formats shared by QingYu's document editor and renderers.
#![cfg_attr(target_family = "wasm", deny(clippy::disallowed_methods))]

pub mod board;
pub mod comments;
pub mod docxml;
pub mod emoji;
pub mod lang;
pub mod markdown;
pub mod model;
pub mod numbering;
pub mod palette;
pub mod paste;
pub mod props;
pub mod share_markdown;
pub mod share_theme;
pub mod table;
pub mod time;
pub mod whiteboard;
