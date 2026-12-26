//! The effect definition surface: identity, parameter schema, and the
//! [`Effect`] trait.
//!
//! Everything here is engine-free — no wgpu, no scene graph. Built-in
//! implementations live in [`crate::builtins`] (next to their WGSL); the engine
//! consumes the trait through its render pipeline, and the parser crate
//! derives the author-visible contract from the same catalog.

use std::borrow::Cow;

// ── Effect identity ─────────────────────────────────────────────────────────

/// Stable identity of an effect: its **canonical type name**. Used as the
/// pipeline-cache key and persisted as the `kind` of an effect stage, so a
/// saved project keeps pointing at the same effect across runs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(transparent)
)]
pub struct EffectId(
    /// The canonical type name (`Blur`, `ColorGrade`, etc.).
    pub Box<str>,
);

impl EffectId {
    /// Identity for a canonical type name.
    pub fn new(name: impl Into<Box<str>>) -> Self {
        Self(name.into())
    }

    /// The canonical type name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// ── Parameter schema ────────────────────────────────────────────────────────

/// Value type of an effect parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectParamKind {
    /// 32-bit float.
    F32,
    /// 32-bit unsigned integer.
    U32,
    /// Two 32-bit floats.
    Vec2,
    /// Four 32-bit floats.
    Vec4,
    /// Boolean, marshalled as `u32`.
    Bool,
}

/// One resolved parameter value for a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EffectParamValue {
    F32(f32),
    U32(u32),
    Vec2([f32; 2]),
    Vec4([f32; 4]),
    Bool(bool),
}

/// What a parameter's number is *measured in*, which decides whether a runtime
/// may shrink it along with the raster.
///
/// A `Pixel` parameter is a distance in scene pixels — a blur radius, a shadow
/// offset — so rendering the chain at half resolution has to halve it too, or
/// the effect visually doubles. `Normalized` parameters (an amount, a gamma, a
/// radius expressed as a fraction of the frame) are resolution-independent and
/// must be left alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffectParamUnit {
    /// A dimensionless amount, or a distance already expressed as a fraction.
    #[default]
    Normalized,
    /// A distance in scene pixels.
    Pixel,
}

/// Declares one author parameter: its type, the identity value that means "no
/// contribution", and where it lands in the author uniform buffer.
#[derive(Clone, Debug)]
pub struct EffectParamSpec {
    /// Parameter name as authored in `.amx`.
    pub name: Cow<'static, str>,
    pub kind: EffectParamKind,
    /// Value at which this parameter contributes nothing.
    pub identity: EffectParamValue,
    /// Byte offset in the author uniform buffer.
    pub offset: u32,
    pub size: u32,
    /// Whether the number is a scene-pixel distance. See [`EffectParamUnit`].
    pub unit: EffectParamUnit,
    /// Optional ordered bare-enum variants mapping `0..variants.len()` onto [`EffectParamKind::U32`].
    pub enum_variants: Option<&'static [&'static str]>,
}

impl EffectParamSpec {
    /// Built-in declaration: the name is a string literal borrowed for
    /// `'static`, so this is usable in a `static` parameter table.
    pub const fn new(
        name: &'static str,
        kind: EffectParamKind,
        identity: EffectParamValue,
        offset: u32,
        size: u32,
    ) -> Self {
        Self {
            name: Cow::Borrowed(name),
            kind,
            identity,
            offset,
            size,
            unit: EffectParamUnit::Normalized,
            enum_variants: None,
        }
    }

    /// Declare that this parameter is a distance in scene pixels.
    pub const fn pixel(mut self) -> Self {
        self.unit = EffectParamUnit::Pixel;
        self
    }

    /// Attach bare-enum variants whose indices map `0..variants.len()` onto `u32`.
    pub const fn with_enum(mut self, variants: &'static [&'static str]) -> Self {
        self.enum_variants = Some(variants);
        self
    }

    /// `true` when the number is a scene-pixel distance.
    pub fn is_pixel(&self) -> bool {
        matches!(self.unit, EffectParamUnit::Pixel)
    }
}

/// Resolved parameters for one effect instance in a frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectParams {
    /// Values index-aligned with [`Effect::params`].
    pub values: Vec<EffectParamValue>,
}

impl EffectParams {
    /// Read parameter `index` as `f32` (0.0 for non-numeric or out of range).
    pub fn f32_at(&self, index: usize) -> f32 {
        match self.values.get(index) {
            Some(EffectParamValue::F32(v)) => *v,
            Some(EffectParamValue::U32(v)) => *v as f32,
            _ => 0.0,
        }
    }
}

/// One pass of an effect.
#[derive(Clone, Debug)]
pub struct EffectPassSpec {
    /// Human-readable label for the pipeline/pass.
    pub label: Cow<'static, str>,
}

impl EffectPassSpec {
    /// Built-in declaration: label borrows a string literal for `'static`, so
    /// this is usable in a `static` pass table.
    pub const fn new(label: &'static str) -> Self {
        Self {
            label: Cow::Borrowed(label),
        }
    }
}

