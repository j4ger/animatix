//! Single-frame export of timelines or compositions via the `image` crate.

use std::sync::atomic::{AtomicBool, Ordering};

use animatix::composition::Composition;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use tracing::info;

use crate::encode::{ExportError, ExportOptions};
use crate::offscreen::OffscreenRenderer;

/// Render a single timeline to a PNG image at the given time with default debug
/// options.
pub fn render_image_timeline(
    timeline: Timeline,
    width: u32,
    height: u32,
    time: f64,
    output_file: &std::path::Path,
) -> Result<(), ExportError> {
    render_image_timeline_with_options(
        timeline,
        width,
        height,
        time,
        output_file,
        DebugRenderOptions::default(),
        ExportOptions::default(),
    )
}

/// Render a single timeline to a PNG image at the given time.
pub fn render_image_timeline_with_options(
    timeline: Timeline,
    width: u32,
    height: u32,
    time: f64,
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
) -> Result<(), ExportError> {
    render_image_timeline_with_options_and_grayscale(
        timeline,
        width,
        height,
        time,
        output_file,
        debug_options,
        options,
        false,
    )
}

/// Render a single timeline to an image at the given time, optionally
/// converting the rendered RGB channels to grayscale before encoding.
///
/// The alpha channel is preserved. Existing callers can continue using
/// [`render_image_timeline_with_options`] for color output.
pub fn render_image_timeline_with_options_and_grayscale(
    timeline: Timeline,
    width: u32,
    height: u32,
    time: f64,
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
    grayscale: bool,
) -> Result<(), ExportError> {
    check_cancelled(options.cancel)?;
    let mut renderer = OffscreenRenderer::new_strict().map_err(ExportError::RendererCreation)?;
    let dims = SceneDimensions { width, height };
    let frame = if options.settings.transparent {
        let prev = timeline.transparent_background();
        timeline.set_transparent_background(true);
        let eval_res =
            OffscreenRenderer::evaluate_canvas_scene(&timeline, time, dims, debug_options, true);
        timeline.set_transparent_background(prev);
        let (scene, logical) = eval_res.map_err(|e| ExportError::FrameRender {
            frame: 0,
            message: e,
        })?;
        let pending = renderer
            .begin_canvas_scene_with_transparency(&scene, logical, dims, true)
            .map_err(|e| ExportError::FrameRender {
                frame: 0,
                message: e,
            })?;
        renderer.wait_frame(pending).map_err(|e| ExportError::FrameRender {
            frame: 0,
            message: e,
        })?
    } else {
        renderer.render_canvas(&timeline, time, dims, debug_options).map_err(|e| {
            ExportError::FrameRender {
                frame: 0,
                message: e,
            }
        })?
    };
    save_rendered_image(
        frame.width,
        frame.height,
        &frame.rgba,
        output_file,
        grayscale,
        options.cancel,
    )?;
    // Headless clients need frame diagnostics on stderr (e.g. plot errors or filter fallbacks).
    for diagnostic in timeline.runtime_diagnostics() {
        let location = diagnostic
            .location
            .subject
            .clone()
            .map(|s| format!(" [{s}]"))
            .unwrap_or_default();
        tracing::warn!("[{}] {}{location}", diagnostic.severity, diagnostic.message);
    }
    Ok(())
}

/// Render a multi-scene composition to a PNG image at the given time.
///
/// This single-frame entry point does not take progress or cancellation callbacks.
pub fn render_image_composition(
    composition: &Composition,
    width: u32,
    height: u32,
    time: f64,
    output_file: &std::path::Path,
) -> Result<(), ExportError> {
    render_image_composition_with_grayscale(composition, width, height, time, output_file, false)
}

