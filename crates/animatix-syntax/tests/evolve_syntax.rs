//! Surface, typecheck, formatting, symbol-table, and component-hygiene tests for `evolve`.

use std::path::PathBuf;

use animatix_syntax::ast::{AssignOp, Expr, InlineItem, Stmt};
use animatix_syntax::diagnostics::DiagnosticCode;
use animatix_syntax::formatter::Formatter;
use animatix_syntax::module::{ModuleGraph, SourceAccess};
use animatix_syntax::parser::{parse_source, parse_source_with_occurrences};
use animatix_syntax::symbol_table::{LabelKind, SymbolTable};

fn parse(source: &str) -> Vec<Stmt> {
    let (ast, errors) = parse_source(source);
    assert!(errors.is_empty(), "unexpected parse errors for {source:?}: {errors:?}");
    ast.expect("parsed AST")
}

fn load_and_typecheck(source: &str) -> (Vec<Stmt>, Vec<animatix_syntax::diagnostics::Diagnostic>) {
    let path = PathBuf::from("/virtual/evolve-test.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(path.clone(), source.to_string());
    let mut program = graph.load_program(&path).expect("source should parse and load");
    let diagnostics = program.typecheck();
    let expanded = program.expand_components().expect("component expansion should succeed");
    (expanded.statements, diagnostics)
}

fn typecheck(source: &str) -> Vec<animatix_syntax::diagnostics::Diagnostic> {
    load_and_typecheck(source).1
}

#[test]
fn parses_evolve_with_and_without_modifiers() {
    let src = "\
evolve [dt: 0.01, from: 0s, to: 4s] {
  pub state x = 0.0
  state v = 1.0
  v *= 0.99
  v -= 9.8 * dt
  x += prev(v) * dt
}

evolve {
  pub state flag = false
  flag = true
}
";
    let stmts = parse(src);
    assert_eq!(stmts.len(), 2);

    match &stmts[0] {
        Stmt::Evolve {
            modifiers, body, ..
        } => {
            assert_eq!(modifiers.len(), 3);
            assert_eq!(modifiers[0].name.as_deref(), Some("dt"));
            assert_eq!(modifiers[1].name.as_deref(), Some("from"));
            assert_eq!(modifiers[2].name.as_deref(), Some("to"));
            assert_eq!(body.len(), 5);
            assert!(matches!(
                &body[0],
                Stmt::StateDecl {
                    is_pub: true,
                    name,
                    ..
                } if name == "x"
            ));
            assert!(matches!(
                &body[1],
                Stmt::StateDecl {
                    is_pub: false,
                    name,
                    ..
                } if name == "v"
            ));
            let ops: Vec<AssignOp> = body[2..]
                .iter()
                .filter_map(|s| match s {
                    Stmt::Assignment { op, .. } => Some(*op),
                    _ => None,
                })
                .collect();
            assert_eq!(
                ops,
                [
                    AssignOp::MulAssign,
                    AssignOp::SubAssign,
                    AssignOp::AddAssign
                ]
            );
        },
        other => panic!("expected Stmt::Evolve, got {other:?}"),
    }

    match &stmts[1] {
        Stmt::Evolve {
            modifiers, body, ..
        } => {
            assert!(modifiers.is_empty());
            assert_eq!(body.len(), 2);
        },
        other => panic!("expected Stmt::Evolve, got {other:?}"),
    }
}

#[test]
fn formats_evolve_and_state_roundtrip() {
    let src = "\
evolve [dt: 0.01, from: 0s, to: 2s] {
  pub state pos = (0.0, 1.0)
  state vel = (1.0, 0.0)
  pos += prev(vel) * dt
}
";
    let formatter = Formatter::default();
    let ast = parse(src);
    let formatted_once = formatter.format(&ast);
    let reparsed = parse(&formatted_once);
    let formatted_twice = formatter.format(&reparsed);
    assert_eq!(formatted_once, formatted_twice, "formatter should be idempotent");
    assert!(matches!(&reparsed[0], Stmt::Evolve { .. }));
}

