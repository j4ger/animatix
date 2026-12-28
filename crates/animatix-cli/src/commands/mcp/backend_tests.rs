use std::io::{BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use animatix_mcp::{
    BRIDGE_DIR_ENV, BRIDGE_PROTOCOL_VERSION, BridgeAuthAck, BridgeAuthFrame, BridgeRequest,
    BridgeResponse, BridgeTransport, DiscoveryRecord, MAX_BRIDGE_AUTH_BYTES,
    MAX_BRIDGE_REQUEST_BYTES, constant_time_eq, generate_session_token, read_bounded_line,
    write_discovery_record,
};
use serde_json::json;

use super::{BackendMode, HeadlessBackend};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn parse_text_json(res: &animatix_mcp::CallToolResult) -> serde_json::Value {
    match &res.content[0] {
        animatix_mcp::ContentBlock::Text { text } => serde_json::from_str(text).unwrap(),
        other => panic!("expected text block, got {other:?}"),
    }
}

#[test]
fn cli_auto_discovers_live_bridge_checks_dirty_buffer_and_degrades_on_exit() {
    let _env = ENV_LOCK.lock().unwrap();
    let bridge_dir = tempfile::tempdir().unwrap();
    let ws_dir = tempfile::tempdir().unwrap();

    let active_file = ws_dir.path().join("active.amx");
    let other_file = ws_dir.path().join("other.amx");
    std::fs::write(&active_file, "config { canvas: (800, 600) }\n#0s\na: Text(\"DiskVersion\")\n")
        .unwrap();
    std::fs::write(&other_file, "config { canvas: (800, 600) }\n#0s\nb: Text(\"OtherBefore\")\n")
        .unwrap();

    let dirty_live_source =
        "config { canvas: (800, 600) }\n#0s\na: Text(\"LiveDirtyVersion\")\n#1.5s\na.opacity = 0.5 [0.3s]\n"
            .to_owned();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let token = generate_session_token().unwrap();
    let started_at_ms = 1_700_000_000_000u64;

    let record = DiscoveryRecord {
        version: BRIDGE_PROTOCOL_VERSION,
        pid: std::process::id(),
        started_at_ms,
        workspace_root: ws_dir.path().canonicalize().unwrap().display().to_string(),
        active_file: Some(active_file.canonicalize().unwrap().display().to_string()),
        transport: BridgeTransport::Tcp,
        endpoint: addr.to_string(),
        token: token.clone(),
    };
    let disc_path = write_discovery_record(bridge_dir.path(), &record).unwrap();

    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_srv = Arc::clone(&shutdown);
    let active_canon = active_file.canonicalize().unwrap();
    let dirty_for_srv = dirty_live_source.clone();
    let token_srv = token.clone();

    let srv = thread::spawn(move || {
        while !shutdown_srv.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                    let mut reader = BufReader::new(stream);
                    let Some(auth_line) =
                        read_bounded_line(&mut reader, MAX_BRIDGE_AUTH_BYTES).ok().flatten()
                    else {
                        continue;
                    };
                    let Ok(auth) = serde_json::from_str::<BridgeAuthFrame>(&auth_line) else {
                        continue;
                    };
                    if !constant_time_eq(auth.token.as_bytes(), token_srv.as_bytes()) {
                        continue;
                    }
                    let ack = serde_json::to_string(&BridgeAuthAck {
                        ok: true,
                        started_at_ms,
                    })
                    .unwrap();
                    let _ = writeln!(reader.get_mut(), "{ack}");
                    let _ = reader.get_mut().flush();

                    let Some(req_line) =
                        read_bounded_line(&mut reader, MAX_BRIDGE_REQUEST_BYTES).ok().flatten()
                    else {
                        continue;
                    };
                    let Ok(req) = serde_json::from_str::<BridgeRequest>(&req_line) else {
                        continue;
                    };
                    let resp = match req {
                        BridgeRequest::GetStudioState => BridgeResponse::Ok {
                            data: json!({
                                "mode": "studio_live",
                                "active_file": active_canon.display().to_string(),
                                "is_dirty": true,
                                "playhead_t": 0.75
                            }),
                        },
                        BridgeRequest::GetActiveSource => BridgeResponse::Ok {
                            data: json!({
                                "path": active_canon.display().to_string(),
                                "is_dirty": true,
                                "source_revision": 42,
                                "source": dirty_for_srv,
                            }),
                        },
                        BridgeRequest::ApplyPatch { .. } => BridgeResponse::Err {
                            code: "NOT_ACTIVE_FILE".into(),
                            message: "not active".into(),
                            details: None,
                        },
                        BridgeRequest::Ping => BridgeResponse::Ok {
                            data: json!({ "ok": true, "started_at_ms": started_at_ms }),
                        },
                        _ => BridgeResponse::Ok {
                            data: json!({ "ok": true }),
                        },
                    };
                    let resp_json = serde_json::to_string(&resp).unwrap();
                    let _ = writeln!(reader.get_mut(), "{resp_json}");
                    let _ = reader.get_mut().flush();
                },
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                },
                Err(_) => break,
            }
        }
    });

    unsafe {
        std::env::set_var(BRIDGE_DIR_ENV, bridge_dir.path());
    }

    let mut backend =
        HeadlessBackend::with_mode(ws_dir.path(), "0.1.0-test", BackendMode::Auto).unwrap();

    // 1. Live GetStudioState
    let st_json = animatix_mcp::McpBackend::get_studio_state(&mut backend).unwrap();
    assert_eq!(st_json["mode"], "studio_live");
    assert_eq!(st_json["is_dirty"], true);

    // 2. Live dirty-buffer check_scene with omitted path and default args sees >=1.5s duration
    //    from live buffer, returns source_sha256, and runs bounded brief audit by default.
    let chk = animatix_mcp::McpBackend::check_scene(&mut backend, json!({})).unwrap();
    let chk_json = parse_text_json(&chk);
    assert_eq!(chk_json["ok"], true);
    assert_eq!(chk_json["path"], "active.amx");
    assert!(chk_json["duration_sec"].as_f64().unwrap() >= 1.5);
    assert_eq!(chk_json["source_sha256"].as_str().map(str::len), Some(64));
    assert!(chk_json.get("source").is_none());
    assert_eq!(chk_json["audit"]["kind"], "audit.brief");
    assert!(chk_json["audit"].get("frames").is_none());
    assert!(chk_json["audit"]["next_action"].is_string());

    // 2a. Opt-in include_source returns live dirty source; include_audit: false omits audit.
    let src_chk = animatix_mcp::McpBackend::check_scene(
        &mut backend,
        json!({ "include_source": true, "include_audit": false }),
    )
    .unwrap();
    let src_json = parse_text_json(&src_chk);
    assert!(src_json["source"].as_str().unwrap().contains("LiveDirtyVersion"));
    assert!(src_json.get("audit").is_none());

    // 2b. get_active_source exposes live dirty buffer for animatix://studio/active-source
    let (active_rel, active_src, active_dirty) =
        animatix_mcp::McpBackend::get_active_source(&mut backend)
            .unwrap()
            .expect("active source present");
    assert_eq!(active_rel, "active.amx");
    assert!(active_src.contains("LiveDirtyVersion"));
    assert!(active_dirty);

    // 2c. entry_path compiles/checks in entry file context
    let entry_chk = animatix_mcp::McpBackend::check_scene(
        &mut backend,
        json!({ "path": "other.amx", "entry_path": "active.amx" }),
    )
    .unwrap();
    let entry_json = parse_text_json(&entry_chk);
    assert_eq!(entry_json["path"], "active.amx");
    assert!(entry_json["duration_sec"].as_f64().unwrap() >= 1.5);

    // 3. apply_patch on non-active file falls back to headless atomic disk write
    let patch = animatix_mcp::McpBackend::apply_patch(
        &mut backend,
        json!({
            "path": "other.amx",
            "hunks": [{ "search": "OtherBefore", "replace": "OtherAfter" }]
        }),
    )
    .unwrap();
    let patch_json = parse_text_json(&patch);
    assert_eq!(patch_json["committed"], true);
    assert_eq!(patch_json["mode"], "headless");
    assert_eq!(patch_json["source_sha256"].as_str().map(str::len), Some(64));
    assert!(patch_json["audit"]["passed"].is_boolean());
    assert!(patch_json["audit"]["next_action"].is_string());
    assert!(patch_json["audit"].get("kind").is_none());
    assert!(std::fs::read_to_string(&other_file).unwrap().contains("OtherAfter"));

    // 4. Shut down mock Studio -> Auto smoothly degrades to Headless
    shutdown.store(true, Ordering::Release);
    let _ = srv.join();
    let _ = std::fs::remove_file(&disc_path);

    let degraded_json = animatix_mcp::McpBackend::get_studio_state(&mut backend).unwrap();
    assert_eq!(degraded_json["mode"], "headless");

    // 5. StudioOnly fails fast when Studio is gone
    let err = HeadlessBackend::with_mode(ws_dir.path(), "0.1.0-test", BackendMode::StudioOnly)
        .err()
        .expect("expected --studio-only error when no live Studio exists");
    assert!(err.contains("--studio-only"));

    unsafe {
        std::env::remove_var(BRIDGE_DIR_ENV);
    }
}

