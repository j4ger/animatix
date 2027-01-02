//! Static audit rule metadata shared by evaluation, waivers, and docs checks.

use crate::review::types::{Policy, Severity};

/// Internal cost tier (`--no-gpu` runs Fast; default runs Fast fail-fast then Visual; `--deep` adds paint probes).
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Default,
    clap::ValueEnum,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum AuditTier {
    Fast,
    #[default]
    Visual,
    Deep,
}

impl AuditTier {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Visual => "visual",
            Self::Deep => "deep",
        }
    }

    pub(crate) fn includes(self, rule_tier: Self) -> bool {
        match self {
            Self::Fast => rule_tier == Self::Fast,
            Self::Visual => rule_tier != Self::Deep,
            Self::Deep => true,
        }
    }
}

/// One row in the audit rule registry.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RuleMeta {
    pub id: &'static str,
    pub default_severity: Severity,
    pub tier: AuditTier,
    pub waivable: bool,
    /// Policy profile that enables this rule, or `None` for every profile.
    pub policy: Option<Policy>,
    /// Whether an Info-level finding surfaces in default brief/human output without `--candidates`.
    pub surface_by_default: bool,
}

/// Every rule emitted by `review::rules::evaluate`.
///
/// Keep this list in sync with `docs/audit.md`; the test below parses the
/// documented catalog so a severity or naming change cannot drift silently.
pub(crate) static RULE_META: &[RuleMeta] = &[
    RuleMeta {
        id: "build.never-revealed",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "build.occluded-by-backdrop",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "scene.duration",
        default_severity: Severity::Error,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "actor.draw-missing",
        default_severity: Severity::Error,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "text.small-at-display",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "entrance.orphan-text",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "entrance.fade-only-scene",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "entrance.hard-cut-mid-scene",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "audio.tail-buffer",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "text.low-opacity",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "connector.border-clearance",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: false,
    },
    RuleMeta {
        id: "plot.empty-path",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "actor.opacity-never-positive",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "actor.never-on-frame",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "transition.overlap",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "spatial.clearance",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: false,
    },
    RuleMeta {
        id: "actor.clipped",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "overlap.undeclared",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: false,
    },
    RuleMeta {
        id: "overlap.cluster",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: false,
    },
    RuleMeta {
        id: "overlap.explained",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: false,
    },
    RuleMeta {
        id: "text.overflow",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "text.raw-math-syntax",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "entrance.not-visible",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "keyframe.redundant",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: false,
    },
    RuleMeta {
        id: "beat.static-structural",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: false,
    },
    RuleMeta {
        id: "layout.marker-invalid",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "layout.marker-abuse",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "layout.marker-unused",
        default_severity: Severity::Info,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "layout.platform-safe-area",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: true,
        policy: Some(Policy::Shorts),
        surface_by_default: true,
    },
    RuleMeta {
        id: "layout.alignment-drift",
        default_severity: Severity::Warning,
        tier: AuditTier::Fast,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "frame.blank",
        default_severity: Severity::Warning,
        tier: AuditTier::Visual,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "beat.static",
        default_severity: Severity::Info,
        tier: AuditTier::Visual,
        waivable: false,
        policy: None,
        surface_by_default: false,
    },
    RuleMeta {
        id: "transition.endpoint",
        default_severity: Severity::Warning,
        tier: AuditTier::Visual,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "rest.ink-floor",
        default_severity: Severity::Warning,
        tier: AuditTier::Visual,
        waivable: false,
        policy: Some(Policy::Site),
        surface_by_default: true,
    },
    RuleMeta {
        id: "rest.cast-erased",
        default_severity: Severity::Warning,
        tier: AuditTier::Visual,
        waivable: false,
        policy: Some(Policy::Site),
        surface_by_default: true,
    },
    RuleMeta {
        id: "actor.ink-missing",
        default_severity: Severity::Error,
        tier: AuditTier::Deep,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "actor.reveal-missing",
        default_severity: Severity::Warning,
        tier: AuditTier::Deep,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "text.occluded",
        default_severity: Severity::Warning,
        tier: AuditTier::Deep,
        waivable: true,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "text.occluded-full",
        default_severity: Severity::Warning,
        tier: AuditTier::Deep,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
];

/// Codes that are gates rather than evaluator findings. They are still
/// non-waivable, but they do not participate in rule coverage counts.
#[cfg(test)]
pub(crate) const GATE_CODES: &[&str] = &["build.error", "baseline.mismatch"];

/// Declarative source assertions (`// audit: assert-*`), active only when authored.
pub(crate) static ASSERTION_RULE_META: &[RuleMeta] = &[
    RuleMeta {
        id: "assert.instance-count",
        default_severity: Severity::Error,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
    RuleMeta {
        id: "assert.min-gap",
        default_severity: Severity::Error,
        tier: AuditTier::Fast,
        waivable: false,
        policy: None,
        surface_by_default: true,
    },
];

pub(crate) fn rule_meta(id: &str) -> Option<&'static RuleMeta> {
    RULE_META.iter().chain(ASSERTION_RULE_META.iter()).find(|meta| meta.id == id)
}

/// Severity from the registry. Every emitted rule must have a metadata row;
/// an unknown id is a programming error rather than a silent severity change.
pub(crate) fn rule_severity(id: &'static str) -> Severity {
    debug_assert!(rule_meta(id).is_some(), "audit rule `{id}` is missing from RULE_META");
    rule_meta(id).map_or(Severity::Warning, |meta| meta.default_severity)
}

/// Whether a waiver may target this code. Gate codes are always non-waivable.
pub(crate) fn is_waivable(code: &str) -> bool {
    rule_meta(code).is_some_and(|meta| meta.waivable)
}

/// Whether an Info-level finding for `code` surfaces in default brief/human output.
pub(crate) fn is_surface_by_default(code: &str) -> bool {
    rule_meta(code).is_some_and(|meta| meta.surface_by_default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Debug)]
    struct DocumentedRule {
        severity: Severity,
        waivable: bool,
        tier: Option<AuditTier>,
    }

    fn documented_rules() -> BTreeMap<String, DocumentedRule> {
        let docs = include_str!("../../../../docs/audit.md");
        let section = docs
            .split("## 规则目录")
            .nth(1)
            .expect("docs/audit.md must contain the rule catalog");
        let section = section.split("\n## ").next().expect("rule catalog section");
        let mut rules = BTreeMap::new();
        for line in section.lines().filter(|line| line.starts_with("| **")) {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let severity = if cells.get(1) == Some(&"**Error**") {
                Severity::Error
            } else if cells.get(1) == Some(&"**Warning**") {
                Severity::Warning
            } else if cells.get(1) == Some(&"**Info**") {
                Severity::Info
            } else {
                continue;
            };
            let waivable = cells.get(3) == Some(&"是");
            let tier = match cells.get(4).copied().unwrap_or_default() {
                "-" => None,
                tier if tier.starts_with("fast") => Some(AuditTier::Fast),
                tier if tier.starts_with("visual") => Some(AuditTier::Visual),
                tier if tier.starts_with("deep") => Some(AuditTier::Deep),
                tier => panic!("unknown audit tier in docs/audit.md: {tier}"),
            };
            let code_cell = cells.get(2).copied().unwrap_or_default();
            for code in code_cell.split('`').skip(1).step_by(2) {
                let code = code.trim();
                if is_rule_code(code) {
                    rules.insert(
                        code.to_string(),
                        DocumentedRule {
                            severity,
                            waivable,
                            tier,
                        },
                    );
                }
            }
        }
        rules
    }

    fn is_rule_code(code: &str) -> bool {
        code.contains('.')
            && code
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '-'))
    }

    #[test]
    fn registry_ids_are_unique() {
        let mut ids = std::collections::BTreeSet::new();
        for meta in RULE_META {
            assert!(ids.insert(meta.id), "duplicate rule id {}", meta.id);
        }
    }

    #[test]
    fn registry_metadata_matches_the_audit_guide() {
        let documented = documented_rules();
        for meta in RULE_META {
            let doc = documented
                .get(meta.id)
                .unwrap_or_else(|| panic!("docs/audit.md is missing {}", meta.id));
            assert_eq!(doc.severity, meta.default_severity, "severity for {}", meta.id);
            assert_eq!(doc.waivable, meta.waivable, "waivable for {}", meta.id);
            assert_eq!(doc.tier, Some(meta.tier), "tier for {}", meta.id);
            assert!(!GATE_CODES.contains(&meta.id), "{} is a gate code", meta.id);
        }
        for gate in GATE_CODES {
            let doc = documented
                .get(*gate)
                .unwrap_or_else(|| panic!("docs/audit.md is missing gate {gate}"));
            assert_eq!(doc.tier, None, "gate {gate} must not have a tier");
            assert!(!doc.waivable, "gate {gate} must not be waivable");
            assert_eq!(doc.severity, Severity::Error, "gate {gate} must be an error");
        }
        for code in documented.keys() {
            assert!(
                rule_meta(code).is_some() || GATE_CODES.contains(&code.as_str()),
                "documented rule {code} is missing from RULE_META"
            );
        }
    }

    #[test]
    fn non_waivable_rules_are_registered_as_such() {
        for id in [
            "build.never-revealed",
            "build.occluded-by-backdrop",
            "scene.duration",
            "actor.draw-missing",
            "frame.blank",
            "actor.ink-missing",
            "text.occluded-full",
            "layout.marker-invalid",
            "layout.marker-abuse",
            "layout.marker-unused",
            "overlap.cluster",
            "beat.static",
            "beat.static-structural",
            "transition.endpoint",
            "rest.ink-floor",
            "rest.cast-erased",
            "build.error",
            "baseline.mismatch",
        ] {
            assert!(!is_waivable(id), "{id} must not accept a waiver");
        }
        for id in ["overlap.undeclared", "text.occluded", "text.overflow"] {
            assert!(is_waivable(id), "{id} must accept a waiver");
        }
    }

    #[test]
    fn surface_by_default_shows_high_signal_info_and_populates_info_counts() {
        assert!(is_surface_by_default("entrance.orphan-text"));
        assert!(is_surface_by_default("text.small-at-display"));
        assert!(!is_surface_by_default("overlap.undeclared"));
        assert!(!is_surface_by_default("beat.static-structural"));
    }
}
