use super::*;

use crate::symbol_table::SymbolTable;

#[test]
fn callable_position_offers_functions_after_unknown_name() {
    // `fly` is not a real callable; the caret sits after it in a call slot.
    let source = "#0s\nfly \n";
    let symbols = SymbolTable::build_from_ast(&[]);
    let tokens = animatix_syntax::token::tokenize(source);
    let manifest = ExtensionManifest {
        callables: vec![animatix_core::callable::CallableDescriptor {
            namespace: "demo".into(),
            name: "throb".into(),
            params: Vec::new(),
            return_type: animatix_core::callable::CallableType::Num,
            phase: animatix_core::callable::CallablePhase::BuildAndFrame,
            help: String::new(),
            category: String::new(),
        }],
        ..Default::default()
    };
    let items = completions_at(&symbols, &tokens, source, 1, 4, &manifest);
    for label in ["fade_in", "move", "demo::throb"] {
        let item = items.iter().find(|i| i.label == label).expect(label);
        assert_eq!(item.kind, CompletionKind::Callable);
        assert_eq!(item.insert_text, Some(format!("{label}(")));
    }
}

#[test]
fn partial_callable_at_line_start_offers_callables() {
    let source = "#0s\nfa\n";
    let symbols = SymbolTable::build_from_ast(&[]);
    let tokens = animatix_syntax::token::tokenize(source);
    let items = completions_at(&symbols, &tokens, source, 1, 2, &ExtensionManifest::default());

    assert!(
        items.iter().any(|i| i.label == "fade_in" && i.kind == CompletionKind::Callable),
        "partial callable at line start must offer functions"
    );
}

#[test]
fn known_callable_completes_actor_arguments() {
    let source = "box: Rect, size: (10, 10)\n#0s\nfade_in(target: box, duration: 1s)\n";
    let (stmts, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "test source must parse: {errors:?}");
    let symbols = SymbolTable::build_from_ast(stmts.as_deref().unwrap_or(&[]));
    let tokens = animatix_syntax::token::tokenize(source);
    // Caret on the value of the named Actor target.
    let items = completions_at(&symbols, &tokens, source, 2, 16, &ExtensionManifest::default());

    assert!(
        items.iter().any(|i| i.label == "box" && i.kind == CompletionKind::Label),
        "Actor parameters must complete actor targets"
    );
}

#[test]
fn actor_method_completion_hides_the_implicit_target_argument() {
    let source = "rect: Rect\n";
    let (stmts, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "test source must parse: {errors:?}");
    let symbols = SymbolTable::build_from_ast(stmts.as_deref().unwrap_or(&[]));
    let manifest = ExtensionManifest::default();
    let methods = method_completions(&symbols, "rect", None, None, "", false);
    assert!(methods.iter().any(|item| item.label == "scale"));
    let args = argument_completions(&symbols, &manifest, Some("rect.scale"), 0, None, &[]);
    assert!(args.iter().any(|item| item.label == "by"));
    assert!(!args.iter().any(|item| item.label == "target"));
    let handoff = argument_completions(&symbols, &manifest, Some("rect.handoff"), 0, None, &[]);
    assert!(handoff.iter().any(|item| item.label == "from"));
    assert!(handoff.iter().any(|item| item.label == "to"));
    assert!(!handoff.iter().any(|item| item.label == "target"));
}

#[test]
fn component_method_shadows_standard_actor_method_in_lookup_and_completion() {
    let source =
        "component Gauge {\n  child: Rect\n  pub fn fade_out(duration: Num) {}\n}\ngauge: Gauge\n";
    let (stmts, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "test source must parse: {errors:?}");
    let symbols = SymbolTable::build_from_ast(stmts.as_deref().unwrap_or(&[]));
    let manifest = ExtensionManifest::default();
    let callable = callable_for("gauge.fade_out", &symbols, &manifest).unwrap();
    assert_eq!(
        callable.params.iter().map(|param| param.name.as_str()).collect::<Vec<_>>(),
        ["duration"]
    );
    let methods = method_completions(&symbols, "gauge", None, None, "", false);
    assert_eq!(methods.iter().filter(|item| item.label == "fade_out").count(), 1);
    assert!(methods.iter().any(|item| {
        item.label == "fade_out"
            && item.detail.as_deref().is_some_and(|detail| detail.contains("duration"))
    }));
}

