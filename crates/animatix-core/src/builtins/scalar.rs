//! Authoritative pure scalar builtin operations and capability flags.
//!
//! Every monomorphic `f64 -> f64` (arity 1, 2, or 3) standard function is
//! declared once here with its canonical name, aliases, capability bitmask,
//! and panic-safe evaluation kernel. Runtime registration, constant folding,
//! purity checks, and the VM `CallScalar1/2/3` instructions all consume this
//! single table.

use super::easing::{DEFAULT_SPRING, Easing, apply_easing};

/// Semantic capability bitmask for standard callables.
///
/// Each bit corresponds to a distinct compiler/runtime analysis predicate:
/// - [`Self::CONST_FOLDABLE`]: pure mathematical/vector function safe for
///   build-time constant expression evaluation (`utils/expr.rs`).
/// - [`Self::PURE_ENV_ONLY`]: pure function that depends only on its arguments
///   and never reads actor/scene state (`control_flow.rs`).
/// - [`Self::VM_CAPABLE`]: directly lowered and executed by the HIR/VM
///   compiler (`plot/vm_compile.rs`).
/// - [`Self::SAMPLER_SAFE`]: safe inside projection/sampler dependency keys
///   (does not read actor/scene state; `projection/sampler.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BuiltinCaps(u8);

impl BuiltinCaps {
    /// No special purity or VM capabilities.
    pub const NONE: Self = Self(0);
    /// Safe for build-time constant expression folding (`is_pure_const_expr`).
    pub const CONST_FOLDABLE: Self = Self(1 << 0);
    /// Pure env-only function (`expr_is_pure_env_only` in control flow).
    pub const PURE_ENV_ONLY: Self = Self(1 << 1);
    /// Lowered directly by the HIR/VM compiler (`is_compiler_builtin_name`).
    pub const VM_CAPABLE: Self = Self(1 << 2);
    /// Safe for sampler dependency caching (`is_pure_sampler_builtin`).
    pub const SAMPLER_SAFE: Self = Self(1 << 3);

    /// Combine two capability masks.
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// True when every bit in `required` is set in `self`.
    #[inline]
    pub const fn contains(self, required: Self) -> bool {
        (self.0 & required.0) == required.0
    }
}

/// Arity of a monomorphic [`ScalarOp`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ScalarArity {
    /// One `f64` argument.
    Unary = 1,
    /// Two `f64` arguments.
    Binary = 2,
    /// Three `f64` arguments.
    Ternary = 3,
}

// ── Shared panic-safe scalar kernels ────────────────────────────────────────

/// Division matching VM/HIR semantics (`NaN` when dividing by zero).
#[inline]
pub fn safe_div(a: f64, b: f64) -> f64 {
    if b == 0.0 { f64::NAN } else { a / b }
}

/// Remainder matching VM/HIR semantics (`NaN` when dividing by zero).
#[inline]
pub fn safe_rem(a: f64, b: f64) -> f64 {
    if b == 0.0 { f64::NAN } else { a % b }
}

/// Panic-safe clamp (`NaN` when `lo > hi`).
#[inline]
pub fn safe_clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if lo <= hi { v.clamp(lo, hi) } else { f64::NAN }
}

/// Degrees to radians.
#[inline]
pub fn deg_to_rad(value: f64) -> f64 {
    value * std::f64::consts::PI / 180.0
}

/// Radians to degrees.
#[inline]
pub fn rad_to_deg(value: f64) -> f64 {
    value * 180.0 / std::f64::consts::PI
}

/// Step function: `0.0` if `x < edge`, else `1.0`.
#[inline]
pub fn step_f64(edge: f64, x: f64) -> f64 {
    if x < edge { 0.0 } else { 1.0 }
}