#[test]
fn valid_evolve_with_pub_state_and_prev_typechecks_cleanly() {
    let src = "\
let gravity = 9.8
evolve [dt: 0.01, from: 0s, to: 4s] {
  pub state x = 0.0
  pub state pos = (0.0, 100.0)
  state v = 0.0
  let accel = -gravity
  v += accel * dt
  x += prev(v) * dt
  pos += (v * dt, 0.0)
}
ball: Circle, radius: 12
always {
  ball.at = pos
}
";
    let diags = typecheck(src);
    assert!(diags.is_empty(), "expected clean typecheck, got {diags:?}");
}

#[test]
fn pub_state_is_exported_as_state_symbol_while_private_state_is_local() {
    let src = "\
evolve [dt: 0.01] {
  pub state theta = 0.5
  state omega = 0.0
  omega += -9.8 * sin(prev(theta)) * dt
  theta += omega * dt
}
let out = theta
";
    let (ast, errors, occurrences) = parse_source_with_occurrences(src);
    assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");
    let ast = ast.expect("parsed AST");
    let symbols = SymbolTable::build(&ast);

    let theta = symbols.labels.get("theta").expect("pub state theta should be in symbol table");
    assert_eq!(theta.kind, LabelKind::State);
    assert!(theta.is_pub);
    assert!(
        !symbols.labels.contains_key("omega"),
        "private state omega must not leak into outer symbol table"
    );

    let theta_decl = occurrences
        .iter()
        .find(|o| o.name == "theta" && o.declaration)
        .expect("theta declaration occurrence");
    let theta_outer_ref = occurrences
        .iter()
        .rfind(|o| o.name == "theta" && !o.declaration)
        .expect("outer theta reference occurrence");
    let omega_decl = occurrences
        .iter()
        .find(|o| o.name == "omega" && o.declaration)
        .expect("omega declaration occurrence");

    assert_eq!(
        theta_decl.scope_id, theta_outer_ref.scope_id,
        "pub state declaration should live in the enclosing scope"
    );
    assert_ne!(
        omega_decl.scope_id, theta_outer_ref.scope_id,
        "private state declaration should live in evolve's inner scope"
    );
}

#[test]
fn pub_state_is_read_only_outside_evolve() {
    let src_always = "\
evolve [dt: 0.01] {
  pub state x = 0.0
  x += dt
}
always {
  x = 1.0
}
";
    let diags_always = typecheck(src_always);
    assert!(
        diags_always.iter().any(|d| d.code == DiagnosticCode::InvalidAssignmentTarget),
        "expected InvalidAssignmentTarget for writing pub state in always, got {diags_always:?}"
    );

    let src_second_evolve = "\
evolve [dt: 0.01] {
  pub state x = 0.0
  x += dt
}
evolve [dt: 0.01] {
  pub state y = x
  x = 2.0
  y += x * dt
}
";
    let diags_second = typecheck(src_second_evolve);
    assert!(
        diags_second
            .iter()
            .any(|d| d.code == DiagnosticCode::EvolveCannotMutateOuterVar),
        "expected EvolveCannotMutateOuterVar for mutating pub state from another evolve, got {diags_second:?}"
    );
}

#[test]
fn rejects_actor_property_write_and_actor_decl_inside_evolve() {
    let src = "\
ball: Circle, radius: 10
evolve [dt: 0.01] {
  state x = 0.0
  x += dt
  ball.at = (x, 0.0)
  other: Rect, size: (10, 10)
}
";
    let diags = typecheck(src);
    let actor_write_errors = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::EvolveCannotWriteActorProperty)
        .count();
    assert_eq!(
        actor_write_errors, 2,
        "expected 2 EvolveCannotWriteActorProperty diagnostics, got {diags:?}"
    );
}

#[test]
fn rejects_nested_evolve() {
    let src = "\
evolve [dt: 0.01] {
  state x = 0.0
  evolve [dt: 0.01] {
    state y = 0.0
    y += dt
  }
  x += dt
}
";
    let diags = typecheck(src);
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::EvolveNestedNotAllowed),
        "expected EvolveNestedNotAllowed, got {diags:?}"
    );
}

