use crate::review::rule_meta::AuditTier;
use crate::review::types::{Policy, RuleIssue, Severity};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub(crate) struct Budget {
    pub schema_version: u32,
    pub policy: Policy,
    pub tier: AuditTier,
    pub files: BTreeMap<String, BTreeMap<String, usize>>,
}

pub(crate) struct BudgetReport {
    pub path: String,
    pub exceeded: Vec<BudgetExceeded>,
    pub updated: bool,
}

pub(crate) struct BudgetExceeded {
    pub file: String,
    pub code: String,
    pub count: usize,
    pub allowed: usize,
}

/// Normalize a file key so equivalent relative paths (e.g. `./a.amx` and
/// `a.amx`, or `dir\\a.amx` and `dir/a.amx`) map to the same budget entry.
pub(crate) fn normalize_budget_key(file: &str) -> String {
    let replaced = file.replace('\\', "/");
    let leading_slash = replaced.starts_with('/');
    let parts: Vec<&str> =
        replaced.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    if leading_slash {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

fn count_budgeted_findings(findings: &[RuleIssue]) -> BTreeMap<String, usize> {
    let mut current_counts: BTreeMap<String, usize> = BTreeMap::new();
    for f in findings {
        if f.waived_by.is_some() {
            continue;
        }
        if f.severity == Severity::Error || f.severity == Severity::Warning {
            *current_counts.entry(f.rule_id.to_string()).or_default() += 1;
        }
    }
    current_counts
}

pub(crate) fn load(path: &Path) -> Result<Budget, String> {
    let content =
        std::fs::read_to_string(path).map_err(|e| format!("failed to read budget: {}", e))?;
    let mut budget: Budget =
        serde_json::from_str(&content).map_err(|e| format!("failed to parse budget: {}", e))?;
    if budget.schema_version != 4 {
        return Err(format!("budget schema_version must be 4, got {}", budget.schema_version));
    }
    let mut normalized_files: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for (file, counts) in budget.files {
        let key = normalize_budget_key(&file);
        let entry = normalized_files.entry(key).or_default();
        for (code, allowed) in counts {
            let slot = entry.entry(code).or_default();
            *slot = (*slot).max(allowed);
        }
    }
    budget.files = normalized_files;
    Ok(budget)
}

pub(crate) fn check(
    budget: &Budget,
    file: &str,
    findings: &[RuleIssue],
    policy: Policy,
    tier: AuditTier,
) -> Result<BudgetReport, String> {
    if budget.policy != policy {
        return Err(format!(
            "budget policy mismatch: expected {:?}, got {:?}",
            budget.policy, policy
        ));
    }
    if budget.tier != tier {
        return Err(format!("budget tier mismatch: expected {:?}, got {:?}", budget.tier, tier));
    }

    let mut report = BudgetReport {
        path: "".to_string(),
        exceeded: Vec::new(),
        updated: false,
    };

    let key = normalize_budget_key(file);
    let file_budget = budget
        .files
        .get(&key)
        .or_else(|| {
            budget
                .files
                .iter()
                .find(|(stored, _)| normalize_budget_key(stored) == key)
                .map(|(_, counts)| counts)
        })
        .cloned()
        .unwrap_or_default();

    let current_counts = count_budgeted_findings(findings);

    for (code, count) in current_counts {
        let allowed = file_budget.get(&code).copied().unwrap_or(0);
        if count > allowed {
            report.exceeded.push(BudgetExceeded {
                file: key.clone(),
                code,
                count,
                allowed,
            });
        }
    }

    Ok(report)
}

pub(crate) fn update(
    path: &Path,
    file: &str,
    findings: &[RuleIssue],
    policy: Policy,
    tier: AuditTier,
) -> Result<(), String> {
    let mut budget = if path.exists() {
        load(path)?
    } else {
        Budget {
            schema_version: 4,
            policy,
            tier,
            files: BTreeMap::new(),
        }
    };

    if budget.policy != policy || budget.tier != tier {
        return Err("budget policy or tier mismatch".into());
    }

    let key = normalize_budget_key(file);
    let current_counts = count_budgeted_findings(findings);

    // Keep the committed budget readable: files with no error/warning debt are
    // simply absent rather than present with an empty map.
    if current_counts.is_empty() {
        budget.files.remove(&key);
    } else {
        budget.files.insert(key, current_counts);
    }

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let content = serde_json::to_string_pretty(&budget).map_err(|e| e.to_string())?;
    std::fs::write(path, content).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(rule_id: &'static str, severity: Severity, waived_by: Option<&str>) -> RuleIssue {
        RuleIssue {
            rule_id,
            severity,
            waived_by: waived_by.map(str::to_string),
            ..RuleIssue::default()
        }
    }

    #[test]
    fn normalize_budget_key_strips_leading_dot_and_normalizes_separators() {
        assert_eq!(normalize_budget_key("./a.amx"), "a.amx");
        assert_eq!(normalize_budget_key("././dir/./a.amx"), "dir/a.amx");
        assert_eq!(normalize_budget_key(".\\dir\\a.amx"), "dir/a.amx");
        assert_eq!(normalize_budget_key("a.amx"), "a.amx");
        assert_eq!(normalize_budget_key("/abs/path/a.amx"), "/abs/path/a.amx");
    }

    #[test]
    fn check_and_update_skip_waived_findings_and_normalize_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let budget_path = dir.path().join("budget.json");
        let findings = vec![
            issue("actor.clipped", Severity::Warning, None),
            issue("actor.clipped", Severity::Warning, Some("// layout: allow-clip")),
            issue("text.overflow", Severity::Error, Some("// layout: allow-overflow")),
            issue("overlap.undeclared", Severity::Info, None),
        ];

        update(&budget_path, "./scene.amx", &findings, Policy::Default, AuditTier::Fast)
            .expect("update budget");

        let loaded = load(&budget_path).expect("load budget");
        assert!(loaded.files.contains_key("scene.amx"));
        assert!(!loaded.files.contains_key("./scene.amx"));
        assert_eq!(loaded.files["scene.amx"].get("actor.clipped"), Some(&1));
        assert_eq!(loaded.files["scene.amx"].get("text.overflow"), None);

        let report = check(&loaded, "scene.amx", &findings, Policy::Default, AuditTier::Fast)
            .expect("check");
        assert!(report.exceeded.is_empty());

        let report_dot = check(&loaded, "./scene.amx", &findings, Policy::Default, AuditTier::Fast)
            .expect("check with ./");
        assert!(report_dot.exceeded.is_empty());
    }
}
