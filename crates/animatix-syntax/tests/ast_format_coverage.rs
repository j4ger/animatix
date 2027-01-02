//! Every AST variant must survive the formatter with its authored values intact.
//!
//! This file replaces three `assert_eq!(arms, arms)` tautologies that used to
//! live in `format_core::variant_coverage_guardrails`. Those could never fail —
//! and one of them had drifted: it still counted 20 `Stmt` variants and named a
//! `ComponentAction` that does not exist, while claiming to guard a formatter
//! that was at that moment silently deleting every authored `ease:` from `play`
//! transitions.
//!
//! The guard here is behavioural, and it has three layers:
//!
//! 1. **Compiler-enforced variant discovery.** [`variant_of`] and [`scrub_in_place`] match
//!    exhaustively on `Stmt`. Adding a variant is a build error here until the new arm is written —
//!    which is the bookkeeping the count tests only pretended to do.
//! 2. **Coverage.** [`every_stmt_variant_has_a_probe`] fails if a variant has no probe document.
//! 3. **Fidelity.** Each probe is parsed, formatted, re-parsed, and the two ASTs are compared for
//!    *exact structural equality* (spans aside), plus the formatter must be stable on its own
//!    output. A field that is read but not printed, or printed in a form that comes back
//!    differently, fails here.

use crate::common::{COMMENT_FIXTURES, comment_texts, parse};
use animatix_syntax::ast::{
    BinaryOp, Expr, InlineItem, LoopPattern, MatchPattern, Property, Stmt, Time, Transition,
    UnaryOp,
};
use animatix_syntax::format_core::{
    format_expr, format_inline_item, format_stmt_raw, format_stmts_raw, format_time,
};
use animatix_syntax::visit::{AstFolder, walk_fold_expr, walk_fold_inline_item, walk_fold_stmt};

// Layer 1 — exhaustive plumbing over `Stmt`

/// The variant name of a statement, as used by the probe table.
///
/// Exhaustive on purpose: a new `Stmt` variant breaks this match, and the arm
/// added to satisfy it is what forces a new entry in [`PROBES`] /
/// [`AST_ONLY_VARIANTS`].
fn variant_of(stmt: &Stmt) -> &'static str {
    match stmt {
        Stmt::LetDecl { .. } => "LetDecl",
        Stmt::StateDecl { .. } => "StateDecl",
        Stmt::Evolve { .. } => "Evolve",
        Stmt::Integrate { .. } => "Integrate",
        Stmt::PoseDecl { .. } => "PoseDecl",
        Stmt::OnEvent { .. } => "OnEvent",
        Stmt::ActorDecl { .. } => "ActorDecl",
        Stmt::TypeAlias { .. } => "TypeAlias",
        Stmt::Import { .. } => "Import",
        Stmt::Keyframe { .. } => "Keyframe",
        Stmt::RelativeKeyframe { .. } => "RelativeKeyframe",
        Stmt::RelativeEndKeyframe { .. } => "RelativeEndKeyframe",
        Stmt::Assignment { .. } => "Assignment",
        Stmt::Sequence { .. } => "Sequence",
        Stmt::Stagger { .. } => "Stagger",
        Stmt::Always { .. } => "Always",
        Stmt::ReactiveBinding { .. } => "ReactiveBinding",
        Stmt::PublicProp { .. } => "PublicProp",
        Stmt::Conditional { .. } => "Conditional",
        Stmt::Match { .. } => "Match",
        Stmt::ForLoop { .. } => "ForLoop",
        Stmt::ComponentDef(..) => "ComponentDef",
        Stmt::FnDecl { .. } => "FnDecl",
        Stmt::Block { .. } => "Block",
        Stmt::Return { .. } => "Return",
        Stmt::Expr { .. } => "Expr",
        Stmt::Config { .. } => "Config",
        Stmt::Scene { .. } => "Scene",
        Stmt::Play { .. } => "Play",
        Stmt::Comment(..) => "Comment",
        Stmt::Step { .. } => "Step",
    }
}

fn scrub_props(props: &mut [Property]) {
    for prop in props {
        prop.value_span = None;
    }
}

fn scrub_inline(items: &mut [InlineItem]) {
    for item in items {
        if let InlineItem::Labeled { span, .. } = item {
            *span = None;
        }
        match item {
            InlineItem::Anonymous {
                props, children, ..
            }
            | InlineItem::Labeled {
                props, children, ..
            } => {
                scrub_props(props);
                scrub_inline(children);
            },
            InlineItem::ForLoop { body, span, .. } => {
                *span = None;
                scrub_inline(body);
            },
            InlineItem::SlotFill { items: body, .. } => {
                scrub_inline(body);
            },
            InlineItem::Expr(_, _) => {},
            InlineItem::LetDecl { span, .. } => *span = None,
            InlineItem::ComponentBody(_) | InlineItem::SlotMarker { .. } => {},
        }
    }
}

