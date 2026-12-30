//! Markdown script scaffolding (`animatix init --from <script.md>`):
//! parses a Markdown storyboard script (`# SceneName` headings + spoken lines
//! with optional `[marker]` word anchors) and generates `chapters/<scene>.json`
//! manifests, initial placeholder `chapters/<scene>.speech.json` transcripts
//! (replaced atomically by `animatix narration build`), plus a multi-scene
//! `main.amx` skeleton wired with `Audio` and `#voice@marker` cues.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ScaffoldSentence {
    pub id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<ScaffoldMarker>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScaffoldMarker {
    pub name: String,
    pub word: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScaffoldScene {
    /// Human-facing heading text used for on-canvas titles.
    pub name: String,
    /// Valid, unique ASCII `.amx` scene identifier (`# <ident>`, `play <ident>`).
    pub ident: String,
    /// Unique lowercase ASCII file stem (`chapters/<slug>.json`).
    pub slug: String,
    pub sentences: Vec<ScaffoldSentence>,
}

#[derive(Debug, Clone, Serialize)]
struct ChapterManifestOut<'a> {
    chapter: &'a str,
    sentences: &'a [ScaffoldSentence],
}

#[derive(Debug, Serialize)]
struct StubSpeechTranscript<'a> {
    duration: f64,
    markers: BTreeMap<String, f64>,
    segments: Vec<StubSpeechSegment<'a>>,
}

#[derive(Debug, Serialize)]
struct StubSpeechSegment<'a> {
    id: usize,
    start: f64,
    end: f64,
    text: &'a str,
    words: Vec<()>,
}

const STARTER_ANIMATIX_TOML: &str = "# Project configuration for Animatix.\n# Uncomment [narration] below to configure TTS before running `animatix narration build`.\n#\n# [narration]\n# provider = \"openai\"\n# voice = \"alloy\"\n";

const RESERVED_AMX_KEYWORDS: &[&str] = &[
    "always",
    "as",
    "auto",
    "config",
    "component",
    "else",
    "evolve",
    "false",
    "fn",
    "for",
    "if",
    "import",
    "in",
    "let",
    "on",
    "play",
    "pose",
    "pub",
    "return",
    "stagger",
    "true",
];

