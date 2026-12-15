//! `cargo xtask sync-theme`: generate Web CSS tokens from `crates/animatix-gui/src/app/design_tokens/editor-theme.json`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use clap::Args as ClapArgs;
use serde_json::{Map, Value};
use tracing::error;

const DEFAULT_INPUT_PATH: &str = "crates/animatix-gui/src/app/design_tokens/editor-theme.json";
const DEFAULT_OUTPUT_PATH: &str = "web/app/src/styles/generated-tokens.css";
const GENERATED_HEADER: &str = "/* Generated from crates/animatix-gui/src/app/design_tokens/editor-theme.json by `cargo xtask sync-theme`. Do not edit by hand. */";

const UI_TOKEN_MAPPINGS: &[(&str, &str, &str)] = &[
    ("--bg", "surface", "base"),
    ("--panel", "surface", "panel"),
    ("--surface", "surface", "surface"),
    ("--raised", "surface", "widget"),
    ("--ink", "text", "primary"),
    ("--muted", "text", "muted"),
    ("--line", "border", "subtle"),
    ("--edge", "border", "default"),
    ("--accent", "accent", "primary"),
    ("--accent-2", "accent", "cyan"),
    ("--on-accent", "text", "on_accent"),
    ("--error-text", "status", "error"),
    ("--error-surface", "status", "error_faint"),
    ("--warning-text", "status", "warning"),
];

const SYNTAX_TOKEN_MAPPINGS: &[(&str, &str)] = &[
    ("--syntax-keyframe", "keyframe"),
    ("--syntax-cue", "cue"),
    ("--syntax-keyword", "keyword"),
    ("--syntax-type", "type"),
    ("--syntax-property", "property"),
    ("--syntax-parameter", "parameter"),
    ("--syntax-function", "function"),
    ("--syntax-label", "label"),
    ("--syntax-string", "string"),
    ("--syntax-number", "number"),
    ("--syntax-enum-member", "enumMember"),
    ("--syntax-modifier", "modifier"),
    ("--syntax-comment", "comment"),
];

/// CLI argument bundle for `cargo xtask sync-theme`.
#[derive(ClapArgs, Debug)]
pub struct SyncThemeArgs {
    /// Check whether the generated CSS tokens file is up to date without writing
    #[arg(long)]
    pub check: bool,

    /// Path to the shared editor theme JSON file
    #[arg(long, default_value = DEFAULT_INPUT_PATH)]
    pub input: PathBuf,

    /// Path to the generated CSS tokens file
    #[arg(long, default_value = DEFAULT_OUTPUT_PATH)]
    pub output: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
enum SyncOutcome {
    Synced { message: String },
    Drifted { message: String },
}

#[derive(Debug, PartialEq, Eq)]
struct SyncError {
    message: String,
}

fn require_object<'a>(
    parent: &'a Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<&'a Map<String, Value>, String> {
    let value = parent
        .get(key)
        .ok_or_else(|| format!("missing required section '{context}.{key}'"))?;
    value
        .as_object()
        .ok_or_else(|| format!("section '{context}.{key}' must be a JSON object"))
}

fn require_non_empty_str<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<&'a str, String> {
    let value = obj
        .get(key)
        .ok_or_else(|| format!("missing required token '{context}.{key}'"))?;
    let text = value
        .as_str()
        .ok_or_else(|| format!("token '{context}.{key}' must be a string"))?;
    if text.trim().is_empty() {
        return Err(format!("token '{context}.{key}' must be a non-empty string"));
    }
    Ok(text)
}

