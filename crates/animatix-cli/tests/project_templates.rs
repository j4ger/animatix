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
        ("algorithm", "main.amx"),
        ("derivation", "main.amx"),
        ("architecture", "main.amx"),
        ("metrics", "main.amx"),
        ("mechanism-3d", "main.amx"),
        ("narrated", "main.amx"),
        ("launch", "main.amx"),
        ("shorts", "main.amx"),
        ("square", "main.amx"),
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
    assert!(source.contains("appearance: light"), "{source}");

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

#[test]
fn all_video_starters_and_script_scaffold_pass_portrait_shorts_safe_area_audit() {
    let root = tempfile::tempdir().expect("temporary portrait audit directory");
    let templates = [
        "minimal",
        "explainer",
        "code",
        "algorithm",
        "derivation",
        "architecture",
        "metrics",
        "mechanism-3d",
        "narrated",
        "launch",
        "square",
    ];

    for template in templates {
        let init = run(root.path(), &["init", "--template", template, template]);
        assert!(init.status.success(), "{template}: {init:?}");

        for canvas in ["1280x720", "1080x1920", "1080x1080"] {
            let audit = run(
                root.path(),
                &[
                    "audit",
                    template,
                    "--tier",
                    "fast",
                    "--canvas",
                    canvas,
                    "--format",
                    "json",
                    "--fail-on",
                    "never",
                ],
            );
            assert!(
                audit.status.success(),
                "{template}@{canvas} audit failed: stdout={} stderr={}",
                String::from_utf8_lossy(&audit.stdout),
                String::from_utf8_lossy(&audit.stderr)
            );
            let report: Value = serde_json::from_slice(&audit.stdout).unwrap();
            let findings = report["findings"].as_array().cloned().unwrap_or_default();
            let bad: Vec<&Value> = findings
                .iter()
                .filter(|f| {
                    let code = f["code"].as_str().unwrap_or_default();
                    let sev = f["severity"].as_str().unwrap_or_default();
                    sev == "error"
                        || matches!(
                            code,
                            "layout.platform-safe-area"
                                | "actor.clipped"
                                | "text.overflow"
                                | "overlap.undeclared"
                        )
                })
                .collect();
            assert!(
                bad.is_empty(),
                "{template}@{canvas} had layout or portrait safe-area defects: {bad:#?}"
            );
        }
    }

    let script = root.path().join("talk.md");
    std::fs::write(
        &script,
        "# Hook\n- Ship [fast] responsive scenes from one file.\n\n# Demo\nCaptions stay clear of portrait chrome.\n",
    )
    .unwrap();
    let init_from = run(root.path(), &["init", "talk-proj", "--from", "talk.md"]);
    assert!(init_from.status.success(), "{init_from:?}");
    std::fs::write(
        root.path().join("talk-proj/chapters/hook.speech.json"),
        r#"{"duration":2.8,"markers":{"fast":0.4},"segments":[{"id":0,"start":0.1,"end":2.5,"text":"Ship fast responsive scenes from one file.","words":[{"word":"Ship","start":0.1,"end":0.35},{"word":"fast","start":0.4,"end":0.75},{"word":"responsive","start":0.8,"end":1.35},{"word":"scenes","start":1.4,"end":1.8},{"word":"from","start":1.85,"end":2.1},{"word":"one","start":2.12,"end":2.3},{"word":"file.","start":2.32,"end":2.5}]}]}"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("talk-proj/chapters/demo.speech.json"),
        r#"{"duration":2.8,"markers":{},"segments":[{"id":0,"start":0.1,"end":2.4,"text":"Captions stay clear of portrait chrome.","words":[{"word":"Captions","start":0.1,"end":0.6},{"word":"stay","start":0.65,"end":0.95},{"word":"clear","start":1.0,"end":1.35},{"word":"of","start":1.4,"end":1.55},{"word":"portrait","start":1.6,"end":2.0},{"word":"chrome.","start":2.05,"end":2.4}]}]}"#,
    )
    .unwrap();

    let audit_from = run(
        root.path(),
        &[
            "audit",
            "talk-proj",
            "--tier",
            "fast",
            "--canvas",
            "1080x1920",
            "--format",
            "json",
            "--fail-on",
            "never",
        ],
    );
    assert!(audit_from.status.success(), "{audit_from:?}");
    let report: Value = serde_json::from_slice(&audit_from.stdout).unwrap();
    let findings = report["findings"].as_array().cloned().unwrap_or_default();
    let safe_area: Vec<&Value> = findings
        .iter()
        .filter(|f| {
            matches!(
                f["code"].as_str().unwrap_or_default(),
                "layout.platform-safe-area" | "actor.clipped" | "text.overflow"
            )
        })
        .collect();
    assert!(
        safe_area.is_empty(),
        "init --from portrait audit had safe-area/clipping defects: {safe_area:#?}"
    );

    // Dedicated shorts template carries platform safe-area constants and passes --policy shorts.
    let init_shorts = run(root.path(), &["init", "--template", "shorts", "shorts-proj"]);
    assert!(init_shorts.status.success(), "{init_shorts:?}");
    let audit_shorts = run(
        root.path(),
        &[
            "audit",
            "shorts-proj",
            "--policy",
            "shorts",
            "--tier",
            "fast",
            "--canvas",
            "1080x1920",
            "--format",
            "json",
            "--fail-on",
            "never",
        ],
    );
    assert!(audit_shorts.status.success(), "{audit_shorts:?}");
    let shorts_report: Value = serde_json::from_slice(&audit_shorts.stdout).unwrap();
    let shorts_findings = shorts_report["findings"].as_array().cloned().unwrap_or_default();
    let shorts_bad: Vec<&Value> = shorts_findings
        .iter()
        .filter(|f| {
            let code = f["code"].as_str().unwrap_or_default();
            let sev = f["severity"].as_str().unwrap_or_default();
            sev == "error"
                || matches!(
                    code,
                    "layout.platform-safe-area"
                        | "actor.clipped"
                        | "text.overflow"
                        | "overlap.undeclared"
                )
        })
        .collect();
    assert!(
        shorts_bad.is_empty(),
        "shorts template failed --policy shorts audit: {shorts_bad:#?}"
    );
}

