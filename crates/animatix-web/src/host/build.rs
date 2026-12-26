//! Parse → typecheck → expand → build the document the player installs.

use std::path::PathBuf;
use std::sync::Arc;

use animatix::composition::BuildTarget;
use animatix::renderer::text::FontContext;
use animatix::timeline::assets::AssetCache;
use animatix::timeline::{BuildOptions, BuildQuality, EvolveBakeCache, SceneDimensions};

use crate::dto::{DiagnosticDto, LoadResultDto, WorkInputSpecDto};

use super::{MIN_DURATION_S, markers::timeline_markers};

/// Built document and JS UI payload. On failure, `target` is `None` and
/// the caller keeps rendering its last good document.
pub struct BuiltDocument {
    pub target: Option<BuildTarget>,
    pub result: LoadResultDto,
}

/// Build `source`; failures return diagnostics with `ok == false` and no target.
pub fn build_document(
    source: &str,
    font_context: Arc<FontContext>,
    quality: BuildQuality,
) -> BuiltDocument {
    build_document_with_assets(source, font_context, quality, None)
}

/// Build with pre-fetched `assets` so resolution uses memory, not the filesystem.
pub fn build_document_with_assets(
    source: &str,
    font_context: Arc<FontContext>,
    quality: BuildQuality,
    assets: Option<Arc<AssetCache>>,
) -> BuiltDocument {
    build_document_with_modules(source, &[], font_context, quality, assets)
}

/// Build with imported modules and no variable overrides.
///
/// Key modules by the normalized resolved import path. When a file is
/// missing, `LoadResultDto::missing_imports` supplies that path for a retry.
pub fn build_document_with_modules(
    source: &str,
    modules: &[(PathBuf, String)],
    font_context: Arc<FontContext>,
    quality: BuildQuality,
    assets: Option<Arc<AssetCache>>,
) -> BuiltDocument {
    build_document_with_vars(source, modules, font_context, quality, assets, &[])
}

/// [`build_document_with_modules`] plus build-time `(name, expression text)`
/// overrides for scene defaults, equivalent to repeatable CLI `--set`.
/// [`super::vars`] renders JSON scalars; the engine parses and reports invalid
/// names or expressions as build diagnostics.
pub fn build_document_with_vars(
    source: &str,
    modules: &[(PathBuf, String)],
    font_context: Arc<FontContext>,
    quality: BuildQuality,
    assets: Option<Arc<AssetCache>>,
    vars: &[(String, String)],
) -> BuiltDocument {
    build_document_with_vars_and_cache(source, modules, font_context, quality, assets, vars, None)
}

/// [`build_document_with_vars`] with an optional [`EvolveBakeCache`] reused
/// across hot reloads to skip re-integrating unchanged `evolve` blocks.
pub fn build_document_with_vars_and_cache(
    source: &str,
    modules: &[(PathBuf, String)],
    font_context: Arc<FontContext>,
    quality: BuildQuality,
    assets: Option<Arc<AssetCache>>,
    vars: &[(String, String)],
    evolve_bake_cache: Option<Arc<EvolveBakeCache>>,
) -> BuiltDocument {
    build_document_with_inputs_and_cache(
        source,
        modules,
        font_context,
        quality,
        assets,
        vars,
        &std::collections::BTreeMap::new(),
        evolve_bake_cache,
    )
}

/// Build with both expression-text `vars` and direct structured work-level `input_values`.
#[allow(clippy::too_many_arguments)]
pub fn build_document_with_inputs_and_cache(
    source: &str,
    modules: &[(PathBuf, String)],
    font_context: Arc<FontContext>,
    quality: BuildQuality,
    assets: Option<Arc<AssetCache>>,
    vars: &[(String, String)],
    input_values: &std::collections::BTreeMap<String, animatix::timeline::Value>,
    evolve_bake_cache: Option<Arc<EvolveBakeCache>>,
) -> BuiltDocument {
    let prepared = super::prepare_document_with_inputs(source, modules, vars, input_values, None);
    build_prepared_with_cache(&prepared, font_context, quality, assets, evolve_bake_cache)
}

