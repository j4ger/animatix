//! End-to-end integration tests for the Live Studio MCP Bridge.

use std::io::{BufReader, Write};
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use animatix_mcp::{
    BRIDGE_DIR_ENV, BridgeAuthAck, BridgeAuthFrame, BridgeRequest, BridgeResponse, BridgeTransport,
    MAX_BRIDGE_AUTH_BYTES, MAX_BRIDGE_RESPONSE_BYTES, PatchHunk, SavePolicy, SelectActorTarget,
    list_discovery_records, read_bounded_line,
};

use crate::app::GuiShell;
use crate::app::commands::Command;
use crate::app::preview::actor_selection::ActorTarget;
use crate::app::shell::update::InitialLoadSource;

/// Serialize tests that mutate `ANIMATIX_MCP_BRIDGE_DIR`.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn send_bridge_rpc(
    transport: BridgeTransport,
    endpoint: &str,
    token: &str,
    expected_started: u64,
    req: &BridgeRequest,
) -> BridgeResponse {
    match transport {
        BridgeTransport::Unix => {
            #[cfg(unix)]
            {
                let stream = UnixStream::connect(endpoint).expect("connect unix");
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
                do_rpc(stream, token, expected_started, req)
            }
            #[cfg(not(unix))]
            unreachable!()
        },
        BridgeTransport::Tcp => {
            let stream = TcpStream::connect(endpoint).expect("connect tcp");
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            do_rpc(stream, token, expected_started, req)
        },
    }
}

fn do_rpc<S: std::io::Read + std::io::Write>(
    stream: S,
    token: &str,
    expected_started: u64,
    req: &BridgeRequest,
) -> BridgeResponse {
    let mut reader = BufReader::new(stream);
    let auth = serde_json::to_string(&BridgeAuthFrame {
        token: token.to_owned(),
    })
    .unwrap();
    writeln!(reader.get_mut(), "{auth}").unwrap();
    reader.get_mut().flush().unwrap();

    let ack_line = read_bounded_line(&mut reader, MAX_BRIDGE_AUTH_BYTES)
        .unwrap()
        .expect("auth ack");
    let ack: BridgeAuthAck = serde_json::from_str(&ack_line).unwrap();
    assert!(ack.ok);
    assert_eq!(ack.started_at_ms, expected_started);

    let req_json = serde_json::to_string(req).unwrap();
    writeln!(reader.get_mut(), "{req_json}").unwrap();
    reader.get_mut().flush().unwrap();

    let resp_line = read_bounded_line(&mut reader, MAX_BRIDGE_RESPONSE_BYTES)
        .unwrap()
        .expect("bridge response");
    serde_json::from_str(&resp_line).unwrap()
}

fn drive_shell_until_done<T: Send + 'static>(shell: &mut GuiShell, bg: thread::JoinHandle<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !bg.is_finished() && Instant::now() < deadline {
        shell.prepare_frame();
        thread::sleep(Duration::from_millis(10));
    }
    shell.prepare_frame();
    bg.join().expect("background RPC thread")
}

