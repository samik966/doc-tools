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

mod compress;
mod content;
mod crypt;
mod error;
mod images;
mod import;
mod info;
mod input;
mod merge;
mod organize;
mod pictures;
mod rotate;
mod security;
mod split;
mod stamp;

#[cfg(test)]
mod test_util;

pub use compress::{rewrite, rewrite_with, Repack};
pub use crypt::{Permissions, Protection};
pub use error::Error;
pub use hayro_syntax::object::ObjectIdentifier as ObjectId;
pub use images::{can_embed, images_from_flat, images_to_pdf, kind as image_kind, Image, Layout};
pub use import::{Geometry, Importer, Output, PageSpec};
pub use info::page_count;
pub use input::{groups_from_flat, Files};
pub use merge::merge;
pub use organize::organize;
pub use pictures::{Picture, Pictures, Replacement, Source as PictureSource};
pub use rotate::rotate;
pub use security::{encryption, protect, unlock, Encryption};
pub use split::split;
pub use stamp::{page_numbers, watermark, PageNumbers, Position, Watermark};
