//! Structural and pixel fact gathering for `audit`, which runs the rule set
//! and requests extra paint probes.

pub(crate) mod budget;
pub(crate) mod delta;
pub(crate) mod execute;
pub(crate) mod facts;
pub(crate) mod facts_content;
pub(crate) mod markers;
pub(crate) mod probe;
pub(crate) mod render;
pub(crate) mod report;
pub(crate) mod rule_meta;
pub(crate) mod rules;
pub(crate) mod run_state;
pub(crate) mod samples;
pub(crate) mod types;
pub mod verify_frames;

pub(crate) use execute::{
    PrebuiltReview, run_review, run_review_with_prebuilt, run_review_with_source,
};
pub use rule_meta::AuditTier;
pub use types::{Detail, FailOn, Policy, SampleSpec};
pub(crate) use types::{ReviewOptions, parse_sample_spec};