/// Render a multi-scene composition to an image, optionally converting its
/// final composited RGB channels to grayscale before encoding.
///
/// Transitions are rendered and composited before this conversion. The alpha
/// channel is preserved. Existing callers can continue using
/// [`render_image_composition`] for color output.
pub fn render_image_composition_with_grayscale(
    composition: &Composition,
    width: u32,
    height: u32,
    time: f64,
    output_file: &std::path::Path,
    grayscale: bool,
) -> Result<(), ExportError> {
    render_image_composition_with_options_and_grayscale(
        composition,
        width,
        height,
        time,
        output_file,
        ExportOptions::default(),
        grayscale,
    )
}

/// Render and encode a composition still with optional cancellation.
pub fn render_image_composition_with_options_and_grayscale(
    composition: &Composition,
    width: u32,
    height: u32,
    time: f64,
    output_file: &std::path::Path,
    options: ExportOptions<'_>,
    grayscale: bool,
) -> Result<(), ExportError> {
    check_cancelled(options.cancel)?;
    if !composition.has_scenes() {
        return Err(ExportError::FrameRender {
            frame: 0,
            message: "Composition has no scenes to render".into(),
        });
    }

    let mut renderer = OffscreenRenderer::new_strict().map_err(ExportError::RendererCreation)?;
    let (scene_name, local_time_s, transition_blend) = composition.evaluate(time);

    let dims = SceneDimensions { width, height };

    let frame = if let Some(blend) = transition_blend {
        let from_scene =
            composition
                .scenes
                .get(&blend.from_scene)
                .ok_or_else(|| ExportError::FrameRender {
                    frame: 0,
                    message: format!("From scene '{}' not found in composition", blend.from_scene),
                })?;
        let to_scene =
            composition
                .scenes
                .get(&blend.to_scene)
                .ok_or_else(|| ExportError::FrameRender {
                    frame: 0,
                    message: format!("To scene '{}' not found in composition", blend.to_scene),
                })?;
        let prev_from = from_scene.timeline.transparent_background();
        let prev_to = to_scene.timeline.transparent_background();
        if options.settings.transparent {
            from_scene.timeline.set_transparent_background(true);
            to_scene.timeline.set_transparent_background(true);
        }
        let trans_res = renderer.render_canvas_transition(
            &from_scene.timeline,
            blend.from_local,
            &to_scene.timeline,
            blend.to_local,
            blend.progress as f32,
            blend.id.clone(),
            blend.easing,
            dims,
            DebugRenderOptions::default(),
        );
        if options.settings.transparent {
            from_scene.timeline.set_transparent_background(prev_from);
            to_scene.timeline.set_transparent_background(prev_to);
        }
        trans_res.map_err(|e| ExportError::FrameRender {
            frame: 0,
            message: e,
        })?
    } else {
        let scene =
            composition.scenes.get(&scene_name).ok_or_else(|| ExportError::FrameRender {
                frame: 0,
                message: format!("Scene '{}' not found in composition", scene_name),
            })?;

        if options.settings.transparent {
            let prev = scene.timeline.transparent_background();
            scene.timeline.set_transparent_background(true);
            let eval_res = OffscreenRenderer::evaluate_canvas_scene(
                &scene.timeline,
                local_time_s,
                dims,
                DebugRenderOptions::default(),
                true,
            );
            scene.timeline.set_transparent_background(prev);
            let (evaluated, logical) = eval_res.map_err(|e| ExportError::FrameRender {
                frame: 0,
                message: e,
            })?;
            let pending = renderer
                .begin_canvas_scene_with_transparency(&evaluated, logical, dims, true)
                .map_err(|e| ExportError::FrameRender {
                    frame: 0,
                    message: e,
                })?;
            renderer.wait_frame(pending).map_err(|e| ExportError::FrameRender {
                frame: 0,
                message: e,
            })?
        } else {
            renderer
                .render_canvas(&scene.timeline, local_time_s, dims, DebugRenderOptions::default())
                .map_err(|e| ExportError::FrameRender {
                    frame: 0,
                    message: e,
                })?
        }
    };

    save_rendered_image(
        frame.width,
        frame.height,
        &frame.rgba,
        output_file,
        grayscale,
        options.cancel,
    )
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), ExportError> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(ExportError::Cancelled);
    }
    Ok(())
}

