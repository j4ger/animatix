//! End-to-end onboarding UX tests: `animatix skills`, `animatix mcp --write`
//! (project portable vs `--pin-exe` vs `--global`), `animatix init --agent`,
//! self-contained `render -o dist/embed.html` bundling, and non-ASCII `init --from` safety.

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

    // Install with MCP config for VS Code and explicit `--agent vscode --agent windsurf`.
    let install_out = run(
        root.path(),
        &[
            "skills",
            "install",
            "--agent",
            "vscode",
            "--agent",
            "windsurf",
            "--with-mcp",
            "--client",
            "vscode",
        ],
    );
    assert!(install_out.status.success(), "{install_out:?}");
    assert!(root.path().join(".agents/skills/animatix-scene/SKILL.md").is_file());
    assert!(root.path().join(".vscode/mcp.json").is_file());

    let vscode_cfg: Value =
        serde_json::from_slice(&fs::read(root.path().join(".vscode/mcp.json")).unwrap()).unwrap();
    assert_eq!(vscode_cfg["servers"]["animatix"]["type"], "stdio");
    assert_eq!(vscode_cfg["servers"]["animatix"]["command"], "animatix");

    // `--pin-exe` writes the absolute binary path when explicitly requested.
    let pinned = run(root.path(), &["mcp", "--write", "--pin-exe", "--client", "cursor"]);
    assert!(pinned.status.success(), "{pinned:?}");
    let cursor_cfg: Value =
        serde_json::from_slice(&fs::read(root.path().join(".cursor/mcp.json")).unwrap()).unwrap();
    assert_ne!(cursor_cfg["mcpServers"]["animatix"]["command"], "animatix");

    // `--global` writes to HOME without `--workspace`.
    let fake_home = root.path().join("fake-home");
    fs::create_dir_all(&fake_home).unwrap();
    let global_write = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .current_dir(root.path())
        .env("HOME", &fake_home)
        .env("USERPROFILE", &fake_home)
        .env("XDG_CONFIG_HOME", fake_home.join(".config"))
        .args(["mcp", "--write", "--global", "--client", "windsurf"])
        .output()
        .expect("launch animatix mcp --write --global");
    assert!(global_write.status.success(), "{global_write:?}");
    let global_windsurf: Value = serde_json::from_slice(
        &fs::read(fake_home.join(".codeium/windsurf/mcp_config.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(global_windsurf["mcpServers"]["animatix"]["args"], serde_json::json!(["mcp"]));

    // Check succeeds after install.
    let post_check = run(root.path(), &["skills", "check", "--format", "json"]);
    assert!(post_check.status.success(), "{post_check:?}");
    let post_json: Value = serde_json::from_slice(&post_check.stdout).unwrap();
    assert_eq!(post_json["ok"], true);

    // Codex TOML --write merges cleanly alongside existing settings with portable command.
    fs::create_dir_all(root.path().join(".codex")).unwrap();
    fs::write(root.path().join(".codex/config.toml"), "# keep comment\nmodel = \"o3\"\n").unwrap();
    let codex_write = run(root.path(), &["mcp", "--write", "--client", "codex"]);
    assert!(codex_write.status.success(), "{codex_write:?}");
    let codex_raw = fs::read_to_string(root.path().join(".codex/config.toml")).unwrap();
    assert!(codex_raw.contains("# keep comment"), "{codex_raw}");
    assert!(codex_raw.contains("[mcp_servers.animatix]"), "{codex_raw}");
    assert!(codex_raw.contains("command = \"animatix\""), "{codex_raw}");
}

#[test]
fn render_html_into_dist_bundles_imported_modules_and_supports_runtime_url_alias() {
    let root = tempfile::tempdir().unwrap();
    let init = run(root.path(), &["init", "article-proj", "--template", "article"]);
    assert!(init.status.success(), "{init:?}");

    let proj = root.path().join("article-proj");
    let embed = run(
        &proj,
        &[
            "render",
            "scenes/fig1_example.amx",
            "--runtime-url",
            "/self-hosted/amx-player.js",
            "-o",
            "dist/embed.html",
        ],
    );
    assert!(embed.status.success(), "{embed:?}");

    let dist = proj.join("dist");
    assert!(dist.join("embed.html").is_file());
    assert!(dist.join("scenes/fig1_example.amx").is_file());
    assert!(dist.join("shared/theme.amx").is_file());

    let html = fs::read_to_string(dist.join("embed.html")).unwrap();
    assert!(html.contains("src=\"./scenes/fig1_example.amx\""), "{html}");
    assert!(html.contains("src=\"/self-hosted/amx-player.js\""), "{html}");
    assert!(!html.contains("id=\"amx-"), "{html}");

    // `--no-bundle` preserves direct parent-relative href without copying files.
    let unbundled = run(
        &proj,
        &[
            "render",
            "scenes/fig1_example.amx",
            "--no-bundle",
            "-o",
            "raw-out/embed.html",
        ],
    );
    assert!(unbundled.status.success(), "{unbundled:?}");
    assert!(!proj.join("raw-out/scenes/fig1_example.amx").exists());
    let raw_html = fs::read_to_string(proj.join("raw-out/embed.html")).unwrap();
    assert!(raw_html.contains("src=\"../scenes/fig1_example.amx\""), "{raw_html}");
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
    assert!(main_src.contains("transition: dip"), "{main_src}");
    assert!(main_src.contains("play Scene02"), "{main_src}");
    assert!(main_src.contains("title: \"开场介绍\""), "{main_src}");

    let check = run(root.path(), &["check", "zh-proj", "--format", "json"]);
    assert!(check.status.success(), "{check:?}");
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["passed"], true, "{report}");

    // Second run on non-empty directory refuses to clobber existing project.
    let second = run(root.path(), &["init", "zh-proj", "--from", "zh_talk.md"]);
    assert!(!second.status.success(), "expected overwrite refusal");
}