#[test]
fn color_property_offers_hex_color_constructor() {
    let items = value_for_property(
        &Some("color".to_string()),
        Some("Rect"),
        None,
        &SymbolTable::build_from_ast(&[]),
    );
    assert!(items.iter().any(|item| {
        item.label == "hex_color(...)"
            && item.insert_text.as_deref() == Some(r#"hex_color("${1:fff1d6}")"#)
    }));
}

#[test]
fn top_level_completions_include_all_builtin_kinds() {
    let source = "";
    let symbols = SymbolTable::build_from_ast(&[]);
    let items = completions_at(&symbols, &[], source, 0, 0, &ExtensionManifest::default());

    let keywords: Vec<_> = items
        .iter()
        .filter(|i| i.kind == CompletionKind::Keyword)
        .map(|i| i.label.as_str())
        .collect();
    assert!(keywords.contains(&"let"));
    assert!(keywords.contains(&"import"));
    assert!(keywords.contains(&"if"));

    let types: Vec<_> = items
        .iter()
        .filter(|i| i.kind == CompletionKind::Type)
        .map(|i| i.label.as_str())
        .collect();

    assert!(types.contains(&"Text"));
    assert!(types.contains(&"Ellipse"));
    assert!(types.contains(&"Button"));
    assert!(!types.contains(&"Cue"));
    assert!(!types.contains(&"Typst"));
    assert!(!types.contains(&"Equation"));
    assert!(!types.contains(&"Fragment"));

    let snippets: Vec<_> = items
        .iter()
        .filter(|i| i.kind == CompletionKind::Snippet)
        .map(|i| i.label.as_str())
        .collect();

    assert!(snippets.contains(&"actor"));
    assert!(snippets.contains(&"keyframe"));
    assert!(snippets.contains(&"component"));

    let callables: Vec<_> = items
        .iter()
        .filter(|i| i.kind == CompletionKind::Callable)
        .map(|i| i.label.as_str())
        .collect();

    assert!(callables.contains(&"fade_in"));
    assert!(callables.contains(&"move"));
    assert!(callables.contains(&"scale"));
}

#[test]
fn child_actor_completions_follow_the_enclosing_parent() {
    for (parent, expected, excluded) in [
        ("Captions", "Cue", "Cylinder"),
        ("Group", "Rect", "Cue"),
        ("Stack", "Text", "Cue"),
    ] {
        let source = format!("box: {parent} {{\n  child: {expected}\n}}\n");
        let (stmts, errors) = animatix_syntax::parser::parse_source(&source);
        assert!(errors.is_empty(), "{errors:?}");
        let symbols = SymbolTable::build_from_ast(stmts.as_deref().unwrap_or(&[]));
        let tokens = animatix_syntax::token::tokenize(&source);
        let items = completions_at(&symbols, &tokens, &source, 1, 9, &ExtensionManifest::default());
        assert!(
            items
                .iter()
                .any(|item| item.label == expected && item.kind == CompletionKind::Type)
        );
        assert!(!items.iter().any(|item| item.label == excluded));
    }

    let symbols = SymbolTable::build_from_ast(&[]);
    let manifest = ExtensionManifest::default();
    assert!(
        !property_completions(
            &symbols,
            Some("Stack"),
            &manifest,
            None,
            animatix_core::actor_query::Access::Declare,
            ""
        )
        .iter()
        .any(|i| i.label == "gap")
    );
    assert!(
        property_completions(
            &symbols,
            Some("Col"),
            &manifest,
            None,
            animatix_core::actor_query::Access::Declare,
            ""
        )
        .iter()
        .any(|i| i.label == "gap")
    );
}

#[test]
fn role_completion_follows_the_actor_family() {
    let source = "#0s\ncurve: PlotCurve, func: (x) => x, role: ";
    let tokens = animatix_syntax::token::tokenize(source);
    let symbols = SymbolTable::build_from_ast(&[]);
    let items = completions_at(
        &symbols,
        &tokens,
        source,
        1,
        source.lines().last().unwrap().len(),
        &ExtensionManifest::default(),
    );
    let choices = items
        .iter()
        .filter(|item| item.kind == CompletionKind::Value)
        .map(|item| item.label.as_str())
        .collect::<Vec<_>>();
    assert_eq!(choices, ["reference", "focus"]);
}

fn complete_space(source: &str, needle: &str) -> Vec<CompletionItem> {
    let tokens = animatix_syntax::token::tokenize(source);
    let (stmts, _) = animatix_syntax::parser::parse_source(source);
    let symbols = SymbolTable::build_from_ast(stmts.as_deref().unwrap_or_default());
    let byte = source.find(needle).unwrap() + needle.len();
    let prefix = &source[..byte];
    completions_at(
        &symbols,
        &tokens,
        source,
        prefix.matches('\n').count(),
        prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
        &ExtensionManifest::default(),
    )
}

#[test]
fn group_placement_completion_follows_the_target_and_surface() {
    let source = r#"
#0s
  canvas_group: Group, at:(0,0)
  stage: Space3D {
    model_group: Group, xyz:(1,2,3) {
      shell: Box3D, size:(4,4,4) {
        @front {
          surface_group: Group, at:(2,3)
        }
      }
    }
  }
#1s
  model_group.xyz = (4,5,6)
  surface_group.at = (0,0)
"#;
    for (needle, want, excluded) in [
        ("canvas_group: Group,", "at", "xyz"),
        ("model_group: Group,", "xyz", "at"),
        ("surface_group: Group,", "at", "xyz"),
        ("model_group.", "xyz", "at"),
        ("surface_group.", "at", "xyz"),
    ] {
        let items = complete_space(source, needle);
        assert!(items.iter().any(|item| item.label == want), "missing {want} at {needle}");
        assert!(
            !items.iter().any(|item| item.label == excluded),
            "unexpected {excluded} at {needle}"
        );
        if needle.ends_with('.') {
            assert_eq!(
                items.iter().find(|i| i.label == want).unwrap().insert_text.as_deref(),
                Some(want)
            );
        }
    }
}

#[test]
fn model_completion_offers_valid_children_faces_and_quoted_presets() {
    let source = r#"stage: Space3D, view:iso {
    assembly: Group {
      part: Box3D, size:(1,2,3) {
        @front { caption: Text, text:"Hi" }
      }
    }
  }"#;
    let model = complete_space(source, "      part: ");
    assert!(model.iter().any(|v| v.label == "Box3D"));
    assert!(!model.iter().any(|v| v.label == "Text"));
    let face = complete_space(source, "        @");
    assert_eq!(face.len(), 6);
    assert!(!face.iter().any(|v| v.label == "camera"));
    let surface = complete_space(source, "caption: ");
    assert!(surface.iter().any(|v| v.label == "Text"));
    assert!(!surface.iter().any(|v| v.label == "Sphere" || v.label == "Space3D"));
    let view = complete_space(source, "view:");
    assert!(view.iter().any(|v| v.label == "top" && v.insert_text.is_none()));
}