#[test]
fn caps_diagnostics_and_reports_omitted_counts() {
    let errors: Vec<usize> = (0..35).collect();
    let warnings: Vec<usize> = (0..25).collect();
    let mut payload = json!({});
    super::insert_bounded_diagnostics(&mut payload, &errors, &warnings, None);
    assert_eq!(payload["errors"].as_array().unwrap().len(), super::MAX_MCP_DIAGNOSTICS);
    assert_eq!(payload["omitted_errors"], 15);
    assert_eq!(payload["warnings"].as_array().unwrap().len(), super::MAX_MCP_DIAGNOSTICS);
    assert_eq!(payload["omitted_warnings"], 5);

    let mut small = json!({});
    super::insert_bounded_diagnostics(&mut small, &[1, 2], &[3], None);
    assert!(small.get("omitted_errors").is_none());
    assert!(small.get("omitted_warnings").is_none());
}

#[test]
fn attaches_actionable_hints_for_common_dsl_mistakes() {
    let errs = vec![
        json!({
            "code": "UnsupportedAssignmentProperty",
            "message": "Assignment property 'width' on 'bar1' is not part of the current runtime assignment surface; ignoring this assignment.",
            "severity": "error"
        }),
        json!({
            "code": "ParseError",
            "line": 2,
            "column": 20,
            "message": "unexpected '('",
            "severity": "error"
        }),
    ];
    let src = "config { canvas: (1280, 720) }\na: Arrow(from: (0, 0), to: (100, 100))\n";
    let mut payload = json!({});
    super::insert_bounded_diagnostics(
        &mut payload,
        &errs,
        &Vec::<serde_json::Value>::new(),
        Some(src),
    );
    let out_errs = payload["errors"].as_array().unwrap();
    assert!(out_errs[0]["hint"].as_str().unwrap().contains("size = (w, h)"));
    assert!(out_errs[1]["hint"].as_str().unwrap().contains("outside parentheses"));
}

