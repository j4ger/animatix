//! Sample the active births and paint their shared artwork in birth order.
use smallvec::SmallVec;

use super::field::ParticleFieldInput;
use super::{Motion, Style, schedule::unit, template::Template};
use crate::primitives::{EvaluateCtx, RenderCommand, TextCompileCtx};
use crate::renderer::error::RenderError;
use crate::timeline::{ActorPoint, VelloPath};
use kurbo::{Circle, Shape};

fn sample([lo, hi]: [f64; 2], unit: f64) -> f64 {
    lo * (1. - unit) + hi * unit
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn apply_wobble(
    mut x: f64,
    y: f64,
    mut vx: f64,
    vy: f64,
    motion: Motion,
    e: &super::Emitter,
    age: f64,
    wobble_unit: f64,
) -> (f64, f64, f64, f64) {
    if matches!(motion, Motion::Bubble | Motion::Drift) {
        let phase = wobble_unit * std::f64::consts::TAU;
        let amplitude = if matches!(motion, Motion::Drift) {
            e.speed * 0.18
        } else {
            e.radius
        };
        x += amplitude * ((age * 3.0 + phase).sin() - phase.sin());
        vx += amplitude * 3.0 * (age * 3.0 + phase).cos();
    }
    (x, y, vx, vy)
}

fn sample_kinematics(
    base: kurbo::Point,
    v0: [f64; 2],
    accel: [f64; 2],
    motion: Motion,
    e: &super::Emitter,
    age: f64,
    wobble_unit: f64,
) -> (f64, f64, f64, f64) {
    let [vx0, vy0] = v0;
    let [ax, ay] = accel;
    let drag = e.drag;
    let (x, y, vx, vy) = if drag > 1e-6 {
        let vtx = ax / drag;
        let vty = ay / drag;
        let decay = (-drag * age).exp();
        let one_minus = 1.0 - decay;
        (
            base.x + (vx0 - vtx) * one_minus / drag + vtx * age,
            base.y + (vy0 - vty) * one_minus / drag + vty * age,
            (vx0 - vtx) * decay + vtx,
            (vy0 - vty) * decay + vty,
        )
    } else {
        (
            base.x + vx0 * age + 0.5 * ax * age * age,
            base.y + vy0 * age + 0.5 * ay * age * age,
            vx0 + ax * age,
            vy0 + ay * age,
        )
    };
    apply_wobble(x, y, vx, vy, motion, e, age, wobble_unit)
}

struct LiveParticle {
    input: ParticleFieldInput,
    life: f64,
    wobble_unit: f64,
    scale_unit: f64,
    angle_unit: f64,
    spin_unit: f64,
}

struct ParticlePaintCtx<'a> {
    e: &'a super::Emitter,
    to_local: kurbo::Affine,
    bubble: bool,
    body_color: peniko::Color,
    outline: Option<(peniko::Color, f32)>,
    glint_color: peniko::Color,
}

#[allow(clippy::too_many_arguments)]
fn emit_particle_visual(
    paint: &ParticlePaintCtx<'_>,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    age: f64,
    life: f64,
    scale_unit: f64,
    angle_unit: f64,
    spin_unit: f64,
    clip_frame: &mut Option<super::clip::ClipFrame<'_>>,
    animated: &mut Vec<RenderCommand>,
    transforms: &mut Vec<kurbo::Affine>,
    paths: &mut Vec<VelloPath>,
) -> Result<(), RenderError> {
    let e = paint.e;
    let fade = if e.shrink {
        ((life - age) / (0.22 * life)).min(1.0)
    } else {
        1.0
    };
    let scale = e.scale.map(|range| sample(range, scale_unit)).unwrap_or_else(|| {
        if e.template.is_some() {
            1.0
        } else {
            0.58 + 0.75 * scale_unit
        }
    }) * fade;
    let vel_angle = if e.align_to_velocity && vx.hypot(vy) > 1e-6 {
        vy.atan2(vx)
    } else {
        0.0
    };
    let rotation =
        vel_angle + (sample(e.angle, angle_unit) + age * sample(e.spin, spin_unit)).to_radians();
    if e.template.is_some() {
        let transform = paint.to_local
            * kurbo::Affine::translate((x, y))
            * kurbo::Affine::rotate(rotation)
            * kurbo::Affine::scale(scale);
        if let Some(frame) = clip_frame {
            if let Some(artwork) = frame.sample(age / life).map_err(RenderError::FrameRender)? {
                if let Some(RenderCommand::VectorInstances {
                    artwork: previous,
                    transforms,
                }) = animated.last_mut()
                    && std::sync::Arc::ptr_eq(previous, &artwork)
                {
                    transforms.push(transform);
                } else {
                    animated.push(RenderCommand::VectorInstances {
                        artwork,
                        transforms: vec![transform],
                    });
                }
            }
        } else {
            transforms.push(transform);
        }
        return Ok(());
    }
    let r = e.radius * scale;
    let circle = Circle::new((x, y), r).to_path(0.2);
    paths.push(VelloPath {
        path: (paint.to_local * circle).into(),
        fill: Some(paint.body_color),
        stroke: paint.outline,
        ..Default::default()
    });
    if paint.bubble {
        let offset = kurbo::Affine::rotate(rotation) * kurbo::Point::new(-r * 0.32, -r * 0.34);
        let spot = Circle::new((x + offset.x, y + offset.y), r * 0.2).to_path(0.15);
        paths.push(VelloPath {
            path: (paint.to_local * spot).into(),
            fill: Some(paint.glint_color),
            ..Default::default()
        });
    }
    Ok(())
}

