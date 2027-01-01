use super::*;

#[derive(Clone, Copy)]
pub(super) enum ProjectionProp<'a> {
    Xyz([f64; 3]),
    Offset([f64; 3]),
    Rotate([f64; 3]),
    BoxSize([f32; 3]),
    ViewportSize([f64; 2]),
    Radius(f32),
    Height(f32),
    TopRadius(f32),
    TubeRadius(f32),
    Segments(f32),
    Depth(f32),
    Bevel(f32),
    Sweep(f32),
    Scale(f32),
    AnchorZ(AnchorZ),
    AnchorPort(&'a str),
    Orient(bool),
    View {
        view: [f32; 2],
        inverse: f32,
        preset: bool,
    },
    ViewAzimuth(f32),
    ViewPitch(f32),
    ViewDistance(f32),
    LookAt([f64; 3]),
    LightDir(V3),
    Lighting(crate::scene::SpatialLightingPreset),
    SectionNormal(V3),
    SectionOffset(f32),
    SectionCapColor([f32; 4]),
    SectionHatch(bool),
    Metallic(f32),
    Roughness(f32),
    Rim(f32),
    Emissive(f32),
    PatternPhase(f32),
    PatternSpeed(f32),
    Taper(f32),
    Twist(f32),
    SurfacePattern(crate::scene::SpatialPattern),
    Mount(&'a str),
    DoubleSided(bool),
    ClipViewport(bool),
    Shadows(bool),
    Visible(bool),
    ShadowBias(f32),
    FogColor([f32; 4]),
    FogDensity(f32),
    FogNear(f32),
    FogFar(f32),
    DofBlur(f32),
    DofFocus(f32),
    DofRange(f32),
    SilhouetteStroke([f32; 4]),
    SilhouetteWidth(f32),
    Crease(f32),
    SpotDir([f32; 3]),
    Cone(f32),
    Penumbra(f32),
    Intensity(f32),
    FlatShade(bool),
}

#[derive(Clone, Copy)]
pub(super) enum PropError {
    Both(&'static str),
    Apply(&'static str),
    Split {
        set: &'static str,
        apply: &'static str,
    },
    SetOnly(&'static str),
    IgnoreApply,
}

impl PropError {
    pub(super) fn into_set_error(self, key: &str, kind: Kind) -> String {
        match self {
            Self::Both(msg) | Self::Split { set: msg, .. } | Self::SetOnly(msg) => msg.into(),
            Self::Apply(_) | Self::IgnoreApply => {
                format!("invalid {key} for {kind:?} in this coordinate space")
            },
        }
    }

    pub(super) fn into_apply_result(self) -> Result<(), &'static str> {
        match self {
            Self::Both(msg) | Self::Apply(msg) | Self::Split { apply: msg, .. } => Err(msg),
            Self::SetOnly(_) | Self::IgnoreApply => Ok(()),
        }
    }
}

mod prop_ids {
    use animatix_core::property::{PropertyId, const_descriptor_id};

    pub const AT: PropertyId = const_descriptor_id("at");
    pub const OFFSET: PropertyId = const_descriptor_id("offset");
    pub const ORIENT: PropertyId = const_descriptor_id("orient");
    pub const ROTATE: PropertyId = const_descriptor_id("rotate");
    pub const SIZE: PropertyId = const_descriptor_id("size");
    pub const RADIUS: PropertyId = const_descriptor_id("radius");
    pub const HEIGHT: PropertyId = const_descriptor_id("height");
    pub const TOP_RADIUS: PropertyId = const_descriptor_id("top_radius");
    pub const TUBE_RADIUS: PropertyId = const_descriptor_id("tube_radius");
    pub const SEGMENTS: PropertyId = const_descriptor_id("segments");
    pub const DEPTH: PropertyId = const_descriptor_id("depth");
    pub const BEVEL: PropertyId = const_descriptor_id("bevel");
    pub const SWEEP: PropertyId = const_descriptor_id("sweep");
    pub const VIEW: PropertyId = const_descriptor_id("view");
    pub const LOOK_AT: PropertyId = const_descriptor_id("look_at");
    pub const LIGHT_DIR: PropertyId = const_descriptor_id("light_dir");
    pub const LIGHTING: PropertyId = const_descriptor_id("lighting");
    pub const SECTION_NORMAL: PropertyId = const_descriptor_id("section_normal");
    pub const SECTION_OFFSET: PropertyId = const_descriptor_id("section_offset");
    pub const SECTION_CAP_COLOR: PropertyId = const_descriptor_id("section_cap_color");
    pub const SECTION_HATCH: PropertyId = const_descriptor_id("section_hatch");
    pub const METALLIC: PropertyId = const_descriptor_id("metallic");
    pub const ROUGHNESS: PropertyId = const_descriptor_id("roughness");
    pub const RIM: PropertyId = const_descriptor_id("rim");
    pub const EMISSIVE: PropertyId = const_descriptor_id("emissive");
    pub const PATTERN_PHASE: PropertyId = const_descriptor_id("pattern_phase");
    pub const PATTERN_SPEED: PropertyId = const_descriptor_id("pattern_speed");
    pub const TAPER: PropertyId = const_descriptor_id("taper");
    pub const SURFACE_PATTERN: PropertyId = const_descriptor_id("surface_pattern");
    pub const SCALE: PropertyId = const_descriptor_id("scale");
    pub const ANCHOR: PropertyId = const_descriptor_id("anchor");
    pub const DOUBLE_SIDED: PropertyId = const_descriptor_id("double_sided");
    pub const CLIP_VIEWPORT: PropertyId = const_descriptor_id("clip_viewport");
    pub const VISIBLE: PropertyId = const_descriptor_id("visible");
    pub const SHADOWS: PropertyId = const_descriptor_id("shadows");
    pub const SHADOW_BIAS: PropertyId = const_descriptor_id("shadow_bias");
    pub const FOG_COLOR: PropertyId = const_descriptor_id("fog_color");
    pub const FOG_DENSITY: PropertyId = const_descriptor_id("fog_density");
    pub const FOG_NEAR: PropertyId = const_descriptor_id("fog_near");
    pub const FOG_FAR: PropertyId = const_descriptor_id("fog_far");
    pub const DOF_BLUR: PropertyId = const_descriptor_id("dof_blur");
    pub const DOF_RANGE: PropertyId = const_descriptor_id("dof_range");
    pub const DOF_FOCUS: PropertyId = const_descriptor_id("dof_focus");
    pub const SILHOUETTE_STROKE: PropertyId = const_descriptor_id("silhouette_stroke");
    pub const SILHOUETTE_WIDTH: PropertyId = const_descriptor_id("silhouette_width");
    pub const CREASE: PropertyId = const_descriptor_id("crease");
}

impl<'a> ProjectionProp<'a> {
    pub(super) fn parse(kind: Kind, key: &str, value: &'a Value) -> Result<Self, PropError> {
        const INVALID_OVERRIDE: PropError = PropError::Apply("invalid spatial override");
        if let Some(sub) = key.strip_prefix("view.") {
            return Self::parse_view_subprop(kind, sub, value);
        }
        // Internal `@face` slot synthesis sets `"mount"` on synthesized child `Plane`s.
        if key == "mount" && kind == Kind::Plane {
            return match value {
                Value::Str(s) if Pose::face(s).is_some() => Ok(Self::Mount(s)),
                _ => Err(PropError::IgnoreApply),
            };
        }
        let Some(prop_id) = animatix_core::property::descriptor_id(key) else {
            return Err(PropError::IgnoreApply);
        };
        match prop_id {
            prop_ids::AT => match value {
                Value::Vec3(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::Xyz(*a))
                },
                Value::Vec2(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::Xyz([a[0], a[1], 0.0]))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::OFFSET => match value {
                Value::Vec3(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::Offset(*a))
                },
                Value::Vec2(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::Offset([a[0], a[1], 0.0]))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::ORIENT => match value {
                Value::Bool(b) => Ok(Self::Orient(*b)),
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::ROTATE => match value {
                Value::Vec3(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::Rotate(*a))
                },
                Value::Num(z) if kind != Kind::Space && finite_f32(*z) => {
                    Ok(Self::Rotate([0.0, 0.0, *z]))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::SIZE => match (kind, value) {
                (Kind::Box, Value::Vec3(a)) if a.iter().all(|v| positive_length(*v)) => {
                    Ok(Self::BoxSize(a.map(|v| v as f32)))
                },
                (Kind::Box, _) => Err(PropError::Apply("expected positive finite box dimensions")),
                (Kind::Space, Value::Vec2(a)) if a.iter().all(|v| positive_length(*v)) => {
                    Ok(Self::ViewportSize(*a))
                },
                (Kind::Space, _) => {
                    Err(PropError::Apply("expected positive finite Space3D viewport size"))
                },
                (_, Value::Vec3(a)) if a.iter().all(|v| positive_length(*v)) => {
                    Err(PropError::SetOnly("size requires a box"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::RADIUS => match value {
                Value::Num(r) if valid_radius(kind, *r) => Ok(Self::Radius(*r as f32)),
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::HEIGHT => match (kind, value) {
                (Kind::Cylinder, Value::Num(h)) if positive_length(*h) => {
                    Ok(Self::Height(*h as f32))
                },
                (Kind::Cylinder, _) => Err(PropError::Apply("expected positive finite height")),
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::TOP_RADIUS | prop_ids::TUBE_RADIUS | prop_ids::SEGMENTS | prop_ids::DEPTH | prop_ids::BEVEL | prop_ids::SWEEP => {
                Self::parse_procedural(kind, key, value)
            },
            prop_ids::VIEW if kind == Kind::Space => {
                let (view, inverse) = view_value(value).map_err(PropError::Both)?;
                Ok(Self::View {
                    view,
                    inverse,
                    preset: matches!(value, Value::Str(_)),
                })
            },
            prop_ids::VIEW => Err(INVALID_OVERRIDE),
            prop_ids::LOOK_AT => match value {
                Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                    Ok(Self::LookAt(*a))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::LIGHT_DIR => match value {
                Value::Vec3(a)
                    if kind == Kind::Space
                        && math::dot(*a, *a).is_finite()
                        && math::dot(*a, *a) > 0. =>
                {
                    Ok(Self::LightDir(math::unit(*a)))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::LIGHTING => match value {
                Value::Str(s) if kind == Kind::Space => {
                    crate::scene::SpatialLightingPreset::from_str_opt(s)
                        .map(Self::Lighting)
                        .ok_or(PropError::Split {
                            set: "lighting must be one of default, studio_pbr, cyber_rim, matte_draft, or none",
                            apply: "invalid spatial override",
                        })
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::SECTION_NORMAL => match value {
                Value::Vec3(a)
                    if matches!(kind, Kind::Space | Kind::Group)
                        && a.iter().all(|n| n.is_finite())
                        && a.iter().any(|component| *component != 0.) =>
                {
                    // Scaling first keeps the normalization valid across the full
                    // finite input range, including very small direction vectors.
                    let largest = a.iter().fold(0_f64, |m, n| m.max(n.abs()));
                    Ok(Self::SectionNormal(math::unit(a.map(|n| n / largest))))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::SECTION_OFFSET => match value {
                Value::Num(offset)
                    if matches!(kind, Kind::Space | Kind::Group) && finite_f32(*offset) =>
                {
                    Ok(Self::SectionOffset(*offset as f32))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            prop_ids::SECTION_CAP_COLOR => match value {
                Value::Color(c)
                    if matches!(kind, Kind::Space | Kind::Group)
                        && c.iter().all(|v| v.is_finite()) =>
                {
                    Ok(Self::SectionCapColor(c.map(|v| v as f32)))
                },
                Value::Vec3(a)
                    if matches!(kind, Kind::Space | Kind::Group)
                        && a.iter().all(|v| finite_f32(*v)) =>
                {
                    Ok(Self::SectionCapColor([a[0] as f32, a[1] as f32, a[2] as f32, 1.0]))
                },
                _ if matches!(kind, Kind::Space | Kind::Group) => {
                    Err(PropError::Both("section_cap_color must be a valid Color"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::SECTION_HATCH => match value {
                Value::Bool(b) if matches!(kind, Kind::Space | Kind::Group) => {
                    Ok(Self::SectionHatch(*b))
                },
                _ if matches!(kind, Kind::Space | Kind::Group) => {
                    Err(PropError::Both("section_hatch must be a boolean"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::METALLIC | prop_ids::ROUGHNESS | prop_ids::RIM | prop_ids::EMISSIVE | prop_ids::PATTERN_PHASE | prop_ids::PATTERN_SPEED | prop_ids::TAPER => {
                match value {
                    Value::Num(val)
                        if (prop_id != prop_ids::TAPER || matches!(kind, Kind::Tube | Kind::Sweep))
                            && kind.is_shaded_solid()
                            && finite_f32(*val)
                            && (prop_id != prop_ids::TAPER || kind != Kind::Sweep || *val >= 0.0) =>
                    {
                        let v = *val as f32;
                        Ok(match prop_id {
                            prop_ids::METALLIC => Self::Metallic(v.clamp(0.0, 1.0)),
                            prop_ids::ROUGHNESS => Self::Roughness(v.clamp(0.0, 1.0)),
                            prop_ids::RIM => Self::Rim(v.clamp(0.0, 2.0)),
                            prop_ids::EMISSIVE => Self::Emissive(v.clamp(0.0, 3.0)),
                            prop_ids::PATTERN_PHASE => Self::PatternPhase(v),
                            prop_ids::PATTERN_SPEED => Self::PatternSpeed(v),
                            prop_ids::TAPER if kind == Kind::Sweep => Self::Taper(v),
                            prop_ids::TAPER => Self::Taper(v.clamp(0.0, 1.0)),
                            _ => unreachable!(),
                        })
                    },
                    _ => Err(PropError::IgnoreApply),
                }
            },
            prop_ids::SURFACE_PATTERN => match value {
                Value::Str(s) if kind.is_shaded_solid() => crate::scene::SpatialPattern::parse(s)
                    .map(Self::SurfacePattern)
                    .ok_or(PropError::Split {
                        set: "surface_pattern must be one of none, brushed, grain, grid, marble, trail, dashed, pulse, star, magma, wet_asphalt, tile, or ripple",
                        apply: "invalid spatial override",
                    }),
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::SCALE => match (kind, value) {
                (Kind::Group, Value::Num(s)) if positive_length(*s) => Ok(Self::Scale(*s as f32)),
                (Kind::Group, _) => Err(PropError::Both("Group scale in Space3D must be finite and positive")),
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::ANCHOR => match value {
                Value::Str(s) => {
                    if let Some(az) = AnchorZ::parse(s) {
                        Ok(Self::AnchorZ(az))
                    } else if !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_') {
                        // Deferred pose-time port binding against a named `Anchor` child.
                        Ok(Self::AnchorPort(s))
                    } else {
                        Err(PropError::Split {
                            set: "anchor must be center, bottom, top, front, back, left, right, or a named Anchor port",
                            apply: "invalid spatial override",
                        })
                    }
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::DOUBLE_SIDED => match value {
                Value::Bool(b) if kind == Kind::Plane => Ok(Self::DoubleSided(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::CLIP_VIEWPORT => match value {
                Value::Bool(b) if kind == Kind::Space => Ok(Self::ClipViewport(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::VISIBLE => match value {
                Value::Bool(b) if kind == Kind::Space => Ok(Self::Visible(*b)),
                _ if kind == Kind::Space => Err(PropError::Both("visible must be a boolean")),
                _ => Err(PropError::IgnoreApply),
            },
            _ => Self::parse_lighting_and_fog(kind, prop_id, key, value),
        }
    }

    fn parse_view_subprop(kind: Kind, sub: &str, value: &'a Value) -> Result<Self, PropError> {
        const INVALID_OVERRIDE: PropError = PropError::Apply("invalid spatial override");
        if kind != Kind::Space {
            return Err(INVALID_OVERRIDE);
        }
        match sub {
            "azimuth" => match value {
                Value::Num(a) if finite_f32(*a) => Ok(Self::ViewAzimuth(*a as f32)),
                _ => Err(PropError::Both("azimuth must be a finite number")),
            },
            "pitch" => match value {
                Value::Num(p)
                    if finite_f32(*p) && p.abs() <= std::f64::consts::FRAC_PI_2 + 1e-6 =>
                {
                    Ok(Self::ViewPitch(*p as f32))
                },
                _ => Err(PropError::Both(
                    "pitch must be a finite number within -90deg..90deg (-pi/2..pi/2)",
                )),
            },
            "distance" => match value {
                Value::Num(d) => view::inverse_distance(*d)
                    .map(Self::ViewDistance)
                    .ok_or(PropError::Both("perspective distance must be positive and finite")),
                _ => Err(PropError::Both("perspective distance must be positive and finite")),
            },
            _ => Err(INVALID_OVERRIDE),
        }
    }

    fn parse_lighting_and_fog(
        kind: Kind,
        prop_id: animatix_core::property::PropertyId,
        key: &str,
        value: &'a Value,
    ) -> Result<Self, PropError> {
        match prop_id {
            prop_ids::SHADOWS => match value {
                Value::Bool(b) if kind == Kind::Space => Ok(Self::Shadows(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::SHADOW_BIAS => match value {
                Value::Num(b) if kind == Kind::Space && finite_f32(*b) && *b >= 0. => {
                    Ok(Self::ShadowBias((*b as f32).clamp(0.0, 0.05)))
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("shadow_bias must be a finite non-negative number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::FOG_COLOR => match value {
                Value::Color(c) if kind == Kind::Space && c.iter().all(|v| v.is_finite()) => {
                    Ok(Self::FogColor(c.map(|v| v as f32)))
                },
                Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                    Ok(Self::FogColor([a[0] as f32, a[1] as f32, a[2] as f32, 1.0]))
                },
                _ if kind == Kind::Space => Err(PropError::Both("fog_color must be a valid Color")),
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::FOG_DENSITY | prop_ids::FOG_NEAR | prop_ids::FOG_FAR => match value {
                Value::Num(v) if kind == Kind::Space && finite_f32(*v) && *v >= 0. => {
                    let v = *v as f32;
                    Ok(match prop_id {
                        prop_ids::FOG_DENSITY => Self::FogDensity(v),
                        prop_ids::FOG_NEAR => Self::FogNear(v),
                        prop_ids::FOG_FAR => Self::FogFar(v),
                        _ => unreachable!(),
                    })
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("fog parameter must be a finite non-negative number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::DOF_BLUR | prop_ids::DOF_RANGE => match value {
                Value::Num(v) if kind == Kind::Space && finite_f32(*v) && *v >= 0. => {
                    let v = *v as f32;
                    Ok(if prop_id == prop_ids::DOF_BLUR {
                        Self::DofBlur(v.clamp(0.0, 32.0))
                    } else {
                        Self::DofRange(v)
                    })
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("dof parameter must be a finite non-negative number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::DOF_FOCUS => match value {
                Value::Num(v) if kind == Kind::Space && finite_f32(*v) => {
                    Ok(Self::DofFocus(*v as f32))
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("dof_focus must be a finite number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::SILHOUETTE_STROKE => match value {
                Value::Color(c) if kind == Kind::Space => {
                    Ok(Self::SilhouetteStroke(c.map(|v| v as f32)))
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("silhouette_stroke must be a Color"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::SILHOUETTE_WIDTH => match value {
                Value::Num(v) if kind == Kind::Space && finite_f32(*v) && *v >= 0. => {
                    Ok(Self::SilhouetteWidth(*v as f32))
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("silhouette_width must be a finite non-negative number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            prop_ids::CREASE => match value {
                Value::Num(v) if kind == Kind::Space && finite_f32(*v) => {
                    Ok(Self::Crease((*v as f32).clamp(0.0, std::f32::consts::PI)))
                },
                _ if kind == Kind::Space => Err(PropError::Both("crease must be a finite number")),
                _ => Err(PropError::IgnoreApply),
            },
            _ => match key {
                "spot_dir" => match value {
                    Value::Vec3(a) if kind == Kind::Light && a.iter().all(|v| finite_f32(*v)) => {
                        Ok(Self::SpotDir(a.map(|v| v as f32)))
                    },
                    _ if kind == Kind::Light => {
                        Err(PropError::Both("spot_dir must be a finite Vec3"))
                    },
                    _ => Err(PropError::IgnoreApply),
                },
                "cone" => match value {
                    Value::Num(v) if kind == Kind::Light && finite_f32(*v) && *v >= 0. => {
                        const MAX_CONE: f32 = 179.0 * std::f32::consts::PI / 180.0;
                        Ok(Self::Cone((*v as f32).clamp(0.0, MAX_CONE)))
                    },
                    _ if kind == Kind::Light => {
                        Err(PropError::Both("cone must be a finite non-negative number"))
                    },
                    _ => Err(PropError::IgnoreApply),
                },
                "penumbra" => match value {
                    Value::Num(v) if kind == Kind::Light && finite_f32(*v) && *v >= 0. => {
                        Ok(Self::Penumbra((*v as f32).clamp(0.0, 1.0)))
                    },
                    _ if kind == Kind::Light => {
                        Err(PropError::Both("penumbra must be a finite number in 0..=1"))
                    },
                    _ => Err(PropError::IgnoreApply),
                },
                "intensity" => match value {
                    Value::Num(v) if kind == Kind::Light && finite_f32(*v) && *v >= 0. => {
                        Ok(Self::Intensity(*v as f32))
                    },
                    _ if kind == Kind::Light => {
                        Err(PropError::Both("intensity must be a finite non-negative number"))
                    },
                    _ => Err(PropError::IgnoreApply),
                },
                "shade" => match value {
                    Value::Str(s)
                        if kind.is_shaded_solid() && matches!(s.as_str(), "flat" | "matte") =>
                    {
                        Ok(Self::FlatShade(s == "flat"))
                    },
                    _ => Err(PropError::IgnoreApply),
                },
                _ => Err(PropError::IgnoreApply),
            },
        }
    }

    fn parse_procedural(kind: Kind, key: &str, value: &'a Value) -> Result<Self, PropError> {
        match key {
            "top_radius" => match (kind, value) {
                (Kind::Cylinder, Value::Num(r))
                    if finite_f32(*r) && finite_f32(2. * *r) && (*r as f32) >= 0. =>
                {
                    Ok(Self::TopRadius(*r as f32))
                },
                (Kind::Cylinder, _) => {
                    Err(PropError::Apply("expected finite non-negative top_radius"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "tube_radius" => match (kind, value) {
                (Kind::Torus, Value::Num(r)) if positive_length(*r) => {
                    Ok(Self::TubeRadius(*r as f32))
                },
                (Kind::Torus, _) => Err(PropError::Apply("expected positive finite tube_radius")),
                _ => Err(PropError::IgnoreApply),
            },
            "segments" => match (kind, value) {
                (Kind::Torus | Kind::Lathe, Value::Num(s)) if finite_f32(*s) && *s >= 3. => {
                    Ok(Self::Segments((*s as f32).clamp(3., 256.)))
                },
                (Kind::Sweep | Kind::Loft, Value::Num(s)) if finite_f32(*s) && *s >= 1. => {
                    Ok(Self::Segments((*s as f32).clamp(1., 256.)))
                },
                (Kind::Torus | Kind::Lathe, _) => {
                    Err(PropError::Apply("expected finite segments >= 3"))
                },
                (Kind::Sweep | Kind::Loft, _) => {
                    Err(PropError::Apply("expected finite segments >= 1"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "twist" => match (kind, value) {
                (Kind::Sweep, Value::Num(rad)) if finite_f32(*rad) => Ok(Self::Twist(*rad as f32)),
                (Kind::Sweep, _) => Err(PropError::Apply("expected finite twist angle")),
                _ => Err(PropError::IgnoreApply),
            },
            "taper" if kind == Kind::Sweep => match value {
                Value::Num(t) if finite_f32(*t) && *t >= 0. => Ok(Self::Taper(*t as f32)),
                _ => Err(PropError::Apply("expected finite non-negative taper")),
            },
            "depth" => match (kind, value) {
                (Kind::Extrude, Value::Num(d)) if positive_length(*d) => Ok(Self::Depth(*d as f32)),
                (Kind::Extrude, _) => Err(PropError::Apply("expected positive finite depth")),
                _ => Err(PropError::IgnoreApply),
            },
            "bevel" => match (kind, value) {
                (Kind::Extrude | Kind::Box, Value::Num(b))
                    if finite_f32(*b) && (*b as f32) >= 0. =>
                {
                    Ok(Self::Bevel(*b as f32))
                },
                (Kind::Extrude | Kind::Box, _) => {
                    Err(PropError::Apply("expected finite non-negative bevel"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "sweep" => match (kind, value) {
                (Kind::Lathe, Value::Num(rad))
                    if finite_f32(*rad) && *rad > 0. && *rad <= std::f64::consts::TAU + 1e-6 =>
                {
                    Ok(Self::Sweep((*rad as f32).min(std::f32::consts::TAU)))
                },
                (Kind::Lathe, _) => Err(PropError::Apply("expected finite sweep in (0, 360deg]")),
                _ => Err(PropError::IgnoreApply),
            },
            _ => Err(PropError::IgnoreApply),
        }
    }
}
