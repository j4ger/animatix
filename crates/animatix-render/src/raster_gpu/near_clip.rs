//! 3D homogeneous near-plane clipping and clip-space projection for spatial GPU
//! quads and meshes.
use animatix::scene::{SPATIAL_NEAR_W, SpatialPatch, SpatialShape};
use kurbo::Affine;

// WebGL2 caps vertex buffer stride at 255 bytes; 63 * 4 = 252 bytes.
pub(super) const QUAD_WORDS: usize = 63;
pub(super) const SECTION_PLANES: usize = 4;

#[derive(Clone, Copy, Debug)]
pub(super) struct ClipDepth {
    pub(super) inverse_distance: f64,
    pub(super) near: f64,
    pub(super) scale: f64,
    pub(super) bias: f64,
}

impl ClipDepth {
    pub(super) fn new(inverse_distance: f64, near: f64, far: f64) -> Self {
        let (near, far) = if near.is_finite() && far.is_finite() {
            (near, far)
        } else {
            (0., 0.)
        };
        let clip = if inverse_distance > 0. {
            (1. - SPATIAL_NEAR_W) / inverse_distance
        } else {
            f64::INFINITY
        };
        let bias = if near >= clip { 0. } else { 0.05 };
        let near = near.min(clip);
        let far = far.min(near);
        let denom = (1. - inverse_distance * far).max(SPATIAL_NEAR_W);
        let scale = 0.9 / ((near - far) / denom).max(1e-9);
        Self {
            inverse_distance,
            near,
            scale,
            bias,
        }
    }

    pub(super) fn w(&self, z: f64) -> f64 {
        1. - self.inverse_distance * z
    }

    pub(super) fn z(&self, depth: f64) -> f64 {
        (self.near - depth) * self.scale + self.bias * self.w(depth)
    }

    /// Inverse clip-depth parameters `[clip_near, inv_scale, bias, inverse_distance]` and `ref_z`.
    pub(super) fn fog_decode_params(&self) -> ([f32; 4], f32) {
        let inv_scale = if self.scale.abs() > 1e-12 {
            1.0 / self.scale
        } else {
            0.0
        };
        let ref_z = if self.inverse_distance > 0.0 {
            1.0 / self.inverse_distance
        } else {
            0.0
        };
        (
            [
                self.near as f32,
                inv_scale as f32,
                self.bias as f32,
                self.inverse_distance as f32,
            ],
            ref_z as f32,
        )
    }

    pub(super) fn mesh_rows(
        &self,
        rows: [[f64; 4]; 3],
        origin: [f64; 3],
        projection: Affine,
    ) -> [f32; 16] {
        let [a, b, c, d, tx, ty] = projection.as_coeffs();
        let [x, y, z] = rows.map(|mut row| {
            // A mesh reveal shares the full mesh's origin before f32 conversion.
            row[3] += (0..3).map(|j| row[j] * origin[j]).sum::<f64>();
            row
        });
        let w = [
            -self.inverse_distance * z[0],
            -self.inverse_distance * z[1],
            -self.inverse_distance * z[2],
            self.w(z[3]),
        ];
        let clip = [
            std::array::from_fn(|i| a * x[i] + c * y[i] + tx * w[i]),
            std::array::from_fn(|i| b * x[i] + d * y[i] + ty * w[i]),
            [0, 1, 2, 3].map(|i| {
                if i == 3 {
                    self.z(z[i])
                } else {
                    -z[i] * self.scale + self.bias * w[i]
                }
            }),
            w,
        ];
        std::array::from_fn(|i| clip[i / 4][i % 4] as f32)
    }
}

