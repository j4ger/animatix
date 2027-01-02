use super::*;

use std::path::PathBuf;

#[test]
fn sources_only_mode_never_reads_disk() {
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(PathBuf::from("/virtual/a.amx"), "pub let x = 1".to_string());
    let program = graph.load_program(Path::new("/virtual/a.amx")).expect("load in-memory");
    assert_eq!(program.statements.len(), 1);

    let missing = graph.load_program(Path::new("/definitely/missing.amx"));
    assert!(matches!(missing, Err(ModuleError::FileNotFound(_))));
}

#[test]
fn upsert_source_invalidates_only_replaced_path() {
    let mut graph = ModuleGraph::new();
    graph.upsert_source(PathBuf::from("/virtual/lib.amx"), "pub let x = 1".to_string());
    graph.upsert_source(
        PathBuf::from("/virtual/main.amx"),
        "import \"./lib.amx\"\nlet y = 2".to_string(),
    );
    let before = graph.load_program(Path::new("/virtual/main.amx")).expect("load");
    assert_eq!(before.statements.len(), 2);

    graph.upsert_source(PathBuf::from("/virtual/lib.amx"), "pub let x = 3".to_string());
    let after = graph.load_program(Path::new("/virtual/main.amx")).expect("reload");
    assert_eq!(after.statements.len(), 2);
    assert_eq!(
        graph
            .file_symbols(Path::new("/virtual/lib.amx"))
            .expect("lib symbols")
            .labels
            .len(),
        1
    );
}

#[test]
fn file_symbols_and_imports_are_available_after_load() {
    let mut graph = ModuleGraph::new();
    graph.upsert_source(PathBuf::from("/virtual/lib.amx"), "pub component Card {}\n".to_string());
    graph.upsert_source(
        PathBuf::from("/virtual/main.amx"),
        "import \"./lib.amx\"\n# Scene\n".to_string(),
    );
    graph.load_program(Path::new("/virtual/main.amx")).expect("load");

    assert!(graph.file_ast(Path::new("/virtual/main.amx")).is_some());
    assert_eq!(graph.file_imports(Path::new("/virtual/main.amx")).unwrap().len(), 1);
    assert!(
        graph
            .file_symbols(Path::new("/virtual/lib.amx"))
            .unwrap()
            .components
            .contains_key("Card")
    );
}

#[test]
fn loaded_entry_keyframes_keep_source_spans_but_imported_spans_do_not_leak() {
    let main_path = PathBuf::from("/virtual/main.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(
        PathBuf::from("/virtual/lib.amx"),
        "#8s\nlet imported_tick = 1\n".to_string(),
    );
    graph.upsert_source(
        main_path.clone(),
        "import \"./lib.amx\"\n#0.1s\nlet local_tick = 1\n".to_string(),
    );

    let program = graph.load_program(&main_path).expect("source should load");
    assert!(program.statements.iter().any(|stmt| matches!(
        stmt,
        Stmt::Keyframe {
            time: crate::ast::Time::Seconds(time),
            span: Some(span),
            ..
        } if (*time - 0.1).abs() < f64::EPSILON && span.start_line == 2
    )));
    assert!(program.statements.iter().any(|stmt| matches!(
        stmt,
        Stmt::Keyframe {
            time: crate::ast::Time::Seconds(time),
            span: None,
            ..
        } if (*time - 8.0).abs() < f64::EPSILON
    )));
}

#[test]
fn editor_overrides_reuse_module_ids_but_keep_same_coordinates_in_distinct_files_separate() {
    let entry = PathBuf::from("/project/main.amx");
    let library = PathBuf::from("/project/lib.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(library.clone(), "disk: Rect\n");
    let source = "disk: Rect\nimport \"lib.amx\"\n";
    let loaded = graph.load_program_with_source(&entry, Some(source)).unwrap();
    let repeated = graph.load_program_with_source(&entry, Some(source)).unwrap();
    assert_eq!(
        loaded.statements, repeated.statements,
        "an unchanged source must hit the expansion cache"
    );
    let spans: Vec<_> = repeated
        .statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::ActorDecl { span, .. } => *span,
            _ => None,
        })
        .collect();
    assert_eq!(spans.len(), 2);
    assert!(!spans[0].matches_source_range(spans[1]));
    let paths = &repeated.function_context.source_files;
    assert_eq!(paths[&spans[0].file.unwrap()], library);
    assert_eq!(paths[&spans[1].file.unwrap()], entry);
    assert!(spans[0].matches_source_range(crate::ast::Span {
        file: None,
        ..spans[1]
    }));
}

