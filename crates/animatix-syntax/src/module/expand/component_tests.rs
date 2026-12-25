use super::*;
use crate::ast::TargetSegment;

#[test]
fn dotted_instance_prefix_indexes_the_component_root_segment() {
    let index = Expr::Num(3.0);
    let folder = ComponentIndexFolder {
        root: "layout.cards",
        index: &index,
    };
    assert_eq!(
        folder.specialize_target_path(vec![
            TargetSegment::Static("layout".into()),
            TargetSegment::Static("cards".into()),
            TargetSegment::Static("title".into()),
        ]),
        vec![
            TargetSegment::Static("layout".into()),
            TargetSegment::Indexed {
                base: "cards".into(),
                index: Box::new(Expr::Num(3.0)),
            },
            TargetSegment::Static("title".into()),
        ]
    );
}

#[test]
fn group_root_size_normalizes_only_literal_relative_axes() {
    let mut props = vec![Property {
        name: "size".into(),
        value: Expr::Tuple(vec![Expr::Str("50%".into()), Expr::Str("fit".into())]),
        value_span: None,
        trailing_comment: None,
    }];
    normalize_group_root_size(&mut props);
    assert_eq!(
        props[0].value,
        Expr::Tuple(vec![Expr::Ident("fill".into()), Expr::Str("fit".into())]),
    );
    assert_eq!(relative_axis_to_fill(&Expr::Num(120.0)), Expr::Num(120.0));
    assert_eq!(relative_axis_to_fill(&Expr::Ident("auto".into())), Expr::Ident("auto".into()));
}

fn expand_single_component_source(source: &str) -> Vec<Stmt> {
    let (stmts, errors) = crate::parser::parse_source(source);
    assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");
    let stmts = stmts.expect("source parses");
    let mut components = std::collections::HashMap::new();
    for stmt in &stmts {
        if let Stmt::ComponentDef(def, _) = stmt {
            components.insert(
                def.name.clone(),
                ComponentEntry {
                    definition: def.clone(),
                    methods: Default::default(),
                    source_path: std::path::PathBuf::new(),
                },
            );
        }
    }
    expand_statements(&stmts, &components).statements
}

fn collect_child_labels_by_parent(stmts: &[Stmt]) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for stmt in stmts {
        if let Stmt::ActorDecl {
            label, children, ..
        } = stmt
        {
            let mut names = Vec::new();
            for child in children {
                if let InlineItem::Labeled {
                    label: child_label,
                    children: grandchildren,
                    ..
                } = child
                {
                    names.push(child_label.clone());
                    let sub: Vec<String> = grandchildren
                        .iter()
                        .filter_map(|item| match item {
                            InlineItem::Labeled { label, .. } => Some(label.clone()),
                            _ => None,
                        })
                        .collect();
                    if !sub.is_empty() {
                        out.push((child_label.clone(), sub));
                    }
                }
            }
            if !names.is_empty() {
                out.push((label.clone(), names));
            }
        }
    }
    out
}

#[test]
fn sibling_containers_disambiguate_colliding_child_labels_and_refs() {
    let source = r#"
component Ripples() {
rip1_plane: Plane {
    ring: Circle, radius: 16
    dot: Circle, radius: 4, at: ring.center
}
rip2_plane: Plane {
    ring: Circle, radius: 16
    dot: Circle, radius: 4, at: ring.center
}
holder: Group {
    unique_child: Rect, size: (10, 10)
}
}
store: Ripples
"#;
    let expanded = expand_single_component_source(source);
    let pairs = collect_child_labels_by_parent(&expanded);

    let rip1_children = pairs
        .iter()
        .find(|(parent, _)| parent == "store.rip1_plane")
        .map(|(_, c)| c.as_slice())
        .expect("rip1_plane children");
    assert_eq!(rip1_children, &["store.rip1_plane.ring", "store.rip1_plane.dot"]);

    let rip2_children = pairs
        .iter()
        .find(|(parent, _)| parent == "store.rip2_plane")
        .map(|(_, c)| c.as_slice())
        .expect("rip2_plane children");
    assert_eq!(rip2_children, &["store.rip2_plane.ring", "store.rip2_plane.dot"]);

    // Unique nested child keeps flat backward-compatible label.
    let holder_children = pairs
        .iter()
        .find(|(parent, _)| parent == "store.holder")
        .map(|(_, c)| c.as_slice())
        .expect("holder children");
    assert_eq!(holder_children, &["store.unique_child"]);

    // Verify same-container `at: ring.center` references are also disambiguated.
    let store_children = match &expanded[0] {
        Stmt::ActorDecl { children, .. } => children,
        other => panic!("expected root group, got {other:?}"),
    };
    for (plane_label, expected_ref) in [
        ("store.rip1_plane", vec!["store", "rip1_plane", "ring", "center"]),
        ("store.rip2_plane", vec!["store", "rip2_plane", "ring", "center"]),
    ] {
        let dot_at = store_children.iter().find_map(|item| match item {
            InlineItem::Labeled {
                label, children, ..
            } if label == plane_label => children.iter().find_map(|child| match child {
                InlineItem::Labeled { label, props, .. } if label.ends_with(".dot") => {
                    props.iter().find(|p| p.name == "at").map(|p| p.value.clone())
                },
                _ => None,
            }),
            _ => None,
        });
        assert_eq!(
            dot_at,
            Some(Expr::Field(
                Box::new(Expr::Ident(expected_ref[..expected_ref.len() - 1].join("."))),
                expected_ref[expected_ref.len() - 1].to_string(),
            )),
            "unexpected at-ref in {plane_label}"
        );
    }
}

