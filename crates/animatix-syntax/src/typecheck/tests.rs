use super::TypedProgram;
use crate::typing::Type;
use std::collections::HashMap;
use std::path::PathBuf;

use super::TypeEnv;
use crate::ast::{ComponentDef, Expr, ParamDef, Property, Stmt, TypeAnnotation};
use crate::diagnostics::DiagnosticCode;
use crate::module::{ComponentEntry, FnTemplate, ModuleGraph, SourceAccess};
use crate::test_support::{actor, actor_with_props};

fn make_env() -> TypeEnv<'static> {
    let mut components = HashMap::new();
    components.insert(
        "Button".to_string(),
        ComponentEntry {
            definition: ComponentDef {
                name: "Button".to_string(),
                params: vec![
                    ParamDef {
                        name: "size".to_string(),
                        param_type: Some(TypeAnnotation::Vec2),
                        default: Some(Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(40.0)])),
                    },
                    ParamDef {
                        name: "color".to_string(),
                        param_type: Some(TypeAnnotation::Color),
                        default: Some(Expr::Ident("blue".to_string())),
                    },
                ],
                body: vec![],
                is_pub: false,
            },
            source_path: std::path::PathBuf::new(),
            methods: HashMap::new(),
        },
    );
    TypeEnv::new(Box::leak(Box::new(components)), Box::leak(Box::new(HashMap::new())))
}

#[test]
fn anchor_type_exposes_only_its_center_and_origin_points() {
    let env = crate::typing::TypeEnv::new();
    let anchor = crate::typing::Type::Actor("Anchor".into());
    assert_eq!(env.lookup_property(&anchor, "center"), Some(crate::typing::Type::Vec2));
    assert_eq!(env.lookup_property(&anchor, "origin"), Some(crate::typing::Type::Vec2));
    for member in ["right", "centroid", "opacity"] {
        assert_eq!(env.lookup_property(&anchor, member), None, "Anchor must not expose {member}");
    }
}

fn make_rich_probe_env() -> TypeEnv<'static> {
    let components = HashMap::from([(
        "Probe".to_string(),
        ComponentEntry {
            definition: ComponentDef {
                name: "Probe".to_string(),
                params: vec![
                    ParamDef {
                        name: "p".to_string(),
                        param_type: Some(TypeAnnotation::Vec3),
                        default: None,
                    },
                    ParamDef {
                        name: "pair".to_string(),
                        param_type: Some(TypeAnnotation::Tuple(vec![
                            TypeAnnotation::Str,
                            TypeAnnotation::Num,
                        ])),
                        default: None,
                    },
                    ParamDef {
                        name: "mapper".to_string(),
                        param_type: Some(TypeAnnotation::Function {
                            params: vec![TypeAnnotation::Num],
                            ret: Box::new(TypeAnnotation::Num),
                        }),
                        default: None,
                    },
                ],
                body: vec![],
                is_pub: false,
            },
            source_path: std::path::PathBuf::new(),
            methods: HashMap::new(),
        },
    )]);
    TypeEnv::new(Box::leak(Box::new(components)), Box::leak(Box::new(HashMap::new())))
}