#[test]
fn imported_scene_expansion_uses_its_private_component_scope() {
    let main_path = PathBuf::from("/virtual/main.amx");
    let lib_path = PathBuf::from("/virtual/lib.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(main_path.clone(), "import \"./lib.amx\" as lib\n".to_string());
    graph.upsert_source(
        lib_path,
        r#"
component Card(width: Num = 10) {
  root: Rect, size: (width, 20)
  fn pulse() { #{ root.opacity = width } }
}
# Demo
card: Card, width: 42
"#
        .to_string(),
    );
    let program = graph.load_program(&main_path).expect("modules should load");
    let scene = &program.namespaces["lib"].scenes["Demo"];

    let expanded = program
        .function_context
        .expand_scene(scene)
        .expect("scene source module scope should be available");
    assert!(expanded.statements.iter().any(|stmt| matches!(
        stmt,
        Stmt::ActorDecl { label, ty, .. } if label == "card" && ty == "Group"
    )));
    assert!(expanded.instance_methods["card"].contains_key("pulse"));
    assert!(expanded.expanded_function_context.is_some());
}

#[test]
fn imported_scene_keeps_computed_marker_spans_for_play_timing() {
    let main_path = PathBuf::from("/virtual/main.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(main_path.clone(), "import \"./scenes.amx\" as scenes\n".to_string());
    graph.upsert_source(
        PathBuf::from("/virtual/scenes.amx"),
        r#"
let hold = 700ms
# Timed
#(hold)
  let first = 1
#+(hold)
  let second = 2
play Done
# Done
"#
        .to_string(),
    );

    let program = graph.load_program(&main_path).expect("modules should load");
    let scene = &program.namespaces["scenes"].scenes["Timed"];
    let expanded = program
        .function_context
        .expand_scene(scene)
        .expect("scene source module scope should be available");
    let computed_markers = expanded
        .statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Keyframe {
                time: crate::ast::Time::Expression(_),
                span,
                ..
            }
            | Stmt::RelativeKeyframe {
                offset: crate::ast::Time::Expression(_),
                span,
                ..
            } => Some(*span),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(computed_markers.len(), 2, "both computed markers must survive expansion");
    assert!(computed_markers.iter().all(Option::is_some));
    assert!(
        expanded
            .statements
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Play { scene_name, .. } if scene_name == "Done"))
    );
}

#[test]
fn returned_function_plans_keep_expanded_component_method_scope() {
    let path = PathBuf::from("/virtual/main.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(
        path.clone(),
        r#"
component Card(width: Num) {
  box: Rect, size: (width, 20)
  fn scaled(factor: Num) { width * factor }
  pub fn resize(factor: Num = 2) { #{ self.size = (scaled(factor), 20) } }
}
fn card(width: Num) {
  #{ local: Card, width: width
    local.resize()
  }
}
"#,
    );

    let program = graph.load_program(&path).expect("source should load");
    let expanded = program.expand_components().expect("component expansion");
    let context = expanded
        .expanded_function_context
        .as_ref()
        .expect("loaded program should carry expanded function scope");
    let template = &context.visible["card"];
    let plan = template
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Stmt::Return {
                value: Some(Expr::Timeline(plan)),
                ..
            } => Some(plan),
            _ => None,
        })
        .expect("card should return a timeline plan");

    assert!(plan.statements.iter().any(|stmt| matches!(
        stmt,
        Stmt::ActorDecl { label, ty, .. } if label == "local" && ty == "Group"
    )));
    assert!(plan.instance_methods["local"].contains_key("resize"));
    let resize = &plan.instance_methods["local"]["resize"];
    assert!(resize.body.iter().any(|stmt| matches!(
        stmt,
        Stmt::Return {
            value: Some(Expr::Timeline(method_plan)),
            ..
        } if method_plan.statements.iter().any(|inner| matches!(
            inner,
            Stmt::Assignment { property, .. } if property == "size"
        ))
    )));
}

