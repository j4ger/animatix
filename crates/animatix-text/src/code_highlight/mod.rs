//! Lightweight syntax highlighting for `Code` blocks.
//!
//! Zero-regex, state-machine tokenizers map language tokens to semantic
//! [`HighlightRole`]s and resolve them through [`HighlightPalette`] so the
//! fast-layout code path runs identically on native and wasm without `syntect`.

mod languages;
mod lexer;
mod palette;

#[cfg(test)]
mod tests;

pub use lexer::highlight_code_lines;
pub use palette::{HighlightPalette, HighlightRole};