/// Hermite `smoothstep(edge0, edge1, x)` with zero-width protection.
#[inline]
pub fn smoothstep_f64(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = safe_div(x - edge0, edge1 - edge0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Deterministic splitmix64 hash — base for seeded stochastic builtins.
#[inline]
pub fn splitmix64(x: u64) -> u64 {
    let z = x.wrapping_add(0x9e3779b97f4a7c15);
    let z = z ^ (z >> 30);
    let z = z.wrapping_mul(0xbf58476d1ce4e5b9);
    let z = z ^ (z >> 27);
    let z = z.wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

/// Deterministic pseudo-random in `[0, 1)` from a `f64` seed.
#[inline]
pub fn seeded_rand_f64(seed: f64) -> f64 {
    splitmix64(seed.to_bits()) as f64 / u64::MAX as f64
}

/// Exact `factorial(n)` returning `NaN` for negative, non-integer, or `> 170`.
#[inline]
pub fn factorial_f64(n: f64) -> f64 {
    if n < 0.0 || n.fract() != 0.0 || n > 170.0 {
        return f64::NAN;
    }
    let mut acc = 1.0_f64;
    for k in 2..=(n as u64) {
        acc *= k as f64;
    }
    acc
}

const DEFAULT_NOISE_SEED: u64 = 0x006e_6f69_7365;

/// Hash one integer lattice point into `[0, 1)`.
fn noise_lattice(seed: u64, x: i64, y: i64) -> f64 {
    let mixed = (x as u64).wrapping_mul(0x9e3779b97f4a7c15) ^ (y as u64).rotate_left(21);
    let h = splitmix64(seed ^ splitmix64(mixed));
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Smooth 2-D value noise in `[0, 1]`. 1-D noise is the `y = 0` slice.
pub fn value_noise(seed: u64, x: f64, y: f64) -> f64 {
    let (ix, iy) = (x.floor(), y.floor());
    let (tx, ty) = (x - ix, y - iy);
    let tx = tx * tx * (3.0 - 2.0 * tx);
    let ty = ty * ty * (3.0 - 2.0 * ty);
    let (ix, iy) = (ix as i64, iy as i64);
    let n00 = noise_lattice(seed, ix, iy);
    let n10 = noise_lattice(seed, ix + 1, iy);
    let n01 = noise_lattice(seed, ix, iy + 1);
    let n11 = noise_lattice(seed, ix + 1, iy + 1);
    let top = n00 + (n10 - n00) * tx;
    let bottom = n01 + (n11 - n01) * tx;
    top + (bottom - top) * ty
}

/// Fractal Brownian motion over value noise, normalized to `[0, 1]`.
pub fn fbm_noise(seed: u64, x: f64, y: f64, octaves: f64) -> f64 {
    let octaves = octaves.clamp(1.0, 8.0).floor() as u32;
    let (mut amp, mut freq, mut sum, mut norm) = (1.0, 1.0, 0.0, 0.0);
    for o in 0..octaves {
        sum += amp * value_noise(seed.wrapping_add(u64::from(o) * 0x9e37_79b9), x * freq, y * freq);
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm
}

/// 1-D value noise with default seed.
#[inline]
pub fn noise1_f64(x: f64) -> f64 {
    value_noise(DEFAULT_NOISE_SEED, x, 0.0)
}

/// 2-D value noise with default seed.
#[inline]
pub fn noise2_f64(x: f64, y: f64) -> f64 {
    value_noise(DEFAULT_NOISE_SEED, x, y)
}

/// 1-D seeded value noise.
#[inline]
pub fn seeded_noise_f64(seed: f64, x: f64) -> f64 {
    value_noise(seed.to_bits(), x, 0.0)
}

/// 2-D seeded value noise.
#[inline]
pub fn seeded_noise2_f64(seed: f64, x: f64, y: f64) -> f64 {
    value_noise(seed.to_bits(), x, y)
}

/// 1-D FBM with default seed.
#[inline]
pub fn fbm1_f64(x: f64, octaves: f64) -> f64 {
    fbm_noise(DEFAULT_NOISE_SEED, x, 0.0, octaves)
}

/// 1-D seeded FBM.
#[inline]
pub fn seeded_fbm_f64(seed: f64, x: f64, octaves: f64) -> f64 {
    fbm_noise(seed.to_bits(), x, 0.0, octaves)
}

/// Closed-form unit step response of a damped harmonic oscillator.
#[inline]
pub fn damped_spring_f64(t: f64, damping: f64, frequency: f64) -> f64 {
    if t <= 0.0 || !t.is_finite() {
        return 0.0;
    }
    let d = damping.max(0.0);
    let w = frequency.max(0.0);
    let decay = (-d * t).exp();
    if w <= 1e-6 {
        1.0 - decay * (1.0 + d * t)
    } else {
        1.0 - decay * ((w * t).cos() + (d / w) * (w * t).sin())
    }
}

/// Closed-form exponentially damped cosine oscillation.
#[inline]
pub fn damped_osc_f64(t: f64, damping: f64, frequency: f64) -> f64 {
    if t < 0.0 || !t.is_finite() {
        return 0.0;
    }
    (-damping.max(0.0) * t).exp() * (frequency * t).cos()
}

#[inline]
fn ease_linear_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::Linear))
}
#[inline]
fn ease_in_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::EaseIn))
}
#[inline]
fn ease_out_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::EaseOut))
}
#[inline]
fn ease_in_out_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::EaseInOut))
}
#[inline]
fn bounce_in_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::Bounce))
}
#[inline]
fn elastic_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::Elastic))
}
#[inline]
fn back_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::Back))
}
#[inline]
fn expo_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::Expo))
}
#[inline]
fn expo_out_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::ExpoOut))
}
#[inline]
fn expo_in_out_f64(t: f64) -> f64 {
    f64::from(apply_easing(t as f32, Easing::ExpoInOut))
}
#[inline]
fn spring_curve_f64(t: f64) -> f64 {
    f64::from(apply_easing(
        t as f32,
        Easing::Spring {
            damping: DEFAULT_SPRING[0],
            frequency: DEFAULT_SPRING[1],
        },
    ))
}

