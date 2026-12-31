//! Asset inventory (`Image`, `Svg`, `Video`, `Audio`) and explicit Media Import workflow.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use crate::app::commands::{ActionQueue, Command};
use crate::app::document::DocumentSession;
use crate::app::document::version::SourceEpoch;
use crate::app::i18n::{current_language, render, text, with_arg};
use crate::editor::EditorBuffer;
use crate::editor::source_patch::SourcePatch;

const LAST_IMPORTED_MEDIA_ID: &str = "sidebar_last_imported_media";
const LAST_IMPORT_ERROR_ID: &str = "sidebar_last_media_import_error";

/// Staged media asset copied into `<project_dir>/assets/` awaiting clipboard copy
/// or explicit user-confirmed insertion via [`SourcePatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImportedMediaDraft {
    pub relative_asset_path: String,
    pub snippet: String,
}

pub(super) fn assets_content_ui(
    document: &DocumentSession,
    source_editor: Option<(&EditorBuffer, SourceEpoch)>,
    commands: &mut ActionQueue,
    ui: &mut egui::Ui,
) {
    let timelines = document.timeline.iter().chain(
        document
            .composition
            .iter()
            .flat_map(|composition| composition.scenes.values().map(|scene| &scene.timeline)),
    );
    let mut assets: BTreeSet<(String, &'static str)> = BTreeSet::new();
    for timeline in timelines {
        let cache = timeline.asset_cache();
        let referenced: HashSet<_> = cache.asset_usage().map(|(path, _)| path.as_str()).collect();
        for (path, _) in cache.images() {
            if referenced.contains(path.as_str()) {
                assets.insert((path.clone(), "gui-assets-image"));
            }
        }
        for (path, _) in cache.svg_paths() {
            if referenced.contains(path.as_str()) {
                assets.insert((path.clone(), "gui-project-asset-svg"));
            }
        }
        for (_, clip) in timeline.video_clips_iter() {
            assets.insert((clip.source, "gui-assets-video"));
        }
        for seg in timeline.audio_segments() {
            assets.insert((seg.source.clone(), "gui-assets-audio"));
        }
    }

    if ui.small_button(text(ui, "gui-assets-import-button")).clicked() {
        let picked = rfd::FileDialog::new()
            .add_filter(
                "Media",
                &[
                    "mp4", "mov", "webm", "mkv", "mp3", "wav", "ogg", "flac", "m4a", "png", "jpg",
                    "jpeg", "webp", "gif", "svg",
                ],
            )
            .pick_file();
        if let Some(source_path) = picked {
            match stage_media_import(&document.file_path, &source_path) {
                Ok(draft) => {
                    ui.data_mut(|d| {
                        d.insert_temp(egui::Id::unique(LAST_IMPORTED_MEDIA_ID), draft);
                        d.remove::<String>(egui::Id::unique(LAST_IMPORT_ERROR_ID));
                    });
                },
                Err(err) => {
                    ui.data_mut(|d| {
                        d.insert_temp(egui::Id::unique(LAST_IMPORT_ERROR_ID), err);
                    });
                },
            }
        }
    }

    let import_err = ui.data(|d| d.get_temp::<String>(egui::Id::unique(LAST_IMPORT_ERROR_ID)));
    if let Some(detail) = import_err {
        ui.small(with_arg(
            current_language(ui.ctx()),
            "gui-assets-import-failed",
            "detail",
            detail,
        ));
    }

    let staged =
        ui.data(|d| d.get_temp::<ImportedMediaDraft>(egui::Id::unique(LAST_IMPORTED_MEDIA_ID)));
    if let Some(draft) = staged {
        ui.add_space(4.0);
        ui.small(with_arg(
            current_language(ui.ctx()),
            "gui-assets-imported-label",
            "path",
            &draft.relative_asset_path,
        ));
        ui.add(egui::Label::new(egui::RichText::new(&draft.snippet).monospace().small()).wrap());
        ui.horizontal_wrapped(|ui| {
            if ui.small_button(text(ui, "gui-assets-copy-snippet")).clicked() {
                ui.ctx().copy_text(draft.snippet.clone());
            }
            if let Some((editor, epoch)) = source_editor
                && ui.small_button(text(ui, "gui-assets-insert-snippet")).clicked()
                && let Some(patch) = plan_insert_at_end_of_scene(
                    editor,
                    epoch,
                    document.active_scene.as_deref(),
                    &draft.snippet,
                )
            {
                commands.push_back(Command::ApplySourcePatch(patch).into());
            }
        });
        ui.add_space(4.0);
    }

    if assets.is_empty() {
        ui.label(egui::RichText::new(text(ui, "gui-project-assets-empty")).small().weak());
        return;
    }
    for (path, kind) in assets {
        let filename =
            Path::new(&path).file_name().and_then(|p| p.to_str()).unwrap_or(path.as_str());
        ui.add(egui::Label::new(filename).truncate()).on_hover_text(render(
            ui,
            "gui-assets-entry",
            &[("kind", text(ui, kind)), ("name", path)],
        ));
    }
}

/// Copy `source_media_path` into `<document_dir>/assets/<filename>` and prepare a
/// ready-to-insert `.amx` declaration snippet without modifying the editor buffer.
pub(crate) fn stage_media_import(
    document_file_path: &Path,
    source_media_path: &Path,
) -> Result<ImportedMediaDraft, String> {
    if !source_media_path.is_file() {
        return Err(format!("'{}' does not exist", source_media_path.display()));
    }
    let file_name = source_media_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| "invalid media filename".to_string())?;
    let project_dir = document_file_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let assets_dir = project_dir.join("assets");
    std::fs::create_dir_all(&assets_dir)
        .map_err(|e| format!("cannot create '{}': {e}", assets_dir.display()))?;
    let dest_path = assets_dir.join(file_name);
    let same_file =
        match (std::fs::canonicalize(source_media_path), std::fs::canonicalize(&dest_path)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
    if !same_file {
        std::fs::copy(source_media_path, &dest_path)
            .map_err(|e| format!("cannot copy to '{}': {e}", dest_path.display()))?;
    }

    let relative_asset_path = format!("assets/{file_name}");
    let label = sanitize_actor_label(
        source_media_path.file_stem().and_then(|s| s.to_str()).unwrap_or("media"),
    );
    let ext = source_media_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let escaped_rel = relative_asset_path.replace('\\', "/").replace('"', "\\\"");
    let snippet = match ext.as_str() {
        "mp4" | "mov" | "webm" | "mkv" => {
            format!("{label}: Video, source: \"{escaped_rel}\"")
        },
        "mp3" | "wav" | "ogg" | "flac" | "m4a" => {
            format!("{label}: Audio, source: \"{escaped_rel}\"")
        },
        "svg" => {
            format!("{label}: Svg, source: \"{escaped_rel}\"")
        },
        _ => {
            format!("{label}: Image, source: \"{escaped_rel}\"")
        },
    };
    Ok(ImportedMediaDraft {
        relative_asset_path,
        snippet,
    })
}

/// Build an undoable [`SourcePatch`] inserting `snippet` at the end of `active_scene`
/// (or at the end of a single-scene document).
pub(crate) fn plan_insert_at_end_of_scene(
    editor: &EditorBuffer,
    epoch: SourceEpoch,
    active_scene: Option<&str>,
    snippet: &str,
) -> Option<SourcePatch> {
    let before = editor.text();
    let after = build_inserted_source(before, active_scene, snippet)?;
    SourcePatch::from_editor_diff(editor, epoch, &after, "Insert imported media")
}

fn build_inserted_source(
    before: &str,
    active_scene: Option<&str>,
    snippet: &str,
) -> Option<String> {
    let nl = if before.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let scenes = collect_scene_byte_ranges(before);
    if !scenes.is_empty() {
        let (scene_start_byte, scene_end_byte) = match active_scene {
            Some(target) => {
                scenes.iter().find(|(name, _, _)| *name == target).map(|&(_, s, e)| (s, e))?
            },
            None => scenes.last().map(|&(_, s, e)| (s, e))?,
        };
        let scene_slice = &before[scene_start_byte..scene_end_byte];
        let has_keyframe = scene_slice.lines().skip(1).any(is_keyframe_header_line);
        let mut updated_scene = scene_slice.trim_end_matches([' ', '\t', '\r', '\n']).to_string();
        if !updated_scene.is_empty() {
            updated_scene.push_str(nl);
        }
        if has_keyframe {
            updated_scene.push_str(&format!("  {snippet}{nl}"));
        } else {
            updated_scene.push_str(&format!("#0s{nl}  {snippet}{nl}"));
        }
        if scene_end_byte < before.len() {
            updated_scene.push_str(nl);
        }
        let mut out = String::with_capacity(before.len() + snippet.len() + 16);
        out.push_str(&before[..scene_start_byte]);
        out.push_str(&updated_scene);
        out.push_str(&before[scene_end_byte..]);
        return Some(out);
    }

    let has_keyframe = before.lines().any(is_keyframe_header_line);
    let mut out = before.trim_end_matches([' ', '\t', '\r', '\n']).to_string();
    if !out.is_empty() {
        out.push_str(nl);
    }
    if has_keyframe {
        out.push_str(&format!("  {snippet}{nl}"));
    } else {
        out.push_str(&format!("#0s{nl}  {snippet}{nl}"));
    }
    Some(out)
}

fn collect_scene_byte_ranges(source: &str) -> Vec<(&str, usize, usize)> {
    let mut offset = 0usize;
    let mut block_comment_depth = 0usize;
    let mut starts: Vec<(&str, usize)> = Vec::new();
    for chunk in source.split_inclusive('\n') {
        if block_comment_depth == 0 {
            let trimmed_start = chunk.trim_start_matches([' ', '\t']);
            if chunk.len() == trimmed_start.len()
                && let Some(scene_name) = parse_scene_header_name(trimmed_start.trim_end())
            {
                starts.push((scene_name, offset));
            }
        }
        let bytes = chunk.as_bytes();
        let mut idx = 0usize;
        while idx + 1 < bytes.len() {
            if bytes[idx] == b'/' && bytes[idx + 1] == b'/' && block_comment_depth == 0 {
                break;
            }
            if bytes[idx] == b'/' && bytes[idx + 1] == b'*' {
                block_comment_depth += 1;
                idx += 2;
                continue;
            }
            if bytes[idx] == b'*' && bytes[idx + 1] == b'/' && block_comment_depth > 0 {
                block_comment_depth -= 1;
                idx += 2;
                continue;
            }
            idx += 1;
        }
        offset += chunk.len();
    }
    let mut ranges = Vec::with_capacity(starts.len());
    for (i, &(name, start)) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(source.len(), |&(_, next)| next);
        ranges.push((name, start, end));
    }
    ranges
}

