//! Canonical names, typed parameters and documentation of standard functions.

use std::sync::LazyLock;

use crate::callable::{
    CallableDescriptor, CallableParam, CallablePhase, CallableType as T, DefaultValue as D,
};

/// Stable internal identity of standard timeline-producing operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum TimelineBuiltin {
    /// Fade an actor into view.
    FadeIn,
    /// Wipe an actor into view.
    WipeIn,
    /// Set an absolute motion offset.
    Move,
    /// Add a relative motion offset.
    Shift,
    /// Set rotation.
    Rotate,
    /// Set scale.
    Scale,
    /// Draw stroke and fill into view.
    DrawIn,
    /// Reveal content.
    RevealIn,
    /// Erase stroke and fill.
    DrawOut,
    /// Fade an actor out.
    FadeOut,
    /// Carry an actor into the following scene.
    Persist,
    /// Stop carrying an actor.
    Remove,
    /// Wipe content out.
    WipeOut,
    /// Reverse a reveal.
    RevealOut,
    /// Shake the actor.
    Shake,
    /// Pulse the actor.
    Pulse,
    /// Bounce the actor.
    Bounce,
    /// Fade and scale into place.
    SettleIn,
    /// Pop into place with overshoot.
    PopIn,
    /// Grow from an origin.
    GrowIn,
    /// Shrink toward an origin.
    ShrinkOut,
    Exit,
    Clear,
    /// Add a highlight.
    Highlight,
    /// Clear a highlight.
    Unhighlight,
    /// Exchange two actors' layout positions.
    Swap,
    /// Set a container's child order.
    Reorder,
    /// Transfer between two scene placements through a frontmost proxy.
    Handoff,
    /// Emit one batch of particles.
    Burst,
    /// Repeated batches of particles.
    EmitPulse,
    /// Hold a new exposure on a Snapshot.
    Capture,
}

impl TimelineBuiltin {
    /// Every built-in timeline operation, in catalog order.
    pub const ALL: [Self; 31] = [
        Self::FadeIn,
        Self::WipeIn,
        Self::Move,
        Self::Shift,
        Self::Rotate,
        Self::Scale,
        Self::DrawIn,
        Self::RevealIn,
        Self::DrawOut,
        Self::FadeOut,
        Self::Persist,
        Self::Remove,
        Self::WipeOut,
        Self::RevealOut,
        Self::Shake,
        Self::Pulse,
        Self::Bounce,
        Self::SettleIn,
        Self::PopIn,
        Self::GrowIn,
        Self::ShrinkOut,
        Self::Exit,
        Self::Clear,
        Self::Highlight,
        Self::Unhighlight,
        Self::Swap,
        Self::Reorder,
        Self::Handoff,
        Self::Burst,
        Self::EmitPulse,
        Self::Capture,
    ];

    /// Resolve a canonical unqualified name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.descriptor().name == name)
    }

    /// Read this operation's authoritative signature.
    pub fn descriptor(self) -> &'static CallableDescriptor {
        &CALLABLES[self as usize]
    }
}

/// Built-in standard-library namespaces (`std` is the unqualified prelude;
/// domain namespaces require explicit `ns::fn` qualification).
pub const BUILTIN_NAMESPACES: &[&str] = &["std", "phys", "stats", "curve"];

/// Every standard callable. Tooling and execution consume this same table.
pub fn callables() -> &'static [CallableDescriptor] {
    &CALLABLES
}

/// Find a standard function by its qualified name (`phys::damp`, `std::sin`)
/// or unqualified prelude name (`sin`).
pub fn callable(name: &str) -> Option<&'static CallableDescriptor> {
    if let Some(bare) = name.strip_prefix("std::") {
        return CALLABLES.iter().find(|entry| entry.namespace == "std" && entry.name == bare);
    }
    if let Some((ns, fn_name)) = name.split_once("::") {
        return CALLABLES.iter().find(|entry| entry.namespace == ns && entry.name == fn_name);
    }
    CALLABLES.iter().find(|entry| entry.namespace == "std" && entry.name == name)
}

/// A compact type recipe; `CALLABLES` materializes these into the owned
/// `CallableType` values that downstream crates consume.
#[derive(Clone, Copy)]
enum ConstType {
    Any,
    Num,
    Bool,
    Str,
    Vec2,
    Vec3,
    Vec4,
    Color,
    Duration,
    Timeline,
    Actor,
    Easing,
    List(&'static ConstType),
    Union(&'static [ConstType]),
    Enum(&'static [&'static str]),
    Function(&'static [(&'static str, ConstType)], &'static ConstType),
}

#[derive(Clone, Copy)]
enum ConstDefault {
    Num(f64),
    Bool(bool),
    Duration(f64),
}

#[derive(Clone, Copy)]
struct ConstParam {
    name: &'static str,
    ty: ConstType,
    default: Option<ConstDefault>,
    optional: bool,
    variadic: bool,
}

#[derive(Clone, Copy)]
struct ConstCallable {
    namespace: &'static str,
    name: &'static str,
    category: &'static str,
    help: &'static str,
    result: ConstType,
    build: bool,
    groups: &'static [&'static [ConstParam]],
}

const ANY: ConstType = ConstType::Any;
const NUM: ConstType = ConstType::Num;
const BOOL: ConstType = ConstType::Bool;
const STR: ConstType = ConstType::Str;
const VEC2: ConstType = ConstType::Vec2;
const VEC3: ConstType = ConstType::Vec3;
const VEC4: ConstType = ConstType::Vec4;
const COLOR: ConstType = ConstType::Color;
const DURATION: ConstType = ConstType::Duration;
const TIMELINE: ConstType = ConstType::Timeline;
const ACTOR: ConstType = ConstType::Actor;
const EASING: ConstType = ConstType::Easing;
const LIST_ANY: ConstType = ConstType::List(&ANY);
const LIST_NUM: ConstType = ConstType::List(&NUM);
const LIST_ACTOR: ConstType = ConstType::List(&ACTOR);
const ORIGIN: ConstType = ConstType::Union(&[
    VEC2,
    ConstType::Enum(&["center", "left", "right", "top", "bottom"]),
]);
const TARGET_TYPE: ConstType = ConstType::Union(&[ACTOR, LIST_ACTOR]);
const DURATION_OR_NUM: ConstType = ConstType::Union(&[DURATION, NUM]);
const COLOR_OR_VEC3: ConstType = ConstType::Union(&[COLOR, VEC3]);
const VEC2_OR_VEC3: ConstType = ConstType::Union(&[VEC2, VEC3]);
const BOOL_OR_BASELINE: ConstType = ConstType::Union(&[BOOL, ConstType::Enum(&["baseline"])]);

