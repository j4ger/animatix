use super::*;

pub(super) fn rewrite_properties(
    props: &[Property],
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
    bindings: &HashMap<String, Expr>,
) -> Vec<Property> {
    props
        .iter()
        .map(|prop| Property {
            name: prop.name.clone(),
            value: rewrite_property_value(prop, prefix, root_label, known_labels, bindings),
            value_span: prop.value_span,
            trailing_comment: prop.trailing_comment.clone(),
        })
        .collect()
}

pub(super) fn rewrite_property_value(
    prop: &Property,
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
    bindings: &HashMap<String, Expr>,
) -> Expr {
    // A bare enum choice can have the same spelling as an actor label.
    // Component parameters still substitute before enum resolution.
    if let Expr::Ident(name) = &prop.value
        && !bindings.contains_key(name)
        && animatix_core::property::descriptor(&prop.name).is_some_and(|desc| {
            if let Some(variants) = desc.authored_type.enum_variants() {
                variants.contains(&name.as_str())
            } else if matches!(desc.authored_type, animatix_core::property::AuthoredTypeHint::Role)
            {
                animatix_core::roles::Role::from_name(name).is_some()
            } else {
                false
            }
        })
    {
        return prop.value.clone();
    }
    rewrite_expr(&prop.value, prefix, root_label, known_labels, bindings)
}