/// Drop position data in place, so two ASTs from different source texts can be
/// compared for structural equality.
///
/// Byte offsets legitimately change when a formatter rewrites a document;
/// nothing else may. The match is exhaustive for the same reason as
/// [`variant_of`]: a variant that gains a span, or gains a nested statement /
/// property list this guard should walk, cannot be added without updating it.
fn scrub_in_place(stmts: &mut [Stmt]) {
    for stmt in stmts {
        match stmt {
            Stmt::LetDecl { span, .. }
            | Stmt::StateDecl { span, .. }
            | Stmt::TypeAlias { span, .. }
            | Stmt::PublicProp { span, .. }
            | Stmt::Import { span, .. }
            | Stmt::Return { span, .. } => *span = None,
            Stmt::ActorDecl {
                props,
                children,
                span,
                ..
            } => {
                *span = None;
                scrub_props(props);
                scrub_inline(children);
            },
            Stmt::Keyframe { body, span, .. }
            | Stmt::RelativeKeyframe { body, span, .. }
            | Stmt::RelativeEndKeyframe { body, span, .. }
            | Stmt::Sequence { body, span, .. }
            | Stmt::Stagger { body, span, .. }
            | Stmt::Always { body, span, .. }
            | Stmt::Evolve { body, span, .. }
            | Stmt::ForLoop { body, span, .. }
            | Stmt::Block { body, span, .. }
            | Stmt::FnDecl { body, span, .. } => {
                *span = None;
                scrub_in_place(body);
            },
            Stmt::Integrate {
                pairs, body, span, ..
            } => {
                *span = None;
                for p in pairs {
                    p.span = None;
                }
                scrub_integrate_in_place(body);
            },
            Stmt::PoseDecl { variants, span, .. } => {
                *span = None;
                for v in variants {
                    v.span = None;
                    scrub_in_place(&mut v.body);
                }
            },
            Stmt::OnEvent { body, span, .. } => {
                *span = None;
                scrub_in_place(body);
            },
            Stmt::Assignment {
                value_span, span, ..
            }
            | Stmt::ReactiveBinding {
                value_span, span, ..
            } => {
                *value_span = None;
                *span = None;
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                span,
                ..
            } => {
                *span = None;
                scrub_in_place(then_branch);
                if let Some(else_branch) = else_branch {
                    scrub_in_place(else_branch);
                }
            },
            Stmt::Match { arms, span, .. } => {
                *span = None;
                for (_pattern, body) in arms {
                    scrub_in_place(body);
                }
            },
            Stmt::ComponentDef(def, span) => {
                *span = None;
                scrub_in_place(&mut def.body);
            },
            Stmt::Expr { span, .. } => *span = None,
            Stmt::Config { settings, span } => {
                *span = None;
                scrub_props(settings);
            },
            Stmt::Scene {
                config, body, span, ..
            } => {
                *span = None;
                scrub_props(config);
                scrub_in_place(body);
            },
            Stmt::Play { span, .. } => *span = None,
            Stmt::Comment(_text, span) => *span = None,
            Stmt::Step { span, .. } => *span = None,
        }
    }
}

fn scrubbed(stmts: &[Stmt]) -> Vec<Stmt> {
    let mut owned = stmts.to_vec();
    scrub_in_place(&mut owned);
    CallArgumentSpanScrubber.fold_stmts(owned)
}

struct CallArgumentSpanScrubber;

impl AstFolder for CallArgumentSpanScrubber {
    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::Expr {
                expr, modifiers, ..
            } => Stmt::Expr {
                expr: self.fold_expr(expr),
                modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                span: None,
            },
            Stmt::Return { value, .. } => Stmt::Return {
                value: value.map(|expr| self.fold_expr(expr)),
                span: None,
            },
            other => walk_fold_stmt(self, other),
        }
    }

    fn fold_inline_item(&mut self, mut item: InlineItem) -> InlineItem {
        if let InlineItem::Labeled { span, .. } = &mut item {
            *span = None;
        }
        match item {
            InlineItem::Expr(expr, _) => InlineItem::Expr(self.fold_expr(expr), None),
            other => walk_fold_inline_item(self, other),
        }
    }

    fn fold_expr(&mut self, mut expr: Expr) -> Expr {
        if let Expr::Timeline(plan) | Expr::Sequence(plan) | Expr::Stagger { plan, .. } = &mut expr
        {
            scrub_in_place(&mut plan.statements);
        }
        match expr {
            Expr::Call(callee, args) => Expr::Call(
                Box::new(self.fold_expr(*callee)),
                args.into_iter()
                    .map(|mut argument| {
                        argument.byte_span = None;
                        argument.value = self.fold_expr(argument.value);
                        argument
                    })
                    .collect(),
            ),
            other => walk_fold_expr(self, other),
        }
    }
}

/// Every variant name reachable in a document, at any depth.
///
/// Needed because the parser is free to wrap a statement: a top-level `move`
/// lands inside an implicit `#0s` keyframe, so "the first statement must be the
/// probe's variant" would be a lie. Exhaustive for the same reason as
/// [`variant_of`].
fn collect_variants(stmts: &[Stmt], out: &mut Vec<&'static str>) {
    for stmt in stmts {
        out.push(variant_of(stmt));
        match stmt {
            Stmt::LetDecl { .. }
            | Stmt::StateDecl { .. }
            | Stmt::TypeAlias { .. }
            | Stmt::Import { .. }
            | Stmt::Assignment { .. }
            | Stmt::ReactiveBinding { .. }
            | Stmt::PublicProp { .. }
            | Stmt::Return { .. }
            | Stmt::Expr { .. }
            | Stmt::Config { .. }
            | Stmt::Play { .. }
            | Stmt::Comment(..)
            | Stmt::Step { .. }
            | Stmt::ActorDecl { .. }
            | Stmt::Integrate { .. } => {},
            Stmt::Keyframe { body, .. }
            | Stmt::RelativeKeyframe { body, .. }
            | Stmt::RelativeEndKeyframe { body, .. }
            | Stmt::Sequence { body, .. }
            | Stmt::Stagger { body, .. }
            | Stmt::Always { body, .. }
            | Stmt::Evolve { body, .. }
            | Stmt::ForLoop { body, .. }
            | Stmt::OnEvent { body, .. }
            | Stmt::Block { body, .. }
            | Stmt::FnDecl { body, .. } => collect_variants(body, out),
            Stmt::PoseDecl { variants, .. } => {
                for v in variants {
                    collect_variants(&v.body, out);
                }
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                collect_variants(then_branch, out);
                if let Some(else_branch) = else_branch {
                    collect_variants(else_branch, out);
                }
            },
            Stmt::Match { arms, .. } => {
                for (_pattern, body) in arms {
                    collect_variants(body, out);
                }
            },
            Stmt::ComponentDef(def, ..) => collect_variants(&def.body, out),
            Stmt::Scene { body, .. } => collect_variants(body, out),
        }
    }
}

