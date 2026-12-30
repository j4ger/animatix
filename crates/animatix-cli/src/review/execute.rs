//! Single-pass audit execution: one build, one timeline evaluation, one GPU
//! pass. Rendered readbacks feed evidence crops and the storyboard directly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticSeverity};
use animatix_syntax::module::ModuleGraph;

use crate::build::{BuildOverrides, print_build_diagnostics, try_load_and_build_in_with_source};

use super::facts::{
    ReviewFacts, TargetFacts, collect_camera_shots, collect_facts, collect_target_scenes,
};
use super::render::run_render_tier;
use super::report::{AuditReport, Coverage, Summary, write_evidence};
use super::rule_meta::AuditTier;
use super::rules::{self, RuleRun};
use super::run_state::{RunOutcome, RunRound, RunWorkspace, hash_bytes, hash_imports};
use super::samples;
use crate::review::types::{
    Detail, PipelineCounters, RenderFacts, RenderStatus, ReviewOptions, RuleIssue, SamplingCaps,
    Severity, TargetKind,
};

/// Run one review with a single build, one timeline evaluation, and one GPU
/// pass. The rendered readbacks feed evidence crops and the storyboard without
/// a second render.
pub(crate) fn run_review(
    input: &Path,
    set: &BuildOverrides,
    options: &ReviewOptions,
    kind: &'static str,
    evidence_dir: Option<&Path>,
) -> Result<AuditReport, String> {
    run_review_with_source(input, None, set, options, kind, evidence_dir)
}

/// Pre-compiled build artifacts passed into [`run_review_with_prebuilt`] so MCP
/// read/write tools never compile or parse the same `.amx` module graph twice.
pub(crate) struct PrebuiltReview<'a> {
    pub target: &'a BuildTarget,
    pub diagnostics: &'a [Diagnostic],
    pub loaded_paths: Vec<PathBuf>,
    pub analyzer: Option<&'a animatix_analyzer::Analyzer>,
}

/// Variant of [`run_review`] that accepts an in-memory `source_override` for
/// the entry file (used by MCP Live Studio dirty-buffer auditing).
pub(crate) fn run_review_with_source(
    input: &Path,
    source_override: Option<&str>,
    set: &BuildOverrides,
    options: &ReviewOptions,
    kind: &'static str,
    evidence_dir: Option<&Path>,
) -> Result<AuditReport, String> {
    let kind = if options.facts_only {
        "audit.facts"
    } else {
        kind
    };
    let entry_source = match source_override {
        Some(src) => src.to_owned(),
        None => std::fs::read_to_string(input)
            .map_err(|error| format!("cannot read {}: {error}", input.display()))?,
    };
    let mut workspace = RunWorkspace::prepare(input, options.run_dir.as_deref(), false)?;

    let mut graph = ModuleGraph::new();
    let build = try_load_and_build_in_with_source(&mut graph, input, source_override, set);
    let loaded_paths: Vec<PathBuf> = graph.loaded_paths().map(Path::to_path_buf).collect();
    let (source_sha256, imports_sha256) =
        source_hashes(input, &entry_source, loaded_paths, &workspace)?;

    let (target, diagnostics) = match build {
        Ok(built) => built,
        Err(error) => {
            let report = build_failure_report(
                input,
                kind,
                options,
                None,
                &[],
                Some(&error),
                source_sha256,
                imports_sha256,
                workspace.take(),
            )?;
            return Ok(report);
        },
    };
    if diagnostics.iter().any(Diagnostic::is_error) {
        print_build_diagnostics(&diagnostics);
        return build_failure_report(
            input,
            kind,
            options,
            Some(&target),
            &diagnostics,
            None,
            source_sha256,
            imports_sha256,
            workspace.take(),
        );
    }

    let mut shared_renderer: Option<animatix_render::offscreen::OffscreenRenderer> = None;
    let verify_frames = if let Some(plan_path) = options.verify_frames.as_ref() {
        let output_dir = match workspace.as_ref() {
            Some(round) => round.round_dir.join("verify-frames"),
            None => animatix_core::paths::cache_dir().join("verify-frames"),
        };
        let outcome = capture_verify_frames(
            output_dir,
            plan_path,
            input,
            &target,
            &graph,
            &mut shared_renderer,
        );
        if let Some(message) = outcome.error.clone() {
            return verify_frames_failure_report(
                input,
                kind,
                options,
                &target,
                &message,
                source_sha256,
                imports_sha256,
                workspace.take(),
                outcome,
            );
        }
        Some(outcome)
    } else {
        None
    };

    run_review_after_build(
        input,
        &entry_source,
        &target,
        &diagnostics,
        None,
        options,
        kind,
        evidence_dir,
        workspace,
        source_sha256,
        imports_sha256,
        shared_renderer,
        verify_frames,
    )
}

