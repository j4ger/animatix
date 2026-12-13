//! Integration checks for the pure-Rust frame evidence verifier.
//!
//! `verify_frames` is crate-internal while Wave 2 wires the CLI flag, so this
//! file compiles the real source module against the public build helpers that
//! module already uses. That keeps the tests on the shipping implementation
//! instead of a parallel copy.

mod build {
    pub(crate) use animatix_cli::build::try_load_and_build_in;
}

mod extensions {
    pub(crate) use animatix_cli::extensions::CliExtensions;
}

#[path = "../src/review/verify_frames.rs"]
mod verify_frames;

use std::path::{Path, PathBuf};
use std::process::Command;

use verify_frames::{capture_verify_frames, validate_png_file, verify_existing_frames};

const SCENE: &str = "\
import \"helper.amx\" as lib
config { canvas_size: (48, 48), duration: 1 }
#0s
box: Rect, at: (6, 6), size: (24, 24), color: lib::ink
";

fn gpu_available() -> bool {
    match animatix_render::offscreen::OffscreenRenderer::new() {
        Ok(_) => true,
        Err(_) => {
            assert!(
                std::env::var_os("ANIMATIX_REQUIRE_GPU").is_none(),
                "GPU required but no adapter was available"
            );
            false
        },
    }
}

fn project(name: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let directory = tempfile::Builder::new().prefix(name).tempdir().expect("create temp project");
    let scene = directory.path().join("scene.amx");
    std::fs::write(&scene, SCENE).expect("write scene");
    std::fs::write(directory.path().join("helper.amx"), "pub let ink = hex_color(\"336699\")\n")
        .expect("write helper");
    std::fs::write(directory.path().join("extra.amx"), "pub let note = 1\n")
        .expect("write extra input");
    let plan = directory.path().join("plan.json");
    write_plan(&plan, "helper.amx", "0-2");
    (directory, scene, plan)
}

fn write_plan(path: &Path, extra: &str, frames: &str) {
    let plan = serde_json::json!({
        "fps": "30000/1001",
        "checks": [{ "frames": frames, "expect": "box is visible at the origin" }],
        "additional_inputs": [extra],
    });
    std::fs::write(path, serde_json::to_vec_pretty(&plan).unwrap()).expect("write plan");
}

fn valid_png(path: &Path) {
    let mut image = image::RgbaImage::from_pixel(8, 8, image::Rgba([12, 34, 56, 255]));
    image.put_pixel(1, 1, image::Rgba([240, 10, 90, 255]));
    image.save(path).expect("save png");
}

fn capture(scene: &Path, plan: &Path, output: &Path, extras: &[PathBuf]) {
    capture_verify_frames(scene, plan, output, extras, &[], &extensions::CliExtensions::default())
        .expect("capture frames");
}

#[test]
fn verify_frames_valid_png_passes_and_truncated_png_fails() {
    let directory = tempfile::tempdir().unwrap();
    let valid = directory.path().join("valid.png");
    valid_png(&valid);
    validate_png_file(&valid).unwrap();

    let bytes = std::fs::read(&valid).unwrap();
    let truncated = directory.path().join("truncated.png");
    std::fs::write(&truncated, &bytes[..bytes.len() - 5]).unwrap();
    let error = validate_png_file(&truncated).unwrap_err();
    assert!(error.contains("end chunk"), "{error}");
}

#[test]
fn verify_frames_corrupt_iend_crc_fails() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.png");
    valid_png(&source);
    let mut bytes = std::fs::read(&source).unwrap();
    *bytes.last_mut().unwrap() ^= 0xff;
    let corrupt = directory.path().join("corrupt.png");
    std::fs::write(&corrupt, bytes).unwrap();
    let error = validate_png_file(&corrupt).unwrap_err();
    assert!(error.contains("end chunk"), "{error}");
}

#[test]
fn verify_frames_corrupt_idat_with_intact_iend_fails_full_decode() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.png");
    valid_png(&source);
    let mut bytes = std::fs::read(&source).unwrap();
    let mut offset = 8;
    loop {
        let length = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        if &bytes[offset + 4..offset + 8] == b"IDAT" {
            bytes[offset + 8] ^= 0xff;
            break;
        }
        offset += 12 + length;
    }
    assert!(bytes.ends_with(verify_frames::PNG_END_CHUNK));
    let corrupt = directory.path().join("corrupt-idat.png");
    std::fs::write(&corrupt, bytes).unwrap();
    validate_png_file(&corrupt).expect_err("corrupt IDAT must not decode");
}

