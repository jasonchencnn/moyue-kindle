// SPDX-License-Identifier: AGPL-3.0-or-later
//! Aristotle's e-book page renderer for the Kindle Paperwhite 4.
//!
//! It drives Plato's document engine (`plato-core`, AGPL-3.0, by Bastien
//! Dejean; <https://github.com/baskerville/plato>) without any of Plato's
//! Kobo UI: Plato's HTML engine lays out EPUB with our font, justification
//! and Liang hyphenation. MuPDF (through Plato) handles fixed-layout formats.
//! MOBI and KF8 are converted to EPUB. This crate adds what a reader around it needs:
//!
//! - [`style::Style`]: page geometry and Polish-friendly typesetting defaults;
//! - [`book::Book`]: opening, pagination, chapter titles, page rendering;
//! - [`page::Page`]: full-screen 8-bit buffers with the framebuffer's stride,
//!   the header and footer ([`page::Chrome`]) and the black and white
//!   version used for fast page turns;
//! - [`screen::Screen`]: the measured page-turn strategy (A2, then GL16).
//! - [`notes`], [`richtext`]: footnotes behind links, and small HTML
//!   fragments as styled paragraphs for popups.
//!
//! # Runtime data
//!
//! Plato opens its fonts (`fonts/`), stylesheets (`css/`) and hyphenation
//! patterns (`hyphenation-patterns/`) by paths relative to the current
//! directory. [`use_data_dir`] changes into a directory laid out like that;
//! `tools/build-render.sh` assembles it next to the binary as `data/`.

pub mod book;
#[cfg(all(test, feature = "crengine"))]
mod book_tests;
#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
pub mod crengine;
pub mod fixed;
pub mod formatting_progress;
pub mod handoff;
mod kf8;
pub mod lang;
pub mod locator;
pub mod mobi;
#[cfg(feature = "moyue-engine")]
pub mod moyue;
pub mod notes;
pub mod page;
pub mod partial;
pub mod position;
#[cfg(feature = "moyue-engine")]
pub mod preview;
pub mod restyle;
pub mod richtext;
#[cfg(feature = "hal")]
pub mod screen;
pub mod style;
pub mod txt;
pub mod vertical;

/// Plato's core, for callers that need its types (errors, locations)
/// without depending on the Plato submodule themselves.
pub use plato_core;

use std::io;
use std::path::Path;

/// Make `dir` the current directory, so Plato finds its runtime data. Turn
/// any relative book path into an absolute one before calling this.
pub fn use_data_dir(dir: &Path) -> io::Result<()> {
    for needed in ["fonts", "css", "hyphenation-patterns"] {
        if !dir.join(needed).is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} has no {needed}/ (see docs/reader.md)", dir.display()),
            ));
        }
    }
    std::env::set_current_dir(dir)
}
