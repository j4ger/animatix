//! Pure-Rust replacement for the scene skill's `frame_evidence.py`.
//!
//! The plan is frozen byte-for-byte as `expected.json`; the receipt binds that
//! plan, the scene source, every module the graph loaded, any listed extra
//! inputs, and the bytes of every PNG. Verification re-hashes those files and
//! fully decodes each PNG, so a stale or edited frame cannot pass as evidence.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix::timeline::{DebugRenderOptions, SceneDimensions};
use animatix_render::offscreen::{OffscreenRenderer, RenderedFrame};
use animatix_syntax::diagnostics::format_diagnostic;
use animatix_syntax::module::ModuleGraph;
use image::{ImageFormat, ImageReader};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::build::{BuildOverrides, try_load_and_build_in};

/// Upper bound on frames selected by one plan.
pub(crate) const MAX_FRAMES: usize = 600;

/// The complete IEND chunk: zero length, type, and its fixed CRC.
pub const PNG_END_CHUNK: &[u8; 12] = b"\x00\x00\x00\x00IEND\xae\x42\x60\x82";

/// An exact non-negative rational, always stored in lowest terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rational {
    pub(crate) num: u128,
    pub(crate) den: u128,
}

impl Rational {
    /// Build a reduced rational. A zero denominator is rejected.
    pub(crate) fn new(num: u128, den: u128) -> Result<Self, String> {
        if den == 0 {
            return Err("rational denominator must be nonzero".to_string());
        }
        let divisor = gcd(num, den);
        Ok(Self {
            num: num / divisor,
            den: den / divisor,
        })
    }

    /// Parse an exact positive FPS string such as `24` or `30000/1001`.
    pub(crate) fn parse_fps(text: &str) -> Result<Self, String> {
        if text.is_empty() || text.trim() != text {
            return Err("fps must be a non-empty string without surrounding whitespace".to_string());
        }
        let (num, den) = match text.split_once('/') {
            Some((num, den)) => {
                if den.contains('/') {
                    return Err(format!("invalid fps '{text}': expected N or N/D"));
                }
                (parse_decimal(num, text)?, parse_decimal(den, text)?)
            },
            None => (parse_decimal(text, text)?, 1),
        };
        if num == 0 {
            return Err(format!("fps must be positive, got '{text}'"));
        }
        Self::new(num, den)
    }

    /// Exact `frame / fps` with reduction, or a clear overflow error.
    pub(crate) fn frame_time(frame: u64, fps: Self) -> Result<Self, String> {
        let scaled = u128::from(frame)
            .checked_mul(fps.den)
            .ok_or_else(|| format!("frame {frame} overflows exact rational arithmetic"))?;
        Self::new(scaled, fps.num)
    }

    /// Renderer/runtime approximation. Only used after exact-time planning.
    pub(crate) fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// Exact `"N/D"` spelling, including a denominator of one.
    pub(crate) fn exact(self) -> String {
        format!("{}/{}", self.num, self.den)
    }
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

fn parse_decimal(text: &str, subject: &str) -> Result<u128, String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("invalid fps '{subject}': expected positive digits"));
    }
    text.parse::<u128>()
        .map_err(|_| format!("invalid fps '{subject}': value is too large"))
}

/// One planned frame. `sha256` is filled only in a capture receipt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlannedFrame {
    pub frame: u64,
    pub exact_seconds: String,
    pub sample_seconds: f64,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// The frozen evidence receipt written next to the PNGs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyFramesReceipt {
    pub schema_version: u32,
    pub source_sha256: String,
    pub imports_sha256: BTreeMap<String, String>,
    pub additional_inputs_sha256: BTreeMap<String, String>,
    pub plan_sha256: String,
    pub fps: String,
    pub frames: Vec<PlannedFrame>,
}

#[derive(Deserialize)]
struct PlanDocument {
    fps: serde_json::Value,
    checks: Vec<PlanCheck>,
    #[serde(default)]
    additional_inputs: Vec<PathBuf>,
}

#[derive(Clone, Deserialize)]
struct PlanCheck {
    frames: String,
    expect: String,
}