/// Run static/render audit directly against an already-compiled [`BuildTarget`]
/// without repeating `ModuleGraph` expansion, timeline building, or `Analyzer` parsing.
pub(crate) fn run_review_with_prebuilt(
    input: &Path,
    entry_source: &str,
    prebuilt: PrebuiltReview<'_>,
    options: &ReviewOptions,
    kind: &'static str,
    evidence_dir: Option<&Path>,
) -> Result<AuditReport, String> {
    if options.verify_frames.is_some() {
        return Err("verify_frames requires ModuleGraph; use run_review_with_source".into());
    }
    let kind = if options.facts_only {
        "audit.facts"
    } else {
        kind
    };
    let mut workspace = RunWorkspace::prepare(input, options.run_dir.as_deref(), false)?;
    let (source_sha256, imports_sha256) =
        source_hashes(input, entry_source, prebuilt.loaded_paths, &workspace)?;
    if prebuilt.diagnostics.iter().any(Diagnostic::is_error) {
        return build_failure_report(
            input,
            kind,
            options,
            Some(prebuilt.target),
            prebuilt.diagnostics,
            None,
            source_sha256,
            imports_sha256,
            workspace.take(),
        );
    }
    run_review_after_build(
        input,
        entry_source,
        prebuilt.target,
        prebuilt.diagnostics,
        prebuilt.analyzer,
        options,
        kind,
        evidence_dir,
        workspace,
        source_sha256,
        imports_sha256,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_review_after_build(
    input: &Path,
    entry_source: &str,
    target: &BuildTarget,
    diagnostics: &[Diagnostic],
    prebuilt_analyzer: Option<&animatix_analyzer::Analyzer>,
    options: &ReviewOptions,
    kind: &'static str,
    evidence_dir: Option<&Path>,
    workspace: Option<RunWorkspace>,
    source_sha256: String,
    imports_sha256: BTreeMap<String, String>,
    shared_renderer: Option<animatix_render::offscreen::OffscreenRenderer>,
    verify_frames: Option<crate::review::types::VerifyFramesOutcome>,
) -> Result<AuditReport, String> {
    let mut pipeline = PipelineCounters {
        builds: 1,
        ..PipelineCounters::default()
    };
    let dimensions = target.canvas_dimensions();
    let scene_window = if let Some(scene_name) = options.scene.as_deref() {
        Some(samples::scene_sample_window(target, scene_name)?)
    } else {
        None
    };
    let sample_plan = plan_base_samples(target, options)?;
    let effective_display_width =
        options.display_width.or(Some(crate::review::types::DEFAULT_DISPLAY_WIDTH));
    let mut facts = collect_facts(
        target,
        dimensions,
        sample_plan.times.clone(),
        diagnostics,
        effective_display_width,
    )?;
    apply_base_sample_caps(&mut facts.sampling_caps, &sample_plan);
    pipeline.timeline_evals = 1;

    let markers = resolve_source_metadata(input, entry_source, prebuilt_analyzer, &mut facts);
    let sample_times: Vec<f64> = facts.frames.iter().map(|frame| frame.time_s).collect();

    // Auto fail-fast on default visual audits: if static structural rules already
    // find errors and no rendered output artifacts were explicitly requested,
    // skip GPU initialization and return the structural findings immediately.
    let can_auto_fail_fast = options.tier == AuditTier::Visual
        && !options.facts_only
        && options.scene.is_none()
        && options.delta.is_none()
        && evidence_dir.is_none()
        && options.storyboard.is_none()
        && verify_frames.is_none();
    let fail_fast_run = if can_auto_fail_fast {
        let precheck = rules::evaluate(
            &facts,
            &markers,
            options.policy,
            options.min_text_height,
            AuditTier::Fast,
        );
        if precheck.issues.iter().any(|issue| issue.severity == Severity::Error) {
            Some(precheck)
        } else {
            None
        }
    } else {
        None
    };

    let (render, rule_run) = if let Some(fast_run) = fail_fast_run {
        let skipped = super::render::skipped_render_facts(
            options.tier,
            "auto fail-fast: GPU pass skipped due to structural errors".to_string(),
            false,
        );
        (skipped, fast_run)
    } else {
        let render = run_render_tier(
            target,
            dimensions,
            &sample_times,
            options.policy,
            options.tier,
            evidence_dir,
            &facts,
            options.tier == AuditTier::Deep,
            shared_renderer,
        )?;
        pipeline.gpu_renders = usize::from(render.status != RenderStatus::Skipped);
        pipeline.deep_probe_renders = render.deep_probes_used;
        apply_render_facts(&mut facts, &render);

        let rule_run = evaluate_review_rules(&facts, &markers, options);
        (render, rule_run)
    };
    let report = assemble_audit_report(
        input,
        kind,
        options,
        &facts,
        scene_window.as_ref().map(|(s, e, _)| (*s, *e)),
        render,
        rule_run,
        pipeline,
        source_sha256,
        imports_sha256,
        evidence_dir,
        workspace.as_ref(),
        verify_frames,
    )?;
    finish_run(report, workspace)
}

fn plan_base_samples(
    target: &BuildTarget,
    options: &ReviewOptions,
) -> Result<samples::SamplePlan, String> {
    if let Some(explicit) = &options.times {
        return Ok(samples::SamplePlan {
            times: explicit.clone(),
            max_frames: options.max_frames.max(explicit.len()),
            requested_count: explicit.len(),
            capped: false,
        });
    }
    if let Some(scene_name) = options.scene.as_deref() {
        return samples::compute_scene_sample_plan(
            target,
            scene_name,
            &options.samples,
            options.max_frames,
        );
    }
    Ok(samples::compute_sample_plan(target, &options.samples, options.max_frames))
}

fn apply_base_sample_caps(caps: &mut SamplingCaps, plan: &samples::SamplePlan) {
    caps.max_frames = plan.max_frames;
    caps.requested_base_samples = plan.requested_count;
    caps.emitted_base_samples = plan.times.len();
    caps.base_samples_capped = plan.capped;
}

fn resolve_source_metadata(
    input: &Path,
    entry_source: &str,
    prebuilt_analyzer: Option<&animatix_analyzer::Analyzer>,
    facts: &mut ReviewFacts,
) -> crate::review::markers::MarkerSet {
    let owned_analyzer;
    let analyzer = match prebuilt_analyzer {
        Some(existing) => existing,
        None => {
            owned_analyzer =
                animatix_analyzer::Analyzer::new_with_path(entry_source, Some(input.to_path_buf()));
            &owned_analyzer
        },
    };
    resolve_actor_source_lines(analyzer, facts);
    let mut markers = crate::review::markers::parse_markers(entry_source);
    let labels: Vec<String> = facts.actors.iter().map(|actor| actor.label.clone()).collect();
    crate::review::markers::bind_markers(&mut markers, &labels, analyzer);
    markers
}

fn evaluate_review_rules(
    facts: &ReviewFacts,
    markers: &crate::review::markers::MarkerSet,
    options: &ReviewOptions,
) -> RuleRun {
    if options.facts_only {
        return RuleRun {
            issues: Vec::new(),
            skipped: 0,
            checked: 0,
            skipped_rules: Vec::new(),
            skipped_rule_reasons: BTreeMap::new(),
            suppressed: Vec::new(),
        };
    }
    rules::evaluate(facts, markers, options.policy, options.min_text_height, options.tier)
}

#[allow(clippy::too_many_arguments)]
fn assemble_audit_report(
    input: &Path,
    kind: &'static str,
    options: &ReviewOptions,
    facts: &ReviewFacts,
    scene_window: Option<(f64, f64)>,
    render: RenderFacts,
    rule_run: RuleRun,
    pipeline: PipelineCounters,
    source_sha256: String,
    imports_sha256: BTreeMap<String, String>,
    evidence_dir: Option<&Path>,
    workspace: Option<&RunWorkspace>,
    verify_frames: Option<crate::review::types::VerifyFramesOutcome>,
) -> Result<AuditReport, String> {
    let RuleRun {
        issues: mut findings,
        skipped,
        checked,
        skipped_rules,
        skipped_rule_reasons,
        suppressed,
    } = rule_run;

    if let Some(scene_name) = options.scene.as_deref() {
        filter_findings_for_scene(&mut findings, scene_name, scene_window);
    }
    let delta = apply_delta(&options.delta, &mut findings)?;
    let budget_report = apply_budget(options, input, &findings)?;

    let crops_dir = evidence_dir
        .map(Path::to_path_buf)
        .or_else(|| workspace.map(|workspace| workspace.round_dir.join("crops")));
    if let Some(dir) = &crops_dir {
        write_evidence(dir, &mut findings, &render, options.candidates);
    }

    let storyboard = write_storyboard(
        &render.frames,
        facts.target.duration_s,
        workspace.map(|workspace| workspace.round_dir.join("storyboard.png")),
        options.storyboard.as_deref(),
    )?;
    let summary = collect_summary(&findings);
    let coverage = collect_coverage(
        &render,
        crops_dir.as_deref(),
        skipped_rules,
        skipped_rule_reasons,
        checked,
        skipped,
    );
    Ok(AuditReport {
        input: input.display().to_string(),
        kind,
        fail_on: options.fail_on,
        target: focus_target_facts_for_scene(&facts.target, options.scene.as_deref()),
        render,
        sample_times_s: facts.frames.iter().map(|frame| frame.time_s).collect(),
        frames: facts.frames.clone(),
        findings,
        summary,
        skipped,
        suppressed,
        coverage,
        failed_stage: None,
        pipeline,
        sampling_caps: facts.sampling_caps,
        source_sha256,
        imports_sha256,
        run: None,
        storyboard,
        delta,
        budget: budget_report,
        verify_frames,
    })
}

fn source_hashes(
    input: &Path,
    entry_source: &str,
    loaded_paths: Vec<PathBuf>,
    workspace: &Option<RunWorkspace>,
) -> Result<(String, BTreeMap<String, String>), String> {
    if let Some(workspace) = workspace {
        return workspace.snapshot_sources(input, entry_source, loaded_paths);
    }
    let source = hash_bytes(entry_source.as_bytes());
    let imports = hash_imports(input, loaded_paths)?;
    Ok((source, imports))
}

fn apply_delta(
    path: &Option<PathBuf>,
    findings: &mut [RuleIssue],
) -> Result<Option<crate::review::delta::DeltaReport>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let baseline = crate::review::delta::load_baseline(path)?;
    Ok(Some(crate::review::delta::apply(
        findings,
        &baseline,
        &path.display().to_string(),
    )))
}

fn apply_budget(
    options: &ReviewOptions,
    input: &Path,
    findings: &[RuleIssue],
) -> Result<Option<crate::review::budget::BudgetReport>, String> {
    let Some(path) = &options.budget else {
        return Ok(None);
    };
    if options.update_budget {
        crate::review::budget::update(
            path,
            input.to_str().unwrap_or(""),
            findings,
            options.policy,
            options.tier,
        )?;
        return Ok(Some(crate::review::budget::BudgetReport {
            path: path.to_string_lossy().into(),
            exceeded: Vec::new(),
            updated: true,
        }));
    }
    let budget = crate::review::budget::load(path)?;
    let mut report = crate::review::budget::check(
        &budget,
        input.to_str().unwrap_or(""),
        findings,
        options.policy,
        options.tier,
    )?;
    report.path = path.display().to_string();
    Ok(Some(report))
}

fn filter_findings_for_scene(
    findings: &mut Vec<RuleIssue>,
    scene_name: &str,
    window: Option<(f64, f64)>,
) {
    findings.retain(|finding| {
        if let Some(owner) = finding.scene.as_deref() {
            return owner == scene_name;
        }
        if finding.evidence.get("from_scene").and_then(|v| v.as_str()) == Some(scene_name)
            || finding.evidence.get("to_scene").and_then(|v| v.as_str()) == Some(scene_name)
        {
            return true;
        }
        if let (Some(t), Some((start_s, end_s))) = (finding.time_s, window) {
            return t >= start_s - 1e-4 && t <= end_s + 1e-4;
        }
        false
    });
}

fn focus_target_facts_for_scene(target: &TargetFacts, scene_name: Option<&str>) -> TargetFacts {
    let Some(scene_name) = scene_name else {
        return target.clone();
    };
    let mut focused = target.clone();
    focused.scenes.retain(|scene| scene.name == scene_name);
    focused
}

fn collect_summary(findings: &[RuleIssue]) -> Summary {
    let mut summary = Summary {
        errors: 0,
        warnings: 0,
        infos: 0,
        candidates: 0,
        waived: 0,
    };
    for finding in findings {
        if finding.waived_by.is_some() {
            summary.waived += 1;
            continue;
        }
        match finding.severity {
            Severity::Error => summary.errors += 1,
            Severity::Warning => summary.warnings += 1,
            Severity::Info => {
                summary.infos += 1;
                summary.candidates += 1;
            },
        }
    }
    summary
}

fn collect_coverage(
    render: &RenderFacts,
    evidence_dir: Option<&Path>,
    skipped_rules: Vec<String>,
    skipped_rule_reasons: BTreeMap<String, String>,
    checks_run: usize,
    checks_skipped: usize,
) -> Coverage {
    let render_status = match render.status {
        RenderStatus::Rendered => "complete",
        RenderStatus::Skipped => "skipped",
        RenderStatus::Failed => "failed",
    };
    let evidence = if evidence_dir.is_none() {
        "skipped"
    } else if render.status == RenderStatus::Rendered {
        "complete"
    } else {
        "unavailable"
    };
    Coverage {
        structural: "complete",
        render: render_status,
        evidence,
        complete: render_status == "complete",
        skipped_rules,
        skipped_rule_reasons,
        checks_run,
        checks_skipped,
    }
}

fn write_storyboard(
    frames: &[(f64, animatix_render::offscreen::RenderedFrame)],
    duration_s: f64,
    round_path: Option<PathBuf>,
    external: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    if frames.is_empty() {
        return Ok(None);
    }
    let settings = animatix_render::encode::StoryboardSettings::default();
    let mut primary = None;
    if let Some(path) = round_path {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        animatix_render::encode::save_storyboard_from_frames(frames, duration_s, &settings, &path)
            .map_err(|error| format!("cannot write storyboard {}: {error}", path.display()))?;
        primary = Some(path);
    }
    if let Some(destination) = external {
        if let Some(source) = &primary {
            std::fs::copy(source, destination).map_err(|error| {
                format!(
                    "cannot copy storyboard {} to {}: {error}",
                    source.display(),
                    destination.display()
                )
            })?;
        } else {
            if let Some(parent) = destination.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
            }
            animatix_render::encode::save_storyboard_from_frames(
                frames,
                duration_s,
                &settings,
                destination,
            )
            .map_err(|error| {
                format!("cannot write storyboard {}: {error}", destination.display())
            })?;
        }
        primary.get_or_insert_with(|| destination.to_path_buf());
    }
    Ok(primary)
}