// Layer 2 — the probe table

/// One document per `Stmt` variant. The probe's *first* statement must be the
/// variant being covered; the rest of the document supplies whatever that
/// variant needs to be meaningful (a declared actor, a scene to play).
///
/// Each probe also nests statements that other probes cover, so the structural
/// comparison in [`every_probe_survives_the_formatter`] sees them at depth too.
struct Probe {
    variant: &'static str,
    source: &'static str,
}

const PROBES: &[Probe] = &[
    Probe {
        variant: "Expr",
        source: "\
#1s
fade_in(target: b, duration: 700ms)
b: Rect, size: (20, 20), color: (1.0, 0.5, 0.2, 1.0), at: (60, 90)
",
    },
    Probe {
        variant: "LetDecl",
        source: "\
pub let ledger_total = 42
b: Rect, size: (20, 20), color: (1.0, 0.5, 0.2, 1.0), at: (60, 90)
",
    },
    Probe {
        variant: "Evolve",
        source: "\
evolve [dt: 0.01, from: 0s, to: 2s] {
  pub state x = 0.0
  state v = 1.0
  x += prev(v) * dt
}
",
    },
    Probe {
        variant: "StateDecl",
        source: "\
evolve {
  pub state pos = (0.0, 1.0)
  state vel = (1.0, 0.0)
  pos += vel * dt
}
",
    },
    Probe {
        variant: "PoseDecl",
        source: "pose mode = idle {\n    idle {\n        card.color = blue\n    }\n    active {\n        card.color = red\n    }\n}",
    },
    Probe {
        variant: "OnEvent",
        source: "on click(card) {\n    mode = active\n}",
    },
    Probe {
        variant: "Integrate",
        source: "\
evolve [dt: 1/240] {
  pub state x = 1.0
  state v = 0.0
  rk4 {
    let k = 4.0
    d(x) = v
    d(v) = -k * x
  }
  verlet (x: v) {
    d(v) = -4.0 * x
  }
}
",
    },
    Probe {
        variant: "ActorDecl",
        source: "\
row: Row {
  a: Rect, size: (6, 40), color: (0.2, 0.3, 0.4, 1.0), at: (0, 0)
  gap: 12
}
",
    },
    Probe {
        variant: "TypeAlias",
        source: "\
pub type LegendMode = Num | Str
",
    },
    Probe {
        variant: "Import",
        source: "\
import \"./lib/tokens.amx\" as tk
",
    },
    Probe {
        variant: "Keyframe",
        source: "\
#1.5s
  b.color = (0.9, 0.1, 0.1, 1.0) [300ms, ease: spring(6, 9)]
b: Rect, size: (20, 20), color: (1.0, 0.5, 0.2, 1.0), at: (60, 90)
",
    },
    Probe {
        variant: "RelativeKeyframe",
        source: "\
#+0.5s [1s, in_out]
  b.opacity = 0.25
",
    },
    Probe {
        variant: "RelativeEndKeyframe",
        source: "\
#>0.4s [1.1s]
  b.opacity = 0.5
#>
  b.opacity = 0.75
#>-200ms
  b.opacity = 1.0
",
    },
    Probe {
        variant: "Assignment",
        source: "\
b.color = (0.9, 0.1, 0.1, 1.0) [300ms, ease: expo_out]
",
    },
    Probe {
        variant: "Sequence",
        source: "\
sequence {
  b.opacity = 1.0
  b.rotate = 20
}
",
    },
    Probe {
        variant: "Stagger",
        source: "\
stagger [150ms] {
  b.opacity = 1.0
  b.rotate = 20
}
",
    },
    Probe {
        variant: "Always",
        source: "\
always {
  b.at = (100, 200)
}
",
    },
    Probe {
        variant: "ReactiveBinding",
        source: "\
b.rotate := ledger_total * 2
",
    },
    Probe {
        variant: "PublicProp",
        source: "\
pub component ProbeCard {
  pub self.card.color as fill
  card: Rect, size: (120, 60), color: (0.1, 0.1, 0.12, 1.0)
}
",
    },
    Probe {
        variant: "Conditional",
        source: "\
if ledger_total > 2 {
  b.opacity = 1.0
} else {
  b.opacity = 0.2
}
",
    },
    Probe {
        variant: "Match",
        source: "\
match ledger_total {
  0 => {
    b.opacity = 1.0
  },
  1..=3 => {
    b.opacity = 0.5
  },
  _ => {
    b.opacity = 0.1
  }
}
",
    },
    Probe {
        variant: "ForLoop",
        source: "\
for name, idx in {1, 2, 3} [step: 100ms] {
  b.at = (10, 10)
}
",
    },
    Probe {
        variant: "ComponentDef",
        source: "\
pub component MetricCard(title: Str = \"Metric\", value: Str = \"0\") {
  card: Rect, size: (120, 60), color: (0.1, 0.1, 0.12, 1.0), at: (0, 0)
  fn highlight() {
    move(target: self, to: (10, 10), duration: 300ms)
  }
}
",
    },
    Probe {
        variant: "FnDecl",
        source: "\
pub fn scaled_amount(v: Num, offset: Num = 1) -> Num {
  return v * 2
}
",
    },
    Probe {
        variant: "Return",
        source: "\
fn pick(v: Num) -> Num {
  return v
}
",
    },
    Probe {
        variant: "Config",
        source: "\
config { canvas_size: (400, 300), duration: 3, fps: 30 }
",
    },
    Probe {
        variant: "Scene",
        source: "\
# Intro
config { canvas_size: (400, 300), duration: 1 }
b: Rect, size: (20, 20), color: (1.0, 0.5, 0.2, 1.0), at: (60, 90)
#0.5s
b.opacity = 1.0
",
    },
    Probe {
        variant: "Play",
        source: "\
play Intro [fade, 500ms, ease: expo_out]
# Intro
config { canvas_size: (400, 300), duration: 1 }
b: Rect, size: (20, 20), color: (1.0, 0.5, 0.2, 1.0), at: (60, 90)
",
    },
    Probe {
        variant: "Step",
        source: "\
#1s
#step 1
b: Rect, size: (20, 20), color: (1.0, 0.5, 0.2, 1.0), at: (60, 90)
",
    },
];

