use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use clap::Parser;

use super::*;

#[derive(Parser)]
struct TestCli {
    #[command(flatten)]
    batch: BatchArgs,
}

fn parse_batch_args(argv: &[&str]) -> BatchArgs {
    let mut full = vec!["animatix-batch-test"];
    full.extend_from_slice(argv);
    TestCli::parse_from(full).batch
}

#[test]
fn batch_dry_run_render_resume_and_cancel_work_across_multiscene_csv_and_json() {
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

    // 1. Invalid CSV row (out-of-bounds `bars=9`) fails validation before touching GPU.
    let bad_csv = dir.path().join("bad.csv");
    std::fs::write(&bad_csv, "id,headline,tier,bars,accent_color\nbad,Oops,pro,9,#ff0000\n")
        .expect("write bad csv");
    let bad_out = dir.path().join("bad_out");
    let bad_args = parse_batch_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        bad_csv.to_str().unwrap(),
        "-o",
        bad_out.to_str().unwrap(),
        "--format",
        "png",
        "--dry-run",
    ]);
    let err = run_batch_with_cancel(bad_args, Arc::new(AtomicBool::new(false)))
        .expect_err("out-of-bounds row must fail");
    assert!(err.contains("bars") && err.contains("outside [1, 4]"), "got: {err}");

    // 2. Valid RFC-4180 CSV batch: dry-run -> full PNG render -> resume skip!
    let csv_path = dir.path().join("variants.csv");
    std::fs::write(
        &csv_path,
        "id,headline,tier,bars,accent_color\r\nv1,\"Alpha, \"\"One\"\"\",starter,1,#ef4444\r\nv2,,pro,3,#22c55e\r\n",
    )
    .expect("write csv");
    let out_tpl = dir.path().join("renders/{id}_{tier}.{ext}");
    let manifest_path = dir.path().join("renders/batch-manifest.json");

    let dry_args = parse_batch_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        csv_path.to_str().unwrap(),
        "-o",
        out_tpl.to_str().unwrap(),
        "--at",
        "0s",
        "--dry-run",
    ]);
    let dry_manifest =
        run_batch_with_cancel(dry_args, Arc::new(AtomicBool::new(false))).expect("dry-run ok");
    assert!(dry_manifest.dry_run);
    assert_eq!(dry_manifest.total_items, 2);
    assert_eq!(dry_manifest.items[0].status, "planned");
    assert_eq!(dry_manifest.items[1].effective_inputs["headline"], serde_json::json!("Launch"));
    assert!(manifest_path.is_file());

    // Full PNG render
    let render_args = parse_batch_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        csv_path.to_str().unwrap(),
        "-o",
        out_tpl.to_str().unwrap(),
        "--at",
        "0s",
        "--retries",
        "1",
    ]);
    let rendered =
        run_batch_with_cancel(render_args, Arc::new(AtomicBool::new(false))).expect("render ok");
    assert_eq!(rendered.succeeded, 2);
    assert_eq!(rendered.failed, 0);
    let p1 = PathBuf::from(&rendered.items[0].output_path);
    let p2 = PathBuf::from(&rendered.items[1].output_path);
    assert!(p1.is_file() && p2.is_file());
    assert_ne!(
        rendered.items[0].output_sha256, rendered.items[1].output_sha256,
        "distinct variants must render distinct PNGs"
    );

    // Re-run with `--resume` -> skips both items with 0 attempts!
    let resume_args = parse_batch_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        csv_path.to_str().unwrap(),
        "-o",
        out_tpl.to_str().unwrap(),
        "--at",
        "0s",
        "--resume",
    ]);
    let resumed =
        run_batch_with_cancel(resume_args, Arc::new(AtomicBool::new(false))).expect("resume ok");
    assert_eq!(resumed.skipped_resumed, 2);
    assert_eq!(resumed.succeeded, 0);
    assert!(resumed.items.iter().all(|i| i.attempts == 0));

    // Changing render resolution (`--width 200`) invalidates `--resume` and re-renders!
    let resized_resume_args = parse_batch_args(&[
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
    let resized = run_batch_with_cancel(resized_resume_args, Arc::new(AtomicBool::new(false)))
        .expect("resized resume ok");
    assert_eq!(resized.skipped_resumed, 0, "changed --width/--set must invalidate --resume");
    assert_eq!(resized.succeeded, 2);
    // Row 0 had explicit CSV headline `Alpha, "One"` (wins over `--set`), while row 1 had empty CSV cell (inherits `--set` `"SharedBase"`).
    assert_eq!(
        resized.items[0].effective_inputs["headline"],
        serde_json::json!(r#"Alpha, "One""#)
    );
    assert_eq!(resized.items[1].effective_inputs["headline"], serde_json::json!("SharedBase"));

    // 3. Pre-cancelled JSON batch records `"cancelled"` cleanly in manifest.
    let json_path = dir.path().join("variants.json");
    std::fs::write(
        &json_path,
        r#"{"items":[{"id":"j1","bars":2,"tier":"pro"},{"id":"j2","bars":4}]}"#,
    )
    .expect("write json");
    let cancel_out = dir.path().join("cancelled_out");
    let cancel_args = parse_batch_args(&[
        scene_path.to_str().unwrap(),
        "--data",
        json_path.to_str().unwrap(),
        "-o",
        cancel_out.to_str().unwrap(),
        "--format",
        "png",
    ]);
    let pre_cancelled = Arc::new(AtomicBool::new(true));
    let cancelled_manifest = run_batch_with_cancel(cancel_args, pre_cancelled)
        .expect("graceful cancel returns manifest");
    assert_eq!(cancelled_manifest.cancelled, 2);
    assert!(cancel_out.join("batch-manifest.json").is_file());
}