pub(crate) fn evaluate(
    ctx: &EvaluateCtx,
    _: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let Some(e) = ctx.world.and_then(|w| w.emitters.get(ctx.id)) else {
        return Ok(None);
    };
    let Some(resolver) = ctx.target_resolver else {
        return Ok(None);
    };
    let Some(to_local) = resolver.world_to_particle_space(ctx.id) else {
        return Ok(None);
    };
    let anchor = e.origin.unwrap_or((ctx.id, ActorPoint::Origin));
    let style =
        crate::primitives::sample_shape_style(ctx.style, ctx.caps, ctx.time_ms, ctx.overrides);
    let [r, g, b, a] = style.color;
    let color = |alpha: f32| {
        peniko::Color::from_rgba8(
            (r * 255.) as u8,
            (g * 255.) as u8,
            (b * 255.) as u8,
            (a * alpha * 255.) as u8,
        )
    };
    let bubble = e.style == Style::Bubble;
    let mut batches = e
        .schedule
        .batches(ctx.time_s, e.life * e.clock_scale, e.seed, e.jitter * e.clock_scale, e.prewarm)
        .map_err(|msg| RenderError::FrameRender(msg.into()))?;
    batches.sort_unstable_by(|a, b| {
        a.time
            .total_cmp(&b.time)
            .then(a.track.cmp(&b.track))
            .then(a.group.cmp(&b.group))
    });
    let mut paths = Vec::new();
    let mut clip_frame = match &e.template {
        Some(Template::Animated(clip)) => Some(clip.frame().map_err(RenderError::FrameRender)?),
        _ => None,
    };
    let mut animated = Vec::new();
    let mut transforms = Vec::new();
    let motion = e.motion.unwrap_or(match (&e.template, e.style) {
        (Some(_), _) => Motion::Linear,
        (_, Style::Bubble) => Motion::Bubble,
        (_, Style::Spark) => Motion::Ballistic,
        (_, Style::Dust) => Motion::Dust,
    });
    let paint = ParticlePaintCtx {
        e,
        to_local,
        bubble,
        body_color: color(if bubble { 0.18 } else { 1.0 }),
        outline: bubble.then(|| (color(0.94), 1.15)),
        glint_color: color(0.95),
    };
    let mut field_sampler = e.field.and_then(|fid| resolver.vector_field_sampler(fid));
    let rate_start = e.schedule.rate_start_time();
    let mut last_birth = None;
    let mut last_origin = None;

    if let Some(sampler) = field_sampler.as_mut() {
        let mut live = Vec::new();
        for batch in batches {
            let age = (ctx.time_s - batch.time) / e.clock_scale;
            let ms = (batch.time.max(rate_start).max(0.0) * 1000.0).round() as u64;
            if last_birth != Some(ms) {
                last_origin = resolver.particle_birth_point(anchor.0, anchor.1, ms);
                last_birth = Some(ms);
            }
            let Some(base) = last_origin else { continue };
            for i in 0..batch.count {
                let random = |channel| unit(e.seed, batch.track, batch.group, i, channel);
                let life = e.life * (0.72 + 0.28 * random(1));
                if age >= life {
                    continue;
                }
                let birth_world = if e.spread_box[0] > 0.0 || e.spread_box[1] > 0.0 {
                    kurbo::Point::new(
                        base.x + (random(8) - 0.5) * e.spread_box[0],
                        base.y + (random(9) - 0.5) * e.spread_box[1],
                    )
                } else {
                    base
                };
                let angle = (e.heading + (random(2) - 0.5) * e.spread).to_radians();
                let speed_i = e.speed * (0.65 + 0.65 * random(3));
                let accel_world = e.acceleration.unwrap_or(match motion {
                    Motion::Ballistic => [0.0, 0.84 * e.speed],
                    Motion::Dust => [0.0, -0.2 * e.speed],
                    _ => [0.0, 0.0],
                });
                live.push(LiveParticle {
                    input: ParticleFieldInput {
                        birth_world,
                        v0_world: [angle.cos() * speed_i, angle.sin() * speed_i],
                        accel_world,
                        age,
                    },
                    life,
                    wobble_unit: random(4),
                    scale_unit: random(5),
                    angle_unit: random(6),
                    spin_unit: random(7),
                });
            }
        }
        let mut scratch4: SmallVec<[[f64; 4]; 32]> = SmallVec::new();
        for chunk in live.chunks(4) {
            let mut inputs = [chunk[0].input; 4];
            for (l, p) in chunk.iter().enumerate() {
                inputs[l] = p.input;
            }
            let states = sampler.integrate_chunk4(
                &inputs[..chunk.len()],
                e.field_mode,
                e.field_strength,
                e.drag,
                e.life,
                &mut scratch4,
            );
            for (l, p) in chunk.iter().enumerate() {
                let (x, y, vx, vy) = states[l];
                let (x, y, vx, vy) =
                    apply_wobble(x, y, vx, vy, motion, e, p.input.age, p.wobble_unit);
                emit_particle_visual(
                    &paint,
                    x,
                    y,
                    vx,
                    vy,
                    p.input.age,
                    p.life,
                    p.scale_unit,
                    p.angle_unit,
                    p.spin_unit,
                    &mut clip_frame,
                    &mut animated,
                    &mut transforms,
                    &mut paths,
                )?;
            }
        }
    } else {
        for batch in batches {
            let age = (ctx.time_s - batch.time) / e.clock_scale;
            let ms = (batch.time.max(rate_start).max(0.0) * 1000.0).round() as u64;
            if last_birth != Some(ms) {
                last_origin = resolver.particle_birth_point(anchor.0, anchor.1, ms);
                last_birth = Some(ms);
            }
            let Some(base) = last_origin else { continue };
            for i in 0..batch.count {
                let random = |channel| unit(e.seed, batch.track, batch.group, i, channel);
                let life = e.life * (0.72 + 0.28 * random(1));
                if age >= life {
                    continue;
                }
                let birth_base = if e.spread_box[0] > 0.0 || e.spread_box[1] > 0.0 {
                    kurbo::Point::new(
                        base.x + (random(8) - 0.5) * e.spread_box[0],
                        base.y + (random(9) - 0.5) * e.spread_box[1],
                    )
                } else {
                    base
                };
                let angle = (e.heading + (random(2) - 0.5) * e.spread).to_radians();
                let speed_i = e.speed * (0.65 + 0.65 * random(3));
                let accel = e.acceleration.unwrap_or(match motion {
                    Motion::Ballistic => [0.0, 0.84 * e.speed],
                    Motion::Dust => [0.0, -0.2 * e.speed],
                    _ => [0.0, 0.0],
                });
                let (x, y, vx, vy) = sample_kinematics(
                    birth_base,
                    [angle.cos() * speed_i, angle.sin() * speed_i],
                    accel,
                    motion,
                    e,
                    age,
                    random(4),
                );
                emit_particle_visual(
                    &paint,
                    x,
                    y,
                    vx,
                    vy,
                    age,
                    life,
                    random(5),
                    random(6),
                    random(7),
                    &mut clip_frame,
                    &mut animated,
                    &mut transforms,
                    &mut paths,
                )?;
            }
        }
    }

    if matches!(e.template, Some(Template::Animated(_))) {
        return Ok((!animated.is_empty()).then_some(animated));
    }
    if let Some(Template::Static(template)) = &e.template {
        return Ok((!transforms.is_empty()).then(|| {
            vec![RenderCommand::VectorInstances {
                artwork: template.clone(),
                transforms,
            }]
        }));
    }
    // With no live ink, the emitter has no draw item or measured ink bounds.
    Ok((!paths.is_empty()).then(|| vec![RenderCommand::Paths { paths }]))
}