const C_ALL: BuiltinCaps = BuiltinCaps::CONST_FOLDABLE
    .union(BuiltinCaps::PURE_ENV_ONLY)
    .union(BuiltinCaps::VM_CAPABLE)
    .union(BuiltinCaps::SAMPLER_SAFE);
const C_PURE_VM: BuiltinCaps = BuiltinCaps::CONST_FOLDABLE
    .union(BuiltinCaps::PURE_ENV_ONLY)
    .union(BuiltinCaps::VM_CAPABLE);
const C_PURE_SAMPLER: BuiltinCaps =
    BuiltinCaps::PURE_ENV_ONLY.union(BuiltinCaps::SAMPLER_SAFE);
const C_VM_SAMPLER: BuiltinCaps = BuiltinCaps::VM_CAPABLE.union(BuiltinCaps::SAMPLER_SAFE);
const C_EASE: BuiltinCaps = BuiltinCaps::CONST_FOLDABLE
    .union(BuiltinCaps::PURE_ENV_ONLY)
    .union(BuiltinCaps::VM_CAPABLE)
    .union(BuiltinCaps::SAMPLER_SAFE);

macro_rules! define_scalar_ops {
    (
        unary: [ $( $u_var:ident => $u_name:literal, aliases: [ $($u_alias:literal),* ], caps: $u_caps:expr, fn: $u_fn:path ),* $(,)? ],
        binary: [ $( $b_var:ident => $b_name:literal, aliases: [ $($b_alias:literal),* ], caps: $b_caps:expr, fn: $b_fn:path ),* $(,)? ],
        ternary: [ $( $t_var:ident => $t_name:literal, aliases: [ $($t_alias:literal),* ], caps: $t_caps:expr, fn: $t_fn:path ),* $(,)? ],
    ) => {
        /// Monomorphic pure scalar (`f64`) builtin operations.
        ///
        /// Encoded directly as a `u8` in the VM `Instr::flags` field for
        /// `CallScalar1` / `CallScalar2` / `CallScalar3`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum ScalarOp {
            $( $u_var, )*
            $( $b_var, )*
            $( $t_var, )*
        }

        impl ScalarOp {
            /// Every monomorphic scalar builtin operation.
            pub const ALL: &'static [Self] = &[
                $( Self::$u_var, )*
                $( Self::$b_var, )*
                $( Self::$t_var, )*
            ];

            /// Total number of scalar operations.
            pub const COUNT: usize = Self::ALL.len();

            /// Decode a `ScalarOp` from its `u8` VM instruction tag.
            #[inline]
            pub const fn from_u8(tag: u8) -> Option<Self> {
                let idx = tag as usize;
                if idx < Self::ALL.len() {
                    Some(Self::ALL[idx])
                } else {
                    None
                }
            }

            /// Resolve a bare or `std::`-qualified function name (or alias).
            #[inline]
            pub fn from_name(name: &str) -> Option<Self> {
                let bare = name.strip_prefix("std::").unwrap_or(name);
                match bare {
                    $( $u_name $( | $u_alias )* => Some(Self::$u_var), )*
                    $( $b_name $( | $b_alias )* => Some(Self::$b_var), )*
                    $( $t_name $( | $t_alias )* => Some(Self::$t_var), )*
                    _ => None,
                }
            }

            /// Canonical unqualified source name.
            #[inline]
            pub const fn canonical_name(self) -> &'static str {
                match self {
                    $( Self::$u_var => $u_name, )*
                    $( Self::$b_var => $b_name, )*
                    $( Self::$t_var => $t_name, )*
                }
            }

            /// Additional accepted source aliases (empty if none).
            #[inline]
            pub const fn aliases(self) -> &'static [&'static str] {
                match self {
                    $( Self::$u_var => &[ $($u_alias),* ], )*
                    $( Self::$b_var => &[ $($b_alias),* ], )*
                    $( Self::$t_var => &[ $($t_alias),* ], )*
                }
            }

            /// Number of `f64` arguments accepted.
            #[inline]
            pub const fn arity(self) -> ScalarArity {
                match self {
                    $( Self::$u_var => ScalarArity::Unary, )*
                    $( Self::$b_var => ScalarArity::Binary, )*
                    $( Self::$t_var => ScalarArity::Ternary, )*
                }
            }

            /// Semantic capability bitmask for compiler/purity analyses.
            #[inline]
            pub const fn caps(self) -> BuiltinCaps {
                match self {
                    $( Self::$u_var => $u_caps, )*
                    $( Self::$b_var => $b_caps, )*
                    $( Self::$t_var => $t_caps, )*
                }
            }

            /// Evaluate a unary scalar op (returns `NaN` if arity mismatches).
            #[inline]
            pub fn eval1(self, a: f64) -> f64 {
                match self {
                    $( Self::$u_var => $u_fn(a), )*
                    _ => f64::NAN,
                }
            }

            /// Evaluate a binary scalar op (returns `NaN` if arity mismatches).
            #[inline]
            pub fn eval2(self, a: f64, b: f64) -> f64 {
                match self {
                    $( Self::$b_var => $b_fn(a, b), )*
                    _ => f64::NAN,
                }
            }

            /// Evaluate a ternary scalar op (returns `NaN` if arity mismatches).
            #[inline]
            pub fn eval3(self, a: f64, b: f64, c: f64) -> f64 {
                match self {
                    $( Self::$t_var => $t_fn(a, b, c), )*
                    _ => f64::NAN,
                }
            }
        }
    };
}

