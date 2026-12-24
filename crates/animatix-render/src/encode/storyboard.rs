//! Contact sheets for comparing cue timing, transitions, and resting frames.

use animatix::composition::{BuildTarget, Composition};
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use tracing::info;

mod cuts;
mod interval;
pub use cuts::render_storyboard_cuts;
pub use interval::render_storyboard_interval;

use super::ExportError;
use crate::offscreen::{OffscreenRenderer, RenderedFrame};

/// 5x7 ASCII bitmap font (32–126), one column per byte with the low bit at the top.
#[rustfmt::skip]
const FONT_5X7: [[u8; 5]; 95] = [
    [0x00, 0x00, 0x00, 0x00, 0x00], // 32 ' '
    [0x00, 0x00, 0x5F, 0x00, 0x00], // 33 '!'
    [0x00, 0x07, 0x00, 0x07, 0x00], // 34 '"'
    [0x14, 0x7F, 0x14, 0x7F, 0x14], // 35 '#'
    [0x24, 0x2A, 0x7F, 0x2A, 0x12], // 36 '$'
    [0x23, 0x13, 0x08, 0x64, 0x62], // 37 '%'
    [0x36, 0x49, 0x55, 0x22, 0x50], // 38 '&'
    [0x00, 0x05, 0x03, 0x00, 0x00], // 39 '\''
    [0x00, 0x1C, 0x22, 0x41, 0x00], // 40 '('
    [0x00, 0x41, 0x22, 0x1C, 0x00], // 41 ')'
    [0x14, 0x08, 0x3E, 0x08, 0x14], // 42 '*'
    [0x08, 0x08, 0x3E, 0x08, 0x08], // 43 '+'
    [0x00, 0x50, 0x30, 0x00, 0x00], // 44 ','
    [0x08, 0x08, 0x08, 0x08, 0x08], // 45 '-'
    [0x00, 0x60, 0x60, 0x00, 0x00], // 46 '.'
    [0x20, 0x10, 0x08, 0x04, 0x02], // 47 '/'
    [0x3E, 0x51, 0x49, 0x45, 0x3E], // 48 '0'
    [0x00, 0x42, 0x7F, 0x40, 0x00], // 49 '1'
    [0x42, 0x61, 0x51, 0x49, 0x46], // 50 '2'
    [0x21, 0x41, 0x45, 0x4B, 0x31], // 51 '3'
    [0x18, 0x14, 0x12, 0x7F, 0x10], // 52 '4'
    [0x27, 0x45, 0x45, 0x45, 0x39], // 53 '5'
    [0x3C, 0x4A, 0x49, 0x49, 0x30], // 54 '6'
    [0x01, 0x71, 0x09, 0x05, 0x03], // 55 '7'
    [0x36, 0x49, 0x49, 0x49, 0x36], // 56 '8'
    [0x06, 0x49, 0x49, 0x29, 0x1E], // 57 '9'
    [0x00, 0x36, 0x36, 0x00, 0x00], // 58 ':'
    [0x00, 0x56, 0x36, 0x00, 0x00], // 59 ';'
    [0x08, 0x14, 0x22, 0x41, 0x00], // 60 '<'
    [0x14, 0x14, 0x14, 0x14, 0x14], // 61 '='
    [0x00, 0x41, 0x22, 0x14, 0x08], // 62 '>'
    [0x02, 0x01, 0x51, 0x09, 0x06], // 63 '?'
    [0x32, 0x49, 0x79, 0x41, 0x3E], // 64 '@'
    [0x7E, 0x11, 0x11, 0x11, 0x7E], // 65 'A'
    [0x7F, 0x49, 0x49, 0x49, 0x36], // 66 'B'
    [0x3E, 0x41, 0x41, 0x41, 0x22], // 67 'C'
    [0x7F, 0x41, 0x41, 0x22, 0x1C], // 68 'D'
    [0x7F, 0x49, 0x49, 0x49, 0x41], // 69 'E'
    [0x7F, 0x09, 0x09, 0x09, 0x01], // 70 'F'
    [0x3E, 0x41, 0x49, 0x49, 0x7A], // 71 'G'
    [0x7F, 0x08, 0x08, 0x08, 0x7F], // 72 'H'
    [0x00, 0x41, 0x7F, 0x41, 0x00], // 73 'I'
    [0x20, 0x40, 0x41, 0x3F, 0x01], // 74 'J'
    [0x7F, 0x08, 0x14, 0x22, 0x41], // 75 'K'
    [0x7F, 0x40, 0x40, 0x40, 0x40], // 76 'L'
    [0x7F, 0x02, 0x0C, 0x02, 0x7F], // 77 'M'
    [0x7F, 0x04, 0x08, 0x10, 0x7F], // 78 'N'
    [0x3E, 0x41, 0x41, 0x41, 0x3E], // 79 'O'
    [0x7F, 0x09, 0x09, 0x09, 0x06], // 80 'P'
    [0x3E, 0x41, 0x51, 0x21, 0x5E], // 81 'Q'
    [0x7F, 0x09, 0x19, 0x29, 0x46], // 82 'R'
    [0x46, 0x49, 0x49, 0x49, 0x31], // 83 'S'
    [0x01, 0x01, 0x7F, 0x01, 0x01], // 84 'T'
    [0x3F, 0x40, 0x40, 0x40, 0x3F], // 85 'U'
    [0x1F, 0x20, 0x40, 0x20, 0x1F], // 86 'V'
    [0x3F, 0x40, 0x38, 0x40, 0x3F], // 87 'W'
    [0x63, 0x14, 0x08, 0x14, 0x63], // 88 'X'
    [0x07, 0x08, 0x70, 0x08, 0x07], // 89 'Y'
    [0x61, 0x51, 0x49, 0x45, 0x43], // 90 'Z'
    [0x00, 0x7F, 0x41, 0x41, 0x00], // 91 '['
    [0x02, 0x04, 0x08, 0x10, 0x20], // 92 '\\'
    [0x00, 0x41, 0x41, 0x7F, 0x00], // 93 ']'
    [0x04, 0x02, 0x01, 0x02, 0x04], // 94 '^'
    [0x40, 0x40, 0x40, 0x40, 0x40], // 95 '_'
    [0x00, 0x01, 0x02, 0x04, 0x00], // 96 '`'
    [0x20, 0x54, 0x54, 0x54, 0x78], // 97 'a'
    [0x7F, 0x48, 0x44, 0x44, 0x38], // 98 'b'
    [0x38, 0x44, 0x44, 0x44, 0x20], // 99 'c'
    [0x38, 0x44, 0x44, 0x48, 0x7F], // 100 'd'
    [0x38, 0x54, 0x54, 0x54, 0x18], // 101 'e'
    [0x08, 0x7E, 0x09, 0x01, 0x02], // 102 'f'
    [0x0C, 0x52, 0x52, 0x52, 0x3E], // 103 'g'
    [0x7F, 0x08, 0x04, 0x04, 0x78], // 104 'h'
    [0x00, 0x44, 0x7D, 0x40, 0x00], // 105 'i'
    [0x20, 0x40, 0x44, 0x3D, 0x00], // 106 'j'
    [0x7F, 0x10, 0x28, 0x44, 0x00], // 107 'k'
    [0x00, 0x41, 0x7F, 0x40, 0x00], // 108 'l'
    [0x7C, 0x04, 0x18, 0x04, 0x78], // 109 'm'
    [0x7C, 0x08, 0x04, 0x04, 0x78], // 110 'n'
    [0x38, 0x44, 0x44, 0x44, 0x38], // 111 'o'
    [0x7C, 0x14, 0x14, 0x14, 0x08], // 112 'p'
    [0x08, 0x14, 0x14, 0x18, 0x7C], // 113 'q'
    [0x7C, 0x08, 0x04, 0x04, 0x08], // 114 'r'
    [0x48, 0x54, 0x54, 0x54, 0x20], // 115 's'
    [0x04, 0x3F, 0x44, 0x40, 0x20], // 116 't'
    [0x3C, 0x40, 0x40, 0x20, 0x7C], // 117 'u'
    [0x1C, 0x20, 0x40, 0x20, 0x1C], // 118 'v'
    [0x3C, 0x40, 0x30, 0x40, 0x3C], // 119 'w'
    [0x44, 0x28, 0x10, 0x28, 0x44], // 120 'x'
    [0x0C, 0x50, 0x50, 0x50, 0x3C], // 121 'y'
    [0x44, 0x64, 0x54, 0x4C, 0x44], // 122 'z'
    [0x00, 0x08, 0x36, 0x41, 0x00], // 123 '{'
    [0x00, 0x00, 0x77, 0x00, 0x00], // 124 '|'
    [0x00, 0x41, 0x36, 0x08, 0x00], // 125 '}'
    [0x08, 0x04, 0x08, 0x10, 0x08], // 126 '~'
];

