use std::process::Command;

#[cfg(feature = "video")]
mod common;

#[cfg(feature = "video")]
fn renderer_available() -> bool {
    animatix_render::offscreen::OffscreenRenderer::new().is_ok()
}

#[cfg(feature = "video")]
#[test]
fn explicit_video_scene_selection_reports_unknown_and_empty_scenes_before_replacing_the_output() {
    let (project, input) = common::temp_project(
        "video-chapter",
        "# First\nconfig { duration: 1 }\n# Second\nconfig { duration: 1 }\n",
    );
    let file = project.path().join("output.mp4");
    std::fs::write(&file, b"previous export").unwrap();

    for (scene, message) in [
        ("Missing", "Unknown scene 'Missing'. Available scenes are First, Second."),
        ("Second", "Scene 'Second' has no frames"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args(["--no-color", "render", "video"])
            .arg(&input)
            .args(["--scene", scene, "--duration", "0.5", "-o"])
            .arg(&file)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(message), "{stderr}");
        assert_eq!(std::fs::read(&file).unwrap(), b"previous export");
    }
}

#[cfg(feature = "video")]
#[test]
fn suffix_routing_selects_the_image_subcommand() {
    if !renderer_available() {
        eprintln!("skipping render suffix test: no GPU adapter");
        return;
    }
    let (project, input) = common::temp_project(
        "render-image-suffix",
        "config { canvas_size: (64, 36) }\nbox: Rect, size: (10, 10), color: red\n",
    );
    let output = project.path().join("frame.png");
    let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "render"])
        .arg(&input)
        .args(["--time", "0", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(output.is_file(), "suffix routing should write {}", output.display());
}

#[cfg(feature = "video")]
#[test]
fn explicit_image_subcommand_accepts_its_options() {
    if !renderer_available() {
        eprintln!("skipping explicit image test: no GPU adapter");
        return;
    }
    let (project, input) = common::temp_project(
        "render-image-explicit",
        "config { canvas_size: (64, 36) }\nbox: Rect, size: (10, 10), color: red\n",
    );
    let output = project.path().join("frame.png");
    let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "render", "image"])
        .arg(&input)
        .args([
            "--width",
            "64",
            "--height",
            "36",
            "--time",
            "0",
            "--grayscale",
            "-o",
        ])
        .arg(&output)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(output.is_file());
}

#[cfg(feature = "video")]
#[test]
fn suffix_routing_selects_video_and_gif_subcommands() {
    if !renderer_available() {
        eprintln!("skipping render video/gif test: no GPU adapter");
        return;
    }
    let (project, input) = common::temp_project(
        "render-video-suffix",
        "config { canvas_size: (64, 36) }\nbox: Rect, size: (10, 10), color: red\n",
    );
    let video = project.path().join("clip.mp4");
    let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "render"])
        .arg(&input)
        .args([
            "--width",
            "64",
            "--height",
            "36",
            "--fps",
            "10",
            "--duration",
            "0.2",
            "--no-audio",
            "-o",
        ])
        .arg(&video)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(video.is_file());

    let gif = project.path().join("clip.gif");
    let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "render", "gif"])
        .arg(&input)
        .args([
            "--width",
            "64",
            "--height",
            "36",
            "--fps",
            "5",
            "--duration",
            "0.2",
            "-o",
        ])
        .arg(&gif)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(gif.is_file());
}

#[cfg(feature = "video")]
#[test]
fn render_without_an_output_or_with_an_unknown_extension_is_a_usage_error() {
    for args in [
        &["render", "scene.amx"][..],
        &["render", "scene.amx", "-o", "scene.bmp"][..],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args(["--no-color"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(".png") && stderr.contains("render"), "{stderr}");
    }
}

#[cfg(not(feature = "video"))]
#[test]
fn video_commands_point_to_the_optional_feature_in_default_builds() {
    let feature_hint = "optional 'video' feature";
    let cases: [&[&str]; 5] = [
        &["render", "video", "example.amx"],
        &["render", "gif", "example.amx"],
        &["render", "example.amx", "-o", "out.mp4"],
        &["render", "example.amx", "-o", "out.gif"],
        &["narration", "audio", "example.amx", "-o", "out.m4a"],
    ];
    for args in cases {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args(["--no-color"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(feature_hint), "{args:?}: {stderr}");
        assert!(
            stderr.contains("nix develop --command cargo build -p animatix-cli --features video"),
            "{args:?}: {stderr}"
        );
    }

    for args in [&["vido"][..], &["render", "vido"][..]] {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args(["--no-color"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("unrecognized subcommand"), "{stderr}");
        assert!(!stderr.contains(feature_hint), "{stderr}");
    }
}
