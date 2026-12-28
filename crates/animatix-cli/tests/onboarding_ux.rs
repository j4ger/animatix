//! End-to-end onboarding UX tests: `animatix skills`, `animatix mcp --write`,
//! `animatix init --agent`, and non-ASCII `init --from` safety.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_animatix"))
        .current_dir(root)
        .args(args)
        .output()
        .expect("launch animatix")
}

#[test]
fn skills_list_install_check_and_mcp_write_roundtrip() {
    let root = tempfile::tempdir().unwrap();

    let list_out = run(root.path(), &["skills", "list", "--format", "json"]);
    assert!(list_out.status.success(), "{list_out:?}");
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    let skills = list_json["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 3);

    // Check fails before install.
    let pre_check = run(root.path(), &["skills", "check", "--format", "json"]);
    assert!(!pre_check.status.success());

    // Install with MCP config for VS Code.
    let install_out = run(root.path(), &["skills", "install", "--with-mcp", "--client", "vscode"]);
    assert!(install_out.status.success(), "{install_out:?}");
    assert!(root.path().join(".agents/skills/animatix-scene/SKILL.md").is_file());
    assert!(root.path().join(".vscode/mcp.json").is_file());

    let vscode_cfg: Value =
        serde_json::from_slice(&fs::read(root.path().join(".vscode/mcp.json")).unwrap()).unwrap();
    assert_eq!(vscode_cfg["servers"]["animatix"]["type"], "stdio");

    // Check succeeds after install.
    let post_check = run(root.path(), &["skills", "check", "--format", "json"]);
    assert!(post_check.status.success(), "{post_check:?}");
    let post_json: Value = serde_json::from_slice(&post_check.stdout).unwrap();
    assert_eq!(post_json["ok"], true);

    // Codex TOML --write merges cleanly alongside existing settings.
    fs::create_dir_all(root.path().join(".codex")).unwrap();
    fs::write(root.path().join(".codex/config.toml"), "# keep comment\nmodel = \"o3\"\n").unwrap();
    let codex_write = run(root.path(), &["mcp", "--write", "--client", "codex"]);
    assert!(codex_write.status.success(), "{codex_write:?}");
    let codex_raw = fs::read_to_string(root.path().join(".codex/config.toml")).unwrap();
    assert!(codex_raw.contains("# keep comment"), "{codex_raw}");
    assert!(codex_raw.contains("[mcp_servers.animatix]"), "{codex_raw}");
}

#[test]
fn init_with_agent_claude_sets_up_template_both_skill_layouts_and_mcp_json() {
    let root = tempfile::tempdir().unwrap();
    let init = run(
        root.path(),
        &[
            "init",
            "claude-proj",
            "--template",
            "explainer",
            "--agent",
            "claude",
        ],
    );
    assert!(init.status.success(), "{init:?}");
    let stdout = String::from_utf8_lossy(&init.stdout);
    assert!(stdout.contains("Created explainer project"), "{stdout}");

    let proj = root.path().join("claude-proj");
    assert!(proj.join("main.amx").is_file());
    assert!(proj.join(".agents/skills/animatix-explainer/SKILL.md").is_file());
    assert!(proj.join(".claude/skills/animatix-scene/SKILL.md").is_file());
    assert!(proj.join(".mcp.json").is_file());

    let check = run(root.path(), &["check", "claude-proj/main.amx", "--format", "json"]);
    assert!(check.status.success(), "{check:?}");
}

#[test]
fn init_from_chinese_markdown_script_compiles_cleanly_and_blocks_overwrite() {
    let root = tempfile::tempdir().unwrap();
    let script = root.path().join("zh_talk.md");
    fs::write(
        &script,
        "# 开场介绍\n- 欢迎体验 [亮点] Animatix 动画引擎。\n\n# 核心架构\n一套代码同时输出视频与交互网页。\n",
    )
    .unwrap();

    let init = run(root.path(), &["init", "zh-proj", "--from", "zh_talk.md"]);
    assert!(init.status.success(), "{init:?}");

    let proj = root.path().join("zh-proj");
    assert!(proj.join("chapters/scene_01.json").is_file());
    assert!(proj.join("chapters/scene_02.json").is_file());
    let main_src = fs::read_to_string(proj.join("main.amx")).unwrap();
    assert!(main_src.contains("# Scene01"), "{main_src}");
    assert!(main_src.contains("play Scene02 [fade, 350ms]"), "{main_src}");
    assert!(main_src.contains("title: \"开场介绍\""), "{main_src}");

    let check = run(root.path(), &["check", "zh-proj", "--format", "json"]);
    assert!(check.status.success(), "{check:?}");
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["passed"], true, "{report}");

    // Second run on non-empty directory refuses to clobber existing project.
    let second = run(root.path(), &["init", "zh-proj", "--from", "zh_talk.md"]);
    assert!(!second.status.success(), "expected overwrite refusal");
}
