//! Validated modifier blocks, static target/reference analysis, and structural AST cache.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use animatix_syntax::visit::{AstFolder, AstVisitor, walk_expr, walk_fold_expr, walk_fold_stmt};

use crate::ast::{AssignOp, Expr, Property, Stmt, TargetSegment, UnaryOp};

/// Errors produced when validating a modifier (`always`) block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModifierValidateError {
    /// A statement kind that is not permitted inside an `always` block.
    UnsupportedStatement(&'static str),
    /// A read-modify-write assignment (`+=`, `-=`, etc.) inside an `always` block.
    CompoundAssignment,
    /// A broadcast array target (`[*]` / `[start..=end]`) inside an `always` block.
    BroadcastTarget,
}

impl fmt::Display for ModifierValidateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedStatement(kind) => {
                write!(f, "unsupported statement in `always` block: {kind}")
            },
            Self::CompoundAssignment => write!(
                f,
                "compound assignment is not allowed in `always` blocks; \
                 compute the value from `t` or use `evolve` for stateful updates"
            ),
            Self::BroadcastTarget => write!(
                f,
                "broadcast array targets (`[*]` / `[a..b]`) are not allowed in `always` blocks; \
                 use a `for` loop with explicit indexing instead"
            ),
        }
    }
}

impl std::error::Error for ModifierValidateError {}

/// A validated modifier statement block ready for VM compilation or direct AST execution.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModifierBlock {
    /// Normalized modifier statements (comments stripped).
    pub statements: Vec<Stmt>,
}

impl ModifierBlock {
    /// Wrap already-validated statements in a [`ModifierBlock`].
    pub fn new(statements: Vec<Stmt>) -> Self {
        Self { statements }
    }

    /// Extract all `always { ... }` bodies from a program AST and validate them.
    pub fn from_program(program: &[Stmt]) -> Result<Self, ModifierValidateError> {
        let mut statements = Vec::new();
        for stmt in program {
            collect_always_roots(stmt, &mut statements)?;
        }
        Ok(Self { statements })
    }

    /// Validate a flat slice of modifier body statements.
    pub fn from_body(body: &[Stmt]) -> Result<Self, ModifierValidateError> {
        let mut statements = Vec::with_capacity(body.len());
        for stmt in body {
            if matches!(stmt, Stmt::Comment(..)) {
                continue;
            }
            validate_modifier_stmt(stmt)?;
            statements.push(stmt.clone());
        }
        Ok(Self { statements })
    }

    /// Collect every property-slot reference (`&label.prop`) reachable from all statements.
    pub fn collect_prop_refs(&self, out: &mut Vec<(String, String)>) {
        struct PropRefCollector<'a>(&'a mut Vec<(String, String)>);
        impl AstVisitor<'_> for PropRefCollector<'_> {
            fn visit_expr(&mut self, expr: &Expr) {
                if let Expr::Unary(UnaryOp::Ref, inner) = expr {
                    match inner.as_ref() {
                        Expr::Path(parts) if parts.len() == 2 => {
                            self.0.push((parts[0].clone(), parts[1].clone()));
                        },
                        Expr::Field(base, prop) => {
                            if let Expr::Ident(label) = base.as_ref() {
                                self.0.push((label.clone(), prop.clone()));
                            }
                        },
                        _ => {},
                    }
                }
                walk_expr(self, expr);
            }
        }
        let mut collector = PropRefCollector(out);
        for stmt in &self.statements {
            collector.visit_stmt(stmt);
        }
    }

    /// Collect every target actor path (e.g. `"bg.wash"` or `"hero"`) written to
    /// by any assignment statement.
    pub fn collect_written_targets(&self, out: &mut HashSet<String>) {
        walk_written_targets(&self.statements, TargetFilter::All, out);
    }

    /// Collect target actors whose spatial geometry or presence (`at`, `position`,
    /// `size`, `opacity`, `from`, `to`, `width`, `height`, `radius`, `x`, `y`, etc.)
    /// is overwritten by this modifier block.
    pub fn collect_stats_excluded_targets(&self, out: &mut HashSet<String>) {
        walk_written_targets(&self.statements, TargetFilter::StatsSpatial, out);
    }

    /// Collect target actors whose layout-affecting sizing, typography, counter,
    /// or placement properties are overwritten by this modifier block.
    pub fn collect_layout_written_targets(&self, out: &mut HashSet<String>) {
        walk_written_targets(&self.statements, TargetFilter::LayoutSizing, out);
    }

    /// Collect static and indexed targets that receive an `opacity` assignment.
    pub(crate) fn collect_opacity_writes(
        &self,
        static_targets: &mut Vec<String>,
        indexed_targets: &mut Vec<(String, usize)>,
    ) {
        walk_opacity_writes(&self.statements, static_targets, indexed_targets);
    }

    /// Return `true` if any assignment in this modifier block writes `z_index`.
    pub(crate) fn writes_z_index(&self) -> bool {
        struct ZIndexScanner(bool);
        impl<'ast> AstVisitor<'ast> for ZIndexScanner {
            fn visit_stmt(&mut self, stmt: &'ast Stmt) {
                if let Stmt::Assignment { property, .. } = stmt
                    && property == "z_index"
                {
                    self.0 = true;
                    return;
                }
                if !self.0 {
                    animatix_syntax::visit::walk_stmt(self, stmt);
                }
            }
        }
        let mut scanner = ZIndexScanner(false);
        for stmt in &self.statements {
            scanner.visit_stmt(stmt);
            if scanner.0 {
                return true;
            }
        }
        false
    }
}

