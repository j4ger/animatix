use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use animatix_render::offscreen::{OffscreenRenderer, RenderedFrame};

fn pixel_at(frame: &RenderedFrame, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * frame.width + x) * 4) as usize;
    [
        frame.rgba[idx],
        frame.rgba[idx + 1],
        frame.rgba[idx + 2],
        frame.rgba[idx + 3],
    ]
}

fn render_amx(
    renderer: &mut OffscreenRenderer,
    src: &str,
    width: u32,
    height: u32,
) -> RenderedFrame {
    let (ast, errors) = animatix_syntax::parser::parse_source(src);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let ast = ast.expect("parsed AST");
    let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
    assert!(
        report.diagnostics.is_empty(),
        "unexpected build diagnostics: {:?}",
        report.diagnostics
    );
    let dims = SceneDimensions { width, height };
    let pending = renderer
        .begin_frame_with_debug(&report.output, 0.0, dims, DebugRenderOptions::default())
        .expect("begin_frame");
    renderer.wait_frame(pending).expect("wait_frame")
}

#[test]
fn offscreen_mask_feather_and_alpha_luminance_mattes_modulate_pixels() {
    let mut renderer = match OffscreenRenderer::new() {
        Ok(r) => r,
        Err(_) => {
            animatix_render::testing::skip_if_no_gpu();
            return;
        },
    };

    // 1. Soft edge feathering produces monotonic intermediate intensities across the clip edge.
    let feathered_src = r#"
config { canvas_size: (256, 256) }
#0s
bg: Rect((256, 256)), at: (128, 128), color: #000000, stroke_width: 0
soft: Mask, at: (128, 128), feather: 24 {
    @clip {
        Rect((120, 120)), stroke_width: 0
    }
    fill_plate: Rect((240, 240)), color: #ffffff, stroke_width: 0
}
"#;
    let frame = render_amx(&mut renderer, feathered_src, 256, 256);
    let center = pixel_at(&frame, 128, 128)[0];
    let boundary = pixel_at(&frame, 188, 128)[0];
    let far_outside = pixel_at(&frame, 240, 128)[0];
    assert!(center > 235, "center inside feathered mask should stay bright, got {center}");
    assert!(
        (60..=195).contains(&boundary),
        "feathered boundary should have intermediate intensity, got {boundary}"
    );
    assert!(
        far_outside < 10,
        "far outside feathered mask should decay to black, got {far_outside}"
    );

    // 2. Alpha vs Luminance matte: an opaque near-black matte (#101010, alpha=1.0)
    //    passes full content under `mask_mode: alpha`, but blocks content under `mask_mode: luminance`!
    let alpha_vs_luma_src = r#"
config { canvas_size: (256, 128) }
#0s
bg: Rect((256, 128)), at: (128, 64), color: #000000, stroke_width: 0
left_alpha: Mask, at: (64, 64), mask_mode: alpha {
    @clip {
        matte_a: Rect((80, 80)), color: #101010, stroke_width: 0
    }
    plate_a: Rect((80, 80)), color: #ff0000, stroke_width: 0
}
right_luma: Mask, at: (192, 64), mask_mode: luminance {
    @clip {
        matte_l: Rect((80, 80)), color: #101010, stroke_width: 0
    }
    plate_l: Rect((80, 80)), color: #ff0000, stroke_width: 0
}
"#;
    let matte_frame = render_amx(&mut renderer, alpha_vs_luma_src, 256, 128);
    let left_red = pixel_at(&matte_frame, 64, 64)[0];
    let right_red = pixel_at(&matte_frame, 192, 64)[0];
    assert!(
        left_red > 230,
        "opaque dark matte under mask_mode: alpha must keep full red, got {left_red}"
    );
    assert!(
        right_red < 30,
        "opaque dark matte under mask_mode: luminance must suppress red, got {right_red}"
    );
}

#[test]
fn offscreen_non_rectangular_mask_clips_backdrop_blur_region() {
    let mut renderer = match OffscreenRenderer::new() {
        Ok(r) => r,
        Err(_) => {
            animatix_render::testing::skip_if_no_gpu();
            return;
        },
    };

    let src = r#"
config { canvas_size: (256, 256) }
#0s
bg: Rect((256, 256)), at: (128, 128), color: #000000, stroke_width: 0
for i in range(0, 16) {
    stripe[i]: Rect((8, 256)), at: (i * 16 + 4, 128), color: #ffffff, stroke_width: 0
}
circular_frost: Mask, at: (128, 128) {
    @clip {
        Circle(70)
    }
    panel: Filter, size: (200, 200) {
        frost: BackdropBlur, radius: 18
    }
}
"#;
    let frame = render_amx(&mut renderer, src, 256, 256);

    let blurred_inside = pixel_at(&frame, 140, 128)[0];
    assert!(
        (55..=200).contains(&blurred_inside),
        "inside circular mask, BackdropBlur must mix white & black stripes, got {blurred_inside}"
    );

    let sharp_white_corner = pixel_at(&frame, 36, 48)[0];
    let sharp_black_corner = pixel_at(&frame, 44, 48)[0];
    assert!(
        sharp_white_corner > 245,
        "white stripe in Backdrop box corner outside circular Mask leaked blur: {sharp_white_corner}"
    );
    assert!(
        sharp_black_corner < 10,
        "black stripe in Backdrop box corner outside circular Mask leaked blur: {sharp_black_corner}"
    );
}