fn typecheck_source(source: &str) -> Vec<crate::diagnostics::Diagnostic> {
    let path = PathBuf::from("/virtual/typecheck.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(path.clone(), source.to_string());
    let mut program = graph.load_program(&path).expect("source should parse and load");
    program.typecheck()
}

#[test]
fn hex_color_is_color_but_quoted_digits_are_str() {
    let source = r#"
fn same(ink: Color) -> Color { return ink }
let ink = hex_color("fff1d6")
let accepted = same(ink)
let rejected = same("fff1d6")
"#;
    let diagnostics = typecheck_source(source);
    let errors = diagnostics.iter().filter(|error| error.is_error()).collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{diagnostics:?}");
    assert_eq!(errors[0].code, DiagnosticCode::TypeMismatch);
    assert!(errors[0].message.contains("expects Color, got Str"), "{errors:?}");
}

#[test]
fn color_properties_reject_strings_in_declarations_and_frame_statements() {
    let source = r##"
let ink = "#ff2d55"
rect: Rect, color: ink
label: Text, text: "#ff2d55"

#0s
  scene.background_color = "#000000"
  rect.stroke = hex_color("ff2d55")
  always {
    rect.stroke = ink
    rect.color = rgb(0.4 + 0.2 * sin(t), 0, 0)
  }
"##;
    let diagnostics = typecheck_source(source);
    let subjects = diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| {
            assert_eq!(d.code, DiagnosticCode::TypeMismatch);
            assert!(d.message.contains("got Str"), "{d:?}");
            d.location.subject.as_deref().unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(subjects, ["color", "background_color", "stroke"]);
}

#[test]
fn typecheck_accepts_valid_props() {
    let env = make_env();
    let stmts = vec![actor_with_props(
        "btn",
        "Button",
        vec![Property::new(
            "size",
            Expr::Tuple(vec![Expr::Num(200.0), Expr::Num(60.0)]),
        )],
    )];
    let mut env = env;
    let diagnostics = env.check_statements(&stmts);
    assert!(diagnostics.is_empty(), "Expected no errors, got: {:?}", diagnostics);
}

#[test]
fn actor_receiver_methods_allow_property_name_collisions() {
    let diagnostics = typecheck_source(
        "fn take_plan(plan: Timeline) {}\nrect: Rect\ntake_plan(rect.scale(by: 2))\ntake_plan(rect.fade_out())\n",
    );
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "actor receiver methods should typecheck: {errors:?}");
}

#[test]
fn component_methods_precede_same_named_actor_aliases_in_checking_and_inference() {
    let diagnostics = typecheck_source(
        "component Gauge {\n  child: Rect\n  pub fn fade_out(duration: Num) {}\n}\ngauge: Gauge\nfn take_unit(value: Unit) {}\ntake_unit(gauge.fade_out(duration: 1))\ntake_unit(gauge.fade_out())\n",
    );
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "component method signature should win: {errors:?}");
    assert!(
        errors[0].message.contains("Missing required parameter 'duration'"),
        "{errors:?}"
    );
}

#[test]
fn predicate_methods_typecheck_as_bool() {
    let diagnostics = typecheck_source(
        "fn accept(value: Bool) {}\nfn accept_num(value: Num) {}\nlet text = \"hello\"\naccept(text.contains(\"ell\"))\naccept(text.starts_with(\"he\"))\naccept_num(text.char_count)\nlet items = {1, 2}\naccept(items.contains(2))\n",
    );
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "predicate methods return Bool: {errors:?}");
}

#[test]
fn typecheck_rejects_mismatched_prop() {
    let env = make_env();
    let stmts = vec![actor_with_props(
        "btn",
        "Button",
        vec![Property::new("size", Expr::Str("too big".to_string()))],
    )];
    let mut env = env;
    let diagnostics = env.check_statements(&stmts);
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].message.contains("Type mismatch"));
}

#[test]
fn pub_fn_errors_on_missing_param_annotation() {
    let diagnostics = typecheck_source("pub fn scale(x) { return x * 2 }");
    assert!(
        diagnostics
            .iter()
            .any(|d| d.is_error() && d.message.contains("missing an explicit type annotation")),
        "expected missing annotation error on pub fn, got: {diagnostics:?}"
    );
}

#[test]
fn local_ticker_example_typechecks_with_keyframes_and_always_body() {
    let source = include_str!("../../tests/fixtures/amx/animation/local_tickers.amx");
    let diagnostics = typecheck_source(source);
    assert!(
        diagnostics.is_empty(),
        "local keyframes and `always` are valid in a timeline function: {diagnostics:?}"
    );
}

#[test]
fn ordinary_functions_infer_tail_results_and_check_optional_annotations() {
    let diagnostics = typecheck_source(
        r#"
fn add(a: Num, b: Num) { a + b }
fn enter(dot: Actor) { fade_in(target: dot, duration: 100ms) }
fn typed_enter(dot: Actor) -> Timeline { fade_in(target: dot, duration: 100ms) }
fn invalid_result(dot: Actor) -> Num { fade_in(target: dot, duration: 100ms) }
"#,
    );
    assert_eq!(
        diagnostics.len(),
        1,
        "expected only the declared return mismatch: {diagnostics:?}"
    );
    assert!(
        diagnostics[0]
            .message
            .contains("declares return type Num, but returns Timeline")
    );
}

#[test]
fn incompatible_branch_results_require_an_explicit_union_annotation() {
    let missing_annotation =
        typecheck_source("fn choose(flag: Bool) { if flag { return 1 } else { return \"one\" } }");
    assert!(
        missing_annotation.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::TypeMismatch
                && diagnostic.message.contains("declare an explicit union return type")
        }),
        "incompatible inferred branches need a declared union: {missing_annotation:?}"
    );

    let explicit_union = typecheck_source(
        "fn choose(flag: Bool) -> Num | Str { if flag { return 1 } else { return \"one\" } }",
    );
    assert!(
        explicit_union.is_empty(),
        "a matching union annotation should accept both branches: {explicit_union:?}"
    );
}