/// Structural AST cache entry for a validated modifier block.
///
/// Keyed by span-normalized AST structure and exact IEEE-754 numeric literal bits
/// so editor rebuilds reuse the same [`ModifierBlock`] when only comments or
/// source line numbers change.
pub struct ModifierCache {
    source: Vec<Stmt>,
    numbers: Vec<u64>,
    pub(crate) block: Arc<ModifierBlock>,
}

impl ModifierCache {
    /// Normalize `body`, reuse a matching entry from `candidates` when present,
    /// or validate and cache a new [`ModifierBlock`].
    pub(crate) fn build(
        body: &[Stmt],
        candidates: &[Arc<Self>],
    ) -> Result<Arc<Self>, ModifierValidateError> {
        let mut key = CacheKey::default();
        let source = key.fold_stmts(body.to_vec());
        if let Some(hit) = candidates
            .iter()
            .find(|entry| entry.numbers == key.numbers && entry.source == source)
        {
            return Ok(Arc::clone(hit));
        }
        let _stage = crate::perf::ScopedStage::new(crate::perf::stage::MODIFIER_LOWER);
        let block = ModifierBlock::from_body(&source)?;
        Ok(Arc::new(Self {
            block: Arc::new(block),
            source,
            numbers: key.numbers,
        }))
    }
}

fn collect_always_roots(stmt: &Stmt, output: &mut Vec<Stmt>) -> Result<(), ModifierValidateError> {
    match stmt {
        Stmt::Always { body, .. } => {
            for inner in body {
                if matches!(inner, Stmt::Comment(..)) {
                    continue;
                }
                validate_modifier_stmt(inner)?;
                output.push(inner.clone());
            }
        },
        Stmt::Keyframe { body, .. }
        | Stmt::RelativeKeyframe { body, .. }
        | Stmt::RelativeEndKeyframe { body, .. } => {
            for inner in body {
                collect_always_roots(inner, output)?;
            }
        },
        _ => {},
    }
    Ok(())
}