/// Build one prepared immutable program without reparsing or re-expanding it.
pub fn build_prepared(
    prepared: &super::PreparedProgram,
    font_context: Arc<FontContext>,
    quality: BuildQuality,
    assets: Option<Arc<AssetCache>>,
) -> BuiltDocument {
    build_prepared_with_cache(prepared, font_context, quality, assets, None)
}

/// Build one prepared immutable program with an optional [`EvolveBakeCache`]
/// reused across hot reloads.
pub fn build_prepared_with_cache(
    prepared: &super::PreparedProgram,
    font_context: Arc<FontContext>,
    quality: BuildQuality,
    assets: Option<Arc<AssetCache>>,
    evolve_bake_cache: Option<Arc<EvolveBakeCache>>,
) -> BuiltDocument {
    let syntax = prepared.syntax.as_ref();
    // A cached syntax error is authoritative even if a caller edits analysis.
    let analysis = match syntax {
        Ok(_) => &prepared.analysis,
        Err(analysis) => analysis.as_ref(),
    };
    if syntax.is_err() || !analysis.ok {
        return BuiltDocument {
            target: None,
            result: LoadResultDto {
                ok: false,
                duration_s: MIN_DURATION_S,
                width: SceneDimensions::default().width,
                height: SceneDimensions::default().height,
                required_features: analysis.required_features,
                diagnostics: analysis.diagnostics.clone(),
                missing_imports: analysis.missing_imports.clone(),
                markers: Vec::new(),
                pause_points: Vec::new(),
                runtime_inputs: Vec::new(),
                input_schema: Vec::new(),
            },
        };
    }
    let syntax = syntax.as_ref().expect("syntax errors returned before build");
    let mut diagnostics = analysis.diagnostics.clone();
    let report = BuildTarget::build_with_options(
        &syntax.expanded.statements,
        &syntax.namespaces,
        None,
        BuildOptions {
            font_context: Some(font_context),
            quality: Some(quality),
            function_context: Some(&syntax.function_context),
            asset_cache: assets,
            evolve_bake_cache,
            skip_persist_target_warning: true,
            defines: &prepared.vars,
            input_values: (!prepared.input_values.is_empty()).then_some(&prepared.input_values),
            ..Default::default()
        }
        .with_expanded(&syntax.expanded),
    );
    let target = report.output;
    diagnostics.extend(report.diagnostics.iter().map(|diagnostic| {
        DiagnosticDto::from_diagnostic_for_entry(diagnostic, &syntax.entry_path)
    }));
    let (duration_s, width, height) = document_extent(&target);
    let markers = timeline_markers(&syntax.expanded.statements, &target, &syntax.entry_headers);
    let pause_points = target.pause_points_s().collect();
    let ok = !diagnostics.iter().any(|d| d.severity == "error");
    let runtime_inputs = if ok {
        match &target {
            BuildTarget::SingleScene(timeline) => timeline.runtime_input_names().to_vec(),
            BuildTarget::MultiScene(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let input_schema = target
        .work_input_schema()
        .specs()
        .iter()
        .map(WorkInputSpecDto::from_spec)
        .collect();
    BuiltDocument {
        target: ok.then_some(target),
        result: LoadResultDto {
            ok,
            duration_s,
            width,
            height,
            required_features: analysis.required_features,
            diagnostics,
            missing_imports: Vec::new(),
            markers,
            pause_points,
            runtime_inputs,
            input_schema,
        },
    }
}

/// Duration + dimensions of a built target, with the same floors as the GUI.
fn document_extent(target: &BuildTarget) -> (f64, u32, u32) {
    let SceneDimensions { width, height } = target.canvas_dimensions();
    let duration = match target {
        BuildTarget::SingleScene(timeline) => timeline.playback_duration_seconds(),
        BuildTarget::MultiScene(composition) => composition.global_duration_s,
    };
    (duration.max(MIN_DURATION_S), width, height)
}
