//! Unified semantic beat extractor for `--plan`, `--beats-json`, and `--animatic`.

pub use animatix::storyboard::{
    HIGH_CPS_THRESHOLD, SHORT_DWELL_THRESHOLD_S, SemanticBeat, extract_semantic_beats,
    format_plan_table, tile_header_label, write_beats_json,
};