#[test]
fn verify_frames_additional_inputs_reject_absolute_and_traversal_paths() {
    let (_directory, scene, plan, output) = {
        let (directory, scene, plan) = project("verify-frames-paths");
        let output = directory.path().join("evidence");
        (directory, scene, plan, output)
    };
    for bad in ["../escape.amx", "/tmp/escape.amx"] {
        let error = capture_verify_frames(
            &scene,
            &plan,
            &output,
            &[PathBuf::from(bad)],
            &[],
            &extensions::CliExtensions::default(),
        )
        .unwrap_err();
        assert!(error.contains("relative") || error.contains("traversal"), "{error}");
    }
}

#[test]
fn verify_frames_capture_and_verify_bind_imports_and_additional_inputs() {
    if !gpu_available() {
        return;
    }
    let (directory, scene, plan) = project("verify-frames-e2e");
    let output = directory.path().join("evidence");
    capture(&scene, &plan, &output, &[PathBuf::from("extra.amx")]);

    let receipt = verify_existing_frames(&scene, &output).expect("verify frames");
    assert_eq!(receipt.schema_version, 1);
    assert_eq!(receipt.fps, "30000/1001");
    assert_eq!(receipt.frames.len(), 3);
    assert_eq!(receipt.frames[1].exact_seconds, "1001/30000");
    assert_eq!(receipt.frames[1].file, "frame-000001.png");
    assert!(receipt.additional_inputs_sha256.contains_key("helper.amx"));
    assert!(receipt.additional_inputs_sha256.contains_key("extra.amx"));
    assert_eq!(receipt.imports_sha256.len(), 1, "helper.amx import is hashed");
    for row in &receipt.frames {
        let path = output.join(&row.file);
        assert!(path.is_file(), "{}", path.display());
        assert_eq!(row.sha256.as_deref().unwrap_or_default().len(), 64);
    }
}

#[test]
fn verify_frames_mutating_a_png_fails_verification() {
    if !gpu_available() {
        return;
    }
    let (directory, scene, plan) = project("verify-frames-png");
    let output = directory.path().join("evidence");
    capture(&scene, &plan, &output, &[PathBuf::from("extra.amx")]);
    let png = output.join("frame-000001.png");
    let mut bytes = std::fs::read(&png).unwrap();
    bytes[40] ^= 0x01;
    std::fs::write(&png, bytes).unwrap();
    let error = verify_existing_frames(&scene, &output).unwrap_err();
    assert!(error.contains("Image changed: frame-000001.png"), "{error}");
}

#[test]
fn verify_frames_mutating_source_or_frozen_plan_fails_verification() {
    if !gpu_available() {
        return;
    }
    let (directory, scene, plan) = project("verify-frames-source");
    let output = directory.path().join("evidence");
    capture(&scene, &plan, &output, &[PathBuf::from("extra.amx")]);
    std::fs::write(&scene, format!("{SCENE}\n")).unwrap();
    let error = verify_existing_frames(&scene, &output).unwrap_err();
    assert!(error.contains("Scene source changed"), "{error}");

    let (directory, scene, plan) = project("verify-frames-plan");
    let output = directory.path().join("evidence");
    capture(&scene, &plan, &output, &[PathBuf::from("extra.amx")]);
    let frozen = output.join("expected.json");
    let mut bytes = std::fs::read(&frozen).unwrap();
    bytes.push(b'\n');
    std::fs::write(&frozen, bytes).unwrap();
    let error = verify_existing_frames(&scene, &output).unwrap_err();
    assert!(error.contains("Expectations changed"), "{error}");
}

#[test]
fn verify_frames_mutating_an_additional_input_fails_verification() {
    if !gpu_available() {
        return;
    }
    let (directory, scene, plan) = project("verify-frames-input");
    let output = directory.path().join("evidence");
    capture(&scene, &plan, &output, &[PathBuf::from("extra.amx")]);
    std::fs::write(directory.path().join("extra.amx"), "pub let note = 2\n").unwrap();
    let error = verify_existing_frames(&scene, &output).unwrap_err();
    assert!(error.contains("Additional inputs changed"), "{error}");
}