/// A parsed plan, retaining inputs and the exact authored FPS spelling.
pub(crate) struct VerifyPlan {
    fps: Rational,
    fps_text: String,
    checks: Vec<PlanCheck>,
    pub(crate) additional_inputs: Vec<PathBuf>,
}

/// Parse and validate a plan without planning times yet.
pub(crate) fn parse_plan(plan_json: &[u8]) -> Result<VerifyPlan, String> {
    let document: PlanDocument = serde_json::from_slice(plan_json)
        .map_err(|error| format!("invalid frame plan JSON: {error}"))?;
    let Some(fps_text) = document.fps.as_str() else {
        return Err("fps must be a string to preserve its exact value".to_string());
    };
    let fps = Rational::parse_fps(fps_text)?;
    Ok(VerifyPlan {
        fps,
        fps_text: fps_text.to_string(),
        checks: document.checks,
        additional_inputs: document.additional_inputs,
    })
}

impl VerifyPlan {
    /// Convert every selection into deterministic, strictly increasing samples.
    pub(crate) fn planned_frames(&self) -> Result<Vec<PlannedFrame>, String> {
        let mut selected = BTreeSet::new();
        for check in &self.checks {
            if check.expect.trim().is_empty() {
                return Err("Each check needs an expected visible state".to_string());
            }
            parse_selection(&check.frames, &mut selected)?;
        }
        if selected.is_empty() {
            return Err("No checks supplied".to_string());
        }
        let rows = selected
            .into_iter()
            .map(|frame| {
                let time = Rational::frame_time(frame, self.fps)?;
                Ok(PlannedFrame {
                    frame,
                    exact_seconds: time.exact(),
                    sample_seconds: time.as_f64(),
                    file: format!("frame-{frame:06}.png"),
                    sha256: None,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        for pair in rows.windows(2) {
            if pair[0].sample_seconds.partial_cmp(&pair[1].sample_seconds) != Some(Ordering::Less) {
                return Err("Renderer numbers cannot distinguish the requested frames".to_string());
            }
        }
        Ok(rows)
    }
}

/// Plan exact sample times from raw plan JSON.
#[cfg(test)]
pub(crate) fn plan_frames(plan_json: &[u8]) -> Result<Vec<PlannedFrame>, String> {
    parse_plan(plan_json)?.planned_frames()
}

fn parse_selection(text: &str, selected: &mut BTreeSet<u64>) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("frame selection is empty".to_string());
    }
    for token in text.split(',') {
        let token = token.trim();
        let (lo, hi) = parse_range_token(token)?;
        let width = hi - lo;
        if width >= MAX_FRAMES as u64 {
            return Err(format!("Invalid or oversized range: {token}"));
        }
        for frame in lo..=hi {
            selected.insert(frame);
            if selected.len() > MAX_FRAMES {
                return Err(format!("Select at most {MAX_FRAMES} frames in one run"));
            }
        }
    }
    Ok(())
}

fn parse_range_token(token: &str) -> Result<(u64, u64), String> {
    let (lo, hi) = match token.split_once('-') {
        Some((lo, hi)) => {
            if hi.contains('-') {
                return Err(format!("Invalid zero-based frame or inclusive range: {token}"));
            }
            (parse_frame_number(lo, token)?, parse_frame_number(hi, token)?)
        },
        None => {
            let frame = parse_frame_number(token, token)?;
            (frame, frame)
        },
    };
    if hi < lo {
        return Err(format!("Invalid zero-based frame or inclusive range: {token}"));
    }
    Ok((lo, hi))
}

fn parse_frame_number(text: &str, token: &str) -> Result<u64, String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("Invalid zero-based frame or inclusive range: {token}"));
    }
    text.parse::<u64>()
        .map_err(|_| format!("Invalid zero-based frame or inclusive range: {token}"))
}