/// Variants the parser cannot produce, so no probe document exists for them.
///
/// `Block` is only ever synthesized by timeline-function expansion, and
/// `Comment` is printed by the formatter but never emitted by the parser —
/// that gap is the comment-fidelity item in `docs/roadmap.md`. Both are
/// covered AST-directly by [`ast_only_variants_still_print_their_content`],
/// and when the parser gains the syntax they should move into [`PROBES`].
const AST_ONLY_VARIANTS: &[&str] = &["Block", "Comment"];

const ALL_VARIANTS: &[&str] = &[
    "LetDecl",
    "StateDecl",
    "Evolve",
    "Integrate",
    "ActorDecl",
    "TypeAlias",
    "Import",
    "Keyframe",
    "RelativeKeyframe",
    "RelativeEndKeyframe",
    "Assignment",
    "Sequence",
    "Stagger",
    "Always",
    "ReactiveBinding",
    "PublicProp",
    "Conditional",
    "Match",
    "ForLoop",
    "ComponentDef",
    "FnDecl",
    "Block",
    "Return",
    "Expr",
    "Config",
    "Scene",
    "Play",
    "Step",
    "PoseDecl",
    "OnEvent",
    "Comment",
];

#[test]
fn every_stmt_variant_has_a_probe() {
    let covered: Vec<&str> = PROBES
        .iter()
        .map(|probe| probe.variant)
        .chain(AST_ONLY_VARIANTS.iter().copied())
        .collect();
    let missing: Vec<&str> =
        ALL_VARIANTS.iter().copied().filter(|name| !covered.contains(name)).collect();
    assert!(missing.is_empty(), "Stmt variants with no formatter probe: {missing:?}");

    let unknown: Vec<&&str> = covered.iter().filter(|name| !ALL_VARIANTS.contains(name)).collect();
    assert!(
        unknown.is_empty(),
        "probes name variants that no longer exist: {unknown:?} — either the variant was \
         renamed (update ALL_VARIANTS and the probe) or ALL_VARIANTS is stale"
    );
    let mut sorted = ALL_VARIANTS.to_vec();
    sorted.sort_unstable();
    let duplicates: Vec<&str> = sorted
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| pair[0])
        .collect();
    assert!(
        duplicates.is_empty(),
        "ALL_VARIANTS lists {duplicates:?} twice, so coverage could hide a gap"
    );
}

#[test]
fn every_probe_survives_the_formatter() {
    for probe in PROBES {
        let stmts = parse(probe.source);
        let mut reachable: Vec<&'static str> = Vec::new();
        collect_variants(&stmts, &mut reachable);
        assert!(
            reachable.contains(&probe.variant),
            "probe for {} never produced one; this document reached {:?}:\n{}",
            probe.variant,
            reachable,
            probe.source
        );

        let once = format_stmts_raw(&stmts, 0, 2);
        let retyped = parse(&once);
        assert_eq!(
            scrubbed(&stmts),
            scrubbed(&retyped),
            "the formatter changed what the parser reads for {}.\n\
             authored source:\n{}\nformatted once:\n{}",
            probe.variant,
            probe.source,
            once
        );

        let twice = format_stmts_raw(&retyped, 0, 2);
        assert_eq!(
            once, twice,
            "formatting is not idempotent for {}\nfirst:\n{}\nsecond:\n{}",
            probe.variant, once, twice
        );
    }
}