#[test]
fn rejects_state_decl_outside_evolve() {
    let src = "\
state x = 0.0
pub state y = 1.0
";
    let diags = typecheck(src);
    let count = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::EvolveStateDeclOutsideEvolve)
        .count();
    assert_eq!(count, 2, "expected 2 EvolveStateDeclOutsideEvolve diagnostics, got {diags:?}");
}

#[test]
fn rejects_state_decl_not_at_top_of_evolve() {
    let src = "\
evolve [dt: 0.01] {
  state x = 0.0
  x += dt
  state late = 1.0
  if x > 0.5 {
    state nested = 2.0
  }
}
";
    let diags = typecheck(src);
    let count = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::EvolveStateDeclNotAtTop)
        .count();
    assert_eq!(count, 2, "expected 2 EvolveStateDeclNotAtTop diagnostics, got {diags:?}");
}

#[test]
fn rejects_duplicate_state_and_outer_collision() {
    let src = "\
let shared = 1.0
evolve [dt: 0.01] {
  state x = 0.0
  state x = 1.0
  pub state shared = 2.0
  x += dt
}
";
    let diags = typecheck(src);
    let count = diags.iter().filter(|d| d.code == DiagnosticCode::EvolveDuplicateState).count();
    assert_eq!(count, 2, "expected 2 EvolveDuplicateState diagnostics, got {diags:?}");
}

#[test]
fn rejects_mutating_outer_variable_inside_evolve() {
    let src = "\
let outer = 1.0
evolve [dt: 0.01] {
  state x = 0.0
  let local = 2.0
  local += 1.0
  outer = 3.0
  dt = 0.02
  x += local * dt
}
";
    let diags = typecheck(src);
    let count = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::EvolveCannotMutateOuterVar)
        .count();
    assert_eq!(
        count, 2,
        "expected EvolveCannotMutateOuterVar for `outer` and `dt` (but not `local`), got {diags:?}"
    );
}

#[test]
fn prev_validation_inside_and_outside_evolve() {
    let src_outside = "\
let x = 1.0
let y = prev(x)
";
    let diags_outside = typecheck(src_outside);
    assert!(
        diags_outside.iter().any(|d| d.code == DiagnosticCode::EvolvePrevInvalidArg),
        "expected EvolvePrevInvalidArg outside evolve, got {diags_outside:?}"
    );

    let src_bad_arg = "\
evolve [dt: 0.01] {
  state x = 0.0
  let tmp = 1.0
  x += prev(tmp) * dt
  x += prev(x + 1.0) * dt
}
";
    let diags_bad = typecheck(src_bad_arg);
    let count = diags_bad
        .iter()
        .filter(|d| d.code == DiagnosticCode::EvolvePrevInvalidArg)
        .count();
    assert_eq!(count, 2, "expected 2 EvolvePrevInvalidArg diagnostics, got {diags_bad:?}");
}

#[test]
fn rejects_unsupported_state_types() {
    let src = "\
evolve [dt: 0.01] {
  state label = \"bad\"
  state tint = red
  state ok_num = 1.0
  state ok_vec2 = (1.0, 2.0)
  state ok_vec3 = (1.0, 2.0, 3.0)
  state ok_bool = true
  ok_num += dt
}
";
    let diags = typecheck(src);
    let count = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::EvolveUnsupportedStateType)
        .count();
    assert_eq!(count, 2, "expected 2 EvolveUnsupportedStateType diagnostics, got {diags:?}");
}

#[test]
fn rejects_invalid_evolve_modifiers() {
    let src = "\
evolve [1s, unknown: 5, to: 2s, duration: 2s, sample_rate: \"fast\"] {
  state x = 0.0
  x += dt
}
";
    let diags = typecheck(src);
    let count = diags.iter().filter(|d| d.code == DiagnosticCode::EvolveInvalidModifier).count();
    assert!(count >= 4, "expected >= 4 EvolveInvalidModifier diagnostics, got {diags:?}");
}

#[test]
fn rejects_unsupported_compound_op_on_bool_state() {
    let src = "\
evolve [dt: 0.01] {
  state active = true
  active += 1
}
";
    let diags = typecheck(src);
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::EvolveUnsupportedCompoundOp),
        "expected EvolveUnsupportedCompoundOp, got {diags:?}"
    );
}

