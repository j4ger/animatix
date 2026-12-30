//! Audit orchestration and report serialization.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::facts::{FrameFact, TargetFacts};
use super::rule_meta::AuditTier;
use super::run_state::{BestRound, RunOutcome};
use super::types::{
    Detail, FailOn, FixHint, PipelineCounters, RenderFacts, RenderStatus, RuleIssue, SamplingCaps,
    Severity, SuppressedFinding, VerifyFramesOutcome,
};

const DOC_HINT: &str = "docs/audit.md";

/// Within the same severity, rank high-signal collision and visibility rules
/// ahead of routine informational noise so `--candidates` keeps actionable
/// findings inside the top `anchors` window.
fn brief_rule_priority(rule_id: &str) -> u8 {
    match rule_id {
        "spatial.clearance"
        | "text.occluded"
        | "text.occluded-full"
        | "text.overflow"
        | "entrance.orphan-text"
        | "actor.clipped" => 0,
        "overlap.undeclared"
        | "overlap.cluster"
        | "connector.border-clearance"
        | "plot.empty-path"
        | "text.small-at-display"
        | "text.low-opacity" => 1,
        "overlap.explained"
        | "beat.static-structural"
        | "beat.static"
        | "keyframe.redundant"
        | "layout.marker-unused" => 3,
        _ => 2,
    }
}

fn fix_json(fix: &FixHint) -> serde_json::Value {
    serde_json::json!({
        "kind": fix.kind,
        "target": fix.target,
        "source_line": fix.source_line,
        "snippet": fix.snippet,
        "marker": fix.marker,
        "applicability": fix.applicability.unwrap_or("none"),
    })
}

fn scene_json(scene: &super::facts::TargetSceneFacts) -> serde_json::Value {
    serde_json::json!({
        "name": scene.name,
        "start_s": scene.start_s,
        "duration_s": scene.duration_s,
        "transition": scene.transition.as_ref().map(|transition| serde_json::json!({
            "id": transition.id,
            "duration_ms": transition.duration_ms,
        })),
        "cues": scene.cues.iter().map(|cue| serde_json::json!({
            "name": cue.name,
            "local_time_s": cue.local_time_s,
            "global_time_s": cue.global_time_s,
        })).collect::<Vec<_>>(),
    })
}

fn best_round_json(best: &BestRound) -> serde_json::Value {
    serde_json::json!({
        "round": best.round,
        "errors": best.errors,
        "warnings": best.warnings,
        "source_snapshot": best.source_snapshot,
    })
}

fn suppressed_json(finding: &SuppressedFinding) -> serde_json::Value {
    serde_json::json!({
        "code": finding.code,
        "scene": finding.scene,
        "target": finding.target,
        "reason": finding.reason,
    })
}

fn verify_frames_json(outcome: &VerifyFramesOutcome) -> serde_json::Value {
    serde_json::json!({
        "status": if outcome.error.is_some() { "failed" } else { "passed" },
        "receipt_path": outcome.receipt_path.display().to_string(),
        "output_dir": outcome.output_dir.display().to_string(),
        "fps": outcome.fps,
        "frame_count": outcome.frames.len(),
        "plan_sha256": outcome.plan_sha256,
        "frames": outcome.frames,
        "error": outcome.error,
    })
}

/// A complete audit run.
pub(crate) struct AuditReport {
    /// Input path as given on the command line.
    pub input: String,
    pub kind: &'static str,
    pub fail_on: FailOn,
    pub target: TargetFacts,
    pub render: RenderFacts,
    pub sample_times_s: Vec<f64>,
    pub frames: Vec<FrameFact>,
    pub findings: Vec<RuleIssue>,
    pub summary: Summary,
    /// Rule checks skipped because a tier was unavailable.
    pub skipped: usize,
    /// Findings withheld by root-cause suppression.
    pub suppressed: Vec<SuppressedFinding>,
    pub coverage: Coverage,
    /// Stage that stopped the pipeline before evaluation, if any.
    pub failed_stage: Option<&'static str>,
    pub pipeline: PipelineCounters,
    pub sampling_caps: SamplingCaps,
    pub source_sha256: String,
    pub imports_sha256: BTreeMap<String, String>,
    pub run: Option<RunOutcome>,
    pub storyboard: Option<PathBuf>,
    pub delta: Option<crate::review::delta::DeltaReport>,
    pub budget: Option<crate::review::budget::BudgetReport>,
    /// Frame-evidence capture requested with `--verify-frames`.
    pub verify_frames: Option<VerifyFramesOutcome>,
}