pub(crate) fn validate_modifier_stmt(stmt: &Stmt) -> Result<(), ModifierValidateError> {
    match stmt {
        Stmt::Comment(..) => Ok(()),
        Stmt::Assignment { target, op, .. } => {
            if *op != AssignOp::Set {
                return Err(ModifierValidateError::CompoundAssignment);
            }
            if target.iter().any(TargetSegment::is_broadcast) {
                return Err(ModifierValidateError::BroadcastTarget);
            }
            let indexed_count =
                target.iter().filter(|s| matches!(s, TargetSegment::Indexed { .. })).count();
            if indexed_count > 1 {
                return Err(ModifierValidateError::UnsupportedStatement(
                    "multiple indexed target segments",
                ));
            }
            Ok(())
        },
        Stmt::LetDecl { .. } | Stmt::Return { .. } | Stmt::Expr { .. } => Ok(()),
        Stmt::Conditional {
            then_branch,
            else_branch,
            ..
        } => {
            for s in then_branch {
                validate_modifier_stmt(s)?;
            }
            if let Some(else_stmts) = else_branch {
                for s in else_stmts {
                    validate_modifier_stmt(s)?;
                }
            }
            Ok(())
        },
        Stmt::Match { arms, .. } => {
            for (_, body) in arms {
                for s in body {
                    validate_modifier_stmt(s)?;
                }
            }
            Ok(())
        },
        Stmt::ForLoop { body, .. } | Stmt::Block { body, .. } => {
            for s in body {
                validate_modifier_stmt(s)?;
            }
            Ok(())
        },
        _ => Err(ModifierValidateError::UnsupportedStatement("non-modifier statement")),
    }
}

/// Decompose an assignment `target` into either a static target path or an
/// indexed target `(joined_base, index_position, index_expr)`.
pub(crate) enum TargetKind<'a> {
    Static(Vec<&'a str>),
    Indexed {
        base: String,
        index_position: usize,
        index: &'a Expr,
    },
}

pub(crate) fn classify_target(target: &[TargetSegment]) -> Option<TargetKind<'_>> {
    if target.is_empty() {
        return None;
    }
    if let Some(pos) = target.iter().position(|s| matches!(s, TargetSegment::Indexed { .. })) {
        let TargetSegment::Indexed { base: _, index } = &target[pos] else {
            return None;
        };
        let mut parts = Vec::with_capacity(target.len());
        let mut index_position = 0usize;
        for (i, seg) in target.iter().enumerate() {
            match seg {
                TargetSegment::Static(label) => {
                    if i < pos {
                        index_position += label.split('.').count();
                    }
                    parts.push(label.as_str());
                },
                TargetSegment::Indexed { base: seg_base, .. } if i == pos => {
                    index_position += seg_base.split('.').count() - 1;
                    parts.push(seg_base.as_str());
                },
                _ => return None,
            }
        }
        Some(TargetKind::Indexed {
            base: parts.join("."),
            index_position,
            index,
        })
    } else {
        let mut static_parts = Vec::with_capacity(target.len());
        for seg in target {
            if let TargetSegment::Static(label) = seg {
                static_parts.push(label.as_str());
            } else {
                return None;
            }
        }
        Some(TargetKind::Static(static_parts))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetFilter {
    All,
    StatsSpatial,
    LayoutSizing,
}

fn property_affects_layout(property: &str) -> bool {
    matches!(
        property,
        "size"
            | "extent"
            | "width"
            | "height"
            | "radius"
            | "radius_x"
            | "radius_y"
            | "baseline"
            | "text"
            | "code"
            | "font_size"
            | "font_family"
            | "font_weight"
            | "font_style"
            | "line_height"
            | "letter_spacing"
            | "word_spacing"
            | "text_max_width"
            | "text_align"
            | "overflow"
            | "language"
            | "value"
            | "decimals"
            | "comma"
            | "roll"
            | "prefix"
            | "suffix"
            | "min_width"
            | "min_height"
            | "max_height"
            | "max_item_width"
            | "placement_mode"
    )
}

fn walk_written_targets(stmts: &[Stmt], filter: TargetFilter, out: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            Stmt::Assignment {
                target, property, ..
            } => {
                match filter {
                    TargetFilter::All => {},
                    TargetFilter::StatsSpatial => {
                        if !crate::timeline::property_registry::property_affects_scene_statistics(
                            property,
                        ) {
                            continue;
                        }
                    },
                    TargetFilter::LayoutSizing => {
                        if !property_affects_layout(property) {
                            continue;
                        }
                    },
                }
                match classify_target(target) {
                    Some(TargetKind::Static(parts)) => {
                        out.insert(parts.join("."));
                        if let Some(last) = parts.last() {
                            out.insert((*last).to_string());
                        }
                        if filter != TargetFilter::LayoutSizing
                            && let Some(first) = parts.first()
                        {
                            out.insert((*first).to_string());
                        }
                    },
                    Some(TargetKind::Indexed {
                        base,
                        index_position,
                        ..
                    }) => {
                        out.insert(base.clone());
                        let indexed_target =
                            base.split('.').take(index_position + 1).collect::<Vec<_>>().join(".");
                        out.insert(indexed_target.clone());
                        if let Some(indexed_leaf) = base.split('.').nth(index_position) {
                            out.insert(indexed_leaf.to_string());
                        }
                        if filter == TargetFilter::All
                            && let Some(root) = indexed_target.split('.').next()
                        {
                            out.insert(root.to_string());
                        }
                    },
                    None => {},
                }
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                walk_written_targets(then_branch, filter, out);
                if let Some(else_stmts) = else_branch {
                    walk_written_targets(else_stmts, filter, out);
                }
            },
            Stmt::Match { arms, .. } => {
                for (_, body) in arms {
                    walk_written_targets(body, filter, out);
                }
            },
            Stmt::ForLoop { body, .. } | Stmt::Block { body, .. } => {
                walk_written_targets(body, filter, out);
            },
            _ => {},
        }
    }
}