fn finish_run(
    mut report: AuditReport,
    workspace: Option<RunWorkspace>,
) -> Result<AuditReport, String> {
    let Some(mut workspace) = workspace else {
        return Ok(report);
    };
    let round = RunRound {
        round: workspace.round,
        errors: report.summary.errors,
        warnings: report.summary.warnings,
        round_dir: workspace.round_dir.display().to_string(),
        source_snapshot: workspace.snapshot_dir.display().to_string(),
        source_sha256: report.source_sha256.clone(),
        imports_sha256: report.imports_sha256.clone(),
    };
    let best = workspace.best_round(&round);
    report.run = Some(RunOutcome {
        run_dir: workspace.root().to_path_buf(),
        receipt_path: workspace.receipt_path.clone(),
        round: workspace.round,
        best_round: best.clone(),
    });
    workspace.write_receipt(&report.to_json(Detail::Full))?;
    workspace.commit_round(round, best)?;
    Ok(report)
}

fn build_failure_report(
    input: &Path,
    kind: &'static str,
    options: &ReviewOptions,
    target: Option<&BuildTarget>,
    diagnostics: &[Diagnostic],
    error: Option<&str>,
    source_sha256: String,
    imports_sha256: BTreeMap<String, String>,
    workspace: Option<RunWorkspace>,
) -> Result<AuditReport, String> {
    let findings = build_issues(diagnostics, error);
    let render = RenderFacts {
        status: RenderStatus::Skipped,
        reason: "build failed before render".to_string(),
        samples: Vec::new(),
        site_rest: None,
        requested_tier: options.tier,
        tier: AuditTier::Fast,
        gpu_unavailable: false,
        frames: Vec::new(),
        deep_probes_used: 0,
        deep_probes_budget: super::probe::MAX_VARIANTS,
    };
    let summary = collect_summary(&findings);
    let report = AuditReport {
        input: input.display().to_string(),
        kind,
        fail_on: options.fail_on,
        target: target.map(build_target_facts).unwrap_or_else(empty_target_facts),
        render,
        sample_times_s: Vec::new(),
        frames: Vec::new(),
        findings,
        summary,
        skipped: 0,
        suppressed: Vec::new(),
        coverage: Coverage {
            structural: "failed",
            render: "skipped",
            evidence: "skipped",
            complete: false,
            skipped_rules: Vec::new(),
            skipped_rule_reasons: BTreeMap::new(),
            checks_run: 0,
            checks_skipped: 0,
        },
        failed_stage: Some("build"),
        pipeline: PipelineCounters {
            builds: 1,
            ..PipelineCounters::default()
        },
        sampling_caps: SamplingCaps::default(),
        source_sha256,
        imports_sha256,
        run: None,
        storyboard: None,
        delta: None,
        budget: None,
        verify_frames: None,
    };
    finish_run(report, workspace)
}

