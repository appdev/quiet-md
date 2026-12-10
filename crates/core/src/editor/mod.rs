//! The editing core: every structural change to a document goes through
//! [`core::Core`].

pub mod core;
#[cfg(test)]
pub(crate) mod fuzz_tests;
pub mod json;
pub mod table_ops;
pub mod vim;
