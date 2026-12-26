//! Easing curves: the `Easing` enum, name registry, application, and parsing.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// Available easing curves for animation interpolation.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Easing {
    /// No easing; progress is linear.
    Linear,
    /// Ease in — starts slow and accelerates.
    EaseIn,
    /// Ease out — starts fast and decelerates.
    EaseOut,
    /// Ease in-out — slow start and slow end.
    EaseInOut,
    /// Bounce easing, named `bounce_in` in source; it is not gravity (`bounce` action).
    Bounce,
    /// Elastic easing with spring-like overshoot.
    Elastic,
    /// Back easing with a slight backward pull at the start.
    Back,
    /// Exponential easing with rapid acceleration.
    Expo,
    /// Exponential ease-out — fast start, long settle.
    ExpoOut,
    /// Exponential ease-in-out.
    ExpoInOut,
    /// Damped harmonic settle: overshoots once and decays onto the target.
    Spring {
        /// Exponential decay rate of the overshoot, in units of the segment.
        damping: f32,
        /// Oscillation rate, in radians over the segment.
        frequency: f32,
    },
    /// Damped harmonic settle with initial velocity, preserving kinetic continuity.
    SpringV0 {
        /// Exponential decay rate of the overshoot, in units of the segment.
        damping: f32,
        /// Oscillation rate, in radians over the segment.
        frequency: f32,
        /// Normalized initial scalar velocity projected onto the travel direction.
        v0: f32,
    },
    /// Custom cubic-bezier easing: `(p1x, p1y, p2x, p2y)` with P0=(0,0), P3=(1,1).
    CubicBezier([f32; 4]),
    /// Time-mirror of [`Easing::Bounce`] (`1 - Bounce(1 - u)`). Produced only by
    /// [`Easing::mirror`] for a yoyo return leg; not authored by name.
    BounceOut,
    /// Elastic ease-out: overshoots early and decays onto `1.0` (authored as `elastic_out`,
    /// and also the time-mirror of [`Easing::Elastic`]).
    ElasticOut,
    /// Symmetric elastic ease-in-out (authored as `elastic_in_out`).
    ElasticInOut,
    /// Time-mirror of [`Easing::Back`]. Produced only by [`Easing::mirror`].
    BackOut,
    /// Time-mirror of [`Easing::Spring`]. Produced only by [`Easing::mirror`].
    SpringOut {
        /// Exponential decay rate of the overshoot, in units of the segment.
        damping: f32,
        /// Oscillation rate, in radians over the segment.
        frequency: f32,
    },
    /// Time-mirror of [`Easing::SpringV0`]. Produced only by [`Easing::mirror`].
    SpringV0Out {
        /// Exponential decay rate of the overshoot, in units of the segment.
        damping: f32,
        /// Oscillation rate, in radians over the segment.
        frequency: f32,
        /// Normalized initial scalar velocity projected onto the travel direction.
        v0: f32,
    },
}

impl Easing {
    /// Apply this curve to a normalized `[0, 1]` progress value.
    pub fn apply(self, progress: f32) -> f32 {
        apply_easing(progress, self)
    }

    /// The time-mirrored curve: `mirror(E).apply(u) == 1 - E.apply(1 - u)`.
    ///
    /// A yoyo return leg replays the out leg backwards, so it needs the same
    /// shape reflected through `(u, v) -> (1 - u, 1 - v)`. Curves with a named
    /// counterpart swap to it; the asymmetric overshoot curves get an
    /// internal `*Out` variant so the reflection is exact rather than an
    /// approximation.
    pub fn mirror(self) -> Self {
        match self {
            Easing::Linear => Easing::Linear,
            Easing::EaseIn => Easing::EaseOut,
            Easing::EaseOut => Easing::EaseIn,
            Easing::EaseInOut => Easing::EaseInOut,
            Easing::Bounce => Easing::BounceOut,
            Easing::BounceOut => Easing::Bounce,
            Easing::Elastic => Easing::ElasticOut,
            Easing::ElasticOut => Easing::Elastic,
            Easing::ElasticInOut => Easing::ElasticInOut,
            Easing::Back => Easing::BackOut,
            Easing::BackOut => Easing::Back,
            Easing::Expo => Easing::ExpoOut,
            Easing::ExpoOut => Easing::Expo,
            Easing::ExpoInOut => Easing::ExpoInOut,
            Easing::Spring { damping, frequency } => Easing::SpringOut { damping, frequency },
            Easing::SpringOut { damping, frequency } => Easing::Spring { damping, frequency },
            Easing::SpringV0 {
                damping,
                frequency,
                v0,
            } => Easing::SpringV0Out {
                damping,
                frequency,
                v0,
            },
            Easing::SpringV0Out {
                damping,
                frequency,
                v0,
            } => Easing::SpringV0 {
                damping,
                frequency,
                v0,
            },
            Easing::CubicBezier([x1, y1, x2, y2]) => {
                Easing::CubicBezier([1.0 - x2, 1.0 - y2, 1.0 - x1, 1.0 - y1])
            },
        }
    }
}

