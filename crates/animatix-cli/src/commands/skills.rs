//! `animatix skills` subcommand: zero-Node, version-locked installation and
//! health verification for Animatix's embedded AI Agent Skills.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::mcp::{McpClient, stdio as mcp_stdio};
use crate::diagnostics::OutputFormat;

const MANIFEST_FILENAME: &str = ".animatix-manifest.json";

#[derive(Clone, Copy)]
enum SkillFileSource {
    Bytes(&'static [u8]),
    DeliveryTemplate(&'static str),
}

impl SkillFileSource {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::DeliveryTemplate(stem) => animatix_render::delivery::template_bytes(stem)
                .unwrap_or_else(|| panic!("missing delivery template bytes for '{stem}'")),
        }
    }
}

struct EmbeddedSkillFile {
    rel_path: &'static str,
    source: SkillFileSource,
}

struct EmbeddedSkill {
    name: &'static str,
    version: &'static str,
    description: &'static str,
    files: &'static [EmbeddedSkillFile],
}

include!(concat!(env!("OUT_DIR"), "/embedded_skills.rs"));

/// Target agent skill directory layout.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillAgentTarget {
    /// Open `.agents/skills/` layout (Codex, Cursor, Gemini CLI, Antigravity, Windsurf).
    Agents,
    /// Claude Code `.claude/skills/` layout.
    Claude,
    /// Alias for `agents` (`.agents/skills/`).
    Cursor,
    /// Alias for `agents` (`.agents/skills/`).
    Codex,
    /// Alias for `agents` (`.agents/skills/`).
    Gemini,
    /// Alias for `agents` (`.agents/skills/`).
    Vscode,
    /// Alias for `agents` (`.agents/skills/`).
    Windsurf,
    /// Install into both `.agents/skills/` and `.claude/skills/`.
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkillDirLayout {
    Agents,
    Claude,
}

impl SkillDirLayout {
    pub const fn rel_dir(self) -> &'static str {
        match self {
            Self::Agents => ".agents/skills",
            Self::Claude => ".claude/skills",
        }
    }
}

/// CLI argument bundle for `animatix skills`.
#[derive(ClapArgs, Debug)]
pub struct SkillsArgs {
    #[command(subcommand)]
    pub command: SkillsCommand,
}

