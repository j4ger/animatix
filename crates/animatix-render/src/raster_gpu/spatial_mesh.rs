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
        while self.0.len() >= 8
            || (!self.0.is_empty()
                && self.0.iter().map(|(_, b)| b.size()).sum::<u64>() + buffer.size() > 16 << 20)
        {
            self.0.pop_front();
        }
        if buffer.size() <= 16 << 20 {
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
    for &triangle in &mesh.triangles[start..] {
        let [a, b, c] = triangle.map(|i| mesh.vertices[i]);
        let ab = std::array::from_fn::<_, 3, _>(|i| b[i] - a[i]);
        let ac = std::array::from_fn::<_, 3, _>(|i| c[i] - a[i]);
        let n = [
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ];
        let norm = n[0].hypot(n[1]).hypot(n[2]).max(1e-30);
        let flat_normal = n.map(|v| (v / norm) as f32);
        for (index, p) in triangle.into_iter().zip([a, b, c]) {
            vertices.extend([0, 1, 2].map(|i| (p[i] - origin[i]) as f32));
            let normal = mesh.normals.as_ref().map_or(flat_normal, |normals| normals[index]);
            vertices.extend(normal);
            vertices.extend(mesh.uv.as_ref().map_or([0.; 2], |uv| uv[index]));
        }
    }
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Spatial model mesh"),
        contents: bytemuck::cast_slice(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
    })
}
