//! Deterministic world-space particles. The emitter owns the schedule in the ECS.
mod build;
mod clip;
mod field;
pub(super) use clip::{local_property, validate_op};
pub(crate) use field::FieldMode;
pub use field::VectorFieldSampler;
mod render;
mod schedule;
mod template;

use crate::timeline::{ActorPoint, EntityId};
pub(crate) use build::{build, emit, set_rate};
pub(crate) use render::evaluate;
use schedule::{Schedule, hash};

#[derive(Clone, Debug)]
pub(crate) struct Emitter {
    schedule: Schedule,
    origin: Option<(EntityId, ActorPoint)>,
    seed: u64,
    life: f64,
    speed: f64,
    radius: f64,
    spread: f64,
    heading: f64,
    jitter: f64,
    style: Style,
    template: Option<template::Template>,
    shrink: bool,
    clock_scale: f64,
    motion: Option<Motion>,
    scale: Option<[f64; 2]>,
    angle: [f64; 2],
    spin: [f64; 2],
    acceleration: Option<[f64; 2]>,
    drag: f64,
    align_to_velocity: bool,
    spread_box: [f64; 2],
    prewarm: bool,
    field: Option<EntityId>,
    field_mode: FieldMode,
    field_strength: f64,
}
impl Emitter {
    /// Read the authored births-per-second value. The scheduler stores rates
    /// divided by the plan clock scale so a stretched plan preserves particle
    /// counts; property reads convert back to the declaration's units.
    pub(crate) fn rate_at(&self, time_s: f64) -> f32 {
        (self.schedule.rate_at(time_s) * self.clock_scale) as f32
    }

    pub(super) fn end_hint(&self) -> f64 {
        self.schedule.end_hint(self.life * self.clock_scale)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    Bubble,
    Dust,
    Spark,
}

#[derive(Clone, Copy, Debug)]
enum Motion {
    Linear,
    Drift,
    Ballistic,
    Bubble,
    Dust,
}

#[cfg(test)]
mod tests;
