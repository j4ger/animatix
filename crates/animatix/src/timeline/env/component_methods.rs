use super::*;

impl Environment {
    /// Install a component-bound function in the current build's callable
    /// resolution scope. The table lives on the environment and is inherited
    /// by lexical function environments; it is not timeline/entity state.
    pub(crate) fn set_component_method(&mut self, label: &str, name: &str, value: Value) {
        Arc::make_mut(&mut self.component_methods)
            .entry(label.to_string())
            .or_default()
            .insert(name.to_string(), value);
        self.mark_mutated();
    }

    /// Snapshot method resolution metadata so a mounted plan can restore the
    /// caller's method scope after lowering.
    pub(crate) fn component_methods_snapshot(
        &self,
    ) -> Arc<HashMap<String, HashMap<String, Value>>> {
        Arc::clone(&self.component_methods)
    }

    /// Mark the lexical component method currently evaluating.
    pub(crate) fn set_active_component_scope(
        &mut self,
        scope: Option<Arc<super::value::ComponentMethodScope>>,
    ) {
        self.active_component_scope = scope;
        self.mark_mutated();
    }

    /// Remove method bindings from the prior preparation/build scope.
    pub(crate) fn clear_component_methods(&mut self) {
        self.component_methods = Arc::new(HashMap::new());
        self.component_method_tables = Arc::new(Vec::new());
        self.mark_mutated();
    }

    /// Restore the caller's component-method table after a plan mount.
    pub(crate) fn restore_component_methods(
        &mut self,
        methods: Arc<HashMap<String, HashMap<String, Value>>>,
    ) {
        self.component_methods = methods;
        self.mark_mutated();
    }

    /// Resolve a component method for an actor label. Indexed labels fall back
    /// to their source root (`cards__2.badge` → `cards.badge`).
    pub(crate) fn component_method(&self, label: &str, name: &str) -> Option<Value> {
        self.component_methods_for_actor(label)
            .and_then(|methods| methods.get(name).cloned())
    }

    fn component_methods_for_actor(&self, label: &str) -> Option<HashMap<String, Value>> {
        self.component_methods
            .get(label)
            .or_else(|| {
                let source_label = label
                    .split('.')
                    .map(|part| crate::ast::is_array_member_label(part).unwrap_or(part))
                    .collect::<Vec<_>>()
                    .join(".");
                self.component_methods.get(&source_label)
            })
            .cloned()
    }

    /// Bind the methods for a newly built entity once, before frame evaluation.
    /// The resulting callable table is immutable and its handle is stored on
    /// the entity in `World`.
    pub(crate) fn bind_component_method_table(
        &mut self,
        label: &str,
        entity_id: crate::timeline::EntityId,
        mount_id: Option<u64>,
    ) -> Option<crate::timeline::world::MethodTableId> {
        let methods = self.component_methods_for_actor(label)?;
        if methods.is_empty() {
            return None;
        }
        let table_index = u32::try_from(self.component_method_tables.len())
            .expect("component method table count exceeds the World handle space");
        let table_id = crate::timeline::world::MethodTableId::new(table_index);
        let actor = mount_id
            .map(|mount_id| crate::timeline::plan_value::ActorRef::mounted(mount_id, label))
            .unwrap_or_else(|| crate::timeline::plan_value::ActorRef::caller(label))
            .with_world_identity(entity_id, Some(table_id));
        let methods =
            crate::timeline::fn_eval::bind_component_method_values(&methods, &actor, self);
        Arc::make_mut(&mut self.component_method_tables).push(Arc::new(methods));
        self.mark_mutated();
        Some(table_id)
    }

    /// Resolve a prebound method from the immutable table carried by an actor
    /// reference. This is the only component-method path used in frames.
    pub(crate) fn component_method_by_table(
        &self,
        table_id: crate::timeline::world::MethodTableId,
        name: &str,
    ) -> Option<Value> {
        self.component_method_tables
            .get(table_id.get() as usize)
            .and_then(|methods| methods.get(name))
            .cloned()
    }