#[derive(Subcommand, Debug)]
pub enum SkillsCommand {
    /// Install or update embedded Animatix Agent Skills in a project or user home directory.
    Install {
        /// Target skill directory layout (`agents`, `claude`, `cursor`, `codex`, `gemini`, or `all`).
        /// Defaults to `.agents/skills/` (plus `.claude/skills/` automatically when `.claude/` is present).
        #[arg(long = "agent", short = 'a', value_enum)]
        agents: Vec<SkillAgentTarget>,

        /// Install into user-wide global directories (`~/.agents/skills` and/or `~/.claude/skills`).
        #[arg(long, short = 'g', conflicts_with = "dir")]
        global: bool,

        /// Project root directory (defaults to current working directory).
        #[arg(long, value_name = "DIR", default_value = ".")]
        dir: PathBuf,

        /// Overwrite locally modified or unmanaged skill files.
        #[arg(long)]
        force: bool,

        /// Also write or merge the project MCP server config for `--client`.
        #[arg(long)]
        with_mcp: bool,

        /// MCP client config format to write when `--with-mcp` is set.
        #[arg(long, value_enum, default_value_t = McpClient::Claude)]
        client: McpClient,
    },
    /// Verify that installed skills exist and match the current `animatix` CLI version.
    Check {
        /// Target skill directory layout (`agents`, `claude`, or `all`).
        #[arg(long = "agent", short = 'a', value_enum)]
        agents: Vec<SkillAgentTarget>,

        /// Check user-wide global directories instead of the project directory.
        #[arg(long, short = 'g', conflicts_with = "dir")]
        global: bool,

        /// Project root directory (defaults to current working directory).
        #[arg(long, value_name = "DIR", default_value = ".")]
        dir: PathBuf,

        /// Output format (`text` or `json`).
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },
    /// List embedded Animatix Agent Skills and their versions.
    List {
        /// Output format (`text` or `json`).
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct InstalledManifest {
    schema_version: u32,
    cli_version: String,
    skills: BTreeMap<String, InstalledSkillRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstalledSkillRecord {
    version: String,
    files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillStatus {
    Installed,
    Updated,
    UpToDate,
    Outdated,
    Modified,
    Missing,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillCheckEntry {
    pub layout: &'static str,
    pub skills_dir: String,
    pub skill: &'static str,
    pub embedded_version: &'static str,
    pub installed_version: Option<String>,
    pub status: SkillStatus,
    pub detail: Option<String>,
}

/// Entrypoint for `animatix skills`.
pub fn run(args: SkillsArgs, cli_version: &str) -> Result<(), String> {
    match args.command {
        SkillsCommand::List { format } => {
            run_list(format);
            Ok(())
        },
        SkillsCommand::Install {
            agents,
            global,
            dir,
            force,
            with_mcp,
            client,
        } => {
            let root = resolve_base_root(global, &dir)?;
            let layouts = resolve_layouts(&root, &agents, with_mcp.then_some(client));
            let outcomes = install_into_root(&root, &layouts, cli_version, force)?;
            for line in &outcomes {
                println!("{line}");
            }
            if with_mcp {
                let cfg_path = mcp_stdio::write_client_config_scoped(
                    &root,
                    client,
                    mcp_stdio::WriteConfigScope {
                        global,
                        pin_exe: false,
                        studio_only: false,
                        headless: false,
                        home_override: global.then_some(root.as_path()),
                    },
                )?;
                let scope_label = if global { "global " } else { "" };
                println!(
                    "Configured {scope_label}{} MCP server in {}",
                    client.label(),
                    cfg_path.display()
                );
            }
            Ok(())
        },
        SkillsCommand::Check {
            agents,
            global,
            dir,
            format,
        } => {
            let root = resolve_base_root(global, &dir)?;
            let layouts = resolve_check_layouts(&root, &agents);
            let entries = check_in_root(&root, &layouts);
            let all_ok = entries.iter().all(|e| e.status == SkillStatus::UpToDate);
            match format {
                OutputFormat::Text => {
                    for entry in &entries {
                        let tag = match entry.status {
                            SkillStatus::UpToDate => "OK      ",
                            SkillStatus::Outdated => "OUTDATED",
                            SkillStatus::Modified => "MODIFIED",
                            SkillStatus::Missing => "MISSING ",
                            SkillStatus::Installed | SkillStatus::Updated => "OK      ",
                        };
                        let ver_note = match &entry.installed_version {
                            Some(v) if v != entry.embedded_version => {
                                format!("installed v{v}, embedded v{}", entry.embedded_version)
                            },
                            Some(v) => format!("v{v}"),
                            None => format!("expected v{}", entry.embedded_version),
                        };
                        if let Some(detail) = &entry.detail {
                            println!(
                                "{tag} {} ({ver_note}) in {} — {detail}",
                                entry.skill, entry.skills_dir
                            );
                        } else {
                            println!("{tag} {} ({ver_note}) in {}", entry.skill, entry.skills_dir);
                        }
                    }
                    if !all_ok {
                        let fix_flag = if global { " --global" } else { "" };
                        println!(
                            "Tip: run 'animatix skills install{fix_flag}' (add --force to overwrite local edits)."
                        );
                    }
                },
                OutputFormat::Json => {
                    let payload = serde_json::json!({
                        "schema_version": 1,
                        "ok": all_ok,
                        "global": global,
                        "root": root.display().to_string(),
                        "skills": entries,
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into())
                    );
                },
            }
            if all_ok {
                Ok(())
            } else {
                Err("one or more Agent Skills are missing, outdated, or locally modified".into())
            }
        },
    }
}

/// Shared helper invoked by `animatix init --skills` / `--agent`.
pub fn install_for_init(
    project_dir: &Path,
    mcp_client: Option<McpClient>,
    install_all_layouts: bool,
    cli_version: &str,
) -> Result<Vec<PathBuf>, String> {
    let mut layouts = vec![SkillDirLayout::Agents];
    if install_all_layouts
        || mcp_client == Some(McpClient::Claude)
        || project_dir.join(".claude").is_dir()
    {
        layouts.push(SkillDirLayout::Claude);
    }
    layouts.sort();
    layouts.dedup();
    install_into_root(project_dir, &layouts, cli_version, false)?;
    Ok(layouts.into_iter().map(|l| project_dir.join(l.rel_dir())).collect())
}

fn run_list(format: OutputFormat) {
    match format {
        OutputFormat::Text => {
            for skill in EMBEDDED_SKILLS {
                println!(
                    "{:<20} v{:<8} ({:>2} files) — {}",
                    skill.name,
                    skill.version,
                    skill.files.len(),
                    skill.description
                );
            }
        },
        OutputFormat::Json => {
            let items: Vec<_> = EMBEDDED_SKILLS
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "name": s.name,
                        "version": s.version,
                        "file_count": s.files.len(),
                        "description": s.description,
                    })
                })
                .collect();
            let payload = serde_json::json!({
                "schema_version": 1,
                "skills": items,
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into()));
        },
    }
}

fn resolve_base_root(global: bool, dir: &Path) -> Result<PathBuf, String> {
    if global {
        animatix_core::paths::home_dir().ok_or_else(|| {
            "could not determine user home directory (HOME / USERPROFILE is unset)".to_string()
        })
    } else {
        Ok(dir.to_path_buf())
    }
}

fn resolve_layouts(
    root: &Path,
    explicit: &[SkillAgentTarget],
    mcp_client: Option<McpClient>,
) -> Vec<SkillDirLayout> {
    let mut layouts = Vec::new();
    if explicit.is_empty() {
        layouts.push(SkillDirLayout::Agents);
        if mcp_client == Some(McpClient::Claude)
            || root.join(".claude").is_dir()
            || root.join(".mcp.json").is_file()
        {
            layouts.push(SkillDirLayout::Claude);
        }
    } else {
        for target in explicit {
            match target {
                SkillAgentTarget::Agents
                | SkillAgentTarget::Cursor
                | SkillAgentTarget::Codex
                | SkillAgentTarget::Gemini
                | SkillAgentTarget::Vscode
                | SkillAgentTarget::Windsurf => layouts.push(SkillDirLayout::Agents),
                SkillAgentTarget::Claude => layouts.push(SkillDirLayout::Claude),
                SkillAgentTarget::All => {
                    layouts.push(SkillDirLayout::Agents);
                    layouts.push(SkillDirLayout::Claude);
                },
            }
        }
    }
    layouts.sort();
    layouts.dedup();
    layouts
}

fn resolve_check_layouts(root: &Path, explicit: &[SkillAgentTarget]) -> Vec<SkillDirLayout> {
    if !explicit.is_empty() {
        return resolve_layouts(root, explicit, None);
    }
    let mut layouts = Vec::new();
    if root.join(SkillDirLayout::Agents.rel_dir()).is_dir() {
        layouts.push(SkillDirLayout::Agents);
    }
    if root.join(SkillDirLayout::Claude.rel_dir()).is_dir() {
        layouts.push(SkillDirLayout::Claude);
    }
    if layouts.is_empty() {
        layouts.push(SkillDirLayout::Agents);
    }
    layouts
}

fn install_into_root(
    root: &Path,
    layouts: &[SkillDirLayout],
    cli_version: &str,
    force: bool,
) -> Result<Vec<String>, String> {
    let mut summary = Vec::new();
    for &layout in layouts {
        let skills_dir = root.join(layout.rel_dir());
        fs::create_dir_all(&skills_dir)
            .map_err(|e| format!("failed to create {}: {e}", skills_dir.display()))?;
        let manifest_path = skills_dir.join(MANIFEST_FILENAME);
        let mut manifest = read_manifest(&manifest_path);

        // Pre-flight conflict check across all skills before writing anything in this dir.
        if !force {
            for skill in EMBEDDED_SKILLS {
                let target_dir = skills_dir.join(skill.name);
                if !target_dir.exists() {
                    continue;
                }
                if let Some(conflict) =
                    detect_conflict(&target_dir, skill, manifest.skills.get(skill.name))
                {
                    return Err(format!(
                        "refusing to overwrite {} in {}: {conflict} (pass --force to overwrite)",
                        skill.name,
                        skills_dir.display()
                    ));
                }
            }
        }

        let mut installed_cnt = 0usize;
        let mut updated_cnt = 0usize;
        let mut unchanged_cnt = 0usize;

        for skill in EMBEDDED_SKILLS {
            let target_dir = skills_dir.join(skill.name);
            let existed = target_dir.is_dir();
            let prev_record = manifest.skills.get(skill.name).cloned();

            let mut expected_hashes = BTreeMap::new();
            let mut already_identical = existed;
            for file in skill.files {
                let bytes = file.source.bytes();
                let hash = sha256_hex(bytes);
                let dest = target_dir.join(file.rel_path);
                if already_identical {
                    match fs::read(&dest) {
                        Ok(disk) if sha256_hex(&disk) == hash => {},
                        _ => already_identical = false,
                    }
                }
                expected_hashes.insert(file.rel_path.to_string(), hash);
            }

            if already_identical
                && let Some(prev) = &prev_record
                && prev.files.keys().any(|old_rel| !expected_hashes.contains_key(old_rel))
            {
                already_identical = false;
            }

            if already_identical {
                unchanged_cnt += 1;
            } else {
                for file in skill.files {
                    let dest = target_dir.join(file.rel_path);
                    write_file_atomic(&dest, file.source.bytes())?;
                }
                // Clean up obsolete files tracked in an older Animatix manifest.
                if let Some(prev) = &prev_record {
                    for old_rel in prev.files.keys() {
                        if !expected_hashes.contains_key(old_rel) {
                            let _ = fs::remove_file(target_dir.join(old_rel));
                        }
                    }
                }
                if existed {
                    updated_cnt += 1;
                } else {
                    installed_cnt += 1;
                }
            }

            manifest.skills.insert(
                skill.name.to_string(),
                InstalledSkillRecord {
                    version: skill.version.to_string(),
                    files: expected_hashes,
                },
            );
        }

        manifest.schema_version = 1;
        manifest.cli_version = cli_version.to_string();
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| format!("failed to serialize skill manifest: {e}"))?;
        write_file_atomic(&manifest_path, &manifest_bytes)?;

        summary.push(format!(
            "Skills in {}: {} installed, {} updated, {} up-to-date",
            skills_dir.display(),
            installed_cnt,
            updated_cnt,
            unchanged_cnt
        ));
    }
    Ok(summary)
}