/// Draw ASCII text onto an RGBA image buffer using the embedded 5x7 font.
fn draw_text_5x7(
    img: &mut image::RgbaImage,
    text: &str,
    width: u32,
    mut x: u32,
    y: u32,
    scale: u32,
    color: [u8; 4],
) {
    let (img_w, img_h) = img.dimensions();
    for ch in text.chars().take((width / (6 * scale)) as usize) {
        let code = ch as u32;
        if (32..=126).contains(&code) {
            let glyph = FONT_5X7[(code - 32) as usize];
            for (col, &col_bits) in glyph.iter().enumerate() {
                let px = x + (col as u32) * scale;
                for row in 0..7 {
                    if (col_bits & (1 << row)) != 0 {
                        let py = y + (row as u32) * scale;
                        for dx in 0..scale {
                            for dy in 0..scale {
                                if px + dx < img_w && py + dy < img_h {
                                    img.put_pixel(px + dx, py + dy, image::Rgba(color));
                                }
                            }
                        }
                    }
                }
            }
        }
        x += 6 * scale; // 5 columns + 1 column letter-spacing
    }
}

/// Configuration options for rendering a storyboard contact sheet.
#[derive(Debug, Clone)]
pub struct StoryboardSettings {
    /// Number of columns in the grid. If `None`, chosen automatically based on frame count.
    pub cols: Option<usize>,
    /// Tile width in pixels. Default: 480.
    pub tile_width: u32,
    /// Tile height in pixels. Default: 270.
    pub tile_height: u32,
    /// Native scene render resolution width. If specified and different from tile_width,
    /// frames are rendered at this width and downscaled smoothly to tile_width.
    pub render_width: Option<u32>,
    /// Native scene render resolution height. If specified and different from tile_height,
    /// frames are rendered at this height and downscaled smoothly to tile_height.
    pub render_height: Option<u32>,
    /// Timestamps in seconds to sample.
    pub times: Vec<f64>,
    /// Gutter between tiles in pixels. Default: 8.
    pub gutter: u32,
    /// Outer margin around the grid in pixels. Default: 12.
    pub margin: u32,
    /// Height of the header bar above each tile in pixels. Default: 24.
    pub header_height: u32,
    /// Optional per-tile header labels aligned with `times`.
    pub labels: Option<Vec<String>>,
}

