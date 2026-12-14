use std::collections::HashMap;
use std::sync::Arc;

use animatix_syntax::visit::{AstFolder, walk_fold_stmt};

use crate::ast::Stmt;
use crate::timeline::env::{Environment, Value};

pub(super) fn seed_component_methods(
    env: &mut Environment,
    component_scope: Option<&Arc<crate::timeline::env::ComponentMethodScope>>,
    function_context: Option<Arc<crate::module::FunctionContext>>,
) {
    let Some(component_scope) = component_scope else {
        return;
    };
    if let Some(actor) = &component_scope.bound_actor {
        env.set(&component_scope.source_label, Value::ActorRef(actor.clone()));
        env.set(actor.label(), Value::ActorRef(actor.clone()));
    }
    if let Some(table_id) = component_scope
        .bound_actor
        .as_ref()
        .and_then(crate::timeline::plan_value::ActorRef::method_table_id)
    {
        for name in component_scope.methods.keys() {
            if let Some(value) = env.component_method_by_table(table_id, name) {
                env.set(name, value);
            }
        }
        return;
    }
    for (name, template) in component_scope.methods.iter() {
        let value = component_user_function_value(
            name,
            template,
            function_context.clone(),
            Arc::clone(component_scope),
        );
        env.set(name, value.clone());
        env.set_component_method(&component_scope.source_label, name, value);
    }
}

pub(crate) fn component_user_function_value(
    name: &str,
    template: &crate::module::FnTemplate,
    function_context: Option<Arc<crate::module::FunctionContext>>,
    component_scope: Arc<crate::timeline::env::ComponentMethodScope>,
) -> Value {
    Value::UserFn {
        name: name.to_string(),
        params: Arc::new(template.params.clone()),
        return_type: template.return_type.clone(),
        body: Arc::new(template.body.clone()),
        function_context,
        definition_path: Some(template.definition_path.clone()),
        component_scope: Some(component_scope),
    }
}

pub(crate) fn component_method_scope(
    source_label: &str,
    methods: &HashMap<String, crate::module::FnTemplate>,
) -> Arc<crate::timeline::env::ComponentMethodScope> {
    Arc::new(crate::timeline::env::ComponentMethodScope {
        source_label: source_label.to_string(),
        methods: Arc::new(methods.clone()),
        component_captures: Arc::new(
            methods
                .iter()
                .map(|(name, method)| (name.clone(), method.component_captures.clone()))
                .collect(),
        ),
        captured_values: Arc::new(HashMap::new()),
        instance_index: methods.values().find_map(|method| method.instance_index.clone()),
        bound_actor: None,
        bound_index: None,
    })
}

/// Create an immutable method table specialized for one World entity. All
/// methods share one scope Arc so private sibling calls retain lexical access.
pub(crate) fn bind_component_method_values(
    methods: &HashMap<String, Value>,
    actor: &crate::timeline::plan_value::ActorRef,
    caller_env: &Environment,
) -> HashMap<String, Value> {
    let Some(source_scope) = methods.values().find_map(|value| match value {
        Value::UserFn {
            component_scope: Some(scope),
            ..
        } => Some(scope),
        _ => None,
    }) else {
        return methods.clone();
    };

    let mut bound_scope = source_scope.as_ref().clone();
    bound_scope.bound_actor = Some(actor.clone());
    bound_scope.bound_index = component_instance_index(source_scope, actor);
    let captured_values = source_scope
        .component_captures
        .iter()
        .map(|(method, names)| {
            let values = names
                .iter()
                .filter_map(|name| caller_env.get(name).map(|value| (name.clone(), value)))
                .collect();
            (method.clone(), values)
        })
        .collect();
    bound_scope.captured_values = Arc::new(captured_values);
    let bound_scope = Arc::new(bound_scope);

    methods
        .iter()
        .map(|(name, value)| {
            let Value::UserFn {
                name: function_name,
                params,
                return_type,
                body,
                function_context,
                definition_path,
                component_scope: Some(_),
            } = value
            else {
                return (name.clone(), value.clone());
            };
            let specialized_body =
                specialize_component_method_body(body, params, source_scope, actor);
            (
                name.clone(),
                Value::UserFn {
                    name: function_name.clone(),
                    params: Arc::clone(params),
                    return_type: return_type.clone(),
                    body: Arc::new(specialized_body),
                    function_context: function_context.clone(),
                    definition_path: definition_path.clone(),
                    component_scope: Some(Arc::clone(&bound_scope)),
                },
            )
        })
        .collect()
}

