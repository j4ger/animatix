//! Evaluating one timeline frame and drawing it into a target view.

use std::fmt::Write as _;

use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};

/// Evaluate and draw one timeline using Vello GPU.
/// Its `SceneRecorder` preserves content and backdrop filters in scene order; the
/// frame renderer applies them while rasterizing the neutral scene.
pub(crate) fn render_timeline_into_frame_gpu(
    frame_gpu: &mut crate::frame_gpu::FrameGpu,
    timeline: &Timeline,
    time_s: f64,
    dimensions: SceneDimensions,
    debug_options: DebugRenderOptions,
    view: &wgpu::TextureView,
    raster: kurbo::Affine,
    suppressed_actors: &[String],
    omit: &[&str],
    strict_frame_errors: bool,
) -> Result<(), String> {
    let mut recorder = crate::frame_gpu::SceneRecorder;
    let mut backend: Option<&mut dyn animatix::timeline::effects::FilterBackend> =
        Some(&mut recorder);
    let program = timeline.evaluate_program_with_paint_omissions(
        time_s,
        dimensions,
        debug_options,
        &mut backend,
        suppressed_actors,
        omit,
    );
    check_frame_diagnostics(&program, strict_frame_errors)?;
    if timeline.transparent_background() {
        frame_gpu.render_into(&program.scene, view, raster)
    } else {
        frame_gpu.render_frame_into(&program.scene, view, raster)
    }
}

pub(super) fn check_frame_diagnostics(
    program: &animatix::timeline::scene_program::SceneProgram,
    strict_frame_errors: bool,
) -> Result<(), String> {
    if let Some(diagnostic) = program.diagnostics.iter().find(|item| {
        item.is_error()
            && (strict_frame_errors
                || item.code == animatix_syntax::diagnostics::DiagnosticCode::VideoClipFailure)
    }) {
        let mut message = diagnostic.message.clone();
        if let Some(path) = &diagnostic.location.path {
            let _ = write!(message, " ({})", path.display());
        }
        if let Some(line) = diagnostic.location.line {
            let _ = write!(
                message,
                " at line {line}, column {}",
                diagnostic.location.column.unwrap_or(1)
            );
        }
        if let Some(subject) = &diagnostic.location.subject {
            let _ = write!(message, " [{subject}]");
        }
        return Err(message);
    }
    Ok(())
}