#[test]
fn standalone_load_keeps_local_symbols_when_import_missing() {
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(
        PathBuf::from("/virtual/main.amx"),
        "import \"./lib.amx\"\nlet local = 1".to_string(),
    );
    graph
        .load_file_standalone(Path::new("/virtual/main.amx"))
        .expect("standalone load");
    let local = graph
        .file_symbols(Path::new("/virtual/main.amx"))
        .expect("local symbols")
        .labels
        .contains_key("local");
    assert!(local, "standalone load should keep local symbols with a missing import");

    graph.upsert_source(PathBuf::from("/virtual/lib.amx"), "pub let x = 2".to_string());
    let program = graph.load_program(Path::new("/virtual/main.amx")).expect("full load");
    assert_eq!(program.statements.len(), 2);
}

#[test]
fn resolve_symbols_merges_aliased_imports() {
    let mut graph = ModuleGraph::new();
    graph.upsert_source(PathBuf::from("/virtual/lib.amx"), "pub let x = 1\n".to_string());
    graph.upsert_source(
        PathBuf::from("/virtual/main.amx"),
        "import \"./lib.amx\" as lib\nlet y = lib.x\n".to_string(),
    );
    graph.load_program(Path::new("/virtual/main.amx")).expect("load");

    let resolved = graph.resolve_symbols(Path::new("/virtual/main.amx"));
    assert!(resolved.namespaces.contains_key("lib"));
    assert!(resolved.namespaces.get("lib").is_some_and(|ns| ns.labels.contains_key("x")));
}

/// A direct import flattens the library's **labels** into the host table, so
/// the bookkeeping that makes those labels intelligible has to travel with
/// them. Without `referenced_labels` and the component/array exemptions, every
/// private name inside an imported library looks unused *in the importing
/// file* — which is how `check examples/animation/36_light_pack.amx` came to
/// report `unused-label: Unused binding: 'p'` at `1:1` for a `let` inside
/// `Ticker` that the very next line reads.
#[test]
fn resolve_symbols_carries_the_references_of_what_it_flattens() {
    let mut graph = ModuleGraph::new();
    graph.upsert_source(
            PathBuf::from("/virtual/lib.amx"),
            "pub component Ticker(to: Num = 100) {\n  value: Text, text: \"0\"\n  always {\n    let p = clamp(t / 0.9, 0, 1)\n    self.value.text = format(\"{}\", floor(to * p))\n  }\n}\n"
                .to_string(),
        );
    graph.upsert_source(
        PathBuf::from("/virtual/main.amx"),
        "import \"./lib.amx\"\nticker: Ticker, to: 42, at: (10, 10)\n".to_string(),
    );
    graph.load_program(Path::new("/virtual/main.amx")).expect("load");

    let resolved = graph.resolve_symbols(Path::new("/virtual/main.amx"));
    assert!(resolved.labels.contains_key("p"), "the library's `let` is flattened in");
    assert!(
        resolved.referenced_labels.contains("p"),
        "so its references must be flattened too, or `p` reads as dead code"
    );
    assert!(
        resolved.component_internal_labels.contains("value"),
        "a component's internal actor is not a scene actor in either file"
    );
}

#[test]
fn acyclic_component_chain_at_depth_limit_keeps_its_leaf() {
    let mut source = String::from(
        "component C0() { leaf: Ellipse, size:(10,10) }
",
    );
    for depth in 1..64 {
        source.push_str(&format!(
            "component C{depth}() {{ root: C{} }}
",
            depth - 1
        ));
    }
    source.push_str(
        "instance: C63
",
    );
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(PathBuf::from("/virtual/depth.amx"), source);
    let program = graph.load_program(Path::new("/virtual/depth.amx")).unwrap();
    let expanded = program.expand_components().expect("component expansion");
    let [
        Stmt::ActorDecl {
            label, children, ..
        },
    ] = expanded.statements.as_slice()
    else {
        panic!("one component instance")
    };
    assert_eq!(label, "instance");
    let mut parts = children.as_slice();
    let mut path = String::from("instance");
    for _ in 1..64 {
        path.push_str(".root");
        let [
            crate::ast::InlineItem::Labeled {
                label,
                ty,
                children,
                ..
            },
        ] = parts
        else {
            panic!("one named nested instance at {path}")
        };
        assert_eq!((label.as_str(), ty.as_str()), (path.as_str(), "Group"));
        parts = children;
    }
    path.push_str(".leaf");
    assert!(
        matches!(parts, [crate::ast::InlineItem::Labeled { label, ty, .. }] if label == &path && ty == "Ellipse")
    );
}

