//! Retain immutable model geometry across camera and lighting animation.
use animatix::scene::SpatialMesh;
use std::{collections::VecDeque, sync::Arc};
use wgpu::{Device, util::DeviceExt};
#[derive(Default)]
pub(super) struct MeshCache(VecDeque<(Arc<SpatialMesh>, wgpu::Buffer)>);
impl MeshCache {
    pub fn buffer(&mut self, device: &Device, mesh: &Arc<SpatialMesh>) -> wgpu::Buffer {
        if let Some(i) = self.0.iter().position(|(m, _)| Arc::ptr_eq(m, mesh)) {
            let entry = self.0.remove(i).unwrap();
            let buffer = entry.1.clone();
            self.0.push_back(entry);
            return buffer;
        }
        let buffer = pack_triangles(device, mesh, 0, mesh.buffer_origin);
        while self.0.len() >= 64
            || (!self.0.is_empty()
                && self.0.iter().map(|(_, b)| b.size()).sum::<u64>() + buffer.size() > 32 << 20)
        {
            self.0.pop_front();
        }
        if buffer.size() <= 32 << 20 {
            self.0.push_back((mesh.clone(), buffer.clone()));
        }
        buffer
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