fn save_rendered_image(
    width: u32,
    height: u32,
    rgba: &[u8],
    output_file: &std::path::Path,
    grayscale: bool,
    cancel: Option<&AtomicBool>,
) -> Result<(), ExportError> {
    check_cancelled(cancel)?;
    let format = image::ImageFormat::from_path(output_file).map_err(|_| {
        ExportError::ImageEncode(format!(
            "Choose a raster filename such as frame.png or frame.webp for '{}'.",
            output_file.display()
        ))
    })?;
    let img = image_for_output(width, height, rgba, grayscale)?;
    let encoded = if format == image::ImageFormat::Jpeg {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(img).to_rgb8())
    } else {
        image::DynamicImage::ImageRgba8(img)
    };
    let save_directly = || {
        if let Some(parent) = output_file.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        encoded
            .save_with_format(output_file, format)
            .map_err(|e| ExportError::ImageEncode(e.to_string()))
    };
    #[cfg(not(target_arch = "wasm32"))]
    match cancel {
        Some(cancel) => write_still(output_file, Some(cancel), |writer| {
            encoded
                .write_to(writer, format)
                .map_err(|e| ExportError::ImageEncode(e.to_string()))
        }),
        None => save_directly(),
    }?;
    #[cfg(target_arch = "wasm32")]
    save_directly()?;
    info!("Image saved to {}", output_file.display());
    Ok(())
}

/// Keep the destination untouched until encoding succeeds and cancellation
/// has been checked again. The temporary file lives on the same filesystem.
#[cfg(not(target_arch = "wasm32"))]
fn write_still(
    destination: &std::path::Path,
    cancel: Option<&AtomicBool>,
    encode: impl FnOnce(&mut std::io::BufWriter<&mut std::fs::File>) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    use std::io::Write;
    check_cancelled(cancel)?;
    let mut output = super::output::StagedOutput::new(destination, ".animatix-still-", "")?;
    let mut writer = std::io::BufWriter::new(output.file());
    encode(&mut writer)?;
    writer.flush()?;
    drop(writer);
    output.finish(cancel)
}

fn image_for_output(
    width: u32,
    height: u32,
    rgba: &[u8],
    grayscale: bool,
) -> Result<image::RgbaImage, ExportError> {
    let mut img = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| ExportError::ImageEncode("Failed to create image buffer".into()))?;
    if grayscale {
        grayscale_rgba(&mut img);
    }
    Ok(img)
}