/// Generate `chapters/<scene>.json` manifests, initial estimated
/// `chapters/<scene>.speech.json` sidecars, and `main.amx` inside `output_dir`,
/// optionally setting the initial `theme` and `appearance` in the root `config` block.
///
/// Refuses to overwrite existing `.amx` files or `chapters/*.json` manifests and
/// rolls back newly created files if any write fails.
pub fn scaffold_project(
    script_path: &Path,
    output_dir: &Path,
    theme: Option<&str>,
    appearance: Option<&str>,
) -> Result<usize, String> {
    if let Some(app) = appearance
        && !matches!(app, "dark" | "light" | "auto")
    {
        return Err(format!("invalid appearance '{app}': expected one of dark, light, auto"));
    }

    let raw = fs::read_to_string(script_path)
        .map_err(|e| format!("cannot read {}: {e}", script_path.display()))?;
    let scenes = parse_script(&raw);
    if scenes.is_empty() {
        return Err(format!("no `# SceneName` sections found in {}", script_path.display()));
    }

    ensure_safe_target_dir(output_dir, script_path)?;

    let created_root = !output_dir.exists();
    if created_root {
        fs::create_dir_all(output_dir)
            .map_err(|e| format!("cannot create {}: {e}", output_dir.display()))?;
    }
    let chapters_dir = output_dir.join("chapters");
    let created_chapters = !chapters_dir.exists();
    if created_chapters {
        fs::create_dir_all(&chapters_dir).map_err(|e| {
            if created_root {
                let _ = fs::remove_dir(output_dir);
            }
            format!("cannot create {}: {e}", chapters_dir.display())
        })?;
    }

    let mut created_files: Vec<PathBuf> = Vec::with_capacity(scenes.len() * 2 + 1);
    let write_res = (|| -> Result<(), String> {
        for scene in &scenes {
            let manifest_path = chapters_dir.join(format!("{}.json", scene.slug));
            let manifest = ChapterManifestOut {
                chapter: &scene.slug,
                sentences: &scene.sentences,
            };
            let json = serde_json::to_string_pretty(&manifest)
                .map_err(|e| format!("failed to encode manifest for '{}': {e}", scene.name))?;
            write_new_file(&manifest_path, format!("{json}\n").as_bytes(), &mut created_files)?;

            let stub_path = chapters_dir.join(format!("{}.speech.json", scene.slug));
            let stub = build_stub_transcript(scene);
            let stub_json = serde_json::to_string_pretty(&stub).map_err(|e| {
                format!("failed to encode stub transcript for '{}': {e}", scene.name)
            })?;
            write_new_file(&stub_path, format!("{stub_json}\n").as_bytes(), &mut created_files)?;
        }

        let main_amx = render_main_amx(&scenes, theme, appearance);
        let main_path = output_dir.join("main.amx");
        write_new_file(&main_path, main_amx.as_bytes(), &mut created_files)?;

        let config_path = output_dir.join("animatix.toml");
        write_new_file(&config_path, STARTER_ANIMATIX_TOML.as_bytes(), &mut created_files)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        for file in created_files {
            let _ = fs::remove_file(file);
        }
        if created_chapters {
            let _ = fs::remove_dir(&chapters_dir);
        }
        if created_root {
            let _ = fs::remove_dir(output_dir);
        }
        return Err(err);
    }

    Ok(scenes.len())
}

fn build_stub_transcript(scene: &ScaffoldScene) -> StubSpeechTranscript<'_> {
    let duration = (scene.sentences.len() as f64 * 3.0).max(3.0);
    let mut markers = BTreeMap::new();
    let mut segments = Vec::with_capacity(scene.sentences.len());

    for (i, sentence) in scene.sentences.iter().enumerate() {
        let slot_start = i as f64 * 3.0;
        let start = round3(slot_start + 0.1);
        let end = round3(slot_start + 2.8);
        let m_count = sentence.markers.len();
        for (m_idx, marker) in sentence.markers.iter().enumerate() {
            let frac = (m_idx + 1) as f64 / (m_count + 1) as f64;
            let t = round3(start + frac * (end - start));
            markers.entry(marker.name.clone()).or_insert(t);
        }
        segments.push(StubSpeechSegment {
            id: i,
            start,
            end,
            text: &sentence.text,
            words: Vec::new(),
        });
    }

    StubSpeechTranscript {
        duration,
        markers,
        segments,
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn ensure_safe_target_dir(output_dir: &Path, script_path: &Path) -> Result<(), String> {
    if !output_dir.exists() {
        return Ok(());
    }
    let script_canon = script_path.canonicalize().ok();
    let entries = fs::read_dir(output_dir)
        .map_err(|e| format!("cannot inspect {}: {e}", output_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot inspect {}: {e}", output_dir.display()))?;
        let path = entry.path();
        if let Some(sc) = &script_canon
            && path.canonicalize().ok().as_ref() == Some(sc)
        {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == ".git"
            || name_str == ".gitignore"
            || name_str == ".agents"
            || name_str == ".claude"
        {
            continue;
        }
        return Err(format!(
            "refusing to overwrite non-empty directory '{}' (found '{}'); choose a new or empty project directory",
            output_dir.display(),
            name_str
        ));
    }
    Ok(())
}

fn write_new_file(path: &Path, bytes: &[u8], tracker: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!("refusing to overwrite existing file '{}'", path.display())
        } else {
            format!("cannot create {}: {e}", path.display())
        }
    })?;
    tracker.push(path.to_path_buf());
    file.write_all(bytes)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Parse `# SceneName` headings and spoken lines (paragraphs or `- `/`* ` bullets)
/// containing optional `[marker]` word anchors.
pub fn parse_script(markdown: &str) -> Vec<ScaffoldScene> {
    let mut raw_scenes: Vec<(String, Vec<ScaffoldSentence>)> = Vec::new();
    let mut current: Option<(String, Vec<ScaffoldSentence>)> = None;

    for raw_line in markdown.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(heading) = line.strip_prefix("# ") {
            if let Some(scene) = current.take() {
                raw_scenes.push(scene);
            }
            current = Some((heading.trim().to_string(), Vec::new()));
            continue;
        }
        if line.starts_with("<!--") || line.starts_with("##") {
            continue;
        }
        let spoken = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line)
            .trim();
        if spoken.is_empty() {
            continue;
        }
        let Some((_, sentences)) = current.as_mut() else {
            continue;
        };
        let (clean_text, markers) = extract_markers(spoken);
        let id = format!("s{:02}", sentences.len() + 1);
        sentences.push(ScaffoldSentence {
            id,
            text: clean_text,
            markers,
        });
    }
    if let Some(scene) = current {
        raw_scenes.push(scene);
    }

    let mut used_idents_lower = HashSet::new();
    let mut used_slugs = HashSet::new();
    let mut scenes = Vec::with_capacity(raw_scenes.len());

    for (idx, (name, sentences)) in raw_scenes.into_iter().enumerate() {
        let (base_ident, base_slug) = derive_ident_and_slug(&name, idx + 1);
        let (ident, slug) =
            deduplicate_pair(&base_ident, &base_slug, &mut used_idents_lower, &mut used_slugs);
        scenes.push(ScaffoldScene {
            name,
            ident,
            slug,
            sentences,
        });
    }

    scenes
}

