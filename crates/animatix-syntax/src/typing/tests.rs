use super::*;

fn std_env() -> TypeEnv {
    TypeEnv::with_stdlib()
}

#[test]
fn named_colors_are_colors() {
    let env = std_env();
    assert_eq!(infer_expr_type(&Expr::Ident("red".to_string()), &env), Type::Color);
    assert_eq!(infer_expr_type(&Expr::Ident("BLUE".to_string()), &env), Type::Color);
}

#[test]
fn theme_and_scene_paths_have_expected_types() {
    let env = std_env();
    for token in crate::builtins::THEME_COLOR_TOKENS {
        let path = Expr::Path(vec!["theme".to_string(), "color".to_string(), token.to_string()]);
        assert_eq!(infer_expr_type(&path, &env), Type::Color);
    }
    let scene = Expr::Path(vec!["scene".to_string(), "background_color".to_string()]);
    assert_eq!(infer_expr_type(&scene, &env), Type::Color);
    let stats = Expr::Path(vec![
        "scene".to_string(),
        "stats".to_string(),
        "motion".to_string(),
    ]);
    assert_eq!(infer_expr_type(&stats, &env), Type::List(Box::new(Type::Num)));
    let curve_call = Expr::call("curve_at", vec![stats.clone(), Expr::Num(0.5)]);
    assert_eq!(infer_expr_type(&curve_call, &env), Type::Num);
    let smooth_call = Expr::call("curve_smooth", vec![stats, Expr::Num(0.5), Expr::Num(0.7)]);
    assert_eq!(infer_expr_type(&smooth_call, &env), Type::Num);
}

#[test]
fn color_functions_return_colors() {
    let env = std_env();
    for callable in animatix_core::builtins::callable::callables()
        .iter()
        .filter(|callable| callable.return_type == animatix_core::callable::CallableType::Color)
    {
        let call = Expr::call(callable.name.clone(), vec![]);
        assert_eq!(infer_expr_type(&call, &env), Type::Color);
    }
}

#[test]
fn list_infers_common_color_type() {
    let env = std_env();
    let list = Expr::List(vec![
        Expr::Ident("red".to_string()),
        Expr::Ident("blue".to_string()),
    ]);
    assert_eq!(infer_expr_type(&list, &env), Type::List(Box::new(Type::Color)));
}

#[test]
fn list_infers_vec4_for_color_vec4_mix() {
    let env = std_env();
    let list = Expr::List(vec![
        Expr::Ident("red".to_string()),
        Expr::Tuple(vec![
            Expr::Num(0.0),
            Expr::Num(0.0),
            Expr::Num(0.0),
            Expr::Num(1.0),
        ]),
    ]);
    assert_eq!(infer_expr_type(&list, &env), Type::List(Box::new(Type::Vec4)));
}

#[test]
fn let_bindings_shadow_literal_names() {
    let mut env = std_env();
    env.bind("red", Type::Num);
    assert_eq!(infer_expr_type(&Expr::Ident("red".to_string()), &env), Type::Num);
}

#[test]
fn namespace_paths_resolve() {
    let mut env = std_env();
    env.register_namespace_value("theme", "accent", Type::Color);
    let path = Expr::Path(vec!["theme".to_string(), "accent".to_string()]);
    assert_eq!(infer_expr_type(&path, &env), Type::Color);
}

#[test]
fn nested_namespace_paths_resolve() {
    let mut env = std_env();
    let mut nested = HashMap::new();
    nested.insert("accent".to_string(), NamespaceType::Value(Type::Color));
    env.register_namespace("project", NamespaceType::Namespace(nested));
    let path = Expr::Path(vec!["project".to_string(), "accent".to_string()]);
    assert_eq!(infer_expr_type(&path, &env), Type::Color);
}

#[test]
fn actor_property_paths_infer() {
    let mut env = std_env();
    env.declare_actor("box", "Rect");
    let path = Expr::Path(vec!["box".to_string(), "color".to_string()]);
    assert_eq!(infer_expr_type(&path, &env), Type::Color);
}

#[test]
fn property_type_is_resolved_per_actor_type() {
    // The table is per `(actor_type, property)`: a property that exists on
    // some other actor is not a property of this one.
    assert_eq!(property_type("Rect", "transform"), Some(transform_type()));
    assert_eq!(property_type("Rect", "color"), Some(Type::Color));
    assert_eq!(property_type("Code", "code"), Some(Type::Str));
    assert_eq!(property_type("Rect", "code"), None);
    assert_eq!(property_type("Rect", "standoff"), None);
    assert_eq!(property_type("Rect", "url"), None);
    assert_eq!(property_type("Rect", "label"), None);
    // `fill`/`content` were removed from the descriptor table; they must not
    // resolve through a leftover name-only fallback.
    assert_eq!(property_type("Rect", "fill"), None);
    assert_eq!(property_type("Text", "content"), None);
}