#[test]
fn live_studio_bridge_end_to_end_acceptance() {
    let _env_guard = ENV_LOCK.lock().unwrap();
    let bridge_dir = tempfile::tempdir().expect("bridge tempdir");
    let ws_dir = tempfile::tempdir().expect("workspace tempdir");
    let scene_path = ws_dir.path().join("demo.amx");

    let initial_source = "\
config { canvas: (1280, 720), theme: \"studio\", appearance: dark }

#0s
title: Text(\"Hello\"), at: (50%, 35%), font_size: 48
card: Rect((360, 120)), at: (50%, 60%), color: #3b82f6
fade_in(title) [0.5s, out]
";
    std::fs::write(&scene_path, initial_source).unwrap();

    unsafe {
        std::env::set_var(BRIDGE_DIR_ENV, bridge_dir.path());
    }

    let mut shell = GuiShell::load_with_source(InitialLoadSource::Cli(scene_path.clone()));
    shell.ui_store.view.mcp_bridge_enabled = true;
    shell.mcp_bridge.set_enabled(true);
    shell.prepare_frame();

    let (transport, endpoint, token, started_at) =
        shell.mcp_bridge.endpoint_and_token().expect("bridge should be listening");

    // 1. Discovery file exists
    let discovered = list_discovery_records(bridge_dir.path()).unwrap();
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].1.token, token);

    // 2. Wrong token is rejected immediately with EOF
    {
        #[cfg(unix)]
        if transport == BridgeTransport::Unix {
            let mut s = UnixStream::connect(&endpoint).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            writeln!(s, "{{\"token\":\"{}\"}}", "0".repeat(64)).unwrap();
            s.flush().unwrap();
            let mut reader = BufReader::new(s);
            let line = read_bounded_line(&mut reader, MAX_BRIDGE_AUTH_BYTES).unwrap();
            assert!(line.is_none(), "invalid token must drop connection without ack");
        }
    }

    // 3. Select an actor and seek playhead, then read GetStudioState WITHOUT pumping prepare_frame during RPC
    shell
        .ui_store
        .selection
        .selected_actors
        .pick(ActorTarget::new(None, "card"), false);
    shell.preview_store.preview.playback.scrub_to(0.25);
    shell.prepare_frame();

    let state_resp =
        send_bridge_rpc(transport, &endpoint, &token, started_at, &BridgeRequest::GetStudioState);
    let BridgeResponse::Ok { data: state } = state_resp else {
        panic!("expected ok GetStudioState, got {state_resp:?}");
    };
    assert_eq!(state["mode"], "studio_live");
    assert_eq!(state["is_dirty"], false);
    assert!((state["playhead_t"].as_f64().unwrap() - 0.25).abs() < 1e-6);
    assert_eq!(state["selection"][0]["label"], "card");
    assert_eq!(state["selection"][0]["actor_type"], "Rect");
    assert!(state["selection"][0]["decl_line_range"].is_array());

    // 4. Compile-Before-Commit: syntax error must reject without touching buffer or undo stack
    let bad_resp = send_bridge_rpc(
        transport,
        &endpoint,
        &token,
        started_at,
        &BridgeRequest::ApplyPatch {
            path: scene_path.display().to_string(),
            hunks: vec![PatchHunk {
                search: "color: #3b82f6".into(),
                replace: "color: #3b82f6\n@@broken_syntax!!!".into(),
                replace_all: false,
            }],
            allow_diagnostics: false,
            allow_drop_narration: false,
            save_policy: SavePolicy::AutoIfClean,
            auto_seek: true,
            expected_sha256: None,
        },
    );
    match bad_resp {
        BridgeResponse::Err { code, .. } => assert_eq!(code, "COMPILE_FAILED"),
        other => panic!("expected COMPILE_FAILED, got {other:?}"),
    }
    assert_eq!(shell.document_store.history.undo_stack.len(), 0);
    assert_eq!(shell.document_store.source.text(), initial_source);

    // 4b. Optimistic concurrency: stale expected_sha256 rejects without touching buffer or undo stack
    assert_stale_source_rejected(transport, &endpoint, &token, started_at, &scene_path);
    assert_eq!(shell.document_store.history.undo_stack.len(), 0);
    assert_eq!(shell.document_store.source.text(), initial_source);

    // 5. Valid multi-hunk apply_patch on clean buffer:
    //    auto_if_clean persists to disk, auto_seek moves playhead to 2.0s, single-step undo works!
    let ep_clone = endpoint.clone();
    let tok_clone = token.clone();
    let path_str = scene_path.display().to_string();
    let bg = thread::spawn(move || {
        send_bridge_rpc(
            transport,
            &ep_clone,
            &tok_clone,
            started_at,
            &BridgeRequest::ApplyPatch {
                path: path_str,
                hunks: vec![
                    PatchHunk {
                        search: "Text(\"Hello\")".into(),
                        replace: "Text(\"Updated\")".into(),
                        replace_all: false,
                    },
                    PatchHunk {
                        search: "fade_in(title) [0.5s, out]".into(),
                        replace: "fade_in(title) [0.5s, out]\n#2s\ncard.color = #ef4444 [0.4s]"
                            .into(),
                        replace_all: false,
                    },
                ],
                allow_diagnostics: false,
                allow_drop_narration: false,
                save_policy: SavePolicy::AutoIfClean,
                auto_seek: true,
                expected_sha256: None,
            },
        )
    });
    let ok_resp = drive_shell_until_done(&mut shell, bg);
    let BridgeResponse::Ok { data: edit_data } = ok_resp else {
        panic!("expected ok ApplyPatch, got {ok_resp:?}");
    };
    assert_eq!(edit_data["ok"], true);
    assert_eq!(edit_data["persisted"], true);
    assert_eq!(edit_data["is_dirty"], false);
    assert_eq!(shell.document_store.history.undo_stack.len(), 1);
    assert!((shell.preview_store.preview.playback.current_time_s() - 2.0).abs() < 0.05);
    assert!(std::fs::read_to_string(&scene_path).unwrap().contains("Text(\"Updated\")"));

    // Undo in a single step restores original text
    let _ = shell.handle_action(Command::Undo.into());
    assert_eq!(shell.document_store.source.text(), initial_source);
    // Re-sync disk cleanly for next test
    let _ = shell.handle_action(Command::Save.into());
    shell.prepare_frame();

    // 6. Dirty buffer + auto_if_clean: must NOT overwrite disk, returns persisted: false
    let dirty_text = initial_source.replace("Hello", "ManualDraft");
    shell.document_store.source.replace_text(dirty_text);
    assert!(shell.document_store.source.is_dirty());
    shell.prepare_frame();

    let ep_clone = endpoint.clone();
    let tok_clone = token.clone();
    let path_str = scene_path.display().to_string();
    let bg = thread::spawn(move || {
        send_bridge_rpc(
            transport,
            &ep_clone,
            &tok_clone,
            started_at,
            &BridgeRequest::ApplyPatch {
                path: path_str,
                hunks: vec![PatchHunk {
                    search: "#3b82f6".into(),
                    replace: "#10b981".into(),
                    replace_all: false,
                }],
                allow_diagnostics: false,
                allow_drop_narration: false,
                save_policy: SavePolicy::AutoIfClean,
                auto_seek: false,
                expected_sha256: None,
            },
        )
    });
    let dirty_resp = drive_shell_until_done(&mut shell, bg);
    let BridgeResponse::Ok { data: dirty_data } = dirty_resp else {
        panic!("expected ok dirty ApplyPatch, got {dirty_resp:?}");
    };
    assert_eq!(dirty_data["persisted"], false);
    assert_eq!(dirty_data["is_dirty"], true);
    assert!(shell.document_store.source.text().contains("#10b981"));
    assert!(
        std::fs::read_to_string(&scene_path).unwrap().contains("#3b82f6"),
        "disk file must remain untouched when buffer was already dirty"
    );

    // 7. ModalBusyGuard immediately rejects writes with STUDIO_BUSY_MODAL while reads succeed
    {
        let _modal = shell.mcp_bridge_modal_guard();
        let modal_resp = send_bridge_rpc(
            transport,
            &endpoint,
            &token,
            started_at,
            &BridgeRequest::SeekPreview {
                time_sec: Some(0.5),
                scene: None,
                select_actor: None,
            },
        );
        match modal_resp {
            BridgeResponse::Err { code, .. } => assert_eq!(code, "STUDIO_BUSY_MODAL"),
            other => panic!("expected STUDIO_BUSY_MODAL, got {other:?}"),
        }
    }

    // 8. SeekPreview works once modal guard drops
    let ep_clone = endpoint.clone();
    let tok_clone = token.clone();
    let bg = thread::spawn(move || {
        send_bridge_rpc(
            transport,
            &ep_clone,
            &tok_clone,
            started_at,
            &BridgeRequest::SeekPreview {
                time_sec: Some(0.4),
                scene: None,
                select_actor: Some(SelectActorTarget {
                    scene: None,
                    label: "title".into(),
                }),
            },
        )
    });
    let seek_resp = drive_shell_until_done(&mut shell, bg);
    let BridgeResponse::Ok { data: seek_data } = seek_resp else {
        panic!("expected ok SeekPreview, got {seek_resp:?}");
    };
    assert_eq!(seek_data["applied"], true);
    assert!((shell.preview_store.preview.playback.current_time_s() - 0.4).abs() < 1e-6);
    assert!(shell.ui_store.selection.selected_actors.contains(None, "title"));

    // 9. Recovery prompt pending immediately returns STUDIO_RECOVERY_PENDING
    shell
        .ui_store
        .recovery_prompt
        .open(scene_path.clone(), scene_path.with_extension("amx.autosave"));
    shell.prepare_frame();
    let rec_resp = send_bridge_rpc(
        transport,
        &endpoint,
        &token,
        started_at,
        &BridgeRequest::SeekPreview {
            time_sec: Some(0.1),
            scene: None,
            select_actor: None,
        },
    );
    match rec_resp {
        BridgeResponse::Err { code, .. } => assert_eq!(code, "STUDIO_RECOVERY_PENDING"),
        other => panic!("expected STUDIO_RECOVERY_PENDING, got {other:?}"),
    }
    shell.ui_store.recovery_prompt.close();
    shell.prepare_frame();

    // 10. Window suspended (no prepare_frame pumping) returns STUDIO_WINDOW_SUSPENDED
    let suspended_resp = send_bridge_rpc(
        transport,
        &endpoint,
        &token,
        started_at,
        &BridgeRequest::SeekPreview {
            time_sec: Some(0.2),
            scene: None,
            select_actor: None,
        },
    );
    match suspended_resp {
        BridgeResponse::Err { code, .. } => assert_eq!(code, "STUDIO_WINDOW_SUSPENDED"),
        other => panic!("expected STUDIO_WINDOW_SUSPENDED, got {other:?}"),
    }

    // 11. Shutdown removes discovery file cleanly
    shell.mcp_bridge.shutdown();
    assert!(list_discovery_records(bridge_dir.path()).unwrap().is_empty());

    unsafe {
        std::env::remove_var(BRIDGE_DIR_ENV);
    }
}