fn grayscale_rgba(rgba: &mut image::RgbaImage) {
    for pixel in rgba.pixels_mut() {
        let [red, green, blue, alpha] = pixel.0;
        // Match Pillow's ImageOps.grayscale RGB conversion, including its
        // fixed-point coefficients and rounding, while retaining source alpha.
        let gray = ((u32::from(red) * 19_595
            + u32::from(green) * 38_470
            + u32::from(blue) * 7_471
            + 32_768)
            >> 16) as u8;
        *pixel = image::Rgba([gray, gray, gray, alpha]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grayscale_matches_pillow_rgb_weights_and_preserves_alpha() {
        let source = [
            255, 0, 0, 0, // transparent red
            0, 255, 0, 37, // translucent green
            0, 0, 255, 128, // translucent blue
            100, 150, 200, 64, // mixed color
            255, 255, 255, 255,
        ];
        let mut image = image::RgbaImage::from_raw(5, 1, source.to_vec()).unwrap();

        grayscale_rgba(&mut image);

        assert_eq!(
            image.as_raw(),
            &[
                76, 76, 76, 0, 150, 150, 150, 37, 29, 29, 29, 128, 141, 141, 141, 64, 255, 255,
                255, 255,
            ]
        );
    }

    #[test]
    fn color_output_keeps_source_rgba_unchanged() {
        let source = [12, 95, 201, 0, 31, 143, 220, 77];

        let image = image_for_output(2, 1, &source, false).unwrap();

        assert_eq!(image.as_raw(), &source);
    }

    #[test]
    fn vector_output_names_report_the_available_raster_formats() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.svg");
        let err = save_rendered_image(1, 1, &[255; 4], &path, false, None).unwrap_err();
        assert!(err.to_string().contains("frame.png or frame.webp"));
        assert!(!path.exists());
    }

    #[test]
    fn still_cancelled_after_encoding_never_publishes_or_leaves_a_temporary_file() {
        let root = tempfile::tempdir().unwrap();
        let existing = root.path().join("existing.png");
        let missing = root.path().join("new.webp");
        let original = image::RgbaImage::from_pixel(1, 1, image::Rgba([12, 67, 89, 255]));
        original.save(&existing).unwrap();
        let bytes = std::fs::read(&existing).unwrap();
        let next = image::RgbaImage::from_pixel(1, 1, image::Rgba([90, 24, 21, 255]));

        for path in [&existing, &missing] {
            let cancel = AtomicBool::new(false);
            let err = write_still(path, Some(&cancel), |writer| {
                next.write_to(writer, image::ImageFormat::from_path(path).unwrap()).unwrap();
                cancel.store(true, Ordering::Relaxed);
                Ok(())
            })
            .unwrap_err();
            assert!(matches!(err, ExportError::Cancelled));
        }

        assert_eq!(std::fs::read(&existing).unwrap(), bytes);
        assert!(!missing.exists());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn completed_still_atomically_replaces_existing_output() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("frame.png");
        save_rendered_image(1, 1, &[222, 125, 87, 255], &path, false, None).unwrap();
        let cancel = AtomicBool::new(false);
        save_rendered_image(1, 1, &[15, 35, 255, 255], &path, false, Some(&cancel)).unwrap();
        assert_eq!(image::open(&path).unwrap().to_rgba8().get_pixel(0, 0).0, [15, 35, 255, 255]);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn staged_still_keeps_existing_and_new_file_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let existing = root.path().join("existing.png");
        let missing = root.path().join("new.png");
        let ordinary = root.path().join("ordinary");
        std::fs::write(&existing, b"old").unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::fs::write(&ordinary, b"default").unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let cancel = AtomicBool::new(false);
        for path in [&existing, &missing] {
            save_rendered_image(1, 1, &[0; 4], path, false, Some(&cancel)).unwrap();
        }
        assert_eq!(mode(&existing), 0o640);
        assert_eq!(mode(&missing), mode(&ordinary));
    }

    #[cfg(unix)]
    #[test]
    fn staged_still_writes_through_an_existing_output_symlink() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("actual.png");
        let output = root.path().join("linked.png");
        std::fs::write(&target, b"old").unwrap();
        symlink("actual.png", &output).unwrap();
        let cancel = AtomicBool::new(false);
        save_rendered_image(1, 1, &[15, 35, 255, 255], &output, false, Some(&cancel)).unwrap();
        assert_eq!(std::fs::read_link(output).unwrap(), std::path::Path::new("actual.png"));
        assert_eq!(image::open(target).unwrap().to_rgba8().get_pixel(0, 0).0, [15, 35, 255, 255]);
    }

    #[test]
    fn grayscale_png_and_webp_keep_alpha_and_gray_channels_equal() {
        let source = [255, 0, 0, 0, 100, 150, 200, 83];
        let root = tempfile::tempdir().unwrap();

        for extension in ["png", "webp"] {
            let output = root.path().join(format!("frame.{extension}"));
            save_rendered_image(2, 1, &source, &output, true, None).unwrap();
            let decoded = image::open(&output).unwrap().to_rgba8();
            assert_eq!(decoded.get_pixel(0, 0).0, [76, 76, 76, 0]);
            let pixel = decoded.get_pixel(1, 0).0;
            assert_eq!(pixel[0], pixel[1]);
            assert_eq!(pixel[1], pixel[2]);
            assert_eq!(pixel[3], 83);
        }
    }
}