fn check_in_root(root: &Path, layouts: &[SkillDirLayout]) -> Vec<SkillCheckEntry> {
    let mut entries = Vec::new();
    for &layout in layouts {
        let skills_dir = root.join(layout.rel_dir());
        let manifest = read_manifest(&skills_dir.join(MANIFEST_FILENAME));
        let dir_display = skills_dir.display().to_string();

        for skill in EMBEDDED_SKILLS {
            let target_dir = skills_dir.join(skill.name);
            let skill_md_path = target_dir.join("SKILL.md");
            if !skill_md_path.is_file() {
                entries.push(SkillCheckEntry {
                    layout: layout.rel_dir(),
                    skills_dir: dir_display.clone(),
                    skill: skill.name,
                    embedded_version: skill.version,
                    installed_version: None,
                    status: SkillStatus::Missing,
                    detail: Some("SKILL.md not found".into()),
                });
                continue;
            }

            let installed_version = fs::read_to_string(&skill_md_path)
                .ok()
                .and_then(|raw| extract_version_from_frontmatter(&raw));

            let mut mismatch_file = None;
            for file in skill.files {
                let expected = sha256_hex(file.source.bytes());
                match fs::read(target_dir.join(file.rel_path)) {
                    Ok(disk) if sha256_hex(&disk) == expected => {},
                    Ok(_) => {
                        mismatch_file = Some(format!("{} differs", file.rel_path));
                        break;
                    },
                    Err(_) => {
                        mismatch_file = Some(format!("{} missing", file.rel_path));
                        break;
                    },
                }
            }

            let Some(diff_note) = mismatch_file else {
                entries.push(SkillCheckEntry {
                    layout: layout.rel_dir(),
                    skills_dir: dir_display.clone(),
                    skill: skill.name,
                    embedded_version: skill.version,
                    installed_version: installed_version
                        .or_else(|| Some(skill.version.to_string())),
                    status: SkillStatus::UpToDate,
                    detail: None,
                });
                continue;
            };

            let prev = manifest.skills.get(skill.name);
            let is_clean_older_manifest = prev.is_some_and(|rec| {
                rec.files.iter().all(|(rel, old_hash)| {
                    fs::read(target_dir.join(rel))
                        .ok()
                        .is_some_and(|disk| sha256_hex(&disk) == *old_hash)
                })
            });

            let status = if is_clean_older_manifest
                || installed_version
                    .as_deref()
                    .is_some_and(|v| v != skill.version && prev.is_none())
            {
                SkillStatus::Outdated
            } else {
                SkillStatus::Modified
            };

            entries.push(SkillCheckEntry {
                layout: layout.rel_dir(),
                skills_dir: dir_display.clone(),
                skill: skill.name,
                embedded_version: skill.version,
                installed_version,
                status,
                detail: Some(diff_note),
            });
        }
    }
    entries
}

