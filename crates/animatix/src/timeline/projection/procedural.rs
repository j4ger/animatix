//! Procedural 3D mesh generation and content-hash LRU caching for P1 solids:
//! tapered `Cylinder` (cone / frustum), `Torus`, `Extrude`, and `Lathe`.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use kurbo::{Affine, BezPath, PathEl};

use crate::scene::SpatialMesh;
use crate::scene::geom_kernel::{mesh_cylinder, mesh_extrude, mesh_lathe, mesh_torus};
use crate::timeline::{EntityId, SceneDimensions, Timeline};

use super::{Kind, ModelSample, ProjectedGeometry};

const PROCEDURAL_CACHE_CAPACITY: usize = 128;
const PROFILE_FLATTEN_TOL: f64 = 0.25;
const TAPERED_CYLINDER_SEGMENTS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ProceduralMeshKey {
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
    entries: HashMap<ProceduralMeshKey, Arc<SpatialMesh>>,
    order: VecDeque<ProceduralMeshKey>,
}

impl ProceduralMeshCache {
    fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(PROCEDURAL_CACHE_CAPACITY),
            order: VecDeque::with_capacity(PROCEDURAL_CACHE_CAPACITY),
        }
    }

    fn get(&mut self, key: &ProceduralMeshKey) -> Option<Arc<SpatialMesh>> {
        let hit = self.entries.get(key).cloned()?;
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(*key);
        Some(hit)
    }

    fn insert(&mut self, key: ProceduralMeshKey, mesh: Arc<SpatialMesh>) {
        if self.entries.contains_key(&key) {
            self.entries.insert(key, mesh);
            if let Some(pos) = self.order.iter().position(|k| *k == key) {
                self.order.remove(pos);
            }
            self.order.push_back(key);
            return;
        }
        while self.entries.len() >= PROCEDURAL_CACHE_CAPACITY {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key);
        self.entries.insert(key, mesh);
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
    if v == 0.0 { 0.0_f64.to_bits() } else { v.to_bits() }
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
        overrides: crate::timeline::modifier_runtime::ir::FrameOverridesRef<'_>,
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
        overrides: crate::timeline::modifier_runtime::ir::FrameOverridesRef<'_>,
        out: &mut BezPath,
    ) {
        let children = self.world.hierarchy(parent_id).children.clone();
        for child_id in children {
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
        overrides: crate::timeline::modifier_runtime::ir::FrameOverridesRef<'_>,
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
