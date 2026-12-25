//! Procedural 3D mesh generation and content-hash LRU caching for P1 solids:
//! tapered `Cylinder` (cone / frustum), `Torus`, `Extrude`, and `Lathe`.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use kurbo::{Affine, BezPath, PathEl};

use crate::scene::geom_kernel::{
    Affine3, BooleanMeshCache, CsgOperand, mesh_beveled_box, mesh_box, mesh_cylinder, mesh_extrude,
    mesh_lathe, mesh_sphere, mesh_torus,
};
use crate::scene::{SpatialMaterial, SpatialMesh};
use crate::timeline::{EntityId, SceneDimensions, Timeline};

use super::math::{Camera, Pose};
use super::{Kind, ModelSample, ProjectedGeometry};

const PROCEDURAL_CACHE_CAPACITY: usize = 128;
const PROFILE_FLATTEN_TOL: f64 = 0.25;
const TAPERED_CYLINDER_SEGMENTS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ProceduralMeshKey {
    Box {
        dx: u64,
        dy: u64,
        dz: u64,
    },
    BeveledBox {
        dx: u64,
        dy: u64,
        dz: u64,
        bevel: u64,
    },
    Sphere {
        radius: u64,
        lon_segs: usize,
        lat_segs: usize,
    },
    TaperedCylinder {
        bottom_radius: u64,
        top_radius: u64,
        height: u64,
        segs: usize,
    },
    Torus {
        major_radius: u64,
        minor_radius: u64,
        major_segs: usize,
        minor_segs: usize,
    },
    Extrude {
        path_hash: u64,
        path_len: usize,
        depth: u64,
        bevel: u64,
    },
    Lathe {
        path_hash: u64,
        path_len: usize,
        sweep_deg: u64,
        segs: usize,
    },
}

struct ProceduralMeshCache {
    entries: HashMap<ProceduralMeshKey, (Arc<SpatialMesh>, u64)>,
    clock: u64,
}

impl ProceduralMeshCache {
    fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(PROCEDURAL_CACHE_CAPACITY),
            clock: 0,
        }
    }

    fn get(&mut self, key: &ProceduralMeshKey) -> Option<Arc<SpatialMesh>> {
        let (mesh, stamp) = self.entries.get_mut(key)?;
        let hit = Arc::clone(mesh);
        self.clock = self.clock.wrapping_add(1);
        *stamp = self.clock;
        Some(hit)
    }

    fn insert(&mut self, key: ProceduralMeshKey, mesh: Arc<SpatialMesh>) {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = (mesh, stamp);
            return;
        }
        while self.entries.len() >= PROCEDURAL_CACHE_CAPACITY {
            let oldest = self.entries.iter().min_by_key(|(_, (_, s))| *s).map(|(k, _)| *k);
            if let Some(oldest_key) = oldest {
                self.entries.remove(&oldest_key);
            } else {
                break;
            }
        }
        self.entries.insert(key, (mesh, stamp));
    }
}

fn cache() -> &'static Mutex<ProceduralMeshCache> {
    static CACHE: OnceLock<Mutex<ProceduralMeshCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ProceduralMeshCache::new()))
}

fn get_or_build(key: ProceduralMeshKey, build: impl FnOnce() -> SpatialMesh) -> Arc<SpatialMesh> {
    if let Ok(mut guard) = cache().lock()
        && let Some(hit) = guard.get(&key)
    {
        return hit;
    }
    let mesh = Arc::new(build());
    if let Ok(mut guard) = cache().lock() {
        guard.insert(key, Arc::clone(&mesh));
    }
    mesh
}

#[inline]
fn canonical_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

