//! Shot-local, seek-independent smoothing. The knots are anchored to the shot
//! start. Crossing a knot slides the cubic B-spline by one sample without
//! resetting velocity or depending on the last rendered frame.
use kurbo::{Affine, Point, Vec2};

pub(super) struct Window {
    start: u64,
    last: u64,
    knot: u64,
    step: u64,
    weights: [f64; 4],
    velocity_weights: [f64; 3],
}

impl Window {
    pub(super) fn new(start: u64, end: u64, time: u64, smooth_ms: u64) -> Option<Self> {
        if smooth_ms == 0 {
            return None;
        }
        let step = (smooth_ms.min(end - start) / 3).max(1);
        let elapsed = time - start;
        let u = (elapsed % step) as f64 / step as f64;
        let v = 1. - u;
        Some(Self {
            start,
            last: end - 1,
            knot: time - elapsed % step,
            step,
            weights: [
                v.powi(3) / 6.,
                (4. - 6. * u * u + 3. * u.powi(3)) / 6.,
                (4. - 6. * v * v + 3. * v.powi(3)) / 6.,
                u.powi(3) / 6.,
            ],
            velocity_weights: [v * v / 2., 0.5 + u * v, u * u / 2.],
        })
    }

    pub(super) fn time(&self, offset: i32) -> u64 {
        let delta = self.step.saturating_mul(u64::from(offset.unsigned_abs()));
        if offset < 0 {
            self.knot.saturating_sub(delta).max(self.start)
        } else {
            self.knot.saturating_add(delta).min(self.last)
        }
    }

    pub(super) fn weights(&self) -> [f64; 4] {
        self.weights
    }

    pub(super) fn follow(
        &self,
        sample: impl Fn(u64) -> Option<Point>,
        transform: Affine,
        lead: [f64; 2],
    ) -> Option<(Point, Vec2)> {
        let [a, b, c, d] = [-1, 0, 1, 2].map(|n| sample(self.time(n)));
        let points = [a?, b?, c?, d?];
        let mut tracked = Vec2::ZERO;
        for (p, w) in points.iter().zip(self.weights) {
            tracked += p.to_vec2() * w;
        }
        let mut offset = Vec2::ZERO;
        for (pair, w) in points.windows(2).zip(self.velocity_weights) {
            // Bound each segment's lead before blending so a high speed reversal
            // uses the response window rather than racing through saturation.
            let travel = (transform * pair[1] - transform * pair[0]) * (400. / self.step as f64);
            offset += lead_offset(travel, lead) * w;
        }
        Some((tracked.to_point(), offset))
    }
}

pub(super) fn lead_offset(travel: Vec2, limits: [f64; 2]) -> Vec2 {
    let bounded = |value: f64, limit: f64| {
        if limit > 0. {
            limit * (value / limit).tanh()
        } else {
            0.
        }
    };
    Vec2::new(bounded(travel.x, limits[0]), bounded(travel.y, limits[1]))
}
