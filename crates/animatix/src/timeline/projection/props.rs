use super::*;

#[derive(Clone, Copy)]
pub(super) enum ProjectionProp<'a> {
    Xyz([f64; 3]),
    RotateDeg([f64; 3]),
    BoxSize([f32; 3]),
    ViewportSize([f64; 2]),
    Radius(f32),
    Height(f32),
    TopRadius(f32),
    TubeRadius(f32),
    Segments(f32),
    Depth(f32),
    Bevel(f32),
    SweepDeg(f32),
    Scale(f32),
    AnchorZ(AnchorZ),
    View {
        view: [f32; 2],
        inverse: f32,
        preset: bool,
    },
    ViewAzimuthDeg(f32),
    ViewPitchDeg(f32),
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
    SurfacePattern(crate::scene::SpatialPattern),
    Mount(&'a str),
    DoubleSided(bool),
    ClipViewport(bool),
    Shadows(bool),
    Visible(bool),
    ShadowBias(f32),
    PointLightPos(usize, [f32; 3]),
    PointLightColor(usize, [f32; 3]),
    PointLightRadius(usize, f32),
    PointLightIntensity(usize, f32),
    FogColor([f32; 4]),
    FogDensity(f32),
    FogNear(f32),
    FogFar(f32),
    DofBlur(f32),
    DofFocus(f32),
    DofRange(f32),
    SpotDir([f32; 3]),
    ConeDeg(f32),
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

impl<'a> ProjectionProp<'a> {
    pub(super) fn parse(kind: Kind, key: &str, value: &'a Value) -> Result<Self, PropError> {
        const INVALID_OVERRIDE: PropError = PropError::Apply("invalid spatial override");
        match key {
            "xyz" => match value {
                Value::Vec3(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::Xyz(*a))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "rotate_deg" => match value {
                Value::Vec3(a) if kind != Kind::Space && a.iter().all(|x| finite_f32(*x)) => {
                    Ok(Self::RotateDeg(*a))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "size" => match (kind, value) {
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
            "radius" => match value {
                Value::Num(r) if valid_radius(kind, *r) => Ok(Self::Radius(*r as f32)),
                _ => Err(INVALID_OVERRIDE),
            },
            "height" => match (kind, value) {
                (Kind::Cylinder, Value::Num(h)) if positive_length(*h) => {
                    Ok(Self::Height(*h as f32))
                },
                (Kind::Cylinder, _) => Err(PropError::Apply("expected positive finite height")),
                _ => Err(PropError::IgnoreApply),
            },
            "top_radius" | "tube_radius" | "segments" | "depth" | "bevel" | "sweep_deg" => {
                Self::parse_procedural(kind, key, value)
            },
            "view" if kind == Kind::Space => {
                let (view, inverse) = view_value(value).map_err(PropError::Both)?;
                Ok(Self::View {
                    view,
                    inverse,
                    preset: matches!(value, Value::Str(_)),
                })
            },
            "view.azimuth_deg" if kind == Kind::Space => match value {
                Value::Num(a) if finite_f32(*a) => Ok(Self::ViewAzimuthDeg(*a as f32)),
                _ => Err(PropError::Both("azimuth_deg must be a finite number")),
            },
            "view.pitch_deg" if kind == Kind::Space => match value {
                Value::Num(p) if finite_f32(*p) && p.abs() <= 90. => {
                    Ok(Self::ViewPitchDeg(*p as f32))
                },
                _ => Err(PropError::Both("pitch_deg must be a finite number within -90..90")),
            },
            "view.distance" if kind == Kind::Space => match value {
                Value::Num(d) => view::inverse_distance(*d)
                    .map(Self::ViewDistance)
                    .ok_or(PropError::Both("perspective distance must be positive and finite")),
                _ => Err(PropError::Both("perspective distance must be positive and finite")),
            },
            "view" | "view.azimuth_deg" | "view.pitch_deg" | "view.distance" => {
                Err(INVALID_OVERRIDE)
            },
            "look_at" => match value {
                Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                    Ok(Self::LookAt(*a))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "light_dir" => match value {
                Value::Vec3(a)
                    if kind == Kind::Space
                        && math::dot(*a, *a).is_finite()
                        && math::dot(*a, *a) > 0. =>
                {
                    Ok(Self::LightDir(math::unit(*a)))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "lighting" => match value {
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
            "section_normal" => match value {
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
            "section_offset" => match value {
                Value::Num(offset)
                    if matches!(kind, Kind::Space | Kind::Group) && finite_f32(*offset) =>
                {
                    Ok(Self::SectionOffset(*offset as f32))
                },
                _ => Err(INVALID_OVERRIDE),
            },
            "section_cap_color" => match value {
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
            "section_hatch" => match value {
                Value::Bool(b) if matches!(kind, Kind::Space | Kind::Group) => {
                    Ok(Self::SectionHatch(*b))
                },
                _ if matches!(kind, Kind::Space | Kind::Group) => {
                    Err(PropError::Both("section_hatch must be a boolean"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "metallic" | "roughness" | "rim" | "emissive" | "pattern_phase" | "pattern_speed" | "taper" => {
                match value {
                    Value::Num(val)
                        if (key != "taper" || kind == Kind::Tube)
                            && is_shaded_solid(kind)
                            && finite_f32(*val) =>
                    {
                        let v = *val as f32;
                        Ok(match key {
                            "metallic" => Self::Metallic(v.clamp(0.0, 1.0)),
                            "roughness" => Self::Roughness(v.clamp(0.0, 1.0)),
                            "rim" => Self::Rim(v.clamp(0.0, 2.0)),
                            "emissive" => Self::Emissive(v.clamp(0.0, 3.0)),
                            "pattern_phase" => Self::PatternPhase(v),
                            "pattern_speed" => Self::PatternSpeed(v),
                            "taper" => Self::Taper(v.clamp(0.0, 1.0)),
                            _ => unreachable!(),
                        })
                    },
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "surface_pattern" => match value {
                Value::Str(s) if is_shaded_solid(kind) => crate::scene::SpatialPattern::parse(s)
                    .map(Self::SurfacePattern)
                    .ok_or(PropError::Split {
                        set: "surface_pattern must be one of none, brushed, grain, grid, marble, trail, dashed, pulse, star, magma, wet_asphalt, tile, or ripple",
                        apply: "invalid spatial override",
                    }),
                _ => Err(PropError::IgnoreApply),
            },
            "scale" => match (kind, value) {
                (Kind::Group, Value::Num(s)) if positive_length(*s) => Ok(Self::Scale(*s as f32)),
                (Kind::Group, _) => Err(PropError::Both("Group scale in Space3D must be finite and positive")),
                _ => Err(PropError::IgnoreApply),
            },
            "anchor_z" => match value {
                Value::Str(s) if supports_anchor_z(kind) => {
                    AnchorZ::parse(s).map(Self::AnchorZ).ok_or(PropError::Split {
                        set: "anchor_z must be one of center, bottom, or top",
                        apply: "invalid spatial override",
                    })
                },
                _ => Err(PropError::IgnoreApply),
            },
            "mount" => match value {
                Value::Str(s)
                    if kind == Kind::Plane && (s == "camera" || Pose::face(s).is_some()) =>
                {
                    Ok(Self::Mount(s))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "double_sided" => match value {
                Value::Bool(b) if kind == Kind::Plane => Ok(Self::DoubleSided(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            "clip_viewport" => match value {
                Value::Bool(b) if kind == Kind::Space => Ok(Self::ClipViewport(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            "visible" => match value {
                Value::Bool(b) if kind == Kind::Space => Ok(Self::Visible(*b)),
                _ if kind == Kind::Space => Err(PropError::Both("visible must be a boolean")),
                _ => Err(PropError::IgnoreApply),
            },
            _ => Self::parse_lighting_and_fog(kind, key, value),
        }
    }

    fn parse_lighting_and_fog(kind: Kind, key: &str, value: &'a Value) -> Result<Self, PropError> {
        match key {
            "shadows" => match value {
                Value::Bool(b) if kind == Kind::Space => Ok(Self::Shadows(*b)),
                _ => Err(PropError::IgnoreApply),
            },
            "shadow_bias" => match value {
                Value::Num(b) if kind == Kind::Space && finite_f32(*b) && *b >= 0. => {
                    Ok(Self::ShadowBias((*b as f32).clamp(0.0, 0.05)))
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("shadow_bias must be a finite non-negative number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "point_light_1_pos" | "point_light_2_pos" => {
                let idx = usize::from(key == "point_light_2_pos");
                match value {
                    Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                        Ok(Self::PointLightPos(idx, a.map(|v| v as f32)))
                    },
                    _ if kind == Kind::Space => {
                        Err(PropError::Both("point light position must be a finite Vec3"))
                    },
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "point_light_1_color" | "point_light_2_color" => {
                let idx = usize::from(key == "point_light_2_color");
                match value {
                    Value::Color(c) if kind == Kind::Space && c.iter().all(|v| v.is_finite()) => {
                        Ok(Self::PointLightColor(idx, [c[0] as f32, c[1] as f32, c[2] as f32]))
                    },
                    Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                        Ok(Self::PointLightColor(idx, a.map(|v| v as f32)))
                    },
                    _ if kind == Kind::Space => {
                        Err(PropError::Both("point light color must be a valid Color"))
                    },
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "point_light_1_radius" | "point_light_2_radius" => {
                let idx = usize::from(key == "point_light_2_radius");
                match value {
                    Value::Num(r) if kind == Kind::Space && finite_f32(*r) && *r >= 0. => {
                        Ok(Self::PointLightRadius(idx, *r as f32))
                    },
                    _ if kind == Kind::Space => Err(PropError::Both(
                        "point light radius must be a finite non-negative number",
                    )),
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "point_light_1_intensity" | "point_light_2_intensity" => {
                let idx = usize::from(key == "point_light_2_intensity");
                match value {
                    Value::Num(i) if kind == Kind::Space && finite_f32(*i) && *i >= 0. => {
                        Ok(Self::PointLightIntensity(idx, *i as f32))
                    },
                    _ if kind == Kind::Space => Err(PropError::Both(
                        "point light intensity must be a finite non-negative number",
                    )),
                    _ => Err(PropError::IgnoreApply),
                }
            },
            "fog_color" => match value {
                Value::Color(c) if kind == Kind::Space && c.iter().all(|v| v.is_finite()) => {
                    Ok(Self::FogColor(c.map(|v| v as f32)))
                },
                Value::Vec3(a) if kind == Kind::Space && a.iter().all(|v| finite_f32(*v)) => {
                    Ok(Self::FogColor([a[0] as f32, a[1] as f32, a[2] as f32, 1.0]))
                },
                _ if kind == Kind::Space => Err(PropError::Both("fog_color must be a valid Color")),
                _ => Err(PropError::IgnoreApply),
            },
            "fog_density" | "fog_near" | "fog_far" => match value {
                Value::Num(v) if kind == Kind::Space && finite_f32(*v) && *v >= 0. => {
                    let v = *v as f32;
                    Ok(match key {
                        "fog_density" => Self::FogDensity(v),
                        "fog_near" => Self::FogNear(v),
                        "fog_far" => Self::FogFar(v),
                        _ => unreachable!(),
                    })
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("fog parameter must be a finite non-negative number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "dof_blur" | "dof_range" => match value {
                Value::Num(v) if kind == Kind::Space && finite_f32(*v) && *v >= 0. => {
                    let v = *v as f32;
                    Ok(if key == "dof_blur" {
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
            "dof_focus" => match value {
                Value::Num(v) if kind == Kind::Space && finite_f32(*v) => {
                    Ok(Self::DofFocus(*v as f32))
                },
                _ if kind == Kind::Space => {
                    Err(PropError::Both("dof_focus must be a finite number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "spot_dir" => match value {
                Value::Vec3(a) if kind == Kind::PointLight && a.iter().all(|v| finite_f32(*v)) => {
                    Ok(Self::SpotDir(a.map(|v| v as f32)))
                },
                _ if kind == Kind::PointLight => {
                    Err(PropError::Both("spot_dir must be a finite Vec3"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "cone_deg" => match value {
                Value::Num(v) if kind == Kind::PointLight && finite_f32(*v) && *v >= 0. => {
                    Ok(Self::ConeDeg((*v as f32).clamp(0.0, 179.0)))
                },
                _ if kind == Kind::PointLight => {
                    Err(PropError::Both("cone_deg must be a finite non-negative number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "penumbra" => match value {
                Value::Num(v) if kind == Kind::PointLight && finite_f32(*v) && *v >= 0. => {
                    Ok(Self::Penumbra((*v as f32).clamp(0.0, 1.0)))
                },
                _ if kind == Kind::PointLight => {
                    Err(PropError::Both("penumbra must be a finite number in 0..=1"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "intensity" => match value {
                Value::Num(v) if kind == Kind::PointLight && finite_f32(*v) && *v >= 0. => {
                    Ok(Self::Intensity(*v as f32))
                },
                _ if kind == Kind::PointLight => {
                    Err(PropError::Both("intensity must be a finite non-negative number"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            "shade" => match value {
                Value::Str(s)
                    if is_shaded_solid(kind) && matches!(s.as_str(), "flat" | "matte") =>
                {
                    Ok(Self::FlatShade(s == "flat"))
                },
                _ => Err(PropError::IgnoreApply),
            },
            _ => Err(PropError::IgnoreApply),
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
                (Kind::Torus | Kind::Lathe, _) => {
                    Err(PropError::Apply("expected finite segments >= 3"))
                },
                _ => Err(PropError::IgnoreApply),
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
            "sweep_deg" => match (kind, value) {
                (Kind::Lathe, Value::Num(deg)) if finite_f32(*deg) && *deg > 0. && *deg <= 360. => {
                    Ok(Self::SweepDeg(*deg as f32))
                },
                (Kind::Lathe, _) => Err(PropError::Apply("expected finite sweep_deg in (0, 360]")),
                _ => Err(PropError::IgnoreApply),
            },
            _ => Err(PropError::IgnoreApply),
        }
    }
}
