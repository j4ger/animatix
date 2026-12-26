use super::*;

/// Map an effect parameter's declared schema to its analysis type.
pub(crate) fn effect_param_type(param: &crate::schema::EffectParamSpecDef) -> Option<typing::Type> {
    use crate::schema::PropertyValueKind as K;
    if let Some(variants) = param.enum_variants {
        let enum_ty = typing::Type::Enum(variants.iter().map(|v| (*v).to_owned()).collect());
        return Some(if param.kind == K::U32 {
            typing::Type::Union(vec![enum_ty, typing::Type::Num])
        } else {
            enum_ty
        });
    }
    match param.kind {
        K::F32 | K::U32 => Some(typing::Type::Num),
        K::Bool => Some(typing::Type::Bool),
        K::Vec2 => Some(typing::Type::Vec2),
        K::Vec4 => Some(typing::Type::Vec4),
        _ => None,
    }
}

/// Build a type-env component signature from parameter declarations.
///
/// Shared by [`SymbolTable::type_env`] (annotations only, `infer_default`
/// returns `None`) and the type checker (annotation first, inferred default
/// second), so the two layers cannot disagree about a component parameter's
/// type.
pub(crate) fn component_signature<'a>(
    params: impl Iterator<Item = (&'a str, Option<&'a TypeAnnotation>, Option<&'a Expr>)>,
    infer_default: &mut dyn FnMut(&Expr) -> Option<typing::Type>,
) -> typing::ComponentSignature {
    let mut signature = typing::ComponentSignature::default();
    for (name, annotation, default) in params {
        if let Some(annotation) = annotation {
            signature
                .params
                .insert(name.to_string(), typing::Type::from_annotation(annotation));
        } else if let Some(default) = default
            && let Some(ty) = infer_default(default)
        {
            signature.params.insert(name.to_string(), ty);
        }
    }
    signature
}

/// Index named declarations using their authored paths, independent of runtime
/// expansion and instance names. Dynamic slot fills are resolved at runtime.
pub(crate) fn declared_actor_members(
    body: &[Stmt],
    is_component: &impl Fn(&str) -> bool,
) -> HashMap<String, typing::Type> {
    struct Index<'a, F> {
        members: HashMap<String, typing::Type>,
        path: Vec<&'a str>,
        is_component: &'a F,
    }
    impl<'a, F: Fn(&str) -> bool> Index<'a, F> {
        fn actor(&mut self, label: &'a str, ty: &str, indexed: bool, children: &'a [InlineItem]) {
            self.path.push(label);
            let ty = if (self.is_component)(ty) {
                typing::Type::Component(ty.into())
            } else {
                typing::Type::Actor(ty.into())
            };
            let ty = if indexed {
                typing::Type::List(Box::new(ty))
            } else {
                ty
            };
            self.members
                .entry(self.path.join("."))
                .and_modify(|existing| {
                    if *existing != ty {
                        *existing = typing::Type::Any;
                    }
                })
                .or_insert(ty);
            self.inline(children);
            self.path.pop();
        }

        fn inline(&mut self, children: &'a [InlineItem]) {
            for item in children {
                match item {
                    InlineItem::Labeled {
                        label,
                        ty,
                        array_index,
                        children,
                        ..
                    } => {
                        self.actor(label, ty, array_index.is_some(), children);
                    },
                    InlineItem::ForLoop { body, .. } => self.inline(body),
                    _ => {},
                }
            }
        }

        fn statements(&mut self, body: &'a [Stmt]) {
            for stmt in body {
                match stmt {
                    Stmt::ActorDecl {
                        label,
                        ty,
                        array_index,
                        children,
                        ..
                    } => {
                        self.actor(label, ty, array_index.is_some(), children);
                    },
                    Stmt::Keyframe { body, .. }
                    | Stmt::RelativeKeyframe { body, .. }
                    | Stmt::RelativeEndKeyframe { body, .. }
                    | Stmt::Scene { body, .. }
                    | Stmt::ForLoop { body, .. }
                    | Stmt::Sequence { body, .. }
                    | Stmt::Stagger { body, .. } => self.statements(body),
                    Stmt::Conditional {
                        then_branch,
                        else_branch,
                        ..
                    } => {
                        self.statements(then_branch);
                        if let Some(branch) = else_branch {
                            self.statements(branch);
                        }
                    },
                    Stmt::Match { arms, .. } => {
                        for (_, branch) in arms {
                            self.statements(branch);
                        }
                    },
                    _ => {},
                }
            }
        }
    }
    let mut index = Index {
        members: HashMap::new(),
        path: Vec::new(),
        is_component,
    };
    index.statements(body);
    index.members
}