#[test]
fn box_face_methods_and_named_camera_destinations_complete() {
    let source = "s: Space3D { box: Box3D, size:(2,2,2) }\n#1s\n let p = box.faces.front.center\n let dynamic = box.face(\"front\")\n s.view = top";
    let members = complete_space(source, "box.");
    assert!(members.iter().any(|v| v.label == "faces" && v.kind == CompletionKind::Property));
    let face_items = complete_space(source, "box.face(");
    assert!(face_items.iter().any(|v| v.insert_text.as_deref() == Some("\"front\"")));
    let view_items = complete_space(source, "s.view =");
    assert!(view_items.iter().any(|v| v.label == "top" && v.insert_text.is_none()));
}

#[test]
fn model_plot_completion_follows_the_declaring_or_qualified_receiving_domain() {
    let source = r#"
canvas: Line, from:(0,0), to:(1,1)
stage: Space3D {
  axis: Line, from:(0,0,0), to:(1,1,1)
  curves: Group {
    trajectory: PlotCurve, kind:"parametric", func:(u) => (u, u, u)
    plot: SurfacePlot, func:(x, y) => x * y
  }
  tag: Plane, mount:"camera"
}
#1s
  stage.axis.to = (1,1,5)
  canvas.to = (1,5)
  let depth = stage.axis.from.z
  let left = canvas.from.x
"#;
    for (needle, want) in [
        ("canvas: Line, from:", "(0, 0)"),
        ("axis: Line, from:", "(0, 0, 0)"),
        ("stage.axis.to =", "(0, 0, 0)"),
        ("canvas.to =", "(0, 0)"),
        ("kind:", "parametric"),
        ("kind:\"parametric\", func:", "(u) => (x, y, z)"),
        ("plot: SurfacePlot, func:", "(x, y) => z"),
        ("plot: SurfacePlot, func:", "(u, v) => (x, y, z)"),
        ("mount:", "camera"),
    ] {
        let labels = complete_space(source, needle)
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        assert!(
            labels.iter().any(|label| label == want),
            "expected {want} after {needle}: {labels:?}"
        );
    }
    assert!(complete_space(source, "plot: ").iter().any(|item| item.label == "SurfacePlot"));
    assert!(
        !complete_space(source, "canvas: ")
            .iter()
            .any(|item| item.label == "SurfacePlot")
    );
    assert!(complete_space(source, "stage.axis.from.").iter().any(|item| item.label == "z"));
    assert!(!complete_space(source, "canvas.from.").iter().any(|item| item.label == "z"));
}

