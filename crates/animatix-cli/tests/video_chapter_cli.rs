use std::process::Command;

use crate::common;

fn renderer_available() -> bool {
    animatix_render::offscreen::OffscreenRenderer::new().is_ok()
}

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
            .args(["--no-color", "render"])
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

#[test]
fn suffix_routing_selects_the_image_output() {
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
        .args(["--at", "0", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(output.is_file(), "suffix routing should write {}", output.display());
}

#[test]
fn flat_render_accepts_image_options() {
    if !renderer_available() {
        eprintln!("skipping flat image test: no GPU adapter");
        return;
    }
    let (project, input) = common::temp_project(
        "render-image-explicit",
        "config { canvas_size: (64, 36) }\nbox: Rect, size: (10, 10), color: red\n",
    );
    let output = project.path().join("frame.png");
    let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "render"])
        .arg(&input)
        .args([
            "--width",
            "64",
            "--height",
            "36",
            "--at",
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

#[test]
fn suffix_routing_selects_video_and_gif_outputs() {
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
        .args(["--no-color", "render"])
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

#[test]
fn render_with_an_unknown_extension_is_a_usage_error() {
    let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "render", "scene.amx", "-o", "scene.bmp"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains(".png") && stderr.contains("render"), "{stderr}");
}

#[test]
fn render_derives_sibling_output_from_directory_and_nested_scene_path() {
    if !renderer_available() {
        eprintln!("skipping sibling output test: no GPU adapter");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("cwd");
    let sub = root.path().join("sub");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    let scene = sub.join("main.amx");
    std::fs::write(
        &scene,
        "config { canvas_size: (64, 36) }\n#0s\nbox: Rect, size: (10, 10), color: red\n",
    )
    .unwrap();

    // Passing the directory resolves sub/main.amx and writes sub/main.png (NOT into cwd/).
    let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .current_dir(&cwd)
        .args(["--no-color", "render"])
        .arg(&sub)
        .args(["--at", "0s"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(sub.join("main.png").is_file(), "expected sibling output sub/main.png");
    assert!(!cwd.join("main.png").exists(), "must not write default output into CWD");

    // Passing a non-zero --at derives <stem>_<t>s.png beside the input file.
    let at_result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .current_dir(&cwd)
        .args(["--no-color", "render"])
        .arg(&scene)
        .args(["--at", "0.5s"])
        .output()
        .unwrap();
    assert!(at_result.status.success(), "{}", String::from_utf8_lossy(&at_result.stderr));
    assert!(sub.join("main_0.5s.png").is_file(), "expected sibling output sub/main_0.5s.png");
    assert!(!cwd.join("main_0.5s.png").exists(), "must not write default output into CWD");
}