    /// Resolve a method according to evaluation phase. Build-time expansion
    /// can use source labels; frame-time execution requires a World-bound id.
    pub(crate) fn component_method_for_actor(
        &self,
        actor: &crate::timeline::plan_value::ActorRef,
        name: &str,
    ) -> Option<Value> {
        if self.is_frame_phase() {
            actor
                .entity_id()
                .and_then(|_| actor.method_table_id())
                .and_then(|table| self.component_method_by_table(table, name))
        } else {
            self.component_method(actor.label(), name)
        }
    }

    /// Whether an expanded actor label has component method metadata.
    pub(crate) fn has_component_methods(&self, label: &str) -> bool {
        let source_label = label
            .split('.')
            .map(|part| crate::ast::is_array_member_label(part).unwrap_or(part))
            .collect::<Vec<_>>()
            .join(".");
        self.component_methods.contains_key(label)
            || self.component_methods.contains_key(&source_label)
    }

    /// Install a callable and its shared public signature in this environment.
    pub fn register_callable(
        &mut self,
        descriptor: animatix_core::callable::CallableDescriptor,
        call: EnvironmentCallable,
    ) {
        let name = descriptor.name.clone();
        let qualified = descriptor.qualified_name();
        let descriptor = Arc::new(descriptor);
        let table = Arc::make_mut(&mut self.callable_descriptors);
        if descriptor.namespace == "std" || descriptor.namespace.is_empty() {
            table.insert(name.clone(), Arc::clone(&descriptor));
        }
        table.insert(qualified.clone(), Arc::clone(&descriptor));
        if descriptor.namespace == "std" || descriptor.namespace.is_empty() {
            self.set(&name, Value::NativeFn(Arc::clone(&call)));
        }
        if qualified != name {
            self.set(&qualified, Value::NativeFn(call));
        }
    }

    /// Find the callable contract for a qualified or unqualified name.
    pub fn callable_descriptor(
        &self,
        name: &str,
    ) -> Option<&animatix_core::callable::CallableDescriptor> {
        self.callable_descriptors
            .get(name)
            .map(Arc::as_ref)
            .or_else(|| animatix_core::builtins::callable::callable(name))
    }

    /// Copy callable bindings and signatures into a function's isolated local
    /// environment without copying caller variables or actor property values.
    pub(crate) fn inherit_callables_from(&mut self, source: &Environment) {
        if !source.is_frame_phase() {
            self.component_methods = Arc::clone(&source.component_methods);
        }
        self.callable_descriptors = Arc::clone(&source.callable_descriptors);
        self.evaluation_phase = source.evaluation_phase;
        self.spatial_domain = source.spatial_domain;
        self.component_method_tables = Arc::clone(&source.component_method_tables);
        self.actor_ref_base = source.actor_ref_base.clone().or_else(|| source.base.clone());
        self.canvas_defaults = source.canvas_defaults.clone();
        self.active_component_scope = source.active_component_scope.clone();
        let mut callables = Vec::new();
        for (name, value) in &source.overrides {
            if matches!(
                value,
                Value::NativeFn(_) | Value::RegisteredFn { .. } | Value::UserFn { .. }
            ) {
                callables.push((name.clone(), value.clone()));
            }
        }
        for (name, value) in callables {
            self.set_owned(name, value);
        }
    }

    /// Copy only host native functions and their signatures into a clean
    /// module environment, leaving caller variables and user functions out.
    pub(crate) fn inherit_native_callables_from(&mut self, source: &Environment) {
        self.callable_descriptors = Arc::clone(&source.callable_descriptors);
        self.evaluation_phase = source.evaluation_phase;
        self.spatial_domain = source.spatial_domain;
        let callables = source
            .callable_descriptors
            .iter()
            .filter(|(_, descriptor)| descriptor.namespace != "std")
            .filter_map(|(name, _)| match source.get(name) {
                Some(value @ (Value::NativeFn(_) | Value::RegisteredFn { .. })) => {
                    Some((name.clone(), value))
                },
                _ => None, // User functions are seeded from their definition module.
            })
            .collect::<Vec<_>>();
        for (name, value) in callables {
            self.set_owned(name, value);
        }
    }
}