#[test]
fn component_expansion_limit_and_cycle_are_not_silent_successes() {
    let mut deep = String::from(
        "component C0() { leaf: Ellipse, size:(10,10) }
",
    );
    for depth in 1..65 {
        deep.push_str(&format!(
            "component C{depth}() {{ root: C{} }}
",
            depth - 1
        ));
    }
    deep.push_str(
        "instance: C64
",
    );
    let recursive = "component Loop() { root: Loop }
instance: Loop
"
    .to_string();
    for (name, source) in [("acyclic-depth-65", deep), ("cycle", recursive)] {
        let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
        graph.upsert_source(PathBuf::from("/virtual/limit.amx"), source);
        let program = graph.load_program(Path::new("/virtual/limit.amx")).unwrap();
        let report = program.expand_components().expect_err(name);
        assert!(
            report.diagnostics.iter().any(|diagnostic| {
                diagnostic.code
                    == crate::diagnostics::DiagnosticCode::ComponentExpansionDepthExceeded
                    && diagnostic.is_error()
            }),
            "{name}: error must preserve its structured code"
        );
        let cached = report.clone();
        assert_eq!(cached.diagnostics.len(), report.diagnostics.len());
        assert!(cached.diagnostics.iter().all(|diagnostic| diagnostic.is_error()));
    }
}

#[test]
fn finite_same_component_slot_nesting_is_not_a_definition_cycle() {
    let source = r#"
component Box() {
    body: Group { @slot }
}
outer: Box {
    @body {
        inner: Box {
            @body { leaf: Ellipse, size: (10, 10) }
        }
    }
}
"#;
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(PathBuf::from("/virtual/slots.amx"), source.to_string());
    let program = graph.load_program(Path::new("/virtual/slots.amx")).unwrap();
    let expanded = program.expand_components().expect("component expansion");
    struct Leaves(usize);
    impl<'ast> crate::visit::AstVisitor<'ast> for Leaves {
        fn visit_stmt(&mut self, stmt: &'ast Stmt) {
            if matches!(stmt, Stmt::ActorDecl { ty, .. } if ty == "Ellipse") {
                self.0 += 1;
            }
            crate::visit::walk_stmt(self, stmt);
        }
        fn visit_inline_item(&mut self, item: &'ast crate::ast::InlineItem) {
            if matches!(item,
                crate::ast::InlineItem::Labeled { ty, .. }
                | crate::ast::InlineItem::Anonymous { ty, .. } if ty == "Ellipse")
            {
                self.0 += 1;
            }
            crate::visit::walk_inline_item(self, item);
        }
    }
    let mut leaves = Leaves(0);
    for stmt in &expanded.statements {
        crate::visit::AstVisitor::visit_stmt(&mut leaves, stmt);
    }
    assert_eq!(leaves.0, 1, "expanded slot tree: {expanded:?}");
}

#[test]
fn failed_embedded_plan_has_one_diagnostic_across_function_context_copies() {
    let source = "component Loop() { root: Loop }\nfn broken() { return #{ instance: Loop } }\n";
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(PathBuf::from("/virtual/plan.amx"), source.to_string());
    let program = graph.load_program(Path::new("/virtual/plan.amx")).unwrap();
    let report = program.expand_components().expect_err("recursive embedded plan");
    assert_eq!(report.diagnostics.len(), 1);
    assert_eq!(
        report.diagnostics[0].code,
        crate::diagnostics::DiagnosticCode::ComponentExpansionDepthExceeded
    );
}

#[test]
fn imported_scene_expansion_returns_structured_failure_without_output() {
    let main = PathBuf::from("/virtual/depth-main.amx");
    let lib = PathBuf::from("/virtual/depth-lib.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(main.clone(), "import \"./depth-lib.amx\" as lib\n");
    graph.upsert_source(lib.clone(), "component Loop() { root: Loop }\n# Demo\ninstance: Loop\n");
    let program = graph.load_program(&main).unwrap();
    let scene = &program.namespaces["lib"].scenes["Demo"];
    let report = program.function_context.expand_scene(scene).expect_err("recursive scene");
    assert_eq!(report.diagnostics.len(), 1);
    assert!(report.diagnostics[0].is_error());
    assert_eq!(report.diagnostics[0].location.path.as_ref(), Some(&lib));
}

