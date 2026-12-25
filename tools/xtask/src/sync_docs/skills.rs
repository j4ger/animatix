//! Sync marker-bounded reference blocks inside `crates/animatix-mcp/spec/` directly from
//! `animatix-syntax` catalogs (`CONFIG_KEYS`, `THEME_PRESETS`,
//! `APPEARANCE_PRESETS`, `STD_MODULE_NAMES`).

use std::fmt::Write as _;

use animatix_syntax::config_keys::{
    APPEARANCE_PRESETS, CONFIG_KEYS, ConfigScope, ConfigValueKind, THEME_PRESETS,
};
use animatix_syntax::module::std_modules::STD_MODULE_NAMES;

pub const CONFIG_KEYS_BEGIN: &str = "<!-- BEGIN GENERATED: config-keys -->";
pub const CONFIG_KEYS_END: &str = "<!-- END GENERATED: config-keys -->";

pub const THEMES_BEGIN: &str = "<!-- BEGIN GENERATED: builtin-themes -->";
pub const THEMES_END: &str = "<!-- END GENERATED: builtin-themes -->";

pub const STD_MODULES_BEGIN: &str = "<!-- BEGIN GENERATED: std-modules -->";
pub const STD_MODULES_END: &str = "<!-- END GENERATED: std-modules -->";

/// Replace the `config-keys` generated block inside `crates/animatix-mcp/spec/engine.md`.
pub fn render_engine_essentials(existing: &str) -> Result<String, String> {
    let body = render_config_keys_table();
    replace_marker_block(
        existing,
        CONFIG_KEYS_BEGIN,
        CONFIG_KEYS_END,
        &body,
        "engine.md",
    )
}

/// Replace the `builtin-themes` generated block inside `colors.md`.
pub fn render_colors(existing: &str) -> Result<String, String> {
    let body = render_builtin_themes_block();
    replace_marker_block(existing, THEMES_BEGIN, THEMES_END, &body, "colors.md")
}

/// Replace the `std-modules` generated block inside `crates/animatix-mcp/spec/components.md`.
pub fn render_components_cheatsheet(existing: &str) -> Result<String, String> {
    let body = render_std_modules_block();
    replace_marker_block(
        existing,
        STD_MODULES_BEGIN,
        STD_MODULES_END,
        &body,
        "components.md",
    )
}

fn render_config_keys_table() -> String {
    let mut keys: Vec<_> = CONFIG_KEYS.iter().collect();
    keys.sort_by_key(|k| k.name);

    let mut out = String::with_capacity(1536);
    out.push_str("| Key | Scope | Value | Summary |\n");
    out.push_str("| --- | --- | --- | --- |\n");
    for key in keys {
        let scope = match key.scope {
            ConfigScope::Scene => "Scene",
            ConfigScope::Composition => "Composition",
            ConfigScope::Program => "Program",
        };
        let value = match key.value {
            ConfigValueKind::Number => "Number",
            ConfigValueKind::Text => "Text",
            ConfigValueKind::Boolean => "Boolean",
            ConfigValueKind::Size => "Size",
            ConfigValueKind::Names => "Names",
            ConfigValueKind::Color => "Color",
            ConfigValueKind::Enum => "Enum",
        };
        let summary = key.summary.replace('|', "\\|");
        let _ = writeln!(out, "| `{}` | {scope} | {value} | {summary} |", key.name);
    }
    out
}

fn render_builtin_themes_block() -> String {
    let themes: Vec<String> = THEME_PRESETS.iter().map(|t| format!("`{t}`")).collect();
    let appearances: Vec<String> = APPEARANCE_PRESETS.iter().map(|a| format!("`{a}`")).collect();
    format!(
        "- **Themes (`theme`):** {}\n- **Appearances (`appearance`):** {}\n",
        themes.join(", "),
        appearances.join(", ")
    )
}

fn render_std_modules_block() -> String {
    let mut out = String::new();
    for module in STD_MODULE_NAMES {
        let _ = writeln!(out, "- `{module}`");
    }
    out
}

fn replace_marker_block(
    doc: &str,
    begin: &str,
    end: &str,
    body: &str,
    label: &str,
) -> Result<String, String> {
    let Some(start_idx) = doc.find(begin) else {
        return Err(format!("{label}: missing marker `{begin}`"));
    };
    let Some(end_idx) = doc.find(end) else {
        return Err(format!("{label}: missing marker `{end}`"));
    };
    if doc[start_idx + begin.len()..].contains(begin) {
        return Err(format!("{label}: duplicate marker `{begin}`"));
    }
    if doc[end_idx + end.len()..].contains(end) {
        return Err(format!("{label}: duplicate marker `{end}`"));
    }
    if end_idx < start_idx + begin.len() {
        return Err(format!("{label}: marker `{end}` appears before `{begin}`"));
    }

    let mut out = String::with_capacity(doc.len() + body.len());
    out.push_str(&doc[..start_idx + begin.len()]);
    out.push('\n');
    out.push_str(body);
    out.push_str(&doc[end_idx..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_marker_block_and_preserves_prose() {
        let input = format!("Before\n{THEMES_BEGIN}\nold\n{THEMES_END}\nAfter\n");
        let rendered = render_colors(&input).expect("render colors");
        assert!(rendered.starts_with("Before\n"));
        assert!(rendered.ends_with("After\n"));
        assert!(rendered.contains("`studio`"));
        assert!(rendered.contains("`paper`"));
        assert!(rendered.contains("`chalk`"));
        assert!(rendered.contains("`blueprint`"));
        assert!(rendered.contains("`dark`, `light`, `auto`"));
    }

    #[test]
    fn rejects_missing_and_reversed_markers() {
        assert!(render_engine_essentials("no markers").is_err());
        let reversed = format!("{CONFIG_KEYS_END}\n{CONFIG_KEYS_BEGIN}\n");
        assert!(render_engine_essentials(&reversed).is_err());
    }
}