#[test]
fn component_pub_state_hygiene_isolates_instances() {
    let src = "\
component Pendulum(angle0: Num = 0.5) {
  evolve [dt: 0.01] {
    pub state theta = angle0
    state omega = 0.0
    omega += -9.8 * sin(prev(theta)) * dt
    theta += omega * dt
  }
  bob: Circle, radius: 10
  always {
    bob.at = (sin(theta) * 100.0, cos(theta) * 100.0)
  }
}

p1: Pendulum, angle0: 0.4
p2: Pendulum, angle0: 0.8
";
    let (stmts, diags) = load_and_typecheck(src);
    assert!(
        diags.is_empty(),
        "expected clean component expansion & typecheck, got {diags:?}"
    );

    let mut pub_state_names = Vec::new();
    let mut private_state_names = Vec::new();
    let mut prev_args = Vec::new();

    fn collect_from_stmts(
        stmts: &[Stmt],
        pub_names: &mut Vec<String>,
        priv_names: &mut Vec<String>,
        prev_args: &mut Vec<String>,
    ) {
        for stmt in stmts {
            match stmt {
                Stmt::ActorDecl { children, .. } => {
                    for child in children {
                        if let InlineItem::ComponentBody(body) = child {
                            collect_from_stmts(body, pub_names, priv_names, prev_args);
                        }
                    }
                },
                Stmt::Evolve { body, .. } => {
                    for inner in body {
                        if let Stmt::StateDecl { is_pub, name, .. } = inner {
                            if *is_pub {
                                pub_names.push(name.clone());
                            } else {
                                priv_names.push(name.clone());
                            }
                        }
                    }
                    animatix_syntax::walk::walk_stmts(body, &mut |s| {
                        if let Stmt::Assignment { value, .. } = s {
                            animatix_syntax::walk::walk_expr(value, &mut |e| {
                                if let Expr::Call(callee, args) = e
                                    && matches!(callee.as_ref(), Expr::Ident(n) if n == "prev")
                                    && let Some(Expr::Ident(arg)) = args.first().map(|a| &a.value)
                                {
                                    prev_args.push(arg.clone());
                                }
                            });
                        }
                    });
                },
                _ => {},
            }
        }
    }

    collect_from_stmts(&stmts, &mut pub_state_names, &mut private_state_names, &mut prev_args);

    assert_eq!(pub_state_names, ["p1__theta", "p2__theta"]);
    assert_eq!(private_state_names, ["omega", "omega"]);
    assert_eq!(prev_args, ["p1__theta", "p2__theta"]);
}

#[test]
fn pub_state_time_signal_calls_typecheck_in_always_reactive_fn_and_plot_curve() {
    let src = r#"
evolve [dt: 0.01, from: 0s, to: 4s] {
  pub state theta1 = 1.2
  pub state pos = (0.0, 1.0)
  pub state active = false
  state omega = 0.0
  omega += -9.8 * sin(prev(theta1)) * dt
  theta1 += omega * dt
  pos = (sin(theta1), -cos(theta1))
  active = theta1 > 0.0
}

fn bob2_pos(s) {
  return (sin(theta1(s)) * 2.0, -cos(theta1(s)) * 2.0)
}

#0s
graph: Graph, size: (400, 400), x_domain: (-3, 3), y_domain: (-3, 3) {
  full_trail: PlotCurve, kind: parametric, func: (s) => bob2_pos(s), stroke: white, stroke_width: 2
  window_trail: PlotCurve, kind: parametric, func: (s) => (sin(theta1(s)), -cos(theta1(s))), stroke: cyan, stroke_width: 2
}
dot: Circle, radius: 8, at: (100, 100), color: red
ghost: Circle, radius: 6, at: (100, 100), color: blue

full_trail.domain := (0, t)
window_trail.domain := (max(0, t - 1.5), t)
ghost.at := (100 + theta1(1s) * 50, 100 + pos(0.5).y * 50)

always {
  let lagged = theta1(max(0, t - 0.5))
  let current = theta1
  let flag = active(0.25)
  dot.at = (100 + (current + lagged) * 20, 100)
  dot.opacity = if flag { 1.0 } else { 0.5 }
}
"#;
    let diags = typecheck(src);
    assert!(
        diags.is_empty(),
        "expected clean typecheck for state_var(s) calls and dynamic PlotCurve domain, got {diags:?}"
    );
}

