//! Workspace management for cross-file analysis.
//!
//! This is a thin facade over [`animatix_syntax::module::ModuleGraph`] in
//! in-memory (`SourcesOnly`) mode. Parsing, symbol extraction, import identity,
//! and namespace resolution all come from the shared module graph so the
//! analyzer/LSP and runtime/module pipelines cannot drift.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use animatix_syntax::module::source_map::resolve_import;
use animatix_syntax::module::{ModuleGraph, SourceAccess};

use crate::symbol_table::SymbolTable;

/// A workspace holds multiple files and their cross-file relationships.
///
/// Used for cross-file analysis: each file is parsed independently,
/// but imports are resolved against the workspace to provide completions,
/// hover, and go-to-definition across file boundaries.
#[derive(Debug, Clone, Default)]
pub struct Workspace {
    graph: RefCell<ModuleGraph>,
    /// Dependent paths evicted by source updates and awaiting lazy reload on query.
    dirty: RefCell<HashSet<PathBuf>>,
}

impl Workspace {
    /// Create an empty workspace.
    pub fn new() -> Self {
        Self {
            graph: RefCell::new(ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly)),
            dirty: RefCell::new(HashSet::new()),
        }
    }

    /// Best-effort load of `path`: try full `load_program` first and fall back
    /// to `load_file_standalone` only when import resolution fails so local
    /// symbols remain available without doing redundant work on success.
    fn load_best_effort(graph: &mut ModuleGraph, path: &Path) {
        if graph.load_program(path).is_err() || graph.file_symbols(path).is_none() {
            let _ = graph.load_file_standalone(path);
        }
    }

    /// Lazily reload a single path if it was invalidated by an earlier update.
    fn ensure_fresh(&self, path: &Path) {
        let normalized = animatix_syntax::module::source_map::normalize_path(path);
        if self.dirty.borrow_mut().remove(&normalized) {
            let mut graph = self.graph.borrow_mut();
            if graph.source(&normalized).is_some() {
                Self::load_best_effort(&mut graph, &normalized);
            }
        }
    }

    /// Lazily reload all dirty dependent paths before transitive symbol resolution.
    fn flush_dirty(&self) {
        let pending: Vec<PathBuf> = self.dirty.borrow_mut().drain().collect();
        if pending.is_empty() {
            return;
        }
        let mut graph = self.graph.borrow_mut();
        for dep in pending {
            if graph.source(&dep).is_some() {
                Self::load_best_effort(&mut graph, &dep);
            }
        }
    }

    /// Add or update a file in the workspace.
    ///
    /// Symbols are built by the shared canonical semantic parser in
    /// `ModuleGraph`, so cross-file analysis agrees with the runtime/module
    /// pipeline; the tokenizer is used for positions. Evicted dependents are
    /// marked dirty and reloaded lazily on query.
    pub fn add_file(&mut self, path: PathBuf, source: &str) {
        let normalized = animatix_syntax::module::source_map::normalize_path(&path);
        let evicted =
            self.graph.get_mut().upsert_source_and_evicted(path.clone(), source.to_string());
        self.dirty.get_mut().remove(&normalized);
        Self::load_best_effort(self.graph.get_mut(), &path);
        // Mark dependent modules dirty instead of eagerly re-analyzing them on
        // every file addition/update; queries reload them lazily so results
        // never depend on file insertion order.
        let dirty = self.dirty.get_mut();
        let graph = self.graph.get_mut();
        for dep in evicted {
            let dep = animatix_syntax::module::source_map::normalize_path(&dep);
            if graph.source(&dep).is_some() {
                dirty.insert(dep);
            }
        }
    }

    /// Remove a file from the workspace.
    pub fn remove_file(&mut self, path: &Path) {
        let normalized = animatix_syntax::module::source_map::normalize_path(path);
        self.dirty.get_mut().remove(&normalized);
        self.graph.get_mut().remove_source_for_path(path);
    }

    /// Check if a file exists in the workspace.
    pub fn has_file(&self, path: &Path) -> bool {
        self.ensure_fresh(path);
        self.graph.borrow().file_symbols(path).is_some()
    }

    /// Get the symbol table for a specific file.
    pub fn file_symbols(&self, path: &Path) -> Option<SymbolTable> {
        self.ensure_fresh(path);
        self.graph.borrow().file_symbols(path)
    }

    /// Resolve imports for a file and return a merged symbol table
    /// containing local symbols plus exported symbols from imported files.
    pub fn resolve_symbols(&self, path: &Path) -> SymbolTable {
        self.flush_dirty();
        self.graph.borrow().resolve_symbols(path)
    }

    /// Resolve an import path relative to a base file path.
    ///
    /// Delegates to the shared source-map path resolver so analyzer and module
    /// loading agree on file identity.
    pub fn resolve_import_path(base: &Path, import_path: &str) -> PathBuf {
        resolve_import(base, import_path)
    }

    /// Return the in-memory source for a path, if any.
    pub fn source(&self, path: &Path) -> Option<String> {
        self.graph.borrow().source(path).map(str::to_owned)
    }

    /// True when `importer` imports `target` (directly), by resolved path.
    ///
    /// Used by cross-file rename to tell an occurrence that came from an import
    /// apart from one that merely shares the name: only files that actually
    /// import the target's module should be rewritten.
    ///
    /// Uses the module graph's parsed import list when available, falling back
    /// to a token-level import scan only when the file currently has syntax
    /// errors that prevented full parsing.
    pub fn imports(&self, importer: &Path, target: &Path) -> bool {
        let target = animatix_syntax::module::source_map::normalize_path(target);
        self.direct_imports(importer).into_iter().any(|resolved| {
            animatix_syntax::module::source_map::normalize_path(&resolved) == target
        })
    }

    /// True when `importer` reaches `target` through any chain of imports.
    ///
    /// Rename needs this, not [`Workspace::imports`]: a symbol re-exported
    /// through an intermediate module (`colors` → `theme` → `main`) is still
    /// the same binding in the deep importer, so a direct-edge-only check
    /// would leave that file's references unrenamed.
    ///
    /// Walks breadth-first with a visited set, so an import cycle terminates.
    pub fn imports_transitively(&self, importer: &Path, target: &Path) -> bool {
        let target = animatix_syntax::module::source_map::normalize_path(target);
        let mut visited: HashSet<PathBuf> = HashSet::new();
        let mut queue: Vec<PathBuf> = vec![importer.to_path_buf()];

        while let Some(current) = queue.pop() {
            let current = animatix_syntax::module::source_map::normalize_path(&current);
            if !visited.insert(current.clone()) {
                continue;
            }
            for resolved in self.direct_imports(&current) {
                let normalized = animatix_syntax::module::source_map::normalize_path(&resolved);
                if normalized == target {
                    return true;
                }
                queue.push(normalized);
            }
        }
        false
    }

    /// Resolve each `import "…"` in `path` to an absolute path.
    fn direct_imports(&self, path: &Path) -> Vec<PathBuf> {
        self.ensure_fresh(path);
        let graph = self.graph.borrow();
        if let Some(imports) = graph.file_imports(path) {
            return imports
                .iter()
                .map(|(import_path, _)| resolve_import(path, import_path))
                .collect();
        }
        let Some(source) = graph.source(path) else {
            return Vec::new();
        };
        import_paths_from_tokens(source)
            .iter()
            .map(|import_path| resolve_import(path, import_path))
            .collect()
    }
}