#[test]
fn list_common_type_is_subtype_compatible() {
    assert!(is_subtype(&Type::Color, &Type::Vec4));
    assert!(is_subtype(
        &Type::List(Box::new(Type::Color)),
        &Type::List(Box::new(Type::Vec4))
    ));
}

#[test]
fn aliases_resolve_when_declared_later() {
    let mut env = TypeEnv::with_stdlib();
    env.register_alias("Metric", &TypeAnnotation::Alias("Inner".to_string()));
    env.register_alias(
        "Inner",
        &TypeAnnotation::Union(vec![TypeAnnotation::Bool, TypeAnnotation::Str]),
    );
    assert_eq!(
        env.resolve_annotation(&TypeAnnotation::Alias("Metric".to_string())),
        Type::Union(vec![Type::Bool, Type::Str])
    );
    assert!(env.unresolved_alias(&TypeAnnotation::Alias("Metric".to_string())).is_none());
}

#[test]
fn unresolved_alias_is_reported_instead_of_silently_accepted() {
    let env = TypeEnv::with_stdlib();
    assert_eq!(
        env.unresolved_alias(&TypeAnnotation::Alias("Missing".to_string())),
        Some("Missing".to_string())
    );
    assert_eq!(env.resolve_annotation(&TypeAnnotation::Alias("Missing".to_string())), Type::Any);
}

#[test]
fn alias_cycles_are_reported() {
    let mut env = TypeEnv::with_stdlib();
    env.register_alias("A", &TypeAnnotation::Alias("B".to_string()));
    env.register_alias("B", &TypeAnnotation::Alias("A".to_string()));
    assert_eq!(
        env.unresolved_alias(&TypeAnnotation::Alias("A".to_string())),
        Some("A".to_string())
    );
}

#[test]
fn rich_annotations_roundtrip_without_any_degradation() {
    let tuple = TypeAnnotation::Tuple(vec![TypeAnnotation::Str, TypeAnnotation::Num]);
    let function = TypeAnnotation::Function {
        params: vec![TypeAnnotation::Num, TypeAnnotation::Num],
        ret: Box::new(TypeAnnotation::Bool),
    };
    for annotation in [
        TypeAnnotation::Vec3,
        tuple,
        function,
        TypeAnnotation::Scene,
        TypeAnnotation::List(Box::new(TypeAnnotation::Tuple(vec![TypeAnnotation::Num]))),
        TypeAnnotation::Enum(vec!["left".to_string(), "right".to_string(), "top".to_string()]),
    ] {
        assert_eq!(Type::from_annotation(&annotation).to_annotation(), annotation);
    }
}

#[test]
fn rich_annotations_are_subtype_compatible() {
    assert!(is_subtype(
        &Type::Tuple(vec![Type::Str, Type::Num]),
        &Type::Tuple(vec![Type::Str, Type::Num])
    ));
    assert!(!is_subtype(
        &Type::Tuple(vec![Type::Num, Type::Str]),
        &Type::Tuple(vec![Type::Str, Type::Num])
    ));
    let function = Type::Function {
        params: vec![Type::Any],
        ret: Box::new(Type::Num),
    };
    assert!(is_subtype(
        &function,
        &Type::Function {
            params: vec![Type::Num],
            ret: Box::new(Type::Num),
        }
    ));
    assert!(!is_subtype(
        &Type::Function {
            params: vec![Type::Num],
            ret: Box::new(Type::Num),
        },
        &function
    ));
}

#[test]
fn nested_rich_annotations_resolve_aliases() {
    let mut env = TypeEnv::with_stdlib();
    env.register_alias(
        "Pair",
        &TypeAnnotation::Tuple(vec![TypeAnnotation::Str, TypeAnnotation::Num]),
    );
    assert!(env.unresolved_alias(&TypeAnnotation::Alias("Pair".to_string())).is_none());
    env.register_alias(
        "BrokenPair",
        &TypeAnnotation::Tuple(vec![
            TypeAnnotation::Str,
            TypeAnnotation::Alias("Missing".to_string()),
        ]),
    );
    assert_eq!(
        env.unresolved_alias(&TypeAnnotation::Alias("BrokenPair".to_string())),
        Some("Missing".to_string())
    );
    env.register_alias(
        "BrokenFn",
        &TypeAnnotation::Function {
            params: vec![TypeAnnotation::Alias("Missing".to_string())],
            ret: Box::new(TypeAnnotation::Num),
        },
    );
    assert_eq!(
        env.unresolved_alias(&TypeAnnotation::Alias("BrokenFn".to_string())),
        Some("Missing".to_string())
    );
}