/// Capture the caller's frame plan into the current round, folding any failure
/// into an outcome the report can carry.
fn capture_verify_frames(
    output_dir: PathBuf,
    plan_path: &Path,
    input: &Path,
    target: &BuildTarget,
    graph: &ModuleGraph,
    renderer: &mut Option<animatix_render::offscreen::OffscreenRenderer>,
) -> crate::review::types::VerifyFramesOutcome {
    let receipt_path = output_dir.join("receipt.json");
    match crate::review::verify_frames::capture_verify_frames_with_target(
        input,
        plan_path,
        &output_dir,
        &[],
        target,
        graph,
        renderer,
    ) {
        Ok(receipt) => crate::review::types::VerifyFramesOutcome {
            receipt_path,
            output_dir,
            fps: receipt.fps,
            plan_sha256: receipt.plan_sha256,
            frames: receipt.frames,
            error: None,
        },
        Err(message) => crate::review::types::VerifyFramesOutcome {
            receipt_path,
            output_dir,
            fps: String::new(),
            plan_sha256: String::new(),
            frames: Vec::new(),
            error: Some(message),
        },
    }
}

fn verify_frames_failure_report(
    input: &Path,
    kind: &'static str,
    options: &ReviewOptions,
    target: &BuildTarget,
    message: &str,
    source_sha256: String,
    imports_sha256: BTreeMap<String, String>,
    workspace: Option<RunWorkspace>,
    outcome: crate::review::types::VerifyFramesOutcome,
) -> Result<AuditReport, String> {
    let findings = vec![RuleIssue {
        rule_id: "verify_frames.error",
        severity: Severity::Error,
        persistence: crate::review::types::Persistence::Transient,
        scene: None,
        time_s: None,
        actors: Vec::new(),
        source_line: None,
        message: format!("frame verification failed: {message}"),
        evidence: serde_json::json!({}),
        fix_hint: None,
        waived_by: None,
        suggestion: "Fix the frame plan or scene, then rerun --verify-frames.".to_string(),
        baseline_state: None,
    }];
    let render = RenderFacts {
        status: RenderStatus::Skipped,
        reason: "verify-frames failed before the audit render tier".to_string(),
        samples: Vec::new(),
        site_rest: None,
        requested_tier: options.tier,
        tier: AuditTier::Fast,
        gpu_unavailable: false,
        frames: Vec::new(),
        deep_probes_used: 0,
        deep_probes_budget: super::probe::MAX_VARIANTS,
    };
    let summary = collect_summary(&findings);
    let report = AuditReport {
        input: input.display().to_string(),
        kind,
        fail_on: options.fail_on,
        target: build_target_facts(target),
        render,
        sample_times_s: Vec::new(),
        frames: Vec::new(),
        findings,
        summary,
        skipped: 0,
        suppressed: Vec::new(),
        coverage: Coverage {
            structural: "complete",
            render: "skipped",
            evidence: "skipped",
            complete: false,
            skipped_rules: Vec::new(),
            skipped_rule_reasons: BTreeMap::new(),
            checks_run: 0,
            checks_skipped: 0,
        },
        failed_stage: Some("verify_frames"),
        pipeline: PipelineCounters {
            builds: 1,
            ..PipelineCounters::default()
        },
        sampling_caps: SamplingCaps::default(),
        source_sha256,
        imports_sha256,
        run: None,
        storyboard: None,
        delta: None,
        budget: None,
        verify_frames: Some(outcome),
    };
    finish_run(report, workspace)
}

