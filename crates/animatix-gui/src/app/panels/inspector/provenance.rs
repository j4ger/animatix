//! Component call-site, template definition, and `for`-loop provenance UI for the Inspector.

use std::path::Path;

use animatix::timeline::{ActorProvenance, EntityId, Timeline};

use super::InspectorContext;
use crate::app::commands::Command;
use crate::app::i18n::{current_language, text, with_arg};

/// Render component and `for`-loop provenance rows inside `source_card`.
/// Returns `true` when at least one provenance origin was rendered.
pub(super) fn render_provenance_rows(
    ctx: &mut InspectorContext<'_>,
    timeline: &Timeline,
    id: EntityId,
    ui: &mut egui::Ui,
) -> bool {
    let Some(provenance) = timeline.actor_provenance(id) else {
        return false;
    };
    if provenance.is_empty() {
        return false;
    }
    render_provenance_details(ctx, provenance, ui);
    true
}

fn render_provenance_details(
    ctx: &mut InspectorContext<'_>,
    provenance: &ActorProvenance,
    ui: &mut egui::Ui,
) {
    let lang = current_language(ui.ctx());

    for comp in &provenance.components {
        ui.label(with_arg(
            lang,
            "gui-inspector-origin-component",
            "component",
            &comp.component_name,
        ));

        if let Some(call_span) = comp.call_site_span {
            let call_path = comp.call_site_path.as_deref().unwrap_or(ctx.source_path);
            let same_file = paths_equivalent(call_path, ctx.source_path);
            let pos = format!("{}:{}", call_span.start_line, call_span.start_col);
            if same_file && ctx.source_current {
                if ui
                    .link(with_arg(lang, "gui-inspector-go-to-call-site", "position", pos))
                    .clicked()
                {
                    ctx.commands.push_back(
                        Command::ScrollToLine(
                            call_span.start_line.saturating_sub(1),
                            call_span.start_col.saturating_sub(1),
                        )
                        .into(),
                    );
                }
            } else if !same_file && call_path.is_file() {
                let target_label = format!("{} ({pos})", short_path_label(call_path));
                if ui
                    .link(with_arg(
                        lang,
                        "gui-inspector-go-to-call-site",
                        "position",
                        target_label,
                    ))
                    .clicked()
                {
                    ctx.commands.push_back(
                        Command::OpenFileAt(
                            call_path.to_path_buf(),
                            call_span.start_line.saturating_sub(1),
                            call_span.start_col.saturating_sub(1),
                        )
                        .into(),
                    );
                }
            }
        }

        render_template_link(
            ctx,
            &comp.definition_path,
            comp.definition_span.map(|s| (s.start_line, s.start_col)),
            ui,
        );
    }

    for lp in &provenance.loops {
        ui.label(with_arg(
            lang,
            "gui-inspector-origin-loop",
            "iteration",
            lp.iteration,
        ));
        if let Some(loop_span) = lp.loop_span {
            let loop_path = lp.loop_path.as_deref().unwrap_or(ctx.source_path);
            let same_file = paths_equivalent(loop_path, ctx.source_path);
            let pos = format!("{}:{}", loop_span.start_line, loop_span.start_col);
            if same_file && ctx.source_current {
                if ui
                    .link(with_arg(lang, "gui-inspector-go-to-loop", "position", pos))
                    .clicked()
                {
                    ctx.commands.push_back(
                        Command::ScrollToLine(
                            loop_span.start_line.saturating_sub(1),
                            loop_span.start_col.saturating_sub(1),
                        )
                        .into(),
                    );
                }
            } else if !same_file && loop_path.is_file() {
                let target_label = format!("{} ({pos})", short_path_label(loop_path));
                if ui
                    .link(with_arg(
                        lang,
                        "gui-inspector-go-to-loop",
                        "position",
                        target_label,
                    ))
                    .clicked()
                {
                    ctx.commands.push_back(
                        Command::OpenFileAt(
                            loop_path.to_path_buf(),
                            loop_span.start_line.saturating_sub(1),
                            loop_span.start_col.saturating_sub(1),
                        )
                        .into(),
                    );
                }
            }
        }
    }
}

fn render_template_link(
    ctx: &mut InspectorContext<'_>,
    definition_path: &Path,
    line_col: Option<(usize, usize)>,
    ui: &mut egui::Ui,
) {
    if definition_path.as_os_str().is_empty() {
        return;
    }
    let lang = current_language(ui.ctx());
    let (line, col) = line_col.unwrap_or((1, 1));
    let same_file = paths_equivalent(definition_path, ctx.source_path);
    let is_virtual = animatix_syntax::module::is_std_virtual_path(definition_path);

    let display_target = match line_col {
        Some((l, c)) => format!("{}:{l}:{c}", short_path_label(definition_path)),
        None => short_path_label(definition_path),
    };

    if same_file && ctx.source_current {
        if ui
            .link(with_arg(
                lang,
                "gui-inspector-go-to-template",
                "target",
                display_target,
            ))
            .clicked()
        {
            ctx.commands
                .push_back(Command::ScrollToLine(line.saturating_sub(1), col.saturating_sub(1)).into());
        }
    } else if !is_virtual && definition_path.is_file() {
        if ui
            .link(with_arg(
                lang,
                "gui-inspector-go-to-template",
                "target",
                display_target,
            ))
            .clicked()
        {
            ctx.commands.push_back(
                Command::OpenFileAt(
                    definition_path.to_path_buf(),
                    line.saturating_sub(1),
                    col.saturating_sub(1),
                )
                .into(),
            );
        }
    } else {
        ui.small(with_arg(
            lang,
            "gui-inspector-template-readonly",
            "target",
            display_target,
        ));
    }
}

fn short_path_label(path: &Path) -> String {
    if animatix_syntax::module::is_std_virtual_path(path) {
        return path.to_string_lossy().into_owned();
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

#[allow(dead_code)]
fn _keep_text_import() {
    let _ = text;
}