impl Default for StoryboardSettings {
    fn default() -> Self {
        Self {
            cols: None,
            tile_width: 480,
            tile_height: 270,
            render_width: None,
            render_height: None,
            times: Vec::new(),
            gutter: 8,
            margin: 12,
            header_height: 24,
            labels: None,
        }
    }
}

/// Metadata for a single panel in the storyboard.
struct PanelMeta {
    time_s: f64,
    label: String,
}

fn normalize_frame_to_tile(
    frame: crate::offscreen::RenderedFrame,
    tile_width: u32,
    tile_height: u32,
) -> Result<crate::offscreen::RenderedFrame, ExportError> {
    if frame.width == tile_width && frame.height == tile_height {
        return Ok(frame);
    }
    let src_img = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.to_vec())
        .ok_or_else(|| {
            ExportError::ImageEncode("Failed to create image buffer for resizing".into())
        })?;
    let resized = image::imageops::resize(
        &src_img,
        tile_width,
        tile_height,
        image::imageops::FilterType::Triangle,
    );
    Ok(crate::offscreen::RenderedFrame {
        width: tile_width,
        height: tile_height,
        rgba: std::sync::Arc::new(resized.into_raw()),
    })
}

/// Reject zero columns or tile dimensions as [`ExportError`] before GPU
/// initialization and before grid arithmetic uses them.
fn validate_storyboard_settings(settings: &StoryboardSettings) -> Result<(), ExportError> {
    if settings.cols == Some(0) {
        return Err(ExportError::Internal("storyboard `cols` must be greater than zero".into()));
    }
    if settings.tile_width == 0 || settings.tile_height == 0 {
        return Err(ExportError::Internal(format!(
            "storyboard tile dimensions must be greater than zero (got {}x{})",
            settings.tile_width, settings.tile_height
        )));
    }
    Ok(())
}