fn parse_scene_header_name(trimmed_line: &str) -> Option<&str> {
    let without_comment =
        trimmed_line.split_once("//").map_or(trimmed_line, |(head, _)| head).trim();
    let rest = without_comment.strip_prefix('#')?.trim();
    if rest.is_empty()
        || rest.starts_with('+')
        || rest.starts_with('>')
        || rest.starts_with("cue:")
        || rest == "step"
        || rest.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return None;
    }
    let valid_ident = rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    valid_ident.then_some(rest)
}

fn is_keyframe_header_line(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix('#') else {
        return false;
    };
    let rest = rest.trim_start();
    rest.starts_with('+')
        || rest.starts_with('>')
        || rest.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn sanitize_actor_label(stem: &str) -> String {
    let mut out = String::new();
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "media_clip".to_string()
    } else if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
        || matches!(
            trimmed,
            "for"
                | "in"
                | "let"
                | "pub"
                | "fn"
                | "if"
                | "else"
                | "match"
                | "always"
                | "config"
                | "play"
                | "camera"
                | "true"
                | "false"
                | "evolve"
                | "state"
                | "scene"
                | "import"
                | "component"
                | "return"
                | "while"
                | "export"
                | "as"
                | "from"
                | "theme"
                | "type"
                | "str"
                | "num"
                | "int"
                | "bool"
                | "color"
        )
    {
        format!("clip_{trimmed}")
    } else {
        trimmed.to_string()
    }
}
