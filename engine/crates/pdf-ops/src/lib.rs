//! PDF structure operations. Pure Rust: no WebAssembly types, no I/O.
//!
//! Each operation is one module built on two shared primitives:
//! [`Files`] (zero-copy input) and [`Output`] (page import + writing).

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod error;
mod import;
mod input;
mod merge;

#[cfg(test)]
mod test_util;

pub use error::Error;
pub use import::{Geometry, Importer, Output, Overlay, PageSpec};
pub use input::Files;
pub use merge::merge;