fn build_issues(diagnostics: &[Diagnostic], error: Option<&str>) -> Vec<RuleIssue> {
    let mut issues: Vec<RuleIssue> = diagnostics
        .iter()
        .filter_map(|diagnostic| {
            let (rule_id, severity, suggestion) = match diagnostic.severity {
                DiagnosticSeverity::Error => (
                    "build.error",
                    Severity::Error,
                    "Fix the build error before audit can evaluate the scene.",
                ),
                DiagnosticSeverity::Warning => (
                    "build.warning",
                    Severity::Warning,
                    "Review this build warning; it may explain a downstream build error.",
                ),
                DiagnosticSeverity::Info | DiagnosticSeverity::Hint => return None,
            };
            Some(RuleIssue {
                rule_id,
                severity,
                persistence: crate::review::types::Persistence::Transient,
                scene: diagnostic.scene.clone(),
                time_s: None,
                actors: crate::diagnostics::build_diagnostic_actor(diagnostic)
                    .map(std::borrow::Cow::into_owned)
                    .into_iter()
                    .collect(),
                source_line: diagnostic.location.line,
                message: diagnostic.message.clone(),
                evidence: serde_json::json!({
                    "code": diagnostic.code.to_string(),
                    "phase": format!("{:?}", diagnostic.phase),
                }),
                fix_hint: None,
                waived_by: None,
                suggestion: suggestion.to_string(),
                baseline_state: None,
            })
        })
        .collect();
    if !issues.iter().any(|issue| issue.severity == Severity::Error)
        && let Some(error) = error
    {
        let message = error.strip_prefix("Error: ").unwrap_or(error);
        let source_line = parse_line_from_error_message(message);
        issues.push(RuleIssue {
            rule_id: "build.error",
            severity: Severity::Error,
            persistence: crate::review::types::Persistence::Transient,
            scene: None,
            time_s: None,
            actors: Vec::new(),
            source_line,
            message: message.to_string(),
            evidence: serde_json::json!({}),
            fix_hint: None,
            waived_by: None,
            suggestion: "Fix the build error before audit can evaluate the scene.".to_string(),
            baseline_state: None,
        });
    }
    issues
}