fn detect_conflict(
    target_dir: &Path,
    skill: &EmbeddedSkill,
    prev_record: Option<&InstalledSkillRecord>,
) -> Option<String> {
    // Allow seamless overwrite if every file on disk already matches current embedded bytes.
    let mut all_match_current = true;
    for file in skill.files {
        let dest = target_dir.join(file.rel_path);
        match fs::read(&dest) {
            Ok(disk) if sha256_hex(&disk) == sha256_hex(file.source.bytes()) => {},
            _ => {
                all_match_current = false;
                break;
            },
        }
    }
    if all_match_current {
        return None;
    }

    let Some(prev) = prev_record else {
        return Some(
            "existing unmanaged skill directory (not installed by `animatix skills`)".into(),
        );
    };

    for (rel, recorded_hash) in &prev.files {
        let path = target_dir.join(rel);
        if let Ok(disk) = fs::read(&path) {
            let disk_hash = sha256_hex(&disk);
            let matches_embedded = skill
                .files
                .iter()
                .find(|f| f.rel_path == rel)
                .is_some_and(|f| sha256_hex(f.source.bytes()) == disk_hash);
            if &disk_hash != recorded_hash && !matches_embedded {
                return Some(format!("local modifications detected in '{rel}'"));
            }
        }
    }
    None
}