const fn req(name: &'static str, ty: ConstType) -> ConstParam {
    ConstParam {
        name,
        ty,
        default: None,
        optional: false,
        variadic: false,
    }
}

const fn opt(name: &'static str, ty: ConstType) -> ConstParam {
    ConstParam {
        optional: true,
        ..req(name, ty)
    }
}

const fn def(name: &'static str, ty: ConstType, default: ConstDefault) -> ConstParam {
    ConstParam {
        default: Some(default),
        optional: true,
        ..req(name, ty)
    }
}

const TARGET: &[ConstParam] = &[opt("target", TARGET_TYPE)];
const TIMING: &[ConstParam] = &[
    def("duration", DURATION, ConstDefault::Duration(0.0)),
    opt("ease", EASING),
    def("delay", DURATION, ConstDefault::Duration(0.0)),
];
const TARGETS: &[ConstParam] = &[opt("targets", LIST_ACTOR)];
const WIPE: &[ConstParam] = &[opt(
    "direction",
    ConstType::Enum(&["left", "right", "top", "bottom"]),
)];
const REVEAL: &[ConstParam] = &[
    opt("by", ConstType::Enum(&["char", "word", "line"])),
    opt("stagger", DURATION_OR_NUM),
    opt("offset_y", NUM),
    opt("mask", BOOL_OR_BASELINE),
];
const ORDER: &[ConstParam] = &[opt("order", ConstType::Enum(&["forward", "reverse"]))];
const VALUE_NUM: &[ConstParam] = &[req("value", NUM)];
const AB_NUM: &[ConstParam] = &[req("a", NUM), req("b", NUM)];
const T_NUM: &[ConstParam] = &[req("t", NUM)];
const FN_VALUE_NUM: &[(&str, ConstType)] = &[("value", NUM)];
const FN_POINT_VEC2: &[(&str, ConstType)] = &[("point", VEC2)];
const SUM_RANGE_FN: ConstType = ConstType::Function(FN_VALUE_NUM, &NUM);
const PATH_MAP_FN: ConstType = ConstType::Function(FN_POINT_VEC2, &VEC2);

macro_rules! callable {
    ($name:literal, $category:literal, $help:literal, $result:ident, $build:literal, $groups:expr) => {
        ConstCallable {
            namespace: "std",
            name: $name,
            category: $category,
            help: $help,
            result: $result,
            build: $build,
            groups: $groups,
        }
    };
}

macro_rules! ns_callable {
    ($ns:literal, $name:literal, $category:literal, $help:literal, $result:ident, $build:literal, $groups:expr) => {
        ConstCallable {
            namespace: $ns,
            name: $name,
            category: $category,
            help: $help,
            result: $result,
            build: $build,
            groups: $groups,
        }
    };
}