#[test]
fn cylinder_completes_cap_slots_methods_and_dimensions() {
    let source = r#"
stage: Space3D {
  drum: Cylinder, height:16, radius:20, shade:"matte" {
    @top { label: Text, text:"A" }
    @bottom {}
  }
}
#1s
  stage.drum.radius = 12
  let p = drum.faces.top.center
  let side = drum.face("top")
"#;
    let model = complete_space(source, "  drum: ");
    assert!(model.iter().any(|item| item.label == "Cylinder"));
    let caps = complete_space(source, "    @");
    assert_eq!(
        caps.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
        ["top", "bottom"]
    );
    let open_caps = complete_space(source, "    @b");
    assert_eq!(open_caps.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(), ["bottom"]);
    let on_cap = complete_space(source, "label: ");
    assert!(on_cap.iter().any(|item| item.label == "Text"));
    assert!(!on_cap.iter().any(|item| item.label == "Cylinder"));
    let model_properties = complete_space(source, "stage.drum.");
    for property in ["height", "radius"] {
        assert!(model_properties.iter().any(|item| item.label == property));
    }
    let props = complete_space(source, "drum.faces.");
    assert_eq!(
        props.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
        ["top", "bottom"]
    );
    let point = complete_space(source, "drum.faces.top.");
    assert!(point.iter().any(|item| item.label == "center"));
    let choices = complete_space(source, "drum.face(");
    assert!(choices.iter().any(|item| item.insert_text.as_deref() == Some("\"top\"")));
    assert!(choices.iter().any(|item| item.insert_text.as_deref() == Some("\"bottom\"")));
    assert!(!choices.iter().any(|item| item.insert_text.as_deref() == Some("\"front\"")));
}