fn write_mono_pcm_wav(path: &Path, sample_rate: u32, duration_s: u32) {
    let num_samples = sample_rate * duration_s;
    let data_bytes = num_samples * 2;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..num_samples {
        let t = i as f32 / sample_rate as f32;
        let sample = ((2.0 * std::f32::consts::PI * 220.0 * t).sin() * 4000.0) as i16;
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, buf).expect("write mono PCM wav");
}

#[test]
fn first_run_narrated_mp4_smoke_outside_repo_verifies_relative_media_and_av_sync() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }
    let ffmpeg_ok = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ffmpeg_ok {
        eprintln!("skipping narrated MP4 smoke: ffmpeg not available");
        return;
    }

    let root = tempfile::tempdir().expect("isolated outside-repo project dir");
    let init = run(root.path(), &["init", "--template", "narrated", "demo-30s"]);
    assert!(init.status.success(), "init narrated failed: {init:?}");

    let project_dir = root.path().join("demo-30s");
    let media_dir = project_dir.join("media");
    std::fs::create_dir_all(&media_dir).expect("create relative media dir");
    write_mono_pcm_wav(&media_dir.join("voice.wav"), 8000, 30);

    let scene_src = r#"config {
  theme: "studio",
  appearance: dark,
  canvas: (320, 180),
  duration: 30s
}

#0s
  voice: Audio, source: "media/voice.wav", volume: 0.8
  title: Text("First-Run 30s Narrated Smoke"), at: center, font_size: 16, color: theme.color.ink
  caption: Text("Opening cue"), at: (50%, 82%), font_size: 12, color: theme.color.accent

#15s
  caption.text = "Midpoint cue"

#28s
  caption.text = "Closing cue"
"#;
    std::fs::write(project_dir.join("main.amx"), scene_src).expect("write 30s scene");

    let check = run(&project_dir, &["check", "main.amx", "--format", "json"]);
    assert!(
        check.status.success(),
        "check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let check_report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(check_report["passed"], true, "{check_report}");

    let render = run(&project_dir, &["render", "main.amx", "--fps", "10", "-o", "out.mp4"]);
    assert!(
        render.status.success(),
        "30s narrated MP4 render failed: stdout={} stderr={}",
        String::from_utf8_lossy(&render.stdout),
        String::from_utf8_lossy(&render.stderr)
    );

    let out_mp4 = project_dir.join("out.mp4");
    assert!(out_mp4.is_file(), "expected {}", out_mp4.display());
    assert!(
        std::fs::metadata(&out_mp4).unwrap().len() > 1024,
        "rendered MP4 is unexpectedly small"
    );

    if let Ok(probe) = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name:format=duration",
            "-of",
            "json",
        ])
        .arg(&out_mp4)
        .output()
        && probe.status.success()
    {
        let meta: Value = serde_json::from_slice(&probe.stdout).expect("parse ffprobe json");
        let streams = meta["streams"].as_array().expect("streams array");
        assert!(
            streams.iter().any(|s| s["codec_type"] == "video"),
            "missing video stream in {meta}"
        );
        assert!(
            streams.iter().any(|s| s["codec_type"] == "audio"),
            "missing audio stream in {meta}"
        );
        let duration_s: f64 = meta["format"]["duration"]
            .as_str()
            .expect("format.duration")
            .parse()
            .expect("parse duration");
        assert!(
            (29.0..=31.0).contains(&duration_s),
            "expected ~30s narrated MP4 duration, got {duration_s}s ({meta})"
        );
    }
}
