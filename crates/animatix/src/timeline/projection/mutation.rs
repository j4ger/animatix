//! Construction and property mutation for `ProjectedGeometry`.
use super::lighting;
use super::props::ProjectionProp;
use super::view::ISO;
use super::{
    AUTH_METALLIC, AUTH_RIM, AUTH_ROUGHNESS, AnchorZ, DEFAULT_SHADOW_BIAS, Kind, MaterialTracks,
    PointLightTracks, ProjectedGeometry, SectionTracks, track, write, write_stepped,
};
use crate::timeline::{Easing, Value};

impl ProjectedGeometry {
    pub(super) fn new(kind: Kind) -> Self {
        Self {
            kind,
            path: None,
            surface: None,
            tube: None,
            xyz: track([0.; 3]),
            angles: track([0.; 3]),
            dimensions: track([1.; 3]),
            radius: track(if kind == Kind::Torus {
                60.
            } else if kind == Kind::PointLight {
                200.
            } else {
                1.
            }),
            height: (kind == Kind::Cylinder).then(|| Box::new(track(1.))),
            top_radius: None,
            tube_radius: (kind == Kind::Torus).then(|| Box::new(track(18.))),
            segments: matches!(kind, Kind::Torus | Kind::Lathe).then(|| Box::new(track(48.))),
            depth: (kind == Kind::Extrude).then(|| Box::new(track(40.))),
            bevel: matches!(kind, Kind::Extrude | Kind::Box).then(|| Box::new(track(0.))),
            sweep_deg: (kind == Kind::Lathe).then(|| Box::new(track(360.))),
            mesh: None,
            azimuth_deg: track(ISO[0]),
            pitch_deg: track(ISO[1]),
            inverse_distance: None,
            look_at: None,
            viewport_size: None,
            clip_viewport: false,
            shadows: None,
            shadow_bias: None,
            point_lights: None,
            fog: None,
            dof: None,
            local_light: None,
            mount: "top".into(),
            double_sided: true,
            flat: false,
            anchor_z: AnchorZ::Center,
            scale: (kind == Kind::Group).then(|| Box::new(track(1.))),
            light: None,
            lighting: 0,
            section: None,
            material: None,
            visible: None,
            lighting_explicit: false,
            space_source: None,
        }
    }
    pub(super) fn set(
        &mut self,
        n: &str,
        v: Value,
        start: u64,
        end: u64,
        e: Easing,
    ) -> Result<(), String> {
        let prop = ProjectionProp::parse(self.kind, n, &v)
            .map_err(|err| err.into_set_error(n, self.kind))?;
        match prop {
            ProjectionProp::Xyz(a) => write(&mut self.xyz, a.map(|v| v as f32), start, end, e),
            ProjectionProp::RotateDeg(a) => {
                write(&mut self.angles, a.map(|v| v as f32), start, end, e);
            },
            ProjectionProp::BoxSize(v) => write(&mut self.dimensions, v, start, end, e),
            ProjectionProp::ViewportSize(a) => {
                let v = a.map(|x| x as f32);
                if let Some(size) = self.viewport_size.as_mut() {
                    write(size, v, start, end, e);
                } else {
                    let mut size = track(v);
                    if end > 0 {
                        write(&mut size, v, start, end, e);
                    }
                    self.viewport_size = Some(Box::new(size));
                }
            },
            ProjectionProp::Radius(r) => write(&mut self.radius, r, start, end, e),
            ProjectionProp::Height(h) => {
                let height = self.height.get_or_insert_with(|| Box::new(track(1.)));
                write(height.as_mut(), h, start, end, e);
            },
            ProjectionProp::TopRadius(r) => {
                let top_radius = self
                    .top_radius
                    .get_or_insert_with(|| Box::new(track(self.radius.evaluate(start))));
                write(top_radius.as_mut(), r, start, end, e);
            },
            ProjectionProp::TubeRadius(r) => {
                let tube_radius = self.tube_radius.get_or_insert_with(|| Box::new(track(18.)));
                write(tube_radius.as_mut(), r, start, end, e);
            },
            ProjectionProp::Segments(s) => {
                let segments = self.segments.get_or_insert_with(|| Box::new(track(48.)));
                write(segments.as_mut(), s, start, end, e);
            },
            ProjectionProp::Depth(d) => {
                let depth = self.depth.get_or_insert_with(|| Box::new(track(40.)));
                write(depth.as_mut(), d, start, end, e);
            },
            ProjectionProp::Bevel(b) => {
                let bevel = self.bevel.get_or_insert_with(|| Box::new(track(0.)));
                write(bevel.as_mut(), b, start, end, e);
            },
            ProjectionProp::SweepDeg(deg) => {
                let sweep_deg = self.sweep_deg.get_or_insert_with(|| Box::new(track(360.)));
                write(sweep_deg.as_mut(), deg, start, end, e);
            },
            ProjectionProp::View {
                mut view,
                inverse,
                preset,
            } => {
                if preset {
                    let prev = self.azimuth_deg.evaluate(start);
                    let d = (view[0] - prev).rem_euclid(360.);
                    view[0] = prev + if d > 180. { d - 360. } else { d };
                }
                write(&mut self.azimuth_deg, view[0], start, end, e);
                write(&mut self.pitch_deg, view[1], start, end, e);
                if inverse > 0. || self.inverse_distance.is_some() {
                    let distance = self.inverse_distance.get_or_insert_with(|| Box::new(track(0.)));
                    write(distance, inverse, start, end, e);
                }
            },
            ProjectionProp::ViewAzimuthDeg(a) => write(&mut self.azimuth_deg, a, start, end, e),
            ProjectionProp::ViewPitchDeg(p) => write(&mut self.pitch_deg, p, start, end, e),
            ProjectionProp::ViewDistance(inverse) => {
                let distance = self.inverse_distance.get_or_insert_with(|| Box::new(track(0.)));
                write(distance, inverse, start, end, e);
            },
            ProjectionProp::LookAt(a) => {
                let look_at = self.look_at.get_or_insert_with(|| Box::new(track([0.; 3])));
                write(look_at, a.map(|x| x as f32), start, end, e);
            },
            ProjectionProp::LightDir(dir) => {
                let fallback = self.fallback_light_dir();
                let light = self.light.get_or_insert_with(|| Box::new(track(fallback)));
                write(light, dir.map(|v| v as f32), start, end, e);
            },
            ProjectionProp::Lighting(preset) => {
                self.lighting = preset as u8;
                self.lighting_explicit = true;
            },
            ProjectionProp::SectionNormal(normal) => {
                let unit_normal = normal.map(|v| v as f32);
                if let Some(section) = self.section.as_mut() {
                    write(&mut section.normal, unit_normal, start, end, e);
                } else {
                    let mut normal = track(unit_normal);
                    if end > 0 {
                        write(&mut normal, unit_normal, start, end, e);
                    }
                    self.section = Some(Box::new(SectionTracks {
                        normal,
                        offset: track(0.),
                        cap_color: track([0.0; 4]),
                        hatch: track(false),
                    }));
                }
            },
            ProjectionProp::SectionOffset(offset) => {
                let section =
                    self.section.as_mut().ok_or("section_offset requires section_normal")?;
                write(&mut section.offset, offset, start, end, e);
            },
            ProjectionProp::SectionCapColor(color) => {
                let section =
                    self.section.as_mut().ok_or("section_cap_color requires section_normal")?;
                write(&mut section.cap_color, color, start, end, e);
            },
            ProjectionProp::SectionHatch(hatch) => {
                let section =
                    self.section.as_mut().ok_or("section_hatch requires section_normal")?;
                write_stepped(&mut section.hatch, hatch, start, end);
            },
            ProjectionProp::FlatShade(f) => self.flat = f,
            ProjectionProp::AnchorZ(az) => self.anchor_z = az,
            ProjectionProp::Scale(s) => {
                let scale = self.scale.get_or_insert_with(|| Box::new(track(1.)));
                write(scale.as_mut(), s, start, end, e);
            },
            other => self.set_material_or_lighting(other, start, end, e),
        }
        Ok(())
    }

