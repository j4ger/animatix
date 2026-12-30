//! Workspace `.amx` file discovery with sensible default ignores merged with `.gitignore`.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use animatix_mcp::WorkspacePathGuard;
use walkdir::WalkDir;

/// Built-in default ignore rules applied before workspace `.gitignore` rules.
///
/// Because `.gitignore` rules are appended after these defaults, an explicit
/// negation rule (for example `!.custom-scenes/`) in `.gitignore` can still
/// opt a non-`.git` directory back in.
const DEFAULT_IGNORE_RULES: &str = "\
.*\n\
target/\n\
node_modules/\n\
dist/\n\
build/\n\
__pycache__/\n\
vendor/\n\
";

#[derive(Debug, Clone)]
struct IgnoreRule {
    /// Directory relative to workspace root where this rule originated (empty for root/defaults).
    base_rel: String,
    pattern: String,
    negated: bool,
    dir_only: bool,
    anchored: bool,
}

impl IgnoreRule {
    fn parse(base_rel: &str, raw_line: &str) -> Option<Self> {
        let mut line = raw_line.trim_end_matches(['\r', '\n']);
        // Trim unescaped trailing spaces.
        while line.ends_with(' ') && !line.ends_with("\\ ") {
            line = &line[..line.len() - 1];
        }
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let line = line.replace("\\ ", " ");
        let mut s = line.as_str();
        let negated = if let Some(rest) = s.strip_prefix('!') {
            s = rest;
            true
        } else {
            if let Some(rest) = s.strip_prefix("\\#").or_else(|| s.strip_prefix("\\!")) {
                s = rest;
            }
            false
        };
        if s.is_empty() {
            return None;
        }

        let dir_only = s.ends_with('/');
        if dir_only {
            s = s.trim_end_matches('/');
        }
        if s.is_empty() {
            return None;
        }

        let leading_slash = s.starts_with('/');
        if leading_slash {
            s = s.trim_start_matches('/');
        }
        if s.is_empty() {
            return None;
        }

        let anchored = leading_slash || s.contains('/');
        Some(Self {
            base_rel: base_rel.to_owned(),
            pattern: s.to_owned(),
            negated,
            dir_only,
            anchored,
        })
    }

    fn matches(&self, rel_path: &str, is_dir: bool) -> bool {
        if self.dir_only && !is_dir {
            return false;
        }
        let scoped = if self.base_rel.is_empty() {
            rel_path
        } else if let Some(rest) = rel_path.strip_prefix(&self.base_rel) {
            match rest.strip_prefix('/') {
                Some(r) => r,
                None => return false,
            }
        } else {
            return false;
        };

        if self.anchored {
            glob_match(&self.pattern, scoped)
        } else {
            // Unanchored patterns match against the basename (any path segment).
            let name = scoped.rsplit('/').next().unwrap_or(scoped);
            glob_match(&self.pattern, name)
        }
    }
}

fn parse_ignore_text(base_rel: &str, text: &str) -> Vec<IgnoreRule> {
    text.lines().filter_map(|line| IgnoreRule::parse(base_rel, line)).collect()
}

fn load_gitignore(dir: &Path, base_rel: &str) -> Vec<IgnoreRule> {
    let gitignore = dir.join(".gitignore");
    match std::fs::read_to_string(gitignore) {
        Ok(text) => parse_ignore_text(base_rel, &text),
        Err(_) => Vec::new(),
    }
}

/// Glob matcher supporting `*`, `?`, and `**` path wildcards.
fn glob_match(pattern: &str, text: &str) -> bool {
    let p_segs: Vec<&str> = pattern.split('/').collect();
    let t_segs: Vec<&str> = text.split('/').collect();
    match_segments(&p_segs, &t_segs)
}

fn match_segments(p: &[&str], t: &[&str]) -> bool {
    match (p.first(), t.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            // `**` matches zero or more path segments.
            match_segments(&p[1..], t) || (!t.is_empty() && match_segments(p, &t[1..]))
        },
        (Some(pat), Some(seg)) => segment_match(pat, seg) && match_segments(&p[1..], &t[1..]),
        (Some(_), None) | (None, Some(_)) => false,
    }
}

fn segment_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn normalized_rel_path(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        if let Component::Normal(s) = comp {
            parts.push(s.to_string_lossy().into_owned());
        }
    }
    Some(parts.join("/"))
}

fn is_ignored_by_rules(rules: &[IgnoreRule], rel_path: &str, is_dir: bool) -> bool {
    let mut ignored = false;
    for rule in rules {
        if rule.matches(rel_path, is_dir) {
            ignored = !rule.negated;
        }
    }
    ignored
}