/// Render a single scene timeline to a storyboard image file.
///
/// Returns the number of frames rendered.
pub fn render_storyboard_timeline(
    timeline: Timeline,
    settings: &StoryboardSettings,
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
) -> Result<usize, ExportError> {
    validate_storyboard_settings(settings)?;
    if settings.times.is_empty() {
        return Err(ExportError::FrameRender {
            frame: 0,
            message: "No sample times provided for storyboard".into(),
        });
    }

    let duration_s = timeline.playback_duration_seconds();
    let panels = build_panel_metadata(&settings.times, duration_s, settings.labels.as_deref());

    let mut renderer = OffscreenRenderer::new().map_err(ExportError::RendererCreation)?;
    let rw = settings.render_width.unwrap_or(settings.tile_width);
    let rh = settings.render_height.unwrap_or(settings.tile_height);
    let dims = SceneDimensions {
        width: rw,
        height: rh,
    };

    let mut rendered_frames = Vec::with_capacity(panels.len());
    for (idx, panel) in panels.iter().enumerate() {
        let frame =
            renderer
                .render_canvas(&timeline, panel.time_s, dims, debug_options)
                .map_err(|e| ExportError::FrameRender {
                    frame: idx,
                    message: e,
                })?;
        let tile_frame = normalize_frame_to_tile(frame, settings.tile_width, settings.tile_height)?;
        rendered_frames.push(tile_frame);
    }

    assemble_and_save_grid(settings, &panels, &rendered_frames, output_file)?;
    info!("Storyboard saved to {} ({} frames)", output_file.display(), panels.len());
    Ok(panels.len())
}

/// Assemble a storyboard from frames that were already rendered by another
/// pass. `frames` carries the panel times alongside the RGBA readbacks; cloning
/// a [`RenderedFrame`] only clones its shared buffer handle.
pub fn save_storyboard_from_frames(
    frames: &[(f64, RenderedFrame)],
    duration_s: f64,
    settings: &StoryboardSettings,
    output_file: &std::path::Path,
) -> Result<usize, ExportError> {
    validate_storyboard_settings(settings)?;
    if frames.is_empty() {
        return Err(ExportError::FrameRender {
            frame: 0,
            message: "No rendered frames provided for storyboard".into(),
        });
    }

    let times: Vec<f64> = frames.iter().map(|(time_s, _)| *time_s).collect();
    let panels = build_panel_metadata(&times, duration_s, settings.labels.as_deref());
    let tiles = frames
        .iter()
        .map(|(_, frame)| {
            normalize_frame_to_tile(frame.clone(), settings.tile_width, settings.tile_height)
        })
        .collect::<Result<Vec<_>, _>>()?;

    assemble_and_save_grid(settings, &panels, &tiles, output_file)?;
    info!("Storyboard saved to {} ({} frames)", output_file.display(), panels.len());
    Ok(panels.len())
}

/// Render a multi-scene composition to a storyboard image file.
///
/// Returns the number of frames rendered.
pub fn render_storyboard_composition(
    composition: &Composition,
    settings: &StoryboardSettings,
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
) -> Result<usize, ExportError> {
    validate_storyboard_settings(settings)?;
    if settings.times.is_empty() {
        return Err(ExportError::FrameRender {
            frame: 0,
            message: "No sample times provided for storyboard".into(),
        });
    }

    if !composition.has_scenes() {
        return Err(ExportError::FrameRender {
            frame: 0,
            message: "Composition has no scenes to render".into(),
        });
    }

    let duration_s = composition.global_duration_s;
    let panels = build_panel_metadata(&settings.times, duration_s, settings.labels.as_deref());
    render_composition_panels(composition, settings, &panels, output_file, debug_options, |frame| {
        normalize_frame_to_tile(frame, settings.tile_width, settings.tile_height)
    })
}