define_scalar_ops! {
    unary: [
        Sin         => "sin",          aliases: [],             caps: C_ALL,          fn: f64::sin,
        Cos         => "cos",          aliases: [],             caps: C_ALL,          fn: f64::cos,
        Tan         => "tan",          aliases: [],             caps: C_ALL,          fn: f64::tan,
        Asin        => "asin",         aliases: [],             caps: C_PURE_VM,      fn: f64::asin,
        Acos        => "acos",         aliases: [],             caps: C_PURE_VM,      fn: f64::acos,
        Atan        => "atan",         aliases: [],             caps: C_ALL,          fn: f64::atan,
        Sinh        => "sinh",         aliases: [],             caps: C_ALL,          fn: f64::sinh,
        Cosh        => "cosh",         aliases: [],             caps: C_ALL,          fn: f64::cosh,
        Tanh        => "tanh",         aliases: [],             caps: C_ALL,          fn: f64::tanh,
        Sqrt        => "sqrt",         aliases: [],             caps: C_ALL,          fn: f64::sqrt,
        Cbrt        => "cbrt",         aliases: [],             caps: C_ALL,          fn: f64::cbrt,
        Exp         => "exp",          aliases: [],             caps: C_ALL,          fn: f64::exp,
        Ln          => "ln",           aliases: ["log"],        caps: C_ALL,          fn: f64::ln,
        Log2        => "log2",         aliases: [],             caps: C_ALL,          fn: f64::log2,
        Log10       => "log10",        aliases: [],             caps: C_PURE_VM,      fn: f64::log10,
        Floor       => "floor",        aliases: [],             caps: C_ALL,          fn: f64::floor,
        Ceil        => "ceil",         aliases: [],             caps: C_ALL,          fn: f64::ceil,
        Round       => "round",        aliases: [],             caps: C_ALL,          fn: f64::round,
        Signum      => "signum",       aliases: ["sign"],       caps: C_ALL,          fn: f64::signum,
        Fract       => "fract",        aliases: [],             caps: C_ALL,          fn: f64::fract,
        Deg         => "deg",          aliases: ["deg_to_rad"], caps: C_ALL,          fn: deg_to_rad,
        Rad         => "rad",          aliases: ["rad_to_deg"], caps: C_ALL,          fn: rad_to_deg,
        Noise       => "noise",        aliases: [],             caps: C_VM_SAMPLER,   fn: noise1_f64,
        SeededRand  => "seeded_rand",  aliases: [],             caps: C_VM_SAMPLER,   fn: seeded_rand_f64,
        Factorial   => "factorial",    aliases: [],             caps: C_VM_SAMPLER,   fn: factorial_f64,
        EaseLinear  => "ease_linear",  aliases: [],             caps: C_EASE,         fn: ease_linear_f64,
        EaseIn      => "ease_in",      aliases: [],             caps: C_EASE,         fn: ease_in_f64,
        EaseOut     => "ease_out",     aliases: [],             caps: C_EASE,         fn: ease_out_f64,
        EaseInOut   => "ease_in_out",  aliases: [],             caps: C_EASE,         fn: ease_in_out_f64,
        BounceIn    => "bounce_in",    aliases: [],             caps: C_EASE,         fn: bounce_in_f64,
        SpringCurve => "spring_curve", aliases: [],             caps: C_EASE,         fn: spring_curve_f64,
        Elastic     => "elastic",      aliases: [],             caps: C_EASE,         fn: elastic_f64,
        Back        => "back",         aliases: [],             caps: C_EASE,         fn: back_f64,
        Expo        => "expo",         aliases: [],             caps: C_EASE,         fn: expo_f64,
        ExpoOut     => "expo_out",     aliases: [],             caps: C_EASE,         fn: expo_out_f64,
        ExpoInOut   => "expo_in_out",  aliases: [],             caps: C_EASE,         fn: expo_in_out_f64,
    ],
    binary: [
        Pow         => "pow",          aliases: [],             caps: C_ALL,          fn: f64::powf,
        Atan2       => "atan2",        aliases: [],             caps: C_ALL,          fn: f64::atan2,
        Hypot       => "hypot",        aliases: [],             caps: C_ALL,          fn: f64::hypot,
        Rem         => "rem",          aliases: [],             caps: C_PURE_SAMPLER.union(BuiltinCaps::VM_CAPABLE), fn: safe_rem,
        Step        => "step",         aliases: [],             caps: C_ALL,          fn: step_f64,
        Noise2      => "noise2",       aliases: [],             caps: C_VM_SAMPLER,   fn: noise2_f64,
        SeededNoise => "seeded_noise", aliases: [],             caps: C_VM_SAMPLER,   fn: seeded_noise_f64,
        Fbm         => "fbm",          aliases: [],             caps: C_VM_SAMPLER,   fn: fbm1_f64,
    ],
    ternary: [
        Smoothstep   => "smoothstep",    aliases: [],           caps: C_PURE_VM,      fn: smoothstep_f64,
        SeededNoise2 => "seeded_noise2", aliases: [],           caps: C_VM_SAMPLER,   fn: seeded_noise2_f64,
        SeededFbm    => "seeded_fbm",    aliases: [],           caps: C_VM_SAMPLER,   fn: seeded_fbm_f64,
        DampedSpring => "damped_spring", aliases: [],           caps: C_EASE,         fn: damped_spring_f64,
        DampedOsc    => "damped_osc",    aliases: [],           caps: C_EASE,         fn: damped_osc_f64,
    ],
}

