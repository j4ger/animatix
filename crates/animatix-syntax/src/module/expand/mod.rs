use super::rewrite::rewrite_stmt;
use super::{
    ComponentEntry, Expr, HashMap, HashSet, InlineItem, InstanceFnRegistry, MatchPattern, ParamDef,
    Property, Stmt, TargetSegment,
};
use animatix_core::spatial::Domain;
use context::{ComponentScopeMap, ExpansionCtx, MAX_EXPANSION_DEPTH};
use std::sync::Arc;

mod context;
pub(super) use context::expand_function_context;
pub(crate) use context::expand_statements_in_domain;

#[cfg(test)]
pub(super) fn expand_statements(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
) -> crate::module::ExpandedProgram {
    let mut diagnostics = Vec::new();
    let output =
        expand_statements_in_context(statements, components, ExpansionCtx::new(), &mut diagnostics);
    finish_expansion(output, diagnostics).expect("fixture component expansion")
}

pub(crate) fn expand_statements_with_component_scopes(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    scopes: Arc<ComponentScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) -> crate::module::ExpandedProgram {
    expand_statements_in_domain(statements, components, scopes, diagnostics, Domain::Canvas)
}

fn expand_statements_in_context(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    mut ctx: ExpansionCtx,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) -> crate::module::ExpandedProgram {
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

pub(crate) use component::INSTANCE_FORWARDED_PROPS;
pub(super) use finish::finish_expansion;