#[test]
fn string_methods_and_counts_complete_with_expected_syntax() {
    let source = "let raw = \" hi \"\nlet clean = raw.trim()\n";
    let choices = complete_space(source, "raw.");
    for (label, insert_text, kind) in [
        ("length", "length", CompletionKind::Property),
        ("char_count", "char_count", CompletionKind::Property),
        ("trim", "trim(", CompletionKind::Callable),
    ] {
        assert!(choices.iter().any(|item| {
            item.label == label
                && item.insert_text.as_deref() == Some(insert_text)
                && item.kind == kind
        }));
    }
}

#[test]
fn nested_face_completion_uses_component_path_not_leaf_label() {
    let source = r#"
component Shaft {
  stem: Cylinder, height:40, radius:10
}
component Press {
  piston: Shaft
}
#0s
  rig: Space3D {
    press: Press
    stem: Box3D, size:(2,2,2)
  }
  let cap = press.piston.stem.faces.top.center
  let selected = press.piston.stem.face("top")
"#;
    let props = complete_space(source, "press.piston.stem.faces.");
    assert_eq!(
        props.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
        ["top", "bottom"]
    );
    let choices = complete_space(source, "press.piston.stem.face(");
    assert!(choices.iter().any(|item| item.insert_text.as_deref() == Some("\"top\"")));
    assert!(!choices.iter().any(|item| item.insert_text.as_deref() == Some("\"front\"")));
}

#[test]
fn completion_distinguishes_filtered_member_reads_frame_writes_and_methods() {
    let source = "#0s\ne: Emitter, rate:10\nr: Rect\ns: Space3D { g: Group }\n#1s\ne.rate = 20\nalways {\n  r.opacity = e.rate\n  e.rate = 3\n}\ng.fade_out()\ng.scale(by:2)";
    let has = |needle, label, kind| {
        complete_space(source, needle)
            .iter()
            .any(|item| item.label == label && item.kind == kind)
    };
    assert!(has("r.opacity = e.ra", "rate", CompletionKind::Property));
    assert!(!has("  e.ra", "rate", CompletionKind::Property));
    assert!(has("\ne.ra", "rate", CompletionKind::Property));
    assert!(has("g.fade_", "fade_out", CompletionKind::Callable));
    assert!(
        complete_space(source, "g.fade_")
            .iter()
            .all(|item| item.label.starts_with("fade_"))
    );
    assert!(!has("g.sca", "scale", CompletionKind::Callable));
    let diagnostics = crate::Analyzer::new(source).diagnostics();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("2D motion and transform effects"))
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("Always block writes `rate`"))
    );
}

#[test]
fn incomplete_document_completes_a_model_receiver_from_tokens() {
    let source = "#0s\nstage: Space3D { g: Group }\n#1s\ng.ro";
    let analyzer = crate::Analyzer::new(source);
    let items = analyzer.completions_at(3, 4);
    assert!(items.iter().any(|item| item.label == "rotate"), "{items:?}");
    assert!(!items.iter().any(|item| item.label == "rotation"));
    assert!(!items.iter().any(|item| item.label == "rotate_deg"));
}

#[test]
fn incomplete_declaration_in_a_cylinder_cap_offers_surface_actor_types() {
    let source = "#0s\nrig: Space3D {\n  drum: Cylinder, radius:20, height:30 {\n    @top {\n      mark: \n    }\n  }\n}";
    let analyzer = crate::Analyzer::new(source);
    let items = analyzer.completions_at(4, 12);
    assert!(items.iter().any(|i| i.kind == CompletionKind::Type && i.label == "Text"));
    assert!(!items.iter().any(|i| i.kind == CompletionKind::Type && i.label == "Cylinder"));
}

