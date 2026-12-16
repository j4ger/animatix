use animatix_analyzer::Analyzer;
use std::collections::BTreeMap;

use crate::review::rule_meta::is_waivable;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaiverKind {
    AllowOverlap,
    AllowOcclusion,
    AllowOverflow,
    Ignore,
}

impl WaiverKind {
    pub(crate) fn silences(self, code: &str) -> bool {
        match self {
            WaiverKind::AllowOverlap => {
                matches!(code, "overlap.undeclared" | "transition.overlap" | "spatial.clearance")
            },
            WaiverKind::AllowOcclusion => code == "text.occluded",
            WaiverKind::AllowOverflow => matches!(code, "actor.clipped" | "text.overflow"),
            // The generic marker silences any code the registry allows; the
            // specific markers below stay narrow to their own category.
            WaiverKind::Ignore => is_waivable(code),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Waiver {
    pub kind: WaiverKind,
    pub label: String,
    pub reason: String,
    pub line: usize,
    pub raw: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AssertionKind {
    /// `// audit: assert-instances <target> = <N>`
    InstanceCount { target: String, expected: usize },
    /// `// audit: assert-min-gap <target> >= <px>`
    MinGap { target: String, min_px: f64 },
}

#[derive(Clone, Debug)]
pub(crate) struct AuditAssertion {
    pub kind: AssertionKind,
    pub scene: Option<String>,
    pub line: usize,
    pub raw: String,
}

#[derive(Clone, Debug)]
pub(crate) struct MarkerIssue {
    pub line: usize,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MarkerSet {
    pub waivers: Vec<Waiver>,
    pub assertions: Vec<AuditAssertion>,
    pub notes: Vec<(usize, String)>,
    pub invalid: Vec<MarkerIssue>,
}

fn split_scene_target(raw: &str) -> (Option<String>, String) {
    if let Some((scene, target)) = raw.split_once("::") {
        let scene = scene.trim();
        let target = target.trim();
        if !scene.is_empty() && !target.is_empty() {
            return (Some(scene.to_string()), target.to_string());
        }
    }
    (None, raw.trim().to_string())
}

fn parse_audit_assertion(rest: &str, line_num: usize, raw: &str, set: &mut MarkerSet) {
    let rest = rest.trim();
    if let Some(body) = rest.strip_prefix("assert-instances") {
        let Some((lhs, rhs)) = body.split_once('=') else {
            set.invalid.push(MarkerIssue {
                line: line_num,
                message:
                    "Invalid audit assertion: expected '// audit: assert-instances <target> = <N>'"
                        .to_string(),
            });
            return;
        };
        let (scene, target) = split_scene_target(lhs);
        let expected = rhs.trim().parse::<usize>();
        match (target.is_empty(), expected) {
            (false, Ok(count)) => set.assertions.push(AuditAssertion {
                kind: AssertionKind::InstanceCount {
                    target,
                    expected: count,
                },
                scene,
                line: line_num,
                raw: raw.to_string(),
            }),
            _ => set.invalid.push(MarkerIssue {
                line: line_num,
                message:
                    "Invalid audit assertion: expected '// audit: assert-instances <target> = <N>'"
                        .to_string(),
            }),
        }
    } else if let Some(body) = rest.strip_prefix("assert-min-gap") {
        let Some((lhs, rhs)) = body.split_once(">=") else {
            set.invalid.push(MarkerIssue {
                line: line_num,
                message:
                    "Invalid audit assertion: expected '// audit: assert-min-gap <target> >= <px>'"
                        .to_string(),
            });
            return;
        };
        let (scene, target) = split_scene_target(lhs);
        let num_str = rhs.trim().trim_end_matches("px").trim();
        let parsed = num_str.parse::<f64>();
        match (target.is_empty(), parsed) {
            (false, Ok(min_px)) if min_px.is_finite() && min_px >= 0.0 => {
                set.assertions.push(AuditAssertion {
                    kind: AssertionKind::MinGap { target, min_px },
                    scene,
                    line: line_num,
                    raw: raw.to_string(),
                });
            },
            _ => set.invalid.push(MarkerIssue {
                line: line_num,
                message:
                    "Invalid audit assertion: expected '// audit: assert-min-gap <target> >= <px>'"
                        .to_string(),
            }),
        }
    } else {
        set.invalid.push(MarkerIssue {
            line: line_num,
            message: format!("Unknown audit directive: {rest}"),
        });
    }
}

pub(crate) fn parse_markers(source: &str) -> MarkerSet {
    let mut set = MarkerSet::default();

    for (idx, line) in source.lines().enumerate() {
        let line_num = idx + 1;
        let trimmed = line.trim();
        if !trimmed.starts_with("//") {
            continue;
        }

        let comment = trimmed.trim_start_matches('/').trim_start();

        if let Some(rest) = comment.strip_prefix("layout:") {
            // Every kind is hyphenated (`allow-*`), so the separator must be the
            // whole " - " token rather than a bare '-'.
            let rest = rest.trim();
            let Some((kind_str, reason)) = rest.split_once(" - ") else {
                set.invalid.push(MarkerIssue {
                    line: line_num,
                    message: "Invalid marker syntax: expected '// layout: <kind> - <reason>'"
                        .to_string(),
                });
                continue;
            };
            let kind_str = kind_str.trim();
            let reason = reason.trim();

            if reason.is_empty() {
                set.invalid.push(MarkerIssue {
                    line: line_num,
                    message: "Invalid marker syntax: empty reason".to_string(),
                });
                continue;
            }

            let kind = match kind_str {
                "allow-overlap" => WaiverKind::AllowOverlap,
                "allow-occlusion" => WaiverKind::AllowOcclusion,
                "allow-overflow" => WaiverKind::AllowOverflow,
                "ignore" => WaiverKind::Ignore,
                _ => {
                    set.invalid.push(MarkerIssue {
                        line: line_num,
                        message: format!("Unknown marker kind: {}", kind_str),
                    });
                    continue;
                },
            };

            set.waivers.push(Waiver {
                kind,
                label: String::new(),
                reason: reason.to_string(),
                line: line_num,
                raw: trimmed.to_string(),
            });
        } else if let Some(rest) = comment.strip_prefix("audit:") {
            parse_audit_assertion(rest, line_num, trimmed, &mut set);
        } else if comment.strip_prefix("rest-check:").is_some() {
            set.invalid.push(MarkerIssue {
                line: line_num,
                message: "Resting-composition findings are not waivable; remove the legacy `rest-check:` marker."
                    .to_string(),
            });
        } else if let Some(reason) = comment.strip_prefix("house-style:") {
            set.notes.push((line_num, reason.trim().to_string()));
        }
    }
    set
}

pub(crate) fn bind_markers(markers: &mut MarkerSet, labels: &[String], analyzer: &Analyzer) {
    let mut declaration_map = BTreeMap::new();
    for label in labels {
        if let Some((start_line_0based, _, _, _)) = analyzer.declaration_range(label) {
            declaration_map.insert(label.clone(), start_line_0based + 1);
        }
    }

    for w in &mut markers.waivers {
        if let Some(label) = find_nearest_label(w.line, labels, &declaration_map) {
            w.label = label;
        } else {
            markers.invalid.push(MarkerIssue {
                line: w.line,
                message: format!("Binding failed: marker at line {} could not be bound to an actor within 5 lines", w.line),
            });
        }
    }
}

pub(crate) fn find_nearest_label(
    marker_line_1based: usize,
    labels: &[String],
    declaration_map: &BTreeMap<String, usize>,
) -> Option<String> {
    let mut best_label = None;
    let mut min_dist = usize::MAX;

    for label in labels {
        let Some(&start_line_1based) = declaration_map.get(label) else {
            continue;
        };
        if start_line_1based >= marker_line_1based && (start_line_1based - marker_line_1based) <= 5
        {
            let dist = start_line_1based - marker_line_1based;
            if dist < min_dist {
                min_dist = dist;
                best_label = Some(label.clone());
            }
        }
    }
    best_label
}

pub(crate) fn waiver_for<'a>(
    set: &'a MarkerSet,
    label: &str,
    ancestors: &[String],
    code: &str,
) -> Option<&'a Waiver> {
    if !is_waivable(code) {
        return None;
    }

    // 1. Try label self
    let self_candidates: Vec<&Waiver> = set
        .waivers
        .iter()
        .filter(|w| w.label == label && w.kind.silences(code))
        .collect();

    if let Some(w) = self_candidates.into_iter().max_by_key(|w| w.line) {
        return Some(w);
    }

    // 2. Try ancestors in order
    for ancestor in ancestors {
        let ancestor_candidates: Vec<&Waiver> = set
            .waivers
            .iter()
            .filter(|w| w.label == *ancestor && w.kind.silences(code))
            .collect();

        if let Some(w) = ancestor_candidates.into_iter().max_by_key(|w| w.line) {
            return Some(w);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_markers() {
        let source = concat!(
            "// layout: allow-overlap - reason 1\n",
            "// house-style: some explanation\n",
            "// layout: unknown - reason 3\n",
            "// layout: allow-overlap - \n",
        );
        let set = parse_markers(source);
        assert_eq!(set.waivers.len(), 1);
        assert_eq!(set.notes.len(), 1);
        assert_eq!(set.invalid.len(), 2);
    }

    #[test]
    fn parses_declarative_audit_assertions() {
        let source = concat!(
            "// audit: assert-instances cards = 4\n",
            "// audit: assert-min-gap row >= 12px\n",
            "// audit: assert-instances Intro::dots = 3\n",
            "// audit: assert-min-gap bad\n",
        );
        let set = parse_markers(source);
        assert_eq!(set.assertions.len(), 3);
        assert_eq!(set.invalid.len(), 1);
        assert_eq!(
            set.assertions[0].kind,
            AssertionKind::InstanceCount {
                target: "cards".to_string(),
                expected: 4
            }
        );
        assert_eq!(
            set.assertions[1].kind,
            AssertionKind::MinGap {
                target: "row".to_string(),
                min_px: 12.0
            }
        );
        assert_eq!(set.assertions[2].scene.as_deref(), Some("Intro"));
    }

    #[test]
    fn legacy_rest_exemptions_are_rejected_instead_of_silenced() {
        let source = concat!(
            "// rest-check: exempt - old syntax\n",
            "// layout: allow-rest - old syntax\n",
        );
        let set = parse_markers(source);
        assert!(set.waivers.is_empty());
        assert_eq!(set.invalid.len(), 2);
        assert!(set.invalid[0].message.contains("not waivable"));
        assert!(set.invalid[1].message.contains("Unknown marker kind: allow-rest"));
    }

    /// Regression: every kind is hyphenated (`allow-*`), so a bare '-' split
    /// used to turn `allow-overlap` into the unknown kind `allow`.
    #[test]
    fn test_all_waiver_kinds_parse_with_hyphenated_names() {
        let source = concat!(
            "// layout: allow-overlap - r\n",
            "// layout: allow-occlusion - r\n",
            "// layout: allow-overflow - r\n",
            "// layout: ignore - r\n",
        );
        let set = parse_markers(source);
        assert!(set.invalid.is_empty(), "unexpected invalid markers: {:?}", set.invalid);
        let kinds: Vec<WaiverKind> = set.waivers.iter().map(|w| w.kind).collect();
        assert_eq!(
            kinds,
            vec![
                WaiverKind::AllowOverlap,
                WaiverKind::AllowOcclusion,
                WaiverKind::AllowOverflow,
                WaiverKind::Ignore,
            ]
        );
        assert!(set.waivers.iter().all(|w| w.reason == "r"));
    }

    #[test]
    fn test_crlf_source_parses() {
        let source = "// layout: allow-overlap - reason\r\n// house-style: note\r\n";
        let set = parse_markers(source);
        assert_eq!(set.waivers.len(), 1);
        assert_eq!(set.notes.len(), 1);
        assert!(set.invalid.is_empty());
    }

    #[test]
    fn test_silences() {
        assert!(WaiverKind::AllowOverlap.silences("overlap.undeclared"));
        assert!(WaiverKind::AllowOverlap.silences("transition.overlap"));
        assert!(WaiverKind::AllowOverlap.silences("spatial.clearance"));
        assert!(!WaiverKind::AllowOverlap.silences("text.occluded"));
        assert!(WaiverKind::AllowOverflow.silences("actor.clipped"));
        assert!(WaiverKind::AllowOverflow.silences("text.overflow"));
        assert!(!WaiverKind::AllowOverflow.silences("overlap.undeclared"));
    }

    #[test]
    fn test_non_waivable() {
        let set = MarkerSet::default();
        assert!(waiver_for(&set, "test", &[], "build.error").is_none());
    }

    #[test]
    fn test_inheritance_priority() {
        let mut set = MarkerSet::default();
        set.waivers.push(Waiver {
            kind: WaiverKind::AllowOverlap,
            label: "child".to_string(),
            reason: "reason".to_string(),
            line: 1,
            raw: "".to_string(),
        });
        set.waivers.push(Waiver {
            kind: WaiverKind::AllowOverlap,
            label: "parent".to_string(),
            reason: "reason".to_string(),
            line: 10,
            raw: "".to_string(),
        });

        let waiver = waiver_for(&set, "child", &["parent".to_string()], "overlap.undeclared");
        assert!(waiver.is_some());
        assert_eq!(waiver.unwrap().line, 1); // Should be child's (line 1), not parent's (line 10)
    }

    #[test]
    fn test_nearest_label() {
        let mut decls = BTreeMap::new();
        decls.insert("a".to_string(), 2); // 0-based index 1 -> 1-based index 2
        decls.insert("b".to_string(), 6); // 0-based index 5 -> 1-based index 6

        // Marker at 1, nearest is 'a' (dist 1)
        assert_eq!(
            find_nearest_label(1, &["a".to_string(), "b".to_string()], &decls),
            Some("a".to_string())
        );

        // Marker at 6, nearest is 'b' (dist 0)
        assert_eq!(
            find_nearest_label(6, &["a".to_string(), "b".to_string()], &decls),
            Some("b".to_string())
        );

        // Marker at 7, too far
        assert_eq!(find_nearest_label(7, &["a".to_string(), "b".to_string()], &decls), None);
    }
}