const _: () = assert!(ScalarOp::COUNT <= 256);

/// Look up the semantic capability bitmask of any standard builtin function
/// (including both monomorphic [`ScalarOp`]s and polymorphic/vector/list/format
/// builtins).
#[inline]
pub fn builtin_caps(name: &str) -> BuiltinCaps {
    let bare = name.strip_prefix("std::").unwrap_or(name);
    if let Some(op) = ScalarOp::from_name(bare) {
        return op.caps();
    }
    match bare {
        // Polymorphic numeric / vector builtins
        "abs" | "min" | "max" | "clamp" | "lerp" => C_ALL,
        "mix" => BuiltinCaps::CONST_FOLDABLE.union(BuiltinCaps::VM_CAPABLE),
        "length" | "normalize" | "dot" | "cross" | "distance" => C_PURE_VM,
        "sum" => C_VM_SAMPLER,
        "len" => BuiltinCaps::VM_CAPABLE,
        // Vector & color constructors
        "vec2" | "vec3" | "vec4" | "rgb" | "rgba" => BuiltinCaps::VM_CAPABLE,
        // Pure interpolation helpers
        "lerp_vec2" | "lerp_color_oklab" => BuiltinCaps::PURE_ENV_ONLY,
        // Pure collection / sequence helpers
        "range" | "linspace" | "repeat" | "arc_lengths" | "list_concat" | "list_push"
        | "list_reverse" | "list_slice" => BuiltinCaps::PURE_ENV_ONLY,
        // Sampler-safe list/curve/format helpers
        "list_set" | "list_swap" | "format" => BuiltinCaps::SAMPLER_SAFE,
        "curve_at" | "curve_smooth" => C_VM_SAMPLER,
        _ => BuiltinCaps::NONE,
    }
}