fn hash_bezpath(path: &BezPath) -> (u64, usize) {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let elems = path.elements();
    elems.len().hash(&mut hasher);
    for el in elems {
        match *el {
            PathEl::MoveTo(p) => {
                0u8.hash(&mut hasher);
                canonical_bits(p.x).hash(&mut hasher);
                canonical_bits(p.y).hash(&mut hasher);
            },
            PathEl::LineTo(p) => {
                1u8.hash(&mut hasher);
                canonical_bits(p.x).hash(&mut hasher);
                canonical_bits(p.y).hash(&mut hasher);
            },
            PathEl::QuadTo(p1, p2) => {
                2u8.hash(&mut hasher);
                canonical_bits(p1.x).hash(&mut hasher);
                canonical_bits(p1.y).hash(&mut hasher);
                canonical_bits(p2.x).hash(&mut hasher);
                canonical_bits(p2.y).hash(&mut hasher);
            },
            PathEl::CurveTo(p1, p2, p3) => {
                3u8.hash(&mut hasher);
                canonical_bits(p1.x).hash(&mut hasher);
                canonical_bits(p1.y).hash(&mut hasher);
                canonical_bits(p2.x).hash(&mut hasher);
                canonical_bits(p2.y).hash(&mut hasher);
                canonical_bits(p3.x).hash(&mut hasher);
                canonical_bits(p3.y).hash(&mut hasher);
            },
            PathEl::ClosePath => {
                4u8.hash(&mut hasher);
            },
        }
    }
    (hasher.finish(), elems.len())
}

pub(super) fn cached_beveled_box_mesh(size: [f64; 3], bevel: f64) -> Arc<SpatialMesh> {
    let key = ProceduralMeshKey::BeveledBox {
        dx: canonical_bits(size[0]),
        dy: canonical_bits(size[1]),
        dz: canonical_bits(size[2]),
        bevel: canonical_bits(bevel),
    };
    get_or_build(key, || mesh_beveled_box(size, bevel))
}

pub(super) fn cached_tapered_cylinder_mesh(
    bottom_radius: f64,
    top_radius: f64,
    height: f64,
) -> Arc<SpatialMesh> {
    let key = ProceduralMeshKey::TaperedCylinder {
        bottom_radius: canonical_bits(bottom_radius),
        top_radius: canonical_bits(top_radius),
        height: canonical_bits(height),
        segs: TAPERED_CYLINDER_SEGMENTS,
    };
    get_or_build(key, || {
        mesh_cylinder(bottom_radius, top_radius, height, TAPERED_CYLINDER_SEGMENTS)
    })
}

pub(super) fn cached_torus_mesh(
    major_radius: f64,
    minor_radius: f64,
    segments: usize,
) -> Arc<SpatialMesh> {
    let major_segs = segments.clamp(3, 256);
    let minor_segs = (major_segs / 2).clamp(12, 128);
    let key = ProceduralMeshKey::Torus {
        major_radius: canonical_bits(major_radius),
        minor_radius: canonical_bits(minor_radius),
        major_segs,
        minor_segs,
    };
    get_or_build(key, || mesh_torus(major_radius, minor_radius, major_segs, minor_segs))
}

pub(super) fn cached_extrude_mesh(profile: &BezPath, depth: f64, bevel: f64) -> Arc<SpatialMesh> {
    let (path_hash, path_len) = hash_bezpath(profile);
    let key = ProceduralMeshKey::Extrude {
        path_hash,
        path_len,
        depth: canonical_bits(depth),
        bevel: canonical_bits(bevel),
    };
    get_or_build(key, || mesh_extrude(profile, depth, bevel, PROFILE_FLATTEN_TOL))
}

pub(super) fn cached_lathe_mesh(
    profile: &BezPath,
    sweep_deg: f64,
    segments: usize,
) -> Arc<SpatialMesh> {
    let segs = segments.clamp(3, 256);
    let (path_hash, path_len) = hash_bezpath(profile);
    let key = ProceduralMeshKey::Lathe {
        path_hash,
        path_len,
        sweep_deg: canonical_bits(sweep_deg),
        segs,
    };
    get_or_build(key, || mesh_lathe(profile, sweep_deg, segs, PROFILE_FLATTEN_TOL))
}

