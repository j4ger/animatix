//! Integration tests for `animatix-web` share a single test harness binary.
//!
//! Each module keeps its original regression cases. A previous command such as
//! `cargo test -p animatix-web --test site_scenes case_name` is now
//! `cargo test -p animatix-web --test web_integration site_scenes::case_name`.

mod site_scenes;
mod sorting_contract;