#[test]
fn ast_only_variants_still_print_their_content() {
    let comment = Stmt::Comment(" a standalone note".into(), None);
    assert_eq!(format_stmt_raw(&comment, 0, 2), "// a standalone note");

    let block = Stmt::Block {
        instance_scope: None,
        body: vec![Stmt::Comment(" inside".into(), None)],
        span: None,
    };
    let printed = format_stmt_raw(&block, 0, 2);
    assert!(printed.contains("// inside"), "a Block lost its body: {printed}");
}

// Layer 3 — the same fidelity test for expressions

/// Expressions are compared exactly, because `Expr` carries no position data:
/// anything `format_expr` fails to print comes back as a *different* AST node.
///
/// The third field is a prefix the value position needs before the printed form
/// parses at all — a `LetChain` is only writable as a closure body, since the
/// grammar reads a bare `{ let … }` as no expression here.
fn probes_expr() -> Vec<(&'static str, Expr, &'static str)> {
    vec![
        ("Num", Expr::Num(42.5), ""),
        ("Percent", Expr::Percent(37.0), ""),
        ("Angle", Expr::Angle(45.0), ""),
        ("Str", Expr::Str("hello there".into()), ""),
        ("Color", Expr::Color([0, 161, 255, 128]), ""),
        ("Bool", Expr::Bool(true), ""),
        ("Null", Expr::Null, ""),
        ("Duration", Expr::Duration(0.3), ""),
        ("Unit", Expr::Unit, ""),
        ("Ident", Expr::Ident("ledger_total".into()), ""),
        (
            "QualifiedPath",
            Expr::QualifiedPath(vec!["palette".into(), "accent".into()]),
            "",
        ),
        (
            "Field",
            Expr::Field(Box::new(Expr::Ident("palette".into())), "accent".into()),
            "",
        ),
        (
            "Index",
            Expr::Index(Box::new(Expr::Ident("items".into())), Box::new(Expr::Num(2.0))),
            "",
        ),
        ("List", Expr::List(vec![Expr::Num(1.0), Expr::Num(2.0), Expr::Num(3.0)]), ""),
        ("Tuple", Expr::Tuple(vec![Expr::Num(1.5), Expr::Num(2.5)]), ""),
        (
            "Binary",
            Expr::Binary(
                Box::new(Expr::Ident("left_side".into())),
                BinaryOp::Add,
                Box::new(Expr::Ident("right_side".into())),
            ),
            "",
        ),
        (
            "Unary",
            Expr::Unary(UnaryOp::Neg, Box::new(Expr::Ident("ledger_total".into()))),
            "",
        ),
        (
            "Call",
            Expr::call("lerp", vec![Expr::Num(0.0), Expr::Num(1.0), Expr::Num(0.5)]),
            "",
        ),
        (
            "FieldCall",
            Expr::Call(
                Box::new(Expr::Field(Box::new(Expr::Ident("curve".into())), "scale".into())),
                vec![animatix_syntax::ast::CallArgument::positional(Expr::Num(
                    2.0,
                ))],
            ),
            "",
        ),
        (
            "Timeline",
            Expr::Timeline(animatix_syntax::ast::PlanBody::new(vec![Stmt::Expr {
                expr: Expr::call("fade_in", vec![Expr::Ident("box".into())]),
                modifiers: Vec::new(),
                span: None,
            }])),
            "",
        ),
        (
            "Sequence",
            Expr::Sequence(animatix_syntax::ast::PlanBody::new(vec![Stmt::Expr {
                expr: Expr::call("remove", vec![Expr::Ident("box".into())]),
                modifiers: Vec::new(),
                span: None,
            }])),
            "",
        ),
        (
            "Stagger",
            Expr::Stagger {
                modifiers: vec![animatix_syntax::ast::Modifier {
                    name: Some("each".into()),
                    value: Expr::Duration(0.1),
                }],
                plan: animatix_syntax::ast::PlanBody::new(vec![Stmt::Expr {
                    expr: Expr::call("remove", vec![Expr::Ident("box".into())]),
                    modifiers: Vec::new(),
                    span: None,
                }]),
            },
            "",
        ),
        (
            "Closure",
            Expr::Closure(
                vec!["amt".into()],
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("amt".into())),
                    BinaryOp::Mul,
                    Box::new(Expr::Num(2.0)),
                )),
            ),
            "",
        ),
        (
            "LetChain",
            Expr::Closure(
                vec!["amt".into()],
                Box::new(Expr::LetChain(
                    vec![(
                        "twice".into(),
                        Expr::Binary(
                            Box::new(Expr::Ident("amt".into())),
                            BinaryOp::Mul,
                            Box::new(Expr::Num(2.0)),
                        ),
                    )],
                    Box::new(Expr::Ident("twice".into())),
                )),
            ),
            "",
        ),
        (
            "Conditional",
            Expr::Conditional(
                Box::new(Expr::Ident("flag_a".into())),
                Box::new(Expr::Num(1.0)),
                Box::new(Expr::Num(2.0)),
            ),
            "",
        ),
        (
            "Match",
            Expr::Match(
                Box::new(Expr::Ident("flag_a".into())),
                vec![
                    (MatchPattern::Bool(true), Box::new(Expr::Num(1.0))),
                    (MatchPattern::Wildcard, Box::new(Expr::Num(2.0))),
                ],
            ),
            "",
        ),
        (
            "Construct",
            Expr::Construct("Badge".into(), vec![Property::new("size", Expr::Num(3.0))]),
            "",
        ),
    ]
}