/// Resolve a bare or `std::`-qualified builtin name to its canonical form when
/// it is eligible for the direct AST fast-path (`eval_ast` / sampler).
#[inline]
pub fn canonical_fast_builtin_name(name: &str) -> Option<&'static str> {
    let bare = name.strip_prefix("std::").unwrap_or(name);
    if let Some(op) = ScalarOp::from_name(bare) {
        if op.caps().contains(BuiltinCaps::SAMPLER_SAFE) {
            return Some(op.canonical_name());
        }
        return None;
    }
    match bare {
        "abs" => Some("abs"),
        "min" => Some("min"),
        "max" => Some("max"),
        "clamp" => Some("clamp"),
        "lerp" => Some("lerp"),
        "format" => Some("format"),
        "list_swap" => Some("list_swap"),
        "list_set" => Some("list_set"),
        "sum" => Some("sum"),
        "curve_at" => Some("curve_at"),
        "curve_smooth" => Some("curve_smooth"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_op_u8_round_trips() {
        for (i, &op) in ScalarOp::ALL.iter().enumerate() {
            assert_eq!(op as usize, i);
            assert_eq!(ScalarOp::from_u8(i as u8), Some(op));
            assert_eq!(ScalarOp::from_name(op.canonical_name()), Some(op));
            assert_eq!(
                ScalarOp::from_name(&format!("std::{}", op.canonical_name())),
                Some(op)
            );
            for &alias in op.aliases() {
                assert_eq!(ScalarOp::from_name(alias), Some(op));
            }
        }
        assert_eq!(ScalarOp::from_u8(ScalarOp::COUNT as u8), None);
    }

    #[test]
    fn panic_safe_clamp_returns_nan_when_inverted() {
        assert!(safe_clamp(5.0, 10.0, 0.0).is_nan());
        assert_eq!(safe_clamp(5.0, 0.0, 10.0), 5.0);
    }
}