pub(super) fn rewrite_expr(
    expr: &Expr,
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
    bindings: &HashMap<String, Expr>,
) -> Expr {
    if let Some(mut members) = self_member_path(expr) {
        if members.first().is_some_and(|member| root_label == Some(member.as_str())) {
            members.remove(0);
        }
        let mut path = split_rewritten_label(prefix);
        path.extend(members);
        return if path.len() == 1 {
            Expr::Ident(path.into_iter().next().unwrap_or_else(|| prefix.to_string()))
        } else {
            Expr::Path(path)
        };
    }

    match expr {
        Expr::Ident(name) => bindings.get(name).cloned().unwrap_or_else(|| {
            Expr::Ident(rewrite_label_ref(name, prefix, root_label, known_labels))
        }),
        Expr::Path(parts) => {
            if let Some(bound) = parts.first().and_then(|part| bindings.get(part)) {
                if parts.len() == 1 {
                    return bound.clone();
                }
                let remaining = &parts[1..];
                return match bound {
                    Expr::Ident(name) => {
                        let mut path = split_rewritten_label(name);
                        path.extend(remaining.iter().cloned());
                        Expr::Path(path)
                    },
                    Expr::Path(path) => {
                        let mut path = path.clone();
                        path.extend(remaining.iter().cloned());
                        Expr::Path(path)
                    },
                    other => remaining
                        .iter()
                        .fold(other.clone(), |acc, seg| Expr::Field(Box::new(acc), seg.clone())),
                };
            }

            if let Some((first, rest)) = parts.split_first() {
                let rewritten_first = rewrite_label_ref(first, prefix, root_label, known_labels);

                // If the path starts with `self` followed by the root label, skip the root label
                let rest = if first == "self" {
                    if let Some((second, remaining)) = rest.split_first()
                        && root_label == Some(second.as_str())
                    {
                        let mut result = split_rewritten_label(&rewritten_first);
                        for seg in remaining {
                            result.push(rewrite_label(seg, prefix, root_label, known_labels));
                        }
                        return Expr::Path(result);
                    }
                    rest
                } else {
                    rest
                };

                let mut rewritten = split_rewritten_label(&rewritten_first);
                for seg in rest {
                    rewritten.push(rewrite_label(seg, prefix, root_label, known_labels));
                }
                Expr::Path(rewritten)
            } else {
                Expr::Path(parts.clone())
            }
        },
        Expr::QualifiedPath(parts) => Expr::QualifiedPath(parts.clone()),
        Expr::Field(receiver, field) => Expr::Field(
            Box::new(rewrite_expr(receiver, prefix, root_label, known_labels, bindings)),
            field.clone(),
        ),
        Expr::Index(target, index) => Expr::Index(
            Box::new(rewrite_expr(target, prefix, root_label, known_labels, bindings)),
            Box::new(rewrite_expr(index, prefix, root_label, known_labels, bindings)),
        ),
        Expr::Tuple(items) => Expr::Tuple(
            items
                .iter()
                .map(|item| rewrite_expr(item, prefix, root_label, known_labels, bindings))
                .collect(),
        ),
        Expr::List(items) => Expr::List(
            items
                .iter()
                .map(|item| rewrite_expr(item, prefix, root_label, known_labels, bindings))
                .collect(),
        ),
        Expr::Binary(lhs, op, rhs) => Expr::Binary(
            Box::new(rewrite_expr(lhs, prefix, root_label, known_labels, bindings)),
            op.clone(),
            Box::new(rewrite_expr(rhs, prefix, root_label, known_labels, bindings)),
        ),
        Expr::Unary(op, value) => Expr::Unary(
            op.clone(),
            Box::new(rewrite_expr(value, prefix, root_label, known_labels, bindings)),
        ),
        Expr::Call(callee, args) => Expr::Call(
            Box::new(rewrite_expr(callee, prefix, root_label, known_labels, bindings)),
            args.iter()
                .map(|arg| crate::ast::CallArgument {
                    name: arg.name.clone(),
                    value: rewrite_expr(&arg.value, prefix, root_label, known_labels, bindings),
                    byte_span: arg.byte_span,
                })
                .collect(),
        ),
        Expr::Closure(params, body) => {
            let mut inner_bindings = bindings.clone();
            let mut inner_labels = known_labels.clone();
            for param in params {
                inner_bindings.remove(param);
                inner_labels.remove(param);
            }
            Expr::Closure(
                params.clone(),
                Box::new(rewrite_expr(body, prefix, root_label, &inner_labels, &inner_bindings)),
            )
        },
        Expr::LetChain(bindings_list, tail) => {
            let mut inner_bindings = bindings.clone();
            let mut inner_labels = known_labels.clone();
            let mut rewritten_bindings = Vec::with_capacity(bindings_list.len());
            for (name, value) in bindings_list {
                let rewritten_value =
                    rewrite_expr(value, prefix, root_label, &inner_labels, &inner_bindings);
                rewritten_bindings.push((name.clone(), rewritten_value));
                inner_bindings.remove(name);
                inner_labels.remove(name);
            }
            Expr::LetChain(
                rewritten_bindings,
                Box::new(rewrite_expr(tail, prefix, root_label, &inner_labels, &inner_bindings)),
            )
        },
        Expr::Conditional(condition, then_expr, else_expr) => Expr::Conditional(
            Box::new(rewrite_expr(condition, prefix, root_label, known_labels, bindings)),
            Box::new(rewrite_expr(then_expr, prefix, root_label, known_labels, bindings)),
            Box::new(rewrite_expr(else_expr, prefix, root_label, known_labels, bindings)),
        ),
        Expr::Construct(name, props) => Expr::Construct(
            name.clone(),
            rewrite_properties(props, prefix, root_label, known_labels, bindings),
        ),
        Expr::Timeline(plan) => {
            Expr::Timeline(rewrite_plan(plan, prefix, root_label, known_labels, bindings))
        },
        Expr::Sequence(plan) => {
            Expr::Sequence(rewrite_plan(plan, prefix, root_label, known_labels, bindings))
        },
        Expr::Stagger { modifiers, plan } => Expr::Stagger {
            modifiers: modifiers
                .iter()
                .map(|modifier| crate::ast::Modifier {
                    name: modifier.name.clone(),
                    value: rewrite_expr(
                        &modifier.value,
                        prefix,
                        root_label,
                        known_labels,
                        bindings,
                    ),
                })
                .collect(),
            plan: rewrite_plan(plan, prefix, root_label, known_labels, bindings),
        },
        Expr::Match(scrutinee, arms) => Expr::Match(
            Box::new(rewrite_expr(scrutinee, prefix, root_label, known_labels, bindings)),
            arms.iter()
                .map(|(pat, arm_expr)| {
                    (
                        pat.clone(),
                        Box::new(rewrite_expr(
                            arm_expr,
                            prefix,
                            root_label,
                            known_labels,
                            bindings,
                        )),
                    )
                })
                .collect(),
        ),
        Expr::Num(value) => Expr::Num(*value),
        Expr::Duration(value) => Expr::Duration(*value),
        Expr::Unit => Expr::Unit,
        Expr::Percent(value) => Expr::Percent(*value),
        Expr::Angle(value) => Expr::Angle(*value),
        Expr::Str(value) => Expr::Str(value.clone()),
        Expr::Color(value) => Expr::Color(*value),
        Expr::Bool(value) => Expr::Bool(*value),
        Expr::Null => Expr::Null,
    }
}

fn self_member_path(expr: &Expr) -> Option<Vec<String>> {
    match expr {
        Expr::Ident(name) if name == "self" => Some(Vec::new()),
        Expr::Path(parts) if parts.first().is_some_and(|part| part == "self") => {
            Some(parts.iter().skip(1).cloned().collect())
        },
        Expr::Field(receiver, field) => {
            let mut members = self_member_path(receiver)?;
            members.push(field.clone());
            Some(members)
        },
        _ => None,
    }
}

fn rewrite_plan(
    plan: &crate::ast::PlanBody,
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
    bindings: &HashMap<String, Expr>,
) -> crate::ast::PlanBody {
    crate::ast::PlanBody {
        statements: plan
            .statements
            .iter()
            .map(|stmt| {
                crate::module::rewrite::rewrite_stmt(
                    stmt,
                    prefix,
                    root_label,
                    known_labels,
                    bindings,
                )
            })
            .collect(),
        instance_methods: plan.instance_methods.clone(),
    }
}