/// Registry of canonical easing names and human-readable labels, used for editor
/// completion, UI presentation, and the "supported values" diagnostic. The ids
/// are what the GUI writes back into source (snake_case forms).
pub const EASING_REGISTRY: &[(&str, &str)] = &[
    ("linear", "Linear"),
    ("ease_in", "Ease In"),
    ("ease_out", "Ease Out"),
    ("ease_in_out", "Ease In Out"),
    ("expo_out", "Expo Out"),
    ("expo_in_out", "Expo In Out"),
    ("spring", "Spring"),
    ("spring_snappy", "Spring Snappy"),
    ("spring_smooth", "Spring Smooth"),
    ("spring_gentle", "Spring Gentle"),
    ("spring_bouncy", "Spring Bouncy"),
    ("bounce_in", "Bounce In"),
    ("elastic", "Elastic"),
    ("elastic_in", "Elastic In"),
    ("elastic_out", "Elastic Out"),
    ("elastic_in_out", "Elastic In Out"),
    ("back", "Back"),
    ("expo", "Expo"),
];

/// Default cubic-bezier control points that approximate `EaseInOut`.
pub const DEFAULT_CUSTOM_EASING: [f32; 4] = [0.42, 0.0, 0.58, 1.0];

/// Default spring parameters: about one and a half visible oscillations and a
/// ~13% first overshoot — deliberate rather than cartoonish.
pub const DEFAULT_SPRING: [f32; 2] = [6.0, 9.0];