impl AuditReport {
    pub(crate) fn exit_code(&self, fail_on: FailOn) -> i32 {
        if self.failed_stage.is_some()
            || self.verify_frames.as_ref().is_some_and(|verify| verify.error.is_some())
        {
            return 2;
        }
        if self.budget.as_ref().is_some_and(|budget| !budget.exceeded.is_empty()) {
            return 1;
        }
        // Delta fails on new findings; budget still tracks existing debt.
        let (errors, warnings) = self.effective_counts();
        match fail_on {
            FailOn::Error if errors > 0 => 1,
            FailOn::Warning if errors + warnings > 0 => 1,
            FailOn::Error | FailOn::Warning | FailOn::Never => 0,
        }
    }

    /// True when the run passes under its configured exit policy, budget, and
    /// pipeline stage checks (always aligned with `exit_code(self.fail_on) == 0`).
    pub(crate) fn passed(&self) -> bool {
        self.exit_code(self.fail_on) == 0
    }

    fn effective_counts(&self) -> (usize, usize) {
        match &self.delta {
            Some(delta) => (delta.new_errors, delta.new_warnings),
            None => (self.summary.errors, self.summary.warnings),
        }
    }

    /// Concise machine/agent directive for the next repair step.
    pub(crate) fn next_action(&self) -> &'static str {
        if self.failed_stage == Some("verify_frames") {
            return "fix_verify_frames";
        }
        if self.failed_stage.is_some() {
            return "fix_build";
        }
        if let Some(run) = &self.run
            && (self.summary.errors, self.summary.warnings)
                > (run.best_round.errors, run.best_round.warnings)
        {
            return "rollback_best_round";
        }
        let (errors, warnings) = self.effective_counts();
        if errors > 0 {
            "fix_errors"
        } else if warnings > 0 {
            "fix_warnings"
        } else if self.render.gpu_unavailable || self.render.tier == AuditTier::Fast {
            "visual_review"
        } else {
            "pass"
        }
    }

    /// Serialize the stable JSON report schema. `--detail` only shortens the
    /// text report; JSON consumers always receive the complete frame list.
    pub(crate) fn to_json(&self, _detail: Detail) -> serde_json::Value {
        let findings: Vec<serde_json::Value> = self
            .findings
            .iter()
            .map(|issue| {
                serde_json::json!({
                    "code": issue.rule_id,
                    "severity": issue.severity.as_str(),
                    "persistence": match issue.persistence {
                        crate::review::types::Persistence::Transient => "transient",
                        crate::review::types::Persistence::Held => "held",
                    },
                    "scene": issue.scene,
                    "time_s": issue.time_s,
                    "actor": issue.actor_display(),
                    "source_line": issue.source_line,
                    "message": issue.message,
                    "evidence": issue.evidence,
                    "anchor": {
                        "time_s": issue.time_s,
                        "frame_path": issue.evidence.get("frame_path"),
                        "crop_path": issue.evidence.get("crop_path"),
                        "annotated_path": issue.evidence.get("annotated_path"),
                        "display_frame_path": issue.evidence.get("display_frame_path"),
                    },
                    "fix": issue.fix_hint.as_ref().map(fix_json),
                    "waived_by": issue.waived_by,
                    "suggestion": issue.suggestion,
                    "baseline_state": issue.baseline_state,
                })
            })
            .collect();
        let frames: Vec<serde_json::Value> =
            self.frames.iter().map(|f| frame_json(f, Some(&self.render))).collect();
        serde_json::json!({
            "schema_version": 5,
            "kind": self.kind,
            "input": self.input,
            "passed": self.passed(),
            "failed_stage": self.failed_stage,
            "next_action": self.next_action(),
            "target": {
                "kind": self.target.kind.as_str(),
                "duration_s": self.target.duration_s,
                "canvas_size": [self.target.width, self.target.height],
                "camera_shots": self.target.camera_shots.iter().map(camera_shot_json).collect::<Vec<_>>(),
                "scenes": self.target.scenes.iter().map(scene_json).collect::<Vec<_>>(),
            },
            "render": {
                "status": self.render.status.as_str(),
                "reason": self.render.reason,
                "requested_tier": self.render.requested_tier.as_str(),
                "tier": self.render.tier.as_str(),
                "gpu_unavailable": self.render.gpu_unavailable,
                "deep_probes_used": self.render.deep_probes_used,
                "deep_probes_budget": self.render.deep_probes_budget,
            },
            "pipeline": self.pipeline.json(),
            "sampling_caps": self.sampling_caps.json(),
            "sample_times_s": self.sample_times_s,
            "frames": frames,
            "coverage": {
                "structural": self.coverage.structural,
                "render": self.coverage.render,
                "complete": self.coverage.complete,
                "skipped_rules": self.coverage.skipped_rules,
                "skipped_rule_reasons": self.coverage.skipped_rule_reasons,
                "checks_run": self.coverage.checks_run,
                "checks_skipped": self.coverage.checks_skipped,
                "evidence": self.coverage.evidence,
            },
            "source_sha256": self.source_sha256,
            "imports_sha256": self.imports_sha256,
            "run": self.run.as_ref().map(|run| serde_json::json!({
                "run_dir": run.run_dir.display().to_string(),
                "receipt_path": run.receipt_path.display().to_string(),
                "round": run.round,
                "best_round": best_round_json(&run.best_round),
            })),
            "storyboard": self.storyboard.as_ref().map(|path| path.display().to_string()),
            "findings": findings,
            "summary": {
                "errors": self.summary.errors,
                "warnings": self.summary.warnings,
                "infos": self.summary.infos,
                "candidates": self.summary.candidates,
                "skipped": self.skipped,
                "waived": self.summary.waived,
                "suppressed": self.suppressed.len(),
                "new_since_prev": self.delta.as_ref().map_or(0, |delta| delta.new),
            },
            "suppressed": self.suppressed.iter().map(suppressed_json).collect::<Vec<_>>(),
            "delta": self.delta.as_ref().map(|d| serde_json::json!({
                "baseline": d.baseline,
                "new": d.new,
                "resolved": d.resolved,
                "unchanged": d.unchanged,
                "new_errors": d.new_errors,
                "new_warnings": d.new_warnings,
            })),
            "budget": self.budget.as_ref().map(|b| serde_json::json!({
                "path": b.path,
                "exceeded": b.exceeded.iter().map(|e| serde_json::json!({
                    "file": e.file,
                    "code": e.code,
                    "count": e.count,
                    "allowed": e.allowed,
                })).collect::<Vec<_>>(),
                "updated": b.updated,
            })),
            "verify_frames": self.verify_frames.as_ref().map(verify_frames_json),
        })
    }

    /// Serialize the brief JSON report schema: bounded "where to look" anchors.
    pub(crate) fn to_brief_json(
        &self,
        anchors_limit: usize,
        include_candidates: bool,
    ) -> serde_json::Value {
        #[derive(serde::Serialize)]
        struct BriefAnchor<'a> {
            code: &'static str,
            severity: &'static str,
            #[serde(skip_serializing_if = "Option::is_none")]
            target: Option<std::borrow::Cow<'a, str>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            time_s: Option<f64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            source_line: Option<usize>,
            message: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            frame: Option<&'a serde_json::Value>,
            #[serde(skip_serializing_if = "Option::is_none")]
            crop: Option<&'a serde_json::Value>,
            #[serde(skip_serializing_if = "Option::is_none")]
            annotated: Option<&'a serde_json::Value>,
            #[serde(skip_serializing_if = "Option::is_none")]
            baseline_state: Option<&'a str>,
            waived_by: Option<&'a str>,
            fix: Option<serde_json::Value>,
        }

        #[derive(serde::Serialize)]
        struct BriefReport<'a> {
            schema_version: u32,
            kind: &'static str,
            passed: bool,
            #[serde(skip_serializing_if = "Option::is_none")]
            failed_stage: Option<&'static str>,
            tier: &'static str,
            requested_tier: &'static str,
            gpu_unavailable: bool,
            doc_hint: &'static str,
            pipeline: serde_json::Value,
            round: usize,
            #[serde(skip_serializing_if = "Option::is_none")]
            run_dir: Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            receipt_path: Option<String>,
            source_sha256: &'a str,
            imports_sha256: &'a BTreeMap<String, String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            best_round: Option<serde_json::Value>,
            summary: serde_json::Value,
            #[serde(skip_serializing_if = "Option::is_none")]
            storyboard: Option<String>,
            anchors: Vec<BriefAnchor<'a>>,
            omitted: usize,
            next_action: &'static str,
            suppressed_count: usize,
            suppressed: Vec<serde_json::Value>,
            #[serde(skip_serializing_if = "Option::is_none")]
            delta: Option<serde_json::Value>,
            #[serde(skip_serializing_if = "Option::is_none")]
            budget: Option<serde_json::Value>,
            #[serde(skip_serializing_if = "Option::is_none")]
            verify_frames: Option<serde_json::Value>,
        }

        let is_new = |issue: &RuleIssue| issue.baseline_state.as_deref() == Some("new");
        let has_image = |issue: &RuleIssue| issue.evidence.get("crop_path").is_some();
        let mut sorted: Vec<&RuleIssue> = self
            .findings
            .iter()
            .filter(|issue| {
                include_candidates
                    || issue.severity != Severity::Info
                    || issue.waived_by.is_some()
                    || super::rule_meta::is_surface_by_default(issue.rule_id)
            })
            .collect();
        sorted.sort_by(|a, b| {
            is_new(b)
                .cmp(&is_new(a))
                .then_with(|| b.severity.cmp(&a.severity))
                .then_with(|| brief_rule_priority(a.rule_id).cmp(&brief_rule_priority(b.rule_id)))
                .then_with(|| has_image(b).cmp(&has_image(a)))
                .then_with(|| {
                    a.time_s.unwrap_or(f64::INFINITY).total_cmp(&b.time_s.unwrap_or(f64::INFINITY))
                })
                .then_with(|| a.rule_id.cmp(b.rule_id))
        });
        let total = sorted.len();
        let delta_active = self.delta.is_some();
        let anchors: Vec<BriefAnchor<'_>> = sorted
            .into_iter()
            .take(anchors_limit)
            .map(|issue| BriefAnchor {
                code: issue.rule_id,
                severity: issue.severity.as_str(),
                target: issue.actor_display(),
                scene: issue.scene.as_deref(),
                time_s: issue.time_s,
                source_line: issue.source_line,
                message: &issue.message,
                frame: issue.evidence.get("frame_path").filter(|v| !v.is_null()),
                crop: issue.evidence.get("crop_path").filter(|v| !v.is_null()),
                annotated: issue.evidence.get("annotated_path").filter(|v| !v.is_null()),
                baseline_state: if delta_active {
                    issue.baseline_state.as_deref()
                } else {
                    None
                },
                waived_by: issue.waived_by.as_deref(),
                fix: issue.fix_hint.as_ref().map(fix_json),
            })
            .collect();
        let brief = BriefReport {
            schema_version: 5,
            kind: "audit.brief",
            passed: self.passed(),
            failed_stage: self.failed_stage,
            tier: self.render.tier.as_str(),
            requested_tier: self.render.requested_tier.as_str(),
            gpu_unavailable: self.render.gpu_unavailable,
            doc_hint: DOC_HINT,
            pipeline: self.pipeline.json(),
            round: self.run.as_ref().map_or(0, |run| run.round),
            run_dir: self.run.as_ref().map(|run| run.run_dir.display().to_string()),
            receipt_path: self.run.as_ref().map(|run| run.receipt_path.display().to_string()),
            source_sha256: &self.source_sha256,
            imports_sha256: &self.imports_sha256,
            best_round: self.run.as_ref().map(|run| best_round_json(&run.best_round)),
            summary: {
                let mut info_counts: BTreeMap<&str, usize> = BTreeMap::new();
                for issue in &self.findings {
                    if issue.severity == Severity::Info && issue.waived_by.is_none() {
                        *info_counts.entry(issue.rule_id).or_default() += 1;
                    }
                }
                let mut map = serde_json::Map::new();
                map.insert("errors".into(), serde_json::json!(self.summary.errors));
                map.insert("warnings".into(), serde_json::json!(self.summary.warnings));
                map.insert("infos".into(), serde_json::json!(self.summary.infos));
                map.insert("candidates".into(), serde_json::json!(self.summary.candidates));
                map.insert("skipped".into(), serde_json::json!(self.skipped));
                map.insert("waived".into(), serde_json::json!(self.summary.waived));
                map.insert("suppressed".into(), serde_json::json!(self.suppressed.len()));
                map.insert(
                    "new_since_prev".into(),
                    serde_json::json!(self.delta.as_ref().map_or(0, |delta| delta.new)),
                );
                if !info_counts.is_empty() {
                    map.insert("info_counts".into(), serde_json::json!(info_counts));
                }
                serde_json::Value::Object(map)
            },
            storyboard: self.storyboard.as_ref().map(|path| path.display().to_string()),
            anchors,
            omitted: total.saturating_sub(anchors_limit),
            next_action: self.next_action(),
            suppressed_count: self.suppressed.len(),
            suppressed: self.suppressed.iter().map(suppressed_json).collect(),
            delta: self.delta.as_ref().map(|d| {
                serde_json::json!({
                    "baseline": d.baseline,
                    "new": d.new,
                    "resolved": d.resolved,
                    "unchanged": d.unchanged,
                    "new_errors": d.new_errors,
                    "new_warnings": d.new_warnings,
                })
            }),
            budget: self.budget.as_ref().map(|b| {
                serde_json::json!({
                    "path": b.path,
                    "exceeded": b.exceeded.iter().map(|e| serde_json::json!({
                        "file": e.file,
                        "code": e.code,
                        "count": e.count,
                        "allowed": e.allowed,
                    })).collect::<Vec<_>>(),
                    "updated": b.updated,
                })
            }),
            verify_frames: self.verify_frames.as_ref().map(verify_frames_json),
        };
        serde_json::to_value(brief).expect("brief report serializes to JSON")
    }

    /// Print the text report.
    pub(crate) fn print_text(&self, detail: Detail, include_candidates: bool) {
        println!("audit: {}", self.input);
        println!(
            "target: {}, {:.2}s, {}x{}",
            self.target.kind.as_str(),
            self.target.duration_s,
            self.target.width,
            self.target.height
        );
        println!(
            "render: {} (requested {}, executed {}) ({})",
            self.render.status.as_str(),
            self.render.requested_tier.as_str(),
            self.render.tier.as_str(),
            self.render.reason
        );
        if let Some(stage) = self.failed_stage {
            println!("failed_stage: {stage}");
        }
        if let Some(verify) = &self.verify_frames {
            match &verify.error {
                Some(error) => println!("verify_frames: failed ({error})"),
                None => println!(
                    "verify_frames: {} frame(s) at {} fps -> {}",
                    verify.frames.len(),
                    verify.fps,
                    verify.output_dir.display()
                ),
            }
            println!("verify_frames_receipt: {}", verify.receipt_path.display());
        }
        println!(
            "summary: {} error(s), {} warning(s), {} info(s), {} skipped, {} waived, {} suppressed",
            self.summary.errors,
            self.summary.warnings,
            self.summary.infos,
            self.skipped,
            self.summary.waived,
            self.suppressed.len()
        );
        println!("next_action: {}", self.next_action());
        if let Some(run) = &self.run {
            println!(
                "run: {} round {} (best round {}: {} error(s), {} warning(s))",
                run.run_dir.display(),
                run.round,
                run.best_round.round,
                run.best_round.errors,
                run.best_round.warnings
            );
        }
        if let Some(delta) = &self.delta {
            println!(
                "delta: new={}, resolved={}, unchanged={}",
                delta.new, delta.resolved, delta.unchanged
            );
        }
        if let Some(budget) = &self.budget {
            if !budget.exceeded.is_empty() {
                println!("budget: exceeded for {} codes", budget.exceeded.len());
            } else if budget.updated {
                println!("budget: updated");
            }
        }
        if detail == Detail::Full {
            for frame in &self.frames {
                println!("  frame {:.3}s [{}] cast={}", frame.time_s, frame.scene, frame.cast);
            }
        }
        if self.findings.is_empty() {
            println!("findings: none");
            return;
        }
        for finding in &self.findings {
            if !include_candidates
                && finding.severity == Severity::Info
                && !super::rule_meta::is_surface_by_default(finding.rule_id)
            {
                continue;
            }
            let time = finding
                .time_s
                .map(|time| format!("{time:.2}s"))
                .unwrap_or_else(|| "-".to_string());
            let actor_display = finding.actor_display();
            let actor = actor_display.as_deref().unwrap_or("-");
            let line = finding
                .source_line
                .map(|line| format!("L{line}"))
                .unwrap_or_else(|| "L-".to_string());
            println!(
                "  [{}] {} @ {} {} {}: {}",
                finding.severity.as_str(),
                finding.rule_id,
                time,
                actor,
                line,
                finding.message
            );
            if detail == Detail::Full {
                println!("      suggestion: {}", finding.suggestion);
            }
        }
    }
}