#[test]
fn same_parent_duplicate_declaration_is_not_hidden() {
    let source = r#"
pub component DupSameParent() {
rip1_plane: Group {
    ring: Circle, radius: 16
    ring: Circle, radius: 24
}
}
store: DupSameParent
"#;
    let expanded = expand_single_component_source(source);
    let pairs = collect_child_labels_by_parent(&expanded);
    let rip1_children = pairs
        .iter()
        .find(|(parent, _)| parent == "store.rip1_plane")
        .map(|(_, c)| c.as_slice())
        .expect("rip1_plane children");
    assert_eq!(rip1_children, &["store.ring", "store.ring"]);
}

#[test]
fn anonymous_container_does_not_produce_empty_dot_segment() {
    let source = r#"
component AnonSibling() {
Group: {
    ring: Circle, radius: 12
}
rip2_plane: Plane {
    ring: Circle, radius: 16
}
}
store: AnonSibling
"#;
    let (stmts, errors) = crate::parser::parse_source(source);
    // Fallback: if `Group: { ... }` is not the anonymous container syntax,
    // construct the anonymous container AST node directly to test the pass.
    let stmts = if errors.is_empty() {
        stmts.expect("source parses")
    } else {
        let base = r#"
component AnonSibling() {
holder: Group {
    ring: Circle, radius: 12
}
rip2_plane: Plane {
    ring: Circle, radius: 16
}
}
store: AnonSibling
"#;
        let (mut s, e) = crate::parser::parse_source(base);
        assert!(e.is_empty(), "base parse errors: {e:?}");
        let mut s = s.take().expect("base parses");
        if let Stmt::ComponentDef(def, _) = &mut s[0]
            && let Stmt::ActorDecl {
                is_anonymous,
                label,
                ..
            } = &mut def.body[0]
        {
            *is_anonymous = true;
            label.clear();
        }
        s
    };
    let mut components = std::collections::HashMap::new();
    for stmt in &stmts {
        if let Stmt::ComponentDef(def, _) = stmt {
            components.insert(
                def.name.clone(),
                ComponentEntry {
                    definition: def.clone(),
                    methods: Default::default(),
                    source_path: std::path::PathBuf::new(),
                },
            );
        }
    }
    let expanded = expand_statements(&stmts, &components).statements;
    let store_children = match &expanded[0] {
        Stmt::ActorDecl { children, .. } => children,
        other => panic!("expected root group, got {other:?}"),
    };
    let mut labels = Vec::new();
    for item in store_children {
        match item {
            InlineItem::Anonymous { children, .. } | InlineItem::Labeled { children, .. } => {
                for child in children {
                    if let InlineItem::Labeled { label, .. } = child {
                        labels.push(label.clone());
                    }
                }
            },
            _ => {},
        }
    }
    assert!(labels.contains(&"store.ring".to_string()), "got {labels:?}");
    assert!(labels.contains(&"store.rip2_plane.ring".to_string()), "got {labels:?}");
    assert!(!labels.iter().any(|l| l.contains("..")), "broken dotted label in {labels:?}");
}

#[test]
fn keyframe_assignment_does_not_count_as_duplicate_declaration() {
    let source = r#"
component SingleWithAnim() {
rip1_plane: Group {
    ring: Circle, radius: 16
}
always {
    ring.opacity = 0.5
}
}
store: SingleWithAnim
"#;
    let expanded = expand_single_component_source(source);
    let pairs = collect_child_labels_by_parent(&expanded);
    let rip1_children = pairs
        .iter()
        .find(|(parent, _)| parent == "store.rip1_plane")
        .map(|(_, c)| c.as_slice())
        .expect("rip1_plane children");
    assert_eq!(rip1_children, &["store.ring"]);
}