/// Apply an easing curve to a normalized progress value clamped to `[0.0, 1.0]`.
///
/// Output is **not** clamped to `[0.0, 1.0]`: overshoot curves (`elastic*`,
/// `back*`, `spring*`, and overshooting `cubic_bezier`) intentionally cross `0.0`
/// or `1.0` for spatial motion. Bounded scalar domains (`opacity`, `fill_opacity`,
/// `stroke_progress`, `char_progress`) clamp at their consumer/render boundary.
pub fn apply_easing(progress: f32, easing: Easing) -> f32 {
    if !progress.is_finite() {
        return 0.0;
    }
    let t = progress.clamp(0.0, 1.0);
    match easing {
        Easing::Linear => t,
        Easing::EaseIn => t * t,
        Easing::EaseOut => t * (2.0 - t),
        Easing::EaseInOut => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                -1.0 + (4.0 - 2.0 * t) * t
            }
        },
        Easing::Bounce => {
            let n1 = 7.5625;
            let d1 = 2.75;
            if t < 1.0 / d1 {
                n1 * t * t
            } else if t < 2.0 / d1 {
                let t = t - 1.5 / d1;
                n1 * t * t + 0.75
            } else if t < 2.5 / d1 {
                let t = t - 2.25 / d1;
                n1 * t * t + 0.9375
            } else {
                let t = t - 2.625 / d1;
                n1 * t * t + 0.984375
            }
        },
        Easing::Elastic => {
            if t == 0.0 || t == 1.0 {
                return t;
            }
            let c4 = (2.0 * std::f32::consts::PI) / 3.0;
            -(2.0_f32.powf(10.0 * (t - 1.0))) * ((t * 10.0 - 10.75) * c4).sin()
        },
        Easing::Back => {
            let c1 = 1.70158;
            let c3 = c1 + 1.0;
            c3 * t * t * t - c1 * t * t
        },
        Easing::Expo => {
            if t == 0.0 {
                0.0
            } else {
                2.0_f32.powf(10.0 * (t - 1.0))
            }
        },
        Easing::ExpoOut => {
            if t >= 1.0 {
                1.0
            } else {
                1.0 - 2.0_f32.powf(-10.0 * t)
            }
        },
        Easing::ExpoInOut => {
            if t <= 0.0 {
                0.0
            } else if t >= 1.0 {
                1.0
            } else if t < 0.5 {
                0.5 * 2.0_f32.powf(20.0 * t - 10.0)
            } else {
                1.0 - 0.5 * 2.0_f32.powf(10.0 - 20.0 * t)
            }
        },
        // 1 - e^(-d t) cos(f t); endpoints pinned because the residual is asymptotic.
        Easing::Spring { damping, frequency } => {
            if t <= 0.0 {
                0.0
            } else if t >= 1.0 {
                1.0
            } else {
                1.0 - (-damping * t).exp() * (frequency * t).cos()
            }
        },
        Easing::SpringV0 {
            damping,
            frequency,
            v0,
        } => {
            if t <= 0.0 {
                0.0
            } else if t >= 1.0 {
                1.0
            } else {
                let decay = (-damping * t).exp();
                let b = if frequency.abs() > 1e-4 {
                    (damping - v0) / frequency
                } else {
                    0.0
                };
                1.0 - decay * ((frequency * t).cos() + b * (frequency * t).sin())
            }
        },
        Easing::CubicBezier(cp) => evaluate_cubic_bezier(t, cp),
        // Mirror-only variants: `1 - base(1 - t)`, exact by construction.
        Easing::BounceOut => 1.0 - apply_easing(1.0 - t, Easing::Bounce),
        Easing::ElasticOut => 1.0 - apply_easing(1.0 - t, Easing::Elastic),
        Easing::ElasticInOut => {
            if t <= 0.0 {
                0.0
            } else if t >= 1.0 {
                1.0
            } else {
                let c5 = (2.0 * std::f32::consts::PI) / 4.5;
                if t < 0.5 {
                    -0.5 * 2.0_f32.powf(20.0 * t - 10.0) * ((20.0 * t - 11.125) * c5).sin()
                } else {
                    0.5 * 2.0_f32.powf(-20.0 * t + 10.0) * ((20.0 * t - 11.125) * c5).sin() + 1.0
                }
            }
        },
        Easing::BackOut => 1.0 - apply_easing(1.0 - t, Easing::Back),
        Easing::SpringOut { damping, frequency } => {
            1.0 - apply_easing(1.0 - t, Easing::Spring { damping, frequency })
        },
        Easing::SpringV0Out {
            damping,
            frequency,
            v0,
        } => {
            1.0 - apply_easing(
                1.0 - t,
                Easing::SpringV0 {
                    damping,
                    frequency,
                    v0,
                },
            )
        },
    }
}

/// Closed-form velocity derivative x'(t) for an easing curve.
pub fn easing_derivative(progress: f32, easing: Easing) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    match easing {
        Easing::Linear => 1.0,
        Easing::EaseIn => 2.0 * t,
        Easing::EaseOut => 2.0 * (1.0 - t),
        Easing::EaseInOut => {
            if t < 0.5 {
                4.0 * t
            } else {
                4.0 * (1.0 - t)
            }
        },
        Easing::Expo => {
            if t <= 0.0 {
                0.0
            } else {
                10.0 * 2.0_f32.ln() * 2.0_f32.powf(10.0 * (t - 1.0))
            }
        },
        Easing::ExpoOut => {
            if t >= 1.0 {
                0.0
            } else {
                10.0 * 2.0_f32.ln() * 2.0_f32.powf(-10.0 * t)
            }
        },
        Easing::ExpoInOut => {
            let ln2 = 2.0_f32.ln();
            if t <= 0.0 || t >= 1.0 {
                0.0
            } else if t < 0.5 {
                10.0 * ln2 * 2.0_f32.powf(20.0 * t - 10.0)
            } else {
                10.0 * ln2 * 2.0_f32.powf(10.0 - 20.0 * t)
            }
        },
        Easing::Back => {
            let c1 = 1.70158;
            let c3 = c1 + 1.0;
            3.0 * c3 * t * t - 2.0 * c1 * t
        },
        Easing::Spring { damping, frequency } => {
            let decay = (-damping * t).exp();
            decay * (damping * (frequency * t).cos() + frequency * (frequency * t).sin())
        },
        Easing::SpringV0 {
            damping,
            frequency,
            v0,
        } => {
            let decay = (-damping * t).exp();
            let b = if frequency.abs() > 1e-4 {
                (damping - v0) / frequency
            } else {
                0.0
            };
            let cos_term = (frequency * t).cos();
            let sin_term = (frequency * t).sin();
            decay * (v0 * cos_term + (damping * b + frequency) * sin_term)
        },
        // Numerical central difference for piecewise/binary-search curves.
        Easing::Bounce | Easing::Elastic | Easing::ElasticInOut | Easing::CubicBezier(_) => {
            let eps = 1e-4;
            let t0 = (t - eps).max(0.0);
            let t1 = (t + eps).min(1.0);
            if (t1 - t0) > 0.0 {
                (apply_easing(t1, easing) - apply_easing(t0, easing)) / (t1 - t0)
            } else {
                1.0
            }
        },
        // Mirror-only variants: `d/du [1 - E(1-u)] = E'(1-u)`.
        Easing::BounceOut => easing_derivative(1.0 - t, Easing::Bounce),
        Easing::ElasticOut => easing_derivative(1.0 - t, Easing::Elastic),
        Easing::BackOut => easing_derivative(1.0 - t, Easing::Back),
        Easing::SpringOut { damping, frequency } => {
            easing_derivative(1.0 - t, Easing::Spring { damping, frequency })
        },
        Easing::SpringV0Out {
            damping,
            frequency,
            v0,
        } => easing_derivative(
            1.0 - t,
            Easing::SpringV0 {
                damping,
                frequency,
                v0,
            },
        ),
    }
}