fn derive_ident_and_slug(name: &str, ordinal: usize) -> (String, String) {
    let raw_slug = slugify_ascii(name);
    if raw_slug.is_empty() {
        return (format!("Scene{ordinal:02}"), format!("scene_{ordinal:02}"));
    }

    let raw_ident = ident_preserving_case(name);
    let starts_digit = raw_ident.as_bytes().first().is_some_and(u8::is_ascii_digit);
    let is_keyword = RESERVED_AMX_KEYWORDS.iter().any(|kw| kw.eq_ignore_ascii_case(&raw_ident));

    let ident = if starts_digit {
        format!("S_{raw_ident}")
    } else if is_keyword {
        format!("Scene_{raw_ident}")
    } else {
        raw_ident
    };

    let slug = if raw_slug.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        format!("s_{raw_slug}")
    } else {
        raw_slug
    };

    (ident, slug)
}

fn deduplicate_pair(
    base_ident: &str,
    base_slug: &str,
    used_idents_lower: &mut HashSet<String>,
    used_slugs: &mut HashSet<String>,
) -> (String, String) {
    if !used_idents_lower.contains(&base_ident.to_ascii_lowercase())
        && !used_slugs.contains(base_slug)
    {
        used_idents_lower.insert(base_ident.to_ascii_lowercase());
        used_slugs.insert(base_slug.to_string());
        return (base_ident.to_string(), base_slug.to_string());
    }

    let mut n = 2usize;
    loop {
        let cand_ident = format!("{base_ident}_{n}");
        let cand_slug = format!("{base_slug}_{n}");
        if !used_idents_lower.contains(&cand_ident.to_ascii_lowercase())
            && !used_slugs.contains(&cand_slug)
        {
            used_idents_lower.insert(cand_ident.to_ascii_lowercase());
            used_slugs.insert(cand_slug.clone());
            return (cand_ident, cand_slug);
        }
        n += 1;
    }
}

/// Extract inline `[marker]` anchors attached to the word immediately following each marker.
fn extract_markers(input: &str) -> (String, Vec<ScaffoldMarker>) {
    let mut clean = String::with_capacity(input.len());
    let mut markers = Vec::new();
    let mut rest = input;

    while let Some(open) = rest.find('[') {
        clean.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find(']') else {
            clean.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let marker_raw = after_open[..close].trim();
        let marker_name = sanitize_marker_ident(marker_raw, markers.len() + 1);
        let after_close = &after_open[close + 1..];
        if !marker_raw.is_empty() {
            let next_word = after_close
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
                .to_string();
            markers.push(ScaffoldMarker {
                name: marker_name,
                word: next_word,
            });
        }
        rest = after_close;
    }
    clean.push_str(rest);
    let normalized = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    (normalized, markers)
}

fn sanitize_marker_ident(raw: &str, ordinal: usize) -> String {
    let slug = slugify_ascii(raw);
    if slug.is_empty() {
        format!("cue_{ordinal:02}")
    } else if slug.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        format!("m_{slug}")
    } else {
        slug
    }
}

fn render_main_amx(
    scenes: &[ScaffoldScene],
    theme: Option<&str>,
    appearance: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str("import \"std/layout\"\n\n");

    let resolved_theme = theme.unwrap_or("chalk");
    let mut config_fields = vec![format!("theme: \"{}\"", escape_amx_string(resolved_theme))];
    if let Some(app) = appearance {
        config_fields.push(format!("appearance: {app}"));
    }
    config_fields.push("canvas: (1280, 720)".to_string());
    config_fields.push("transition: dip".to_string());
    config_fields.push("transition_duration: 400ms".to_string());
    out.push_str(&format!("config {{ {} }}\n\n", config_fields.join(", ")));

    for (idx, scene) in scenes.iter().enumerate() {
        let est_duration = (scene.sentences.len() as f64 * 3.0).max(3.0);
        out.push_str(&format!("# {}\n", scene.ident));
        out.push_str(&format!("config {{ duration: {est_duration:.1} }}\n"));
        out.push_str("#0s\n");
        out.push_str(&format!(
            "  voice: Audio, source: \"chapters/{}.wav\", transcript: \"chapters/{}.speech.json\"\n",
            scene.slug, scene.slug
        ));
        out.push_str(&format!(
            "  frame_{}: Frame, eyebrow: \"CHAPTER {}\", title: \"{}\" {{\n",
            scene.slug,
            idx + 1,
            escape_amx_string(&scene.name)
        ));
        out.push_str("    @main {\n");
        out.push_str("      // TODO: replace or pair with visual/diagram actor(s) in @main\n");
        out.push_str(&format!(
            "      note_{}: Text(\"{}\"), role: roles::body, text_max_width: safe_width() * 0.85\n",
            scene.slug,
            escape_amx_string(
                scene.sentences.first().map(|s| s.text.as_str()).unwrap_or(&scene.name)
            )
        ));
        out.push_str("    }\n");
        out.push_str("    @footer {\n");
        out.push_str(&format!(
            "      subs_{}: Captions, source: \"voice\", text_max_width: safe_width(), max_lines: 2\n",
            scene.slug
        ));
        out.push_str("    }\n");
        out.push_str("  }\n");

        for sentence in &scene.sentences {
            for marker in &sentence.markers {
                out.push_str(&format!("#voice@{}\n", marker.name));
                out.push_str(&format!(
                    "  // TODO: animate beat for '{}' (word: '{}')\n",
                    marker.name, marker.word
                ));
            }
        }

        if let Some(next) = scenes.get(idx + 1) {
            out.push_str(&format!("#{est_duration:.1}s\nplay {}\n", next.ident));
        }
        out.push('\n');
    }
    out
}