#[test]
fn compacts_commit_audit_while_preserving_actionable_fields() {
    let full = json!({
        "kind": "audit.brief",
        "schema_version": 5,
        "doc_hint": "docs/audit.md",
        "pipeline": { "builds": 1, "gpu_renders": 0 },
        "imports_sha256": {},
        "source_sha256": "abc",
        "passed": true,
        "next_action": "done",
        "summary": { "errors": 0, "warnings": 0 },
        "anchors": [],
        "omitted": 0,
        "suppressed_count": 0
    });
    let compact = super::compact_commit_audit(full);
    assert_eq!(compact["passed"], true);
    assert_eq!(compact["next_action"], "done");
    assert!(compact.get("summary").is_some());
    assert!(compact.get("anchors").is_some());
    assert!(compact.get("pipeline").is_none());
    assert!(compact.get("schema_version").is_none());
    assert!(compact.get("source_sha256").is_none());
    assert!(compact.get("suppressed_count").is_none());
}

#[test]
fn check_scene_supports_policy_times_display_width_and_structured_layout() {
    let dir = tempfile::tempdir().unwrap();
    let scene_path = dir.path().join("layout.amx");
    std::fs::write(
        &scene_path,
        "config { canvas: (800, 600) }\n#0s\ncard: Rect, at: (400, 300), size: (200, 100), color: #3b82f6\n#2s\ncard.at = (500, 300)\n",
    )
    .unwrap();

    let mut backend =
        HeadlessBackend::with_mode(dir.path(), "0.1.0", BackendMode::Headless).unwrap();
    let res = animatix_mcp::McpBackend::check_scene(
        &mut backend,
        json!({
            "path": "layout.amx",
            "policy": "default",
            "times": [0.0, 2.0],
            "display_width": 640,
            "include_layout": true
        }),
    )
    .expect("check_scene succeeds");
    let payload = parse_text_json(&res);
    assert_eq!(payload["ok"], true);
    let layout = payload["layout"].as_array().expect("layout frames present");
    assert_eq!(layout.len(), 2);
    let find_card = |frame: &serde_json::Value| {
        frame["actors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["label"] == "card")
            .cloned()
            .expect("card actor in layout")
    };
    let c0 = find_card(&layout[0]);
    let c1 = find_card(&layout[1]);
    assert_eq!(c0["actor_type"], "Rect");
    assert_eq!(c0["source_line"], 3);
    assert!((c0["center"][0].as_f64().unwrap() - 400.0).abs() < 1.0);
    assert!((c1["center"][0].as_f64().unwrap() - 500.0).abs() < 1.0);
    assert!((c0["size"][0].as_f64().unwrap() - 200.0).abs() < 1.0);

    // Invalid policy and negative times are rejected cleanly.
    let bad_policy = animatix_mcp::McpBackend::check_scene(
        &mut backend,
        json!({ "path": "layout.amx", "policy": "unknown" }),
    );
    assert!(bad_policy.is_err());
    let bad_times = animatix_mcp::McpBackend::check_scene(
        &mut backend,
        json!({ "path": "layout.amx", "times": [-1.0] }),
    );
    assert!(bad_times.is_err());
}

#[test]
fn apply_patch_and_replace_scene_enforce_expected_sha256_optimistic_lock() {
    let dir = tempfile::tempdir().unwrap();
    let scene_path = dir.path().join("guarded.amx");
    let initial = "#0s\nbox: Rect, at: (200, 200), size: (80, 80), color: #3b82f6\n";
    std::fs::write(&scene_path, initial).unwrap();

    let mut backend =
        HeadlessBackend::with_mode(dir.path(), "0.1.0", BackendMode::Headless).unwrap();
    let check = animatix_mcp::McpBackend::check_scene(
        &mut backend,
        json!({ "path": "guarded.amx", "include_audit": false }),
    )
    .unwrap();
    let check_json = parse_text_json(&check);
    let sha1 = check_json["source_sha256"].as_str().unwrap().to_owned();

    // Stale expected_sha256 rejects apply_patch without touching disk.
    let stale_err = animatix_mcp::McpBackend::apply_patch(
        &mut backend,
        json!({
            "path": "guarded.amx",
            "hunks": [{ "search": "#3b82f6", "replace": "#ef4444" }],
            "expected_sha256": "0000000000000000000000000000000000000000000000000000000000000000"
        }),
    )
    .unwrap_err();
    let animatix_mcp::BackendError::ToolErrorJson(err_val) = stale_err else {
        panic!("expected ToolErrorJson");
    };
    assert_eq!(err_val["code"], "STALE_SOURCE");
    assert_eq!(err_val["current_sha256"], sha1);
    assert_eq!(std::fs::read_to_string(&scene_path).unwrap(), initial);

    // Matching expected_sha256 commits cleanly and returns updated source_sha256.
    let ok_res = animatix_mcp::McpBackend::apply_patch(
        &mut backend,
        json!({
            "path": "guarded.amx",
            "hunks": [{ "search": "#3b82f6", "replace": "#10b981" }],
            "expected_sha256": sha1
        }),
    )
    .expect("matching sha commits");
    let ok_json = parse_text_json(&ok_res);
    assert_eq!(ok_json["committed"], true);
    let sha2 = ok_json["source_sha256"].as_str().unwrap().to_owned();
    assert_ne!(sha1, sha2);

    // Reusing old sha1 on replace_scene is rejected.
    let stale_replace = animatix_mcp::McpBackend::replace_scene(
        &mut backend,
        json!({
            "path": "guarded.amx",
            "code": "#0s\nbox: Rect, at: (300, 300), size: (80, 80), color: #f59e0b\n",
            "expected_sha256": sha1
        }),
    )
    .unwrap_err();
    let animatix_mcp::BackendError::ToolErrorJson(rep_err) = stale_replace else {
        panic!("expected ToolErrorJson");
    };
    assert_eq!(rep_err["code"], "STALE_SOURCE");
    assert_eq!(rep_err["current_sha256"], sha2);
}

#[test]
fn stale_source_bridge_error_flattens_identically_to_headless_and_rejects_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut backend =
        HeadlessBackend::with_mode(dir.path(), "0.1.0", BackendMode::Headless).unwrap();

    // Non-existent file with expected_sha256 rejects without creating file.
    let missing_err = animatix_mcp::McpBackend::replace_scene(
        &mut backend,
        json!({
            "path": "does_not_exist.amx",
            "code": "#0s\na: Rect, at: (100, 100), size: (40, 40)\n",
            "expected_sha256": "deadbeef"
        }),
    )
    .unwrap_err();
    let animatix_mcp::BackendError::ToolErrorJson(missing_json) = missing_err else {
        panic!("expected ToolErrorJson");
    };
    assert_eq!(missing_json["ok"], false);
    assert_eq!(missing_json["committed"], false);
    assert_eq!(missing_json["code"], "STALE_SOURCE");
    assert!(missing_json["current_sha256"].is_null());
    assert!(!dir.path().join("does_not_exist.amx").exists());

    // Live Studio Bridge STALE_SOURCE error flattens details onto top-level identically.
    let bridged = super::bridge_error_to_backend(
        "STALE_SOURCE".into(),
        "active Studio buffer changed".into(),
        Some(json!({
            "committed": false,
            "expected_sha256": "aaa",
            "current_sha256": "bbb",
        })),
    );
    let animatix_mcp::BackendError::ToolErrorJson(bjson) = bridged else {
        panic!("expected ToolErrorJson");
    };
    assert_eq!(bjson["ok"], false);
    assert_eq!(bjson["committed"], false);
    assert_eq!(bjson["code"], "STALE_SOURCE");
    assert_eq!(bjson["expected_sha256"], "aaa");
    assert_eq!(bjson["current_sha256"], "bbb");
    assert!(bjson.get("details").is_none());
}

