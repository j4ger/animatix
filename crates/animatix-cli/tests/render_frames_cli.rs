use std::fs;
use std::process::Command;

fn animatix_bin() -> &'static str {
    env!("CARGO_BIN_EXE_animatix")
}

#[test]
fn render_frames_exports_png_webp_manifest_and_supports_overwrite_and_resume() {
    let dir = tempfile::tempdir().unwrap();
    let scene = dir.path().join("demo.amx");
    fs::write(
        &scene,
        "config { canvas_size: (64, 48) }\nc: Circle, radius: 14, color: #3b82f6\n#0.5s\nc: Circle, radius: 20, color: #ef4444 [0.5s]\n",
    )
    .unwrap();

    // 1. Export PNG sequence with manifest and closed endpoint via flat `render --format frames`.
    let out_png = dir.path().join("png_out");
    let status = Command::new(animatix_bin())
        .args([
            "render",
            scene.to_str().unwrap(),
            "--format",
            "frames",
            "-o",
            out_png.to_str().unwrap(),
            "--fps",
            "2",
            "--start",
            "0",
            "--end",
            "1",
            "--include-end",
            "--pattern",
            "shot_{index:04}",
            "--manifest",
        ])
        .status()
        .unwrap();
    assert!(status.success(), "PNG frame export failed");

    for idx in 0..=2 {
        let p = out_png.join(format!("shot_{idx:04}.png"));
        assert!(p.is_file(), "missing {}", p.display());
        let img = image::open(&p).unwrap();
        assert_eq!((img.width(), img.height()), (64, 48));
    }

    let manifest_raw = fs::read_to_string(out_png.join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw).unwrap();
    assert_eq!(manifest["width"], 64);
    assert_eq!(manifest["height"], 48);
    assert_eq!(manifest["frames"].as_array().unwrap().len(), 3);
    assert_eq!(manifest["ffmpeg_pattern"], "shot_%04d.png");

    // 2. Default policy overwrites existing frames cleanly.
    let overwrite = Command::new(animatix_bin())
        .args([
            "render",
            scene.to_str().unwrap(),
            "--format",
            "frames",
            "-o",
            out_png.to_str().unwrap(),
            "--fps",
            "2",
            "--start",
            "0",
            "--end",
            "1",
            "--include-end",
            "--pattern",
            "shot_{index:04}",
        ])
        .output()
        .unwrap();
    assert!(
        overwrite.status.success(),
        "default frame export should overwrite cleanly: {}",
        String::from_utf8_lossy(&overwrite.stderr)
    );

    // 3. --resume skips valid existing frames cleanly.
    let resume = Command::new(animatix_bin())
        .args([
            "render",
            scene.to_str().unwrap(),
            "--format",
            "frames",
            "-o",
            out_png.to_str().unwrap(),
            "--fps",
            "2",
            "--start",
            "0",
            "--end",
            "1",
            "--include-end",
            "--pattern",
            "shot_{index:04}",
            "--resume",
        ])
        .status()
        .unwrap();
    assert!(resume.success(), "--resume failed");

    // 4. WebP export with half-open cadence via --frame-format webp.
    let out_webp = dir.path().join("webp_out");
    let webp_status = Command::new(animatix_bin())
        .args([
            "render",
            scene.to_str().unwrap(),
            "--format",
            "frames",
            "-o",
            out_webp.to_str().unwrap(),
            "--fps",
            "2",
            "--frame-format",
            "webp",
            "--start",
            "0",
            "--end",
            "1",
        ])
        .status()
        .unwrap();
    assert!(webp_status.success(), "WebP frame export failed");
    assert!(out_webp.join("frame_000000.webp").is_file());
    assert!(out_webp.join("frame_000001.webp").is_file());
    assert!(!out_webp.join("frame_000002.webp").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn headless_render_without_xdg_runtime_dir_emits_no_wayland_stderr_noise() {
    let dir = tempfile::tempdir().unwrap();
    let scene = dir.path().join("headless.amx");
    fs::write(
        &scene,
        "config { canvas_size: (64, 48) }\nc: Circle, radius: 14, color: #3b82f6\n",
    )
    .unwrap();

    // 1. Unset XDG_RUNTIME_DIR.
    let out_unset = dir.path().join("unset.png");
    let output_unset = Command::new(animatix_bin())
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("WAYLAND_DISPLAY")
        .args([
            "render",
            scene.to_str().unwrap(),
            "--format",
            "image",
            "--at",
            "0",
            "-o",
            out_unset.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let stderr_unset = String::from_utf8_lossy(&output_unset.stderr);
    assert!(
        output_unset.status.success(),
        "headless render failed without XDG_RUNTIME_DIR: {stderr_unset}"
    );
    assert!(out_unset.is_file(), "expected output PNG to exist");
    assert!(
        !stderr_unset.contains("XDG_RUNTIME_DIR"),
        "unexpected XDG_RUNTIME_DIR stderr noise when unset: {stderr_unset}"
    );

    // 2. Nonexistent XDG_RUNTIME_DIR.
    let out_invalid = dir.path().join("invalid.png");
    let output_invalid = Command::new(animatix_bin())
        .env("XDG_RUNTIME_DIR", dir.path().join("does-not-exist"))
        .env_remove("WAYLAND_DISPLAY")
        .args([
            "render",
            scene.to_str().unwrap(),
            "--format",
            "image",
            "--at",
            "0",
            "-o",
            out_invalid.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let stderr_invalid = String::from_utf8_lossy(&output_invalid.stderr);
    assert!(
        output_invalid.status.success(),
        "headless render failed with nonexistent XDG_RUNTIME_DIR: {stderr_invalid}"
    );
    assert!(out_invalid.is_file(), "expected output PNG to exist");
    assert!(
        !stderr_invalid.contains("XDG_RUNTIME_DIR"),
        "unexpected XDG_RUNTIME_DIR stderr noise when invalid: {stderr_invalid}"
    );
}
