use super::rewrite::rewrite_stmt;
use super::{
    ComponentEntry, Expr, HashMap, HashSet, InlineItem, InstanceFnRegistry, MatchPattern, ParamDef,
    Property, Stmt, TargetSegment,
};
use animatix_core::spatial::Domain;
use context::{ComponentScopeMap, ExpansionCtx, MAX_EXPANSION_DEPTH, TypeAliasScopeMap};
use std::sync::Arc;

mod context;
pub(super) use context::expand_function_context;
pub(crate) use context::{
    expand_statements_in_domain, expand_statements_in_domain_with_type_aliases,
};

#[cfg(test)]
pub(super) fn expand_statements(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
) -> crate::module::ExpandedProgram {
    let mut diagnostics = Vec::new();
    let local_aliases: HashMap<String, crate::ast::TypeAnnotation> = statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::TypeAlias {
                name, annotation, ..
            } => Some((name.clone(), annotation.clone())),
            _ => None,
        })
        .collect();
    let ctx = ExpansionCtx::new().with_fallback_type_aliases(local_aliases);
    let output = expand_statements_in_context(statements, components, ctx, &mut diagnostics);
    finish_expansion(output, diagnostics).expect("fixture component expansion")
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn expand_statements_with_component_scopes(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    scopes: Arc<ComponentScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) -> crate::module::ExpandedProgram {
    expand_statements_in_domain(statements, components, scopes, diagnostics, Domain::Canvas)
}

pub(crate) fn expand_statements_with_scopes(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    scopes: Arc<ComponentScopeMap>,
    type_aliases: Arc<TypeAliasScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) -> crate::module::ExpandedProgram {
    expand_statements_in_domain_with_type_aliases(
        statements,
        components,
        scopes,
        type_aliases,
        diagnostics,
        Domain::Canvas,
    )
}

fn expand_statements_in_context(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    mut ctx: ExpansionCtx,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) -> crate::module::ExpandedProgram {
    ctx.seed_anon_counter(statements);
    let mut expanded = crate::module::ExpandedProgram::default();
    for stmt in statements {
        if let Stmt::Scene { name, .. } = stmt {
            let saved_origins = std::mem::take(&mut ctx.component_origins);
            let registry = expanded.scene_methods.entry(name.clone()).or_default();
            expand_stmt_into(stmt, components, &mut expanded.statements, registry, &mut ctx);
            let scene_origins = std::mem::replace(&mut ctx.component_origins, saved_origins);
            expanded
                .scene_component_origins
                .entry(name.clone())
                .or_default()
                .extend(scene_origins);
        } else {
            expand_stmt_into(
                stmt,
                components,
                &mut expanded.statements,
                &mut expanded.instance_methods,
                &mut ctx,
            );
        }
    }
    expanded.component_origins = ctx.component_origins;
    diagnostics.extend(ctx.diagnostics);
    expanded
}

use component::*;
use component_disambiguate::*;
use inline::*;
use slots::*;
use stmt::*;

mod component;
mod component_disambiguate;
mod finish;
mod inline;
mod slots;
mod stmt;
#[cfg(test)]
mod tests;

pub(super) use finish::finish_expansion;