impl Timeline {
    /// Collect all visible 2D child shapes under a 3D profile container (`Extrude` or `Lathe`)
    /// into a single `kurbo::BezPath` with each child's local 2D transform applied.
    pub(super) fn collect_2d_profile_path(
        &self,
        parent_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> BezPath {
        let mut combined = BezPath::new();
        self.collect_2d_profile_children(
            parent_id,
            Affine::IDENTITY,
            time_ms,
            scene_dimensions,
            overrides,
            &mut combined,
        );
        combined
    }

    fn collect_2d_profile_children(
        &self,
        parent_id: EntityId,
        parent_affine: Affine,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        out: &mut BezPath,
    ) {
        for &child_id in &self.world.hierarchy(parent_id).children {
            if !self.world.exists(child_id)
                || time_ms < self.world.first_seen(child_id)
                || !self.world.meta(child_id).visible
            {
                continue;
            }
            let node = self.evaluate_node_transform(
                child_id,
                time_ms,
                1.0,
                Affine::IDENTITY,
                scene_dimensions,
                None,
                overrides,
            );
            let child_affine = parent_affine * node.local_transform;
            if let Some(mut path) =
                self.local_clip_path(child_id, time_ms, scene_dimensions, overrides)
            {
                path.apply_affine(child_affine);
                out.extend(path.elements().iter().copied());
            } else if self.world.actor_type(child_id) == "Group" {
                self.collect_2d_profile_children(
                    child_id,
                    child_affine,
                    time_ms,
                    scene_dimensions,
                    overrides,
                    out,
                );
            }
        }
    }

    /// Generate (or retrieve from the content-hash LRU cache) a procedural `Arc<SpatialMesh>`
    /// for tapered `Cylinder`, `Torus`, `Extrude`, or `Lathe`.
    pub(super) fn procedural_mesh_for(
        &self,
        id: EntityId,
        g: &ProjectedGeometry,
        sample: ModelSample,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<Arc<SpatialMesh>> {
        match g.kind {
            Kind::Cylinder if sample.cylinder_is_tapered() => {
                let top_radius = sample.top_radius.unwrap_or(sample.radius);
                Some(cached_tapered_cylinder_mesh(
                    f64::from(sample.radius),
                    f64::from(top_radius),
                    f64::from(sample.height),
                ))
            },
            Kind::Torus => Some(cached_torus_mesh(
                f64::from(sample.radius),
                f64::from(sample.tube_radius),
                sample.segments.round().max(3.0) as usize,
            )),
            Kind::Extrude => {
                let profile =
                    self.collect_2d_profile_path(id, time_ms, scene_dimensions, overrides);
                Some(cached_extrude_mesh(
                    &profile,
                    f64::from(sample.depth),
                    f64::from(sample.bevel),
                ))
            },
            Kind::Lathe => {
                let profile =
                    self.collect_2d_profile_path(id, time_ms, scene_dimensions, overrides);
                Some(cached_lathe_mesh(
                    &profile,
                    f64::from(sample.sweep_deg),
                    sample.segments.round().max(3.0) as usize,
                ))
            },
            _ => None,
        }
    }
}

const BOOLEAN_SPHERE_LON_SEGS: usize = 32;
const BOOLEAN_SPHERE_LAT_SEGS: usize = 16;

pub(super) fn cached_box_mesh(dimensions: [f32; 3]) -> Arc<SpatialMesh> {
    let dims = dimensions.map(f64::from);
    let key = ProceduralMeshKey::Box {
        dx: canonical_bits(dims[0]),
        dy: canonical_bits(dims[1]),
        dz: canonical_bits(dims[2]),
    };
    get_or_build(key, || mesh_box(dims))
}

pub(super) fn cached_sphere_mesh(radius: f32) -> Arc<SpatialMesh> {
    let r = f64::from(radius);
    let key = ProceduralMeshKey::Sphere {
        radius: canonical_bits(r),
        lon_segs: BOOLEAN_SPHERE_LON_SEGS,
        lat_segs: BOOLEAN_SPHERE_LAT_SEGS,
    };
    get_or_build(key, || mesh_sphere(r, BOOLEAN_SPHERE_LON_SEGS, BOOLEAN_SPHERE_LAT_SEGS))
}

pub(super) fn boolean_mesh_cache() -> &'static BooleanMeshCache {
    static CACHE: OnceLock<BooleanMeshCache> = OnceLock::new();
    CACHE.get_or_init(|| BooleanMeshCache::new(128))
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BooleanOperandStyle {
    pub color: [f32; 4],
    pub flat: bool,
    pub material: SpatialMaterial,
}

pub(super) struct BooleanBatch {
    pub mesh: Arc<SpatialMesh>,
    pub style: BooleanOperandStyle,
}

#[inline]
fn pose_to_affine3(pose: Pose) -> Affine3 {
    Affine3 {
        rows: [
            [pose.u[0], pose.v[0], pose.n[0]],
            [pose.u[1], pose.v[1], pose.n[1]],
            [pose.u[2], pose.v[2], pose.n[2]],
        ],
        translation: pose.o,
    }
}

impl Timeline {
    fn has_explicit_3d_color(
        &self,
        id: EntityId,
        t: u64,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> bool {
        if overrides
            .and_then(|v| crate::primitives::styling::override_color(v, "color"))
            .is_some()
        {
            return true;
        }
        if self.world.legend(id).and_then(|l| l.color).is_some() {
            return true;
        }
        self.world.style(id).color.as_ref().is_some_and(|tr| {
            tr.keyframes.len() > 1
                || (tr.keyframes.len() == 1 && tr.evaluate(t) != crate::timeline::DEFAULT_WHITE)
        })
    }

    fn operand_style_for_child(
        &self,
        child_id: EntityId,
        child_g: &ProjectedGeometry,
        child_sample: ModelSample,
        parent_style: BooleanOperandStyle,
        opacity: f32,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> BooleanOperandStyle {
        let child_ov = overrides.get_by_id(&self.world, child_id);
        let explicit_color = self.has_explicit_3d_color(child_id, t, child_ov);
        let color = if explicit_color {
            self.model_colors(child_id, t, false, opacity, child_ov).0
        } else {
            parent_style.color
        };
        let material = if child_g.material.is_some() {
            child_sample.material
        } else {
            parent_style.material
        };
        let flat = if explicit_color {
            child_g.flat
        } else {
            child_g.flat || parent_style.flat
        };
        BooleanOperandStyle {
            color,
            flat,
            material,
        }
    }

    /// Evaluate a 3D `Boolean` container via the shared thread-safe `BooleanMeshCache`.
    /// Operands are extracted in the `Boolean`'s local coordinate space so camera orbits and
    /// rigid-body transforms on the `Boolean` itself hit `Arc::ptr_eq` with zero CSG recompute.
    pub(super) fn evaluate_3d_boolean_batches(
        &self,
        id: EntityId,
        parent_g: &ProjectedGeometry,
        parent_sample: ModelSample,
        parent_color: [f32; 4],
        opacity: f32,
        frame: &crate::primitives::RenderFrame<'_>,
    ) -> Vec<BooleanBatch> {
        let parent_style = BooleanOperandStyle {
            color: parent_color,
            flat: parent_g.flat,
            material: parent_sample.material,
        };
        let op = self.boolean_op_at(id, frame.time_ms, frame.overrides);
        let child_cap = self.world.hierarchy(id).children.len();
        let mut operands: Vec<CsgOperand> = Vec::with_capacity(child_cap);
        let mut styles: Vec<BooleanOperandStyle> = Vec::with_capacity(child_cap);
        let lighting = parent_sample.lighting;
        self.collect_3d_boolean_children(
            id,
            Pose::ID,
            parent_style,
            lighting,
            opacity,
            frame,
            &mut operands,
            &mut styles,
        );
        if operands.is_empty() {
            return Vec::new();
        }
        let cached = boolean_mesh_cache().get_or_eval(op, &operands);
        cached
            .iter()
            .filter_map(|(operand_id, mesh)| {
                let style = *styles.get(*operand_id)?;
                (!mesh.triangles.is_empty()).then(|| BooleanBatch {
                    mesh: Arc::clone(mesh),
                    style,
                })
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_3d_boolean_children(
        &self,
        parent_id: EntityId,
        parent_pose: Pose,
        parent_style: BooleanOperandStyle,
        lighting: crate::scene::SpatialLightingPreset,
        opacity: f32,
        frame: &crate::primitives::RenderFrame<'_>,
        operands: &mut Vec<CsgOperand>,
        styles: &mut Vec<BooleanOperandStyle>,
    ) {
        let t = frame.time_ms;
        let neutral_cam = Camera::with_perspective([0., 0.], 0.);
        for &child_id in &self.world.hierarchy(parent_id).children {
            if !self.world.exists(child_id)
                || t < self.world.first_seen(child_id)
                || !self.world.meta(child_id).visible
            {
                continue;
            }
            let Some(child_g) = self.world.geometry(child_id).projection.as_ref() else {
                continue;
            };
            let Some(child_sample) =
                self.model_sample_with_lighting(child_id, t, frame.overrides, lighting)
            else {
                continue;
            };
            let child_pose = child_sample.placed(child_g, parent_pose, None, neutral_cam, 1.0);
            let child_style = self.operand_style_for_child(
                child_id,
                child_g,
                child_sample,
                parent_style,
                opacity,
                t,
                frame.overrides,
            );
            let child_affine = pose_to_affine3(child_pose);
            match child_g.kind {
                Kind::Group => {
                    self.collect_3d_boolean_children(
                        child_id,
                        child_pose,
                        child_style,
                        lighting,
                        opacity,
                        frame,
                        operands,
                        styles,
                    );
                },
                Kind::Boolean => {
                    let nested = self.evaluate_3d_boolean_batches(
                        child_id,
                        child_g,
                        child_sample,
                        child_style.color,
                        opacity,
                        frame,
                    );
                    for batch in nested {
                        let op_id = styles.len();
                        styles.push(batch.style);
                        operands.push(CsgOperand {
                            mesh: batch.mesh,
                            transform: child_affine,
                            operand_id: op_id,
                        });
                    }
                },
                Kind::Box => {
                    let mesh = cached_box_mesh(child_sample.dimensions);
                    let op_id = styles.len();
                    styles.push(child_style);
                    operands.push(CsgOperand {
                        mesh,
                        transform: child_affine,
                        operand_id: op_id,
                    });
                },
                Kind::Sphere => {
                    let mesh = cached_sphere_mesh(child_sample.radius);
                    let op_id = styles.len();
                    styles.push(child_style);
                    operands.push(CsgOperand {
                        mesh,
                        transform: child_affine,
                        operand_id: op_id,
                    });
                },
                Kind::Cylinder => {
                    let top_r = child_sample.top_radius.unwrap_or(child_sample.radius);
                    let mesh = cached_tapered_cylinder_mesh(
                        f64::from(child_sample.radius),
                        f64::from(top_r),
                        f64::from(child_sample.height),
                    );
                    let op_id = styles.len();
                    styles.push(child_style);
                    operands.push(CsgOperand {
                        mesh,
                        transform: child_affine,
                        operand_id: op_id,
                    });
                },
                Kind::Torus | Kind::Extrude | Kind::Lathe => {
                    if let Some(mesh) = self.procedural_mesh_for(
                        child_id,
                        child_g,
                        child_sample,
                        t,
                        frame.scene_dimensions,
                        frame.overrides,
                    ) && !mesh.triangles.is_empty()
                    {
                        let op_id = styles.len();
                        styles.push(child_style);
                        operands.push(CsgOperand {
                            mesh,
                            transform: child_affine,
                            operand_id: op_id,
                        });
                    }
                },
                Kind::Mesh => {
                    if let Some(instance) = child_g.mesh.as_deref() {
                        let scaled_affine =
                            child_affine.then_after(&Affine3::from_scale([instance.scale; 3]));
                        for (_part, mesh) in instance.draw_parts() {
                            if !mesh.triangles.is_empty() {
                                let op_id = styles.len();
                                styles.push(child_style);
                                operands.push(CsgOperand {
                                    mesh: Arc::clone(mesh),
                                    transform: scaled_affine,
                                    operand_id: op_id,
                                });
                            }
                        }
                    }
                },
                _ => {},
            }
        }
    }
}