#[test]
fn function_fallthrough_contributes_unit_to_inferred_return_union() {
    let missing_annotation = typecheck_source("fn maybe(flag: Bool) { if flag { return 1 } }");
    assert!(
        missing_annotation.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::TypeMismatch
                && diagnostic.message.contains("declare an explicit union return type")
        }),
        "the fallthrough path contributes Unit beside Num: {missing_annotation:?}"
    );

    let compatible = typecheck_source(
        "fn maybe(flag: Bool) -> Num | Unit { if flag { return 1 } }\nfn no_op() { let value = 1 }\nfn also_no_op() { return }",
    );
    assert!(
        compatible.is_empty(),
        "an explicit Unit union and ordinary Unit-only functions should typecheck: {compatible:?}"
    );
}

#[test]
fn gradual_any_branch_does_not_require_an_explicit_union() {
    let diagnostics = typecheck_source(
        "fn choose(value: Any, flag: Bool) { if flag { return value } else { return 1 } }",
    );
    assert!(
        diagnostics.is_empty(),
        "Any remains a gradual supertype for inferred branches: {diagnostics:?}"
    );
}

#[test]
fn local_function_shadows_std_callable_for_direct_and_aliased_calls() {
    let diagnostics = typecheck_source(
        "fn sweep(value: Num) { value }\nlet direct = sweep(1)\nlet op = sweep\nlet aliased = op(2)\n",
    );
    assert!(
        diagnostics.is_empty(),
        "local function calls should use the declared signature: {diagnostics:?}"
    );
}

#[test]
fn local_let_closure_shadows_std_callable_prelude() {
    let diagnostics = typecheck_source(
        "let project = (x, y, shear) => (x + shear * y, 0 - y)\nlet p = project(1, 2, 0.5)\n",
    );
    assert!(
        diagnostics.is_empty(),
        "local let closure binding should shadow stdlib prelude callable: {diagnostics:?}"
    );
}

#[test]
fn explicitly_qualified_std_callable_uses_standard_signature() {
    let diagnostics = typecheck_source("let result = std::sin(value: 0)\n");
    assert!(
        diagnostics.is_empty(),
        "`std::` should resolve the standard descriptor: {diagnostics:?}"
    );
}

#[test]
fn function_alias_preserves_named_and_default_parameters() {
    let diagnostics = typecheck_source(
        "fn add(a: Num, b: Num = 2) { a + b }\nlet op = add\nlet result = op(b: 4, a: 3)\n",
    );
    assert!(
        diagnostics.is_empty(),
        "valid named/default alias call should typecheck: {diagnostics:?}"
    );
}

#[test]
fn function_alias_rejects_unknown_and_duplicate_named_arguments() {
    let diagnostics = typecheck_source(
        "fn add(a: Num, b: Num = 2) { a + b }\nlet op = add\nlet result = op(a: 3, extra: 4)\n",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("has no parameter named 'extra'")),
        "unknown named parameter should fail through the callable binder: {diagnostics:?}"
    );

    let path = PathBuf::from("/virtual/duplicate.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(path.clone(), "fn add(a: Num, b: Num = 2) { a + b }\nlet op = add\n");
    let mut program = graph.load_program(&path).expect("source should load");
    program.statements.push(Stmt::LetDecl {
        is_pub: false,
        name: "result".into(),
        value: Expr::Call(
            Box::new(Expr::Ident("op".into())),
            vec![
                crate::ast::CallArgument::named("a", Expr::Num(3.0)),
                crate::ast::CallArgument::named("a", Expr::Num(4.0)),
            ],
        ),
        span: None,
    });
    let diagnostics = program.typecheck();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("was supplied more than once")),
        "duplicate names should fail through the shared callable binder: {diagnostics:?}"
    );
}

#[test]
fn imported_function_alias_preserves_named_and_default_parameters() {
    let main_path = PathBuf::from("/virtual/main.amx");
    let library_path = PathBuf::from("/virtual/math.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(
        main_path.clone(),
        "import \"./math.amx\" as math\nlet op = math::add\nlet result = op(b: 4, a: 3)\n",
    );
    graph.upsert_source(library_path, "pub fn add(a: Num, b: Num = 2) { a + b }\n");
    let mut program = graph.load_program(&main_path).expect("sources should load");
    let diagnostics = program.typecheck();
    assert!(
        diagnostics.is_empty(),
        "valid imported alias call should typecheck: {diagnostics:?}"
    );
}

