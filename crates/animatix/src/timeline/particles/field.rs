//! Deterministic math-space vector field sampler and batch4 integrators for `Emitter`.

use smallvec::SmallVec;

use crate::timeline::Environment;
use crate::timeline::build::plot::{FastVectorField, eval_vec2_field_source};
use crate::timeline::plot::{FuncSource, ProceduralPlot};

/// Fixed base integration step (30 Hz) for lifetimes up to `MAX_STEPS / 30` (4.0 s).
const BASE_STEP_S: f64 = 1.0 / 30.0;
/// Hard per-particle substep cap; emitter-wide `dt_e = (e.life / MAX_STEPS).max(BASE_STEP_S)`
/// prevents retroactive step-size discontinuities for long lifetimes up to 600 s.
const MAX_STEPS: usize = 120;
const EPS: f64 = 1e-12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FieldMode {
    #[default]
    Velocity,
    Force,
}

enum SamplerBackend {
    Fast(Box<FastVectorField>),
    Fallback {
        source: FuncSource,
        env: Box<Environment>,
    },
}

/// Concrete (non-generic) per-frame `VectorField` sampler for `Emitter` advection.
#[doc(hidden)]
pub struct VectorFieldSampler {
    field_to_world: kurbo::Affine,
    world_to_field: kurbo::Affine,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    half_w: f64,
    half_h: f64,
    x_scale: f64,
    y_scale: f64,
    max_math_mag: f64,
    backend: SamplerBackend,
}

/// Per-particle input state for 4-wide math-space integration.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ParticleFieldInput {
    pub(crate) birth_world: kurbo::Point,
    pub(crate) v0_world: [f64; 2],
    pub(crate) accel_world: [f64; 2],
    pub(crate) age: f64,
}

impl VectorFieldSampler {
    /// Construct a frame-local sampler from a `VectorField`'s world transform,
    /// `ProceduralPlot` metadata, active `FuncSource`, and frame `Environment`.
    ///
    /// Matches `field_eval::math_to_screen` (`fields.rs:361,394`, `procedural.rs:504`):
    /// `plot.p_size` stores half-extents `[full_w * 0.5, full_h * 0.5]` and `VectorField`
    /// renders without graph padding.
    pub(crate) fn new(
        field_to_world: kurbo::Affine,
        plot: &ProceduralPlot,
        source: FuncSource,
        env: Environment,
    ) -> Option<Self> {
        if field_to_world.determinant().abs() <= EPS {
            return None;
        }
        let full_w = plot.p_size[0] * 2.0;
        let full_h = plot.p_size[1] * 2.0;
        let x_span = plot.p_x_domain[1] - plot.p_x_domain[0];
        let y_span = plot.p_y_domain[1] - plot.p_y_domain[0];
        if !full_w.is_finite()
            || !full_h.is_finite()
            || full_w <= 1e-9
            || full_h <= 1e-9
            || !x_span.is_finite()
            || !y_span.is_finite()
            || x_span.abs() <= EPS
            || y_span.abs() <= EPS
        {
            return None;
        }

        let x_scale = full_w / x_span;
        let y_scale = -full_h / y_span;
        let max_math_mag = (x_span.hypot(y_span).max(1.0)) * 100.0;
        let backend = match FastVectorField::compile(&source, &env) {
            Some(fast) => SamplerBackend::Fast(Box::new(fast)),
            None => SamplerBackend::Fallback {
                source,
                env: Box::new(env),
            },
        };

        Some(Self {
            field_to_world,
            world_to_field: field_to_world.inverse(),
            x_domain: plot.p_x_domain,
            y_domain: plot.p_y_domain,
            half_w: plot.p_size[0],
            half_h: plot.p_size[1],
            x_scale,
            y_scale,
            max_math_mag,
            backend,
        })
    }

    #[inline]
    fn world_point_to_math(&self, p: kurbo::Point) -> [f64; 2] {
        let local = self.world_to_field * p;
        [
            self.x_domain[0] + (local.x + self.half_w) / self.x_scale,
            self.y_domain[0] + (local.y - self.half_h) / self.y_scale,
        ]
    }