fn render_composition_panels(
    composition: &Composition,
    settings: &StoryboardSettings,
    panels: &[PanelMeta],
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
    resize: impl Fn(RenderedFrame) -> Result<RenderedFrame, ExportError>,
) -> Result<usize, ExportError> {
    let mut renderer = OffscreenRenderer::new().map_err(ExportError::RendererCreation)?;
    let rw = settings.render_width.unwrap_or(settings.tile_width);
    let rh = settings.render_height.unwrap_or(settings.tile_height);
    let dims = SceneDimensions {
        width: rw,
        height: rh,
    };

    let mut rendered_frames = Vec::with_capacity(panels.len());
    for (idx, panel) in panels.iter().enumerate() {
        let frame = render_composition_sample(
            &mut renderer,
            composition,
            panel.time_s,
            dims,
            debug_options,
            idx,
        )?;

        rendered_frames.push(resize(frame)?);
    }

    assemble_and_save_grid(settings, panels, &rendered_frames, output_file)?;
    info!("Storyboard saved to {} ({} frames)", output_file.display(), panels.len());
    Ok(panels.len())
}

fn render_composition_sample(
    renderer: &mut OffscreenRenderer,
    composition: &Composition,
    time_s: f64,
    dims: SceneDimensions,
    debug_options: DebugRenderOptions,
    idx: usize,
) -> Result<crate::offscreen::RenderedFrame, ExportError> {
    let (scene_name, local_time_s, transition_blend) = composition.evaluate(time_s);

    if let Some(blend) = transition_blend {
        let from_scene =
            composition
                .scenes
                .get(&blend.from_scene)
                .ok_or_else(|| ExportError::FrameRender {
                    frame: idx,
                    message: format!("From scene '{}' not found in composition", blend.from_scene),
                })?;
        let to_scene =
            composition
                .scenes
                .get(&blend.to_scene)
                .ok_or_else(|| ExportError::FrameRender {
                    frame: idx,
                    message: format!("To scene '{}' not found in composition", blend.to_scene),
                })?;
        renderer
            .render_canvas_transition(
                &from_scene.timeline,
                blend.from_local,
                &to_scene.timeline,
                blend.to_local,
                blend.progress as f32,
                blend.id.clone(),
                blend.easing,
                dims,
                debug_options,
            )
            .map_err(|e| ExportError::FrameRender {
                frame: idx,
                message: e,
            })
    } else {
        let scene =
            composition.scenes.get(&scene_name).ok_or_else(|| ExportError::FrameRender {
                frame: idx,
                message: format!("Scene '{}' not found in composition", scene_name),
            })?;
        renderer
            .render_canvas(&scene.timeline, local_time_s, dims, debug_options)
            .map_err(|e| ExportError::FrameRender {
                frame: idx,
                message: e,
            })
    }
}

fn render_target_sample(
    renderer: &mut OffscreenRenderer,
    target: &BuildTarget,
    time_s: f64,
    dims: SceneDimensions,
    debug: DebugRenderOptions,
    idx: usize,
) -> Result<RenderedFrame, ExportError> {
    match target {
        BuildTarget::SingleScene(timeline) => renderer
            .render_canvas(timeline, time_s, dims, debug)
            .map_err(|message| ExportError::FrameRender {
                frame: idx,
                message,
            }),
        BuildTarget::MultiScene(comp) => {
            render_composition_sample(renderer, comp, time_s, dims, debug, idx)
        },
    }
}

/// Render matching timestamps in two columns, with the original on the left.
/// Each source is rendered at its own resolution before it is fit into a tile.
pub fn render_storyboard_comparison(
    before: (&BuildTarget, SceneDimensions),
    after: (&BuildTarget, SceneDimensions),
    settings: &StoryboardSettings,
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
) -> Result<usize, ExportError> {
    let mut settings = settings.clone();
    settings.cols = Some(2);
    validate_storyboard_settings(&settings)?;
    if settings.times.is_empty() {
        return Err(ExportError::FrameRender {
            frame: 0,
            message: "No shared times provided for storyboard comparison".into(),
        });
    }
    let mut renderer = OffscreenRenderer::new().map_err(ExportError::RendererCreation)?;
    let mut panels = Vec::with_capacity(settings.times.len() * 2);
    let mut frames = Vec::with_capacity(panels.capacity());
    for &time_s in &settings.times {
        for (label, (target, dims)) in [("Before", before), ("After", after)] {
            let idx = panels.len();
            let frame =
                render_target_sample(&mut renderer, target, time_s, dims, debug_options, idx)?;
            panels.push(PanelMeta {
                time_s,
                label: format!("{label} {:.2}s", time_s),
            });
            frames.push(fit_frame_to_tile(frame, &settings)?);
        }
    }
    assemble_and_save_grid(&settings, &panels, &frames, output_file)?;
    Ok(panels.len())
}