fn parse_line_from_error_message(message: &str) -> Option<usize> {
    let (_, rest) = message.split_once(" at ")?;
    let (line_str, _) = rest.split_once(':')?;
    line_str.trim().parse::<usize>().ok().filter(|&line| line > 0)
}

fn build_target_facts(target: &BuildTarget) -> TargetFacts {
    let dimensions = target.canvas_dimensions();
    TargetFacts {
        camera_shots: collect_camera_shots(target),
        kind: match target {
            BuildTarget::SingleScene(_) => TargetKind::SingleScene,
            BuildTarget::MultiScene(_) => TargetKind::MultiScene,
        },
        duration_s: samples::target_duration_s(target),
        width: dimensions.width,
        height: dimensions.height,
        scenes: collect_target_scenes(target),
    }
}

fn empty_target_facts() -> TargetFacts {
    TargetFacts {
        camera_shots: Vec::new(),
        kind: TargetKind::SingleScene,
        duration_s: 0.0,
        width: 0,
        height: 0,
        scenes: Vec::new(),
    }
}

/// The analyzer can locate expanded actors whose built entity lost its source span.
pub(crate) fn resolve_actor_source_lines(
    analyzer: &animatix_analyzer::Analyzer,
    facts: &mut ReviewFacts,
) {
    for actor in &mut facts.actors {
        if actor.source_line.is_some() {
            continue;
        }
        if let Some((line, _, _, _)) = analyzer.declaration_range(&actor.label) {
            actor.source_line = Some(line + 1);
        }
    }
}