    #[inline]
    fn world_vec_to_math(&self, v: [f64; 2]) -> [f64; 2] {
        let c = self.world_to_field.as_coeffs();
        let lx = c[0] * v[0] + c[2] * v[1];
        let ly = c[1] * v[0] + c[3] * v[1];
        [lx / self.x_scale, ly / self.y_scale]
    }

    #[inline]
    fn math_point_to_world(&self, m: [f64; 2]) -> [f64; 2] {
        let lx = -self.half_w + (m[0] - self.x_domain[0]) * self.x_scale;
        let ly = self.half_h + (m[1] - self.y_domain[0]) * self.y_scale;
        let w = self.field_to_world * kurbo::Point::new(lx, ly);
        [w.x, w.y]
    }

    #[inline]
    fn math_vec_to_world(&self, v: [f64; 2]) -> [f64; 2] {
        let lx = v[0] * self.x_scale;
        let ly = v[1] * self.y_scale;
        let c = self.field_to_world.as_coeffs();
        [c[0] * lx + c[2] * ly, c[1] * lx + c[3] * ly]
    }

    #[inline]
    fn clamp_field(&self, v: [f64; 2]) -> [f64; 2] {
        if !v[0].is_finite() || !v[1].is_finite() {
            return [0.0, 0.0];
        }
        let mag = v[0].hypot(v[1]);
        if !mag.is_finite() {
            return [0.0, 0.0];
        }
        if mag > self.max_math_mag {
            let scale = self.max_math_mag / mag;
            [v[0] * scale, v[1] * scale]
        } else {
            v
        }
    }

    #[inline]
    fn sample_batch4(
        &mut self,
        xs: [f64; 4],
        ys: [f64; 4],
        count: usize,
        scratch4: &mut SmallVec<[[f64; 4]; 32]>,
    ) -> [[f64; 2]; 4] {
        let raw = match &mut self.backend {
            SamplerBackend::Fast(fast) => fast.eval_batch4(xs, ys, scratch4),
            SamplerBackend::Fallback { source, env } => {
                let mut out = [[0.0; 2]; 4];
                for l in 0..count {
                    out[l] = eval_vec2_field_source(source, env, xs[l], ys[l]);
                }
                out
            },
        };
        let mut out = [[0.0; 2]; 4];
        for l in 0..count {
            out[l] = self.clamp_field(raw[l]);
        }
        out
    }