fn write_display_evidence(
    dir: &Path,
    image: &image::RgbaImage,
    width: u32,
    sample: usize,
    time_s: f64,
) -> Option<PathBuf> {
    let height = (f64::from(image.height()) * f64::from(width) / f64::from(image.width()))
        .round()
        .max(1.0);
    // Bound the allocation for exceptionally wide displays.
    if u64::from(width).saturating_mul(height as u64) > 67_108_864 {
        tracing::warn!("Display evidence is too large to rasterize at {width} px");
        return None;
    }
    let display =
        image::imageops::resize(image, width, height as u32, image::imageops::FilterType::Triangle);
    let path = dir.join(format!("review_{sample:04}_{time_s:.2}s.display-{width}.png"));
    display.save(&path).ok().map(|()| path)
}

pub(crate) fn write_evidence(
    dir: &Path,
    findings: &mut [RuleIssue],
    render: &RenderFacts,
    include_candidates: bool,
) {
    if render.status != RenderStatus::Rendered {
        return;
    }
    if std::fs::create_dir_all(dir).is_err() {
        tracing::warn!("cannot create evidence directory {}", dir.display());
        return;
    }
    let mut display_paths = std::collections::HashMap::new();
    let mut frame_paths: std::collections::HashMap<usize, PathBuf> =
        std::collections::HashMap::new();
    for (finding_index, finding) in findings.iter_mut().enumerate() {
        // Include Info crops only when --candidates is requested.
        if finding.severity < Severity::Warning && !include_candidates {
            continue;
        }
        let Some(time_s) = finding.time_s else {
            continue;
        };
        // Structural probes may lack a rendered frame. Attribute crops to the
        // nearest rendered time, not the finding time.
        let nearest = render.samples.iter().enumerate().min_by(|(_, a), (_, b)| {
            (a.time_s - time_s).abs().total_cmp(&(b.time_s - time_s).abs())
        });
        let Some((idx, sample)) = nearest else {
            continue;
        };
        let Some((_, rendered)) = render.frames.get(idx) else {
            continue;
        };
        let frame_time_s = sample.time_s;
        let frame_path = if let Some(path) = frame_paths.get(&idx) {
            path.clone()
        } else {
            let Some(frame_image) = frame_image(rendered) else {
                continue;
            };
            let path = dir.join(format!("review_{idx:04}_{frame_time_s:.2}s.png"));
            if frame_image.save(&path).is_err() {
                continue;
            }
            frame_paths.insert(idx, path.clone());
            path
        };
        let Some(img) = frame_image(rendered) else {
            continue;
        };

        if finding.rule_id == "text.small-at-display"
            && let Some(width) =
                finding.evidence.get("display_width_px").and_then(|value| value.as_u64())
            && let Ok(width) = u32::try_from(width)
            && let Some(path) = display_paths
                .entry((idx, width))
                .or_insert_with(|| write_display_evidence(dir, &img, width, idx, frame_time_s))
        {
            finding.evidence["display_frame_path"] = serde_json::json!(path);
        }

        let bounds = crop_bounds(&finding.evidence);

        if let Some([x0, y0, x1, y1]) = bounds {
            let mut annotated = img.clone();
            let red = image::Rgba([255, 59, 48, 255]);
            let w = annotated.width() as i32;
            let h = annotated.height() as i32;

            for thickness in 0..2 {
                for x in x0.saturating_sub(thickness).max(0)..x1.saturating_add(thickness).min(w) {
                    for y in [
                        y0.saturating_sub(thickness),
                        y1.saturating_add(thickness).saturating_sub(1),
                    ] {
                        if y >= 0 && y < h {
                            annotated.put_pixel(x as u32, y as u32, red);
                        }
                    }
                }
                for y in y0.saturating_sub(thickness).max(0)..y1.saturating_add(thickness).min(h) {
                    for x in [
                        x0.saturating_sub(thickness),
                        x1.saturating_add(thickness).saturating_sub(1),
                    ] {
                        if x >= 0 && x < w {
                            annotated.put_pixel(x as u32, y as u32, red);
                        }
                    }
                }
            }

            let safe_code = finding.rule_id.replace(['.', '-'], "_");
            let annotated_name =
                format!("{safe_code}_{finding_index:04}_{frame_time_s:.2}s.annotated.png");
            let annotated_path = dir.join(&annotated_name);
            if annotated.save(&annotated_path).is_ok()
                && let serde_json::Value::Object(ref mut map) = finding.evidence
            {
                map.insert("annotated_path".to_string(), serde_json::json!(annotated_path));
            }

            let cx0 = x0.saturating_sub(16).max(0) as u32;
            let cy0 = y0.saturating_sub(16).max(0) as u32;
            let cx1 = x1.saturating_add(16).min(img.width() as i32).max(0) as u32;
            let cy1 = y1.saturating_add(16).min(img.height() as i32).max(0) as u32;

            let width = cx1.saturating_sub(cx0);
            let height = cy1.saturating_sub(cy0);

            if width > 0 && height > 0 {
                let crop = image::imageops::crop_imm(&img, cx0, cy0, width, height).to_image();
                let crop_name = format!("{safe_code}_{finding_index:04}_{frame_time_s:.2}s.png");
                let crop_path = dir.join(&crop_name);
                if crop.save(&crop_path).is_ok()
                    && let serde_json::Value::Object(ref mut map) = finding.evidence
                {
                    map.insert("crop_path".to_string(), serde_json::json!(crop_path));
                    map.insert("frame_path".to_string(), serde_json::json!(frame_path));
                    map.insert("frame_time_s".to_string(), serde_json::json!(frame_time_s));
                }
            }
        }
    }
}