    fn set_material_or_lighting(
        &mut self,
        prop: ProjectionProp<'_>,
        start: u64,
        end: u64,
        e: Easing,
    ) {
        match prop {
            ProjectionProp::Metallic(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                mat.authored |= AUTH_METALLIC;
                write(&mut mat.metallic, v, start, end, e);
            },
            ProjectionProp::Roughness(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                mat.authored |= AUTH_ROUGHNESS;
                write(&mut mat.roughness, v, start, end, e);
            },
            ProjectionProp::Rim(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                mat.authored |= AUTH_RIM;
                write(&mut mat.rim, v, start, end, e);
            },
            ProjectionProp::Emissive(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                write(&mut mat.emissive, v, start, end, e);
            },
            ProjectionProp::PatternPhase(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                write(&mut mat.pattern_phase, v, start, end, e);
            },
            ProjectionProp::PatternSpeed(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                write(&mut mat.pattern_speed, v, start, end, e);
            },
            ProjectionProp::Taper(v) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                write(&mut mat.taper, v, start, end, e);
            },
            ProjectionProp::SurfacePattern(pat) => {
                let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                if start == 0 && mat.pattern_keys.is_empty() {
                    mat.pattern = pat as u8;
                }
                if let Some(existing) = mat.pattern_keys.iter_mut().find(|(k, _)| *k == start) {
                    existing.1 = pat as u8;
                } else {
                    mat.pattern_keys.push((start, pat as u8));
                    mat.pattern_keys.sort_by_key(|(k, _)| *k);
                }
            },
            ProjectionProp::Mount(s) => self.mount = s.to_string(),
            ProjectionProp::DoubleSided(b) => self.double_sided = b,
            ProjectionProp::ClipViewport(b) => self.clip_viewport = b,
            ProjectionProp::Shadows(b) => {
                let shadows = self.shadows.get_or_insert_with(|| Box::new(track(true)));
                write_stepped(shadows, b, start, end);
            },
            ProjectionProp::Visible(b) => {
                let visible = self.visible.get_or_insert_with(|| Box::new(track(true)));
                write_stepped(visible, b, start, end);
            },
            ProjectionProp::ShadowBias(b) => {
                let bias =
                    self.shadow_bias.get_or_insert_with(|| Box::new(track(DEFAULT_SHADOW_BIAS)));
                write(bias, b, start, end, e);
            },
            ProjectionProp::PointLightPos(idx, p) => {
                let lights = self.point_lights.get_or_insert_with(|| {
                    Box::new([PointLightTracks::new(), PointLightTracks::new()])
                });
                write(&mut lights[idx].position, p, start, end, e);
            },
            ProjectionProp::PointLightColor(idx, c) => {
                let lights = self.point_lights.get_or_insert_with(|| {
                    Box::new([PointLightTracks::new(), PointLightTracks::new()])
                });
                write(&mut lights[idx].color, c, start, end, e);
            },
            ProjectionProp::PointLightRadius(idx, r) => {
                let lights = self.point_lights.get_or_insert_with(|| {
                    Box::new([PointLightTracks::new(), PointLightTracks::new()])
                });
                write(&mut lights[idx].radius, r, start, end, e);
            },
            ProjectionProp::PointLightIntensity(idx, i) => {
                let lights = self.point_lights.get_or_insert_with(|| {
                    Box::new([PointLightTracks::new(), PointLightTracks::new()])
                });
                write(&mut lights[idx].intensity, i, start, end, e);
            },
            ProjectionProp::FogColor(c) => {
                let fog = self.fog.get_or_insert_with(|| Box::new(lighting::FogTracks::new()));
                write(&mut fog.color, c, start, end, e);
            },
            ProjectionProp::FogDensity(d) => {
                let fog = self.fog.get_or_insert_with(|| Box::new(lighting::FogTracks::new()));
                write(&mut fog.density, d, start, end, e);
            },
            ProjectionProp::FogNear(n) => {
                let fog = self.fog.get_or_insert_with(|| Box::new(lighting::FogTracks::new()));
                write(&mut fog.near, n, start, end, e);
            },
            ProjectionProp::FogFar(f) => {
                let fog = self.fog.get_or_insert_with(|| Box::new(lighting::FogTracks::new()));
                write(&mut fog.far, f, start, end, e);
            },
            ProjectionProp::DofBlur(b) => {
                let dof = self.dof.get_or_insert_with(|| Box::new(lighting::DofTracks::new()));
                write(&mut dof.blur, b, start, end, e);
            },
            ProjectionProp::DofFocus(f) => {
                let dof = self.dof.get_or_insert_with(|| Box::new(lighting::DofTracks::new()));
                write(&mut dof.focus, f, start, end, e);
            },
            ProjectionProp::DofRange(r) => {
                let dof = self.dof.get_or_insert_with(|| Box::new(lighting::DofTracks::new()));
                write(&mut dof.range, r, start, end, e);
            },
            ProjectionProp::SpotDir(d) => {
                let ll = self
                    .local_light
                    .get_or_insert_with(|| Box::new(lighting::LocalLightTracks::new(false)));
                write(&mut ll.direction, d, start, end, e);
            },
            ProjectionProp::ConeDeg(c) => {
                let ll = self
                    .local_light
                    .get_or_insert_with(|| Box::new(lighting::LocalLightTracks::new(false)));
                write(&mut ll.cone_deg, c, start, end, e);
            },
            ProjectionProp::Penumbra(p) => {
                let ll = self
                    .local_light
                    .get_or_insert_with(|| Box::new(lighting::LocalLightTracks::new(false)));
                write(&mut ll.penumbra, p, start, end, e);
            },
            ProjectionProp::Intensity(i) => {
                let ll = self
                    .local_light
                    .get_or_insert_with(|| Box::new(lighting::LocalLightTracks::new(false)));
                write(&mut ll.intensity, i, start, end, e);
            },
            _ => unreachable!("only material and lighting props routed here"),
        }
    }
}
