//! Per-kind state stored inside [`super::ProjectedGeometry`].
use super::{
    Kind, PropertyTrack, SectionTracks, SpaceSource, lighting, model, plot, surface, sweep_loft,
    track, tube, view::ISO,
};

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct SpaceData {
    pub(super) azimuth: PropertyTrack<f32>,
    pub(super) pitch: PropertyTrack<f32>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) inverse_distance: Option<PropertyTrack<f32>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) look_at: Option<PropertyTrack<[f32; 3]>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) viewport_size: Option<PropertyTrack<[f32; 2]>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) clip_viewport: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) light: Option<PropertyTrack<[f32; 3]>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) lighting: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) lighting_explicit: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) shadows: Option<PropertyTrack<bool>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) shadow_bias: Option<PropertyTrack<f32>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) visible: Option<PropertyTrack<bool>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) fog: Option<lighting::FogTracks>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) dof: Option<lighting::DofTracks>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) npr: Option<lighting::NprTracks>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) section: Option<SectionTracks>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) space_source: Option<SpaceSource>,
}

impl SpaceData {
    pub(super) fn new() -> Self {
        Self {
            azimuth: track(ISO[0]),
            pitch: track(ISO[1]),
            inverse_distance: None,
            look_at: None,
            viewport_size: None,
            clip_viewport: false,
            light: None,
            lighting: 0,
            lighting_explicit: false,
            shadows: None,
            shadow_bias: None,
            visible: None,
            fog: None,
            dof: None,
            npr: None,
            section: None,
            space_source: None,
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct GroupData {
    pub(super) scale: PropertyTrack<f32>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) section: Option<SectionTracks>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct BoxData {
    pub(super) dimensions: PropertyTrack<[f32; 3]>,
    pub(super) bevel: PropertyTrack<f32>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct CylinderData {
    pub(super) radius: PropertyTrack<f32>,
    pub(super) height: PropertyTrack<f32>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) top_radius: Option<PropertyTrack<f32>>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct PlaneData {
    pub(super) mount: String,
    pub(super) double_sided: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct TubeData {
    pub(super) radius: PropertyTrack<f32>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) tube: Option<tube::Tube>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct TorusData {
    pub(super) radius: PropertyTrack<f32>,
    pub(super) tube_radius: PropertyTrack<f32>,
    pub(super) segments: PropertyTrack<f32>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct ExtrudeData {
    pub(super) depth: PropertyTrack<f32>,
    pub(super) bevel: PropertyTrack<f32>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct LatheData {
    pub(super) segments: PropertyTrack<f32>,
    pub(super) sweep: PropertyTrack<f32>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct LightData {
    pub(super) radius: PropertyTrack<f32>,
    pub(super) tracks: lighting::LocalLightTracks,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum KindData {
    Space(Box<SpaceData>),
    Group(Box<GroupData>),
    Box(Box<BoxData>),
    Sphere(Box<PropertyTrack<f32>>),
    Plane(Box<PlaneData>),
    Line(Option<Box<plot::ModelPath>>),
    Arrow(Option<Box<plot::ModelPath>>),
    Curve(Option<Box<plot::ModelPath>>),
    HeightField(Option<Box<surface::SurfacePlot>>),
    Cylinder(Box<CylinderData>),
    Tube(Box<TubeData>),
    Anchor,
    Mesh(#[cfg_attr(feature = "serde", serde(skip))] Option<Box<model::MeshInstance>>),
    Torus(Box<TorusData>),
    Extrude(Box<ExtrudeData>),
    Lathe(Box<LatheData>),
    Sweep(Box<sweep_loft::SweepData>),
    Loft(Box<sweep_loft::LoftData>),
    Boolean,
    Light(Box<LightData>),
}

impl KindData {
    pub(super) fn new(kind: Kind) -> Self {
        match kind {
            Kind::Space => Self::Space(Box::new(SpaceData::new())),
            Kind::Group => Self::Group(Box::new(GroupData {
                scale: track(1.),
                section: None,
            })),
            Kind::Box => Self::Box(Box::new(BoxData {
                dimensions: track([1.; 3]),
                bevel: track(0.),
            })),
            Kind::Sphere => Self::Sphere(Box::new(track(1.))),
            Kind::Plane => Self::Plane(Box::new(PlaneData {
                mount: "top".into(),
                double_sided: true,
            })),
            Kind::Line => Self::Line(None),
            Kind::Arrow => Self::Arrow(None),
            Kind::Curve => Self::Curve(None),
            Kind::HeightField => Self::HeightField(None),
            Kind::Cylinder => Self::Cylinder(Box::new(CylinderData {
                radius: track(1.),
                height: track(1.),
                top_radius: None,
            })),
            Kind::Tube => Self::Tube(Box::new(TubeData {
                radius: track(1.),
                tube: None,
            })),
            Kind::Anchor => Self::Anchor,
            Kind::Mesh => Self::Mesh(None),
            Kind::Torus => Self::Torus(Box::new(TorusData {
                radius: track(60.),
                tube_radius: track(18.),
                segments: track(48.),
            })),
            Kind::Extrude => Self::Extrude(Box::new(ExtrudeData {
                depth: track(40.),
                bevel: track(0.),
            })),
            Kind::Lathe => Self::Lathe(Box::new(LatheData {
                segments: track(48.),
                sweep: track(std::f32::consts::TAU),
            })),
            Kind::Sweep => Self::Sweep(Box::new(sweep_loft::SweepData::new())),
            Kind::Loft => Self::Loft(Box::new(sweep_loft::LoftData::new())),
            Kind::Boolean => Self::Boolean,
            Kind::Light => Self::Light(Box::new(LightData {
                radius: track(200.),
                tracks: lighting::LocalLightTracks::new(),
            })),
        }
    }

    pub(super) const fn kind(&self) -> Kind {
        match self {
            Self::Space(_) => Kind::Space,
            Self::Group(_) => Kind::Group,
            Self::Box(_) => Kind::Box,
            Self::Sphere(_) => Kind::Sphere,
            Self::Plane(_) => Kind::Plane,
            Self::Line(_) => Kind::Line,
            Self::Arrow(_) => Kind::Arrow,
            Self::Curve(_) => Kind::Curve,
            Self::HeightField(_) => Kind::HeightField,
            Self::Cylinder(_) => Kind::Cylinder,
            Self::Tube(_) => Kind::Tube,
            Self::Anchor => Kind::Anchor,
            Self::Mesh(_) => Kind::Mesh,
            Self::Torus(_) => Kind::Torus,
            Self::Extrude(_) => Kind::Extrude,
            Self::Lathe(_) => Kind::Lathe,
            Self::Sweep(_) => Kind::Sweep,
            Self::Loft(_) => Kind::Loft,
            Self::Boolean => Kind::Boolean,
            Self::Light(_) => Kind::Light,
        }
    }

    pub(super) fn animated(&self) -> bool {
        match self {
            Self::Space(s) => {
                s.azimuth.keyframes.len() > 1
                    || s.pitch.keyframes.len() > 1
                    || s.inverse_distance.as_ref().is_some_and(|t| t.keyframes.len() > 1)
                    || s.look_at.as_ref().is_some_and(|t| t.keyframes.len() > 1)
                    || s.viewport_size.as_ref().is_some_and(|t| t.keyframes.len() > 1)
                    || s.light.as_ref().is_some_and(|t| t.keyframes.len() > 1)
                    || s.shadows.as_ref().is_some_and(|t| t.keyframes.len() > 1)
                    || s.visible.as_ref().is_some_and(|t| t.keyframes.len() > 1)
                    || s.shadow_bias.as_ref().is_some_and(|t| t.keyframes.len() > 1)
                    || s.fog.as_ref().is_some_and(|fog| fog.has_keyframes())
                    || s.dof.as_ref().is_some_and(|dof| dof.has_keyframes())
                    || s.npr.as_ref().is_some_and(|npr| npr.has_keyframes())
                    || s.section.as_ref().is_some_and(SectionTracks::animated)
            },
            Self::Group(g) => {
                g.scale.keyframes.len() > 1
                    || g.section.as_ref().is_some_and(SectionTracks::animated)
            },
            Self::Box(b) => b.dimensions.keyframes.len() > 1 || b.bevel.keyframes.len() > 1,
            Self::Sphere(r) => r.keyframes.len() > 1,
            Self::Plane(_) | Self::Anchor | Self::Mesh(_) | Self::Boolean => false,
            Self::Line(p) | Self::Arrow(p) | Self::Curve(p) => {
                p.as_deref().is_some_and(plot::ModelPath::animated)
            },
            Self::HeightField(s) => s.as_deref().is_some_and(surface::SurfacePlot::animated),
            Self::Cylinder(c) => {
                c.radius.keyframes.len() > 1
                    || c.height.keyframes.len() > 1
                    || c.top_radius.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            },
            Self::Tube(t) => {
                t.radius.keyframes.len() > 1 || t.tube.as_ref().is_some_and(tube::Tube::animated)
            },
            Self::Torus(t) => {
                t.radius.keyframes.len() > 1
                    || t.tube_radius.keyframes.len() > 1
                    || t.segments.keyframes.len() > 1
            },
            Self::Extrude(e) => e.depth.keyframes.len() > 1 || e.bevel.keyframes.len() > 1,
            Self::Lathe(l) => l.segments.keyframes.len() > 1 || l.sweep.keyframes.len() > 1,
            Self::Sweep(s) => s.animated(),
            Self::Loft(l) => l.animated(),
            Self::Light(l) => l.radius.keyframes.len() > 1 || l.tracks.has_keyframes(),
        }
    }

    pub(super) fn freeze(&mut self, t: u64) {
        match self {
            Self::Space(s) => {
                s.azimuth = track(s.azimuth.evaluate(t));
                s.pitch = track(s.pitch.evaluate(t));
                if let Some(d) = &mut s.inverse_distance {
                    *d = track(d.evaluate(t));
                }
                if let Some(la) = &mut s.look_at {
                    *la = track(la.evaluate(t));
                }
                if let Some(vs) = &mut s.viewport_size {
                    *vs = track(vs.evaluate(t));
                }
                if let Some(l) = &mut s.light {
                    *l = track(l.evaluate(t));
                }
                if let Some(sh) = &mut s.shadows {
                    *sh = track(sh.evaluate(t));
                }
                if let Some(v) = &mut s.visible {
                    *v = track(v.evaluate(t));
                }
                if let Some(sb) = &mut s.shadow_bias {
                    *sb = track(sb.evaluate(t));
                }
                if let Some(fog) = &mut s.fog {
                    fog.freeze(t);
                }
                if let Some(dof) = &mut s.dof {
                    dof.freeze(t);
                }
                if let Some(npr) = &mut s.npr {
                    npr.freeze(t);
                }
                if let Some(sec) = &mut s.section {
                    sec.freeze(t);
                }
            },
            Self::Group(g) => {
                g.scale = track(g.scale.evaluate(t));
                if let Some(sec) = &mut g.section {
                    sec.freeze(t);
                }
            },
            Self::Box(b) => {
                b.dimensions = track(b.dimensions.evaluate(t));
                b.bevel = track(b.bevel.evaluate(t));
            },
            Self::Sphere(r) => **r = track(r.evaluate(t)),
            Self::Plane(_) | Self::Anchor | Self::Mesh(_) | Self::Boolean => {},
            Self::Line(p) | Self::Arrow(p) | Self::Curve(p) => {
                if let Some(path) = p {
                    path.freeze(t);
                }
            },
            Self::HeightField(s) => {
                if let Some(surface) = s {
                    surface.freeze(t);
                }
            },
            Self::Cylinder(c) => {
                c.radius = track(c.radius.evaluate(t));
                c.height = track(c.height.evaluate(t));
                if let Some(tr) = &mut c.top_radius {
                    *tr = track(tr.evaluate(t));
                }
            },
            Self::Tube(tb) => {
                tb.radius = track(tb.radius.evaluate(t));
                if let Some(tube) = &mut tb.tube {
                    tube.freeze(t);
                }
            },
            Self::Torus(tr) => {
                tr.radius = track(tr.radius.evaluate(t));
                tr.tube_radius = track(tr.tube_radius.evaluate(t));
                tr.segments = track(tr.segments.evaluate(t));
            },
            Self::Extrude(e) => {
                e.depth = track(e.depth.evaluate(t));
                e.bevel = track(e.bevel.evaluate(t));
            },
            Self::Lathe(l) => {
                l.segments = track(l.segments.evaluate(t));
                l.sweep = track(l.sweep.evaluate(t));
            },
            Self::Sweep(s) => s.freeze(t),
            Self::Loft(l) => l.freeze(t),
            Self::Light(l) => {
                l.radius = track(l.radius.evaluate(t));
                l.tracks.freeze(t);
            },
        }
    }

    pub(super) fn latest(&self) -> Option<u64> {
        match self {
            Self::Space(s) => [
                s.azimuth.last_keyframe_time(),
                s.pitch.last_keyframe_time(),
                s.inverse_distance.as_ref().and_then(PropertyTrack::last_keyframe_time),
                s.look_at.as_ref().and_then(PropertyTrack::last_keyframe_time),
                s.viewport_size.as_ref().and_then(PropertyTrack::last_keyframe_time),
                s.light.as_ref().and_then(PropertyTrack::last_keyframe_time),
                s.shadows.as_ref().and_then(PropertyTrack::last_keyframe_time),
                s.visible.as_ref().and_then(PropertyTrack::last_keyframe_time),
                s.shadow_bias.as_ref().and_then(PropertyTrack::last_keyframe_time),
                s.fog.as_ref().and_then(lighting::FogTracks::latest),
                s.dof.as_ref().and_then(lighting::DofTracks::latest),
                s.npr.as_ref().and_then(lighting::NprTracks::latest),
                s.section.as_ref().and_then(SectionTracks::latest),
            ]
            .into_iter()
            .flatten()
            .max(),
            Self::Group(g) => [
                g.scale.last_keyframe_time(),
                g.section.as_ref().and_then(SectionTracks::latest),
            ]
            .into_iter()
            .flatten()
            .max(),
            Self::Box(b) => [
                b.dimensions.last_keyframe_time(),
                b.bevel.last_keyframe_time(),
            ]
            .into_iter()
            .flatten()
            .max(),
            Self::Sphere(r) => r.last_keyframe_time(),
            Self::Plane(_) | Self::Anchor | Self::Mesh(_) | Self::Boolean => None,
            Self::Line(p) | Self::Arrow(p) | Self::Curve(p) => {
                p.as_deref().and_then(plot::ModelPath::latest)
            },
            Self::HeightField(s) => s.as_deref().and_then(surface::SurfacePlot::latest),
            Self::Cylinder(c) => [
                c.radius.last_keyframe_time(),
                c.height.last_keyframe_time(),
                c.top_radius.as_ref().and_then(PropertyTrack::last_keyframe_time),
            ]
            .into_iter()
            .flatten()
            .max(),
            Self::Tube(t) => [
                t.radius.last_keyframe_time(),
                t.tube.as_ref().and_then(tube::Tube::latest),
            ]
            .into_iter()
            .flatten()
            .max(),
            Self::Torus(t) => [
                t.radius.last_keyframe_time(),
                t.tube_radius.last_keyframe_time(),
                t.segments.last_keyframe_time(),
            ]
            .into_iter()
            .flatten()
            .max(),
            Self::Extrude(e) => [e.depth.last_keyframe_time(), e.bevel.last_keyframe_time()]
                .into_iter()
                .flatten()
                .max(),
            Self::Lathe(l) => [
                l.segments.last_keyframe_time(),
                l.sweep.last_keyframe_time(),
            ]
            .into_iter()
            .flatten()
            .max(),
            Self::Sweep(s) => s.latest(),
            Self::Loft(l) => l.latest(),
            Self::Light(l) => {
                [l.radius.last_keyframe_time(), l.tracks.latest()].into_iter().flatten().max()
            },
        }
    }
}
