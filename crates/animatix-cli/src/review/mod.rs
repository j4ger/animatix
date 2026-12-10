//! `audit` and `measure` share structural and pixel facts. Only `audit` runs
//! rules and requests extra paint probes.

pub(crate) mod budget;
pub(crate) mod delta;
pub(crate) mod execute;
pub(crate) mod facts;
pub(crate) mod markers;
pub(crate) mod probe;
pub(crate) mod render;
pub(crate) mod report;
pub(crate) mod rule_meta;
pub(crate) mod rules;
pub(crate) mod run_state;
pub(crate) mod samples;
pub(crate) mod types;
pub(crate) mod verify_frames;

pub(crate) use execute::run_review;
pub(crate) use rule_meta::AuditTier;
pub(crate) use types::{Detail, FailOn, Policy, ReviewOptions, SampleSpec, parse_sample_spec};