fn cli_json(output: &std::process::Output) -> serde_json::Value {
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8");
    serde_json::from_str(stdout.trim()).unwrap_or_else(|error| {
        panic!(
            "stdout is not one JSON document: {error}\n--- stdout ---\n{stdout}\n--- stderr ---\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn audit_verify_frames_passes_and_embeds_receipt_in_brief_v5() {
    if !gpu_available() {
        return;
    }
    let (directory, scene, plan) = project("audit-verify-frames-pass");
    let run_dir = directory.path().join("run");
    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .arg("audit")
        .arg(&scene)
        .arg("--verify-frames")
        .arg(&plan)
        .arg("--run-dir")
        .arg(&run_dir)
        .args(["--brief", "--tier", "fast", "--fail-on", "never"])
        .output()
        .expect("run audit --verify-frames");
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let brief = cli_json(&output);
    assert_eq!(brief["schema_version"], 5);
    assert_eq!(brief["kind"], "audit.brief");
    assert_eq!(brief["passed"], true);
    assert_eq!(brief["pipeline"]["builds"], 1);
    let verify = &brief["verify_frames"];
    assert_eq!(verify["status"], "passed");
    assert_eq!(verify["fps"], "30000/1001");
    assert_eq!(verify["frame_count"], 3);
    assert_eq!(verify["frames"].as_array().expect("frames").len(), 3);
    assert_eq!(verify["plan_sha256"].as_str().expect("sha").len(), 64);

    let output_dir = PathBuf::from(verify["output_dir"].as_str().expect("output_dir"));
    assert_eq!(output_dir, run_dir.join("round-1").join("verify-frames"));
    let receipt_path = output_dir.join("receipt.json");
    assert!(receipt_path.is_file(), "{}", receipt_path.display());
    for frame in 0..3 {
        let png = output_dir.join(format!("frame-{frame:06}.png"));
        assert!(png.is_file(), "{}", png.display());
    }
    let receipt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&receipt_path).unwrap()).unwrap();
    assert_eq!(receipt["schema_version"], 1);
    assert_eq!(receipt["fps"], "30000/1001");
    assert_eq!(receipt["frames"].as_array().expect("frames").len(), 3);
    let round_receipt: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(run_dir.join("round-1").join("receipt.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(round_receipt["verify_frames"]["status"], "passed");
    assert_eq!(round_receipt["failed_stage"], serde_json::Value::Null);
}

#[test]
fn audit_verify_frames_invalid_plan_fails_with_failed_stage() {
    let (directory, scene, plan) = project("audit-verify-frames-invalid");
    std::fs::write(
        &plan,
        br#"{"fps": 30, "checks": [{"frames": "0-2", "expect": "box is visible"}]}"#,
    )
    .unwrap();
    let run_dir = directory.path().join("run");
    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .arg("audit")
        .arg(&scene)
        .arg("--verify-frames")
        .arg(&plan)
        .arg("--run-dir")
        .arg(&run_dir)
        .args(["--brief", "--tier", "fast", "--fail-on", "never"])
        .output()
        .expect("run audit --verify-frames");
    assert_eq!(output.status.code(), Some(2));
    let brief = cli_json(&output);
    assert_eq!(brief["schema_version"], 5);
    assert_eq!(brief["passed"], false);
    assert_eq!(brief["failed_stage"], "verify_frames");
    assert_eq!(brief["pipeline"]["builds"], 1);
    assert_eq!(brief["next_action"], "fix_verify_frames");
    assert_eq!(brief["verify_frames"]["status"], "failed");
    assert!(
        brief["verify_frames"]["error"]
            .as_str()
            .is_some_and(|error| error.contains("fps must be a string")),
        "{}",
        brief["verify_frames"]["error"]
    );
    let receipt: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(run_dir.join("round-1").join("receipt.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["failed_stage"], "verify_frames");
    assert_eq!(receipt["verify_frames"]["status"], "failed");
}

#[test]
fn audit_verify_frames_short_circuits_on_build_error() {
    let directory = tempfile::Builder::new().prefix("audit-verify-frames-build").tempdir().unwrap();
    let scene = directory.path().join("scene.amx");
    std::fs::write(&scene, "config { canvas_size: (0.5, 720) }\n#0s\nbox: Rect, size: (10, 10)\n")
        .unwrap();
    let plan = directory.path().join("plan.json");
    write_plan(&plan, "helper.amx", "0");
    std::fs::write(directory.path().join("helper.amx"), "pub let ink = 1\n").unwrap();
    let run_dir = directory.path().join("run");
    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .arg("audit")
        .arg(&scene)
        .arg("--verify-frames")
        .arg(&plan)
        .arg("--run-dir")
        .arg(&run_dir)
        .args(["--brief", "--tier", "fast", "--fail-on", "never"])
        .output()
        .expect("run audit --verify-frames");
    assert_eq!(output.status.code(), Some(2));
    let brief = cli_json(&output);
    assert_eq!(brief["schema_version"], 5);
    assert_eq!(brief["failed_stage"], "build");
    assert_eq!(brief["verify_frames"], serde_json::Value::Null);
    assert!(!run_dir.join("round-1").join("verify-frames").exists());
}