/// Fully validate one PNG: exact IEND tail, chunk decode, and pixel decode.
pub fn validate_png_file(path: &Path) -> Result<(), String> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read PNG {}: {error}", path.display()))?;
    if bytes.len() < PNG_END_CHUNK.len()
        || &bytes[bytes.len() - PNG_END_CHUNK.len()..] != PNG_END_CHUNK
    {
        return Err(format!("Invalid PNG {}: missing or damaged PNG end chunk", path.display()));
    }
    let reader = ImageReader::with_format(std::io::Cursor::new(&bytes), ImageFormat::Png);
    let image = reader
        .decode()
        .map_err(|error| format!("Invalid PNG {}: {error}", path.display()))?;
    if image.width() == 0 || image.height() == 0 {
        return Err(format!("Invalid PNG {}: image has no pixels", path.display()));
    }
    Ok(())
}

/// Capture frames for `plan_path` into a fresh evidence directory.
#[allow(clippy::too_many_arguments)]
pub fn capture_verify_frames(
    input: &Path,
    plan_path: &Path,
    output_dir: &Path,
    additional_inputs: &[PathBuf],
    set: &BuildOverrides,
) -> Result<VerifyFramesReceipt, String> {
    let mut graph = ModuleGraph::new();
    let (target, diagnostics) = try_load_and_build_in(&mut graph, input, set)?;
    if diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
        return Err(format!("scene build failed:\n{}", format_errors(&diagnostics)));
    }
    let mut renderer = None;
    capture_verify_frames_with_target(
        input,
        plan_path,
        output_dir,
        additional_inputs,
        &target,
        &graph,
        &mut renderer,
    )
}

/// Capture frames for `plan_path` reusing an already-built `BuildTarget`,
/// `ModuleGraph`, and optional `OffscreenRenderer` (created lazily if `None`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn capture_verify_frames_with_target(
    input: &Path,
    plan_path: &Path,
    output_dir: &Path,
    additional_inputs: &[PathBuf],
    target: &BuildTarget,
    graph: &ModuleGraph,
    renderer: &mut Option<OffscreenRenderer>,
) -> Result<VerifyFramesReceipt, String> {
    let plan_bytes = fs::read(plan_path)
        .map_err(|error| format!("cannot read plan {}: {error}", plan_path.display()))?;
    let plan = parse_plan(&plan_bytes)?;
    let rows = plan.planned_frames()?;
    let input = input
        .canonicalize()
        .map_err(|error| format!("cannot resolve scene {}: {error}", input.display()))?;
    let mut names = plan.additional_inputs.clone();
    names.extend(additional_inputs.iter().cloned());
    let resolved_inputs = resolve_additional_inputs(&input, &names)?;
    let source_before = sha256_file(&input)?;
    let additional_before = hash_inputs(&resolved_inputs)?;
    let plan_sha256 = sha256_bytes(&plan_bytes);
    let imports_before = hash_imports(graph, &input)?;

    fs::create_dir_all(output_dir).map_err(|error| {
        format!("cannot create output directory {}: {error}", output_dir.display())
    })?;
    let frozen_path = output_dir.join("expected.json");
    fs::write(&frozen_path, &plan_bytes)
        .map_err(|error| format!("cannot write {}: {error}", frozen_path.display()))?;

    let dimensions = target.canvas_dimensions();
    let active_renderer = match renderer {
        Some(existing) => existing,
        None => {
            let created = OffscreenRenderer::new()
                .map_err(|error| format!("cannot initialize offscreen renderer: {error}"))?;
            renderer.insert(created)
        },
    };
    let mut frames = Vec::with_capacity(rows.len());
    for mut row in rows {
        let rendered = render_target(active_renderer, target, dimensions, row.sample_seconds)?;
        let path = output_dir.join(&row.file);
        save_png(&rendered, &path)?;
        validate_png_file(&path)?;
        row.sha256 = Some(sha256_file(&path)?);
        frames.push(row);
    }

    let plan_after = fs::read(plan_path)
        .map_err(|error| format!("cannot re-read plan {}: {error}", plan_path.display()))?;
    if sha256_bytes(&plan_after) != plan_sha256 {
        return Err("Frame plan changed during capture; discard this run".to_string());
    }
    let frozen_after = fs::read(&frozen_path)
        .map_err(|error| format!("cannot re-read {}: {error}", frozen_path.display()))?;
    if sha256_bytes(&frozen_after) != plan_sha256 {
        return Err("Frozen expectations changed during capture; discard this run".to_string());
    }
    if sha256_file(&input)? != source_before {
        return Err("Scene source changed during capture; discard this run".to_string());
    }
    if hash_inputs(&resolved_inputs)? != additional_before {
        return Err("Additional inputs changed during capture; discard this run".to_string());
    }
    if hash_imports(graph, &input)? != imports_before {
        return Err("A scene import changed during capture; discard this run".to_string());
    }

    let receipt = VerifyFramesReceipt {
        schema_version: 1,
        source_sha256: source_before,
        imports_sha256: imports_before,
        additional_inputs_sha256: additional_before,
        plan_sha256,
        fps: plan.fps_text,
        frames,
    };
    write_json(&output_dir.join("receipt.json"), &receipt)?;
    Ok(receipt)
}