#[test]
fn discarded_timeline_call_in_a_function_is_diagnosed() {
    let diagnostics = typecheck_source(
        "fn invalid(dot: Actor) { fade_in(target: dot, duration: 100ms)\n let x = 1 }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::DiscardedTimelineValue),
        "a non-tail timeline expression must not be silently discarded: {diagnostics:?}"
    );
}

#[test]
fn ordinary_functions_reject_unwrapped_timeline_statements() {
    let diagnostics = typecheck_source("fn invalid() { box: Rect }");
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::InvalidFunctionBodyStatement
                && diagnostic.message.contains("inside `#{ ... }`")
        }),
        "a direct actor declaration must not silently disappear from an ordinary function: {diagnostics:?}"
    );
}

#[test]
fn ordinary_functions_keep_pure_for_loops() {
    let diagnostics = typecheck_source("fn inspect() { for item in {1, 2} { let copied = item } }");
    assert!(diagnostics.is_empty(), "pure loop should remain legal: {diagnostics:?}");
}

#[test]
fn timeline_values_are_composable_return_values() {
    let diagnostics = typecheck_source(
        "fn composition(dot: Actor) -> Timeline { #{ fade_in(target: dot, duration: 100ms) } }",
    );
    assert!(
        diagnostics.is_empty(),
        "expected a valid reusable timeline plan: {diagnostics:?}"
    );
}

#[test]
fn pub_fn_no_error_when_annotated() {
    let diagnostics = typecheck_source("pub fn scale(x: Num) -> Num { return x * 2 }");
    assert!(
        diagnostics.is_empty(),
        "annotated pub fn should typecheck cleanly: {diagnostics:?}"
    );
}

#[test]
fn typecheck_component_method_param_types() {
    for (value, expected_mismatch) in [
        (Expr::Str("too big".to_string()), true),
        (Expr::Num(1.5), false),
    ] {
        let mut components = HashMap::new();
        components.insert(
            "Button".to_string(),
            ComponentEntry {
                definition: ComponentDef {
                    name: "Button".to_string(),
                    params: vec![],
                    body: vec![],
                    is_pub: false,
                },
                source_path: std::path::PathBuf::new(),
                methods: {
                    let mut actions = HashMap::new();
                    actions.insert(
                        "pulse".to_string(),
                        FnTemplate {
                            params: vec![ParamDef {
                                name: "scale".to_string(),
                                param_type: Some(TypeAnnotation::Num),
                                default: Some(Expr::Num(1.15)),
                            }],
                            return_type: None,
                            body: vec![],
                            is_pub: false,
                            definition_path: PathBuf::new(),
                            span: None,
                            instance_index: None,
                            component_captures: Vec::new(),
                        },
                    );
                    actions
                },
            },
        );
        let mut env =
            TypeEnv::new(Box::leak(Box::new(components)), Box::leak(Box::new(HashMap::new())));

        let stmts = vec![
            actor("btn", "Button"),
            Stmt::Expr {
                expr: Expr::Call(
                    Box::new(Expr::Field(Box::new(Expr::Ident("btn".into())), "pulse".into())),
                    vec![crate::ast::CallArgument::named("scale", value)],
                ),
                modifiers: Vec::new(),
                span: None,
            },
        ];
        let diagnostics = env.check_statements(&stmts);
        if expected_mismatch {
            assert_eq!(diagnostics.len(), 1);
            assert!(diagnostics[0].message.contains("Type mismatch"));
            assert!(diagnostics[0].message.contains("scale"));
        } else {
            assert!(diagnostics.is_empty(), "Expected no errors, got: {:?}", diagnostics);
        }
    }
}

#[test]
fn type_alias_resolves_in_component_param() {
    // Cases:
    // 1) alias declared before the component definition
    // 2) alias declared after the component definition
    for alias_first in [true, false] {
        let def = ComponentDef {
            name: "Card".to_string(),
            params: vec![ParamDef {
                name: "value".to_string(),
                param_type: Some(TypeAnnotation::Alias("Metric".to_string())),
                default: None,
            }],
            body: vec![],
            is_pub: false,
        };
        let mut components = HashMap::new();
        components.insert(
            "Card".to_string(),
            ComponentEntry {
                definition: def.clone(),
                source_path: std::path::PathBuf::new(),
                methods: HashMap::new(),
            },
        );
        let empty_actions = HashMap::new();
        let mut env = TypeEnv::new(&components, &empty_actions);
        let alias_stmt = Stmt::TypeAlias {
            is_pub: true,
            name: "Metric".to_string(),
            annotation: TypeAnnotation::Union(vec![TypeAnnotation::Bool, TypeAnnotation::Str]),
            span: None,
        };
        let comp_stmt = Stmt::ComponentDef(def.clone(), None);
        let actor_stmt = actor_with_props(
            "card",
            "Card",
            vec![Property::new("value", Expr::Str("Revenue".to_string()))],
        );
        let stmts = if alias_first {
            vec![alias_stmt, comp_stmt, actor_stmt]
        } else {
            vec![comp_stmt, alias_stmt, actor_stmt]
        };
        let diagnostics = env.check_statements(&stmts);
        assert!(
            diagnostics.is_empty(),
            "Expected no errors (alias_first: {alias_first}), got: {:?}",
            diagnostics
        );
    }
}