pub(super) fn rewrite_label(
    label: &str,
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
) -> String {
    if root_label == Some(label) {
        prefix.to_string()
    } else if known_labels.contains(label)
        || crate::ast::is_array_member_label(label).is_some_and(|base| known_labels.contains(base))
    {
        format!("{}.{}", prefix, label)
    } else {
        label.to_string()
    }
}

pub(super) fn rewrite_label_ref(
    label: &str,
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
) -> String {
    if label == "scene" {
        label.to_string()
    } else if label == "self" {
        prefix.to_string()
    } else {
        rewrite_label(label, prefix, root_label, known_labels)
    }
}

pub(super) fn rewrite_label_path(
    parts: &[TargetSegment],
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
    bindings: &HashMap<String, Expr>,
) -> Vec<TargetSegment> {
    let Some((first, rest)) = parts.split_first() else {
        return Vec::new();
    };

    // Indexed segments are source-level actor refs (`bar[i]`) and must have
    // their base label namespaced when a component rewrites `bar` -> `deck.bar`.
    let first_str = match first {
        TargetSegment::Static(s) => s.as_str(),
        dynamic => {
            let mut result = vec![rewrite_dynamic_segment(
                dynamic,
                prefix,
                root_label,
                known_labels,
                bindings,
            )];
            for seg in rest {
                result.push(rewrite_tail_segment(seg, prefix, root_label, known_labels, bindings));
            }
            return result;
        },
    };
    let rewritten_first = rewrite_label_ref(first_str, prefix, root_label, known_labels);

    // Only remove an immediate static root segment. Preserve all descendant
    // segments (including runtime indexes) for the shared rewrite loop below.
    let rest = if first_str == "self" {
        match rest.split_first() {
            Some((TargetSegment::Static(second), remaining))
                if root_label == Some(second.as_str()) =>
            {
                remaining
            },
            _ => rest,
        }
    } else {
        rest
    };

    let mut rewritten: Vec<TargetSegment> = split_rewritten_label(&rewritten_first)
        .into_iter()
        .map(TargetSegment::Static)
        .collect();
    for seg in rest {
        rewritten.push(rewrite_tail_segment(seg, prefix, root_label, known_labels, bindings));
    }
    rewritten
}

/// Rewrite the first, dynamic segment of a label path: its base label is
/// namespaced with the same known-label rule as a static first segment.
fn rewrite_dynamic_segment(
    segment: &TargetSegment,
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
    bindings: &HashMap<String, Expr>,
) -> TargetSegment {
    let base = |base: &str| rewrite_label_ref(base, prefix, root_label, known_labels);
    match segment {
        TargetSegment::Static(label) => {
            TargetSegment::Static(rewrite_label_ref(label, prefix, root_label, known_labels))
        },
        TargetSegment::Indexed { base: label, index } => TargetSegment::Indexed {
            base: base(label),
            index: Box::new(rewrite_expr(index, prefix, root_label, known_labels, bindings)),
        },
        TargetSegment::Wildcard { base: label } => TargetSegment::Wildcard { base: base(label) },
        TargetSegment::Slice {
            base: label,
            start,
            end,
        } => TargetSegment::Slice {
            base: base(label),
            start: Box::new(rewrite_expr(start, prefix, root_label, known_labels, bindings)),
            end: Box::new(rewrite_expr(end, prefix, root_label, known_labels, bindings)),
        },
    }
}

/// Rewrite a non-leading path segment (its label is namespaced as a path part,
/// not as a resolvable label reference).
fn rewrite_tail_segment(
    segment: &TargetSegment,
    prefix: &str,
    root_label: Option<&str>,
    known_labels: &HashSet<String>,
    bindings: &HashMap<String, Expr>,
) -> TargetSegment {
    let base = |base: &str| rewrite_path_segment(base, prefix, root_label);
    match segment {
        TargetSegment::Static(label) => TargetSegment::Static(base(label)),
        TargetSegment::Indexed { base: label, index } => TargetSegment::Indexed {
            base: base(label),
            index: Box::new(rewrite_expr(index, prefix, root_label, known_labels, bindings)),
        },
        TargetSegment::Wildcard { base: label } => TargetSegment::Wildcard { base: base(label) },
        TargetSegment::Slice {
            base: label,
            start,
            end,
        } => TargetSegment::Slice {
            base: base(label),
            start: Box::new(rewrite_expr(start, prefix, root_label, known_labels, bindings)),
            end: Box::new(rewrite_expr(end, prefix, root_label, known_labels, bindings)),
        },
    }
}

/// Rewrite a path segment for use inside a label path. Unlike `rewrite_label`,
/// this does not add the prefix to known labels — the prefix is only applied
/// to the first element of the path via `rewrite_label_ref`.
pub(super) fn rewrite_path_segment(seg: &str, prefix: &str, root_label: Option<&str>) -> String {
    if seg == "scene" {
        seg.to_string()
    } else if root_label == Some(seg) {
        prefix.to_string()
    } else {
        seg.to_string()
    }
}

pub(super) fn split_rewritten_label(label: &str) -> Vec<String> {
    label.split('.').map(str::to_string).collect()
}
