#![allow(unused_imports, dead_code)]

pub(super) use super::super::*;
pub(super) use animatix::scene::{
    Draw, DrawBrush, Glyph, GlyphRun, Scene, SpatialLayer, SpatialPatch, SpatialShape,
};
pub(super) use kurbo::{BezPath, Rect, Shape, Stroke};
pub(super) use peniko::{BlendMode, Color, Fill, Gradient, Mix};
pub(super) use std::sync::Arc;

pub(super) fn solid_rect_draw(rect: Rect, color: Color) -> Draw {
    Draw::Fill {
        path: Arc::new(rect.to_path(0.1)),
        rule: Fill::NonZero,
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(color),
        brush_transform: None,
    }
}

pub(super) fn complex_path_draw(segments: usize, color: Color) -> Draw {
    let mut path = BezPath::new();
    path.move_to((8.0, 8.0));
    for i in 1..=segments {
        let x = 8.0 + (i as f64) * 4.0;
        let y = if i % 2 == 0 { 12.0 } else { 28.0 };
        path.line_to((x, y));
    }
    path.close_path();
    Draw::Fill {
        path: Arc::new(path),
        rule: Fill::NonZero,
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(color),
        brush_transform: None,
    }
}

pub(super) fn spatial_quad_draw() -> Draw {
    let layer = SpatialLayer {
        bounds: Rect::new(32.0, 16.0, 96.0, 80.0),
        size: [64, 64],
        quality: 1.0,
        inverse_distance: 0.0,
        patches: vec![SpatialPatch {
            corners: [
                [32.0, 16.0, 0.0],
                [96.0, 16.0, 0.0],
                [32.0, 80.0, 0.0],
                [96.0, 80.0, 0.0],
            ],
            color: [1.0, 0.0, 0.0, 1.0],
            shape: SpatialShape::Face,
            section_planes: Vec::new(),
            clip_positions: [
                [32.0, 16.0, 0.0],
                [96.0, 16.0, 0.0],
                [32.0, 80.0, 0.0],
                [96.0, 80.0, 0.0],
            ],
            artwork: None,
            translucent: None,
            face_shadow: None,
        }],
        shadows: None,
        lighting: animatix::scene::SpatialLightingPreset::Default,
        point_lights: Default::default(),
        fog: Default::default(),
        dof: Default::default(),
        npr: Default::default(),
    };
    Draw::Spatial {
        layer: Arc::new(layer),
        transform: Affine::IDENTITY,
    }
}

pub(super) fn readback_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    view: &wgpu::TextureView,
) -> Vec<u8> {
    let texture = view.texture();
    let (width, height) = (texture.width(), texture.height());
    let unpadded = width * 4;
    let padded = unpadded.next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("retained test readback"),
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("poll");
    rx.recv().unwrap().expect("map");
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((unpadded * height) as usize);
    for row in 0..height as usize {
        let start = row * padded as usize;
        out.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buffer.unmap();
    out
}

pub(super) const WIDTH: u32 = 160;
pub(super) const HEIGHT: u32 = 120;

pub(super) fn scene_rect() -> Rect {
    Rect::new(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT))
}

pub(super) fn screen() -> BlendMode {
    BlendMode::from(Mix::Screen)
}

pub(super) fn plate(scene: &mut Scene, color: Color) {
    scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &scene_rect());
}

pub(super) fn screen_radial_gradient(
    scene: &mut Scene,
    center: (f32, f32),
    radius: f32,
    color: Color,
) {
    scene.push_layer(Fill::NonZero, screen(), 1.0, Affine::IDENTITY, &scene_rect());
    let gradient = Gradient::new_radial(center, radius).with_stops([
        (0.0f32, color),
        (0.45f32, color.with_alpha(0.35)),
        (1.0f32, Color::TRANSPARENT),
    ]);
    scene.fill(Fill::NonZero, Affine::IDENTITY, gradient, None, &scene_rect());
    scene.pop_layer();
}

pub(super) fn complex_fill(scene: &mut Scene, segments: usize, color: Color) {
    let mut path = BezPath::new();
    path.move_to((4.0, 4.0));
    for index in 1..=segments {
        let x = 4.0 + index as f64 * 3.0;
        let y = if index % 2 == 0 { 18.0 } else { 52.0 };
        path.line_to((x, y));
    }
    path.close_path();
    scene.fill_path(Fill::NonZero, Affine::IDENTITY, color, None, Arc::new(path));
}

pub(super) fn moving_rect(scene: &mut Scene, x: f64, color: Color) {
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        color,
        None,
        &Rect::new(x, 64.0, x + 26.0, 96.0),
    );
}

