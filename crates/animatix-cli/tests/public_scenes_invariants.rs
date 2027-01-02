use std::path::{Path, PathBuf};
use std::sync::Arc;

use animatix::composition::BuildTarget;
use animatix::extension_context::ExtensionContext;
use animatix::timeline::{BuildOptions, DebugRenderOptions, SpatialDepthMode, Timeline};
use animatix_syntax::diagnostics::format_diagnostic;
use animatix_syntax::module::ModuleGraph;

const UNIFORM_SAMPLES: usize = 9;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root two levels above animatix-cli")
        .to_path_buf()
}

fn collect_public_scenes() -> Vec<PathBuf> {
    let root = workspace_root().join("examples");
    let mut files = Vec::new();
    for subdir in ["showcase", "labs", "learn"] {
        let dir = root.join(subdir);
        for entry in std::fs::read_dir(&dir)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", dir.display()))
        {
            let path = entry.expect("dir entry").path();
            if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("amx") {
                files.push(path);
            }
        }
    }
    files.sort();
    assert!(!files.is_empty(), "expected public .amx scenes under {}", root.display());
    files
}

fn load_scene_target(path: &Path) -> Result<BuildTarget, String> {
    let mut graph = ModuleGraph::new();
    let (mut raw, mapped) = animatix::resource_paths::load(&mut graph, path, None, None)
        .map_err(|err| format!("load error: {err}"))?;
    let context = ExtensionContext::new();
    let type_diagnostics = raw.typecheck_with_callables(context.callable_descriptors());
    let program = mapped.unwrap_or(raw);
    let expanded = program.expand_components().map_err(|error| {
        type_diagnostics
            .iter()
            .chain(error.diagnostics.iter())
            .map(format_diagnostic)
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let type_errors: Vec<String> = type_diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(format_diagnostic)
        .collect();
    if !type_errors.is_empty() {
        return Err(format!("typecheck errors:\n{}", type_errors.join("\n")));
    }

    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        Some(path),
        BuildOptions::default()
            .with_asset_cache(animatix_render::video_assets::native_asset_cache())
            .with_context(Arc::new(context))
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    let build_errors: Vec<String> = report
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(format_diagnostic)
        .collect();
    if !build_errors.is_empty() {
        return Err(format!("build errors:\n{}", build_errors.join("\n")));
    }
    Ok(report.output)
}

fn uniform_sample_times(duration_s: f64) -> Vec<f64> {
    if !duration_s.is_finite() || duration_s <= 0.0 {
        return vec![0.0];
    }
    let steps = UNIFORM_SAMPLES.saturating_sub(1).max(1);
    (0..=steps).map(|idx| duration_s * (idx as f64) / (steps as f64)).collect()
}

fn sweep_timeline_invariants(
    rel_path: &str,
    scene_name: &str,
    timeline: Timeline,
    failures: &mut Vec<String>,
) -> usize {
    timeline.set_gpu_spatial(true);
    let dimensions = timeline.canvas_dimensions();
    let times = uniform_sample_times(timeline.playback_duration_seconds());
    let labels: Vec<String> = timeline.actor_labels().map(str::to_string).collect();
    let debug_options = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };

    let mut spatial_checks = 0usize;
    for time_s in times {
        let program =
            timeline.evaluate_program_with_debug(time_s, dimensions, debug_options, &mut None);
        for diag in program.diagnostics.iter().filter(|d| d.is_error()) {
            failures.push(format!(
                "{rel_path} [{scene_name}] @ {time_s:.3}s: runtime error: {}",
                format_diagnostic(diag)
            ));
        }

        let time_ms = (time_s * 1000.0).round().max(0.0) as u64;
        for label in &labels {
            if let Some(info) = timeline.spatial_render_path(label, time_ms) {
                spatial_checks += 1;
                if info.render_path != "gpu" || info.fallback_reason.is_some() {
                    failures.push(format!(
                        "{rel_path} [{scene_name}] @ {time_s:.3}s: Space3D '{label}' unexpectedly fell back (render_path={}, reason={:?})",
                        info.render_path, info.fallback_reason
                    ));
                }
            }
        }
    }
    spatial_checks
}

#[test]
fn public_scenes_full_duration_structural_invariants() {
    let root = workspace_root();
    let scenes = collect_public_scenes();
    let mut failures = Vec::new();
    let mut total_spatial_checks = 0usize;

    for path in &scenes {
        let rel = path.strip_prefix(&root).unwrap_or(path).display().to_string();
        let target = match load_scene_target(path) {
            Ok(target) => target,
            Err(err) => {
                failures.push(format!("{rel}: {err}"));
                continue;
            },
        };

        match target {
            BuildTarget::SingleScene(timeline) => {
                total_spatial_checks +=
                    sweep_timeline_invariants(&rel, "main", timeline, &mut failures);
            },
            BuildTarget::MultiScene(composition) => {
                let mut entries: Vec<(String, Timeline)> = composition
                    .scenes
                    .into_iter()
                    .map(|(name, scene)| (name, scene.timeline))
                    .collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                for (name, timeline) in entries {
                    total_spatial_checks +=
                        sweep_timeline_invariants(&rel, &name, timeline, &mut failures);
                }
            },
        }
    }

    assert!(scenes.len() >= 30, "expected at least 30 public scenes, found {}", scenes.len());
    assert!(
        total_spatial_checks > 0,
        "expected at least one Space3D spatial_render_path check across public scenes"
    );
    assert!(
        failures.is_empty(),
        "public scene invariant gate found {} failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