#[test]
fn identical_expansion_failures_in_distinct_files_keep_both_sources() {
    let main = PathBuf::from("/virtual/two-errors.amx");
    let a = PathBuf::from("/virtual/a.amx");
    let b = PathBuf::from("/virtual/b.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(main.clone(), "import \"./a.amx\" as a\nimport \"./b.amx\" as b\n");
    let source = "component Loop() { root: Loop }\nfn broken() { return #{ instance: Loop } }\n";
    graph.upsert_source(a.clone(), source);
    graph.upsert_source(b.clone(), source);
    let program = graph.load_program(&main).unwrap();
    let report = program.expand_components().expect_err("recursive imported plans");
    assert_eq!(report.diagnostics.len(), 2, "{:?}", report.diagnostics);
    for path in [&a, &b] {
        assert!(
            report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.location.path.as_ref() == Some(path))
        );
    }
    assert_eq!(report.diagnostics[0].message, report.diagnostics[1].message);
}

#[test]
fn empty_component_expansion_is_success_not_an_error_sentinel() {
    let expanded = LoadedProgram::default().expand_components().expect("empty program is valid");
    assert!(expanded.statements.is_empty());
    assert!(expanded.instance_methods.is_empty());
}

#[test]
fn imported_scene_missing_scope_returns_a_structured_error() {
    let main = PathBuf::from("/virtual/missing-scope-main.amx");
    let library = PathBuf::from("/virtual/missing-scope-lib.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(main.clone(), "import \"./missing-scope-lib.amx\" as lib\n");
    graph.upsert_source(library.clone(), "# Demo\nleaf: Rect\n");
    let program = graph.load_program(&main).unwrap();
    let scene = &program.namespaces["lib"].scenes["Demo"];
    let error = FunctionContext::default()
        .expand_scene(scene)
        .expect_err("missing module scope");
    assert_eq!(error.diagnostics.len(), 1);
    let diagnostic = &error.diagnostics[0];
    assert_eq!(diagnostic.code, crate::diagnostics::DiagnosticCode::MissingExpansionScope);
    assert!(diagnostic.is_error());
    assert_eq!(diagnostic.location.path.as_ref(), Some(&library));
}

#[test]
fn std_modules_registry_helpers_cover_all_builtin_modules() {
    assert_eq!(
        STD_MODULE_NAMES,
        &[
            "std/layout",
            "std/diagram",
            "std/media",
            "std/fx",
            "std/mech"
        ]
    );

    for &name in STD_MODULE_NAMES {
        let with_ext = format!("{name}.amx");
        let quoted = format!("\"{name}\"");
        assert_eq!(normalize_std_import(name), Some(name));
        assert_eq!(normalize_std_import(&with_ext), Some(name));
        assert_eq!(normalize_std_import(&quoted), Some(name));

        let source = std_module_source(name).expect("embedded std source");
        assert_eq!(std_module_source(&with_ext), Some(source));
        assert!(!source.trim().is_empty());

        let virtual_path = std_virtual_path(name);
        assert!(is_std_virtual_path(&virtual_path));
        assert_eq!(std_source_for_virtual_path(&virtual_path), Some(source));
    }

    assert_eq!(normalize_std_import("std/unknown"), None);
    assert_eq!(normalize_std_import("./layout.amx"), None);
    assert_eq!(std_module_source("std/unknown"), None);
    assert!(!is_std_virtual_path(Path::new("/__std__/unknown.amx")));
    assert!(!is_std_virtual_path(Path::new("/virtual/layout.amx")));
    assert_eq!(std_source_for_virtual_path(Path::new("/__std__/unknown.amx")), None);
}

#[test]
fn std_modules_all_parse_without_errors_and_have_no_hex_colors() {
    for &name in STD_MODULE_NAMES {
        let source = std_module_source(name).expect("embedded std source");
        assert!(
            !source.contains('#'),
            "{name} must use semantic theme tokens with zero hardcoded hex colors"
        );
        let parsed = crate::parser::parse_impl_without_tokens(source, None);
        assert!(parsed.errors.is_empty(), "{name} failed to parse: {:?}", parsed.errors);
        assert!(
            parsed.token_issues.is_empty(),
            "{name} had token issues: {:?}",
            parsed.token_issues
        );
        assert!(parsed.ast.is_some(), "{name} should produce an AST");
    }
}