#[test]
fn model_geometry_styles_and_section_controls_follow_the_edit_site() {
    let source = r#"
flat_group: Group, at:(0,0)
flat_line: Line, from:(0,0), to:(10,0)
rig: Space3D, view:"top" {
  cut: Group, xyz:(0,0,0) {
    guide: Line, from:(0,0,0), to:(10,0,0)
    pipe: Tube, func:(u)=>(u,0,0), radius:2
    flag: Plane { pin: Anchor, at:(0,0) }
  }
}
"#;
    for (position, label, expected) in [
        ("rig: Space3D,", "section_normal", true),
        ("cut: Group,", "section_offset", true),
        ("flat_group: Group,", "section_offset", false),
        ("guide: Line,", "hidden_stroke", true),
        ("flat_line: Line,", "hidden_stroke", false),
        ("pipe: ", "Tube", true),
        ("pin: ", "Tube", false),
        ("pin: ", "Anchor", true),
        ("pipe: Tube, func:", "(u) => (x, y, z)", true),
    ] {
        let items = complete_space(source, position);
        assert_eq!(items.iter().any(|item| item.label == label), expected, "{position}: {label}");
    }
}

#[test]
fn rotation_help_documents_unified_rotate() {
    let doc = property_documentation("rotate").unwrap();
    assert!(doc.contains("radians"), "expected radians in rotate doc: {doc}");
    assert!(doc.contains("axis("), "expected axis() in rotate doc: {doc}");
}

#[test]
fn camera_follow_completes_on_a_timed_assignment() {
    let source = "dot: Rect, size:(10,10)\n#1s\n camera.follow = dot.center [2s]";
    assert!(complete_space(source, "camera.fo").iter().any(|item| item.label == "follow"));
}

#[test]
fn config_value_completions_offer_theme_appearance_and_style_presets() {
    for (key, expected, is_quoted) in [
        ("theme", &["studio", "paper", "chalk", "blueprint", "print-neutral"][..], true),
        ("appearance", &["dark", "light", "auto"][..], false),
        ("style", &["default", "editorial", "compact", "math_explainer"][..], false),
        (
            "render_style",
            &["none", "sketch", "risograph", "blueprint", "ink", "chalk"][..],
            false,
        ),
    ] {
        let source = format!("config {{\n  {key}: \n}}\n");
        let items = complete_space(&source, &format!("{key}: "));
        let labels: Vec<&str> = items
            .iter()
            .filter(|item| item.kind == CompletionKind::Value)
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(labels, expected, "unexpected completions for config key '{key}'");
        for item in &items {
            if is_quoted {
                let expected_insert = format!("\"{}\"", item.label);
                assert_eq!(
                    item.insert_text.as_deref(),
                    Some(expected_insert.as_str()),
                    "config preset '{}' should insert quoted string",
                    item.label
                );
            } else {
                assert_eq!(
                    item.insert_text, None,
                    "enum config key '{key}' preset '{}' should insert bare identifier",
                    item.label
                );
            }
        }
    }
}

#[test]
fn config_value_completions_trigger_inside_quoted_strings() {
    for (source, needle, expected) in [
        (
            "config {\n  theme: \"st\"\n}\n",
            "theme: \"st",
            &["studio", "paper", "chalk", "blueprint", "print-neutral"][..],
        ),
        (
            "config {\n  theme: \"st\n}\n",
            "theme: \"st",
            &["studio", "paper", "chalk", "blueprint", "print-neutral"][..],
        ),
        (
            "config {\n  style: \"ed\"\n}\n",
            "style: \"ed",
            &["default", "editorial", "compact", "math_explainer"][..],
        ),
    ] {
        let items = complete_space(source, needle);
        let labels: Vec<&str> = items
            .iter()
            .filter(|item| item.kind == CompletionKind::Value)
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(labels, expected, "unexpected quoted config completions for {source:?}");
    }

    let closed = "config {\n  theme: \"studio\"\n  \n}\n";
    let items = complete_space(closed, "theme: \"studio\"\n  ");
    assert!(
        !items.iter().any(|item| item.label == "studio"),
        "closed config string should not trigger value completions on the next line"
    );
}