pub(super) fn mesh_section_planes(planes: &mut [f32], sections: &[[f64; 4]], origin: [f64; 3]) {
    for (index, plane) in planes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if let Some([a, b, c, d]) = sections.get(index).copied() {
            let shift = a * origin[0] + b * origin[1] + c * origin[2];
            *plane = [a as f32, b as f32, c as f32, (d + shift) as f32];
        } else {
            plane[3] = 1.;
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct QuadVertex {
    x: f64,
    y: f64,
    z: f64,
    uv: [f64; 2],
    sec: [f64; SECTION_PLANES],
}

fn corner_section_distances(patch: &SpatialPatch) -> [[f64; SECTION_PLANES]; 4] {
    std::array::from_fn(|corner| {
        let pos = patch.clip_positions[corner];
        std::array::from_fn(|plane_idx| {
            if let Some([a, b, c, d]) = patch.section_planes.get(plane_idx).copied() {
                a * pos[0] + b * pos[1] + c * pos[2] + d
            } else {
                1.
            }
        })
    })
}

fn lerp_vertex(a: QuadVertex, b: QuadVertex, t: f64) -> QuadVertex {
    QuadVertex {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        z: a.z + (b.z - a.z) * t,
        uv: [
            a.uv[0] + (b.uv[0] - a.uv[0]) * t,
            a.uv[1] + (b.uv[1] - a.uv[1]) * t,
        ],
        sec: std::array::from_fn(|i| a.sec[i] + (b.sec[i] - a.sec[i]) * t),
    }
}

fn clip_perspective_quad(
    corners: [QuadVertex; 4],
    depth: &ClipDepth,
) -> ([Option<[QuadVertex; 4]>; 2], u32) {
    let inside = corners.map(|v| depth.w(v.z) >= SPATIAL_NEAR_W);
    if inside.iter().all(|&ok| ok) {
        return ([Some(corners), None], 1);
    }
    if inside.iter().all(|&ok| !ok) {
        return ([None, None], 0);
    }
    let loop_verts = [corners[0], corners[1], corners[3], corners[2]];
    let near_z = (1. - SPATIAL_NEAR_W) / depth.inverse_distance;
    let mut poly = [corners[0]; 8];
    let mut len = 0usize;
    let mut prev = loop_verts[3];
    let mut prev_w = depth.w(prev.z);
    let mut prev_in = prev_w >= SPATIAL_NEAR_W;
    for curr in loop_verts {
        let curr_w = depth.w(curr.z);
        let curr_in = curr_w >= SPATIAL_NEAR_W;
        if prev_in != curr_in {
            let denom = prev_w - curr_w;
            if denom.abs() > 0. {
                let t = ((prev_w - SPATIAL_NEAR_W) / denom).clamp(0., 1.);
                if t > 0. && t < 1. {
                    let mut cut = lerp_vertex(prev, curr, t);
                    cut.z = near_z;
                    poly[len] = cut;
                    len += 1;
                }
            }
        }
        if curr_in {
            poly[len] = curr;
            len += 1;
        }
        prev = curr;
        prev_w = curr_w;
        prev_in = curr_in;
    }
    match len {
        0..=2 => ([None, None], 0),
        3 => ([Some([poly[0], poly[1], poly[2], poly[2]]), None], 1),
        4 => ([Some([poly[0], poly[1], poly[3], poly[2]]), None], 1),
        _ => (
            [
                Some([poly[0], poly[1], poly[3], poly[2]]),
                Some([poly[0], poly[3], poly[4], poly[4]]),
            ],
            2,
        ),
    }
}

fn push_quad_instance(
    out: &mut Vec<f32>,
    quad: [QuadVertex; 4],
    depth: &ClipDepth,
    projection: Affine,
    color: [f32; 4],
    light: Option<[f32; 3]>,
    params: [f32; 4],
    shadow_data: [[f32; 4]; 3],
) {
    let [a, b, c, d, tx, ty] = projection.as_coeffs();
    for v in quad {
        let w = depth.w(v.z);
        out.extend([
            (a * v.x + c * v.y + tx * w) as f32,
            (b * v.x + d * v.y + ty * w) as f32,
            depth.z(v.z) as f32,
            w as f32,
        ]);
    }
    out.extend(color);
    out.extend(light.unwrap_or_default());
    out.push(f32::from(light.is_some()));
    out.extend(params);
    out.extend([
        quad[0].uv[0] as f32,
        quad[0].uv[1] as f32,
        quad[1].uv[0] as f32,
        quad[1].uv[1] as f32,
    ]);
    out.extend([
        quad[2].uv[0] as f32,
        quad[2].uv[1] as f32,
        quad[3].uv[0] as f32,
        quad[3].uv[1] as f32,
    ]);
    for v in quad {
        out.extend(v.sec.map(|value| value as f32));
    }
    out.extend(shadow_data[0]);
    out.extend(shadow_data[1]);
    out.extend(&shadow_data[2][..3]);
}

pub(super) fn emit_quad_instances(
    out: &mut Vec<f32>,
    patch: &SpatialPatch,
    depth: &ClipDepth,
    projection: Affine,
    light: Option<[f32; 3]>,
    params: [f32; 4],
    shadow_data: [[f32; 4]; 3],
) -> u32 {
    let base_uv: [[f64; 2]; 4] = match patch.shape {
        SpatialShape::Plane {
            uv_map: Some(map), ..
        } => std::array::from_fn(|i| {
            [
                patch.clip_positions[i][0] * f64::from(map[0]) + f64::from(map[2]),
                patch.clip_positions[i][1] * f64::from(map[1]) + f64::from(map[3]),
            ]
        }),
        _ => [[0., 0.], [1., 0.], [0., 1.], [1., 1.]],
    };
    let sec = corner_section_distances(patch);
    let corners: [QuadVertex; 4] = std::array::from_fn(|i| QuadVertex {
        x: patch.corners[i][0],
        y: patch.corners[i][1],
        z: patch.corners[i][2],
        uv: base_uv[i],
        sec: sec[i],
    });
    let clip_near = depth.inverse_distance > 0.
        && matches!(patch.shape, SpatialShape::Face | SpatialShape::Plane { .. });
    if !clip_near {
        push_quad_instance(
            out,
            corners,
            depth,
            projection,
            patch.color,
            light,
            params,
            shadow_data,
        );
        return 1;
    }
    let (quads, count) = clip_perspective_quad(corners, depth);
    for quad in quads.into_iter().flatten() {
        push_quad_instance(out, quad, depth, projection, patch.color, light, params, shadow_data);
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_patch(corners: [[f64; 3]; 4]) -> SpatialPatch {
        SpatialPatch {
            corners,
            color: [1., 0., 0., 1.],
            shape: SpatialShape::Plane {
                include_equal: false,
                uv_map: None,
            },
            section_planes: vec![[1., 0., 0., 0.]],
            clip_positions: [
                [-10., -10., 0.],
                [10., -10., 0.],
                [-10., 10., 0.],
                [10., 10., 0.],
            ],
            artwork: None,
            translucent: Some(true),
            face_shadow: None,
        }
    }

    fn instance_corners(words: &[f32], instance: usize) -> [[f32; 4]; 4] {
        let base = instance * QUAD_WORDS;
        std::array::from_fn(|i| {
            let o = base + i * 4;
            [words[o], words[o + 1], words[o + 2], words[o + 3]]
        })
    }

    fn instance_uvs(words: &[f32], instance: usize) -> [[f32; 2]; 4] {
        let base = instance * QUAD_WORDS + 28;
        [
            [words[base], words[base + 1]],
            [words[base + 2], words[base + 3]],
            [words[base + 4], words[base + 5]],
            [words[base + 6], words[base + 7]],
        ]
    }

    #[test]
    fn clip_depth_is_stable_for_all_behind_and_degenerate_layers() {
        let inv_d = 1. / 100.;
        let clip_z = (1. - SPATIAL_NEAR_W) / inv_d;
        // All vertices strictly behind the near plane (far > clip_z, near > clip_z).
        let depth = ClipDepth::new(inv_d, clip_z + 50., clip_z + 10.);
        assert!(depth.scale.is_finite() && depth.scale > 0.);
        assert!(depth.z(clip_z).is_finite());
        assert!((depth.z(clip_z) / depth.w(clip_z)).abs() < 1e-6);

        // Straddling layer: Z_ndc must be in [0, 1] and strictly decreasing with z.
        let straddle = ClipDepth::new(inv_d, clip_z + 20., -50.);
        let ndc_near = straddle.z(clip_z) / straddle.w(clip_z);
        let ndc_mid = straddle.z(0.) / straddle.w(0.);
        let ndc_far = straddle.z(-50.) / straddle.w(-50.);
        assert!((0.0..=1.0).contains(&ndc_near));
        assert!((0.0..=1.0).contains(&ndc_mid));
        assert!((0.0..=1.0).contains(&ndc_far));
        assert!(ndc_near < ndc_mid && ndc_mid < ndc_far);
    }

    #[test]
    fn near_clip_culls_all_behind_quad_to_zero_instances() {
        let inv_d = 1. / 100.;
        let depth = ClipDepth::new(inv_d, 150., 110.);
        let patch = test_patch([
            [0., 0., 110.],
            [10., 0., 120.],
            [0., 10., 130.],
            [10., 10., 150.],
        ]);
        let mut out = Vec::new();
        let count = emit_quad_instances(
            &mut out,
            &patch,
            &depth,
            Affine::IDENTITY,
            None,
            [0.; 4],
            [[0.; 4]; 3],
        );
        assert_eq!(count, 0);
        assert!(out.is_empty());
    }

    #[test]
    fn near_clip_handles_3_4_and_5_vertex_straddling_cuts() {
        let inv_d = 1. / 100.;
        let near_z = (1. - SPATIAL_NEAR_W) / inv_d;
        let depth = ClipDepth::new(inv_d, 150., 0.);

        // 3-vertex cut: only TL (z=0) is in front of near plane; TR, BL, BR are behind (z=120).
        let tri_patch = test_patch([
            [0., 0., 0.],
            [10., 0., 120.],
            [0., 10., 120.],
            [10., 10., 120.],
        ]);
        let mut out = Vec::new();
        let count = emit_quad_instances(
            &mut out,
            &tri_patch,
            &depth,
            Affine::IDENTITY,
            None,
            [0.; 4],
            [[0.; 4]; 3],
        );
        assert_eq!(count, 1);
        let c = instance_corners(&out, 0);
        assert_eq!(c[2], c[3], "3-vertex cut must collapse duplicate BL/BR slot");
        assert!(c.iter().all(|v| v[3] >= SPATIAL_NEAR_W as f32 - 1e-6));
        let uvs = instance_uvs(&out, 0);
        let expected_t = (near_z / 120.) as f32;
        // Loop starts at BL(out)->TL(in), so poly = [cut(BL->TL), TL, cut(TL->TR)].
        assert!((uvs[0][1] - expected_t).abs() < 1e-4, "uvs={uvs:?}");
        assert!(uvs[1][0].abs() < 1e-6 && uvs[1][1].abs() < 1e-6, "uvs={uvs:?}");
        assert!((uvs[2][0] - expected_t).abs() < 1e-4, "uvs={uvs:?}");
        // Precomputed section distance (x >= 0) interpolates linearly along TL->TR:
        // x_tl = -10, x_tr = +10 => at t = expected_t, sec0 = -10 + 20 * t.
        let sec_cut_tr = out[36 + 2 * 4];
        assert!((sec_cut_tr - (-10. + 20. * expected_t)).abs() < 1e-3, "sec={sec_cut_tr}");

        // 4-vertex cut: TL and TR in front (z=0), BL and BR behind (z=120).
        let quad_patch = test_patch([
            [0., 0., 0.],
            [10., 0., 0.],
            [0., 10., 120.],
            [10., 10., 120.],
        ]);
        out.clear();
        let count = emit_quad_instances(
            &mut out,
            &quad_patch,
            &depth,
            Affine::IDENTITY,
            None,
            [0.; 4],
            [[0.; 4]; 3],
        );
        assert_eq!(count, 1);
        let c = instance_corners(&out, 0);
        assert!(c.iter().all(|v| v[3] >= SPATIAL_NEAR_W as f32 - 1e-6));
        let uvs = instance_uvs(&out, 0);
        // Loop starts at BL(out)->TL(in), so quad = [cut(BL->TL), TL, cut(TR->BR), TR].
        assert!((uvs[0][1] - expected_t).abs() < 1e-4, "uvs={uvs:?}");
        assert!(uvs[1][1].abs() < 1e-6, "uvs={uvs:?}");
        assert!((uvs[2][1] - expected_t).abs() < 1e-4, "uvs={uvs:?}");
        assert!(uvs[3][1].abs() < 1e-6, "uvs={uvs:?}");

        // 5-vertex cut: TL, TR, BL in front (z=0), only BR behind (z=120).
        let pent_patch = test_patch([[0., 0., 0.], [10., 0., 0.], [0., 10., 0.], [10., 10., 120.]]);
        out.clear();
        let count = emit_quad_instances(
            &mut out,
            &pent_patch,
            &depth,
            Affine::IDENTITY,
            None,
            [0.; 4],
            [[0.; 4]; 3],
        );
        assert_eq!(count, 2, "5-vertex cut must emit 2 watertight quad instances");
        let q0 = instance_corners(&out, 0);
        let q1 = instance_corners(&out, 1);
        // Shared diagonal (v0, v3): q0[0] == q1[0] and q0[2] == q1[1].
        assert_eq!(q0[0], q1[0], "shared vertex v0 must be bit-identical");
        assert_eq!(q0[2], q1[1], "shared vertex v3 must be bit-identical");
        assert_eq!(q1[2], q1[3], "second instance is a degenerate-tail triangle");
        assert!(q0.iter().chain(&q1).all(|v| v[3] >= SPATIAL_NEAR_W as f32 - 1e-6));
        // Exact Z_ndc on near plane vertices equals depth.z(near_z) / depth.w(near_z).
        let expected_ndc = (depth.z(near_z) / depth.w(near_z)) as f32;
        assert!((q0[3][2] / q0[3][3] - expected_ndc).abs() < 1e-5);
        assert!((q0[2][2] / q0[2][3] - expected_ndc).abs() < 1e-5);
    }
}
