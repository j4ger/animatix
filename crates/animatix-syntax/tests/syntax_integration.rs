//! Integration tests for `animatix-syntax` share a single test harness binary.
//!
//! Each module keeps its original regression cases. A previous command such as
//! `cargo test -p animatix-syntax --test array_broadcast case_name` is now
//! `cargo test -p animatix-syntax --test syntax_integration array_broadcast::case_name`.

mod common;

mod array_broadcast;
mod assignment_ops;
mod ast_format_coverage;
mod constructors_modifiers_and_layout;
mod dump_ast_recovery;
mod ease_roundtrip;
mod narration;
mod roundtrip_examples;
mod scene_config_promotion;
mod timing_literals_and_interpolation;