/// Attach render measurements to structural frames and site facts.
fn apply_render_facts(facts: &mut ReviewFacts, render: &RenderFacts) {
    facts.site_rest = render.site_rest.clone();
    facts.render = Some(render.clone());
    for frame in &mut facts.frames {
        frame.ink_fraction = render
            .samples
            .iter()
            .find(|sample| sample.time_s == frame.time_s)
            .map(|sample| sample.ink_fraction);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix_syntax::diagnostics::{DiagnosticCode, DiagnosticPhase};

    #[test]
    fn build_failure_report_preserves_build_warnings_in_summary_and_brief_anchors() {
        let diagnostics = vec![
            Diagnostic::warning(
                DiagnosticCode::DuplicateLabel,
                DiagnosticPhase::Build,
                "duplicate actor label `card` shadows an earlier declaration",
            ),
            Diagnostic::error(
                DiagnosticCode::UnknownTargetPath,
                DiagnosticPhase::Build,
                "unknown target path `card.title`",
            ),
        ];
        let options = ReviewOptions {
            policy: crate::review::types::Policy::Default,
            samples: crate::review::types::SampleSpec::Auto,
            max_frames: 24,
            tier: AuditTier::Fast,
            facts_only: false,
            detail: Detail::Summary,
            fail_on: crate::review::types::FailOn::Error,
            times: None,
            display_width: None,
            min_text_height: None,
            anchors: 10,
            candidates: false,
            delta: None,
            budget: None,
            update_budget: false,
            storyboard: None,
            run_dir: None,
            verify_frames: None,
            scene: None,
        };
        let report = build_failure_report(
            Path::new("broken.amx"),
            "audit",
            &options,
            None,
            &diagnostics,
            None,
            String::new(),
            BTreeMap::new(),
            None,
        )
        .expect("build failure report");

        assert_eq!(report.failed_stage, Some("build"));
        assert_eq!(report.summary.errors, 1);
        assert_eq!(report.summary.warnings, 1);

        let brief = report.to_brief_json(10, false);
        assert_eq!(brief["failed_stage"], "build");
        assert_eq!(brief["summary"]["errors"], 1);
        assert_eq!(brief["summary"]["warnings"], 1);

        let anchors = brief["anchors"].as_array().expect("anchors");
        assert_eq!(anchors.len(), 2);
        assert_eq!(anchors[0]["code"], "build.error");
        assert_eq!(anchors[0]["severity"], "error");
        assert_eq!(anchors[1]["code"], "build.warning");
        assert_eq!(anchors[1]["severity"], "warning");
        assert!(
            anchors[1]["message"]
                .as_str()
                .is_some_and(|msg| msg.contains("duplicate actor label")),
            "unexpected warning anchor: {anchors:?}"
        );
    }
}