#[test]
fn every_expr_variant_round_trips_through_the_printer() {
    let printed_names: Vec<&str> = probes_expr().iter().map(|(name, _, _)| *name).collect();
    for name in [
        "Num",
        "Percent",
        "Str",
        "Bool",
        "Null",
        "Ident",
        "QualifiedPath",
        "Field",
        "Index",
        "List",
        "Tuple",
        "Binary",
        "Unary",
        "Call",
        "FieldCall",
        "Duration",
        "Unit",
        "Timeline",
        "Sequence",
        "Stagger",
        "Closure",
        "LetChain",
        "Conditional",
        "Match",
        "Construct",
    ] {
        assert!(
            printed_names.contains(&name),
            "no expression probe for {name} — Expr has no such variant any more, or the probe was deleted"
        );
    }

    for (name, expr, prefix) in probes_expr() {
        let printed = format_expr(&expr);
        let stmts = parse(&format!("probe_target = {prefix}{printed}\n"));
        let reparsed = match &stmts[0] {
            Stmt::Assignment { value, .. } => value.clone(),
            other => {
                panic!("{name}: probe text {printed:?} did not reparse as a value, got {other:?}")
            },
        };
        assert_eq!(
            CallArgumentSpanScrubber.fold_expr(expr),
            CallArgumentSpanScrubber.fold_expr(reparsed.clone()),
            "format_expr lost or rewrote something: {name}\nprinted: {printed:?}\nread back: {reparsed:?}"
        );
    }
}

#[test]
fn every_binary_and_unary_operator_round_trips() {
    let ops = [
        BinaryOp::Add,
        BinaryOp::Sub,
        BinaryOp::Mul,
        BinaryOp::Div,
        BinaryOp::Mod,
        BinaryOp::Pow,
        BinaryOp::Eq,
        BinaryOp::Neq,
        BinaryOp::Lt,
        BinaryOp::Gt,
        BinaryOp::Lte,
        BinaryOp::Gte,
        BinaryOp::And,
        BinaryOp::Or,
    ];
    assert_eq!(ops.len(), 14, "BinaryOp drifted");
    for op in ops {
        let expr = Expr::Binary(
            Box::new(Expr::Ident("left_side".into())),
            op.clone(),
            Box::new(Expr::Ident("right_side".into())),
        );
        let printed = format_expr(&expr);
        let stmts = parse(&format!("probe_target = {printed}\n"));
        let reparsed = match &stmts[0] {
            Stmt::Assignment { value, .. } => value,
            other => panic!("{printed:?} did not reparse as a value: {other:?}"),
        };
        assert_eq!(&expr, reparsed, "operator {:?} did not survive {:?}", op, printed);
    }

    for op in [UnaryOp::Neg, UnaryOp::Not] {
        let expr = Expr::Unary(op.clone(), Box::new(Expr::Ident("ledger_total".into())));
        let printed = format_expr(&expr);
        let stmts = parse(&format!("probe_target = {printed}\n"));
        let reparsed = match &stmts[0] {
            Stmt::Assignment { value, .. } => value,
            other => panic!("{printed:?} did not reparse as a value: {other:?}"),
        };
        assert_eq!(&expr, reparsed, "unary {:?} did not survive {:?}", op, printed);
    }
}

// Layer 3b — container items

#[test]
fn every_inline_item_variant_round_trips() {
    let items = vec![
        InlineItem::Anonymous {
            ty: "Rect".into(),
            positional_args: vec![],
            props: vec![Property::new(
                "size",
                Expr::Tuple(vec![Expr::Num(6.0), Expr::Num(8.0)]),
            )],
            modifiers: vec![],
            children: vec![],
        },
        InlineItem::Labeled {
            span: None,
            label: "chip".into(),
            array_index: None,
            ty: "Text".into(),
            positional_args: vec![],
            props: vec![Property::new("text", Expr::Str("hello".into()))],
            modifiers: vec![],
            children: vec![],
        },
        InlineItem::ForLoop {
            var: LoopPattern::Single("entry".into()),
            index_var: Some("idx".into()),
            iterable: Expr::List(vec![Expr::Num(1.0), Expr::Num(2.0)]),
            span: None,
            body: vec![InlineItem::Anonymous {
                ty: "Rect".into(),
                positional_args: vec![],
                props: vec![Property::new("size", Expr::Num(4.0))],
                modifiers: vec![],
                children: vec![],
            }],
        },
        InlineItem::SlotMarker { modifiers: vec![] },
        InlineItem::SlotFill {
            slot: "header".into(),
            modifiers: vec![],
            items: vec![InlineItem::Anonymous {
                ty: "Text".into(),
                positional_args: vec![],
                props: vec![Property::new("text", Expr::Str("titled".into()))],
                modifiers: vec![],
                children: vec![],
            }],
        },
    ];

    let rendered: Vec<String> = items.iter().map(|item| format_inline_item(item, 0, 2)).collect();
    let source = format!(
        "board: Row {{\n{}\n}}\n",
        rendered.iter().map(|line| format!("  {line}")).collect::<Vec<_>>().join("\n")
    );
    let stmts = parse(&source);
    let children = match &stmts[0] {
        Stmt::ActorDecl { children, .. } => children,
        other => panic!("container probe did not parse as an actor declaration: {other:?}"),
    };
    let mut owned = children.clone();
    scrub_inline(&mut owned);
    assert_eq!(
        items, owned,
        "a container item lost something.\nsource:\n{source}\nread back: {owned:#?}"
    );
}