#[test]
fn pub_state_time_signal_rejects_wrong_arity_and_argument_type() {
    let cases = [
        ("zero args", "dot.at = (theta1(), 0)"),
        ("two args", "dot.at = (theta1(0.5, 1.0), 0)"),
        ("string arg", r#"dot.at = (theta1("half"), 0)"#),
        ("bool arg", "dot.at = (theta1(true), 0)"),
        ("vec2 arg", "dot.at = (theta1((0.5, 1.0)), 0)"),
    ];
    for (label, call_stmt) in cases {
        let src = format!(
            r#"
evolve [dt: 0.01, from: 0s, to: 2s] {{
  pub state theta1 = 1.0
  theta1 += 0.1 * dt
}}
#0s
dot: Circle, radius: 5, at: (0, 0)
always {{
  {call_stmt}
}}
"#
        );
        let diags = typecheck(&src);
        assert!(
            diags.iter().any(|d| d.code == DiagnosticCode::TypeMismatch),
            "case `{label}` should report TypeMismatch diagnostic, got {diags:?}"
        );
    }
}

#[test]
fn parses_and_formats_rk4_and_verlet_blocks_roundtrip() {
    let src = r#"
evolve [dt: 1/240] {
  pub state a1 = 1.8
  pub state a2 = 2.1
  state w1 = 0.0
  state w2 = 0.0
  rk4 {
    let delta = a1 - a2
    if delta > 0.0 {
      d(a1) = w1
    } else {
      d(a1) = w1
    }
    d(a2) = w2
    d(w1) = -9.81 * sin(a1)
    d(w2) = -9.81 * sin(a2)
  }
}

evolve [dt: 1/240] {
  pub state r1 = (-0.5, 0.0)
  pub state r2 = (0.5, 0.0)
  state v1 = (0.0, -0.7)
  state v2 = (0.0, 0.7)
  verlet (r1: v1, r2: v2) {
    let diff = r2 - r1
    d(v1) = diff * 0.5
    d(v2) = diff * -0.5
  }
}
"#;
    let ast1 = parse(src);
    let diags = typecheck(src);
    assert!(diags.is_empty(), "expected zero diagnostics, got {diags:?}");

    let formatted = Formatter::default().format_source(src, &ast1);
    assert!(
        formatted.contains("rk4 {"),
        "formatted:
{formatted}"
    );
    assert!(
        formatted.contains("verlet (r1: v1, r2: v2) {"),
        "formatted:
{formatted}"
    );
    assert!(
        formatted.contains("d(v1) = "),
        "formatted:
{formatted}"
    );
    let ast2 = parse(&formatted);
    assert_eq!(ast1.len(), ast2.len());
}

#[test]
fn typecheck_rejects_invalid_integrate_usage_and_warns_verlet_velocity_dep() {
    let src = r#"
evolve [dt: 1/240] {
  state x = 1.0
  state v = 0.0
  state flag = false
  rk4 {
    let t = 2.0
    d(flag) = true
    d(unknown_var) = 1.0
    d(x) = (1.0, 2.0)
  }
  verlet (x: v) {
    let drag = -0.2 * v
    d(v) = -4.0 * x + drag
    d(x) = v
  }
}
"#;
    let diags = typecheck(src);
    let invalid_count = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::EvolveInvalidIntegrate)
        .count();
    let type_mismatch = diags.iter().filter(|d| d.code == DiagnosticCode::TypeMismatch).count();
    let vel_warnings = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::EvolveVerletVelocityDep)
        .count();
    assert!(
        invalid_count >= 4,
        "expected >= 4 EvolveInvalidIntegrate diagnostics (t shadow, Bool target, unknown target, d(x) in verlet), got {diags:?}"
    );
    assert!(type_mismatch >= 1, "expected TypeMismatch for d(x) = (1, 2), got {diags:?}");
    assert_eq!(vel_warnings, 1, "expected 1 EvolveVerletVelocityDep warning, got {diags:?}");
}