fn read_manifest(path: &Path) -> InstalledManifest {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write_file_atomic(dest: &Path, contents: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }
    let file_name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("skill.tmp");
    let staged = dest.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&staged, contents)
        .map_err(|e| format!("failed to write {}: {e}", staged.display()))?;
    if let Err(err) = fs::rename(&staged, dest) {
        if cfg!(windows) && dest.exists() {
            let _ = fs::remove_file(dest);
            if fs::rename(&staged, dest).is_ok() {
                return Ok(());
            }
        }
        let _ = fs::remove_file(&staged);
        return Err(format!("failed to move {} into {}: {err}", staged.display(), dest.display()));
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn extract_version_from_frontmatter(markdown: &str) -> Option<String> {
    let trimmed = markdown.trim_start_matches('\u{feff}');
    let after_open = trimmed.strip_prefix("---\n").or_else(|| trimmed.strip_prefix("---\r\n"))?;
    let end = after_open
        .find("\n---\n")
        .or_else(|| after_open.find("\r\n---\r\n"))
        .unwrap_or(after_open.len());
    let mut in_metadata = false;
    for raw_line in after_open[..end].lines() {
        let line = raw_line.trim_end();
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if !indented {
            in_metadata = line.trim() == "metadata:";
        } else if in_metadata && let Some(rest) = line.trim_start().strip_prefix("version:") {
            let val = rest.trim().trim_matches('"').trim_matches('\'');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_skills_catalog_contains_all_three_skills_and_resolves_templates() {
        let names: Vec<&str> = EMBEDDED_SKILLS.iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["animatix-component", "animatix-explainer", "animatix-scene"]);
        for skill in EMBEDDED_SKILLS {
            assert!(!skill.version.is_empty(), "{} missing version", skill.name);
            assert!(!skill.description.is_empty(), "{} missing description", skill.name);
            for file in skill.files {
                assert!(!file.source.bytes().is_empty(), "{}/{} empty", skill.name, file.rel_path);
            }
        }
    }

    #[test]
    fn install_check_upgrade_and_conflict_guard_work_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let layouts = vec![SkillDirLayout::Agents, SkillDirLayout::Claude];

        install_into_root(dir.path(), &layouts, "0.1.0-test", false).unwrap();
        let checks = check_in_root(dir.path(), &layouts);
        assert_eq!(checks.len(), 6);
        assert!(checks.iter().all(|c| c.status == SkillStatus::UpToDate));

        // Simulate a clean older manifest version -> should upgrade without --force.
        let scene_md = dir.path().join(".agents/skills/animatix-scene/SKILL.md");
        let old_content = b"---\nname: animatix-scene\nmetadata:\n  version: \"0.1.0\"\n---\nold\n";
        fs::write(&scene_md, old_content).unwrap();
        let manifest_path = dir.path().join(".agents/skills").join(MANIFEST_FILENAME);
        let mut manifest = read_manifest(&manifest_path);
        manifest
            .skills
            .get_mut("animatix-scene")
            .unwrap()
            .files
            .insert("SKILL.md".into(), sha256_hex(old_content));
        fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();

        let outdated_checks = check_in_root(dir.path(), &[SkillDirLayout::Agents]);
        let scene_entry = outdated_checks.iter().find(|c| c.skill == "animatix-scene").unwrap();
        assert_eq!(scene_entry.status, SkillStatus::Outdated);

        // Clean upgrade succeeds without --force.
        install_into_root(dir.path(), &[SkillDirLayout::Agents], "0.1.0-test", false).unwrap();
        assert!(
            check_in_root(dir.path(), &[SkillDirLayout::Agents])
                .iter()
                .all(|c| c.status == SkillStatus::UpToDate)
        );

        // User local modification is protected unless --force is passed.
        fs::write(&scene_md, b"user customized instructions").unwrap();
        let err = install_into_root(dir.path(), &[SkillDirLayout::Agents], "0.1.0-test", false)
            .unwrap_err();
        assert!(err.contains("local modifications detected"), "{err}");

        install_into_root(dir.path(), &[SkillDirLayout::Agents], "0.1.0-test", true).unwrap();
        assert!(
            check_in_root(dir.path(), &[SkillDirLayout::Agents])
                .iter()
                .all(|c| c.status == SkillStatus::UpToDate)
        );
    }
}