#[test]
fn closure_and_call_return_types_infer() {
    let env = std_env();
    let closure = Expr::Closure(vec!["x".to_string()], Box::new(Expr::Num(1.0)));
    let function_ty = Type::Function {
        params: vec![Type::Any],
        ret: Box::new(Type::Num),
    };
    assert_eq!(infer_expr_type(&closure, &env), function_ty);

    let mut env = std_env();
    env.bind("f", function_ty);
    assert_eq!(infer_expr_type(&Expr::call("f", vec![]), &env), Type::Num);
}

#[test]
fn sequence_call_results_follow_their_inputs_and_callbacks() {
    let mut env = std_env();
    let numeric_list = Type::List(Box::new(Type::Num));
    let string_list = Type::List(Box::new(Type::Str));
    env.bind("numbers", numeric_list.clone());
    env.bind("labels", string_list.clone());
    let identity = Expr::Closure(vec!["item".into()], Box::new(Expr::Ident("item".into())));
    let call = |name, args| infer_expr_type(&Expr::call(name, args), &env);
    assert_eq!(call("tabulate", vec![Expr::Num(4.0), identity.clone()]), numeric_list);
    assert_eq!(call("list_map", vec![Expr::Ident("labels".into()), identity]), string_list);
    assert_eq!(
        call("zip", vec![Expr::Ident("labels".into()), Expr::Ident("numbers".into())]),
        Type::List(Box::new(Type::Tuple(vec![Type::Str, Type::Num])))
    );
    let state =
        Expr::Closure(vec!["state".into(), "item".into()], Box::new(Expr::Ident("state".into())));
    assert_eq!(
        call("scan", vec![Expr::Num(0.0), Expr::Ident("labels".into()), state]),
        numeric_list
    );
    env.register_function(
        "tabulate",
        Type::Function {
            params: Vec::new(),
            ret: Box::new(Type::Str),
        },
    );
    assert_eq!(infer_expr_type(&Expr::call("tabulate", vec![]), &env), Type::Str);
}

#[test]
fn known_properties_are_derived_from_typed_registry() {
    let typed = known_property_types();
    for (ty, properties) in known_properties() {
        for property in properties {
            assert!(
                typed.contains_key(&(ty.clone(), property.clone())),
                "{} is listed for {} but has no expected type",
                property,
                ty
            );
        }
    }
}

#[test]
fn transform_is_known_actor_property() {
    let props = known_properties();
    let rect = props.get("Rect").expect("Rect property list");
    assert!(rect.contains(&"transform".to_string()), "missing transform");

    let typed = known_property_types();
    assert_eq!(
        typed.get(&("Rect".to_string(), "transform".to_string())),
        Some(&transform_type())
    );
}

#[test]
fn transform_shorthand_forms_are_subtypes_of_expected_type() {
    let expected = transform_type();
    for actual in [
        Type::Vec2,
        Type::Vec4,
        Type::Tuple(vec![
            Type::Num,
            Type::Num,
            Type::Num,
            Type::Num,
            Type::Num,
            Type::Num,
        ]),
    ] {
        assert!(is_subtype(&actual, &expected), "unexpected transform mismatch");
    }
}

#[test]
fn math_and_code_share_common_layout_properties() {
    let properties = known_properties();
    for actor in ["Math", "Code"] {
        let props = properties.get(actor).unwrap_or_else(|| panic!("{actor} property list"));
        for property in [
            "position", "anchor", "offset", "scale", "rotation", "opacity", "color",
        ] {
            assert!(props.contains(&property.to_string()), "{actor} missing common {property}");
        }
    }
}

#[test]
fn plot_curve_has_graph_ranges() {
    let properties = known_properties();
    let plot_curve = properties.get("PlotCurve").expect("PlotCurve property list");
    for property in ["x_domain", "y_domain", "func"] {
        assert!(plot_curve.contains(&property.to_string()), "missing {property}");
    }
}