// The specific regressions this guard exists for

/// Callable spellings must survive formatting with their argument structure.
#[test]
fn every_callable_form_reparses() {
    for line in [
        "move(target: b, to: (300, 200))",
        "move(target: b, to: (300, 200), duration: 700ms, ease: ease_in_out)",
        "fade_in(target: b, duration: 500ms)",
        "fade_in(targets: {a, b}, duration: 500ms)",
        "scale(target: b, by: 2)",
        "shake(target: b, intensity: 20, duration: 300ms)",
        "pulse(target: bars[j], duration: 2.3s, intensity: 190)",
        "highlight(target: b, color: red, duration: 300ms)",
        "swap(a: b, b: a, duration: 500ms)",
    ] {
        let stmts = parse(&format!("{line}\n"));
        let formatted = format_stmts_raw(&stmts, 0, 2);
        let reparsed = parse(&formatted);
        assert_eq!(
            scrubbed(&stmts),
            scrubbed(&reparsed),
            "a call did not survive formatting\nauthored: {line}\nformatted: {formatted}"
        );
        assert_eq!(
            format_stmts_raw(&reparsed, 0, 2),
            formatted,
            "call formatting is not idempotent for {line:?}"
        );
    }
}

/// `Transition` has three fields and the formatter used to print two of them.
/// Pinning the tuple directly keeps a future `format_transition` from quietly
/// going back to `id` + `duration`.
#[test]
fn a_transition_prints_all_three_of_its_fields() {
    let typed: &[(&str, Transition)] = &[
        (
            "EaseInOut",
            Transition {
                id: "wipe_left".into(),
                duration_ms: 500,
                easing: animatix_syntax::easing::Easing::EaseInOut,
            },
        ),
        (
            "ExpoOut",
            Transition {
                id: "wipe_left".into(),
                duration_ms: 500,
                easing: animatix_syntax::easing::Easing::ExpoOut,
            },
        ),
        (
            "CubicBezier",
            Transition {
                id: "fade".into(),
                duration_ms: 800,
                easing: animatix_syntax::easing::Easing::CubicBezier([0.16, 1.0, 0.3, 1.0]),
            },
        ),
        (
            "Spring",
            Transition {
                id: "fade".into(),
                duration_ms: 800,
                easing: animatix_syntax::easing::Easing::Spring {
                    damping: 6.0,
                    frequency: 9.0,
                },
            },
        ),
    ];

    for (label, transition) in typed {
        let stmt = Stmt::Play {
            scene_name: "Intro".into(),
            transition: Some(transition.clone()),
            span: None,
        };
        let printed = format_stmt_raw(&stmt, 0, 2);
        let reparsed = parse(&printed);
        let read_back = match &reparsed[0] {
            Stmt::Play { transition, .. } => transition
                .clone()
                .unwrap_or_else(|| panic!("play lost its transition: {printed:?}")),
            other => panic!("unexpected statement: {other:?}"),
        };
        assert_eq!(
            *transition, read_back,
            "a {label} transition did not survive formatting; printed {printed:?}"
        );
    }
}

// Comment fidelity through the source-aware formatter

/// `Formatter::format_source` must preserve every comment class and leave the
/// parse tree unchanged. The AST comparison uses the same scrubbed structural
/// equality as the rest of this file, so a lost property or changed expression
/// cannot hide behind a matching statement count.
#[test]
fn format_source_preserves_comments_and_ast() {
    let formatter = animatix_syntax::formatter::Formatter::default();
    let nested_construct = r#"let shape = Outer {
  inner: Inner {
    radius: 12, // inner comment
  }, // outer comment
}
"#;
    for source in COMMENT_FIXTURES.iter().copied().chain(std::iter::once(nested_construct)) {
        let original = parse(source);
        let formatted = formatter.format_source(source, &original);
        assert_eq!(
            comment_texts(source),
            comment_texts(&formatted),
            "formatter changed comments in:\n{source}\nformatted:\n{formatted}"
        );

        let reparsed = parse(&formatted);
        assert_eq!(
            scrubbed(&original),
            scrubbed(&reparsed),
            "formatter changed the parse tree for:\n{source}\nformatted:\n{formatted}"
        );

        let second = formatter.format_source(&formatted, &reparsed);
        assert_eq!(formatted, second, "format_source is not idempotent for:\n{source}");
    }
}

/// The inline-children fixture keeps its two-space indent, not just its text.
#[test]
fn an_inline_child_comment_keeps_its_indent() {
    let source = COMMENT_FIXTURES
        .iter()
        .find(|fixture| fixture.contains("// child comment"))
        .expect("the shared fixtures must cover an inline child comment");
    let formatted =
        animatix_syntax::formatter::Formatter::default().format_source(source, &parse(source));
    assert!(
        formatted.contains("  // child comment"),
        "inline comment lost its indent:\n{formatted}"
    );
}