/// Discover workspace `.amx` file paths under `root`, applying built-in default
/// ignores merged with root and nested `.gitignore` rules.
pub(crate) fn discover_amx_paths(root: &Path, max_files: Option<usize>) -> (Vec<PathBuf>, bool) {
    let mut base_rules = parse_ignore_text("", DEFAULT_IGNORE_RULES);
    base_rules.extend(load_gitignore(root, ""));

    // Cache cumulative rule sets per directory path as we descend.
    let mut dir_rules: HashMap<PathBuf, Vec<IgnoreRule>> = HashMap::new();
    dir_rules.insert(root.to_path_buf(), base_rules);

    let mut files = Vec::new();
    let mut walker = WalkDir::new(root).sort_by_file_name().into_iter();
    while let Some(entry_res) = walker.next() {
        let Ok(entry) = entry_res else {
            continue;
        };
        if entry.depth() == 0 {
            continue;
        }
        let path = entry.path();
        let is_dir = entry.file_type().is_dir();

        // Always skip `.git` unconditionally.
        if is_dir && entry.file_name() == ".git" {
            walker.skip_current_dir();
            continue;
        }

        let Some(rel) = normalized_rel_path(root, path) else {
            continue;
        };
        let parent = path.parent().unwrap_or(root);
        let active_rules = dir_rules.get(parent).or_else(|| dir_rules.get(root));
        let ignored = active_rules.is_some_and(|rules| is_ignored_by_rules(rules, &rel, is_dir));

        if ignored {
            if is_dir {
                walker.skip_current_dir();
            }
            continue;
        }

        if is_dir {
            let mut child_rules = active_rules.cloned().unwrap_or_default();
            let nested = load_gitignore(path, &rel);
            if !nested.is_empty() {
                child_rules.extend(nested);
            }
            dir_rules.insert(path.to_path_buf(), child_rules);
            continue;
        }

        if entry.file_type().is_file() && path.extension().is_some_and(|ext| ext == "amx") {
            if max_files.is_some_and(|limit| files.len() >= limit) {
                return (files, true);
            }
            files.push(path.to_path_buf());
        }
    }

    (files, false)
}

/// Discover workspace `.amx` files while applying built-in default ignores merged
/// with root and nested `.gitignore` rules.
pub(super) fn discover_amx_files(
    guard: &WorkspacePathGuard,
    max_files: usize,
) -> (Vec<String>, bool) {
    let (paths, truncated) = discover_amx_paths(guard.root(), Some(max_files));
    let files = paths.into_iter().map(|p| guard.relative_display(&p)).collect();
    (files, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(root: &Path, rel: &str, content: &str) {
        let full = root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(full, content).unwrap();
    }

    #[test]
    fn skips_default_hidden_and_build_dirs_and_merges_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        write_file(root, "main.amx", "config {}\n");
        write_file(root, "scenes/intro.amx", "config {}\n");
        write_file(root, ".agents/skills/animatix-scene/assets/template.amx", "config {}\n");
        write_file(root, ".opencode/tmp.amx", "config {}\n");
        write_file(root, ".git/hooks/sample.amx", "config {}\n");
        write_file(root, "target/debug/out.amx", "config {}\n");
        write_file(root, "scratch/wip.amx", "config {}\n");
        write_file(root, "scenes/foo.draft.amx", "config {}\n");
        write_file(root, "scenes/keep.draft.amx", "config {}\n");
        write_file(root, ".custom-scenes/opted_in.amx", "config {}\n");
        write_file(
            root,
            ".gitignore",
            "# comment\nscratch/\n*.draft.amx\n!keep.draft.amx\n!.custom-scenes/\n",
        );

        let guard = WorkspacePathGuard::new(root).unwrap();
        let (files, truncated) = discover_amx_files(&guard, 200);
        assert!(!truncated);
        assert_eq!(
            files,
            vec![
                ".custom-scenes/opted_in.amx",
                "main.amx",
                "scenes/intro.amx",
                "scenes/keep.draft.amx",
            ]
        );
    }

    #[test]
    fn respects_nested_gitignore_only_within_its_subtree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        write_file(root, "a/generated.amx", "config {}\n");
        write_file(root, "a/keep.amx", "config {}\n");
        write_file(root, "a/.gitignore", "generated.amx\n");
        write_file(root, "b/generated.amx", "config {}\n");

        let guard = WorkspacePathGuard::new(root).unwrap();
        let (files, truncated) = discover_amx_files(&guard, 200);
        assert!(!truncated);
        assert_eq!(files, vec!["a/keep.amx", "b/generated.amx"]);
    }
}
