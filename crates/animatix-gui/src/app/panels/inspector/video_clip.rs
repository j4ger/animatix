//! Dedicated read-only `Video` clip metadata card for the Inspector.

use animatix::timeline::video::VideoClipInfo;

use super::read_only::value_rows;
use crate::app::i18n::text;

/// Render probed stream metadata and clip trim/rate settings for a `Video` actor.
pub(super) fn video_clip_card(clip: &VideoClipInfo, ui: &mut egui::Ui) {
    ui.add_space(10.0);
    ui.strong(text(ui, "gui-inspector-video-clip"));

    let meta = &clip.metadata;
    let fit = if clip.cover { "cover" } else { "contain" };
    let end_behavior = if clip.hold { "hold" } else { "hide" };
    let mut rows = vec![
        ("gui-inspector-video-source", clip.source.clone()),
        (
            "gui-inspector-video-resolution",
            format!("{} × {}", meta.display_size[0], meta.display_size[1]),
        ),
        (
            "gui-inspector-video-stream-duration",
            format!("{:.3} s", meta.duration_s),
        ),
        (
            "gui-inspector-video-timeline-range",
            format!("{:.3} s – {:.3} s", clip.start_s, clip.end_s),
        ),
        (
            "gui-inspector-video-trim-range",
            format!("{:.3} s → {:.3} s", clip.in_point_s, clip.out_point_s),
        ),
        (
            "gui-inspector-video-rate",
            format!("{:.2}×", clip.playback_rate),
        ),
        (
            "gui-inspector-video-fit-end",
            format!("{fit} · {end_behavior}"),
        ),
    ];

    if let Some(fps) = meta.fps {
        rows.push(("gui-inspector-video-fps", format!("{fps:.2} fps")));
    }
    if let Some(frames) = meta.nb_frames {
        rows.push(("gui-inspector-video-frames", frames.to_string()));
    }
    if meta.video_codec.is_some() || meta.audio_codec.is_some() {
        let v_codec = meta.video_codec.as_deref().unwrap_or("—");
        let a_codec = meta
            .audio_codec
            .as_deref()
            .or_else(|| meta.audio_start_s.map(|_| "audio"))
            .unwrap_or("none");
        rows.push(("gui-inspector-video-codecs", format!("{v_codec} / {a_codec}")));
    }
    if let Some(deg) = meta.rotation_deg
        && deg != 0
    {
        rows.push(("gui-inspector-video-rotation", format!("{deg}°")));
    }

    value_rows(ui, rows);
}
