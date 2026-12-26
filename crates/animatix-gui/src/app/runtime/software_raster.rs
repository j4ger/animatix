//! Zero-X11/Wayland CPU software rasterizer for tessellated `egui::ClippedPrimitive` meshes.
//!
//! Shared between headless `--demo-script` integration tests and the standalone
//! `widget-screenshot` developer tool so neither requires an X11/Wayland display server
//! or `xvfb-run`.

use std::collections::HashMap;

use eframe::egui;

/// Retained texture atlas + barycentric CPU triangle rasterizer for `egui` frames.
#[derive(Default)]
pub struct SoftwareRasterizer {
    textures: HashMap<egui::TextureId, egui::ColorImage>,
}

impl SoftwareRasterizer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply an `egui::TexturesDelta` update (font atlas + uploaded UI textures).
    pub fn apply_textures_delta(&mut self, mut delta: egui::TexturesDelta) {
        for (&id, deltas) in &delta.set {
            for image_delta in deltas {
                let patch = match &image_delta.image {
                    egui::ImageData::Color(color) => (**color).clone(),
                };
                if let Some([ox, oy]) = image_delta.pos
                    && let Some(dest) = self.textures.get_mut(&id)
                {
                    let [pw, ph] = patch.size;
                    let [dw, dh] = dest.size;
                    for y in 0..ph {
                        if oy + y >= dh {
                            break;
                        }
                        for x in 0..pw {
                            if ox + x >= dw {
                                break;
                            }
                            dest.pixels[(oy + y) * dw + (ox + x)] = patch.pixels[y * pw + x];
                        }
                    }
                } else {
                    self.textures.insert(id, patch);
                }
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
        delta.clear();
    }

    /// Rasterize tessellated `egui` meshes onto a `[width, height]` premultiplied framebuffer.
    #[must_use]
    pub fn rasterize(
        &self,
        size: [usize; 2],
        primitives: &[egui::ClippedPrimitive],
        clear: egui::Color32,
    ) -> egui::ColorImage {
        let [w, h] = size;
        let mut fb = egui::ColorImage {
            size: [w, h],
            source_size: egui::vec2(w as f32, h as f32),
            pixels: vec![clear; w * h],
        };

        for clipped in primitives {
            let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive else {
                continue;
            };
            for v in &mesh.vertices {
                assert!(
                    v.pos.x.is_finite() && v.pos.y.is_finite(),
                    "non-finite vertex position in tessellated GUI mesh: {:?}",
                    v.pos
                );
                assert!(
                    v.uv.x.is_finite() && v.uv.y.is_finite(),
                    "non-finite vertex UV in tessellated GUI mesh: {:?}",
                    v.uv
                );
            }
            let clip_min_x =
                (clipped.clip_rect.min.x.floor() as isize).clamp(0, w as isize) as usize;
            let clip_min_y =
                (clipped.clip_rect.min.y.floor() as isize).clamp(0, h as isize) as usize;
            let clip_max_x =
                (clipped.clip_rect.max.x.ceil() as isize).clamp(0, w as isize) as usize;
            let clip_max_y =
                (clipped.clip_rect.max.y.ceil() as isize).clamp(0, h as isize) as usize;
            if clip_min_x >= clip_max_x || clip_min_y >= clip_max_y {
                continue;
            }
            let tex = self.textures.get(&mesh.texture_id);
            for tri in mesh.indices.as_chunks::<3>().0 {
                let v0 = &mesh.vertices[tri[0] as usize];
                let v1 = &mesh.vertices[tri[1] as usize];
                let v2 = &mesh.vertices[tri[2] as usize];
                rasterize_triangle(
                    &mut fb,
                    [clip_min_x, clip_min_y, clip_max_x, clip_max_y],
                    [v0, v1, v2],
                    tex,
                );
            }
        }
        fb
    }
}

fn rasterize_triangle(
    fb: &mut egui::ColorImage,
    clip: [usize; 4],
    verts: [&egui::epaint::Vertex; 3],
    tex: Option<&egui::ColorImage>,
) {
    let [v0, v1, v2] = verts;
    let min_x = v0.pos.x.min(v1.pos.x).min(v2.pos.x).floor().max(clip[0] as f32) as usize;
    let min_y = v0.pos.y.min(v1.pos.y).min(v2.pos.y).floor().max(clip[1] as f32) as usize;
    let max_x = (v0.pos.x.max(v1.pos.x).max(v2.pos.x).ceil() as usize).min(clip[2]);
    let max_y = (v0.pos.y.max(v1.pos.y).max(v2.pos.y).ceil() as usize).min(clip[3]);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let area = edge_fn(v0.pos, v1.pos, v2.pos);
    if area.abs() <= 1e-5 {
        return;
    }
    let inv_area = 1.0 / area;
    let fb_w = fb.size[0];

    for y in min_y..max_y {
        let py = y as f32 + 0.5;
        for x in min_x..max_x {
            let p = egui::pos2(x as f32 + 0.5, py);
            let w0 = edge_fn(v1.pos, v2.pos, p) * inv_area;
            let w1 = edge_fn(v2.pos, v0.pos, p) * inv_area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let c0 = v0.color.to_array();
            let c1 = v1.color.to_array();
            let c2 = v2.color.to_array();
            let mut rgba = [0f32; 4];
            for ch in 0..4 {
                rgba[ch] = (c0[ch] as f32 * w0 + c1[ch] as f32 * w1 + c2[ch] as f32 * w2)
                    .clamp(0.0, 255.0);
            }
            if let Some(tex) = tex {
                let u = (v0.uv.x * w0 + v1.uv.x * w1 + v2.uv.x * w2).clamp(0.0, 1.0);
                let v = (v0.uv.y * w0 + v1.uv.y * w1 + v2.uv.y * w2).clamp(0.0, 1.0);
                let [tw, th] = tex.size;
                if tw > 0 && th > 0 {
                    let tx = ((u * tw as f32).floor() as usize).min(tw - 1);
                    let ty = ((v * th as f32).floor() as usize).min(th - 1);
                    let sample = tex.pixels[ty * tw + tx].to_array();
                    for ch in 0..4 {
                        rgba[ch] *= sample[ch] as f32 / 255.0;
                    }
                }
            }
            let src_a = (rgba[3] / 255.0).clamp(0.0, 1.0);
            if src_a <= 1.0 / 512.0 {
                continue;
            }
            let dst = fb.pixels[y * fb_w + x].to_array();
            let inv_a = 1.0 - src_a;
            fb.pixels[y * fb_w + x] = egui::Color32::from_rgba_premultiplied(
                (rgba[0] + dst[0] as f32 * inv_a).round().clamp(0.0, 255.0) as u8,
                (rgba[1] + dst[1] as f32 * inv_a).round().clamp(0.0, 255.0) as u8,
                (rgba[2] + dst[2] as f32 * inv_a).round().clamp(0.0, 255.0) as u8,
                (rgba[3] + dst[3] as f32 * inv_a).round().clamp(0.0, 255.0) as u8,
            );
        }
    }
}

fn edge_fn(a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) -> f32 {
    (c.x - a.x) * (b.y - a.y) - (c.y - a.y) * (b.x - a.x)
}