// ── Layout helpers ──────────────────────────────────────────────────────────

/// Identity value for a declared kind from its raw `[x, y, z, w]` form.
pub fn identity_for(kind: EffectParamKind, raw: [f32; 4]) -> EffectParamValue {
    match kind {
        EffectParamKind::F32 => EffectParamValue::F32(raw[0]),
        EffectParamKind::U32 => EffectParamValue::U32(raw[0].max(0.0) as u32),
        EffectParamKind::Bool => EffectParamValue::Bool(raw[0] != 0.0),
        EffectParamKind::Vec2 => EffectParamValue::Vec2([raw[0], raw[1]]),
        EffectParamKind::Vec4 => EffectParamValue::Vec4(raw),
    }
}

/// Byte size and natural alignment of one marshalled parameter kind.
pub fn kind_layout(kind: EffectParamKind) -> (u32, u32) {
    match kind {
        EffectParamKind::F32 | EffectParamKind::U32 | EffectParamKind::Bool => (4, 4),
        EffectParamKind::Vec2 => (8, 8),
        EffectParamKind::Vec4 => (16, 16),
    }
}

/// Uniform buffer size covering every parameter, rounded up to 16 bytes.
pub fn uniform_size_for(params: &[EffectParamSpec]) -> u32 {
    params
        .iter()
        .map(|spec| spec.offset + spec.size)
        .max()
        .unwrap_or(0)
        .next_multiple_of(16)
        .max(16)
}

// ── The effect trait ────────────────────────────────────────────────────────

/// The single declaration surface for a post-processing effect.
///
/// Built-ins implement this on a unit struct and register the singleton in
/// the `animatix-core::builtins` catalog. The renderer only ever sees
/// `&dyn Effect`, so there is no per-effect dispatch table to keep in sync.
pub trait Effect: Send + Sync {
    /// Authored type name (`.amx`) — the effect's identity.
    fn type_name(&self) -> &str;

    /// Human-readable label for palettes and tooltips.
    fn display_name(&self) -> &str {
        self.type_name()
    }

    /// Parameter schema, index-aligned with [`EffectParams::values`].
    fn params(&self) -> &[EffectParamSpec];

    /// Ordered passes for this effect.
    fn passes(&self) -> &[EffectPassSpec];

    /// Full-screen fragment shader implementing this effect. The returned
    /// module uses the same author uniform layout and host `EffectContext`,
    /// with `fullscreen_vs` and `fragment_main` entry points. Each invocation
    /// of `fragment_main` corresponds to one pass in [`Self::passes`]; the
    /// host supplies `pass_index` so multi-pass effects can select their axis
    /// or operation.
    fn fragment_shader(&self) -> Option<&'static str> {
        None
    }

    /// Optional premultiplied-alpha fragment shader using the same uniform and
    /// `EffectContext` layout. When every stage in a chain supplies one, the
    /// renderer executes the chain directly in premultiplied RGBA8 and skips
    /// the entry/exit alpha conversion passes.
    fn premultiplied_fragment_shader(&self) -> Option<&'static str> {
        None
    }

    /// `true` when this effect reads the pre-chain `original` texture (binding 5).
    fn needs_original(&self) -> bool {
        false
    }

    /// Whether this effect depends only on local/pointwise texels relative to
    /// each pixel (translation-invariant) and is therefore safe to batch inside
    /// a multi-tile scratch atlas without screen-space distortion.
    fn is_translation_invariant(&self) -> bool {
        false
    }

    /// `true` when this effect reads `ctx.time_ms` for the given parameters.
    /// Time-independent effects ignore `EffectChain::time_ms` during frame
    /// deduplication and semantic scene comparison.
    fn uses_time_ms(&self, _params: &EffectParams) -> bool {
        false
    }

    /// Parameter name authored as a scene-space point (resolved to UV coordinates
    /// against the effect's target bounds, e.g. `Vignette.center`).
    fn scene_point_param(&self) -> Option<&'static str> {
        None
    }

    /// Size in bytes of the author uniform buffer, derived from the parameter
    /// layout. An effect whose WGSL uniform struct is hand-padded beyond its
    /// parameters (e.g. a colour matrix) overrides this with the struct's real
    /// size.
    fn author_uniform_size(&self) -> u32 {
        uniform_size_for(self.params())
    }

    /// Marshal parameters into `author_uniform_size` bytes.
    fn pack(&self, params: &EffectParams, out: &mut [u8]);

    /// How far outside a source pixel this effect reads, in scene pixels, for
    /// the given parameters. Used to pad a region of interest.
    fn support(&self, params: &EffectParams) -> f32;

    /// `true` when every parameter equals its identity value — the effect
    /// contributes nothing and its passes can be skipped.
    fn is_identity(&self, params: &EffectParams) -> bool {
        self.params()
            .iter()
            .enumerate()
            .all(|(i, spec)| params.values.get(i).is_none_or(|value| *value == spec.identity))
    }
}
