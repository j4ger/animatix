//! Standalone, frame-accurate playback of a CLI storyboard.
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_render::offscreen::OffscreenRenderer;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageEncoder;
use image::codecs::png::PngEncoder;
use indexmap::IndexSet;
use serde_json::json;

use crate::build::{BuildOverrides, load_and_build_for_export};
use crate::frame_source::resolve_frame_target;
use crate::review::{facts::collect_camera_shots, report::camera_shot_json};

pub(super) fn export(
    input: &Path,
    set: &BuildOverrides,
    fps: u32,
    output: Option<PathBuf>,
) -> Result<(PathBuf, usize), String> {
    if !(1..=1000).contains(&fps) {
        return Err(
            "interactive storyboard fps must be between 1 and 1000 (millisecond clock)".into()
        );
    }
    let target = load_and_build_for_export(input, set);
    let source = std::fs::read_to_string(input).map_err(|e| e.to_string())?;
    let input_path = input.canonicalize().map_err(|e| e.to_string())?;
    let output =
        output.unwrap_or_else(|| crate::io_paths::derive_sibling_output(input, "_storyboard.html"));
    if output.canonicalize().ok().as_ref() == Some(&input_path) {
        return Err("the storyboard output must differ from the input scene".into());
    }
    let length = target.duration_s();
    let last = (length * f64::from(fps)).ceil();
    if !last.is_finite() || last < 0. || last >= usize::MAX as f64 {
        return Err("scene duration cannot be sampled at this frame rate".into());
    }
    let dimensions = target.canvas_dimensions();
    let shots: Vec<_> = collect_camera_shots(&target)
        .iter()
        .map(|entry| {
            let mut shot = camera_shot_json(entry);
            let line = entry
                .info
                .source
                .as_ref()
                .filter(|(path, _)| path.canonicalize().ok().as_ref() == Some(&input_path))
                .map(|(_, line)| line);
            shot["line"] = json!(line);
            shot
        })
        .collect();
    let mut renderer = OffscreenRenderer::new_strict()?;
    let mut pictures = IndexSet::new();
    let mut frames = Vec::new();
    let mut samples = Vec::new();
    for index in 0..=last as usize {
        let time = (index as f64 / f64::from(fps)).min(length);
        let (frame, scene, program) = resolve_frame_target(&target, time)?
            .render_with_program(&mut renderer, dimensions, time)
            .map_err(|e| format!("frame at {time}s: {e}"))?;
        let mut image = Vec::new();
        PngEncoder::new(&mut image)
            .write_image(&frame.rgba, frame.width, frame.height, image::ExtendedColorType::Rgba8)
            .map_err(|e| e.to_string())?;
        frames.push(pictures.insert_full(image).0);
        let points = program.as_ref().and_then(|p| p.camera_follow_points);
        samples.push(json!([
            points.map(|p| p.anchor),
            program.and_then(|p| p.camera_follow_aim),
            points.map(|p| p.actual),
            scene
        ]));
    }
    let count = frames.len();
    let data = json!({
        "file": input.file_name().unwrap_or_default().to_string_lossy(), "source": source,
        "fps": fps, "length": length, "size": [dimensions.width, dimensions.height],
        "composition": matches!(target, BuildTarget::MultiScene(_)), "shots": shots,
        "frames": frames, "samples": samples,
    });
    let directory = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    write_html(file.as_file_mut(), data, pictures).map_err(|e| e.to_string())?;
    file.persist(&output)
        .map_err(|e| format!("cannot save {}: {e}", output.display()))?;
    Ok((output, count))
}

fn write_html(
    writer: &mut impl Write,
    data: serde_json::Value,
    pictures: IndexSet<Vec<u8>>,
) -> std::io::Result<()> {
    let mut writer = BufWriter::new(writer);
    let template = include_str!("interactive.html");
    let (header, body) = template.split_once("/* SHOT_DATA */ null").ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "missing storyboard SHOT_DATA marker")
    })?;
    let logo = STANDARD.encode(include_bytes!("../../../../../logo.svg"));
    writer.write_all(
        header
            .replace("__BRAND__", &format!("data:image/svg+xml;base64,{logo}"))
            .as_bytes(),
    )?;
    // Prevent authored text from terminating the inline script in the HTML parser.
    let metadata = data.to_string().replace('<', "\\u003c");
    let metadata_prefix = metadata.strip_suffix('}').ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "expected JSON object metadata")
    })?;
    writer.write_all(metadata_prefix.as_bytes())?;
    writer.write_all(b",\"pictures\":[")?;
    for (index, encoded) in pictures.into_iter().enumerate() {
        if index != 0 {
            writer.write_all(b",")?;
        }
        write!(writer, "\"{}\"", STANDARD.encode(encoded))?;
    }
    writer.write_all(b"]}")?;
    writer.write_all(body.as_bytes())?;
    writer.flush()
}
