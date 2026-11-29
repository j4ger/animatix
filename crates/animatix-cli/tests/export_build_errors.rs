use std::process::Command;

mod common;

#[test]
fn invalid_scene_diagnostics_do_not_create_or_replace_visual_exports() {
    let (project, source) = common::temp_project(
        "invalid-export",
        "config { duration: 1, canvas_size: (320, 180) }\n#0s\nrect: Rect, color: \"#e74c3c\"\n",
    );
    for (subcommand, file_name) in [
        ("image", "output.png"),
        #[cfg(feature = "video")]
        ("video", "output.mp4"),
        #[cfg(feature = "video")]
        ("gif", "output.gif"),
    ] {
        let output = project.path().join(file_name);
        for existing in [false, true] {
            if existing {
                std::fs::write(&output, b"previous export").unwrap();
            }
            let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
                .args(["--no-color", subcommand])
                .arg(&source)
                .arg("-o")
                .arg(&output)
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(1), "{subcommand}: {result:?}");
            let diagnostics = format!(
                "{}{}",
                String::from_utf8_lossy(&result.stderr),
                String::from_utf8_lossy(&result.stdout)
            );
            assert!(diagnostics.contains("expects a Color, got Str"), "{diagnostics}");
            if existing {
                assert_eq!(std::fs::read(&output).unwrap(), b"previous export");
            } else {
                assert!(!output.exists(), "{subcommand} created an output on build failure");
            }
        }
    }
}

const DYNAMIC_FACE: &str = r#"
#0s
rig: Space3D, at:(32,40) {
    stem: Cylinder, radius:8, height:14
}
dot: Ellipse, size:(3,3)
always {
    let cap = if t < 1 { "top" } else { "side" }
    dot.at = stem.face(cap).center
}
"#;

#[test]
fn invalid_late_frame_does_not_create_or_replace_visual_exports() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        assert!(std::env::var_os("ANIMATIX_REQUIRE_GPU").is_none(), "GPU required");
        return;
    }
    let (project, source) = common::temp_project(
        "runtime-export",
        &format!("config {{ canvas_size:(64,64), duration:2 }}\n{DYNAMIC_FACE}"),
    );
    let early = project.path().join("early.png");
    let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .args(["--no-color", "image", "--time", "0.75"])
        .arg(&source)
        .arg("-o")
        .arg(&early)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(image::open(early).is_ok());

    for (args, file_name) in [
        (&["image", "--time", "1.25"][..], "output.png"),
        #[cfg(feature = "video")]
        (&["video", "--fps", "4", "--duration", "2", "-j", "1"][..], "output.mp4"),
        #[cfg(feature = "video")]
        (&["gif", "--fps", "4", "--duration", "2", "-j", "1"][..], "output.gif"),
    ] {
        let output = project.path().join(file_name);
        for existing in [false, true] {
            if existing {
                std::fs::write(&output, b"previous export").unwrap();
            }
            let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
                .arg("--no-color")
                .args(args)
                .arg(&source)
                .arg("-o")
                .arg(&output)
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(1), "{args:?}: {result:?}");
            let message = String::from_utf8_lossy(&result.stderr);
            assert!(message.contains("unknown face"), "{message}");
            let timestamp = if args[0] == "image" {
                "t=1250ms"
            } else {
                "t=1000ms"
            };
            assert!(message.contains(timestamp) && message.contains("[dot.at]"), "{message}");
            if existing {
                assert_eq!(std::fs::read(&output).unwrap(), b"previous export");
            } else {
                assert!(!output.exists(), "{args:?} created an output on frame failure");
            }
        }
    }
}

#[test]
fn image_export_checks_errors_on_the_incoming_transition_side() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        assert!(std::env::var_os("ANIMATIX_REQUIRE_GPU").is_none(), "GPU required");
        return;
    }
    let (project, source) = common::temp_project(
        "runtime-transition",
        &format!(
            "config {{ canvas_size:(64,64) }}\n# Lead\nconfig {{ duration:2 }}\n#0s\n             lead: Rect, size:(12,12)\nplay Body [fade, 1s]\n# Body\nconfig {{ duration:2 }}\n{}",
            DYNAMIC_FACE.replace("t < 1", "t < 0.25")
        ),
    );
    let output = project.path().join("output.png");
    let run = |time| {
        Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args(["--no-color", "image", "--time", time])
            .arg(&source)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap()
    };
    let early = run("1.125");
    assert!(early.status.success(), "{early:?}");
    std::fs::write(&output, b"previous export").unwrap();
    let late = run("1.375");
    assert_eq!(late.status.code(), Some(1), "{late:?}");
    let message = String::from_utf8_lossy(&late.stderr);
    assert!(message.contains("unknown face") && message.contains("t=375ms"), "{message}");
    assert_eq!(std::fs::read(&output).unwrap(), b"previous export");
}
