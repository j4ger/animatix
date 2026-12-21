use crate::common;

use std::process::Command;

#[test]
fn still_image_keeps_the_same_boundary_as_storyboard() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        assert!(std::env::var_os("ANIMATIX_REQUIRE_GPU").is_none(), "GPU required");
        return;
    }

    let actor = "#0s\nsignal: Rect, at: (32,32), size: (40,40), color: hex_color(\"324354\")";
    for (scenes, event, boundary) in [
        ("config { duration: 9 }", "#8.04s", 8.04_f64),
        ("# Lead\nconfig { duration: 1 }\n# Body\nconfig { duration: 2 }", "#880ms", 1.88),
        (
            "# Lead\nconfig { duration: 0.0005 }\n# Body\nconfig { duration: 2 }",
            "#5ms",
            0.0055,
        ),
    ] {
        let source = format!(
            "config {{ canvas_size: (64,64) }}\n{scenes}\n{actor}\n{event}\nsignal.color = hex_color(\"5cdeab\")"
        );
        let (directory, input) = common::temp_project("exact-still", &source);
        let output = directory.path().join("out.png");
        let run = |args: &[&str]| {
            let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
                .args(args)
                .arg(&input)
                .arg("-o")
                .arg(&output)
                .output()
                .unwrap();
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            image::open(&output).unwrap().to_rgba8()
        };
        let old = [50, 67, 84, 255];
        let new = [92, 222, 171, 255];
        let times = [boundary.next_down(), boundary, boundary.next_up()].map(|t| t.to_string());
        for (time, expected) in times.iter().zip([old, new, new]) {
            assert_eq!(run(&["render", "--at", time]).get_pixel(32, 32).0, expected);
        }
        let sheet = run(&[
            "storyboard",
            "--at",
            &times.join(","),
            "--cols",
            "3",
            "--tile-width",
            "64",
            "--tile-height",
            "64",
            "--max-width",
            "196",
        ]);
        let cell_width = sheet.width() / 3;
        for (i, expected) in [old, new, new].into_iter().enumerate() {
            assert_eq!(
                sheet.get_pixel(cell_width * i as u32 + cell_width / 2, sheet.height() - 48).0,
                expected
            );
        }
    }
}

#[test]
fn cut_sheet_shows_the_rendered_boundary_and_both_chapter_midpoints() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        assert!(std::env::var_os("ANIMATIX_REQUIRE_GPU").is_none(), "GPU required");
        return;
    }
    let (directory, input) = common::temp_project(
        "cut-sheet",
        concat!(
            "config { canvas_size: (64,64) }\n",
            "# Red\nconfig { duration: 0.83 }\n#0s\nscene.background_color = red\n",
            "mark: Rect, at: (12,20), size: (8,8), color: yellow\n",
            "play Blue [fade, 200ms]\n",
            "# Blue\nconfig { duration: 0.9 }\n#0s\nscene.background_color = blue\n",
        ),
    );
    let output = directory.path().join("frames.png");
    let run = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args(args)
            .arg(&input)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        image::open(&output).unwrap().to_rgba8()
    };
    let sheet = run(&[
        "storyboard",
        "--mode",
        "cuts",
        "--hold",
        "0",
        "--fps",
        "10",
        "--tile-width",
        "120",
        "--tile-height",
        "64",
    ]);
    assert_eq!(sheet.dimensions(), (272, 248));
    let samples = [
        (72, 88, "0.6"),
        (200, 88, "0.7"),
        (72, 204, "0.3"),
        (200, 204, "1.1"),
    ];
    for (x, y, time) in samples {
        let still = run(&["render", "--at", time]);
        // A 64px square canvas fits the 120x64 tile between two 28px side bars.
        for sy in 1..63 {
            for sx in 0..64 {
                assert_eq!(
                    sheet.get_pixel(x - 32 + sx, y - 32 + sy),
                    still.get_pixel(sx, sy),
                    "sample at {time}s ({sx},{sy})"
                );
            }
        }
        assert_eq!(sheet.get_pixel(x - 33, y).0, [24, 24, 27, 255]);
        assert_eq!(sheet.get_pixel(x + 32, y).0, [24, 24, 27, 255]);
    }
    assert_ne!(sheet.get_pixel(52, 76), sheet.get_pixel(72, 88), "off-center mark");
    assert_ne!(sheet.get_pixel(72, 88), sheet.get_pixel(200, 88));
    assert_ne!(sheet.get_pixel(200, 88), sheet.get_pixel(200, 204));
}