fn render_css_from_str(json_str: &str) -> Result<String, String> {
    let value: Value =
        serde_json::from_str(json_str).map_err(|err| format!("invalid theme JSON: {err}"))?;
    let root = value
        .as_object()
        .ok_or_else(|| "theme JSON root must be an object".to_string())?;

    let light = require_object(root, "light", "root")?;
    let dark = require_object(root, "dark", "root")?;
    let syntax = require_object(root, "syntax", "root")?;
    let syntax_light = require_object(syntax, "light", "syntax")?;
    let syntax_dark = require_object(syntax, "dark", "syntax")?;

    let mut css = String::new();
    let _ = writeln!(css, "{GENERATED_HEADER}");
    let _ = writeln!(css, ":root {{");

    for &(css_var, group, key) in UI_TOKEN_MAPPINGS {
        let light_group = require_object(light, group, "light")?;
        let dark_group = require_object(dark, group, "dark")?;
        let light_val = require_non_empty_str(light_group, key, &format!("light.{group}"))?;
        let dark_val = require_non_empty_str(dark_group, key, &format!("dark.{group}"))?;
        let _ = writeln!(css, "  {css_var}: light-dark({light_val}, {dark_val});");
    }

    for &(css_var, role) in SYNTAX_TOKEN_MAPPINGS {
        let light_val = require_non_empty_str(syntax_light, role, "syntax.light")?;
        let dark_val = require_non_empty_str(syntax_dark, role, "syntax.dark")?;
        let _ = writeln!(css, "  {css_var}: light-dark({light_val}, {dark_val});");
    }

    let _ = writeln!(css, "}}");
    Ok(css)
}

fn render_css_from_path(input: &Path) -> Result<String, SyncError> {
    let raw = std::fs::read_to_string(input).map_err(|err| SyncError {
        message: format!("cannot read {}: {err}", input.display()),
    })?;
    render_css_from_str(&raw).map_err(|message| SyncError {
        message: format!("invalid theme schema in {}: {message}", input.display()),
    })
}

fn execute(args: &SyncThemeArgs) -> Result<SyncOutcome, SyncError> {
    let generated = render_css_from_path(&args.input)?;

    if args.check {
        return match std::fs::read_to_string(&args.output) {
            Ok(existing) if existing == generated => Ok(SyncOutcome::Synced {
                message: format!("Theme tokens are up to date: {}", args.output.display()),
            }),
            Ok(_) => Ok(SyncOutcome::Drifted {
                message: format!(
                    "Theme tokens are out of date at {} (run `cargo xtask sync-theme` to regenerate)",
                    args.output.display()
                ),
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(SyncOutcome::Drifted {
                message: format!(
                    "Generated theme tokens missing at {} (run `cargo xtask sync-theme` to generate)",
                    args.output.display()
                ),
            }),
            Err(err) => Err(SyncError {
                message: format!("cannot read {}: {err}", args.output.display()),
            }),
        };
    }

    if let Some(parent) = args.output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|err| SyncError {
            message: format!("cannot create parent directory {}: {err}", parent.display()),
        })?;
    }
    std::fs::write(&args.output, &generated).map_err(|err| SyncError {
        message: format!("cannot write {}: {err}", args.output.display()),
    })?;
    Ok(SyncOutcome::Synced {
        message: format!("Generated {} from {}", args.output.display(), args.input.display()),
    })
}