pub(super) fn blended_prefix_scene(inner: Color, moving_x: f64) -> Scene {
    let mut scene = Scene::new();
    plate(&mut scene, Color::from_rgba8(14, 20, 30, 255));
    screen_radial_gradient(&mut scene, (44.0, 32.0), 92.0, inner);
    moving_rect(&mut scene, moving_x, Color::from_rgba8(230, 92, 52, 255));
    scene
}

pub(super) fn suffix_blend_scene(moving_x: f64) -> Scene {
    let mut scene = Scene::new();
    plate(&mut scene, Color::from_rgba8(14, 20, 30, 255));
    complex_fill(&mut scene, 24, Color::from_rgba8(56, 108, 148, 190));
    moving_rect(&mut scene, moving_x, Color::from_rgba8(230, 92, 52, 255));
    screen_radial_gradient(&mut scene, (92.0, 58.0), 76.0, Color::from_rgba8(82, 190, 128, 220));
    scene
}

pub(super) fn clamped_prefix_scene(inner: Color, moving_x: f64) -> Scene {
    let mut scene = Scene::new();
    plate(&mut scene, Color::from_rgba8(14, 20, 30, 255));
    complex_fill(&mut scene, 24, Color::from_rgba8(56, 108, 148, 190));
    screen_radial_gradient(&mut scene, (92.0, 58.0), 76.0, inner);
    moving_rect(&mut scene, moving_x, Color::from_rgba8(230, 92, 52, 255));
    scene
}

pub(super) fn hud_overlay_draws(accent: Color) -> Vec<Draw> {
    let clip = Arc::new(Rect::new(4.0, 4.0, 156.0, 116.0).to_path(0.1));
    let mut draws = Vec::with_capacity(11);
    draws.push(Draw::Push {
        clip,
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: None,
        alpha: 1.0,
    });
    draws.push(complex_path_draw(24, accent));
    for i in 0..8 {
        let x = 10.0 + f64::from(i) * 16.0;
        draws.push(solid_rect_draw(
            Rect::new(x, 96.0, x + 12.0, 108.0),
            Color::from_rgba8(220, 230, 240, 255),
        ));
    }
    draws.push(Draw::Pop);
    draws
}

pub(super) fn build_hinted_test_scene(
    prefix_color: Color,
    middle_x: f64,
    suffix_color: Color,
    prefix_hint: Option<StaticSpanHint>,
    suffix_hint: Option<StaticSpanHint>,
) -> Scene {
    let mut scene = Scene::new();
    // Wide opaque background + nontrivial static prefix (10 draws total).
    scene.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(18, 22, 34, 255),
        None,
        Rect::new(0.0, 0.0, 160.0, 120.0),
    );
    for i in 0..9u32 {
        let mut path = BezPath::new();
        let ox = 6.0 + f64::from(i) * 14.0;
        path.move_to((ox, 8.0));
        for s in 1..=6 {
            let x = ox + f64::from(s) * 2.0;
            let y = if s % 2 == 0 { 12.0 } else { 26.0 };
            path.line_to((x, y));
        }
        path.close_path();
        scene.fill_path(Fill::NonZero, Affine::IDENTITY, prefix_color, None, Arc::new(path));
    }
    // Animated middle draw.
    scene.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(240, 110, 40, 255),
        None,
        Rect::new(middle_x, 42.0, middle_x + 28.0, 74.0),
    );
    // Nontrivial static suffix HUD (10 draws total).
    for i in 0..10u32 {
        let x0 = 12.0 + f64::from(i) * 13.0;
        scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            suffix_color,
            None,
            Rect::new(x0, 92.0, x0 + 9.0, 112.0),
        );
    }
    scene.set_static_prefix(prefix_hint);
    scene.set_static_suffix(suffix_hint);
    scene
}

pub(super) fn blurred_card_draws(rect: Rect, shadow: Color, fill: Color) -> Vec<Draw> {
    vec![
        Draw::BlurredRect {
            clip: Arc::new(rect.inflate(18.0, 18.0).to_path(0.1)),
            transform: Affine::IDENTITY,
            rect,
            color: shadow,
            corner: 8.0,
            std_dev: 6.0,
        },
        solid_rect_draw(rect, fill),
    ]
}

pub(super) fn synthetic_glyph_run(glyph_count: usize, color: Color) -> Arc<GlyphRun> {
    let font = peniko::FontData::new(peniko::Blob::from(vec![0u8; 8]), 0);
    let glyphs = (0..glyph_count)
        .map(|i| Glyph {
            id: (i as u32) + 1,
            x: (i as f32) * 8.0,
            y: 16.0,
        })
        .collect();
    Arc::new(GlyphRun {
        font,
        size: 16.0,
        transform: Affine::IDENTITY,
        glyph_transform: None,
        coords: Vec::new(),
        glyphs,
        hint: false,
        color,
    })
}