fn slugify_ascii(name: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    out.trim_end_matches('_').to_string()
}

fn ident_preserving_case(name: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
            prev_underscore = ch == '_';
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    out.trim_matches('_').to_string()
}

fn escape_amx_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_bullets_and_markers() {
        let md = r#"
# Intro
- Welcome to [launch] Animatix.
- Fast [render] pipelines.

# Outro
Thanks for watching.
"#;
        let scenes = parse_script(md);
        assert_eq!(scenes.len(), 2);
        assert_eq!(scenes[0].ident, "Intro");
        assert_eq!(scenes[0].slug, "intro");
        assert_eq!(scenes[0].sentences.len(), 2);
        assert_eq!(scenes[0].sentences[0].text, "Welcome to Animatix.");
        assert_eq!(scenes[0].sentences[0].markers[0].name, "launch");
        assert_eq!(scenes[0].sentences[0].markers[0].word, "Animatix");
        let amx = render_main_amx(&scenes, Some("paper"), Some("light"));
        assert!(amx.contains(
            "config { theme: \"paper\", appearance: light, canvas: (1280, 720), transition: dip, transition_duration: 400ms }"
        ));
        assert!(amx.contains("voice: Audio, source: \"chapters/intro.wav\""));
        assert!(amx.contains("subs_intro: Captions, source: \"voice\""));
        assert!(amx.contains("#voice@launch"));
        assert!(amx.contains("play Outro\n"));
        assert!(!amx.contains("[fade, 350ms]"));
    }

    #[test]
    fn chinese_digit_and_duplicate_headings_produce_valid_unique_ascii_idents() {
        let md = r#"
# 开场介绍
欢迎使用 [开场] Animatix。

# 核心架构
高性能渲染管线。

# 1. Deep Dive
First dive.

# 1-Deep-Dive
Second dive with colliding slug.
"#;
        let scenes = parse_script(md);
        assert_eq!(scenes.len(), 4);
        assert_eq!(scenes[0].ident, "Scene01");
        assert_eq!(scenes[0].slug, "scene_01");
        assert_eq!(scenes[0].name, "开场介绍");
        assert_eq!(scenes[1].ident, "Scene02");
        assert_eq!(scenes[1].slug, "scene_02");
        assert_eq!(scenes[2].ident, "S_1_Deep_Dive");
        assert_eq!(scenes[2].slug, "s_1_deep_dive");
        assert_eq!(scenes[3].ident, "S_1_Deep_Dive_2");
        assert_eq!(scenes[3].slug, "s_1_deep_dive_2");

        let amx = render_main_amx(&scenes, None, None);
        assert!(amx.contains("# Scene01\n"), "{amx}");
        assert!(amx.contains("title: \"开场介绍\""), "{amx}");
        assert!(amx.contains("play Scene02\n"), "{amx}");
        assert!(amx.contains("play S_1_Deep_Dive\n"), "{amx}");
        assert!(amx.contains("play S_1_Deep_Dive_2\n"), "{amx}");
    }

    #[test]
    fn scaffold_project_refuses_non_empty_directory_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("talk.md");
        fs::write(&script, "# Intro\nHello [start] world.\n").unwrap();

        let target = dir.path().join("proj");
        scaffold_project(&script, &target, None, None).expect("first scaffold succeeds");
        assert!(target.join("chapters/intro.speech.json").is_file());
        let err = scaffold_project(&script, &target, None, None).unwrap_err();
        assert!(err.contains("refusing to overwrite"), "{err}");
    }
}