#[test]
fn std_modules_resolve_and_expand_in_both_source_access_modes() {
    let entry_source = r#"
import "std/layout"
import "std/diagram.amx"
import "std/media" as media
import "std/fx"

bg: Atmosphere
page: Frame, eyebrow: "STD", title: "Demo" {
  @main {
    panes: Split {
      @primary {
        card: Focus {
          @center {
            node: Node, label: "Input", sublabel: "stream"
            edge: Edge, from: (0, 0), to: (80, 0), label: "flow"
            badge: Badge, label: "LIVE"
            note: CalloutCard, title: "Note", body: "Theme aware"
          }
        }
      }
      @secondary {
        grid: GridStage {
          @items {
            code: media::CodeFrame, code: "let x = 1;"
            math: media::FormulaCard, formula: "E = mc^2"
          }
        }
        flow: AdaptiveFlow, wide_cols: 2, stacked_cols: 1 {
          @items {
            box_a: Rect, size: fit_size(primary_width(0.56), primary_height(0.56), 1)
          }
        }
      }
    }
    glass: GlassPanel {
      @body {
        sub: media::SubtitleBar, text: "Caption"
      }
    }
  }
  @footer {
    ov: Overlay {
      @stage {
        dot: Circle(6)
      }
      @hud_tl {
        tag: Badge, label: "HUD"
      }
      @caption {
        cap: media::SubtitleBar, text: "Footer"
      }
    }
  }
}
"#;

    for access in [SourceAccess::DiskAndSources, SourceAccess::SourcesOnly] {
        let entry = PathBuf::from("/virtual/std_demo.amx");
        let mut graph = ModuleGraph::new().with_source_access(access);
        graph.upsert_source(entry.clone(), entry_source.to_string());

        let missing = graph.missing_imports(&entry).expect("missing_imports should succeed");
        assert!(missing.is_empty(), "expected no missing imports in {access:?}: {missing:?}");

        let program = graph.load_program(&entry).expect("std imports should load");
        assert!(graph.source(&std_virtual_path("std/layout")).is_some());

        for fn_name in [
            "unit",
            "content_width",
            "is_stacked",
            "is_portrait",
            "safe_right_inset",
            "safe_bottom_inset",
            "safe_width",
            "safe_center_x",
            "footer_y",
            "stage_height",
            "stage_center_y",
            "primary_width",
            "primary_height",
            "secondary_width",
            "secondary_height",
            "fit_width",
            "fit_height",
            "fit_size",
        ] {
            assert!(
                program.module_fns.contains_key(fn_name),
                "missing std/layout function '{fn_name}' in {access:?}"
            );
        }
        for comp_name in [
            "Frame",
            "Split",
            "Focus",
            "GridStage",
            "AdaptiveFlow",
            "Overlay",
            "Node",
            "Edge",
            "Badge",
            "CalloutCard",
            "Atmosphere",
            "Backdrop",
            "GlassPanel",
            "media::CodeFrame",
            "media::FormulaCard",
            "media::SubtitleBar",
        ] {
            assert!(
                program.components.contains_key(comp_name),
                "missing std component '{comp_name}' in {access:?}"
            );
        }

        let expanded =
            program.expand_components().expect("std components should expand without error");
        assert!(!expanded.statements.is_empty());
    }
}

#[test]
fn std_modules_are_excluded_from_disk_sources_and_work_standalone() {
    let entry = PathBuf::from("/virtual/disk_obs_std.amx");
    let mut graph = ModuleGraph::observing_disk_sources();
    graph.upsert_source(
        entry.clone(),
        "import \"std/layout\"\nimport \"std/fx\"\nbg: Atmosphere\n".to_string(),
    );

    let missing = graph.missing_imports(&entry).expect("missing_imports");
    assert!(missing.is_empty());
    let _program = graph.load_program(&entry).expect("load_program");
    let disk_sources = graph.into_disk_sources();
    assert!(
        disk_sources.keys().all(|path| !is_std_virtual_path(path)),
        "std virtual paths must never be recorded in disk_sources: {disk_sources:?}"
    );
    assert!(disk_sources.is_empty());

    let mut standalone = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    let diagram_path = std_virtual_path("std/diagram");
    standalone
        .load_file_standalone(&diagram_path)
        .expect("standalone load of std virtual path");
    let symbols = standalone.file_symbols(&diagram_path).expect("diagram symbols");
    for comp in ["Node", "Edge", "Badge", "CalloutCard"] {
        assert!(symbols.components.contains_key(comp), "missing {comp}");
    }
}