#[test]
fn example_component_actions_demo_parses_and_typechecks() {
    let source = include_str!("../../tests/fixtures/amx/components/09_components.amx");
    let (ast, errors) = crate::parser::parse_source(source);
    assert!(errors.is_empty(), "Parse errors: {:?}", errors);
    let ast = ast.expect("parsed AST");

    // Typecheck directly without module loading (avoids path resolution)
    let mut components = HashMap::new();
    for def in crate::module::discovery::collect_component_defs(&ast) {
        let methods = crate::module::discovery::collect_component_functions(&def, &PathBuf::new());
        components.insert(
            def.name.clone(),
            ComponentEntry {
                definition: def,
                source_path: std::path::PathBuf::new(),
                methods,
            },
        );
    }
    let module_fns = crate::module::ModuleGraph::collect_module_fns(&ast);
    let mut env = TypeEnv::new(&components, &module_fns);
    let type_errors = env.check_statements(&ast);
    assert!(type_errors.is_empty(), "Type errors: {:?}", type_errors);
}

#[test]
fn theme_color_paths_infer_color_in_strict_mode() {
    use crate::ast::Expr;
    use crate::typing::{Type, TypeEnv, infer_expr_type};
    let env = TypeEnv::with_stdlib();
    for token in crate::builtins::THEME_COLOR_TOKENS {
        let path = Expr::Path(vec!["theme".to_string(), "color".to_string(), token.to_string()]);
        assert_eq!(
            infer_expr_type(&path, &env),
            Type::Color,
            "theme.color.{token} should be Color"
        );
    }
    let scene = Expr::Path(vec!["scene".to_string(), "background_color".to_string()]);
    assert_eq!(infer_expr_type(&scene, &env), Type::Color);
    let legacy = Expr::Path(vec!["accent".to_string(), "primary".to_string()]);
    assert_eq!(infer_expr_type(&legacy, &env), Type::Any);
}

#[test]
fn named_color_list_accepted_for_list_color_param() {
    let mut components = HashMap::new();
    components.insert(
        "Swatches".to_string(),
        ComponentEntry {
            definition: ComponentDef {
                name: "Swatches".to_string(),
                params: vec![ParamDef {
                    name: "colors".to_string(),
                    param_type: Some(TypeAnnotation::List(Box::new(TypeAnnotation::Color))),
                    default: None,
                }],
                body: vec![],
                is_pub: false,
            },
            source_path: std::path::PathBuf::new(),
            methods: HashMap::new(),
        },
    );
    let mut env =
        TypeEnv::new(Box::leak(Box::new(components)), Box::leak(Box::new(HashMap::new())));
    let stmts = vec![actor_with_props(
        "s",
        "Swatches",
        vec![Property::new(
            "colors",
            Expr::List(vec![
                Expr::Ident("red".to_string()),
                Expr::Ident("blue".to_string()),
            ]),
        )],
    )];
    let diagnostics = env.check_statements(&stmts);
    assert!(
        diagnostics.is_empty(),
        "named color list should satisfy List<Color>, got: {:?}",
        diagnostics
    );
}

#[test]
fn rich_type_annotations_accept_matching_values() {
    let mut env = make_rich_probe_env();
    let stmts = vec![actor_with_props(
        "probe",
        "Probe",
        vec![
            Property::new("p", Expr::Tuple(vec![Expr::Num(1.0), Expr::Num(2.0), Expr::Num(3.0)])),
            Property::new("pair", Expr::Tuple(vec![Expr::Str("x".to_string()), Expr::Num(1.0)])),
            Property::new("mapper", Expr::Closure(vec!["x".to_string()], Box::new(Expr::Num(1.0)))),
        ],
    )];
    let diagnostics = env.check_statements(&stmts);
    assert!(
        diagnostics.is_empty(),
        "matching rich annotations should typecheck, got: {:?}",
        diagnostics
    );
}