fn frame_image(frame: &animatix_render::offscreen::RenderedFrame) -> Option<image::RgbaImage> {
    image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.to_vec())
}

pub(crate) fn camera_shot_json(entry: &super::facts::ReviewCameraShot) -> serde_json::Value {
    let shot = &entry.info;
    use animatix::timeline::CameraShotSubject;
    use serde_json::json;
    let subject = match &shot.subject {
        CameraShotSubject::Follow { target } => json!({"kind": "follow", "target": target}),
        CameraShotSubject::Frame {
            targets,
            padding,
            max_zoom,
        } => json!({"kind": "frame", "targets": targets, "padding": padding, "max_zoom": max_zoom}),
    };
    json!({"scene": entry.scene, "scene_end_ms": entry.scene_end_ms,
        "start_ms": entry.offset_ms + shot.start_ms, "end_ms": entry.offset_ms + shot.end_ms, "ramp": shot.ramp,
        "smooth_ms": shot.smooth_ms, "ease": shot.easing, "subject": subject})
}

fn frame_json(frame: &FrameFact, render: Option<&RenderFacts>) -> serde_json::Value {
    let sample = render.and_then(|r| r.samples.iter().find(|s| s.time_s == frame.time_s));

    let actor_ink: serde_json::Map<String, serde_json::Value> = sample
        .map(|s| {
            s.actor_ink
                .iter()
                .map(|((scene, label), &ink)| (format!("{scene}:{label}"), serde_json::json!(ink)))
                .collect()
        })
        .unwrap_or_default();

    serde_json::json!({
        "time_s": frame.time_s,
        "scene": frame.scene,
        "cast": frame.cast,
        "ink_fraction": sample.map(|s| s.ink_fraction),
        "changed_from_prev": sample.and_then(|s| s.changed_from_prev),
        "actor_ink": actor_ink,
        "camera_follow_aim": frame.camera_follow_aim,
        "camera_follow_anchor": frame.camera_follow_points.map(|points| points.anchor),
        "camera_follow_actual": frame.camera_follow_points.map(|points| points.actual),
        "actors": frame.actors.iter().map(|a| serde_json::json!({
            "actor_id": a.actor_id,
            "entity_index": a.entity_index,
            "actor_type": a.actor_type,
            "shared_id": a.shared_id,
            "generated_by": a.generated_by,
            "label": a.label,
            "content": a.content.as_ref().map(|c| c.to_json()),
            "bounds": a.bounds.map(|bounds| bounds.coordinates()),
            "opacity": a.opacity,
            "on_frame_fraction": a.on_frame_fraction,
            "draw_commands": a.draw_commands,
            "path_segments": a.path_segments,
            "text_at_display": a.text_at_display.as_ref().map(|text| serde_json::json!({
                "width_px": text.width_px,
                "bounds_height_px": text.bounds_height_px,
                "role": text.role,
            })),
            "spatial_render": a.spatial_render.as_ref().map(|info| serde_json::json!({
                "render_path": info.render_path,
                "fallback_reason": info.fallback_reason,
                "viewport_bounds": info.viewport_bounds,
                "clip_viewport": info.clip_viewport,
            })),
        })).collect::<Vec<_>>(),
    })
}