#[test]
fn check_scene_layout_preserves_low_opacity_and_multiscene_source_lines() {
    let dir = tempfile::tempdir().unwrap();
    let scene_path = dir.path().join("multi.amx");
    std::fs::write(
        &scene_path,
        "config { canvas: (800, 600) }\n# intro\n#0s\n  ghost: Rect, at: (400, 300), size: (120, 80), color: #3b82f6, opacity: 0.04\n#1s\n# outro\n#0s\n  badge: Circle(40), at: (200, 200), color: #10b981\n#1s\n",
    )
    .unwrap();

    let mut backend =
        HeadlessBackend::with_mode(dir.path(), "0.1.0", BackendMode::Headless).unwrap();
    let res = animatix_mcp::McpBackend::check_scene(
        &mut backend,
        json!({
            "path": "multi.amx",
            "times": [0.5, 1.5],
            "include_layout": true,
            "include_audit": false
        }),
    )
    .expect("multiscene layout check succeeds");
    let payload = parse_text_json(&res);
    let layout = payload["layout"].as_array().unwrap();
    assert_eq!(layout.len(), 2);
    assert_eq!(layout[0]["scene"], "intro");
    let ghost = layout[0]["actors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["label"] == "ghost")
        .expect("ghost actor");
    assert_eq!(ghost["source_line"], 4);
    assert!((ghost["opacity"].as_f64().unwrap() - 0.04).abs() < 1e-6);

    assert_eq!(layout[1]["scene"], "outro");
    let badge = layout[1]["actors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["label"] == "badge")
        .expect("badge actor");
    assert_eq!(badge["source_line"], 8);
}

#[test]
fn single_pass_mcp_tools_never_double_compile_and_match_full_review() {
    use crate::build::{reset_thread_cli_build_count, thread_cli_build_count};
    use crate::commands::mcp::compile::{reset_thread_mcp_compile_count, thread_mcp_compile_count};
    use crate::commands::mcp::review_support::run_fast_audit_report;

    let dir = tempfile::tempdir().unwrap();
    let scene_path = dir.path().join("single_pass.amx");
    let src = "config { canvas: (800, 600) }\n#0s\ncard: Rect((200, 100)), at: (400, 300), color: #3b82f6\n#1.5s\ncard.at = (460, 300) [0.4s]\n";
    std::fs::write(&scene_path, src).unwrap();

    let mut backend =
        HeadlessBackend::with_mode(dir.path(), "0.1.0", BackendMode::Headless).unwrap();

    // 1. check_scene with both include_audit and include_layout compiles ONCE and never invokes CLI rebuild.
    reset_thread_mcp_compile_count();
    reset_thread_cli_build_count();
    let chk = animatix_mcp::McpBackend::check_scene(
        &mut backend,
        json!({
            "path": "single_pass.amx",
            "times": [0.0, 1.8],
            "include_audit": true,
            "include_layout": true
        }),
    )
    .expect("check_scene succeeds");
    assert_eq!(thread_mcp_compile_count(), 1, "check_scene must compile exactly once");
    assert_eq!(thread_cli_build_count(), 0, "check_scene must reuse prebuilt BuildTarget");

    let chk_json = parse_text_json(&chk);
    let baseline = run_fast_audit_report(
        &scene_path,
        Some(src),
        None,
        false,
        crate::review::Policy::Default,
        Some(vec![0.0, 1.8]),
        None,
    )
    .unwrap();
    let baseline_brief = baseline.to_brief_json(10, false);
    assert_eq!(chk_json["audit"]["summary"], baseline_brief["summary"]);
    assert_eq!(chk_json["audit"]["anchors"], baseline_brief["anchors"]);
    assert_eq!(chk_json["audit"]["next_action"], baseline_brief["next_action"]);

    // 2. Headless apply_patch compiles ONCE (including auto-attached commit audit).
    reset_thread_mcp_compile_count();
    reset_thread_cli_build_count();
    let patched = animatix_mcp::McpBackend::apply_patch(
        &mut backend,
        json!({
            "path": "single_pass.amx",
            "hunks": [{ "search": "#3b82f6", "replace": "#10b981" }]
        }),
    )
    .expect("apply_patch succeeds");
    assert_eq!(thread_mcp_compile_count(), 1, "apply_patch must compile exactly once");
    assert_eq!(
        thread_cli_build_count(),
        0,
        "apply_patch commit audit must reuse prebuilt target"
    );
    assert!(parse_text_json(&patched)["audit"]["passed"].is_boolean());

    // 3. Headless replace_scene compiles ONCE (including auto-attached commit audit).
    reset_thread_mcp_compile_count();
    reset_thread_cli_build_count();
    let replaced = animatix_mcp::McpBackend::replace_scene(
        &mut backend,
        json!({
            "path": "single_pass.amx",
            "code": "config { canvas: (800, 600) }\n#0s\ncard: Circle(50), at: (400, 300), color: #f59e0b\n"
        }),
    )
    .expect("replace_scene succeeds");
    assert_eq!(thread_mcp_compile_count(), 1, "replace_scene must compile exactly once");
    assert_eq!(
        thread_cli_build_count(),
        0,
        "replace_scene commit audit must reuse prebuilt target"
    );
    assert!(parse_text_json(&replaced)["audit"]["passed"].is_boolean());
}

#[test]
fn entry_path_exposes_target_source_sha256_across_headless_and_dirty_live_submodule() {
    let _env = ENV_LOCK.lock().unwrap();
    let bridge_dir = tempfile::tempdir().unwrap();
    let ws_dir = tempfile::tempdir().unwrap();

    let comp_file = ws_dir.path().join("comp.amx");
    let main_file = ws_dir.path().join("main.amx");
    let comp_disk = "pub component Badge(label: Str) {\n  _: Text(label), font_size: 24\n}\n";
    let main_disk = "import \"comp.amx\"\nconfig { canvas: (800, 600) }\n#0s\nb: Badge(label: \"Hi\"), at: (400, 300)\n";
    std::fs::write(&comp_file, comp_disk).unwrap();
    std::fs::write(&main_file, main_disk).unwrap();

    // 1. Headless mode: check_scene(path: "comp.amx", entry_path: "main.amx") exposes target_source_sha256
    let mut headless =
        HeadlessBackend::with_mode(ws_dir.path(), "0.1.0", BackendMode::Headless).unwrap();
    let res = animatix_mcp::McpBackend::check_scene(
        &mut headless,
        json!({
            "path": "comp.amx",
            "entry_path": "main.amx",
            "include_source": true
        }),
    )
    .unwrap();
    let h_json = parse_text_json(&res);
    assert_eq!(h_json["path"], "main.amx");
    assert_eq!(h_json["entry_path"], "main.amx");
    assert_eq!(h_json["target_path"], "comp.amx");
    let main_sha = h_json["source_sha256"].as_str().unwrap().to_owned();
    let comp_sha = h_json["target_source_sha256"].as_str().unwrap().to_owned();
    assert_ne!(main_sha, comp_sha);
    assert_eq!(h_json["target_source"].as_str().unwrap(), comp_disk);

    // Passing entry source_sha256 to apply_patch(path: "comp.amx") fails with STALE_SOURCE,
    // while passing target_source_sha256 commits cleanly!
    let wrong_sha_err = animatix_mcp::McpBackend::apply_patch(
        &mut headless,
        json!({
            "path": "comp.amx",
            "hunks": [{ "search": "font_size: 24", "replace": "font_size: 28" }],
            "expected_sha256": main_sha
        }),
    )
    .unwrap_err();
    assert!(
        matches!(wrong_sha_err, animatix_mcp::BackendError::ToolErrorJson(ref v) if v["code"] == "STALE_SOURCE")
    );

    let ok_patch = animatix_mcp::McpBackend::apply_patch(
        &mut headless,
        json!({
            "path": "comp.amx",
            "hunks": [{ "search": "font_size: 24", "replace": "font_size: 28" }],
            "expected_sha256": comp_sha
        }),
    )
    .expect("target_source_sha256 matches submodule");
    assert_eq!(parse_text_json(&ok_patch)["committed"], true);

    // 2. Live Studio mode with omitted `path` and `entry_path: "main.amx"` while `comp.amx` is active & dirty (Case C)
    let dirty_comp =
        "pub component Badge(label: Str) {\n  _: Text(label), font_size: 32\n}\n".to_owned();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let token = generate_session_token().unwrap();
    let started_at_ms = 1_700_000_123_000u64;
    let comp_canon = comp_file.canonicalize().unwrap();
    let record = DiscoveryRecord {
        version: BRIDGE_PROTOCOL_VERSION,
        pid: std::process::id(),
        started_at_ms,
        workspace_root: ws_dir.path().canonicalize().unwrap().display().to_string(),
        active_file: Some(comp_canon.display().to_string()),
        transport: BridgeTransport::Tcp,
        endpoint: addr.to_string(),
        token: token.clone(),
    };
    let disc_path = write_discovery_record(bridge_dir.path(), &record).unwrap();
    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_srv = Arc::clone(&shutdown);
    let dirty_srv = dirty_comp.clone();
    let tok_srv = token.clone();
    let srv = thread::spawn(move || {
        while !shutdown_srv.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut reader = BufReader::new(stream);
                    let Some(auth_line) =
                        read_bounded_line(&mut reader, MAX_BRIDGE_AUTH_BYTES).ok().flatten()
                    else {
                        continue;
                    };
                    let Ok(auth) = serde_json::from_str::<BridgeAuthFrame>(&auth_line) else {
                        continue;
                    };
                    if !constant_time_eq(auth.token.as_bytes(), tok_srv.as_bytes()) {
                        continue;
                    }
                    let ack = serde_json::to_string(&BridgeAuthAck {
                        ok: true,
                        started_at_ms,
                    })
                    .unwrap();
                    let _ = writeln!(reader.get_mut(), "{ack}");
                    let _ = reader.get_mut().flush();
                    let Some(req_line) =
                        read_bounded_line(&mut reader, MAX_BRIDGE_REQUEST_BYTES).ok().flatten()
                    else {
                        continue;
                    };
                    let resp = match serde_json::from_str::<BridgeRequest>(&req_line) {
                        Ok(BridgeRequest::Ping) => Some(BridgeResponse::Ok {
                            data: json!({ "ok": true, "started_at_ms": started_at_ms }),
                        }),
                        Ok(BridgeRequest::GetActiveSource) => Some(BridgeResponse::Ok {
                            data: json!({
                                "path": comp_canon.display().to_string(),
                                "is_dirty": true,
                                "source_revision": 7,
                                "source": dirty_srv,
                            }),
                        }),
                        _ => None,
                    };
                    if let Some(resp) = resp {
                        let _ =
                            writeln!(reader.get_mut(), "{}", serde_json::to_string(&resp).unwrap());
                        let _ = reader.get_mut().flush();
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                },
                Err(_) => break,
            }
        }
    });

    unsafe {
        std::env::set_var(BRIDGE_DIR_ENV, bridge_dir.path());
    }
    let mut live_backend =
        HeadlessBackend::with_mode(ws_dir.path(), "0.1.0", BackendMode::Auto).unwrap();
    let case_c = animatix_mcp::McpBackend::check_scene(
        &mut live_backend,
        json!({ "entry_path": "main.amx", "include_audit": false, "include_source": true }),
    )
    .unwrap();
    let cc_json = parse_text_json(&case_c);
    assert_eq!(cc_json["target_path"], "comp.amx");
    assert_eq!(cc_json["target_from_live_buffer"], true);
    assert_eq!(cc_json["target_is_dirty"], true);
    assert_eq!(cc_json["target_source_sha256"], super::sha256_hex(&dirty_comp));
    assert!(cc_json["note"].as_str().unwrap().contains("unsaved edits in Live Studio"));

    shutdown.store(true, Ordering::Release);
    let _ = srv.join();
    let _ = std::fs::remove_file(&disc_path);
    unsafe {
        std::env::remove_var(BRIDGE_DIR_ENV);
    }
}

