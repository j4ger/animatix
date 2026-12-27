//! OpenType `MATH` box-model layout engine and AsciiMath compiler.

pub mod ast;
pub mod ast_match;
pub mod emit;
pub mod layout;
mod layout_extras;
mod layout_nodes;
pub mod lexer;
pub mod metrics;
pub mod parser;
mod parser_composite;
pub mod symbols;

#[cfg(test)]
mod layout_tests;

pub use ast_match::{count_sub_matches, tag_sub_matches, tokenize_math_spans};
pub use emit::{compile_math, compile_math_grouped};