#[derive(Clone, Debug)]
pub(crate) struct Summary {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
    pub candidates: usize,
    pub waived: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Coverage {
    pub structural: &'static str,
    pub render: &'static str,
    pub evidence: &'static str,
    pub complete: bool,
    pub skipped_rules: Vec<String>,
    pub skipped_rule_reasons: BTreeMap<String, String>,
    pub checks_run: usize,
    pub checks_skipped: usize,
}

/// Union `bounds` or `bounds_a`/`bounds_b` in frame pixels. Read as `f64` so
/// JSON floats such as `230.0` still produce crops.
fn crop_bounds(evidence: &serde_json::Value) -> Option<[i32; 4]> {
    fn rect(value: &serde_json::Value) -> Option<[i32; 4]> {
        let arr = value.as_array()?;
        let num = |v: &serde_json::Value| v.as_f64().or_else(|| v.as_i64().map(|n| n as f64));
        Some([
            num(arr.first()?)? as i32,
            num(arr.get(1)?)? as i32,
            num(arr.get(2)?)? as i32,
            num(arr.get(3)?)? as i32,
        ])
    }
    if let Some(bounds) = evidence.get("bounds") {
        return rect(bounds);
    }
    match (evidence.get("bounds_a").and_then(rect), evidence.get("bounds_b").and_then(rect)) {
        (Some(a), Some(b)) => Some([
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