#[test]
fn rich_type_annotations_reject_mismatched_values() {
    let mut env = make_rich_probe_env();
    let stmts = vec![actor_with_props(
        "probe",
        "Probe",
        vec![
            Property::new("p", Expr::Tuple(vec![Expr::Num(1.0), Expr::Num(2.0)])),
            Property::new("pair", Expr::Tuple(vec![Expr::Num(1.0), Expr::Str("x".to_string())])),
            Property::new(
                "mapper",
                Expr::Closure(vec!["x".to_string()], Box::new(Expr::Str("bad".to_string()))),
            ),
        ],
    )];
    let diagnostics = env.check_statements(&stmts);
    assert_eq!(diagnostics.len(), 3, "expected three type mismatches, got: {:?}", diagnostics);
    assert!(diagnostics.iter().all(|d| d.code == DiagnosticCode::TypeMismatch));
}

#[test]
fn theme_color_path_accepted_for_color_param() {
    // theme.color.accent should be accepted where a Color param is expected
    let env = make_env(); // Button has a 'color: Color' param
    let stmts = vec![actor_with_props(
        "btn",
        "Button",
        vec![Property::new(
            "color",
            Expr::Path(vec![
                "theme".to_string(),
                "color".to_string(),
                "accent".to_string(),
            ]),
        )],
    )];
    let mut env = env;
    let diagnostics = env.check_statements(&stmts);
    assert!(
        diagnostics.is_empty(),
        "theme.color.accent should be accepted for Color param, got: {:?}",
        diagnostics
    );
}

#[test]
fn unresolved_type_alias_is_reported() {
    let def = ComponentDef {
        name: "Card".to_string(),
        params: vec![ParamDef {
            name: "value".to_string(),
            param_type: Some(TypeAnnotation::Alias("Missing".to_string())),
            default: None,
        }],
        body: vec![],
        is_pub: false,
    };
    let mut components = HashMap::new();
    components.insert(
        "Card".to_string(),
        ComponentEntry {
            definition: def.clone(),
            source_path: std::path::PathBuf::new(),
            methods: HashMap::new(),
        },
    );
    let empty_actions = HashMap::new();
    let mut env = TypeEnv::new(&components, &empty_actions);
    let stmts = vec![Stmt::ComponentDef(def, None)];
    let diagnostics = env.check_statements(&stmts);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, DiagnosticCode::UnknownTypeAlias);
    assert!(diagnostics[0].message.contains("Missing"));
}

#[test]
fn unresolved_top_level_type_alias_is_reported() {
    let empty_components = HashMap::new();
    let empty_actions = HashMap::new();
    let mut env = TypeEnv::new(&empty_components, &empty_actions);
    let stmts = vec![Stmt::TypeAlias {
        is_pub: true,
        name: "Broken".to_string(),
        annotation: TypeAnnotation::Alias("Missing".to_string()),
        span: None,
    }];
    let diagnostics = env.check_statements(&stmts);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, DiagnosticCode::UnknownTypeAlias);
    assert!(diagnostics[0].message.contains("Missing"));
}