#[test]
fn default_cut_review_includes_a_subframe_terminal_chapter_visible_during_the_hold() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        assert!(std::env::var_os("ANIMATIX_REQUIRE_GPU").is_none(), "GPU required");
        return;
    }
    let (dir, input) = common::temp_project(
        "cut-hold",
        concat!(
            "config { canvas_size: (64,64) }\n",
            "# Lead\nconfig { duration: 0.14 }\n#0s\nscene.background_color = red\n",
            "# End\nconfig { duration: 0.01 }\n#0s\nscene.background_color = blue\n",
        ),
    );
    let output = dir.path().join("cuts.png");
    let run = |extra: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args([
                "storyboard",
                "--mode",
                "cuts",
                "--fps",
                "10",
                "--tile-width",
                "120",
                "--tile-height",
                "64",
            ])
            .args(extra)
            .arg(&input)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        image::open(&output).unwrap().to_rgba8()
    };
    // Multi-scene `--hold auto` ends at authored duration (0s hold); explicit `--hold 1s` includes the subframe terminal chapter during hold.
    let held = run(&["--hold", "1s"]);
    assert_eq!(held.dimensions(), (272, 248));
    let before = held.get_pixel(72, 88);
    let after = held.get_pixel(200, 88);
    assert!(before[0] > before[2] && after[2] > after[0]);
    let unheld = run(&[]);
    assert_eq!(unheld.dimensions(), (144, 132));
    assert_eq!(unheld.get_pixel(72, 88), before);
}

#[test]
fn gif_uses_the_export_grid_without_accumulating_delay_error() {
    use image::AnimationDecoder;

    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        assert!(std::env::var_os("ANIMATIX_REQUIRE_GPU").is_none(), "GPU required");
        return;
    }
    let (directory, input) = common::temp_project(
        "exact-gif",
        concat!(
            "config { canvas_size: (64,64), duration: 2 }\n#0s\n",
            "signal: Rect, at: (32,32), size: (40,40), color: hex_color(\"324354\")\n",
            "tick: Rect, at: (4,4), size: (4,4), color: white\n",
            "tick.at = (60,4) [2s, linear]\n",
            "#1s\nsignal.color = hex_color(\"5cdeab\")",
        ),
    );
    let output = directory.path().join("out.gif");
    for fps in [24, 25, 30] {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args([
                "render",
                "--duration",
                "2",
                "--fps",
                &fps.to_string(),
                "-j",
                "1",
            ])
            .arg(&input)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let file = std::io::BufReader::new(std::fs::File::open(&output).unwrap());
        let frames = image::codecs::gif::GifDecoder::new(file)
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
        assert_eq!(frames.len(), 2 * fps);
        let mut elapsed = 0;
        for (i, frame) in frames.iter().enumerate() {
            let (ms, denominator) = frame.delay().numer_denom_ms();
            assert_eq!(denominator, 1);
            assert_eq!(frame.buffer().get_pixel(32, 32).0[1] > 150, i >= fps);
            elapsed += ms;
            assert!((f64::from(elapsed) - 1000.0 * (i + 1) as f64 / fps as f64).abs() <= 5.0);
        }
        assert_eq!(elapsed, 2000);
    }
}