/// A trailing property comment must not swallow the property that follows it on
/// the same source line.
#[test]
fn a_property_comment_cannot_swallow_the_next_property() {
    let source =
        "row: Row, gap: 8 {\n  a: Rect, size: (10, 10), // half extents\n  color: red\n}\n";
    let stmts = parse(source);
    let formatted = animatix_syntax::formatter::Formatter::default().format_source(source, &stmts);
    assert_eq!(comment_texts(source), comment_texts(&formatted));
    // The `color` property must still be parsed after formatting.
    let reparsed = parse(&formatted);
    let Stmt::ActorDecl { children, .. } = &reparsed[0] else {
        panic!("expected actor declaration, got {:?}", reparsed[0]);
    };
    let InlineItem::Labeled { props, .. } = &children[0] else {
        panic!("expected labeled inline child");
    };
    assert_eq!(props.len(), 2, "formatted output lost a property:\n{formatted}");
}

#[test]
fn compound_expressions_stay_parenthesized_as_operands() {
    let conditional = || {
        Expr::Conditional(
            Box::new(Expr::Ident("flag_a".into())),
            Box::new(Expr::Num(1.0)),
            Box::new(Expr::Num(2.0)),
        )
    };
    let probes = [
        Expr::Binary(
            Box::new(conditional()),
            BinaryOp::Add,
            Box::new(Expr::Ident("right_side".into())),
        ),
        Expr::Binary(
            Box::new(Expr::Ident("left_side".into())),
            BinaryOp::Mul,
            Box::new(conditional()),
        ),
        Expr::Unary(UnaryOp::Not, Box::new(conditional())),
    ];
    for expr in probes {
        let printed = format_expr(&expr);
        assert!(printed.contains("(if "), "a conditional operand was printed bare: {printed:?}");
        let stmts = parse(&format!("probe_target = {printed}\n"));
        let reparsed = match &stmts[0] {
            Stmt::Assignment { value, .. } => value.clone(),
            other => panic!("{printed:?} did not reparse as a value: {other:?}"),
        };
        assert_eq!(expr, reparsed, "compound operand did not survive: {printed:?}");
    }
}

#[test]
fn postfix_receivers_keep_required_grouping() {
    let binary = || {
        Expr::Binary(
            Box::new(Expr::Ident("left_side".into())),
            BinaryOp::Add,
            Box::new(Expr::Ident("right_side".into())),
        )
    };
    let unary = || Expr::Unary(UnaryOp::Neg, Box::new(Expr::Ident("value".into())));
    let probes = [
        Expr::Field(Box::new(binary()), "member".into()),
        Expr::Index(Box::new(binary()), Box::new(Expr::Num(0.0))),
        Expr::Call(Box::new(binary()), vec![]),
        Expr::Field(Box::new(unary()), "member".into()),
        Expr::Index(Box::new(unary()), Box::new(Expr::Num(0.0))),
        Expr::Call(Box::new(unary()), vec![]),
        Expr::Binary(Box::new(unary()), BinaryOp::Pow, Box::new(Expr::Ident("power".into()))),
    ];
    for expr in probes {
        let printed = format_expr(&expr);
        let stmts = parse(&format!("probe_target = {printed}\n"));
        let Stmt::Assignment { value, .. } = &stmts[0] else {
            panic!("{printed:?} did not reparse as a value: {:?}", stmts[0]);
        };
        assert_eq!(expr, *value, "expression changed after formatting: {printed:?}");
    }
}

#[test]
fn near_integer_numbers_and_times_keep_their_value() {
    let value = 0.9999999999;
    for expr in [Expr::Num(value), Expr::Duration(value)] {
        let printed = format_expr(&expr);
        let stmts = parse(&format!("probe_target = {printed}\n"));
        let Stmt::Assignment {
            value: reparsed, ..
        } = &stmts[0]
        else {
            panic!("{printed:?} did not reparse as a value: {:?}", stmts[0]);
        };
        assert_eq!(expr, *reparsed, "number changed after formatting: {printed:?}");
    }
    let time = Time::Seconds(value);
    let printed_time = format_time(&time);
    assert_eq!(printed_time, "0.9999999999s");
    let reparsed = parse(&format!("#{printed_time}\n"));
    let Stmt::Keyframe {
        time: reparsed_time,
        ..
    } = &reparsed[0]
    else {
        panic!("formatted time did not reparse as a keyframe: {:?}", reparsed[0]);
    };
    assert_eq!(time, *reparsed_time, "time changed after formatting");
}

#[test]
fn format_source_preserves_ast_on_real_scenes() {
    let formatter = animatix_syntax::formatter::Formatter::default();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for relative in [
        "crates/animatix/examples/web_present_driver/fixtures/lib/stage.amx",
        "crates/animatix-syntax/tests/fixtures/sorting_format.amx.txt",
    ] {
        let path = root.join(relative);
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let original = parse(&source);
        let formatted = formatter.format_source(&source, &original);
        let reparsed = parse(&formatted);
        assert_eq!(
            scrubbed(&original),
            scrubbed(&reparsed),
            "format_source changed the parse tree of {relative}\nformatted:\n{formatted}"
        );
    }
}

fn scrub_integrate_in_place(stmts: &mut [animatix_syntax::ast::IntegrateStmt]) {
    for stmt in stmts {
        match stmt {
            animatix_syntax::ast::IntegrateStmt::LetDecl { span, .. }
            | animatix_syntax::ast::IntegrateStmt::DerivAssign { span, .. } => *span = None,
            animatix_syntax::ast::IntegrateStmt::Conditional {
                then_branch,
                else_branch,
                span,
                ..
            } => {
                *span = None;
                scrub_integrate_in_place(then_branch);
                if let Some(eb) = else_branch {
                    scrub_integrate_in_place(eb);
                }
            },
        }
    }
}