/// Evaluate a cubic Bézier at x by binary search over `t`, then return `y(t)`.
fn evaluate_cubic_bezier(x: f32, cp: [f32; 4]) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }

    // Binary search for t where Bezier_x(t) = x
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    let mut t = 0.5f32;
    for _ in 0..12 {
        let bx = cubic_bezier_x(t, cp);
        if bx < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    cubic_bezier_y(t, cp)
}

/// Cubic Bézier X(t) = (1-t)³·0 + 3(1-t)²t·p1x + 3(1-t)t²·p2x + t³·1
fn cubic_bezier_x(t: f32, cp: [f32; 4]) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let omt = 1.0 - t;
    3.0 * omt * omt * t * cp[0] + 3.0 * omt * t * t * cp[2] + t * t * t
}

/// Cubic Bézier Y(t) = (1-t)³·0 + 3(1-t)²t·p1y + 3(1-t)t²·p2y + t³·1
fn cubic_bezier_y(t: f32, cp: [f32; 4]) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let omt = 1.0 - t;
    3.0 * omt * omt * t * cp[1] + 3.0 * omt * t * t * cp[3] + t * t * t
}

/// Parse a canonical snake_case easing name or P0 shorthand (`in`, `out`, `in_out`).
/// Argument-taking names resolve to defaults; see [`parse_easing_call`].
pub fn parse_easing_name(raw: &str) -> Option<Easing> {
    match raw {
        "in" | "ease_in" => Some(Easing::EaseIn),
        "out" | "ease_out" => Some(Easing::EaseOut),
        "in_out" | "ease_in_out" => Some(Easing::EaseInOut),
        "expo_out" => Some(Easing::ExpoOut),
        "expo_in_out" => Some(Easing::ExpoInOut),
        "spring" => Some(Easing::Spring {
            damping: DEFAULT_SPRING[0],
            frequency: DEFAULT_SPRING[1],
        }),
        "spring_snappy" => Some(Easing::Spring {
            damping: 10.0,
            frequency: 10.0,
        }),
        "spring_smooth" => Some(Easing::Spring {
            damping: 8.0,
            frequency: 0.0,
        }),
        "spring_gentle" => Some(Easing::Spring {
            damping: 5.0,
            frequency: 0.0,
        }),
        "spring_bouncy" => Some(Easing::Spring {
            damping: 4.5,
            frequency: 11.0,
        }),
        "bounce_in" => Some(Easing::Bounce),
        "elastic" | "elastic_in" => Some(Easing::Elastic),
        "elastic_out" => Some(Easing::ElasticOut),
        "elastic_in_out" => Some(Easing::ElasticInOut),
        "back" => Some(Easing::Back),
        "expo" => Some(Easing::Expo),
        "linear" => Some(Easing::Linear),
        "cubic_bezier" => Some(Easing::CubicBezier(DEFAULT_CUSTOM_EASING)),
        _ => None,
    }
}

