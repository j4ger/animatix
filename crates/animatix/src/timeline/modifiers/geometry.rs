//! Frame-time geometry lookup types and environment variable resolution shared
//! between the modifier runtime and direct AST expression evaluator.

use crate::timeline::{ActorPoint, Environment, EvalError, Value};

pub(crate) type GeometryLookup<'a> = &'a FrameGeometry<'a>;

pub(crate) struct FrameGeometry<'a> {
    pub(crate) timeline: &'a crate::timeline::Timeline,
    time_ms: u64,
    dimensions: crate::timeline::SceneDimensions,
    overrides: crate::timeline::modifiers::FrameOverridesRef<'a>,
}

impl<'a> FrameGeometry<'a> {
    pub(crate) fn new(
        timeline: &'a crate::timeline::Timeline,
        time_ms: u64,
        dimensions: crate::timeline::SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'a>,
    ) -> Self {
        Self {
            timeline,
            time_ms,
            dimensions,
            overrides,
        }
    }

    pub(crate) fn render_frame(&self) -> crate::primitives::RenderFrame<'_> {
        crate::timeline::Timeline::point_query_frame(self.time_ms, self.dimensions, self.overrides)
    }

    pub(crate) fn actor_point(
        &self,
        actor: &crate::timeline::plan_value::ActorRef,
        point: ActorPoint,
    ) -> Option<kurbo::Point> {
        let frame = self.render_frame();
        self.timeline.actor_point(actor.entity_id()?, point, &frame, false)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ModifierGeometry<'a> {
    pub timeline: &'a crate::timeline::Timeline,
    pub time_ms: u64,
    pub dimensions: crate::timeline::SceneDimensions,
}

pub(crate) fn load_env(name: &str, env: &Environment) -> Result<Value, EvalError> {
    if name == crate::timeline::env::FRAME_TIME_IDENT {
        env.frame_time_seconds
            .map(Value::Num)
            .ok_or_else(|| EvalError::UndefinedVariable(name.to_owned()))
    } else if let Some(value) = env.get_path(name) {
        Ok(wrap_registered_callable(name, value, env))
    } else if let Some((root, key)) = name.split_once('.')
        && let Some(Value::FluentResources(messages)) = env.get(root)
    {
        messages.format(key, &[])
    } else if let Some((root, suffix)) = name.split_once('.')
        && let Some(Value::ActorRef(actor)) = env.get_path(root)
    {
        let actor = if env.is_frame_phase() {
            suffix.split('.').try_fold(actor, |actor, field| {
                actor.child_resolved(field).ok_or_else(|| {
                    EvalError::UnsupportedConstruct(format!(
                        "actor member '{field}' was not resolved during build"
                    ))
                })
            })?
        } else {
            suffix.split('.').fold(actor, |actor, field| actor.child(field))
        };
        Ok(Value::ActorRef(actor))
    } else if !env.is_frame_phase() && env.has_component_methods(name) {
        Ok(Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(name)))
    } else if let Some(descriptor) = env.callable_descriptor(name) {
        Ok(Value::RegisteredFn {
            name: descriptor.qualified_name(),
            descriptor: std::sync::Arc::new(descriptor.clone()),
            native: None,
        })
    } else if let Some(easing) = crate::easing::parse_easing_name(name) {
        Ok(Value::Easing(easing))
    } else {
        Err(EvalError::UndefinedVariable(name.to_owned()))
    }
}

fn wrap_registered_callable(name: &str, value: Value, env: &Environment) -> Value {
    let Value::NativeFn(native) = value else {
        return value;
    };
    let Some(descriptor) = env.callable_descriptor(name) else {
        return Value::NativeFn(native);
    };
    Value::RegisteredFn {
        name: descriptor.qualified_name(),
        descriptor: std::sync::Arc::new(descriptor.clone()),
        native: Some(native),
    }
}