/// Bind a component method value to the actor used at its call site.
pub(crate) fn bind_component_method_receiver(
    function: Value,
    actor: &crate::timeline::plan_value::ActorRef,
) -> Value {
    let Value::UserFn {
        name,
        params,
        return_type,
        body,
        function_context,
        definition_path,
        component_scope: Some(scope),
    } = function
    else {
        return function;
    };
    let specialized_body = specialize_component_method_body(&body, &params, &scope, actor);
    let mut bound_scope = scope.as_ref().clone();
    bound_scope.bound_actor = Some(actor.clone());
    bound_scope.bound_index = component_instance_index(&scope, actor);
    Value::UserFn {
        name,
        params,
        return_type,
        body: Arc::new(specialized_body),
        function_context,
        definition_path,
        component_scope: Some(Arc::new(bound_scope)),
    }
}

fn component_instance_index(
    scope: &crate::timeline::env::ComponentMethodScope,
    actor: &crate::timeline::plan_value::ActorRef,
) -> Option<(String, usize)> {
    let crate::ast::Expr::Ident(name) = scope.instance_index.as_ref()? else {
        return None;
    };
    let source = scope.source_label.split('.').collect::<Vec<_>>();
    let concrete = actor.label().split('.').collect::<Vec<_>>();
    source.iter().zip(concrete).rev().find_map(|(source_part, concrete_part)| {
        let (base, index) = concrete_part.rsplit_once("__")?;
        if base != *source_part {
            return None;
        }
        index.parse::<usize>().ok().map(|index| (name.clone(), index))
    })
}

fn specialize_component_method_body(
    body: &[Stmt],
    params: &[crate::ast::ParamDef],
    scope: &crate::timeline::env::ComponentMethodScope,
    actor: &crate::timeline::plan_value::ActorRef,
) -> Vec<Stmt> {
    let params = params.iter().map(|param| param.name.clone()).collect::<Vec<_>>();
    let body = animatix_syntax::module::specialize_instance_property_reads(
        body.to_vec(),
        &scope.source_label,
        actor.label(),
        &params,
    );
    let mut folder = ComponentMethodTargetFolder {
        source: scope.source_label.split('.').map(str::to_owned).collect(),
        target: actor.label().split('.').map(str::to_owned).collect(),
    };
    folder.fold_stmts(body)
}

struct ComponentMethodTargetFolder {
    source: Vec<String>,
    target: Vec<String>,
}

impl AstFolder for ComponentMethodTargetFolder {
    fn fold_stmt(&mut self, statement: Stmt) -> Stmt {
        match statement {
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                value_span,
                span,
            } => Stmt::Assignment {
                target: self.remap_target(target),
                property,
                op,
                value: self.fold_expr(value),
                modifiers: modifiers
                    .into_iter()
                    .map(|modifier| self.fold_modifier(modifier))
                    .collect(),
                easing,
                value_span,
                span,
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                span,
            } => Stmt::ReactiveBinding {
                target: self.remap_target(target),
                property,
                value: self.fold_expr(value),
                value_span,
                span,
            },
            other => walk_fold_stmt(self, other),
        }
    }
}

impl ComponentMethodTargetFolder {
    fn remap_target(
        &self,
        mut target: Vec<crate::ast::TargetSegment>,
    ) -> Vec<crate::ast::TargetSegment> {
        if self.source.len() != self.target.len() || target.len() < self.source.len() {
            return target;
        }
        let matches_source = target
            .iter()
            .take(self.source.len())
            .zip(&self.source)
            .all(|(segment, source)| segment.label_str() == source);
        if matches_source {
            for (index, label) in self.target.iter().enumerate() {
                target[index] = crate::ast::TargetSegment::Static(label.clone());
            }
        }
        target
    }
}
