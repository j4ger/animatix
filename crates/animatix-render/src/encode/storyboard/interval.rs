use std::path::Path;

use super::{
    BuildTarget, DebugRenderOptions, ExportError, OffscreenRenderer, RenderedFrame,
    StoryboardSettings, assemble_and_save_grid, build_panel_metadata, fit_frame_to_tile,
    render_target_sample, validate_storyboard_settings,
};

/// Render chronological candidates across one interval. Keep the opening and rest,
/// collapse consecutive identical tiles, and spread the remaining slots over distinct
/// interiors. Prefer interiors meeting the caller's ink threshold when any qualify.
pub fn render_storyboard_interval(
    target: &BuildTarget,
    settings: &StoryboardSettings,
    max_frames: usize,
    output_file: &Path,
    debug: DebugRenderOptions,
    interior_has_ink: impl Fn(&RenderedFrame) -> bool,
) -> Result<usize, ExportError> {
    validate_storyboard_settings(settings)?;
    if settings.times.is_empty() || max_frames == 0 {
        return Err(ExportError::Internal(
            "A storyboard interval requires at least one sample".into(),
        ));
    }
    let mut renderer = OffscreenRenderer::new().map_err(ExportError::RendererCreation)?;
    let mut samples: Vec<(f64, RenderedFrame, bool)> = Vec::new();
    for (idx, &time) in settings.times.iter().enumerate() {
        let frame = render_target_sample(
            &mut renderer,
            target,
            time,
            target.canvas_dimensions(),
            debug,
            idx,
        )?;
        let tile = fit_frame_to_tile(frame, settings)?;
        if let Some((previous_time, previous_tile, _)) = samples.last_mut()
            && previous_tile.rgba == tile.rgba
        {
            if idx + 1 == settings.times.len() {
                *previous_time = time;
            }
            continue;
        }
        let has_ink = interior_has_ink(&tile);
        samples.push((time, tile, has_ink));
    }
    let last = samples.len() - 1;
    let has_ink = samples.iter().skip(1).take(last.saturating_sub(1)).any(|(_, _, ink)| *ink);
    let eligible: Vec<_> = samples
        .into_iter()
        .enumerate()
        .filter(|(i, (_, _, ink))| *i == 0 || *i == last || !has_ink || *ink)
        .map(|(_, (time, tile, _))| (time, tile))
        .collect();
    let count = max_frames.min(eligible.len());
    let mut times = Vec::with_capacity(count);
    let mut frames = Vec::with_capacity(count);
    for i in 0..count {
        let index = if count == 1 {
            eligible.len() - 1
        } else {
            i * (eligible.len() - 1) / (count - 1)
        };
        let (time, frame) = &eligible[index];
        times.push(*time);
        frames.push(frame.clone());
    }
    let panels = build_panel_metadata(&times, target.duration_s(), None);
    assemble_and_save_grid(settings, &panels, &frames, output_file)?;
    Ok(count)
}