#[test]
fn static_face_member_checks_follow_nested_components() {
    let source = r#"
component Shaft {
  stem: Cylinder, height:40, radius:10
}
component Press {
  piston: Shaft
}
#0s
  rig: Space3D { press: Press }
  marker: Ellipse, size:(8,8)
  always {
    marker.at = FORM
  }
#4s
"#;
    for (form, expected) in [
        ("press.piston.stem.faces.top.center()", Some("property")),
        (r#"press.piston.stem.face("top").center()"#, Some("property")),
        ("rig.press.piston.stem.faces.top.center()", Some("property")),
        ("press.piston.stem.face", Some("method")),
        ("press.piston.stem.faces.side.center", Some("Unknown face")),
        (r#"press.piston.stem.face("side").center"#, Some("Unknown face")),
        (r#"face(press.piston.stem,"side").center"#, Some("Unknown face")),
        (r#"face(name:"side",box:press.piston.stem).center"#, Some("Unknown face")),
        (r#"press.piston.stem.face(if t < 2 { "top" } else { "side" }).center"#, None),
        (
            r#"press.piston.stem.face(if t < 2s { "top" } else { "bottom" }).center"#,
            Some("Cannot compare"),
        ),
        ("press.piston.stem.faces.bottom.center", None),
    ] {
        let diagnostics = typecheck_source(&source.replace("FORM", form));
        let errors = diagnostics.iter().filter(|d| d.is_error()).collect::<Vec<_>>();
        if let Some(expected) = expected {
            assert_eq!(errors.len(), 1, "{form}: {errors:?}");
            assert!(errors[0].message.contains(expected), "{form}: {errors:?}");
            assert_eq!(errors[0].location.line, Some(12), "{form}: {errors:?}");
        } else {
            assert!(errors.is_empty(), "{form}: {errors:?}");
        }
    }
}

#[test]
fn modifier_let_type_error_has_a_source_line() {
    let source = "#0s\n  always {\n    let invalid = t < 2s\n  }\n";
    let diagnostics = typecheck_source(source);
    let comparison = diagnostics
        .iter()
        .find(|d| d.is_error() && d.message.contains("Cannot compare"))
        .expect("incomparable units must be diagnosed");
    assert_eq!(comparison.location.line, Some(3));
}

#[test]
fn enum_properties_require_bare_enum_literals_and_reject_strings() {
    let valid = r#"
#0s
  row_a: Row, align: start
  row_b: Row, align: center
  row_c: Row, align: end
  note: Callout, place: above
  seg: Line((0, 0), (10, 0)), line_cap: round, blend: color_dodge
always {
  seg.line_cap = square
}
"#;
    let errors: Vec<_> = typecheck_source(valid).into_iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "expected no errors for valid enum values: {errors:?}");

    let invalid = r#"
#0s
  row_str: Row, align: "end"
  row_bad_str: Row, align: "diagonal"
  row_bare_bad: Row, align: diagonal
  seg: Line((0, 0), (10, 0)), blend: "color-dodge"
always {
  seg.line_cap = "round"
}
"#;
    let errors: Vec<_> = typecheck_source(invalid).into_iter().filter(|d| d.is_error()).collect();
    assert_eq!(errors.len(), 5, "expected 5 enum errors: {errors:?}");
    assert!(errors.iter().any(|d| d.message.contains("write `end` instead of `\"end\"`")));
    assert!(errors.iter().any(|d| d.message.contains("got string `\"diagonal\"`")));
    assert!(errors.iter().any(|d| d.message.contains("expects one of start, center, end")));
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("write `color_dodge` instead of `\"color-dodge\"`"))
    );
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("write `round` instead of `\"round\"`"))
    );
}

fn typecheck_source_typed(source: &str) -> (Vec<crate::diagnostics::Diagnostic>, TypedProgram) {
    let path = PathBuf::from("/virtual/typecheck_typed.amx");
    let mut graph = ModuleGraph::new();
    graph.add_source(path.clone(), source);
    let mut program = graph.load_program(&path).expect("load virtual program");
    program.typecheck_program_typed(&[])
}

#[test]
fn conditional_incompatible_branches_rejected_and_sets_has_errors() {
    let (diagnostics, typed) = typecheck_source_typed(
        r#"
let cond = true
let bad = if cond { 1 } else { "off" }
"#,
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.is_error() && d.message.contains("Incompatible branches")),
        "expected incompatible branch diagnostic, got: {diagnostics:?}"
    );
    assert!(typed.has_errors, "TypedProgram::has_errors should be true");
    assert_eq!(typed.symbol_types.get("bad"), Some(&Type::Error));
}

#[test]
fn conditional_whitelisted_conversions_accepted() {
    let (diagnostics, typed) = typecheck_source_typed(
        r#"
let cond = true
let splat = if cond { 1 } else { (2, 3) }
"#,
    );
    assert!(
        diagnostics.is_empty(),
        "Num -> Vec2 splat should typecheck cleanly: {diagnostics:?}"
    );
    assert!(!typed.has_errors);
    assert_eq!(typed.symbol_types.get("splat"), Some(&Type::Vec2));
}

#[test]
fn heterogeneous_list_rejected_and_empty_list_infers_from_expected_context() {
    let (bad_diags, bad_typed) = typecheck_source_typed("let mixed = {1, \"a\"}\n");
    assert!(
        bad_diags
            .iter()
            .any(|d| d.is_error() && d.message.contains("Heterogeneous list literal")),
        "expected heterogeneous list diagnostic, got: {bad_diags:?}"
    );
    assert!(bad_typed.has_errors);

    let (ok_diags, ok_typed) = typecheck_source_typed(
        r#"
fn take_nums(xs: List<Num>) -> Num { return 0 }
let res = take_nums({})
"#,
    );
    assert!(
        ok_diags.is_empty(),
        "empty list against List<Num> should typecheck: {ok_diags:?}"
    );
    assert!(!ok_typed.has_errors);
}

