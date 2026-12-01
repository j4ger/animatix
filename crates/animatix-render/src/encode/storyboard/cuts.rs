use std::path::Path;

use animatix::composition::Composition;
use animatix::time::frame_seconds;
use animatix::timeline::DebugRenderOptions;

use super::{
    ExportError, PanelMeta, StoryboardSettings, fit_frame_to_tile, render_composition_panels,
    validate_storyboard_settings,
};
use crate::encode::video_chapters::video_chapter_frame_ranges;

/// Render adjacent output frames around chapter boundaries, then each chapter's midpoint.
/// Sampling uses the full export duration, including its final hold, and renders incoming blends.
pub fn render_storyboard_cuts(
    composition: &Composition,
    fps: u32,
    duration_s: f64,
    settings: &StoryboardSettings,
    output_file: &Path,
    debug_options: DebugRenderOptions,
) -> Result<usize, ExportError> {
    let panels = cut_panels(composition, fps, duration_s)?;
    let mut settings = settings.clone();
    settings.cols = Some(panels.len().min(2));
    settings.header_height = 44;
    validate_storyboard_settings(&settings)?;
    render_composition_panels(
        composition,
        &settings,
        &panels,
        output_file,
        debug_options,
        |frame| fit_frame_to_tile(frame, &settings),
    )
}

fn cut_panels(
    composition: &Composition,
    fps: u32,
    duration_s: f64,
) -> Result<Vec<PanelMeta>, ExportError> {
    let ranges = video_chapter_frame_ranges(composition, fps, duration_s)?;
    // Ranges without an output frame cannot contribute either side of a visible cut.
    let chapters: Vec<_> = ranges
        .into_iter()
        .enumerate()
        .filter(|(_, (_, range))| !range.is_empty())
        .collect();
    if chapters.is_empty() {
        return Err(ExportError::Internal("No chapter frames to review".into()));
    }
    let panel = |role: &str, index: usize, name: &str, frame: u32| {
        let time_s = frame_seconds(frame, f64::from(fps));
        PanelMeta {
            time_s,
            label: format!("{role} {time_s:.3}s (f{frame})\n#{} {name}", index + 1),
        }
    };
    let mut panels = Vec::new();
    for pair in chapters.windows(2) {
        let (previous, (from, outgoing)) = pair[0];
        let (next, (to, incoming)) = pair[1];
        panels.push(panel("Before", previous, from, outgoing.end_frame() - 1));
        panels.push(panel("At cut", next, to, incoming.start_frame()));
    }
    for (index, (name, range)) in chapters {
        panels.push(panel("Mid", index, name, range.start_frame() + range.len() / 2));
    }
    Ok(panels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix::composition::BuildTarget;

    fn build(source: &str) -> Composition {
        let (stmts, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let result = BuildTarget::build_with_options(
            &stmts.unwrap(),
            &Default::default(),
            None,
            Default::default(),
        );
        assert!(!result.diagnostics.iter().any(|d| d.is_error()), "{:?}", result.diagnostics);
        let BuildTarget::MultiScene(composition) = result.output else {
            panic!("expected a composition")
        };
        composition
    }

    #[test]
    fn samples_adjacent_encoded_frames_in_playback_order_then_midpoints() {
        let comp = build(concat!(
            "# First\nconfig { duration: 0.85 }\nplay Middle [fade, 200ms]\n",
            "# Last\nconfig { duration: 0.8 }\n",
            "# Middle\nconfig { duration: 0.8 }\nplay Last [fade, 200ms]\n",
        ));
        let panels = cut_panels(&comp, 10, comp.global_duration_s).unwrap();
        assert_eq!(
            panels.iter().map(|p| p.time_s).collect::<Vec<_>>(),
            [0.6, 0.7, 1.2, 1.3, 0.3, 1.0, 1.7]
        );
        assert_eq!(panels[0].label, "Before 0.600s (f6)\n#1 First");
        assert_eq!(panels[1].label, "At cut 0.700s (f7)\n#2 Middle");
        assert_eq!(panels[6].label, "Mid 1.700s (f17)\n#3 Last");
        assert!(comp.evaluate(panels[1].time_s).2.is_some());
    }

    #[test]
    fn tied_starts_and_single_frame_chapters_only_show_observable_frames() {
        let comp = build(concat!(
            "# Skipped\nconfig { duration: 0.1 }\nplay Brief [fade, 100ms]\n",
            "# Brief\nconfig { duration: 0.02 }\n",
            "# End\nconfig { duration: 0.15 }\n",
        ));
        let panels = cut_panels(&comp, 10, comp.global_duration_s).unwrap();
        assert_eq!(panels.iter().map(|p| p.time_s).collect::<Vec<_>>(), [0., 0.1, 0., 0.1]);
        assert_eq!(panels[0].label, "Before 0.000s (f0)\n#2 Brief");
        let single = build("# Only\nconfig { duration: 1 }\n");
        let panels = cut_panels(&single, 10, single.global_duration_s).unwrap();
        assert_eq!(panels.len(), 1);
        assert_eq!(panels[0].label, "Mid 0.500s (f5)\n#1 Only");
    }
}