#[test]
fn std_fx_backdrop_expands_all_kinds() {
    let source = r#"
import "std/fx"
bg_default: Backdrop
bg_dots: Backdrop, kind: dot_grid
bg_blueprint: Backdrop, kind: blueprint_grid, spacing: 24, major_every: 5
bg_cross: Backdrop, kind: cross_grid, opacity: 0.2
bg_paper: Backdrop, kind: paper_grain, grain_amount: 0.02
bg_solid: Backdrop, kind: solid
"#;
    let entry = PathBuf::from("/virtual/backdrop_kinds.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(entry.clone(), source.to_string());
    let program = graph.load_program(&entry).expect("Backdrop scene should load");
    let expanded = program.expand_components().expect("Backdrop should expand cleanly");
    assert!(!expanded.statements.is_empty());
}

#[test]
fn std_mech_assembly_resolves_and_expands() {
    let source = r#"
import "std/mech"
stage: Space3D {
  shaft: Shaft, at: (0, 0, 0), radius: 8, length: 90
  bearing: Bearing, at: shaft.center_port, anchor: center_port
  flange: Flange, at: shaft.bottom, anchor: bottom
  gear: Gear, at: shaft.top, anchor: bottom
  washer: Washer, at: flange.top, anchor: bottom
  nut: Nut, at: washer.top, anchor: bottom
  bolt: Bolt, at: nut.top, anchor: seat
}
"#;
    let entry = PathBuf::from("/virtual/mech_assembly.amx");
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(entry.clone(), source.to_string());
    let program = graph.load_program(&entry).expect("std/mech assembly should load");
    let expanded = program.expand_components().expect("std/mech assembly should expand cleanly");
    assert!(!expanded.statements.is_empty());
}

#[test]
fn load_program_mapped_warm_cache_preserves_transitive_imports_and_deduplicates_diamonds() {
    let entry = PathBuf::from("/virtual/entry.amx");
    let left = PathBuf::from("/virtual/left.amx");
    let right = PathBuf::from("/virtual/right.amx");
    let deep = PathBuf::from("/virtual/deep.amx");
    let media = PathBuf::from("/virtual/media.amx");

    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(
        entry.clone(),
        "import \"./left.amx\"\nimport \"./right.amx\"\nbox: Rect, size: (20, 20)\n".to_string(),
    );
    graph.upsert_source(left, "import \"./deep.amx\"\n".to_string());
    graph.upsert_source(right, "import \"./deep.amx\"\n".to_string());
    graph.upsert_source(deep, "import \"./media.amx\"\n".to_string());
    graph.upsert_source(media, "hero: Image, src: \"poster.png\"\n".to_string());

    let needs_image_map = |stmts: &[crate::ast::Stmt]| {
        stmts
            .iter()
            .any(|stmt| matches!(stmt, crate::ast::Stmt::ActorDecl { ty, .. } if ty == "Image"))
    };

    // Cold load populates resolved_imports across all reachable modules.
    let (_raw_cold, mapped_cold) = graph
        .load_program_mapped(&entry, None, needs_image_map, |_path, stmts| stmts)
        .expect("cold load_program_mapped");
    assert!(
        mapped_cold.is_some(),
        "cold load must detect transitive resource sink at depth 3"
    );

    // Warm cache hit on entry itself (depth 3 transitive sink) using RefCell to satisfy Fn.
    let inspect_counts = std::cell::RefCell::new(std::collections::HashMap::<usize, usize>::new());
    let (_raw_warm, mapped_warm) = graph
        .load_program_mapped(
            &entry,
            None,
            |stmts| {
                *inspect_counts.borrow_mut().entry(stmts.as_ptr() as usize).or_default() += 1;
                needs_image_map(stmts)
            },
            |_path, stmts| stmts,
        )
        .expect("warm load_program_mapped");
    assert!(
        mapped_warm.is_some(),
        "warm load_program_mapped must not drop depth>=2 transitive imports"
    );
    assert!(
        inspect_counts.borrow().values().all(|&count| count == 1),
        "diamond transitive modules should be inspected at most once: {:?}",
        inspect_counts.borrow()
    );

    // Warm cache hit on intermediate modules when entry is overridden via with_source.
    let (_raw_override, mapped_override) = graph
        .load_program_mapped(
            &entry,
            Some("import \"./left.amx\"\ncircle: Circle, radius: 12\n"),
            needs_image_map,
            |_path, stmts| stmts,
        )
        .expect("override load_program_mapped");
    assert!(
        mapped_override.is_some(),
        "entry override hitting cached intermediate module must still see leaf resource sink"
    );
}