fn fit_frame_to_tile(
    frame: crate::offscreen::RenderedFrame,
    settings: &StoryboardSettings,
) -> Result<crate::offscreen::RenderedFrame, ExportError> {
    let (tw, th) = (settings.tile_width.max(1), settings.tile_height.max(1));
    let fw = frame.width.max(1);
    let fh = frame.height.max(1);
    let scale = (f64::from(tw) / f64::from(fw)).min(f64::from(th) / f64::from(fh));
    let width = ((f64::from(frame.width) * scale).round() as u32).clamp(1, tw);
    let height = ((f64::from(frame.height) * scale).round() as u32).clamp(1, th);
    let resized = normalize_frame_to_tile(frame, width, height)?;
    if (width, height) == (tw, th) {
        return Ok(resized);
    }
    let fitted = image::RgbaImage::from_raw(width, height, resized.rgba.to_vec())
        .ok_or_else(|| ExportError::ImageEncode("Invalid resized storyboard frame".into()))?;
    let mut tile = image::RgbaImage::from_pixel(tw, th, image::Rgba([24, 24, 27, 255]));
    image::imageops::replace(
        &mut tile,
        &fitted,
        i64::from((tw - width) / 2),
        i64::from((th - height) / 2),
    );
    Ok(crate::offscreen::RenderedFrame {
        width: tw,
        height: th,
        rgba: std::sync::Arc::new(tile.into_raw()),
    })
}

fn build_panel_metadata(
    times: &[f64],
    duration_s: f64,
    custom_labels: Option<&[String]>,
) -> Vec<PanelMeta> {
    times
        .iter()
        .enumerate()
        .map(|(idx, &t)| {
            let label =
                custom_labels.and_then(|labels| labels.get(idx)).cloned().unwrap_or_else(|| {
                    if (t - duration_s).abs() < 0.001 || (t >= duration_s && duration_s > 0.0) {
                        format!("Rest: {:.2}s", t)
                    } else if t <= 0.001 {
                        "Start: 0.00s".to_string()
                    } else {
                        format!("t = {:.2}s", t)
                    }
                });
            PanelMeta { time_s: t, label }
        })
        .collect()
}

/// Assemble labeled storyboard tiles into an in-memory RGBA image.
///
/// Each frame is scaled and letterboxed to `(settings.tile_width, settings.tile_height)`
/// when its dimensions differ from the configured tile size.
pub fn assemble_labeled_grid(
    settings: &StoryboardSettings,
    labels: &[String],
    frames: &[crate::offscreen::RenderedFrame],
) -> Result<image::RgbaImage, ExportError> {
    // Keep this guard here too: the arithmetic divides by `cols`.
    validate_storyboard_settings(settings)?;
    if labels.len() != frames.len() {
        return Err(ExportError::Internal(format!(
            "storyboard grid label count ({}) must match frame count ({})",
            labels.len(),
            frames.len()
        )));
    }
    let count = labels.len();
    if count == 0 {
        return Err(ExportError::Internal(
            "storyboard grid requires at least one labeled frame".into(),
        ));
    }
    let cols = settings.cols.unwrap_or(match count {
        1 => 1,
        2 => 2,
        3..=4 => 2,
        5..=6 => 3,
        _ => 4,
    });
    let rows = count.div_ceil(cols);

    let margin = settings.margin;
    let gutter = settings.gutter;
    let tile_w = settings.tile_width;
    let tile_h = settings.tile_height;
    let hdr_h = settings.header_height;

    let total_width =
        2 * margin + (cols as u32) * tile_w + ((cols as u32).saturating_sub(1)) * gutter;
    let total_height =
        2 * margin + (rows as u32) * (tile_h + hdr_h) + ((rows as u32).saturating_sub(1)) * gutter;

    let mut canvas =
        image::RgbaImage::from_pixel(total_width, total_height, image::Rgba([24, 24, 27, 255]));

    for (idx, (label, frame)) in labels.iter().zip(frames.iter()).enumerate() {
        let fitted_owned;
        let frame = if frame.width == tile_w && frame.height == tile_h {
            frame
        } else {
            fitted_owned = fit_frame_to_tile(frame.clone(), settings)?;
            &fitted_owned
        };
        let col = (idx % cols) as u32;
        let row = (idx / cols) as u32;
        let x0 = margin + col * (tile_w + gutter);
        let y0 = margin + row * (tile_h + hdr_h + gutter);

        for hx in 0..tile_w {
            for hy in 0..hdr_h {
                canvas.put_pixel(x0 + hx, y0 + hy, image::Rgba([39, 39, 42, 255]));
            }
        }

        let line_count = label.lines().count().max(1) as u32;
        let line_height = hdr_h / line_count;
        // Bound chapter names to their own panel. Keep the original one-line headers
        // at their existing scale and position for ordinary and comparison sheets.
        let width = if line_count > 1 {
            tile_w.saturating_sub(16)
        } else {
            u32::MAX
        };
        for (line, text) in label.lines().enumerate() {
            let scale = if text.chars().count() <= (width / 12) as usize {
                2
            } else {
                1
            };
            let y = y0 + line as u32 * line_height + line_height.saturating_sub(7 * scale) / 2;
            draw_text_5x7(&mut canvas, text, width, x0 + 8, y, scale, [244, 244, 245, 255]);
        }

        let tile_y = y0 + hdr_h;
        for ty in 0..tile_h {
            for tx in 0..tile_w {
                let src_idx = ((ty * frame.width + tx) * 4) as usize;
                if src_idx + 3 < frame.rgba.len() {
                    let r = frame.rgba[src_idx];
                    let g = frame.rgba[src_idx + 1];
                    let b = frame.rgba[src_idx + 2];
                    let a = frame.rgba[src_idx + 3];
                    canvas.put_pixel(x0 + tx, tile_y + ty, image::Rgba([r, g, b, a]));
                }
            }
        }

        // Border both the header and image.
        let box_h = hdr_h + tile_h;
        for bx in 0..tile_w {
            canvas.put_pixel(x0 + bx, y0, image::Rgba([63, 63, 70, 255]));
            canvas.put_pixel(x0 + bx, y0 + box_h - 1, image::Rgba([63, 63, 70, 255]));
        }
        for by in 0..box_h {
            canvas.put_pixel(x0, y0 + by, image::Rgba([63, 63, 70, 255]));
            canvas.put_pixel(x0 + tile_w - 1, y0 + by, image::Rgba([63, 63, 70, 255]));
        }
    }

    Ok(canvas)
}