fn assert_stale_source_rejected(
    transport: BridgeTransport,
    endpoint: &str,
    token: &str,
    started_at: u64,
    scene_path: &std::path::Path,
) {
    let stale_resp = send_bridge_rpc(
        transport,
        endpoint,
        token,
        started_at,
        &BridgeRequest::ApplyPatch {
            path: scene_path.display().to_string(),
            hunks: vec![PatchHunk {
                search: "color: #3b82f6".into(),
                replace: "color: #ef4444".into(),
                replace_all: false,
            }],
            allow_diagnostics: false,
            allow_drop_narration: false,
            save_policy: SavePolicy::AutoIfClean,
            auto_seek: true,
            expected_sha256: Some(
                "0000000000000000000000000000000000000000000000000000000000000000".into(),
            ),
        },
    );
    match stale_resp {
        BridgeResponse::Err { code, details, .. } => {
            assert_eq!(code, "STALE_SOURCE");
            let d = details.expect("STALE_SOURCE details");
            assert_eq!(d["committed"], false);
            assert_eq!(d["current_sha256"].as_str().map(str::len), Some(64));
        },
        other => panic!("expected STALE_SOURCE, got {other:?}"),
    }
}

fn sha256_hex_str(s: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(s.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[test]
fn live_studio_bridge_enforces_expected_sha256_on_clean_dirty_and_replace() {
    let _env_guard = ENV_LOCK.lock().unwrap();
    let bridge_dir = tempfile::tempdir().expect("bridge tempdir");
    let ws_dir = tempfile::tempdir().expect("workspace tempdir");
    let scene_path = ws_dir.path().join("optimistic.amx");

    let initial_source = "\
config { canvas: (800, 600) }
#0s
box: Rect((120, 80)), at: (400, 300), color: #3b82f6
";
    std::fs::write(&scene_path, initial_source).unwrap();
    let disk_sha1 = sha256_hex_str(initial_source);

    unsafe {
        std::env::set_var(BRIDGE_DIR_ENV, bridge_dir.path());
    }

    let mut shell = GuiShell::load_with_source(InitialLoadSource::Cli(scene_path.clone()));
    shell.ui_store.view.mcp_bridge_enabled = true;
    shell.mcp_bridge.set_enabled(true);
    shell.prepare_frame();

    let (transport, endpoint, token, started_at) =
        shell.mcp_bridge.endpoint_and_token().expect("bridge listening");

    // 1. Clean buffer + matching expected_sha256 commits ApplyPatch cleanly
    let ep = endpoint.clone();
    let tok = token.clone();
    let p_str = scene_path.display().to_string();
    let bg = thread::spawn(move || {
        send_bridge_rpc(
            transport,
            &ep,
            &tok,
            started_at,
            &BridgeRequest::ApplyPatch {
                path: p_str,
                hunks: vec![PatchHunk {
                    search: "#3b82f6".into(),
                    replace: "#10b981".into(),
                    replace_all: false,
                }],
                allow_diagnostics: false,
                allow_drop_narration: false,
                save_policy: SavePolicy::AutoIfClean,
                auto_seek: false,
                expected_sha256: Some(disk_sha1),
            },
        )
    });
    let clean_ok = drive_shell_until_done(&mut shell, bg);
    assert!(matches!(clean_ok, BridgeResponse::Ok { .. }));
    let committed_disk_text = std::fs::read_to_string(&scene_path).unwrap();
    let stale_disk_sha = sha256_hex_str(&committed_disk_text);

    // 2. User edits live Studio buffer without saving -> buffer is now dirty
    let live_dirty_text = committed_disk_text.replace("(120, 80)", "(180, 90)");
    let live_dirty_sha = sha256_hex_str(&live_dirty_text);
    shell.document_store.source.replace_text(live_dirty_text.clone());
    assert!(shell.document_store.source.is_dirty());
    shell.prepare_frame();

    // 2a. Passing the stale disk SHA-256 on a dirty buffer MUST reject with STALE_SOURCE
    let undo_before = shell.document_store.history.undo_stack.len();
    let stale_dirty_resp = send_bridge_rpc(
        transport,
        &endpoint,
        &token,
        started_at,
        &BridgeRequest::ApplyPatch {
            path: scene_path.display().to_string(),
            hunks: vec![PatchHunk {
                search: "#10b981".into(),
                replace: "#f59e0b".into(),
                replace_all: false,
            }],
            allow_diagnostics: false,
            allow_drop_narration: false,
            save_policy: SavePolicy::AutoIfClean,
            auto_seek: false,
            expected_sha256: Some(stale_disk_sha.clone()),
        },
    );
    match stale_dirty_resp {
        BridgeResponse::Err { code, details, .. } => {
            assert_eq!(code, "STALE_SOURCE");
            let d = details.expect("STALE_SOURCE details");
            assert_eq!(d["current_sha256"], live_dirty_sha);
        },
        other => panic!("expected STALE_SOURCE for stale disk sha on dirty buffer, got {other:?}"),
    }
    assert_eq!(shell.document_store.history.undo_stack.len(), undo_before);
    assert_eq!(shell.document_store.source.text(), live_dirty_text);

    // 2b. Passing the live dirty buffer SHA-256 commits ApplyPatch cleanly without clobbering disk
    let ep = endpoint.clone();
    let tok = token.clone();
    let p_str = scene_path.display().to_string();
    let expected_dirty = live_dirty_sha.clone();
    let bg = thread::spawn(move || {
        send_bridge_rpc(
            transport,
            &ep,
            &tok,
            started_at,
            &BridgeRequest::ApplyPatch {
                path: p_str,
                hunks: vec![PatchHunk {
                    search: "#10b981".into(),
                    replace: "#f59e0b".into(),
                    replace_all: false,
                }],
                allow_diagnostics: false,
                allow_drop_narration: false,
                save_policy: SavePolicy::AutoIfClean,
                auto_seek: false,
                expected_sha256: Some(expected_dirty),
            },
        )
    });
    let dirty_ok = drive_shell_until_done(&mut shell, bg);
    assert!(matches!(dirty_ok, BridgeResponse::Ok { .. }));
    let after_dirty_patch_sha = sha256_hex_str(shell.document_store.source.text());

    // 3. ReplaceScene enforces expected_sha256 (stale rejected, matching accepted)
    let stale_rep = send_bridge_rpc(
        transport,
        &endpoint,
        &token,
        started_at,
        &BridgeRequest::ReplaceScene {
            path: scene_path.display().to_string(),
            code: "config { canvas: (800, 600) }\n#0s\nbox: Circle(40), at: (400, 300)\n".into(),
            allow_diagnostics: false,
            allow_drop_narration: false,
            save_policy: SavePolicy::BufferOnly,
            auto_seek: false,
            expected_sha256: Some(live_dirty_sha),
        },
    );
    assert!(matches!(stale_rep, BridgeResponse::Err { ref code, .. } if code == "STALE_SOURCE"));

    let ep = endpoint.clone();
    let tok = token.clone();
    let p_str = scene_path.display().to_string();
    let bg = thread::spawn(move || {
        send_bridge_rpc(
            transport,
            &ep,
            &tok,
            started_at,
            &BridgeRequest::ReplaceScene {
                path: p_str,
                code: "config { canvas: (800, 600) }\n#0s\nbox: Circle(40), at: (400, 300)\n"
                    .into(),
                allow_diagnostics: false,
                allow_drop_narration: false,
                save_policy: SavePolicy::BufferOnly,
                auto_seek: false,
                expected_sha256: Some(after_dirty_patch_sha),
            },
        )
    });
    let rep_ok = drive_shell_until_done(&mut shell, bg);
    assert!(matches!(rep_ok, BridgeResponse::Ok { .. }));
    assert!(shell.document_store.source.text().contains("Circle(40)"));

    shell.mcp_bridge.shutdown();
    unsafe {
        std::env::remove_var(BRIDGE_DIR_ENV);
    }
}