/// Token-based fallback for extracting `import "…"` targets from a draft that
/// currently has syntax errors elsewhere in the file. Ignores comments and
/// string contents automatically.
fn import_paths_from_tokens(source: &str) -> Vec<String> {
    use animatix_syntax::token::{TokenKind, tokenize};

    let tokens = tokenize(source);
    let mut paths = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let is_import_kw =
            matches!(&tokens[i].kind, TokenKind::Keyword(s) | TokenKind::Ident(s) if s == "import");
        if is_import_kw {
            let prev_is_member = i
                .checked_sub(1)
                .and_then(|prev| {
                    tokens[..=prev].iter().rev().find(|t| !matches!(t.kind, TokenKind::Comment(_)))
                })
                .is_some_and(|t| {
                    matches!(t.kind, TokenKind::Dot | TokenKind::Colon | TokenKind::ColonColon)
                });
            if !prev_is_member
                && let Some(next) =
                    tokens[i + 1..].iter().find(|t| !matches!(t.kind, TokenKind::Comment(_)))
                && let TokenKind::Str(p) | TokenKind::RawStr(p) = &next.kind
            {
                paths.push(p.clone());
            }
        }
        i += 1;
    }
    paths
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn imports_is_independent_of_add_order() {
        let main = PathBuf::from("/p/main.amx");
        let lib = PathBuf::from("/p/lib.amx");
        let main_src = "import \"lib.amx\"\nbox: Rect, size: widget\n";
        let lib_src = "pub let widget = rgb(1, 0, 0)\n";

        // Importer added first: resolution must not depend on insertion order.
        let mut first = Workspace::new();
        first.add_file(main.clone(), main_src);
        first.add_file(lib.clone(), lib_src);
        assert!(first.imports(&main, &lib), "importer-first must still resolve");

        // Imported file added first.
        let mut second = Workspace::new();
        second.add_file(lib.clone(), lib_src);
        second.add_file(main.clone(), main_src);
        assert!(second.imports(&main, &lib), "target-first must resolve");
    }

    #[test]
    fn imports_rejects_unrelated_and_reverse_edges() {
        let main = PathBuf::from("/p/main.amx");
        let lib = PathBuf::from("/p/lib.amx");
        let other = PathBuf::from("/p/other.amx");
        let mut w = Workspace::new();
        w.add_file(main.clone(), "import \"lib.amx\"\nbox: Rect, size: widget\n");
        w.add_file(lib.clone(), "pub let widget = rgb(1, 0, 0)\n");
        w.add_file(other.clone(), "box2: Rect, size: widget\n");

        assert!(!w.imports(&other, &lib), "a file with no import edge is unrelated");
        assert!(!w.imports(&lib, &main), "import edges are directed");
    }

    #[test]
    fn imports_handles_aliased_and_relative_paths() {
        let main = PathBuf::from("/p/sub/main.amx");
        let lib = PathBuf::from("/p/lib.amx");
        let mut w = Workspace::new();
        w.add_file(main.clone(), "import \"../lib.amx\" as l\nuse = l.widget\n");
        w.add_file(lib.clone(), "pub let widget = rgb(1, 0, 0)\n");
        assert!(w.imports(&main, &lib), "relative alias import resolves");
    }
    #[test]
    fn transitive_imports_follow_reexport_chains() {
        // colors → theme → main: main reaches colors only through theme.
        let colors = PathBuf::from("/p/colors.amx");
        let theme = PathBuf::from("/p/theme.amx");
        let main = PathBuf::from("/p/main.amx");
        let mut w = Workspace::new();
        w.add_file(colors.clone(), "pub let accent = rgb(1, 0, 0)\n");
        w.add_file(theme.clone(), "import \"colors.amx\" as c\npub let primary = c.accent\n");
        w.add_file(main.clone(), "import \"theme.amx\" as t\nbox: Rect, size: t.primary\n");

        assert!(w.imports(&theme, &colors), "direct edge");
        assert!(!w.imports(&main, &colors), "no direct edge from main to colors");
        assert!(w.imports_transitively(&main, &colors), "main reaches colors through theme");
        assert!(w.imports_transitively(&main, &theme), "direct edge still reachable");
        assert!(!w.imports_transitively(&colors, &main), "edges are directed");
    }

    #[test]
    fn transitive_imports_terminate_on_cycles() {
        let a = PathBuf::from("/p/a.amx");
        let b = PathBuf::from("/p/b.amx");
        let lonely = PathBuf::from("/p/lonely.amx");
        let mut w = Workspace::new();
        w.add_file(a.clone(), "import \"b.amx\"\n");
        w.add_file(b.clone(), "import \"a.amx\"\n");
        w.add_file(lonely.clone(), "box: Rect\n");

        // Must terminate, and must not invent an edge to an unimported file.
        assert!(w.imports_transitively(&a, &b));
        assert!(w.imports_transitively(&b, &a));
        assert!(!w.imports_transitively(&a, &lonely));
    }

    #[test]
    fn transitive_imports_depth_is_unbounded() {
        let mut w = Workspace::new();
        // chain.amx -> m9 -> m8 -> ... -> m0
        let depth = 6;
        for i in 0..depth {
            let path = PathBuf::from(format!("/p/m{i}.amx"));
            let source = if i + 1 < depth {
                format!("import \"m{}.amx\"\n", i + 1)
            } else {
                "pub let leaf = 1\n".to_string()
            };
            w.add_file(path, &source);
        }
        let head = PathBuf::from("/p/m0.amx");
        let tail = PathBuf::from(format!("/p/m{}.amx", depth - 1));
        assert!(w.imports_transitively(&head, &tail), "deep chain resolves");
    }

    #[test]
    fn dependent_symbols_survive_importer_first_registration() {
        let main = PathBuf::from("/p/main.amx");
        let lib = PathBuf::from("/p/lib.amx");
        let mut w = Workspace::new();
        w.add_file(main.clone(), "import \"lib.amx\"\nbox: Rect, fill: accent\n");
        w.add_file(lib.clone(), "pub let accent = rgb(1, 0, 0)\n");

        assert!(w.has_file(&main), "importer must remain loaded after target is added");
        let resolved = w.resolve_symbols(&main);
        assert!(
            resolved.labels.contains_key("accent"),
            "importer should resolve newly registered target's exports"
        );
    }

    #[test]
    fn imports_ignore_comments_and_string_literals() {
        let main = PathBuf::from("/p/main.amx");
        let fake = PathBuf::from("/p/fake.amx");
        let real = PathBuf::from("/p/real.amx");
        let mut w = Workspace::new();
        w.add_file(
            main.clone(),
            "// import \"fake.amx\"\nimport \"real.amx\"\n#0s\nt: Text, text: \"line1\\nimport \\\"fake.amx\\\"\"\n",
        );
        w.add_file(fake.clone(), "pub let x = 1\n");
        w.add_file(real.clone(), "pub let y = 2\n");

        assert!(w.imports(&main, &real));
        assert!(!w.imports(&main, &fake), "commented or stringified imports must be ignored");
    }

    #[test]
    fn imports_survive_syntax_error_via_token_fallback() {
        let main = PathBuf::from("/p/main.amx");
        let lib = PathBuf::from("/p/lib.amx");
        let mut w = Workspace::new();
        w.add_file(
            main.clone(),
            "import \"lib.amx\"\n// import \"other.amx\"\n#0s\nbox: Rect, size: (\n",
        );
        w.add_file(lib.clone(), "pub let accent = rgb(1, 0, 0)\n");

        assert!(
            w.imports(&main, &lib),
            "broken draft should still resolve valid import via token fallback"
        );
    }
}