#[test]
fn type_parse_uses_complete_source_annotation_grammar() {
    assert_eq!(Type::parse("Actor"), Some(Type::Actor("Actor".to_string())));
    assert_eq!(Type::parse("Scene"), Some(Type::Scene));
    assert_eq!(
        Type::parse("List<Actor | Scene>"),
        Some(Type::List(Box::new(Type::Union(vec![
            Type::Actor("Actor".to_string()),
            Type::Scene,
        ]))))
    );
    assert_eq!(
        Type::parse("Tuple<Num, Str, Actor>"),
        Some(Type::Tuple(vec![Type::Num, Type::Str, Type::Actor("Actor".to_string()),]))
    );
    assert_eq!(
        Type::parse("Fn(Actor, Num) => Scene"),
        Some(Type::Function {
            params: vec![Type::Actor("Actor".to_string()), Type::Num],
            ret: Box::new(Type::Scene),
        })
    );
    assert_eq!(
        Type::parse("Enum(left, right)"),
        Some(Type::Enum(vec!["left".to_string(), "right".to_string()]))
    );
    assert_eq!(Type::parse("U32"), Some(Type::Num));
    assert_eq!(Type::parse("String"), Some(Type::Str));
    assert_eq!(Type::parse("List<U32>"), Some(Type::List(Box::new(Type::Num))));
    assert_eq!(Type::parse("MissingType"), None);
    assert_eq!(Type::parse("List<MissingType>"), None);
    assert_eq!(Type::parse("Num trailing"), None);
    assert_eq!(Type::parse("Enum()"), None);
}

#[test]
fn unified_theme_paths_infer_color_and_num() {
    let env = std_env();
    for token in crate::builtins::THEME_COLOR_TOKENS {
        let path = Expr::Path(vec![
            "theme".to_string(),
            "color".to_string(),
            (*token).to_string(),
        ]);
        assert_eq!(infer_expr_type(&path, &env), Type::Color, "theme.color.{token}");
    }
    for token in crate::builtins::THEME_SHAPE_TOKENS {
        let path = Expr::Path(vec![
            "theme".to_string(),
            "shape".to_string(),
            (*token).to_string(),
        ]);
        assert_eq!(infer_expr_type(&path, &env), Type::Num, "theme.shape.{token}");
    }
    for token in crate::builtins::THEME_MOTION_TOKENS {
        let path = Expr::Path(vec![
            "theme".to_string(),
            "motion".to_string(),
            (*token).to_string(),
        ]);
        assert_eq!(infer_expr_type(&path, &env), Type::Num, "theme.motion.{token}");
    }
    for token in animatix_core::roles::STYLE_TOKENS {
        let path = Expr::Path(vec!["theme".to_string(), (*token).to_string()]);
        assert_eq!(infer_expr_type(&path, &env), Type::Num, "theme.{token}");
    }
}

#[test]
fn heterogeneous_array_widens_to_union_and_intersects_properties() {
    let mut env = std_env();
    env.declare_array("item", Type::Actor("Rect".to_string()));
    env.declare_array("item", Type::Actor("Text".to_string()));
    // Duplicate variant should not duplicate in the union.
    env.declare_array("item", Type::Actor("Rect".to_string()));

    let arr_ty = env.lookup_ident("item").expect("array declared");
    assert_eq!(
        arr_ty,
        Type::List(Box::new(Type::Union(vec![
            Type::Actor("Rect".to_string()),
            Type::Actor("Text".to_string()),
        ])))
    );

    let elem = Expr::Index(
        Box::new(Expr::Ident("item".to_string())),
        Box::new(Expr::Ident("i".to_string())),
    );
    let elem_ty = infer_expr_type(&elem, &env);
    assert_eq!(
        elem_ty,
        Type::Union(vec![
            Type::Actor("Rect".to_string()),
            Type::Actor("Text".to_string()),
        ])
    );

    // Shared properties resolve through the union intersection.
    assert_eq!(env.lookup_property(&elem_ty, "opacity"), Some(Type::Num));
    assert_eq!(env.lookup_property(&elem_ty, "color"), Some(Type::Color));
    assert_eq!(
        infer_expr_type(&Expr::Field(Box::new(elem.clone()), "opacity".to_string()), &env),
        Type::Num
    );

    // Actor-specific properties not shared across all variants return None.
    assert_eq!(env.lookup_property(&elem_ty, "text"), None);
    assert_eq!(env.lookup_property(&elem_ty, "corner_radius"), None);
}
