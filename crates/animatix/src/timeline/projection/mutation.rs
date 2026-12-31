//! Construction and property mutation for `ProjectedGeometry`.
use super::kind_data::KindData;
use super::lighting;
use super::props::ProjectionProp;
use super::{
    AUTH_METALLIC, AUTH_RIM, AUTH_ROUGHNESS, AnchorZ, DEFAULT_SHADOW_BIAS, Kind, MaterialTracks,
    ProjectedGeometry, SectionTracks, track, write, write_stepped,
};
use crate::timeline::{Easing, Value};

impl ProjectedGeometry {
    pub(super) fn new(kind: Kind) -> Self {
        Self {
            xyz: track([0.; 3]),
            offset: track([0.; 3]),
            angles: track([0.; 3]),
            material: None,
            anchor_z: AnchorZ::Center,
            anchor_port: None,
            at_target_label: None,
            orient: None,
            flat: false,
            data: KindData::new(kind),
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
        let kind = self.kind();
        let prop = ProjectionProp::parse(kind, n, &v).map_err(|err| err.into_set_error(n, kind))?;
        match prop {
            ProjectionProp::Xyz(a) => write(&mut self.xyz, a.map(|v| v as f32), start, end, e),
            ProjectionProp::Offset(a) => {
                write(&mut self.offset, a.map(|v| v as f32), start, end, e);
            },
            ProjectionProp::Rotate(a) => {
                write(&mut self.angles, a.map(|v| v as f32), start, end, e);
            },
            ProjectionProp::BoxSize(v) => {
                if let KindData::Box(b) = &mut self.data {
                    write(&mut b.dimensions, v, start, end, e);
                }
            },
            ProjectionProp::ViewportSize(a) => {
                if let Some(space) = self.space_mut() {
                    let v = a.map(|x| x as f32);
                    if let Some(size) = space.viewport_size.as_mut() {
                        write(size, v, start, end, e);
                    } else {
                        let mut size = track(v);
                        if end > 0 {
                            write(&mut size, v, start, end, e);
                        }
                        space.viewport_size = Some(size);
                    }
                }
            },
            ProjectionProp::Radius(r) => {
                if let Some(radius) = self.radius_track_mut() {
                    write(radius, r, start, end, e);
                }
            },
            ProjectionProp::Height(h) => {
                if let KindData::Cylinder(c) = &mut self.data {
                    write(&mut c.height, h, start, end, e);
                }
            },
            ProjectionProp::TopRadius(r) => {
                if let KindData::Cylinder(c) = &mut self.data {
                    let seed = c.radius.evaluate(start);
                    let top_radius = c.top_radius.get_or_insert_with(|| track(seed));
                    write(top_radius, r, start, end, e);
                }
            },
            ProjectionProp::TubeRadius(r) => {
                if let KindData::Torus(t) = &mut self.data {
                    write(&mut t.tube_radius, r, start, end, e);
                }
            },
            ProjectionProp::Segments(s) => match &mut self.data {
                KindData::Torus(t) => write(&mut t.segments, s, start, end, e),
                KindData::Lathe(l) => write(&mut l.segments, s, start, end, e),
                KindData::Sweep(sw) => write(&mut sw.segments, s, start, end, e),
                KindData::Loft(lf) => write(&mut lf.segments, s, start, end, e),
                _ => {},
            },
            ProjectionProp::Twist(rad) => {
                if let KindData::Sweep(sw) = &mut self.data {
                    write(&mut sw.twist, rad, start, end, e);
                }
            },
            ProjectionProp::Depth(d) => {
                if let KindData::Extrude(ex) = &mut self.data {
                    write(&mut ex.depth, d, start, end, e);
                }
            },
            ProjectionProp::Bevel(b) => match &mut self.data {
                KindData::Box(bx) => write(&mut bx.bevel, b, start, end, e),
                KindData::Extrude(ex) => write(&mut ex.bevel, b, start, end, e),
                _ => {},
            },
            ProjectionProp::Sweep(rad) => {
                if let KindData::Lathe(l) = &mut self.data {
                    write(&mut l.sweep, rad, start, end, e);
                }
            },
            ProjectionProp::View {
                mut view,
                inverse,
                preset,
            } => {
                if let Some(space) = self.space_mut() {
                    if preset {
                        let prev = space.azimuth.evaluate(start);
                        let d = (view[0] - prev).rem_euclid(std::f32::consts::TAU);
                        view[0] = prev
                            + if d > std::f32::consts::PI {
                                d - std::f32::consts::TAU
                            } else {
                                d
                            };
                    }
                    write(&mut space.azimuth, view[0], start, end, e);
                    write(&mut space.pitch, view[1], start, end, e);
                    if inverse > 0. || space.inverse_distance.is_some() {
                        let distance = space.inverse_distance.get_or_insert_with(|| track(0.));
                        write(distance, inverse, start, end, e);
                    }
                }
            },
            ProjectionProp::ViewAzimuth(a) => {
                if let Some(space) = self.space_mut() {
                    write(&mut space.azimuth, a, start, end, e);
                }
            },
            ProjectionProp::ViewPitch(p) => {
                if let Some(space) = self.space_mut() {
                    write(&mut space.pitch, p, start, end, e);
                }
            },
            ProjectionProp::ViewDistance(inverse) => {
                if let Some(space) = self.space_mut() {
                    let distance = space.inverse_distance.get_or_insert_with(|| track(0.));
                    write(distance, inverse, start, end, e);
                }
            },
            ProjectionProp::LookAt(a) => {
                if let Some(space) = self.space_mut() {
                    let look_at = space.look_at.get_or_insert_with(|| track([0.; 3]));
                    write(look_at, a.map(|x| x as f32), start, end, e);
                }
            },
            ProjectionProp::LightDir(dir) => {
                let fallback = self.fallback_light_dir();
                if let Some(space) = self.space_mut() {
                    let light = space.light.get_or_insert_with(|| track(fallback));
                    write(light, dir.map(|v| v as f32), start, end, e);
                }
            },
            ProjectionProp::Lighting(preset) => {
                if let Some(space) = self.space_mut() {
                    space.lighting = preset as u8;
                    space.lighting_explicit = true;
                }
            },
            ProjectionProp::SectionNormal(normal) => {
                if let Some(slot) = self.section_slot_mut() {
                    let unit_normal = normal.map(|v| v as f32);
                    if let Some(section) = slot.as_mut() {
                        write(&mut section.normal, unit_normal, start, end, e);
                    } else {
                        let mut normal = track(unit_normal);
                        if end > 0 {
                            write(&mut normal, unit_normal, start, end, e);
                        }
                        *slot = Some(SectionTracks {
                            normal,
                            offset: track(0.),
                            cap_color: track([0.0; 4]),
                            hatch: track(false),
                        });
                    }
                }
            },
            ProjectionProp::SectionOffset(offset) => {
                let section = self
                    .section_slot_mut()
                    .and_then(Option::as_mut)
                    .ok_or("section_offset requires section_normal")?;
                write(&mut section.offset, offset, start, end, e);
            },
            ProjectionProp::SectionCapColor(color) => {
                let section = self
                    .section_slot_mut()
                    .and_then(Option::as_mut)
                    .ok_or("section_cap_color requires section_normal")?;
                write(&mut section.cap_color, color, start, end, e);
            },
            ProjectionProp::SectionHatch(hatch) => {
                let section = self
                    .section_slot_mut()
                    .and_then(Option::as_mut)
                    .ok_or("section_hatch requires section_normal")?;
                write_stepped(&mut section.hatch, hatch, start, end);
            },
            ProjectionProp::FlatShade(f) => self.flat = f,
            ProjectionProp::AnchorZ(az) => {
                self.anchor_z = az;
                self.anchor_port = None;
            },
            ProjectionProp::AnchorPort(port) => {
                self.anchor_port = Some(port.to_string());
                self.anchor_z = AnchorZ::Center;
            },
            ProjectionProp::Orient(b) => self.orient = Some(b),
            ProjectionProp::Scale(s) => {
                if let KindData::Group(g) = &mut self.data {
                    write(&mut g.scale, s, start, end, e);
                }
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
                if let KindData::Sweep(sw) = &mut self.data {
                    write(&mut sw.taper, v, start, end, e);
                } else {
                    let mat = self.material.get_or_insert_with(|| Box::new(MaterialTracks::new()));
                    write(&mut mat.taper, v, start, end, e);
                }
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
            ProjectionProp::Mount(s) => {
                if let KindData::Plane(p) = &mut self.data {
                    p.mount = s.to_string();
                }
            },
            ProjectionProp::DoubleSided(b) => {
                if let KindData::Plane(p) = &mut self.data {
                    p.double_sided = b;
                }
            },
            ProjectionProp::ClipViewport(b) => {
                if let Some(space) = self.space_mut() {
                    space.clip_viewport = b;
                }
            },
            ProjectionProp::Shadows(b) => {
                if let Some(space) = self.space_mut() {
                    let shadows = space.shadows.get_or_insert_with(|| track(true));
                    write_stepped(shadows, b, start, end);
                }
            },
            ProjectionProp::Visible(b) => {
                if let Some(space) = self.space_mut() {
                    let visible = space.visible.get_or_insert_with(|| track(true));
                    write_stepped(visible, b, start, end);
                }
            },
            ProjectionProp::ShadowBias(b) => {
                if let Some(space) = self.space_mut() {
                    let bias = space.shadow_bias.get_or_insert_with(|| track(DEFAULT_SHADOW_BIAS));
                    write(bias, b, start, end, e);
                }
            },
            ProjectionProp::FogColor(c) => {
                if let Some(space) = self.space_mut() {
                    let fog = space.fog.get_or_insert_with(lighting::FogTracks::new);
                    write(&mut fog.color, c, start, end, e);
                }
            },
            ProjectionProp::FogDensity(d) => {
                if let Some(space) = self.space_mut() {
                    let fog = space.fog.get_or_insert_with(lighting::FogTracks::new);
                    write(&mut fog.density, d, start, end, e);
                }
            },
            ProjectionProp::FogNear(n) => {
                if let Some(space) = self.space_mut() {
                    let fog = space.fog.get_or_insert_with(lighting::FogTracks::new);
                    write(&mut fog.near, n, start, end, e);
                }
            },
            ProjectionProp::FogFar(f) => {
                if let Some(space) = self.space_mut() {
                    let fog = space.fog.get_or_insert_with(lighting::FogTracks::new);
                    write(&mut fog.far, f, start, end, e);
                }
            },
            ProjectionProp::DofBlur(b) => {
                if let Some(space) = self.space_mut() {
                    let dof = space.dof.get_or_insert_with(lighting::DofTracks::new);
                    write(&mut dof.blur, b, start, end, e);
                }
            },
            ProjectionProp::DofFocus(f) => {
                if let Some(space) = self.space_mut() {
                    let dof = space.dof.get_or_insert_with(lighting::DofTracks::new);
                    write(&mut dof.focus, f, start, end, e);
                }
            },
            ProjectionProp::DofRange(r) => {
                if let Some(space) = self.space_mut() {
                    let dof = space.dof.get_or_insert_with(lighting::DofTracks::new);
                    write(&mut dof.range, r, start, end, e);
                }
            },
            ProjectionProp::SilhouetteStroke(c) => {
                if let Some(space) = self.space_mut() {
                    let npr = space.npr.get_or_insert_with(lighting::NprTracks::new);
                    write(&mut npr.stroke, c, start, end, e);
                }
            },
            ProjectionProp::SilhouetteWidth(w) => {
                if let Some(space) = self.space_mut() {
                    let npr = space.npr.get_or_insert_with(lighting::NprTracks::new);
                    write(&mut npr.width, w, start, end, e);
                }
            },
            ProjectionProp::Crease(rad) => {
                if let Some(space) = self.space_mut() {
                    let npr = space.npr.get_or_insert_with(lighting::NprTracks::new);
                    write(&mut npr.crease, rad, start, end, e);
                }
            },
            ProjectionProp::SpotDir(d) => {
                if let KindData::Light(l) = &mut self.data {
                    write(&mut l.tracks.direction, d, start, end, e);
                }
            },
            ProjectionProp::Cone(c) => {
                if let KindData::Light(l) = &mut self.data {
                    write(&mut l.tracks.cone, c, start, end, e);
                }
            },
            ProjectionProp::Penumbra(p) => {
                if let KindData::Light(l) = &mut self.data {
                    write(&mut l.tracks.penumbra, p, start, end, e);
                }
            },
            ProjectionProp::Intensity(i) => {
                if let KindData::Light(l) = &mut self.data {
                    write(&mut l.tracks.intensity, i, start, end, e);
                }
            },
            _ => unreachable!("only material and lighting props routed here"),
        }
    }
}