fn walk_opacity_writes(
    stmts: &[Stmt],
    static_targets: &mut Vec<String>,
    indexed_targets: &mut Vec<(String, usize)>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::Assignment {
                target, property, ..
            } if property == "opacity" => match classify_target(target) {
                Some(TargetKind::Static(parts)) => {
                    static_targets.push(parts.join("."));
                },
                Some(TargetKind::Indexed {
                    base,
                    index_position,
                    ..
                }) => {
                    indexed_targets.push((base, index_position));
                },
                None => {},
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                walk_opacity_writes(then_branch, static_targets, indexed_targets);
                if let Some(else_stmts) = else_branch {
                    walk_opacity_writes(else_stmts, static_targets, indexed_targets);
                }
            },
            Stmt::Match { arms, .. } => {
                for (_, body) in arms {
                    walk_opacity_writes(body, static_targets, indexed_targets);
                }
            },
            Stmt::ForLoop { body, .. } | Stmt::Block { body, .. } => {
                walk_opacity_writes(body, static_targets, indexed_targets);
            },
            _ => {},
        }
    }
}

#[derive(Default)]
struct CacheKey {
    numbers: Vec<u64>,
}

impl AstFolder for CacheKey {
    fn fold_stmts(&mut self, stmts: Vec<Stmt>) -> Vec<Stmt> {
        stmts
            .into_iter()
            .filter(|stmt| !matches!(stmt, Stmt::Comment(..)))
            .map(|stmt| self.fold_stmt(stmt))
            .collect()
    }

    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        let mut stmt = walk_fold_stmt(self, stmt);
        match &mut stmt {
            Stmt::Assignment {
                span, value_span, ..
            } => {
                *span = None;
                *value_span = None;
            },
            Stmt::LetDecl { span, .. }
            | Stmt::ForLoop { span, .. }
            | Stmt::Conditional { span, .. }
            | Stmt::Match { span, .. }
            | Stmt::Block { span, .. }
            | Stmt::Return { span, .. }
            | Stmt::Expr { span, .. } => *span = None,
            _ => {},
        }
        stmt
    }

    fn fold_expr(&mut self, expr: Expr) -> Expr {
        let mut expr = walk_fold_expr(self, expr);
        match &mut expr {
            Expr::Num(value)
            | Expr::Percent(value)
            | Expr::Angle(value)
            | Expr::Duration(value) => {
                self.numbers.push(value.to_bits());
            },
            Expr::Call(_, args) => {
                for arg in args {
                    arg.byte_span = None;
                }
            },
            _ => {},
        }
        expr
    }

    fn fold_property(&mut self, property: Property) -> Property {
        Property::new(property.name, self.fold_expr(property.value))
    }
}