#[test]
fn bidirectional_closure_inference_in_plot_curve() {
    let (diagnostics, typed) = typecheck_source_typed(
        r#"
curve: PlotCurve, func: (x) => sin(x), x_domain: (-3, 3)
"#,
    );
    assert!(
        diagnostics.is_empty(),
        "PlotCurve closure should typecheck cleanly: {diagnostics:?}"
    );
    assert!(!typed.has_errors);
    let expected_fn = Type::Function {
        params: vec![Type::Num],
        ret: Box::new(Type::Num),
    };
    let env = crate::typing::TypeEnv::with_stdlib();
    let closure = Expr::Closure(
        vec!["x".to_string()],
        Box::new(Expr::call("sin", vec![Expr::Ident("x".to_string())])),
    );
    let inferred = crate::typing::infer_expr_type_with_expected(&closure, Some(&expected_fn), &env);
    assert_eq!(inferred, expected_fn);
}

#[test]
fn call_site_monomorphization_for_unannotated_helper() {
    let (diagnostics, typed) = typecheck_source_typed(
        r#"
fn f(s) { return s * 2 }
let doubled = f(3)
"#,
    );
    assert!(
        diagnostics.is_empty(),
        "monomorphized helper should typecheck cleanly: {diagnostics:?}"
    );
    assert!(!typed.has_errors);
    let key = ("f".to_string(), vec![Type::Num]);
    let mono = typed
        .monomorphized_fns
        .get(&key)
        .expect("f(Num) should be recorded in monomorphized_fns");
    assert_eq!(mono.name, "f");
    assert_eq!(mono.param_types, vec![Type::Num]);
    assert_eq!(mono.return_type, Type::Num);
    assert_eq!(typed.symbol_types.get("doubled"), Some(&Type::Num));
    assert!(
        !typed.expr_types.is_empty(),
        "expr_types should be populated for spanned expressions"
    );
}

#[test]
fn monomorphization_through_bidirectional_plot_curve_closure() {
    let (diagnostics, typed) = typecheck_source_typed(
        r#"
fn bob2(s) {
  return (sin(s), -cos(s))
}
trail: PlotCurve, kind: parametric, func: (s) => bob2(s), t_domain: (0, 6.28)
"#,
    );
    assert!(diagnostics.is_empty(), "expected clean typecheck: {diagnostics:?}");
    assert!(!typed.has_errors);
    let mono = typed
        .monomorphized_fns
        .get(&("bob2".to_string(), vec![Type::Num]))
        .expect("bob2(Num) should be monomorphized via PlotCurve closure param");
    assert_eq!(mono.return_type, Type::Vec2);
}

#[test]
fn format_validates_printable_static_types() {
    let (ok_diags, ok_typed) = typecheck_source_typed(
        r#"
let v = 3.14
let msg = format("v = {:.2}", v)
"#,
    );
    assert!(ok_diags.is_empty(), "printable format args should pass: {ok_diags:?}");
    assert!(!ok_typed.has_errors);

    let (bad_diags, bad_typed) = typecheck_source_typed(
        r#"
box: Rect, size: (100, 100)
let msg = format("actor = {}", box)
"#,
    );
    assert!(
        bad_diags.iter().any(|d| d.is_error() && d.message.contains("non-printable")),
        "expected non-printable format argument error, got: {bad_diags:?}"
    );
    assert!(bad_typed.has_errors);
}

#[test]
fn local_let_closure_shadows_standard_callable_arity() {
    let src = r#"
let project = (x, y, shear) => (x + shear * y, y)
#0s
  dot: Circle, radius: 5, at: project(1, 2, 0.5)
"#;
    let parsed = crate::parser::parse_source_complete(src);
    assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
    let stmts = parsed.ast.as_deref().expect("parse");
    let empty_components = std::collections::HashMap::new();
    let empty_fns = std::collections::HashMap::new();
    let diags =
        crate::typecheck::TypeEnv::new(&empty_components, &empty_fns).check_statements(stmts);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "local closure should shadow builtin `project`: {errors:?}");
}

#[test]
fn work_input_actor_label_shadowing_reports_early_without_cascading_format_error() {
    let source = r#"
config {
  inputs: {
    title(type: str, default: "Hello")
  }
}
#0s
  title: Text(format("{}", title))
"#;
    let (diagnostics, typed) = typecheck_source_typed(source);
    assert!(typed.has_errors);
    let collision = diagnostics
        .iter()
        .filter(|d| d.code == DiagnosticCode::InvalidConfigValue)
        .collect::<Vec<_>>();
    assert_eq!(collision.len(), 1, "expected 1 collision diagnostic, got: {diagnostics:?}");
    assert!(
        collision[0].message.contains("conflicts with work input 'title'"),
        "unexpected message: {}",
        collision[0].message
    );
    assert!(
        diagnostics.iter().all(|d| !d.message.contains("format")),
        "must not cascade bogus format() type error: {diagnostics:?}"
    );
}