/// Parse a parameterized easing call. The only place that knows argument arity;
/// rejected forms stay for the build layer to diagnose.
pub fn parse_easing_call(name: &str, args: &[f64]) -> Option<Easing> {
    match name {
        "cubic_bezier" if args.len() == 4 => {
            let cp = args.iter().map(|v| *v as f32).collect::<Vec<_>>();
            Some(Easing::CubicBezier([cp[0], cp[1], cp[2], cp[3]]))
        },
        "spring" if matches!(args.len(), 0..=2) => {
            let damping = args.first().copied().unwrap_or(f64::from(DEFAULT_SPRING[0])) as f32;
            let frequency = args.get(1).copied().unwrap_or(f64::from(DEFAULT_SPRING[1])) as f32;
            Some(Easing::Spring { damping, frequency })
        },
        "spring_v0" if matches!(args.len(), 1..=3) => {
            let damping = args.first().copied().unwrap_or(f64::from(DEFAULT_SPRING[0])) as f32;
            let frequency = args.get(1).copied().unwrap_or(f64::from(DEFAULT_SPRING[1])) as f32;
            let v0 = args.get(2).copied().unwrap_or(0.0) as f32;
            Some(Easing::SpringV0 {
                damping,
                frequency,
                v0,
            })
        },
        _ => None,
    }
}

/// Whether an easing name expects arguments, for the build layer's diagnostic.
pub fn easing_expects_args(name: &str) -> Option<&'static str> {
    match name {
        "cubic_bezier" => Some("cubic_bezier(x1, y1, x2, y2)"),
        "spring" => Some("spring(damping, frequency)"),
        "spring_v0" => Some("spring_v0(damping, frequency, v0)"),
        _ => None,
    }
}

/// Render an easing into the source form that parses back to it, for the
/// inspector's curve readout and anything that writes an easing it did not parse.
pub fn easing_source_form(easing: Easing) -> String {
    match easing {
        Easing::Linear => "linear".to_string(),
        Easing::EaseIn => "ease_in".to_string(),
        Easing::EaseOut => "ease_out".to_string(),
        Easing::EaseInOut => "ease_in_out".to_string(),
        Easing::ExpoOut => "expo_out".to_string(),
        Easing::ExpoInOut => "expo_in_out".to_string(),
        Easing::Bounce => "bounce_in".to_string(),
        Easing::Elastic => "elastic".to_string(),
        Easing::Back => "back".to_string(),
        Easing::Expo => "expo".to_string(),
        Easing::Spring { damping, frequency } => format!("spring({damping}, {frequency})"),
        Easing::SpringV0 {
            damping,
            frequency,
            v0,
        } => format!("spring_v0({damping}, {frequency}, {v0})"),
        Easing::CubicBezier(cp) => format_cubic_bezier(cp),
        // `*Out` variants are produced only by `mirror()` for a yoyo return
        // leg; they have no authored name, so render the curve they mirror.
        Easing::BounceOut => "bounce_in".to_string(),
        Easing::ElasticOut => "elastic_out".to_string(),
        Easing::ElasticInOut => "elastic_in_out".to_string(),
        Easing::BackOut => "back".to_string(),
        Easing::SpringOut { damping, frequency } => format!("spring({damping}, {frequency})"),
        Easing::SpringV0Out {
            damping,
            frequency,
            v0,
        } => format!("spring_v0({damping}, {frequency}, {v0})"),
    }
}