#[rustfmt::skip]
const CATALOG: &[ConstCallable] = &[
    callable!("fade_in", "Entrance", "Fade from transparent to authored or target opacity.", TIMELINE, false, &[TARGET, TIMING, TARGETS, &[opt("to", NUM)]]),
    callable!("wipe_in", "Entrance", "Reveal vector stroke and fill or wipe text from an edge.", TIMELINE, false, &[TARGET, TIMING, TARGETS, WIPE]),
    callable!("move", "Motion", "Set local motion offset or follow a route.", TIMELINE, false, &[ TARGET, &[ opt("to", VEC2), opt("along", LIST_ANY), opt("orient", BOOL), opt("anticipate", DURATION), ], TIMING, TARGETS, ]),
    callable!("shift", "Motion", "Add a relative local motion offset.", TIMELINE, false, &[TARGET, &[req("by", VEC2), opt("anticipate", DURATION)], TIMING, TARGETS]),
    callable!("rotate", "Motion", "Add a relative rotation in radians.", TIMELINE, false, &[TARGET, &[req("by", NUM)], TIMING, TARGETS]),
    callable!("scale", "Motion", "Multiply the authored scale by a factor.", TIMELINE, false, &[TARGET, &[req("by", NUM)], TIMING, TARGETS]),
    callable!("draw_in", "Entrance", "Draw vector or split-text content into view.", TIMELINE, false, &[TARGET, REVEAL, TIMING, TARGETS, ORDER]),
    callable!("reveal_in", "Entrance", "Reveal vector or split-text content.", TIMELINE, false, &[TARGET, REVEAL, TIMING, TARGETS, ORDER]),
    callable!("draw_out", "Exit", "Erase stroke and fill or hide split text.", TIMELINE, false, &[TARGET, TIMING, TARGETS, REVEAL, ORDER]),
    callable!("fade_out", "Exit", "Fade to transparent.", TIMELINE, false, &[TARGET, TIMING, TARGETS]),
    callable!("persist", "Persistence", "Carry a root or external actor into the next scene.", TIMELINE, false, &[TARGET, TIMING, TARGETS]),
    callable!("remove", "Persistence", "Fade out and stop carrying an actor.", TIMELINE, false, &[TARGET, TIMING, TARGETS]),
    callable!("wipe_out", "Exit", "Wipe vector or text content out.", TIMELINE, false, &[TARGET, TIMING, TARGETS, WIPE]),
    callable!("reveal_out", "Exit", "Reverse a reveal.", TIMELINE, false, &[TARGET, TIMING, TARGETS, REVEAL, ORDER]),
    callable!("shake", "Effects", "Shake with a horizontal oscillation.", TIMELINE, false, &[ TARGET, &[opt("intensity", NUM), opt("frequency", NUM)], TIMING, TARGETS, ]),
    callable!("pulse", "Effects", "Pulse the actor's authored scale.", TIMELINE, false, &[TARGET, &[opt("intensity", NUM)], TIMING, TARGETS]),
    callable!("bounce", "Effects", "Bounce with a decaying offset.", TIMELINE, false, &[ TARGET, &[opt("intensity", NUM), opt("restitution", NUM)], TIMING, TARGETS, ]),
    callable!("settle_in", "Entrance", "Fade and scale into place.", TIMELINE, false, &[TARGET, TIMING, TARGETS]),
    callable!("pop_in", "Entrance", "Fade and scale into place with overshoot.", TIMELINE, false, &[TARGET, TIMING, TARGETS]),
    callable!("grow_in", "Entrance", "Grow from zero scale around an origin.", TIMELINE, false, &[TARGET, &[opt("from", ORIGIN)], TIMING, TARGETS]),
    callable!("shrink_out", "Exit", "Shrink toward an origin without fading.", TIMELINE, false, &[TARGET, &[opt("to", ORIGIN)], TIMING, TARGETS]),
    callable!("exit", "Exit", "Animate an actor out using its inherited or default exit transition.", TIMELINE, false, &[TARGET, TIMING, TARGETS]),
    callable!("clear", "Exit", "Animate direct children of a container out using their inherited exit transitions.", TIMELINE, false, &[TARGET, &[opt("stagger", DURATION)], TIMING, TARGETS]),
    callable!("highlight", "Effects", "Add a highlight behind content.", TIMELINE, false, &[ TARGET, &[ opt("color", COLOR), opt("blend", ConstType::Enum(crate::property::BLEND_MODES)), opt("padding", NUM), opt("radius", NUM), opt("outline", NUM), opt("opacity", NUM), opt("term", STR), opt("sub", STR), opt("nth", NUM), ], TIMING, TARGETS, ]),
    callable!("unhighlight", "Effects", "Remove a highlight.", TIMELINE, false, &[TARGET, &[opt("term", STR), opt("sub", STR), opt("nth", NUM)], TIMING, TARGETS]),
    callable!("swap", "Reorder", "Exchange two actors' layout positions.", TIMELINE, false, &[&[req("a", ACTOR), req("b", ACTOR)], TIMING]),
    callable!("reorder", "Reorder", "Set a container's child order.", TIMELINE, false, &[TARGET, &[req("order", LIST_ACTOR)], TIMING, TARGETS]),
    callable!("handoff", "Motion", "Move an authored root proxy between two ordinary Groups in the current scene.", TIMELINE, false, &[&[req("target", ACTOR), req("from", ACTOR), req("to", ACTOR)], TIMING]),
    callable!("burst", "Calculation", "", TIMELINE, false, &[&[req("target", ACTOR), req("count", NUM), opt("track", STR)]]),
    callable!("emit_pulse", "Calculation", "", TIMELINE, false, &[&[ req("target", ACTOR), req("count", NUM), req("period", DURATION_OR_NUM), req("groups", NUM), opt("jitter", DURATION_OR_NUM), opt("track", STR), ]]),
    callable!("capture", "Calculation", "", TIMELINE, false, &[&[req("target", ACTOR)]]),
    callable!("abs", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("acos", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("asin", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("atan", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("sinh", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("cosh", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("tanh", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("asinh", "Calculation", "Inverse hyperbolic sine.", NUM, false, &[VALUE_NUM]),
    callable!("acosh", "Calculation", "Inverse hyperbolic cosine.", NUM, false, &[VALUE_NUM]),
    callable!("atanh", "Calculation", "Inverse hyperbolic tangent.", NUM, false, &[VALUE_NUM]),
    callable!("exp2", "Calculation", "Base-2 exponential (2^x).", NUM, false, &[VALUE_NUM]),
    callable!("expm1", "Calculation", "Compute exp(x) - 1 accurately near zero.", NUM, false, &[VALUE_NUM]),
    callable!("log1p", "Calculation", "Compute ln(1 + x) accurately near zero.", NUM, false, &[VALUE_NUM]),
    callable!("ln_1p", "Calculation", "Alias for log1p(x).", NUM, false, &[VALUE_NUM]),
    callable!("trunc", "Calculation", "Truncate the fractional part toward zero.", NUM, false, &[VALUE_NUM]),
    callable!("sinc", "Calculation", "Normalized sinc function sin(pi*x) / (pi*x), with sinc(0) = 1.", NUM, false, &[VALUE_NUM]),
    callable!("sigmoid", "Calculation", "Logistic sigmoid 1 / (1 + exp(-x)).", NUM, false, &[VALUE_NUM]),
    callable!("erf", "Calculation", "Gauss error function erf(x).", NUM, false, &[VALUE_NUM]),
    callable!("erfc", "Calculation", "Complementary error function 1 - erf(x).", NUM, false, &[VALUE_NUM]),
    callable!("gamma", "Calculation", "Euler gamma function Gamma(x).", NUM, false, &[VALUE_NUM]),
    callable!("lgamma", "Calculation", "Natural logarithm of |Gamma(x)|.", NUM, false, &[VALUE_NUM]),
    callable!("ceil", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("cos", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("deg", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("deg_to_rad", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("exp", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("factorial", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("floor", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("fract", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("ln", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("log", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("log2", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("log10", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("noise", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("rad", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("rad_to_deg", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("round", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("signum", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("sign", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("sin", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("sqrt", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("cbrt", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("tan", "Calculation", "", NUM, false, &[VALUE_NUM]),
    callable!("atan2", "Calculation", "", NUM, false, &[AB_NUM]),
    callable!("hypot", "Calculation", "", NUM, false, &[AB_NUM]),
    callable!("max", "Calculation", "", NUM, false, &[AB_NUM]),
    callable!("min", "Calculation", "", NUM, false, &[AB_NUM]),
    callable!("pow", "Calculation", "", NUM, false, &[AB_NUM]),
    callable!("rem", "Calculation", "", NUM, false, &[AB_NUM]),
    callable!("step", "Calculation", "", NUM, false, &[AB_NUM]),
    callable!("noise2", "Calculation", "", NUM, false, &[AB_NUM]),
    callable!("rem_euclid", "Calculation", "Non-negative Euclidean remainder a mod b.", NUM, false, &[AB_NUM]),
    callable!("mod_euclid", "Calculation", "Alias for rem_euclid(a, b).", NUM, false, &[AB_NUM]),
    callable!("pingpong", "Calculation", "Triangle-wave ping-pong mapping t within [0, len].", NUM, false, &[&[req("t", NUM), req("len", NUM)]]),
    callable!("comb", "Calculation", "Binomial coefficient C(n, k).", NUM, false, &[&[req("n", NUM), req("k", NUM)]]),
    callable!("binomial", "Calculation", "Alias for comb(n, k).", NUM, false, &[&[req("n", NUM), req("k", NUM)]]),
    callable!("smoothstep", "Calculation", "", NUM, false, &[&[req("edge0", NUM), req("edge1", NUM), req("x", NUM)]]),
    callable!("smootherstep", "Calculation", "Ken Perlin 5th-order smooth interpolation between edge0 and edge1.", NUM, false, &[&[req("edge0", NUM), req("edge1", NUM), req("x", NUM)]]),
    callable!("inv_lerp", "Calculation", "Unclamped inverse linear interpolation (v - a) / (b - a).", NUM, false, &[&[req("a", NUM), req("b", NUM), req("v", NUM)]]),
    callable!("wrap", "Calculation", "Wrap x periodically into [lo, hi).", NUM, false, &[&[req("x", NUM), req("lo", NUM), req("hi", NUM)]]),
    callable!("normal_pdf", "Calculation", "Normal distribution density N(mu, sigma^2) at x.", NUM, false, &[&[req("x", NUM), req("mu", NUM), req("sigma", NUM)]]),
    callable!("normal_cdf", "Calculation", "Normal distribution cumulative probability N(mu, sigma^2) at x.", NUM, false, &[&[req("x", NUM), req("mu", NUM), req("sigma", NUM)]]),
    callable!("clamp", "Calculation", "", NUM, false, &[&[req("value", NUM), req("min", NUM), req("max", NUM)]]),
    callable!("lerp", "Calculation", "", ANY, false, &[&[req("from", ANY), req("to", ANY), req("t", NUM)]]),
    callable!("mix", "Calculation", "Alias for lerp(from, to, t).", ANY, false, &[&[req("from", ANY), req("to", ANY), req("t", NUM)]]),
    callable!("dot", "Calculation", "", NUM, false, &[&[req("a", ANY), req("b", ANY)]]),
    callable!("cross", "Calculation", "", VEC3, false, &[&[req("a", VEC3), req("b", VEC3)]]),
    callable!("length", "Calculation", "", NUM, false, &[&[req("v", ANY)]]),
    callable!("normalize", "Calculation", "", ANY, false, &[&[req("v", ANY)]]),
    callable!("distance", "Calculation", "", NUM, false, &[&[req("a", ANY), req("b", ANY)]]),
    callable!("rotate_vec2", "Calculation", "Rotate a Vec2 counterclockwise by angle radians.", VEC2, false, &[&[req("v", VEC2), req("angle", NUM)]]),
    callable!("reflect", "Calculation", "Reflect a Vec2 or Vec3 across a surface normal.", ANY, false, &[&[req("v", ANY), req("normal", ANY)]]),
    callable!("project", "Calculation", "Project a Vec2 or Vec3 onto another vector.", ANY, false, &[&[req("a", ANY), req("b", ANY)]]),
    callable!("angle_between", "Calculation", "Angle in radians [0, pi] between two Vec2 or Vec3 vectors.", NUM, false, &[&[req("a", ANY), req("b", ANY)]]),
    callable!("linear_progress", "Calculation", "Return the fraction from one bound to the other, clamped to [0, 1].", NUM, false, &[&[req("value", NUM), req("from", NUM), req("to", NUM)]]),
    callable!("fbm", "Calculation", "", NUM, false, &[&[req("value", NUM), req("octaves", NUM)]]),
    callable!("seeded_rand", "Calculation", "", NUM, false, &[&[req("seed", NUM)]]),
    callable!("seeded_noise", "Calculation", "", NUM, false, &[&[req("seed", NUM), req("value", NUM)]]),
    callable!("seeded_noise2", "Calculation", "", NUM, false, &[&[req("seed", NUM), req("x", NUM), req("y", NUM)]]),
    callable!("seeded_fbm", "Calculation", "", NUM, false, &[&[req("seed", NUM), req("value", NUM), req("octaves", NUM)]]),
    callable!("rand", "Calculation", "", NUM, true, &[]),
    callable!("sum", "Calculation", "", NUM, false, &[&[req("values", LIST_NUM)]]),
    callable!("mean", "Calculation", "Arithmetic mean of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    callable!("variance", "Calculation", "Population variance of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    callable!("std_dev", "Calculation", "Population standard deviation of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    callable!("prod", "Calculation", "Product of a numeric list (1 for an empty list).", NUM, false, &[&[req("values", LIST_NUM)]]),
    callable!("list_min", "Calculation", "Minimum value of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    callable!("list_max", "Calculation", "Maximum value of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    callable!("cumsum", "Calculation", "Cumulative prefix sums of a numeric list.", LIST_NUM, false, &[&[req("values", LIST_NUM)]]),
    callable!("audio_band", "Media", "Sample 60 Hz 3-band audio energy (bass/mid/high or 0/1/2) in [0, 1].", NUM, false, &[&[req("audio_target", ANY), req("band", ANY)]]),
    callable!("interp", "Calculation", "Piecewise interpolation of x against sorted (xs, ys) samples, with optional per-segment easing.", NUM, false, &[&[req("x", NUM), req("xs", LIST_NUM), req("ys", LIST_NUM), opt("easing", EASING)]]),
    callable!("seconds", "Calculation", "", DURATION, false, &[VALUE_NUM]),
    callable!("milliseconds", "Calculation", "", DURATION, false, &[VALUE_NUM]),
    callable!("as_seconds", "Calculation", "", NUM, false, &[&[req("value", DURATION)]]),
    callable!("ease_linear", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("ease_in", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("ease_out", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("ease_in_out", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("bounce_in", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("spring_curve", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("elastic", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("elastic_in", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("elastic_out", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("elastic_in_out", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("back", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("expo", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("expo_out", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("expo_in_out", "Calculation", "", NUM, false, &[T_NUM]),
    callable!("vec2", "Calculation", "", VEC2, false, &[&[req("x", NUM), req("y", NUM)]]),
    callable!("vec3", "Calculation", "", VEC3, false, &[&[req("x", NUM), req("y", NUM), req("z", NUM)]]),
    callable!("vec4", "Calculation", "", VEC4, false, &[&[req("x", NUM), req("y", NUM), req("z", NUM), req("w", NUM)]]),
    callable!("rgb", "Calculation", "", COLOR, false, &[&[req("r", NUM), req("g", NUM), req("b", NUM)]]),
    callable!("rgba", "Calculation", "", COLOR, false, &[&[req("r", NUM), req("g", NUM), req("b", NUM), req("a", NUM)]]),
    callable!("with_alpha", "Calculation", "", COLOR, false, &[&[req("color", COLOR), req("alpha", NUM)]]),
    callable!("hsv", "Calculation", "", COLOR, false, &[&[req("h", NUM), req("s", NUM), req("v", NUM)]]),
    callable!("hsla", "Calculation", "", COLOR, false, &[&[req("h", NUM), req("s", NUM), req("l", NUM), req("a", NUM)]]),
    callable!("is_animating", "Calculation", "", BOOL, false, &[&[req("property", ANY)]]),
    callable!("range", "Calculation", "Generate integers from start up to (excluding) end. Use a negative step to descend.", LIST_NUM, false, &[&[ req("start", NUM), req("end", NUM), def("step", NUM, ConstDefault::Num(1.0)), ]]),
    callable!("sum_range", "Calculation", "", NUM, false, &[&[req("function", SUM_RANGE_FN), req("start", NUM), req("end", NUM)]]),
    callable!("list_set", "Calculation", "", LIST_ANY, false, &[&[req("list", LIST_ANY), req("index", NUM), req("value", ANY)]]),
    callable!("list_swap", "Calculation", "", LIST_ANY, false, &[&[req("list", LIST_ANY), req("i", NUM), req("j", NUM)]]),
    callable!("curve_at", "Calculation", "", NUM, false, &[&[req("curve", LIST_NUM), req("t", NUM)]]),
    callable!("curve_smooth", "Calculation", "", NUM, false, &[&[req("curve", LIST_NUM), req("t", NUM), req("tau", NUM)]]),
    callable!("stretch", "Calculation", "", TIMELINE, false, &[&[req("animation", TIMELINE), req("factor", NUM)]]),
    callable!("fit_duration", "Calculation", "", TIMELINE, false, &[&[req("animation", TIMELINE), req("duration", DURATION)]]),
    callable!("linspace", "Calculation", "Generate a fixed number of evenly spaced samples, including the end by default.", LIST_NUM, false, &[&[ req("start", NUM), req("end", NUM), req("count", NUM), def("endpoint", BOOL, ConstDefault::Bool(true)), ]]),
    callable!("logspace", "Calculation", "Generate count samples spaced evenly on a log scale (base^start to base^end).", LIST_NUM, false, &[&[ req("start", NUM), req("end", NUM), req("count", NUM), def("base", NUM, ConstDefault::Num(10.0)), def("endpoint", BOOL, ConstDefault::Bool(true)), ]]),
    callable!("repeat", "Calculation", "Create a list with the given value at every position.", LIST_ANY, false, &[&[req("value", ANY), req("count", NUM)]]),
    callable!("list_slice", "Calculation", "Copy a half-open index interval. Omitted bounds select the full list.", LIST_ANY, false, &[&[ req("list", LIST_ANY), def("start", NUM, ConstDefault::Num(0.0)), opt("end", NUM), ]]),
    callable!("list_concat", "Calculation", "Join two lists in order.", LIST_ANY, false, &[&[req("left", LIST_ANY), req("right", LIST_ANY)]]),
    callable!("list_push", "Calculation", "Append a single item to a list.", LIST_ANY, false, &[&[req("list", LIST_ANY), req("item", ANY)]]),
    callable!("arc_lengths", "Calculation", "Compute normalized cumulative arc-length fractions [0, 1] for a list of Vec2 or Vec3 points.", LIST_NUM, false, &[&[req("points", LIST_ANY)]]),
    callable!("list_reverse", "Calculation", "Return the elements of a list in reverse order.", LIST_ANY, false, &[&[req("list", LIST_ANY)]]),
    callable!("tabulate", "Calculation", "Call a function with each zero-based index to generate a list.", LIST_ANY, false, &[&[req("count", NUM), req("function", ANY)]]),
    callable!("list_map", "Calculation", "Call a function with each element and collect its results.", LIST_ANY, false, &[&[req("list", LIST_ANY), req("function", ANY)]]),
    callable!("zip", "Calculation", "Pair corresponding elements of two lists of equal length.", LIST_ANY, false, &[&[req("left", LIST_ANY), req("right", LIST_ANY)]]),
    callable!("scan", "Calculation", "Collect the state after each item, starting with an initial value.", LIST_ANY, false, &[&[req("initial", ANY), req("list", LIST_ANY), req("function", ANY)]]),
    callable!("list_filter", "Calculation", "Keep only elements for which predicate returns true.", LIST_ANY, false, &[&[req("list", LIST_ANY), req("predicate", ANY)]]),
    callable!("list_reduce", "Calculation", "Fold a list into a single value starting from initial.", ANY, false, &[&[req("initial", ANY), req("list", LIST_ANY), req("function", ANY)]]),
    callable!("stagger_each", "Calculation", "Build one timeline per item and offset their starts by a fixed interval.", TIMELINE, false, &[&[req("list", LIST_ANY), req("interval", DURATION), req("function", ANY)]]),
    callable!("face", "Calculation", "Select a Box3D face or Cylinder cap by name.", ACTOR, false, &[&[req("box", ACTOR), req("name", ConstType::Union(&[ConstType::Enum(&crate::spatial::FACES), STR]))]]),
    callable!("ortho", "Calculation", "Orthographic view angles in radians (use `deg` literals, e.g. `ortho(-32deg, 20deg)`).", VEC2, false, &[&[opt("azimuth", NUM), opt("pitch", NUM)]]),
    callable!("perspective", "Calculation", "Project a Space3D from a positive distance in model units (angles in radians).", VEC3, false, &[&[opt("azimuth", NUM), opt("pitch", NUM), req("distance", NUM)]]),
    callable!("axis", "Calculation", "Construct a 3D rotation around an arbitrary axis vector by an angle in radians.", VEC3, false, &[&[req("axis", VEC3), req("angle", NUM)]]),
    callable!("contact", "Calculation", "", ANY, false, &[&[ req("receiver", ACTOR), req("footprint", VEC2), opt("point", VEC2_OR_VEC3), opt("fade_height", NUM), ]]),
    callable!("lerp_vec2", "Calculation", "", VEC2, false, &[&[req("from", VEC2), req("to", VEC2), req("t", NUM)]]),
    callable!("lerp_color_oklab", "Calculation", "", COLOR, false, &[&[req("from", COLOR_OR_VEC3), req("to", COLOR_OR_VEC3), req("t", NUM)]]),
    callable!("format", "Calculation", "", STR, false, &[&[ req("template", STR), ConstParam { variadic: true, ..opt("args", ANY) }, ]]),
    callable!("linear", "Calculation", "", ANY, false, &[&[req("angle", NUM), req("stops", LIST_ANY)]]),
    callable!("radial", "Calculation", "", ANY, false, &[&[req("center", VEC2), req("radius", NUM), req("stops", LIST_ANY)]]),
    callable!("sweep", "Calculation", "", ANY, false, &[&[req("angle", NUM), req("stops", LIST_ANY), opt("center", VEC2)]]),
    callable!("move_to", "Calculation", "", ANY, false, &[&[req("x", NUM), req("y", NUM)]]),
    callable!("line_to", "Calculation", "", ANY, false, &[&[req("x", NUM), req("y", NUM)]]),
    callable!("curve_to", "Calculation", "", ANY, false, &[&[ req("x1", NUM), req("y1", NUM), req("x2", NUM), req("y2", NUM), req("x", NUM), req("y", NUM), ]]),
    callable!("quad_to", "Calculation", "", ANY, false, &[&[req("x1", NUM), req("y1", NUM), req("x", NUM), req("y", NUM)]]),
    callable!("close", "Calculation", "", ANY, false, &[]),
    callable!("polyline", "Calculation", "Convert a list of 2D points into a path command list (move_to followed by line_to).", LIST_ANY, false, &[&[req("points", LIST_ANY)]]),
    callable!("path_map", "Calculation", "Map a 2D path's anchors and transport its Bézier handles through a point function.", LIST_ANY, false, &[&[ req("commands", LIST_ANY), req("function", PATH_MAP_FN), def("handle_scale", NUM, ConstDefault::Num(0.01)), ]]),
    callable!("path_subdivide", "Calculation", "Subdivide each path segment into equal-parameter sub-segments.", LIST_ANY, false, &[&[ req("commands", LIST_ANY), req("segments", NUM), ]]),
    callable!("path_point", "Calculation", "Sample a 2D point on a path command list or Path actor at normalized arc-length progress u.", VEC2, false, &[&[ req("path", ANY), req("u", NUM), ]]),
    callable!("path_angle", "Calculation", "Sample the tangent angle in degrees on a path command list or Path actor at normalized arc-length progress u.", NUM, false, &[&[ req("path", ANY), req("u", NUM), ]]),
    callable!("damped_spring", "Calculation", "Closed-form unit step response of a damped harmonic oscillator (t, damping, frequency).", NUM, false, &[&[ req("t", NUM), req("damping", NUM), req("frequency", NUM), ]]),
    callable!("damped_osc", "Calculation", "Closed-form exponentially damped cosine oscillation (t, damping, frequency).", NUM, false, &[&[ req("t", NUM), req("damping", NUM), req("frequency", NUM), ]]),
    callable!("spring", "Calculation", "", EASING, false, &[&[ def("damping", NUM, ConstDefault::Num(6.0)), def("frequency", NUM, ConstDefault::Num(9.0)), ]]),
    callable!("spring_v0", "Calculation", "", EASING, false, &[&[ def("damping", NUM, ConstDefault::Num(6.0)), def("frequency", NUM, ConstDefault::Num(9.0)), def("v0", NUM, ConstDefault::Num(0.0)), ]]),
    callable!("cubic_bezier", "Calculation", "", EASING, false, &[&[req("x1", NUM), req("y1", NUM), req("x2", NUM), req("y2", NUM)]]),
    callable!("prev", "Calculation", "Read the previous step's value of a state variable inside an `evolve` block.", ANY, false, &[&[req("state", ANY)]]),
    callable!("remap", "Calculation", "Linearly map x from [in_lo, in_hi] into [out_lo, out_hi].", NUM, false, &[&[req("x", NUM), req("in_lo", NUM), req("in_hi", NUM), req("out_lo", NUM), req("out_hi", NUM)]]),
    callable!("remap_clamped", "Calculation", "Map x from [in_lo, in_hi] into [out_lo, out_hi], clamped to the output range.", NUM, false, &[&[req("x", NUM), req("in_lo", NUM), req("in_hi", NUM), req("out_lo", NUM), req("out_hi", NUM)]]),
    // ---- phys:: domain namespace ----
    ns_callable!("phys", "damp", "Physics", "Framerate-independent exponential damping toward target: lerp(current, target, 1 - exp(-lambda * dt)).", ANY, false, &[&[req("current", ANY), req("target", ANY), req("lambda", NUM), req("dt", NUM)]]),
    ns_callable!("phys", "refract", "Physics", "Snell's law refraction of Vec2 or Vec3 across normal with refractive ratio eta (returns zero vector on total internal reflection).", ANY, false, &[&[req("v", ANY), req("normal", ANY), req("eta", NUM)]]),
    ns_callable!("phys", "angle_diff", "Physics", "Shortest signed angular difference from -> to in [-pi, pi].", NUM, false, &[&[req("from", NUM), req("to", NUM)]]),
    ns_callable!("phys", "lerp_angle", "Physics", "Shortest-arc angular linear interpolation from a to b by t.", NUM, false, &[&[req("a", NUM), req("b", NUM), req("t", NUM)]]),
    ns_callable!("phys", "clamp_length", "Physics", "Clamp the magnitude of a Vec2 or Vec3 to at most max_len.", ANY, false, &[&[req("v", ANY), req("max_len", NUM)]]),
    ns_callable!("phys", "rotate_vec3", "Physics", "Rotate a Vec3 around an arbitrary 3D axis by angle radians (Rodrigues' formula).", VEC3, false, &[&[req("v", VEC3), req("axis", VEC3), req("angle", NUM)]]),
    ns_callable!("phys", "from_polar", "Physics", "Convert polar coordinates (r, angle) into a Vec2.", VEC2, false, &[&[req("r", NUM), req("angle", NUM)]]),
    ns_callable!("phys", "from_spherical", "Physics", "Convert spherical coordinates (r, theta, phi) into a Y-up Vec3.", VEC3, false, &[&[req("r", NUM), req("theta", NUM), req("phi", NUM)]]),
    ns_callable!("phys", "damped_spring", "Physics", "Closed-form unit step response of a damped harmonic oscillator (t, damping, frequency).", NUM, false, &[&[req("t", NUM), req("damping", NUM), req("frequency", NUM)]]),
    ns_callable!("phys", "damped_osc", "Physics", "Closed-form exponentially damped cosine oscillation (t, damping, frequency).", NUM, false, &[&[req("t", NUM), req("damping", NUM), req("frequency", NUM)]]),
    // ---- stats:: domain namespace ----
    ns_callable!("stats", "diff", "Statistics", "First-order finite differences [v[i+1] - v[i]] of a numeric list.", LIST_NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "trapz", "Statistics", "Trapezoidal numerical integration of ys with respect to xs.", NUM, false, &[&[req("xs", LIST_NUM), req("ys", LIST_NUM)]]),
    ns_callable!("stats", "arg_min", "Statistics", "Zero-based index of the minimum element in a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "arg_max", "Statistics", "Zero-based index of the maximum element in a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "sum", "Statistics", "Sum of a numeric list or vector.", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "mean", "Statistics", "Arithmetic mean of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "variance", "Statistics", "Population variance of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "std_dev", "Statistics", "Population standard deviation of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "prod", "Statistics", "Product of a numeric list (1 for an empty list).", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "min", "Statistics", "Minimum value of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "max", "Statistics", "Maximum value of a non-empty numeric list.", NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "cumsum", "Statistics", "Cumulative prefix sums of a numeric list.", LIST_NUM, false, &[&[req("values", LIST_NUM)]]),
    ns_callable!("stats", "interp", "Statistics", "Piecewise interpolation of x against sorted (xs, ys) samples, with optional per-segment easing.", NUM, false, &[&[req("x", NUM), req("xs", LIST_NUM), req("ys", LIST_NUM), opt("easing", EASING)]]),
    ns_callable!("stats", "normal_pdf", "Statistics", "Normal distribution density N(mu, sigma^2) at x.", NUM, false, &[&[req("x", NUM), req("mu", NUM), req("sigma", NUM)]]),
    ns_callable!("stats", "normal_cdf", "Statistics", "Normal distribution cumulative probability N(mu, sigma^2) at x.", NUM, false, &[&[req("x", NUM), req("mu", NUM), req("sigma", NUM)]]),
    ns_callable!("stats", "erf", "Statistics", "Gauss error function erf(x).", NUM, false, &[VALUE_NUM]),
    ns_callable!("stats", "erfc", "Statistics", "Complementary error function 1 - erf(x).", NUM, false, &[VALUE_NUM]),
    ns_callable!("stats", "gamma", "Statistics", "Euler gamma function Gamma(x).", NUM, false, &[VALUE_NUM]),
    ns_callable!("stats", "lgamma", "Statistics", "Natural logarithm of |Gamma(x)|.", NUM, false, &[VALUE_NUM]),
    ns_callable!("stats", "comb", "Statistics", "Binomial coefficient C(n, k).", NUM, false, &[&[req("n", NUM), req("k", NUM)]]),
    ns_callable!("stats", "binomial", "Statistics", "Alias for stats::comb(n, k).", NUM, false, &[&[req("n", NUM), req("k", NUM)]]),
    // ---- curve:: domain namespace ----
    ns_callable!("curve", "bezier2", "Curves", "Quadratic Bézier evaluation for Num, Vec2, or Vec3 control points.", ANY, false, &[&[req("p0", ANY), req("p1", ANY), req("p2", ANY), req("t", NUM)]]),
    ns_callable!("curve", "bezier3", "Curves", "Cubic Bézier evaluation for Num, Vec2, or Vec3 control points.", ANY, false, &[&[req("p0", ANY), req("p1", ANY), req("p2", ANY), req("p3", ANY), req("t", NUM)]]),
    ns_callable!("curve", "catmull_rom", "Curves", "Catmull-Rom spline segment between p1 and p2 (Num, Vec2, or Vec3) for t in [0, 1].", ANY, false, &[&[req("p0", ANY), req("p1", ANY), req("p2", ANY), req("p3", ANY), req("t", NUM)]]),
    ns_callable!("curve", "gaussian", "Curves", "Unnormalized Gaussian bell exp(-0.5 * ((x - mu) / sigma)^2) with peak 1 at mu.", NUM, false, &[&[req("x", NUM), req("mu", NUM), req("sigma", NUM)]]),
    ns_callable!("curve", "smooth_pulse", "Curves", "Smooth rectangular window rising at t0 and falling at t1 with ramp width ramp.", NUM, false, &[&[req("t0", NUM), req("t1", NUM), req("ramp", NUM), req("x", NUM)]]),
    ns_callable!("curve", "triangle", "Curves", "Unit-period triangle wave in [-1, 1] with period 1.", NUM, false, &[T_NUM]),
    ns_callable!("curve", "sawtooth", "Curves", "Unit-period sawtooth wave in [-1, 1] with period 1.", NUM, false, &[T_NUM]),
    ns_callable!("curve", "square", "Curves", "Unit-period square wave in {-1, 1} with period 1.", NUM, false, &[T_NUM]),
    ns_callable!("curve", "at", "Curves", "Sample a recorded [t0, v0, t1, v1, ...] curve at time t.", NUM, false, &[&[req("curve", LIST_NUM), req("t", NUM)]]),
    ns_callable!("curve", "smooth", "Curves", "Exponentially smoothed sample of a recorded curve at time t with time constant tau.", NUM, false, &[&[req("curve", LIST_NUM), req("t", NUM), req("tau", NUM)]]),
];
fn materialize_type(ty: ConstType) -> T {
    match ty {
        ConstType::Any => T::Any,
        ConstType::Num => T::Num,
        ConstType::Bool => T::Bool,
        ConstType::Str => T::Str,
        ConstType::Vec2 => T::Vec2,
        ConstType::Vec3 => T::Vec3,
        ConstType::Vec4 => T::Vec4,
        ConstType::Color => T::Color,
        ConstType::Duration => T::Duration,
        ConstType::Timeline => T::Timeline,
        ConstType::Actor => T::Actor,
        ConstType::Easing => T::Easing,
        ConstType::List(item) => T::List(Box::new(materialize_type(*item))),
        ConstType::Union(items) => T::Union(items.iter().copied().map(materialize_type).collect()),
        ConstType::Enum(values) => {
            T::Enum(values.iter().map(|value| (*value).to_owned()).collect())
        },
        ConstType::Function(params, result) => T::Function {
            params: params
                .iter()
                .map(|(name, ty)| ((*name).to_owned(), materialize_type(*ty)))
                .collect(),
            ret: Box::new(materialize_type(*result)),
        },
    }
}

fn materialize_param(param: ConstParam) -> CallableParam {
    CallableParam {
        name: param.name.to_owned(),
        ty: materialize_type(param.ty),
        default: param.default.map(|default| match default {
            ConstDefault::Num(value) => D::Num(value),
            ConstDefault::Bool(value) => D::Bool(value),
            ConstDefault::Duration(value) => D::Duration(value),
        }),
        optional: param.optional,
        variadic: param.variadic,
        help: String::new(),
    }
}

fn materialize(entry: &ConstCallable) -> CallableDescriptor {
    CallableDescriptor {
        name: entry.name.to_owned(),
        namespace: entry.namespace.to_owned(),
        params: entry
            .groups
            .iter()
            .flat_map(|group| group.iter().copied())
            .map(materialize_param)
            .collect(),
        return_type: materialize_type(entry.result),
        phase: if entry.build || matches!(entry.result, ConstType::Timeline) {
            CallablePhase::Build
        } else {
            CallablePhase::BuildAndFrame
        },
        help: entry.help.to_owned(),
        category: entry.category.to_owned(),
    }
}

/// Look up a built-in callable's static category name without allocating.
pub fn callable_category(name: &str) -> Option<&'static str> {
    let bare = name.strip_prefix("std::").unwrap_or(name);
    CATALOG.iter().find(|entry| entry.name == bare).map(|entry| entry.category)
}

static CALLABLES: LazyLock<Vec<CallableDescriptor>> =
    LazyLock::new(|| CATALOG.iter().map(materialize).collect());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_names_are_unique_and_canonical() {
        let mut names = std::collections::HashSet::new();
        for entry in callables() {
            entry
                .validate()
                .unwrap_or_else(|error| panic!("{}: {error}", entry.qualified_name()));
            assert!(names.insert(entry.qualified_name()));
            assert!(!entry.name.contains('-'));
            let mut params = std::collections::HashSet::new();
            assert!(entry.params.iter().all(|param| params.insert(&param.name)));
        }
        for kind in TimelineBuiltin::ALL {
            assert_eq!(kind.descriptor().return_type, T::Timeline);
            assert_eq!(TimelineBuiltin::from_name(&kind.descriptor().name), Some(kind));
        }
        assert!(TimelineBuiltin::from_name("fade-in").is_none());
    }

    #[test]
    fn every_scalar_op_is_declared_in_callable_catalog() {
        for &op in super::super::scalar::ScalarOp::ALL {
            assert!(
                callable(op.canonical_name()).is_some(),
                "ScalarOp `{}` missing from callable catalog",
                op.canonical_name()
            );
            for &alias in op.aliases() {
                assert!(
                    callable(alias).is_some(),
                    "ScalarOp alias `{alias}` missing from callable catalog"
                );
            }
        }
    }

    #[test]
    fn domain_namespaces_require_qualification_and_preserve_std_prelude() {
        assert_eq!(callable("sin").map(|d| d.qualified_name()), Some("std::sin".into()));
        assert_eq!(callable("std::sin").map(|d| d.qualified_name()), Some("std::sin".into()));
        assert_eq!(callable("remap").map(|d| d.qualified_name()), Some("std::remap".into()));

        // New domain-namespaced callables resolve via ns::fn and do NOT pollute bare Prelude.
        for qualified in [
            "phys::damp",
            "phys::refract",
            "phys::angle_diff",
            "phys::lerp_angle",
            "phys::clamp_length",
            "phys::rotate_vec3",
            "phys::from_polar",
            "phys::from_spherical",
            "stats::diff",
            "stats::trapz",
            "stats::arg_min",
            "stats::arg_max",
            "curve::bezier2",
            "curve::bezier3",
            "curve::catmull_rom",
            "curve::gaussian",
            "curve::smooth_pulse",
            "curve::triangle",
            "curve::sawtooth",
            "curve::square",
        ] {
            assert_eq!(
                callable(qualified).map(|d| d.qualified_name()),
                Some(qualified.to_string()),
                "expected `{qualified}` in callable catalog"
            );
            let bare = qualified.split_once("::").unwrap().1;
            assert!(
                callable(bare).is_none(),
                "domain callable `{qualified}` must not pollute bare prelude name `{bare}`"
            );
        }

        // Backward-compatible dual-registered callables resolve both bare and qualified.
        for (bare, qualified) in [
            ("damped_spring", "phys::damped_spring"),
            ("mean", "stats::mean"),
            ("erf", "stats::erf"),
            ("curve_at", "curve::at"),
        ] {
            assert!(callable(bare).is_some(), "missing bare `{bare}`");
            assert!(callable(qualified).is_some(), "missing qualified `{qualified}`");
        }
    }
}
