//! Retain immutable model geometry across camera and lighting animation.
use animatix::scene::SpatialMesh;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use wgpu::{Device, util::DeviceExt};

const MAX_MESH_CACHE_ENTRIES: usize = 512;
const MAX_MESH_CACHE_BYTES: u64 = 64 << 20;

struct MeshCacheEntry {
    mesh: Arc<SpatialMesh>,
    buffer: wgpu::Buffer,
    size: u64,
    last_used: u64,
}

#[derive(Default)]
pub(super) struct MeshCache {
    entries: HashMap<usize, MeshCacheEntry>,
    order: VecDeque<(usize, u64)>,
    total_bytes: u64,
    clock: u64,
}

impl MeshCache {
    pub fn buffer(&mut self, device: &Device, mesh: &Arc<SpatialMesh>) -> wgpu::Buffer {
        let key = Arc::as_ptr(mesh) as usize;
        if let Some(entry) = self.entries.get_mut(&key)
            && Arc::ptr_eq(&entry.mesh, mesh)
        {
            self.clock = self.clock.wrapping_add(1);
            entry.last_used = self.clock;
            let generation = entry.last_used;
            let buffer = entry.buffer.clone();
            self.order.push_back((key, generation));
            if self.order.len() > self.entries.len().max(1) * 4 {
                self.order
                    .retain(|&(k, g)| self.entries.get(&k).is_some_and(|e| e.last_used == g));
            }
            return buffer;
        }

        let buffer = pack_triangles(device, mesh, 0, mesh.buffer_origin);
        let size = buffer.size();
        while self.entries.len() >= MAX_MESH_CACHE_ENTRIES
            || (!self.entries.is_empty() && self.total_bytes + size > MAX_MESH_CACHE_BYTES)
        {
            let Some((old_key, old_gen)) = self.order.pop_front() else {
                break;
            };
            if self.entries.get(&old_key).is_some_and(|entry| entry.last_used == old_gen)
                && let Some(removed) = self.entries.remove(&old_key)
            {
                self.total_bytes = self.total_bytes.saturating_sub(removed.size);
            }
        }
        if size <= MAX_MESH_CACHE_BYTES {
            self.clock = self.clock.wrapping_add(1);
            let generation = self.clock;
            self.total_bytes += size;
            self.entries.insert(
                key,
                MeshCacheEntry {
                    mesh: mesh.clone(),
                    buffer: buffer.clone(),
                    size,
                    last_used: generation,
                },
            );
            self.order.push_back((key, generation));
        }
        buffer
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    #[cfg(test)]
    fn contains(&self, mesh: &Arc<SpatialMesh>) -> bool {
        let key = Arc::as_ptr(mesh) as usize;
        self.entries.get(&key).is_some_and(|e| Arc::ptr_eq(&e.mesh, mesh))
    }
}

pub(super) fn pack_triangles(
    device: &Device,
    mesh: &SpatialMesh,
    start: usize,
    origin: [f64; 3],
) -> wgpu::Buffer {
    let mut vertices = Vec::with_capacity((mesh.triangles.len() - start) * 24);
    let mesh_normals = mesh.normals.as_deref();
    let mesh_uv = mesh.uv.as_deref();
    for &triangle in &mesh.triangles[start..] {
        let [a, b, c] = triangle.map(|i| mesh.vertices[i]);
        let flat_normal = if mesh_normals.is_none() {
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                ab[1] * ac[2] - ab[2] * ac[1],
                ab[2] * ac[0] - ab[0] * ac[2],
                ab[0] * ac[1] - ab[1] * ac[0],
            ];
            let norm = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-30);
            [
                (n[0] / norm) as f32,
                (n[1] / norm) as f32,
                (n[2] / norm) as f32,
            ]
        } else {
            [0.0; 3]
        };
        for (index, p) in triangle.into_iter().zip([a, b, c]) {
            vertices.extend([
                (p[0] - origin[0]) as f32,
                (p[1] - origin[1]) as f32,
                (p[2] - origin[2]) as f32,
            ]);
            let normal = mesh_normals.map_or(flat_normal, |normals| normals[index]);
            vertices.extend(normal);
            vertices.extend(mesh_uv.map_or([0.; 2], |uv| uv[index]));
        }
    }
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Spatial model mesh"),
        contents: bytemuck::cast_slice(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single_triangle_mesh(z: f64) -> Arc<SpatialMesh> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Arc::new(SpatialMesh {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            vertices: vec![[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]],
            normals: None,
            uv: None,
            triangles: vec![[0, 1, 2]],
            two_sided: false,
            bounds: [[0.0, 0.0, z], [1.0, 1.0, z]],
            buffer_origin: [0.0, 0.0, 0.0],
            prefix: None,
        })
    }

    #[test]
    fn mesh_cache_reuses_hits_tracks_bytes_and_evicts_lru() {
        let Some((device, _queue)) =
            pollster::block_on(crate::test_support::create_headless_device("mesh cache lru"))
        else {
            return;
        };
        let mut cache = MeshCache::default();
        let meshes: Vec<_> =
            (0..=MAX_MESH_CACHE_ENTRIES).map(|i| single_triangle_mesh(i as f64)).collect();

        let first = cache.buffer(&device, &meshes[0]);
        let entry_bytes = first.size();
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), entry_bytes);

        // Repeat lookup hits the cache without growing entries or bytes.
        let hit = cache.buffer(&device, &meshes[0]);
        assert_eq!(first, hit);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), entry_bytes);

        // Fill up to capacity.
        for mesh in &meshes[1..MAX_MESH_CACHE_ENTRIES] {
            let _ = cache.buffer(&device, mesh);
        }
        assert_eq!(cache.len(), MAX_MESH_CACHE_ENTRIES);
        assert_eq!(cache.total_bytes(), entry_bytes * MAX_MESH_CACHE_ENTRIES as u64);

        // Touch meshes[0] so meshes[1] becomes the least-recently-used entry.
        let _ = cache.buffer(&device, &meshes[0]);
        // Inserting one more evicts meshes[1], not meshes[0].
        let _ = cache.buffer(&device, &meshes[MAX_MESH_CACHE_ENTRIES]);
        assert_eq!(cache.len(), MAX_MESH_CACHE_ENTRIES);
        assert_eq!(cache.total_bytes(), entry_bytes * MAX_MESH_CACHE_ENTRIES as u64);
        assert!(cache.contains(&meshes[0]));
        assert!(!cache.contains(&meshes[1]));
        assert!(cache.contains(&meshes[MAX_MESH_CACHE_ENTRIES]));
    }
}
