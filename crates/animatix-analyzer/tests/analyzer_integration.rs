//! Integration tests for `animatix-analyzer` share a single test harness binary.
//!
//! Each module keeps its original regression cases. A previous command such as
//! `cargo test -p animatix-analyzer --test broken_corpus case_name` is now
//! `cargo test -p animatix-analyzer --test analyzer_integration broken_corpus::case_name`.

mod analyzer_diagnostics;
mod broken_corpus;
