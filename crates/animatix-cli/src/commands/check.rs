use animatix::composition::BuildTarget;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use animatix_syntax::module::ModuleGraph;
use tracing::error;

use crate::diagnostics::{
    OutputFormat, emit_check_report, module_error_diagnostics, resolve_build_diagnostic_positions,
};
use crate::extensions::CliExtensions;

pub fn parse_sample_time(value: &str) -> Result<f64, &'static str> {
    match value.parse::<f64>() {
        Ok(time) if time.is_finite() && time >= 0.0 => Ok(time),
        _ => Err("expected a finite, non-negative time in seconds"),
    }
}

pub fn run(
    file: &str,
    smoke_times: Option<&[f64]>,
    format: &OutputFormat,
    set: &[(String, String)],
    extensions: &CliExtensions,
) {
    let (source, file_label) = if file == "-" {
        let source = match std::io::read_to_string(std::io::stdin()) {
            Ok(s) => s,
            Err(e) => {
                error!("Cannot read from stdin: {}", e);
                std::process::exit(1);
            },
        };
        (source, "-".to_string())
    } else {
        let source = match std::fs::read_to_string(file) {
            Ok(s) => s,
            Err(e) => {
                error!("Cannot read {}: {}", file, e);
                std::process::exit(1);
            },
        };
        (source, file.to_string())
    };
    let mut module_graph = ModuleGraph::new();
    let mut ctx = animatix::extension_context::ExtensionContext::new();
    let (expanded, namespaces, function_context, type_diagnostics, disposers) =
        match animatix::resource_paths::load(
            &mut module_graph,
            std::path::Path::new(&file_label),
            Some(&source),
            None,
        ) {
            Ok((mut raw, program)) => {
                let disposers = match extensions.install_into(&mut ctx) {
                    Ok(disposers) => disposers,
                    Err(e) => {
                        error!("Plugin install failed: {e}");
                        std::process::exit(1);
                    },
                };
                let diagnostics = raw.typecheck_with_callables(ctx.callable_descriptors());
                let expanded = match program.expand_components() {
                    Ok(expanded) => expanded,
                    Err(error) => {
                        let mut diagnostics = diagnostics;
                        diagnostics.extend(error.diagnostics);
                        emit_check_report(&file_label, &source, diagnostics, Vec::new(), format);
                        return;
                    },
                };
                (expanded, program.namespaces, program.function_context, diagnostics, disposers)
            },
            Err(e) => {
                // Honor --format on stdout. Skip the analyzer: it would reparse
                // the same source and duplicate the errors.
                let parse_diagnostics = module_error_diagnostics(&e, &source);
                emit_check_report(&file_label, &source, parse_diagnostics, Vec::new(), format);
                std::process::exit(1);
            },
        };
    if type_diagnostics.iter().any(Diagnostic::is_error) {
        emit_check_report(&file_label, &source, type_diagnostics, Vec::new(), format);
        return;
    }
    let context = std::sync::Arc::new(ctx);
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &namespaces,
        if file_label == "-" {
            None
        } else {
            Some(std::path::Path::new(&file_label))
        },
        animatix::timeline::BuildOptions::default()
            .with_asset_cache(animatix_render::video_assets::native_asset_cache())
            .with_context(context)
            .with_defines(set)
            .with_function_context(&function_context)
            .with_expanded(&expanded),
    );
    let _disposers = disposers;
    let mut diagnostics = type_diagnostics;
    diagnostics.extend(report.diagnostics);

    if let Some(times) = smoke_times
        && !diagnostics.iter().any(Diagnostic::is_error)
    {
        diagnostics.extend(run_render_smoke(&report.output, times));
    }

    let mut analyzer = animatix_analyzer::Analyzer::new_with_path(
        &source,
        if file_label == "-" {
            None
        } else {
            Some(std::path::PathBuf::from(&file_label))
        },
    )
    .with_extension_manifest(extensions.merged_manifest());
    analyzer.merge_import_symbols();
    let lint_config = animatix_analyzer::LintConfig::from_source(&source);
    let semantic = analyzer
        .diagnostics_with_config(&lint_config)
        .into_iter()
        .filter(|diagnostic| {
            !diagnostics.iter().any(|build| {
                build.code == DiagnosticCode::InvalidConfigValue
                    && build.message == diagnostic.message
            })
        })
        .collect();

    // Runtime track diagnostics lack spans; anchor them at actor declarations.
    resolve_build_diagnostic_positions(&mut diagnostics, &analyzer);

    emit_check_report(&file_label, &source, diagnostics, semantic, format);
}

fn run_render_smoke(target: &BuildTarget, times: &[f64]) -> Vec<Diagnostic> {
    let diagnostic = |message| {
        Diagnostic::error(DiagnosticCode::RenderFailure, DiagnosticPhase::Render, message)
    };
    let mut renderer = match animatix_render::offscreen::OffscreenRenderer::new_strict() {
        Ok(renderer) => renderer,
        Err(e) => return vec![diagnostic(format!("Render smoke test failed: {e}"))],
    };
    times
        .iter()
        .filter_map(|&time_s| {
            render_smoke_frame(&mut renderer, target, time_s)
                .err()
                .map(|e| diagnostic(format!("Render smoke test failed at {time_s}s: {e}")))
        })
        .collect()
}

fn render_smoke_frame(
    renderer: &mut animatix_render::offscreen::OffscreenRenderer,
    target: &BuildTarget,
    time_s: f64,
) -> Result<(), String> {
    use animatix::timeline::{DebugRenderOptions, SceneDimensions};

    let dims = SceneDimensions {
        width: 320,
        height: 180,
    };
    match target {
        BuildTarget::SingleScene(timeline) => {
            renderer
                .render_canvas(timeline, time_s, dims, DebugRenderOptions::default())
                .map_err(|e| e.to_string())?;
        },
        BuildTarget::MultiScene(composition) => {
            if !composition.has_scenes() {
                return Err("Composition has no scenes to render".into());
            }
            let (scene_name, local_time_s, transition_blend) = composition.evaluate(time_s);
            if let Some(blend) = transition_blend {
                let from_scene = composition
                    .scenes
                    .get(&blend.from_scene)
                    .ok_or_else(|| format!("From scene '{}' not found", blend.from_scene))?;
                let to_scene = composition
                    .scenes
                    .get(&blend.to_scene)
                    .ok_or_else(|| format!("To scene '{}' not found", blend.to_scene))?;
                renderer
                    .render_canvas_transition(
                        &from_scene.timeline,
                        blend.from_local,
                        &to_scene.timeline,
                        blend.to_local,
                        blend.progress as f32,
                        blend.id.clone(),
                        blend.easing,
                        dims,
                        DebugRenderOptions::default(),
                    )
                    .map_err(|e| e.to_string())?;
            } else {
                let scene = composition
                    .scenes
                    .get(&scene_name)
                    .ok_or_else(|| format!("Scene '{}' not found", scene_name))?;
                renderer
                    .render_canvas(
                        &scene.timeline,
                        local_time_s,
                        dims,
                        DebugRenderOptions::default(),
                    )
                    .map_err(|e| e.to_string())?;
            }
        },
    }

    Ok(())
}