#[test]
fn top_level_snippets_include_evolve() {
    let snippets = all_snippets();
    let evolve = snippets
        .iter()
        .find(|item| item.label == "evolve" && item.kind == CompletionKind::Snippet)
        .expect("evolve snippet should be registered in all_snippets()");
    assert!(evolve.documentation.as_deref().is_some_and(|doc| !doc.is_empty()));
    let insert = evolve.insert_text.as_deref().expect("evolve snippet insert_text");
    assert!(insert.starts_with("evolve ["), "unexpected evolve insert_text: {insert}");
    assert!(
        insert.contains("pub state"),
        "evolve snippet should scaffold pub state: {insert}"
    );

    let top = completions_at(
        &SymbolTable::build_from_ast(&[]),
        &[],
        "",
        0,
        0,
        &ExtensionManifest::default(),
    );
    assert!(
        top.iter()
            .any(|item| item.label == "evolve" && item.kind == CompletionKind::Snippet),
        "top-level completions must include evolve snippet"
    );
}

#[test]
fn evolve_modifier_brackets_suggest_evolve_modifiers_only() {
    let expected = ["dt", "from", "to", "duration", "sample_rate"];
    for (source, needle) in [
        ("evolve [", "evolve ["),
        ("evolve [dt: 1/120, ", "dt: 1/120, "),
        ("evolve [dt: 1/120, sa", "dt: 1/120, sa"),
        ("evolve [d", "evolve [d"),
    ] {
        let items = complete_space(source, needle);
        for key in expected {
            let item = items
                .iter()
                .find(|i| i.label == key && i.kind == CompletionKind::Parameter)
                .unwrap_or_else(|| panic!("missing evolve modifier `{key}` for `{source}`"));
            assert_eq!(item.insert_text.as_deref(), Some(format!("{key}: ").as_str()));
            assert!(
                item.documentation.as_deref().is_some_and(|doc| !doc.is_empty()),
                "evolve modifier `{key}` should have documentation"
            );
        }
        assert!(
            !items.iter().any(|i| i.label == "yoyo" || i.label == "ease"),
            "evolve modifier list should not suggest property-transition modifiers for `{source}`"
        );
    }

    // Regular transition modifier brackets still suggest standard modifiers.
    let regular = complete_space("#1s\nbox.opacity = 1 [", "[");
    assert!(regular.iter().any(|i| i.label == "ease"));
    assert!(!regular.iter().any(|i| i.label == "sample_rate"));
}

#[test]
fn evolve_body_completions_suggest_state_snippets_and_simulation_inputs() {
    let source = r#"
evolve [dt: 1/120, from: 0s, to: 4s] {
  pub state theta = 0.5
  state omega = 0.0
  omega += -9.8 * sin(prev(theta)) * dt
  theta += omega * dt
}
"#;

    // Right after opening `{` (both with and without modifiers)
    for (snippet_src, needle) in [
        ("evolve {\n  ", "evolve {\n  "),
        ("evolve [dt: 0.01] {\n  ", "{\n  "),
        (source, "  state omega = 0.0\n  "),
        (source, "  omega += "),
    ] {
        let items = complete_space(snippet_src, needle);
        for (label, kind) in [
            ("state", CompletionKind::Snippet),
            ("pub state", CompletionKind::Snippet),
            ("prev", CompletionKind::Callable),
            ("dt", CompletionKind::Label),
            ("elapsed", CompletionKind::Label),
            ("t", CompletionKind::Label),
        ] {
            let item = items
                .iter()
                .find(|i| i.label == label && i.kind == kind)
                .unwrap_or_else(|| panic!("missing `{label}` ({kind:?}) at `{needle}`"));
            assert!(
                item.documentation.as_deref().is_some_and(|doc| !doc.is_empty()),
                "`{label}` in evolve body must have documentation"
            );
        }
    }

    // Private and exported state variables are both suggested inside the evolve body and prev(...).
    let body_items = complete_space(source, "  state omega = 0.0\n  ");
    assert!(body_items.iter().any(|i| i.label == "theta" && i.kind == CompletionKind::Label));
    assert!(body_items.iter().any(|i| i.label == "omega" && i.kind == CompletionKind::Label));

    let prev_args = complete_space(source, "prev(");
    assert!(prev_args.iter().any(|i| i.label == "theta"));
    assert!(prev_args.iter().any(|i| i.label == "omega"));

    // Outside the evolve block, evolve-only items are not offered.
    let outside = complete_space(source, "}\n");
    assert!(!outside.iter().any(|i| i.label == "pub state"));
    assert!(!outside.iter().any(|i| i.label == "elapsed"));
}

