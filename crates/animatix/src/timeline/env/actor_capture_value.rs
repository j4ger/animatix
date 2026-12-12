//! Build-time rebinding of actor handles inside captured values.

use std::collections::HashMap;
use std::sync::Arc;

use crate::timeline::plan_value::ActorRef;

use super::{CapturedEnv, Value};

/// The old snapshot keeps its address live for the lifetime of the memo.
/// Cache unchanged results too: most lexical captures contain no actors.
type ReboundSnapshots = HashMap<*const HashMap<String, Value>, (CapturedEnv, Option<CapturedEnv>)>;

pub(crate) struct ActorCaptureRebinder<F> {
    resolve: F,
    snapshots: ReboundSnapshots,
}

impl<F: Fn(&str) -> Option<ActorRef>> ActorCaptureRebinder<F> {
    pub(crate) fn new(resolve: F) -> Self {
        Self {
            resolve,
            snapshots: HashMap::new(),
        }
    }

    pub(crate) fn captures(&mut self, old: &CapturedEnv) -> Option<CapturedEnv> {
        if old.0.is_empty() {
            return None;
        }
        let key = Arc::as_ptr(&old.0);
        if let Some((_, rebound)) = self.snapshots.get(&key) {
            return rebound.clone();
        }
        let mut rebound = None;
        for (name, value) in old.0.iter() {
            if let Some(updated) = self.value(value) {
                rebound.get_or_insert_with(|| (*old.0).clone()).insert(name.clone(), updated);
            }
        }
        let result = rebound.map(|map| CapturedEnv(Arc::new(map)));
        self.snapshots.insert(key, (old.clone(), result.clone()));
        result
    }

    pub(crate) fn value(&mut self, value: &Value) -> Option<Value> {
        match value {
            Value::ActorRef(actor) => (self.resolve)(actor.label()).map(Value::ActorRef),
            Value::List(items) => {
                let mut rebound = None;
                for (index, item) in items.iter().enumerate() {
                    if let Some(updated) = self.value(item) {
                        rebound.get_or_insert_with(|| items.to_vec())[index] = updated;
                    }
                }
                rebound.map(|items| Value::List(items.into()))
            },
            Value::Object(name, fields) => {
                let mut rebound = None;
                for (key, value) in fields.iter() {
                    if let Some(updated) = self.value(value) {
                        rebound
                            .get_or_insert_with(|| (**fields).clone())
                            .insert(key.clone(), updated);
                    }
                }
                rebound.map(|fields| Value::Object(name.clone(), fields.into()))
            },
            Value::Closure(params, body, captured) => self
                .captures(captured)
                .map(|updated| Value::Closure(params.clone(), body.clone(), updated)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Environment;
    use crate::timeline::modifier_runtime::ir::CompiledExpr;
    use std::cell::Cell;

    #[test]
    fn shared_snapshots_resolve_actors_once_including_missing_bindings() {
        let mut env = Environment::new();
        env.set("actor", Value::ActorRef(ActorRef::caller("dot")));
        for i in 0..8 {
            let body = Box::new(CompiledExpr::LoadEnv("actor".into()));
            let closure = Value::Closure(vec![], body, CapturedEnv::snapshot(&env));
            env.set(&format!("f{i}"), closure);
        }
        let root = CapturedEnv::snapshot(&env);

        for found in [false, true] {
            let calls = Cell::new(0);
            let mut rebinder = ActorCaptureRebinder::new(|label| {
                calls.set(calls.get() + 1);
                found.then(|| ActorRef::caller(label))
            });
            let updated = rebinder.captures(&root);
            assert_eq!(updated.is_some(), found);
            assert_eq!(calls.get(), 9, "one actor lookup per distinct snapshot");
            if let Some(updated) = updated {
                let Value::Closure(_, _, oldest) = &updated.0["f0"] else {
                    panic!()
                };
                let Value::Closure(_, _, newest) = &updated.0["f7"] else {
                    panic!()
                };
                let Value::Closure(_, _, nested) = &newest.0["f0"] else {
                    panic!()
                };
                assert!(Arc::ptr_eq(&oldest.0, &nested.0));
            }
        }
    }
}