    /// Integrate up to 4 active particles deterministically from `0` to `age` in math space,
    /// returning `(x, y, vx, vy)` in world pixel coordinates.
    pub(crate) fn integrate_chunk4(
        &mut self,
        inputs: &[ParticleFieldInput],
        mode: FieldMode,
        strength: f64,
        drag: f64,
        emitter_life: f64,
        scratch4: &mut SmallVec<[[f64; 4]; 32]>,
    ) -> [(f64, f64, f64, f64); 4] {
        debug_assert!(!inputs.is_empty() && inputs.len() <= 4);
        let count = inputs.len();
        let dt_e = (emitter_life / MAX_STEPS as f64).max(BASE_STEP_S);

        let mut px = [0.0; 4];
        let mut py = [0.0; 4];
        let mut vx = [0.0; 4];
        let mut vy = [0.0; 4];
        let mut ax0 = [0.0; 4];
        let mut ay0 = [0.0; 4];
        let mut full_steps = [0usize; 4];
        let mut rem = [0.0; 4];
        let mut ages = [0.0; 4];
        let mut max_full = 0usize;

        for (l, inp) in inputs.iter().enumerate() {
            let pm = self.world_point_to_math(inp.birth_world);
            let vm = self.world_vec_to_math(inp.v0_world);
            let am = self.world_vec_to_math(inp.accel_world);
            px[l] = pm[0];
            py[l] = pm[1];
            vx[l] = vm[0];
            vy[l] = vm[1];
            ax0[l] = am[0];
            ay0[l] = am[1];
            let age = inp.age.max(0.0);
            ages[l] = age;
            let k = ((age / dt_e).floor() as usize).min(MAX_STEPS);
            full_steps[l] = k;
            rem[l] = (age - k as f64 * dt_e).max(0.0);
            max_full = max_full.max(k);
        }

        let (final_vx, final_vy) = match mode {
            FieldMode::Velocity => self.integrate_velocity_chunk4(
                count, &mut px, &mut py, vx, vy, ax0, ay0, ages, full_steps, rem, max_full, dt_e,
                strength, drag, scratch4,
            ),
            FieldMode::Force => {
                if drag <= 1e-6 {
                    self.integrate_force_verlet_chunk4(
                        count, &mut px, &mut py, &mut vx, &mut vy, ax0, ay0, full_steps, rem,
                        max_full, dt_e, strength, scratch4,
                    );
                } else {
                    self.integrate_force_exp_drag_chunk4(
                        count, &mut px, &mut py, &mut vx, &mut vy, ax0, ay0, full_steps, rem,
                        max_full, dt_e, strength, drag, scratch4,
                    );
                }
                (vx, vy)
            },
        };

        let mut out = [(0.0, 0.0, 0.0, 0.0); 4];
        for l in 0..count {
            let pw = self.math_point_to_world([px[l], py[l]]);
            let vw = self.math_vec_to_world([final_vx[l], final_vy[l]]);
            let ok = pw[0].is_finite() && pw[1].is_finite();
            let (wx, wy) = if ok {
                (pw[0], pw[1])
            } else {
                (inputs[l].birth_world.x, inputs[l].birth_world.y)
            };
            let (wvx, wvy) = if vw[0].is_finite() && vw[1].is_finite() {
                (vw[0], vw[1])
            } else {
                (0.0, 0.0)
            };
            out[l] = (wx, wy, wvx, wvy);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn integrate_velocity_chunk4(
        &mut self,
        count: usize,
        px: &mut [f64; 4],
        py: &mut [f64; 4],
        v0x: [f64; 4],
        v0y: [f64; 4],
        ax: [f64; 4],
        ay: [f64; 4],
        ages: [f64; 4],
        full_steps: [usize; 4],
        rem: [f64; 4],
        max_full: usize,
        dt_e: f64,
        strength: f64,
        drag: f64,
        scratch4: &mut SmallVec<[[f64; 4]; 32]>,
    ) -> ([f64; 4], [f64; 4]) {
        let mut t = [0.0; 4];
        for step in 0..max_full {
            let f1 = self.sample_batch4(*px, *py, count, scratch4);
            let mut mid_x = *px;
            let mut mid_y = *py;
            for l in 0..count {
                if step < full_steps[l] {
                    let [bvx, bvy] = base_vel_at(v0x[l], v0y[l], ax[l], ay[l], drag, t[l]);
                    let k1x = bvx + strength * f1[l][0];
                    let k1y = bvy + strength * f1[l][1];
                    mid_x[l] = px[l] + 0.5 * dt_e * k1x;
                    mid_y[l] = py[l] + 0.5 * dt_e * k1y;
                }
            }
            let f2 = self.sample_batch4(mid_x, mid_y, count, scratch4);
            for l in 0..count {
                if step < full_steps[l] {
                    let [bvx, bvy] =
                        base_vel_at(v0x[l], v0y[l], ax[l], ay[l], drag, t[l] + 0.5 * dt_e);
                    px[l] += dt_e * (bvx + strength * f2[l][0]);
                    py[l] += dt_e * (bvy + strength * f2[l][1]);
                    t[l] += dt_e;
                }
            }
        }

        if rem[..count].iter().any(|&r| r > EPS) {
            let f1 = self.sample_batch4(*px, *py, count, scratch4);
            let mut mid_x = *px;
            let mut mid_y = *py;
            for l in 0..count {
                let h = rem[l];
                if h > EPS {
                    let [bvx, bvy] = base_vel_at(v0x[l], v0y[l], ax[l], ay[l], drag, t[l]);
                    mid_x[l] = px[l] + 0.5 * h * (bvx + strength * f1[l][0]);
                    mid_y[l] = py[l] + 0.5 * h * (bvy + strength * f1[l][1]);
                }
            }
            let f2 = self.sample_batch4(mid_x, mid_y, count, scratch4);
            for l in 0..count {
                let h = rem[l];
                if h > EPS {
                    let [bvx, bvy] =
                        base_vel_at(v0x[l], v0y[l], ax[l], ay[l], drag, t[l] + 0.5 * h);
                    px[l] += h * (bvx + strength * f2[l][0]);
                    py[l] += h * (bvy + strength * f2[l][1]);
                }
            }
        }

        let f_end = self.sample_batch4(*px, *py, count, scratch4);
        let mut out_vx = [0.0; 4];
        let mut out_vy = [0.0; 4];
        for l in 0..count {
            let [bvx, bvy] = base_vel_at(v0x[l], v0y[l], ax[l], ay[l], drag, ages[l]);
            out_vx[l] = bvx + strength * f_end[l][0];
            out_vy[l] = bvy + strength * f_end[l][1];
        }
        (out_vx, out_vy)
    }

    #[allow(clippy::too_many_arguments)]
    fn integrate_force_verlet_chunk4(
        &mut self,
        count: usize,
        px: &mut [f64; 4],
        py: &mut [f64; 4],
        vx: &mut [f64; 4],
        vy: &mut [f64; 4],
        ax0: [f64; 4],
        ay0: [f64; 4],
        full_steps: [usize; 4],
        rem: [f64; 4],
        max_full: usize,
        dt_e: f64,
        strength: f64,
        scratch4: &mut SmallVec<[[f64; 4]; 32]>,
    ) {
        let mut f_cur = self.sample_batch4(*px, *py, count, scratch4);
        for step in 0..max_full {
            let mut vhx = *vx;
            let mut vhy = *vy;
            for l in 0..count {
                if step < full_steps[l] {
                    let ax = ax0[l] + strength * f_cur[l][0];
                    let ay = ay0[l] + strength * f_cur[l][1];
                    vhx[l] = vx[l] + 0.5 * dt_e * ax;
                    vhy[l] = vy[l] + 0.5 * dt_e * ay;
                    px[l] += dt_e * vhx[l];
                    py[l] += dt_e * vhy[l];
                }
            }
            let f_next = self.sample_batch4(*px, *py, count, scratch4);
            for l in 0..count {
                if step < full_steps[l] {
                    let ax = ax0[l] + strength * f_next[l][0];
                    let ay = ay0[l] + strength * f_next[l][1];
                    vx[l] = vhx[l] + 0.5 * dt_e * ax;
                    vy[l] = vhy[l] + 0.5 * dt_e * ay;
                    f_cur[l] = f_next[l];
                }
            }
        }

        if rem[..count].iter().any(|&r| r > EPS) {
            let mut vhx = *vx;
            let mut vhy = *vy;
            for l in 0..count {
                let h = rem[l];
                if h > EPS {
                    let ax = ax0[l] + strength * f_cur[l][0];
                    let ay = ay0[l] + strength * f_cur[l][1];
                    vhx[l] = vx[l] + 0.5 * h * ax;
                    vhy[l] = vy[l] + 0.5 * h * ay;
                    px[l] += h * vhx[l];
                    py[l] += h * vhy[l];
                }
            }
            let f_next = self.sample_batch4(*px, *py, count, scratch4);
            for l in 0..count {
                let h = rem[l];
                if h > EPS {
                    let ax = ax0[l] + strength * f_next[l][0];
                    let ay = ay0[l] + strength * f_next[l][1];
                    vx[l] = vhx[l] + 0.5 * h * ax;
                    vy[l] = vhy[l] + 0.5 * h * ay;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn integrate_force_exp_drag_chunk4(
        &mut self,
        count: usize,
        px: &mut [f64; 4],
        py: &mut [f64; 4],
        vx: &mut [f64; 4],
        vy: &mut [f64; 4],
        ax0: [f64; 4],
        ay0: [f64; 4],
        full_steps: [usize; 4],
        rem: [f64; 4],
        max_full: usize,
        dt_e: f64,
        strength: f64,
        drag: f64,
        scratch4: &mut SmallVec<[[f64; 4]; 32]>,
    ) {
        let half_dt = 0.5 * dt_e;
        for step in 0..max_full {
            let f1 = self.sample_batch4(*px, *py, count, scratch4);
            let mut mid_x = *px;
            let mut mid_y = *py;
            for l in 0..count {
                if step < full_steps[l] {
                    let ax = ax0[l] + strength * f1[l][0];
                    let ay = ay0[l] + strength * f1[l][1];
                    let (mx, my, _, _) =
                        exp_drag_step(px[l], py[l], vx[l], vy[l], ax, ay, drag, half_dt);
                    mid_x[l] = mx;
                    mid_y[l] = my;
                }
            }
            let f2 = self.sample_batch4(mid_x, mid_y, count, scratch4);
            for l in 0..count {
                if step < full_steps[l] {
                    let ax = ax0[l] + strength * f2[l][0];
                    let ay = ay0[l] + strength * f2[l][1];
                    let (nx, ny, nvx, nvy) =
                        exp_drag_step(px[l], py[l], vx[l], vy[l], ax, ay, drag, dt_e);
                    px[l] = nx;
                    py[l] = ny;
                    vx[l] = nvx;
                    vy[l] = nvy;
                }
            }
        }

        if rem[..count].iter().any(|&r| r > EPS) {
            let f1 = self.sample_batch4(*px, *py, count, scratch4);
            let mut mid_x = *px;
            let mut mid_y = *py;
            for l in 0..count {
                let h = rem[l];
                if h > EPS {
                    let ax = ax0[l] + strength * f1[l][0];
                    let ay = ay0[l] + strength * f1[l][1];
                    let (mx, my, _, _) =
                        exp_drag_step(px[l], py[l], vx[l], vy[l], ax, ay, drag, 0.5 * h);
                    mid_x[l] = mx;
                    mid_y[l] = my;
                }
            }
            let f2 = self.sample_batch4(mid_x, mid_y, count, scratch4);
            for l in 0..count {
                let h = rem[l];
                if h > EPS {
                    let ax = ax0[l] + strength * f2[l][0];
                    let ay = ay0[l] + strength * f2[l][1];
                    let (nx, ny, nvx, nvy) =
                        exp_drag_step(px[l], py[l], vx[l], vy[l], ax, ay, drag, h);
                    px[l] = nx;
                    py[l] = ny;
                    vx[l] = nvx;
                    vy[l] = nvy;
                }
            }
        }
    }
}

#[inline]
fn base_vel_at(vx0: f64, vy0: f64, ax: f64, ay: f64, drag: f64, t: f64) -> [f64; 2] {
    if drag > 1e-6 {
        let vtx = ax / drag;
        let vty = ay / drag;
        let decay = (-drag * t).exp();
        [(vx0 - vtx) * decay + vtx, (vy0 - vty) * decay + vty]
    } else {
        [vx0 + ax * t, vy0 + ay * t]
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn exp_drag_step(
    px: f64,
    py: f64,
    vx: f64,
    vy: f64,
    ax: f64,
    ay: f64,
    drag: f64,
    h: f64,
) -> (f64, f64, f64, f64) {
    let vtx = ax / drag;
    let vty = ay / drag;
    let decay = (-drag * h).exp();
    let one_minus = 1.0 - decay;
    (
        px + (vx - vtx) * one_minus / drag + vtx * h,
        py + (vy - vty) * one_minus / drag + vty * h,
        (vx - vtx) * decay + vtx,
        (vy - vty) * decay + vty,
    )
}