#[test]
fn headless_and_live_bridge_write_error_envelopes_are_key_identical() {
    use std::collections::BTreeSet;

    use animatix_syntax::narration::{AnchorEdge, NarrationAnchor, encode_anchor};
    let anchor = encode_anchor(&NarrationAnchor {
        paragraph: "Welcome to Animatix.".into(),
        paragraph_occurrence: 1,
        phrase: None,
        phrase_occurrence: 1,
        edge: AnchorEdge::Start,
    })
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let narrated_path = dir.path().join("narrated.amx");
    let narrated_src = format!(
        "/// Welcome to Animatix.\n#0s\ntitle: Text(\"Hi\"), at: (400, 300)\n#narration@{anchor}\ntitle.opacity = 1\n"
    );
    std::fs::write(&narrated_path, &narrated_src).unwrap();

    let mut headless =
        HeadlessBackend::with_mode(dir.path(), "0.1.0", BackendMode::Headless).unwrap();

    let keys_of = |err: animatix_mcp::BackendError| -> (serde_json::Value, BTreeSet<String>) {
        let animatix_mcp::BackendError::ToolErrorJson(v) = err else {
            panic!("expected ToolErrorJson, got {err:?}");
        };
        let keys = v.as_object().unwrap().keys().cloned().collect();
        (v, keys)
    };

    // 1. PATCH_FAILED parity
    let (h_patch_val, h_patch_keys) = keys_of(
        animatix_mcp::McpBackend::apply_patch(
            &mut headless,
            json!({
                "path": "narrated.amx",
                "hunks": [{ "search": "NON_EXISTENT_NEEDLE", "replace": "x" }]
            }),
        )
        .unwrap_err(),
    );
    let (b_patch_val, b_patch_keys) = keys_of(super::bridge_error_to_backend(
        "PATCH_FAILED".into(),
        "hunk failed".into(),
        None,
    ));
    assert_eq!(h_patch_keys, b_patch_keys);
    assert_eq!(h_patch_val["code"], "PATCH_FAILED");
    assert_eq!(b_patch_val["committed"], false);

    // 2. NARRATION_PROTECTED parity
    let (h_narr_val, h_narr_keys) = keys_of(
        animatix_mcp::McpBackend::apply_patch(
            &mut headless,
            json!({
                "path": "narrated.amx",
                "hunks": [{ "search": format!("#narration@{anchor}\n"), "replace": "" }]
            }),
        )
        .unwrap_err(),
    );
    let (b_narr_val, b_narr_keys) = keys_of(super::bridge_error_to_backend(
        "NARRATION_PROTECTED".into(),
        "protected".into(),
        Some(json!({
            "committed": false,
            "narration_violation": {
                "removed_anchors": ["__narration_v2_p0_s0"],
                "broken_paragraph_anchors": []
            }
        })),
    ));
    assert_eq!(h_narr_keys, b_narr_keys);
    assert_eq!(h_narr_val["code"], "NARRATION_PROTECTED");
    assert!(b_narr_val["narration_violation"].is_object());

    // 3. COMPILE_FAILED parity (including actionable diagnostic hint!)
    let (h_comp_val, h_comp_keys) = keys_of(
        animatix_mcp::McpBackend::apply_patch(
            &mut headless,
            json!({
                "path": "narrated.amx",
                "hunks": [{ "search": "title.opacity = 1", "replace": "title.width = 200" }]
            }),
        )
        .unwrap_err(),
    );
    let (b_comp_val, b_comp_keys) = keys_of(super::bridge_error_to_backend(
        "COMPILE_FAILED".into(),
        "trial compilation failed".into(),
        Some(json!({
            "committed": false,
            "path": "narrated.amx",
            "errors": [{
                "severity": "error",
                "code": "unsupported-assignment-property",
                "line": 5,
                "column": 1,
                "message": "Assignment property 'width' on 'title' is not part of the current runtime assignment surface; ignoring this assignment."
            }],
            "warnings": [],
            "candidate_source": &narrated_src
        })),
    ));
    assert_eq!(h_comp_keys, b_comp_keys);
    assert_eq!(h_comp_val["code"], "COMPILE_FAILED");
    assert!(b_comp_val["errors"][0]["hint"].as_str().unwrap().contains("size = (w, h)"));
}

