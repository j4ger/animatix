use std::path::PathBuf;

use clap::Parser;

use super::*;

#[derive(Parser)]
struct TestCli {
    #[command(flatten)]
    render: RenderArgs,
}

fn parse_render_args(argv: &[&str]) -> RenderArgs {
    let mut full = vec!["animatix-render-batch-test"];
    full.extend_from_slice(argv);
    TestCli::parse_from(full).render
}

#[test]
fn render_data_dry_run_opt_in_manifest_and_resume_work_across_csv_and_json() {
    let dir = tempfile::tempdir().expect("tempdir");
    let scene_path = dir.path().join("promo.amx");
    std::fs::write(
        &scene_path,
        r##"
config {
  canvas: (160, 90),
  inputs: {
    headline(type: str, default: "Launch"),
    tier(type: enum, options: {"starter", "pro"}, default: "starter"),
    bars(type: int, min: 1, max: 4),
    accent_color(type: color, default: "#38bdf8")
  }
}

# Hero
#0s
bg_rect: Rect, size: (160, 90), at: (80, 45), fill: accent_color
label: Text, text: format("{} [{}]", headline, tier), at: (80, 30)

# Metrics
#0s
for i in range(0, bars) {
  bar[i]: Rect, size: (20, 40), at: (30 + i * 30, 50), fill: accent_color
}
"##,
    )
    .expect("write scene");

    // 1. Invalid CSV row (out-of-bounds `bars=9`) fails validation before touching GPU (exit 2).
    let bad_csv = dir.path().join("bad.csv");
    std::fs::write(&bad_csv, "id,headline,tier,bars,accent_color\nbad,Oops,pro,9,#ff0000\n")
        .expect("write bad csv");
    let bad_out = dir.path().join("bad_out");
    let bad_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        bad_csv.to_str().unwrap(),
        "-o",
        bad_out.to_str().unwrap(),
        "--format",
        "png",
        "--dry-run",
    ]);
    let err = run_batch(bad_args, &scene_path).expect_err("out-of-bounds row must fail");
    assert_eq!(err.exit_code, 2);
    assert!(
        err.message.contains("bars") && err.message.contains("outside [1, 4]"),
        "got: {}",
        err.message
    );

    // 2. Valid RFC-4180 CSV batch: dry-run writes NO manifest by default!
    let csv_path = dir.path().join("variants.csv");
    std::fs::write(
        &csv_path,
        "id,headline,tier,bars,accent_color\r\nv1,\"Alpha, \"\"One\"\"\",starter,1,#ef4444\r\nv2,,pro,3,#22c55e\r\n",
    )
    .expect("write csv");
    let out_tpl = dir.path().join("renders/{id}_{tier}.{ext}");
    let manifest_path = dir.path().join("renders/batch-manifest.json");

    let dry_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        csv_path.to_str().unwrap(),
        "-o",
        out_tpl.to_str().unwrap(),
        "--at",
        "0s",
        "--dry-run",
    ]);
    let dry_manifest = run_batch(dry_args, &scene_path).expect("dry-run ok");
    assert!(dry_manifest.dry_run);
    assert_eq!(dry_manifest.total_items, 2);
    assert_eq!(dry_manifest.items[0].status, "planned");
    assert_eq!(dry_manifest.items[1].effective_inputs["headline"], serde_json::json!("Launch"));
    assert!(!manifest_path.exists(), "dry-run without --manifest must not write manifest");

    // 3. Default full PNG render (no --manifest, no --resume) writes outputs and NO manifest!
    let default_render_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        csv_path.to_str().unwrap(),
        "-o",
        out_tpl.to_str().unwrap(),
        "--at",
        "0s",
    ]);
    let default_rendered = run_batch(default_render_args, &scene_path).expect("default render ok");
    assert_eq!(default_rendered.succeeded, 2);
    assert_eq!(default_rendered.failed, 0);
    assert!(!manifest_path.exists(), "default render must not write batch-manifest.json");
    assert!(
        default_rendered.items.iter().all(|i| i.output_sha256.is_none()),
        "default render must skip output read-back hashing"
    );
    let p1 = PathBuf::from(&default_rendered.items[0].output_path);
    let p2 = PathBuf::from(&default_rendered.items[1].output_path);
    assert!(p1.is_file() && p2.is_file());

    // 4. Opt-in `--manifest` writes batch-manifest.json with streaming SHA-256 digests.
    let manifest_render_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        csv_path.to_str().unwrap(),
        "-o",
        out_tpl.to_str().unwrap(),
        "--at",
        "0s",
        "--manifest",
    ]);
    let rendered = run_batch(manifest_render_args, &scene_path).expect("manifest render ok");
    assert_eq!(rendered.succeeded, 2);
    assert!(manifest_path.is_file());
    assert_ne!(
        rendered.items[0].output_sha256, rendered.items[1].output_sha256,
        "distinct variants must render distinct PNGs"
    );

    // 5. Re-run with `--resume` -> skips both items!
    let resume_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        csv_path.to_str().unwrap(),
        "-o",
        out_tpl.to_str().unwrap(),
        "--at",
        "0s",
        "--resume",
    ]);
    let resumed = run_batch(resume_args, &scene_path).expect("resume ok");
    assert_eq!(resumed.skipped_resumed, 2);
    assert_eq!(resumed.succeeded, 0);

    // 6. Changing render resolution (`--width 200`) and `--set` invalidates `--resume` and re-renders!
    let resized_resume_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        csv_path.to_str().unwrap(),
        "-o",
        out_tpl.to_str().unwrap(),
        "--at",
        "0s",
        "--width",
        "200",
        "--set",
        r#"headline="SharedBase""#,
        "--resume",
    ]);
    let resized = run_batch(resized_resume_args, &scene_path).expect("resized resume ok");
    assert_eq!(resized.skipped_resumed, 0, "changed --width/--set must invalidate --resume");
    assert_eq!(resized.succeeded, 2);
    assert_eq!(
        resized.items[0].effective_inputs["headline"],
        serde_json::json!(r#"Alpha, "One""#)
    );
    assert_eq!(resized.items[1].effective_inputs["headline"], serde_json::json!("SharedBase"));

    // 7. JSON dataset with directory `-o` infers PNG via `--at 0s` (NOT `frames`!).
    let json_path = dir.path().join("variants.json");
    std::fs::write(
        &json_path,
        r#"{"items":[{"id":"j1","bars":2,"tier":"pro"},{"id":"j2","bars":4}]}"#,
    )
    .expect("write json");
    let json_out_dir = dir.path().join("json_dir_out");
    let json_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        json_path.to_str().unwrap(),
        "-o",
        json_out_dir.to_str().unwrap(),
        "--at",
        "0s",
        "--dry-run",
    ]);
    let json_manifest = run_batch(json_args, &scene_path).expect("json dir dry-run ok");
    assert_eq!(json_manifest.format, RenderFormat::Png);
    assert_eq!(json_manifest.total_items, 2);

    // 8. Unsupported `--format` or explicit `--poster` under `--data` fails with exit 2.
    let bad_fmt_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        json_path.to_str().unwrap(),
        "--format",
        "frames",
    ]);
    let fmt_err = run_batch(bad_fmt_args, &scene_path).expect_err("frames format must fail");
    assert_eq!(fmt_err.exit_code, 2);

    let bad_poster_args = parse_render_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        json_path.to_str().unwrap(),
        "--format",
        "gif",
        "--poster",
        "cover.png",
    ]);
    let poster_err =
        run_batch(bad_poster_args, &scene_path).expect_err("explicit poster must fail");
    assert_eq!(poster_err.exit_code, 2);
}