/// Run `cargo xtask sync-theme` and own its process exit code.
pub fn run(args: SyncThemeArgs) {
    match execute(&args) {
        Ok(SyncOutcome::Synced { message }) => {
            println!("{message}");
            std::process::exit(0);
        },
        Ok(SyncOutcome::Drifted { message }) => {
            error!("{message}");
            std::process::exit(1);
        },
        Err(err) => {
            error!("{}", err.message);
            std::process::exit(2);
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("tools/xtask crate sits under workspace root")
            .to_path_buf()
    }

    #[test]
    fn renders_deterministic_css_from_editor_theme() {
        let input_path = workspace_root().join(DEFAULT_INPUT_PATH);
        let raw = std::fs::read_to_string(&input_path)
            .expect("read crates/animatix-gui/src/app/design_tokens/editor-theme.json");
        let first = render_css_from_str(&raw).expect("render CSS tokens");
        let second = render_css_from_str(&raw).expect("render CSS tokens deterministically");
        assert_eq!(first, second);

        let expected = "\
/* Generated from crates/animatix-gui/src/app/design_tokens/editor-theme.json by `cargo xtask sync-theme`. Do not edit by hand. */
:root {
  --bg: light-dark(#ffffff, #08090b);
  --panel: light-dark(#f7f7f5, #101215);
  --surface: light-dark(#f0f0ed, #15181c);
  --raised: light-dark(#f4f4f1, #1b1f25);
  --ink: light-dark(#0d0e10, #f7f7f5);
  --muted: light-dark(#57595e, #9498a0);
  --line: light-dark(rgba(13, 14, 16, 0.11), rgba(247, 247, 245, 0.09));
  --edge: light-dark(rgba(13, 14, 16, 0.22), rgba(247, 247, 245, 0.17));
  --accent: light-dark(#d92b0f, #ff3b1f);
  --accent-2: light-dark(#1d4ed8, #3b82f6);
  --on-accent: light-dark(#ffffff, #ffffff);
  --error-text: light-dark(#b42318, #ff8f80);
  --error-surface: light-dark(#fbeae8, #361816);
  --warning-text: light-dark(#88600f, #f0bf68);
  --syntax-keyframe: light-dark(#c9270d, #ff5a42);
  --syntax-cue: light-dark(#8a5a00, #f0bf68);
  --syntax-keyword: light-dark(#7e3387, #d8aff1);
  --syntax-type: light-dark(#0f5b78, #7dd3fc);
  --syntax-property: light-dark(#4b469c, #b9b8f1);
  --syntax-parameter: light-dark(#865020, #f7c48e);
  --syntax-function: light-dark(#604091, #d5abfd);
  --syntax-label: light-dark(#1d4ed8, #93c5fd);
  --syntax-string: light-dark(#3d6314, #b7e18f);
  --syntax-number: light-dark(#9a4b1e, #f2b880);
  --syntax-enum-member: light-dark(#843656, #f6a8ca);
  --syntax-modifier: light-dark(#146c43, #6ee7b7);
  --syntax-comment: light-dark(#646870, #8c919b);
}
";
        assert_eq!(first, expected);
    }

    #[test]
    fn check_mode_reports_missing_stale_and_synced_outputs_in_temp_dir() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let input = dir.path().join("editor-theme.json");
        let output = dir.path().join("nested/generated-tokens.css");
        let source = std::fs::read_to_string(workspace_root().join(DEFAULT_INPUT_PATH))
            .expect("read workspace theme JSON");
        std::fs::write(&input, &source).expect("write temp theme JSON");

        let check_args = SyncThemeArgs {
            check: true,
            input: input.clone(),
            output: output.clone(),
        };
        assert!(matches!(execute(&check_args), Ok(SyncOutcome::Drifted { .. })));

        let write_args = SyncThemeArgs {
            check: false,
            input: input.clone(),
            output: output.clone(),
        };
        assert!(matches!(execute(&write_args), Ok(SyncOutcome::Synced { .. })));
        assert!(matches!(execute(&check_args), Ok(SyncOutcome::Synced { .. })));

        std::fs::write(&output, "/* stale */\n").expect("write stale output");
        assert!(matches!(execute(&check_args), Ok(SyncOutcome::Drifted { .. })));
    }

    #[test]
    fn rejects_missing_or_empty_required_tokens() {
        let missing_syntax = r#"{ "light": {}, "dark": {} }"#;
        assert!(render_css_from_str(missing_syntax).is_err());

        let raw = std::fs::read_to_string(workspace_root().join(DEFAULT_INPUT_PATH))
            .expect("read workspace theme JSON");
        let mut parsed: Value = serde_json::from_str(&raw).expect("parse workspace theme JSON");
        parsed["syntax"]["dark"]["enumMember"] = Value::String("   ".to_string());
        let err = render_css_from_str(&parsed.to_string()).unwrap_err();
        assert!(err.contains("syntax.dark.enumMember"), "unexpected error: {err}");
    }

    #[test]
    fn workspace_generated_tokens_match_editor_theme_ssot() {
        let root = workspace_root();
        let generated = render_css_from_path(&root.join(DEFAULT_INPUT_PATH))
            .expect("render CSS from crates/animatix-gui/src/app/design_tokens/editor-theme.json");
        let committed = std::fs::read_to_string(root.join(DEFAULT_OUTPUT_PATH))
            .expect("read web/app/src/styles/generated-tokens.css");
        assert_eq!(committed, generated);
    }
}