/// Re-check every binding in an existing evidence directory.
pub fn verify_existing_frames(
    input: &Path,
    output_dir: &Path,
) -> Result<VerifyFramesReceipt, String> {
    let receipt_path = output_dir.join("receipt.json");
    let receipt_bytes = fs::read(&receipt_path)
        .map_err(|error| format!("cannot read {}: {error}", receipt_path.display()))?;
    let receipt: VerifyFramesReceipt = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("invalid receipt {}: {error}", receipt_path.display()))?;
    if receipt.schema_version != 1 {
        return Err(format!("unsupported receipt schema_version {}", receipt.schema_version));
    }

    let frozen_path = output_dir.join("expected.json");
    let frozen = fs::read(&frozen_path)
        .map_err(|error| format!("cannot read {}: {error}", frozen_path.display()))?;
    if sha256_bytes(&frozen) != receipt.plan_sha256 {
        return Err("Expectations changed: expected.json does not match plan_sha256".to_string());
    }
    let plan = parse_plan(&frozen)?;
    let planned = plan.planned_frames()?;
    if plan.fps_text != receipt.fps {
        return Err("Receipt fps does not match the frozen expectations".to_string());
    }

    let input = input
        .canonicalize()
        .map_err(|error| format!("cannot resolve scene {}: {error}", input.display()))?;
    let mut names = plan.additional_inputs.clone();
    names.extend(receipt.additional_inputs_sha256.keys().map(PathBuf::from));
    let resolved_inputs = resolve_additional_inputs(&input, &names)?;
    for declared in &plan.additional_inputs {
        let key = relative_input_key(declared)?;
        if !receipt.additional_inputs_sha256.contains_key(&key) {
            return Err(format!("Receipt does not record additional input '{key}'"));
        }
    }
    if sha256_file(&input)? != receipt.source_sha256 {
        return Err("Scene source changed after capture".to_string());
    }
    if hash_inputs(&resolved_inputs)? != receipt.additional_inputs_sha256 {
        return Err("Additional inputs changed after capture".to_string());
    }
    let imports = hash_paths(receipt.imports_sha256.keys().map(Path::new))?;
    if imports != receipt.imports_sha256 {
        return Err("Scene or imported dependency changed after capture".to_string());
    }

    if planned.len() != receipt.frames.len() {
        return Err("Receipt sample count changed".to_string());
    }
    for (expected, saved) in planned.iter().zip(&receipt.frames) {
        if expected.frame != saved.frame
            || expected.exact_seconds != saved.exact_seconds
            || expected.sample_seconds.to_bits() != saved.sample_seconds.to_bits()
            || expected.file != saved.file
        {
            return Err("Receipt doesn't map to the locked frame numbers".to_string());
        }
        let Some(saved_sha) = saved.sha256.as_deref() else {
            return Err(format!("Receipt has no sha256 for {}", saved.file));
        };
        let path = output_dir.join(&saved.file);
        if sha256_file(&path)? != saved_sha {
            return Err(format!("Image changed: {}", saved.file));
        }
        validate_png_file(&path).map_err(|error| format!("Image changed: {error}"))?;
    }
    Ok(receipt)
}