/// Format a cubic-bezier easing as a source call, e.g.
/// `"cubic_bezier(0.42, 0, 0.58, 1)"`.
pub fn format_cubic_bezier(cp: [f32; 4]) -> String {
    format!("cubic_bezier({:.2}, {:.2}, {:.2}, {:.2})", cp[0], cp[1], cp[2], cp[3])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registry feeds GUI/LSP completion and this parser consumes `.amx`; a
    /// one-sided name means the editor offers an easing the engine rejects.
    #[test]
    fn every_registry_id_parses() {
        for (id, label) in EASING_REGISTRY {
            assert!(
                parse_easing_name(id).is_some(),
                "registry id {id:?} ({label:?}) does not parse"
            );
        }
    }

    /// Every curve must be anchored at both ends: the settle target is what the
    /// stage shows, so a curve landing anywhere but 1.0 moves the composition.
    #[test]
    fn every_curve_holds_its_endpoints() {
        let curves = [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::Bounce,
            Easing::Elastic,
            Easing::ElasticOut,
            Easing::ElasticInOut,
            Easing::Back,
            Easing::Expo,
            Easing::ExpoOut,
            Easing::ExpoInOut,
            Easing::Spring {
                damping: DEFAULT_SPRING[0],
                frequency: DEFAULT_SPRING[1],
            },
            Easing::Spring {
                damping: 2.0,
                frequency: 24.0,
            },
            Easing::CubicBezier(DEFAULT_CUSTOM_EASING),
        ];
        for easing in curves {
            assert!(apply_easing(0.0, easing).abs() < 1e-6, "{easing:?} does not start at 0");
            assert!(
                (apply_easing(1.0, easing) - 1.0).abs() < 1e-3,
                "{easing:?} does not land on 1"
            );
        }
    }

    /// Whatever the library renders as source must parse back to the same curve.
    #[test]
    fn source_form_round_trips() {
        let curves = [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::Bounce,
            Easing::Elastic,
            Easing::Back,
            Easing::Expo,
            Easing::ExpoOut,
            Easing::ExpoInOut,
            Easing::Spring {
                damping: 6.0,
                frequency: 9.0,
            },
            Easing::SpringV0 {
                damping: 6.0,
                frequency: 9.0,
                v0: 1.5,
            },
            Easing::CubicBezier([0.16, 1.0, 0.3, 1.0]),
        ];
        for easing in curves {
            let form = easing_source_form(easing);
            let parsed = form.find('(').map_or_else(
                || parse_easing_name(&form),
                |i| {
                    let (name, rest) = form.split_at(i);
                    let args: Vec<f64> = rest
                        .trim_matches(|c| c == '(' || c == ')')
                        .split(',')
                        .filter_map(|v| v.trim().parse().ok())
                        .collect();
                    parse_easing_call(name, &args)
                },
            );
            assert_eq!(parsed, Some(easing), "{easing:?} rendered as {form:?}");
        }
    }

    /// A bezier with the wrong number of control points must be rejected so the
    /// build layer can say so, rather than falling back to a default.
    #[test]
    fn parameterized_eases_check_their_arity() {
        assert!(parse_easing_call("cubic_bezier", &[0.16, 1.0, 0.3]).is_none());
        assert!(
            parse_easing_call("cubic_bezier", &[0.16, 1.0, 0.3, 1.0]).is_some(),
            "the four-point form is the whole reason this exists"
        );
        assert!(parse_easing_call("spring", &[6.0, 9.0]).is_some());
        assert!(parse_easing_call("spring", &[6.0, 9.0, 1.0]).is_none());
        assert!(parse_easing_call("spring_v0", &[6.0, 9.0, 1.0]).is_some());
        assert!(parse_easing_call("ease_out", &[1.0]).is_none());
        assert_eq!(
            parse_easing_call("cubic_bezier", &[0.16, 1.0, 0.3, 1.0]),
            Some(Easing::CubicBezier([0.16, 1.0, 0.3, 1.0]))
        );
    }

    /// The yoyo return leg replays the out leg backwards, so every curve's
    /// mirror must satisfy `mirror(E)(u) == 1 - E(1 - u)` exactly.
    #[test]
    fn mirror_reflects_every_curve() {
        let curves = [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::Bounce,
            Easing::Elastic,
            Easing::Back,
            Easing::Expo,
            Easing::ExpoOut,
            Easing::ExpoInOut,
            Easing::Spring {
                damping: DEFAULT_SPRING[0],
                frequency: DEFAULT_SPRING[1],
            },
            Easing::SpringV0 {
                damping: 6.0,
                frequency: 9.0,
                v0: 1.5,
            },
            Easing::CubicBezier([0.16, 1.0, 0.3, 1.0]),
        ];
        for easing in curves {
            let mirrored = easing.mirror();
            for step in 0..=10 {
                let u = step as f32 / 10.0;
                let expected = 1.0 - apply_easing(1.0 - u, easing);
                let actual = mirrored.apply(u);
                assert!(
                    (actual - expected).abs() < 2e-3,
                    "{easing:?} mirror at u={u}: expected {expected}, got {actual}"
                );
            }
            // Mirroring twice returns the original curve (up to f32 rounding
            // in the reflected cubic-bezier control points).
            let round_trip = mirrored.mirror();
            for step in 0..=10 {
                let u = step as f32 / 10.0;
                assert!(
                    (round_trip.apply(u) - easing.apply(u)).abs() < 2e-3,
                    "double mirror of {easing:?} at u={u}"
                );
            }
        }
    }

    #[test]
    fn test_spring_v0_derivative_formula() {
        let v0 = 8.5;
        let spring = Easing::SpringV0 {
            damping: 12.0,
            frequency: 18.0,
            v0,
        };

        assert_eq!(apply_easing(0.0, spring), 0.0);
        let initial_derivative = easing_derivative(0.0, spring);
        assert!(
            (initial_derivative - v0).abs() < 1e-4,
            "Expected initial derivative {v0}, got {initial_derivative}"
        );
    }

    #[test]
    fn spring_aliases_resolve_settle_and_mirror() {
        let aliases = [
            "spring_snappy",
            "spring_smooth",
            "spring_gentle",
            "spring_bouncy",
        ];
        for name in aliases {
            let easing =
                parse_easing_name(name).unwrap_or_else(|| panic!("expected {name} to parse"));
            assert!(
                matches!(easing, Easing::Spring { .. }),
                "expected {name} to resolve to Easing::Spring, got {easing:?}"
            );
            assert!(apply_easing(0.0, easing).abs() < 1e-6, "{name} start != 0");
            assert!((apply_easing(1.0, easing) - 1.0).abs() < 1e-6, "{name} end != 1");
            // Mirror satisfies mirror(E)(u) == 1 - E(1 - u).
            let mirrored = easing.mirror();
            for step in 0..=10 {
                let u = step as f32 / 10.0;
                let expected = 1.0 - apply_easing(1.0 - u, easing);
                let actual = mirrored.apply(u);
                assert!(
                    (actual - expected).abs() < 1e-5,
                    "{name} mirror mismatch at u={u}: expected {expected}, got {actual}"
                );
            }
            // Derivative is finite everywhere.
            assert!(easing_derivative(0.25, easing).is_finite());
        }

        let max_val = |name: &str| -> f32 {
            let e = parse_easing_name(name).unwrap();
            (0..=1000).map(|i| apply_easing(i as f32 / 1000.0, e)).fold(0.0_f32, f32::max)
        };
        assert!(max_val("spring_smooth") <= 1.0001, "spring_smooth should not overshoot");
        assert!(max_val("spring_gentle") <= 1.0001, "spring_gentle should not overshoot");
        assert!(max_val("spring_snappy") > 1.01 && max_val("spring_snappy") < 1.15);
        assert!(max_val("spring_bouncy") > 1.20, "spring_bouncy should visibly overshoot");
    }

    #[test]
    fn elastic_variants_parse_overshoot_and_mirror_symmetrically() {
        assert_eq!(parse_easing_name("elastic"), Some(Easing::Elastic));
        assert_eq!(parse_easing_name("elastic_in"), Some(Easing::Elastic));
        assert_eq!(parse_easing_name("elastic_out"), Some(Easing::ElasticOut));
        assert_eq!(parse_easing_name("elastic_in_out"), Some(Easing::ElasticInOut));

        // elastic_out overshoots > 1.0 early, while elastic_in pulls < 0.0 late.
        let out_max = (0..=200)
            .map(|i| apply_easing(i as f32 / 200.0, Easing::ElasticOut))
            .fold(0.0_f32, f32::max);
        let in_min = (0..=200)
            .map(|i| apply_easing(i as f32 / 200.0, Easing::Elastic))
            .fold(1.0_f32, f32::min);
        assert!(out_max > 1.2, "elastic_out should overshoot > 1.0: {out_max}");
        assert!(in_min < -0.2, "elastic_in should pull < 0.0: {in_min}");

        for step in 0..=20 {
            let u = step as f32 / 20.0;
            let lhs = apply_easing(u, Easing::ElasticInOut);
            let rhs = 1.0 - apply_easing(1.0 - u, Easing::ElasticInOut);
            assert!((lhs - rhs).abs() < 1e-5, "elastic_in_out asymmetry at u={u}: {lhs} vs {rhs}");
        }
    }
}