fn assemble_and_save_grid(
    settings: &StoryboardSettings,
    panels: &[PanelMeta],
    frames: &[crate::offscreen::RenderedFrame],
    output_file: &std::path::Path,
) -> Result<(), ExportError> {
    let labels: Vec<String> = panels.iter().map(|panel| panel.label.clone()).collect();
    let canvas = assemble_labeled_grid(settings, &labels, frames)?;
    canvas
        .save(output_file)
        .map_err(|e| ExportError::ImageEncode(format!("{e:?}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both invalid cases must fail in the public entry point before
    /// `OffscreenRenderer::new()` is reached, so this runs without a GPU.
    fn render_invalid(settings: StoryboardSettings) -> ExportError {
        render_storyboard_timeline(
            Timeline::new(),
            &settings,
            std::path::Path::new("unused-storyboard.png"),
            DebugRenderOptions::default(),
        )
        .expect_err("invalid storyboard settings must return an error")
    }

    #[test]
    fn zero_columns_is_rejected_before_gpu_initialization() {
        let error = render_invalid(StoryboardSettings {
            cols: Some(0),
            times: vec![0.0],
            ..Default::default()
        });
        assert!(matches!(error, ExportError::Internal(_)), "unexpected error: {error:?}");
        assert!(error.to_string().contains("cols"), "error should name `cols`: {error}");
    }

    #[test]
    fn zero_tile_width_is_rejected_before_gpu_initialization() {
        let error = render_invalid(StoryboardSettings {
            tile_width: 0,
            times: vec![0.0],
            ..Default::default()
        });
        assert!(matches!(error, ExportError::Internal(_)), "unexpected error: {error:?}");
        assert!(
            error.to_string().contains("tile dimensions"),
            "error should name the tile dimensions: {error}"
        );
    }

    #[test]
    fn zero_tile_height_is_rejected_before_gpu_initialization() {
        let error = render_invalid(StoryboardSettings {
            tile_height: 0,
            times: vec![0.0],
            ..Default::default()
        });
        assert!(matches!(error, ExportError::Internal(_)), "unexpected error: {error:?}");
        assert!(
            error.to_string().contains("tile dimensions"),
            "error should name the tile dimensions: {error}"
        );
    }
}