#[test]
fn enum_property_completions_are_driven_by_schema_for_all_enum_properties() {
    let source = r#"
#0s
  row: Row, align: 
  note: Callout, place: 
  cut: Boolean, op: 
  stage: Space3D, order:  {
    panel: Plane, mount: 
    cube: Box3D, size:(10,10,10), shade: 
  }
"#;
    for (needle, expected) in [
        ("align: ", &["start", "center", "end"][..]),
        ("place: ", &["auto", "top", "bottom", "left", "right"][..]),
        ("mount: ", &["front", "back", "left", "right", "top", "bottom", "camera"][..]),
        ("shade: ", &["matte", "flat"][..]),
        ("op: ", &["union", "subtract", "intersect"][..]),
    ] {
        let items = complete_space(source, needle);
        let choices = items
            .iter()
            .filter(|item| item.kind == CompletionKind::Value)
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>();
        assert_eq!(choices, expected, "unexpected enum completions after {needle:?}");
    }
}

#[test]
fn namespace_completion_offers_domain_roots_and_strips_prefix_after_double_colon() {
    let symbols = SymbolTable::build_from_ast(&[]);
    let manifest = ExtensionManifest::default();

    // After typing `phys::`, completions strip the `phys::` prefix so insert_text won't duplicate it.
    let src_ns = "let x = phys::";
    let tokens_ns = animatix_syntax::token::tokenize(src_ns);
    let items_ns = completions_at(&symbols, &tokens_ns, src_ns, 0, src_ns.len(), &manifest);
    let damp = items_ns
        .iter()
        .find(|i| i.label == "damp")
        .expect("expected `damp` under `phys::`");
    assert_eq!(damp.insert_text.as_deref(), Some("damp("));
    assert!(items_ns.iter().all(|i| !i.label.starts_with("phys::")));
    assert!(!items_ns.iter().any(|i| i.label == "trapz"));

    // In expression position, domain namespace roots (`phys`, `stats`, `curve`) are offered.
    let src_expr = "let x = ph";
    let tokens_expr = animatix_syntax::token::tokenize(src_expr);
    let items_expr = completions_at(&symbols, &tokens_expr, src_expr, 0, src_expr.len(), &manifest);
    let phys_ns = items_expr
        .iter()
        .find(|i| i.label == "phys")
        .expect("expected `phys` namespace");
    assert_eq!(phys_ns.insert_text.as_deref(), Some("phys::"));
}

#[test]
fn pathological_inputs_never_panic_and_mask_completes_clip() {
    let symbols = SymbolTable::build_from_ast(&[]);
    let manifest = ExtensionManifest::default();

    for source in [
        "}}}",
        "scene A { }} } @clip {",
        "foo.bar.",
        "Mask { @",
        "a: Rect\n#0s\na.",
    ] {
        let tokens = animatix_syntax::token::tokenize(source);
        let _ = completions_at(&symbols, &tokens, source, 0, source.len(), &manifest);
        let last_line = source.lines().count().saturating_sub(1);
        let last_col = source.lines().last().map_or(0, str::len);
        let _ = completions_at(&symbols, &tokens, source, last_line, last_col, &manifest);
    }

    let mask_src = "m: Mask {\n  @\n}\n";
    let mask_tokens = animatix_syntax::token::tokenize(mask_src);
    let items = completions_at(&symbols, &mask_tokens, mask_src, 1, 3, &manifest);
    assert!(
        items.iter().any(|item| item.label == "clip"),
        "expected `@clip` completion inside Mask, got: {:?}",
        items.iter().map(|i| &i.label).collect::<Vec<_>>()
    );
}
