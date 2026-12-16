//! Stateful time-evolving simulation (`evolve`) runtime data structures.

pub(crate) mod series;

pub use series::{BakedData, BakedSeries, BakedTrackState};