#[test]
fn automatic_storyboards_show_continuous_motion_and_collapse_static_tiles() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        assert!(std::env::var_os("ANIMATIX_REQUIRE_GPU").is_none(), "GPU required");
        return;
    }
    let scene = "config { canvas_size: (64,64), duration: 2 }\n#0s\nactor: Rect, at: (12,32), size: (10,10), color: white\n";
    let (directory, input) = common::temp_project("continuous-board", scene);
    let motion = format!("{scene}  always {{ actor.at = (12 + 20 * t,32) }}\n");
    let out = directory.path().join("board.png");
    let render = |source: &str, options: &[&str]| {
        std::fs::write(&input, source).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args([
                "storyboard",
                "--tile-width",
                "64",
                "--tile-height",
                "64",
                "--cols",
                "1",
            ])
            .args(options)
            .arg(&input)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        image::open(&out).unwrap().to_rgba8()
    };
    for mode in [&["--max-frames", "3"][..]] {
        let grid = render(&motion, mode);
        assert_eq!(grid.dimensions(), (88, 304));
        // Sample the actor's actual opening, midpoint and final position.
        for (row, x) in [12, 32, 52].into_iter().enumerate() {
            let y = 12 + row as u32 * 96 + 24 + 32;
            assert!(grid.get_pixel(12 + x, y)[0] > 200);
            assert!(grid.get_pixel(12 + if x == 12 { 52 } else { 12 }, y)[0] < 50);
        }
        assert_eq!(render(scene, mode).dimensions(), (88, 112));
    }
    let rest = render(&motion, &["--max-frames", "1"]);
    assert_eq!(rest.dimensions(), (88, 112));
    assert!(rest.get_pixel(64, 68)[0] > 200);
    assert_eq!(render(scene, &["--at", "0,1,2"]).dimensions(), (88, 304));
}

#[test]
fn interactive_storyboard_keeps_exact_end_source_and_blended_frames() {
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }
    use base64::Engine;
    let (dir, input) = common::temp_project(
        "interactive",
        concat!(
            "config { canvas_size: (32,32) }\n# From\nconfig { duration: 1 }\n#0s\n",
            "red_box: Rect, at: (16,16), size: (30,30), color: red\n",
            "camera.follow = red_box.center [1s]\n#1s\nplay To [fade, 500ms]\n",
            "# To\nconfig { duration: 0.8 }\n#0s\nscene.background_color = blue\n",
            "// </script><script>unsafe()</script>\n",
        ),
    );
    let output = dir.path().join("review.html");
    let run = |args: &[&str], out: &std::path::Path| {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args(args)
            .arg(&input)
            .arg("-o")
            .arg(out)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    };
    run(&["storyboard", "--mode", "interactive", "--fps", "4"], &output);
    let html = std::fs::read_to_string(output).unwrap();
    assert!(!html.contains("<script>unsafe()"));
    let data: serde_json::Value =
        serde_json::Deserializer::from_str(html.split_once("const shot = ").unwrap().1)
            .into_iter()
            .next()
            .unwrap()
            .unwrap();
    assert_eq!(data["shots"][0]["line"], 6);
    let frames = data["frames"].as_array().unwrap();
    let length = data["length"].as_f64().unwrap();
    assert_eq!(frames.len(), (length * 4.).ceil() as usize + 1);
    assert!(data["samples"][0][2].is_array());
    assert!(data["samples"][3][2].is_null());
    assert_eq!(data["samples"][3][3], "From -> To");
    for (i, t) in [(3, 0.75), (frames.len() - 1, length)] {
        let still = dir.path().join("still.png");
        run(&["render", "--at", &t.to_string()], &still);
        let picture = &data["pictures"][frames[i].as_u64().unwrap() as usize];
        let png = base64::engine::general_purpose::STANDARD
            .decode(picture.as_str().unwrap())
            .unwrap();
        assert_eq!(
            image::load_from_memory(&png).unwrap().to_rgba8(),
            image::open(still).unwrap().to_rgba8()
        );
    }
}