#[test]
fn inspect_visual_include_layout_matches_sampled_times_and_single_compiles() {
    use crate::build::{reset_thread_cli_build_count, thread_cli_build_count};
    use crate::commands::mcp::compile::{reset_thread_mcp_compile_count, thread_mcp_compile_count};

    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        animatix_render::testing::skip_if_no_gpu();
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let scene_path = dir.path().join("vis_layout.amx");
    std::fs::write(
        &scene_path,
        "config { canvas: (640, 360) }\n#0s\nbox: Rect((160, 80)), at: (200, 180), color: #3b82f6, opacity: 0.04\n#2s\nbox.at = (440, 180)\n",
    )
    .unwrap();

    let mut backend =
        HeadlessBackend::with_mode(dir.path(), "0.1.0", BackendMode::Headless).unwrap();

    reset_thread_mcp_compile_count();
    reset_thread_cli_build_count();
    let res = animatix_mcp::McpBackend::inspect_visual(
        &mut backend,
        json!({
            "path": "vis_layout.amx",
            "mode": "storyboard",
            "times": [0.0, 2.0],
            "max_width": 320,
            "include_layout": true
        }),
    )
    .expect("inspect_visual with include_layout succeeds");
    assert_eq!(thread_mcp_compile_count(), 1, "inspect_visual must compile once");
    assert_eq!(thread_cli_build_count(), 0, "inspect_visual layout must not rebuild");
    assert_eq!(res.content.len(), 2);
    assert!(matches!(res.content[0], animatix_mcp::ContentBlock::Image { .. }));
    let animatix_mcp::ContentBlock::Text { ref text } = res.content[1] else {
        panic!("expected metadata text block");
    };
    let meta: serde_json::Value = serde_json::from_str(text).unwrap();
    let times_sec = meta["times_sec"].as_array().unwrap();
    let layout = meta["layout"].as_array().expect("layout array attached");
    assert_eq!(times_sec.len(), 2);
    assert_eq!(layout.len(), 2);
    assert!((layout[0]["time_sec"].as_f64().unwrap() - 0.0).abs() < 1e-3);
    assert!((layout[1]["time_sec"].as_f64().unwrap() - 2.0).abs() < 1e-3);

    let b0 = &layout[0]["actors"][0];
    let b1 = &layout[1]["actors"][0];
    assert_eq!(b0["label"], "box");
    assert_eq!(b0["source_line"], 3);
    assert!((b0["opacity"].as_f64().unwrap() - 0.04).abs() < 1e-6);
    assert!((b0["center"][0].as_f64().unwrap() - 200.0).abs() < 1.0);
    assert!((b1["center"][0].as_f64().unwrap() - 440.0).abs() < 1.0);
}
