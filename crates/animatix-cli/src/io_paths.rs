//! Shared CLI input resolution, sibling output path derivation, time-literal
//! parsing, and quiet-aware completion summary helpers.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use animatix::composition::BuildTarget;

static QUIET_MODE: AtomicBool = AtomicBool::new(false);

/// Set global quiet mode (suppresses non-error completion summaries on stderr).
pub fn set_quiet(quiet: bool) {
    QUIET_MODE.store(quiet, Ordering::Relaxed);
}

/// Returns `true` when `-q/--quiet` was passed.
pub fn is_quiet() -> bool {
    QUIET_MODE.load(Ordering::Relaxed)
}

/// Emit a completion summary line to `stderr` unless quiet mode is enabled.
pub fn emit_summary(msg: impl std::fmt::Display) {
    if !is_quiet() {
        eprintln!("{msg}");
    }
}

/// Resolve a scene input path from a file, directory, or `-` (stdin).
///
/// For directories:
/// 1. `<dir>/main.amx` if it exists as a file.
/// 2. Otherwise collect `*.amx` directly in `<dir>` and `<dir>/scenes/` (sorted).
///    - Exactly 1 candidate -> return it.
///    - 0 candidates -> error.
///    - >1 candidates -> error listing relative candidate paths.
pub fn resolve_scene_input(raw: &Path) -> Result<PathBuf, String> {
    if raw == Path::new("-") {
        return Ok(PathBuf::from("-"));
    }
    if raw.is_file() {
        return Ok(raw.to_path_buf());
    }
    if raw.is_dir() {
        let main = raw.join("main.amx");
        if main.is_file() {
            return Ok(main);
        }
        let mut candidates = Vec::new();
        collect_amx_in_dir(raw, &mut candidates);
        let scenes_dir = raw.join("scenes");
        if scenes_dir.is_dir() {
            collect_amx_in_dir(&scenes_dir, &mut candidates);
        }
        candidates.sort();
        candidates.dedup();
        return match candidates.len() {
            1 => Ok(candidates.into_iter().next().expect("len == 1")),
            0 => Err(format!("no .amx scene found in directory '{}'", raw.display())),
            _ => {
                let listed = candidates
                    .iter()
                    .map(|p| p.strip_prefix(raw).unwrap_or(p.as_path()).display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                Err(format!(
                    "multiple .amx scenes found in '{}'; pass one explicitly: {listed}",
                    raw.display()
                ))
            },
        };
    }
    Err(format!("input '{}' does not exist", raw.display()))
}

fn collect_amx_in_dir(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("amx"))
        {
            out.push(path);
        }
    }
}

/// Derive a sibling output path next to `resolved_input` by replacing its
/// extension with `suffix` (which should include any leading `.` or `_`).
///
/// For stdin (`-`), returns `stdin{suffix}` in the current directory.
pub fn derive_sibling_output(resolved_input: &Path, suffix: &str) -> PathBuf {
    if resolved_input == Path::new("-") {
        return PathBuf::from(format!("stdin{suffix}"));
    }
    let stem = resolved_input
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("scene");
    resolved_input.with_file_name(format!("{stem}{suffix}"))
}

/// Parse a finite, non-negative time literal in seconds.
///
/// Accepts plain seconds (`"1.5"`, `"0"`), explicit seconds (`"1.5s"`), or
/// milliseconds (`"400ms"`).
pub fn parse_time_literal(raw: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("time literal cannot be empty".to_string());
    }
    let (num_str, scale) = if let Some(ms) = trimmed.strip_suffix("ms") {
        (ms.trim(), 0.001_f64)
    } else if let Some(secs) = trimmed.strip_suffix('s') {
        (secs.trim(), 1.0_f64)
    } else {
        (trimmed, 1.0_f64)
    };
    let value = num_str
        .parse::<f64>()
        .map_err(|_| format!("invalid time literal '{raw}'; expected e.g. 1.5, 1.5s, or 400ms"))?;
    let seconds = value * scale;
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(format!("time literal '{raw}' must be finite and non-negative"));
    }
    Ok(seconds)
}

