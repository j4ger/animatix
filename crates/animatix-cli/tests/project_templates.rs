//! Exercise installed starter sources independently of the repository layout.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_animatix"))
        .current_dir(root)
        .args(args)
        .output()
        .expect("launch animatix")
}

#[test]
fn all_five_starters_init_without_copied_layout_and_explainer_reflows_for_portrait() {
    let root = tempfile::tempdir().expect("temporary starter directory");
    let templates = [
        ("minimal", "main.amx"),
        ("article", "scenes/fig1_example.amx"),
        ("explainer", "main.amx"),
        ("code", "main.amx"),
        ("narrated", "main.amx"),
        ("launch", "main.amx"),
    ];

    for (template, entry) in templates {
        let init = run(root.path(), &["init", "--template", template, template]);
        assert!(init.status.success(), "{template}: {init:?}");
        assert!(
            !root.path().join(template).join("layout.amx").exists(),
            "{template}: layout.amx should not be copied into user project"
        );
        let path = format!("{template}/{entry}");
        let fmt_check = run(root.path(), &["fmt", "--check", template]);
        assert!(fmt_check.status.success(), "{template} failed fmt --check: {fmt_check:?}");
        let check = run(root.path(), &["check", &path, "--format", "json"]);
        assert!(check.status.success(), "{template}: {check:?}");
        let report: Value = serde_json::from_slice(&check.stdout).unwrap();
        assert_eq!(report["passed"], true, "{template}: {report}");
        assert!(
            report["errors"]
                .as_array()
                .is_none_or(|errors| errors.iter().all(|d| d["severity"] == "hint")),
            "{template}: {report}"
        );
    }

    let explainer = root.path().join("explainer/main.amx");
    let source = std::fs::read_to_string(&explainer).unwrap();
    std::fs::write(&explainer, source.replace("(1280, 720)", "(720, 1280)")).unwrap();
    let measure = run(
        root.path(),
        &[
            "audit",
            "explainer/main.amx",
            "--tier",
            "fast",
            "--format",
            "facts",
            "--at",
            "4.8",
            "--run-dir",
            "runs-facts",
            "--display-width",
            "360",
        ],
    );
    assert!(measure.status.success(), "{measure:?}");
    let report: Value = serde_json::from_slice(&measure.stdout).unwrap();
    assert_eq!(report["target"]["canvas_size"], serde_json::json!([720, 1280]));
    let actors = report["frames"][0]["actors"].as_array().unwrap();
    for label in ["chart", "expression", "page.title_text", "conclusion"] {
        let actor = actors
            .iter()
            .find(|a| a["label"] == label)
            .unwrap_or_else(|| panic!("missing actor '{label}' in {actors:?}"));
        assert_eq!(actor["on_frame_fraction"], 1.0, "{label}: {actor}");
        assert!(actor["draw_commands"].as_u64().unwrap_or(0) > 0, "{label}: {actor}");
    }

    std::fs::write(&explainer, source.replace("@primary", "@primry")).unwrap();
    let check = run(root.path(), &["check", "explainer/main.amx", "--format", "json"]);
    assert!(!check.status.success());
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert!(
        report["errors"].as_array().unwrap().iter().any(|d| {
            d["code"] == "invalid-component-slot"
                && d["message"].as_str().unwrap_or_default().contains("@primry")
        }),
        "{report}"
    );
}

#[test]
fn init_with_theme_and_appearance_patches_config_cleanly() {
    let root = tempfile::tempdir().expect("temporary themed directory");
    let init = run(
        root.path(),
        &[
            "init",
            "--template",
            "minimal",
            "--theme",
            "blueprint",
            "--appearance",
            "light",
            "themed",
        ],
    );
    assert!(init.status.success(), "{init:?}");

    let entry = root.path().join("themed/main.amx");
    let source = std::fs::read_to_string(&entry).unwrap();
    assert!(source.contains(r#"theme: "blueprint""#), "{source}");
    assert!(source.contains(r#"appearance: "light""#), "{source}");

    let check = run(root.path(), &["check", "themed/main.amx", "--format", "json"]);
    assert!(check.status.success(), "{check:?}");
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["passed"], true, "{report}");
}

#[test]
fn eject_std_layout_writes_layout_file_and_refuses_overwrite() {
    let root = tempfile::tempdir().expect("temporary eject directory");
    let eject = run(root.path(), &["eject", "std/layout"]);
    assert!(eject.status.success(), "{eject:?}");

    let ejected = root.path().join("layout.amx");
    assert!(ejected.is_file());
    let content = std::fs::read_to_string(&ejected).unwrap();
    assert!(content.contains("pub component Frame"), "{content}");

    let second = run(root.path(), &["eject", "std/layout"]);
    assert!(!second.status.success(), "second eject should refuse to overwrite");
}

#[test]
fn init_accepts_legacy_template_alias_math_explainer() {
    let root = tempfile::tempdir().expect("temporary legacy alias directory");
    let init = run(root.path(), &["init", "--template", "math-explainer", "legacy"]);
    assert!(init.status.success(), "{init:?}");

    let stdout = String::from_utf8_lossy(&init.stdout);
    assert!(stdout.contains("Created explainer project"), "{stdout}");
    assert!(!root.path().join("legacy/layout.amx").exists());

    let entry = root.path().join("legacy/main.amx");
    let source = std::fs::read_to_string(&entry).unwrap();
    assert!(source.contains("import \"std/layout\""), "{source}");
    assert!(source.contains("PlotCurve"), "{source}");

    let check = run(root.path(), &["check", "legacy/main.amx", "--format", "json"]);
    assert!(check.status.success(), "{check:?}");
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["passed"], true, "{report}");
}

#[test]
fn init_from_markdown_script_generates_clean_project() {
    let root = tempfile::tempdir().expect("temporary script directory");
    let script = root.path().join("talk.md");
    std::fs::write(&script, "# Opening\nWelcome to Animatix.\n\n# Closing\nThat is all.\n")
        .unwrap();

    let init = run(root.path(), &["init", "from-script", "--from", "talk.md"]);
    assert!(init.status.success(), "init --from failed: {init:?}");

    let main = root.path().join("from-script/main.amx");
    assert!(main.is_file(), "expected from-script/main.amx");
    let source = std::fs::read_to_string(&main).unwrap();
    assert!(source.contains("Audio, source:"), "expected Audio, source: in {source}");

    let check = run(root.path(), &["check", "from-script", "--format", "json"]);
    assert!(check.status.success(), "check on init --from project failed: {check:?}");
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["passed"], true, "{report}");
    assert!(
        report["errors"]
            .as_array()
            .is_none_or(|errors| errors.iter().all(|d| d["severity"] != "error")),
        "{report}"
    );
}

#[test]
fn render_preset_shorts_1080p_reflows_explainer_to_portrait_without_explicit_canvas() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }
    let root = tempfile::tempdir().expect("temporary shorts directory");
    let init = run(root.path(), &["init", "--template", "explainer", "shorts"]);
    assert!(init.status.success(), "{init:?}");

    let out = root.path().join("shorts.png");
    let render = run(
        root.path(),
        &[
            "render",
            "shorts",
            "--preset",
            "shorts-1080p",
            "--at",
            "4.8",
            "-o",
            "shorts.png",
        ],
    );
    assert!(render.status.success(), "shorts render failed: {render:?}");
    let img = image::open(&out).expect("open shorts.png");
    assert_eq!(
        (img.width(), img.height()),
        (1080, 1920),
        "--preset shorts-1080p must sync portrait output dimensions"
    );
}
