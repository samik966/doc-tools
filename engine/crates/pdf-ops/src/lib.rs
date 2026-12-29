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
mod fill;
mod images;
mod import;
mod info;
mod input;
mod marks;
mod merge;
mod organize;
pub mod pending;
mod pictures;
mod redact;
mod rotate;
mod security;
mod split;
mod stamp;

#[cfg(test)]
mod test_util;

pub use compress::{rewrite, Repack};
pub use crypt::{Permissions, Protection};
pub use error::Error;
pub use fill::{
    fill_font, fill_form, fill_form_shaped, fill_lines, fill_pieces, form_fields, Field, FieldKind,
    ShapedAnswers, Widget,
};
pub use images::{can_embed, images_from_flat, images_to_pdf, kind as image_kind, Image, Layout};
pub use import::{Geometry, Importer, NamedDests, Output, PageLabels, PageSpec};
pub use info::page_count;
pub use input::{groups_from_flat, split_flat, Files};
pub use marks::{place_marks, text_lines, Mark, MarkKind, Marks, ASCENT, LINE_HEIGHT};
pub use merge::merge;
pub use organize::organize;
pub use pictures::{Picture, Pictures, Source as PictureSource};
pub use redact::{pages_to_flatten, redact, Area, Redaction};
pub use rotate::rotate;
pub use security::{encryption, protect, protect_pending, unlock, unlock_pending, Encryption};
pub use split::split;
pub use stamp::{
    needs_shaping, page_numbers, page_texts, stamp_font, watermark, PageNumbers, Position, Shaped,
    Watermark,
};