/// Parse a comma-separated list of time literals.
pub fn parse_time_list(raw: &str) -> Result<Vec<f64>, String> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push(parse_time_literal(trimmed)?);
    }
    if out.is_empty() {
        return Err("time list cannot be empty".to_string());
    }
    Ok(out)
}

/// Hold-duration specification for video, GIF, frame sequence, and cut review.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum HoldSpec {
    /// `1.0s` for single-scene timelines, `0.0s` for multi-scene compositions.
    #[default]
    Auto,
    /// Explicit non-negative hold duration in seconds.
    Seconds(f64),
}

impl HoldSpec {
    /// Resolve `HoldSpec` against a built target.
    pub fn resolve(self, target: &BuildTarget) -> f64 {
        match self {
            Self::Auto => match target {
                BuildTarget::SingleScene(_) => animatix_render::encode::DEFAULT_HOLD_SECONDS,
                BuildTarget::MultiScene(_) => 0.0,
            },
            Self::Seconds(s) => s,
        }
    }
}

/// Parse `"auto"` or a time literal (e.g. `"0"`, `"1.5"`, `"500ms"`).
pub fn parse_hold_spec(raw: &str) -> Result<HoldSpec, String> {
    if raw.trim().eq_ignore_ascii_case("auto") {
        Ok(HoldSpec::Auto)
    } else {
        parse_time_literal(raw).map(HoldSpec::Seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_time_literals() {
        assert_eq!(parse_time_literal("0").unwrap(), 0.0);
        assert_eq!(parse_time_literal("1.5").unwrap(), 1.5);
        assert_eq!(parse_time_literal("1.5s").unwrap(), 1.5);
        assert!((parse_time_literal("400ms").unwrap() - 0.4).abs() < 1e-9);
        assert!(parse_time_literal("-1").is_err());
        assert!(parse_time_literal("NaN").is_err());
        assert!(parse_time_literal("inf").is_err());
        assert!(parse_time_literal("2m").is_err());
        assert!(parse_time_literal("").is_err());
    }

    #[test]
    fn parses_time_lists() {
        let list = parse_time_list("0, 1.5s, 500ms").unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0], 0.0);
        assert_eq!(list[1], 1.5);
        assert!((list[2] - 0.5).abs() < 1e-9);
        assert!(parse_time_list("").is_err());
    }

    #[test]
    fn derives_sibling_outputs_preserving_parent() {
        assert_eq!(
            derive_sibling_output(Path::new("projects/demo/main.amx"), ".mp4"),
            PathBuf::from("projects/demo/main.mp4")
        );
        assert_eq!(
            derive_sibling_output(Path::new("scenes/fig1.amx"), "_storyboard.png"),
            PathBuf::from("scenes/fig1_storyboard.png")
        );
        assert_eq!(derive_sibling_output(Path::new("-"), ".mp4"), PathBuf::from("stdin.mp4"));
    }

    #[test]
    fn resolves_scene_input_from_dir() {
        let dir = tempfile::tempdir().unwrap();
        let err = resolve_scene_input(dir.path()).unwrap_err();
        assert!(err.contains("no .amx scene found"));

        let single = dir.path().join("only.amx");
        std::fs::write(&single, "").unwrap();
        assert_eq!(resolve_scene_input(dir.path()).unwrap(), single);

        let second = dir.path().join("other.amx");
        std::fs::write(&second, "").unwrap();
        let err = resolve_scene_input(dir.path()).unwrap_err();
        assert!(err.contains("multiple .amx scenes found"));
        assert!(err.contains("only.amx"));
        assert!(err.contains("other.amx"));

        let main = dir.path().join("main.amx");
        std::fs::write(&main, "").unwrap();
        assert_eq!(resolve_scene_input(dir.path()).unwrap(), main);
    }
}