fn render_target(
    renderer: &mut OffscreenRenderer,
    target: &BuildTarget,
    dimensions: SceneDimensions,
    time_s: f64,
) -> Result<RenderedFrame, String> {
    match target {
        BuildTarget::SingleScene(timeline) => {
            renderer.render_canvas(timeline, time_s, dimensions, DebugRenderOptions::default())
        },
        BuildTarget::MultiScene(composition) => {
            let (name, local_s, blend) = composition.evaluate(time_s);
            if let Some(blend) = blend {
                let from = composition
                    .scenes
                    .get(&blend.from_scene)
                    .ok_or_else(|| format!("missing transition scene '{}'", blend.from_scene))?;
                let to = composition
                    .scenes
                    .get(&blend.to_scene)
                    .ok_or_else(|| format!("missing transition scene '{}'", blend.to_scene))?;
                renderer.render_canvas_transition(
                    &from.timeline,
                    blend.from_local,
                    &to.timeline,
                    blend.to_local,
                    blend.progress as f32,
                    blend.id.clone(),
                    blend.easing,
                    dimensions,
                    DebugRenderOptions::default(),
                )
            } else {
                let scene = composition
                    .scenes
                    .get(&name)
                    .ok_or_else(|| format!("missing active scene '{name}'"))?;
                renderer.render_canvas(
                    &scene.timeline,
                    local_s,
                    dimensions,
                    DebugRenderOptions::default(),
                )
            }
        },
    }
}

fn save_png(frame: &RenderedFrame, path: &Path) -> Result<(), String> {
    let image = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.to_vec())
        .ok_or_else(|| "rendered frame buffer has an unexpected size".to_string())?;
    image
        .save(path)
        .map_err(|error| format!("cannot save {}: {error}", path.display()))
}

fn format_errors(diagnostics: &[animatix_syntax::diagnostics::Diagnostic]) -> String {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .take(5)
        .map(format_diagnostic)
        .collect::<Vec<_>>()
        .join("\n")
}

fn relative_input_key(path: &Path) -> Result<String, String> {
    if path.as_os_str().is_empty() {
        return Err("Additional inputs must not be empty".to_string());
    }
    if path.is_absolute() {
        return Err(format!("Additional inputs must be relative to the scene: {}", path.display()));
    }
    if path
        .components()
        .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!(
            "Additional inputs must not contain path traversal: {}",
            path.display()
        ));
    }
    Ok(path.to_string_lossy().into_owned())
}

fn resolve_additional_inputs(
    source: &Path,
    names: &[PathBuf],
) -> Result<BTreeMap<String, PathBuf>, String> {
    let root = source
        .parent()
        .ok_or_else(|| format!("scene {} has no parent directory", source.display()))?
        .canonicalize()
        .map_err(|error| format!("cannot resolve scene directory: {error}"))?;
    let mut resolved = BTreeMap::new();
    for name in names {
        let key = relative_input_key(name)?;
        let candidate = root.join(name);
        let canonical = candidate.canonicalize().map_err(|error| {
            format!("cannot resolve additional input '{}': {error}", name.display())
        })?;
        if !canonical.starts_with(&root) {
            return Err(format!(
                "Additional input '{}' escapes the scene directory",
                name.display()
            ));
        }
        if !canonical.is_file() {
            return Err(format!("Additional input '{}' is not a file", name.display()));
        }
        resolved.insert(key, canonical);
    }
    Ok(resolved)
}

fn hash_inputs(paths: &BTreeMap<String, PathBuf>) -> Result<BTreeMap<String, String>, String> {
    paths.iter().map(|(key, path)| Ok((key.clone(), sha256_file(path)?))).collect()
}

fn hash_imports(graph: &ModuleGraph, entry: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut paths = Vec::new();
    for path in graph.loaded_paths() {
        if animatix_syntax::module::std_modules::is_std_virtual_path(path) {
            paths.push(path.to_path_buf());
            continue;
        }
        let canonical = path
            .canonicalize()
            .map_err(|error| format!("cannot resolve imported file {}: {error}", path.display()))?;
        if canonical != entry {
            paths.push(canonical);
        }
    }
    hash_paths(paths.iter().map(PathBuf::as_path))
}

fn hash_paths<'a>(
    paths: impl Iterator<Item = &'a Path>,
) -> Result<BTreeMap<String, String>, String> {
    let mut hashes = BTreeMap::new();
    for path in paths {
        hashes.insert(path.to_string_lossy().into_owned(), sha256_file(path)?);
    }
    Ok(hashes)
}

fn sha256_file(path: &Path) -> Result<String, String> {
    if let Some(embedded) = animatix_syntax::module::std_modules::std_source_for_virtual_path(path)
    {
        return Ok(format!("{:x}", Sha256::digest(embedded.as_bytes())));
    }
    let file = fs::File::open(path)
        .map_err(|error| format!("cannot read {} for hashing: {error}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|error| format!("cannot read {} for hashing: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hex_digest(&hasher.finalize()))
}

fn sha256_bytes(bytes: &[u8]) -> String {
    hex_digest(&Sha256::digest(bytes))
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| format!("cannot encode receipt: {error}"))?;
    bytes.push(b'\n');
    fs::write(path, bytes).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_json(fps: serde_json::Value, frames: &str, expect: &str) -> Vec<u8> {
        serde_json::json!({
            "fps": fps,
            "checks": [{ "frames": frames, "expect": expect }],
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn rational_fps_keeps_exact_frame_times() {
        let rows =
            plan_frames(&plan_json(serde_json::json!("30000/1001"), "0, 1, 1001, 1800", "visible"))
                .unwrap();
        assert_eq!(
            rows.iter().map(|row| row.exact_seconds.as_str()).collect::<Vec<_>>(),
            // 1001² = 1_002_001; 1800 frames of 1001/30000 s is 60.06 s.
            ["0/1", "1001/30000", "1002001/30000", "3003/50"]
        );
        assert_eq!(rows[0].sample_seconds, 0.0);
        assert!((rows[3].sample_seconds - 60.06).abs() < 1e-12);
    }

    #[test]
    fn fps_must_be_a_positive_exact_string() {
        for fps in [serde_json::json!(29.97), serde_json::json!(30)] {
            let error = plan_frames(&plan_json(fps, "0", "visible")).unwrap_err();
            assert!(error.contains("must be a string"), "{error}");
        }
        for fps in ["0", "0/1", "-24", "24/-1", "", "abc", "1/0", " 24", "24 "] {
            let error =
                plan_frames(&plan_json(serde_json::json!(fps), "0", "visible")).unwrap_err();
            assert!(!error.is_empty(), "fps {fps:?} should fail");
        }
    }

    #[test]
    fn multi_frame_ranges_are_inclusive_and_ordered() {
        let rows =
            plan_frames(&plan_json(serde_json::json!("24"), "0-2, 5, 10-11", "visible")).unwrap();
        assert_eq!(rows.iter().map(|row| row.frame).collect::<Vec<_>>(), [0, 1, 2, 5, 10, 11]);
        assert_eq!(rows[1].file, "frame-000001.png");
    }

    #[test]
    fn invalid_ranges_and_expectations_are_rejected() {
        for frames in ["5-2", "0-600", "0-", "-1", "1,,2"] {
            assert!(
                plan_frames(&plan_json(serde_json::json!("24"), frames, "visible")).is_err(),
                "{frames} should fail"
            );
        }
        let empty = plan_frames(&plan_json(serde_json::json!("24"), "0", "   ")).unwrap_err();
        assert!(empty.contains("expected visible state"), "{empty}");
        let too_many =
            plan_frames(&plan_json(serde_json::json!("24"), "0-299, 300-599, 600", "visible"))
                .unwrap_err();
        assert!(too_many.contains("600"), "{too_many}");
    }

    #[test]
    fn additional_input_keys_allow_dot_but_reject_escapes() {
        assert_eq!(relative_input_key(Path::new("./extra.amx")).unwrap(), "./extra.amx");
        assert!(relative_input_key(Path::new("../extra.amx")).is_err());
        assert!(relative_input_key(Path::new("/tmp/extra.amx")).is_err());
        assert!(relative_input_key(Path::new("")).is_err());
    }
}
