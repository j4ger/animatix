//! The public in-memory extension manifest model.

use std::sync::LazyLock;

use animatix_core::callable::CallableDescriptor;
use animatix_syntax::schema::{
    PrimitiveDescriptor, PropertyDescriptor, PropertySpec, ServiceDescriptor,
};
use animatix_syntax::typing::Type;

use crate::symbol_table::SymbolTable;

static COMMON_PROPERTY_SPECS: LazyLock<Vec<PropertySpec>> = LazyLock::new(|| {
    let all = animatix_syntax::schema::property_specs();
    let common = animatix_syntax::schema::common_property_names();
    all.into_iter().filter(|spec| common.contains(&spec.name)).collect()
});

/// Manifest metadata for a primitive actor type.
pub type ManifestPrimitive = PrimitiveDescriptor;

/// Manifest metadata for a custom actor property.
pub type ManifestProperty = PropertyDescriptor;

/// Collection of analyzer-only extension metadata.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtensionManifest {
    /// Primitive declarations.
    pub primitives: Vec<PrimitiveDescriptor>,
    /// Property declarations.
    pub properties: Vec<PropertyDescriptor>,
    /// Unified callable declarations from extensions.
    pub callables: Vec<CallableDescriptor>,
    /// Service declarations.
    pub services: Vec<ServiceDescriptor>,
    /// Extension-authored post-processing effect declarations.
    pub effects: Vec<ManifestEffect>,
}

/// Manifest metadata for one extension-authored effect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManifestEffect {
    /// Authored type name used in `.amx` (`pix: Pixelate`).
    pub name: String,
    /// Human-readable name for GUI labels and completion detail.
    pub display_name: Option<String>,
    /// Declared parameters.
    pub params: Vec<ManifestEffectParam>,
}

/// One parameter of a manifest-declared effect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManifestEffectParam {
    /// Parameter name as authored.
    pub name: String,
    /// Declared value type string (`"Num"`, `"Bool"`, `"Vec2"`, `"Vec4"`).
    pub ty: String,
}

impl ManifestEffect {
    /// The name used for completion detail lines.
    pub fn display_label(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.name)
    }
}

impl ExtensionManifest {
    /// Merge multiple manifests, preserving declaration order.
    pub fn merge(manifests: &[Self]) -> Self {
        let mut merged = Self::default();
        for manifest in manifests {
            merged.primitives.extend(manifest.primitives.iter().cloned());
            merged.properties.extend(manifest.properties.iter().cloned());
            merged.callables.extend(manifest.callables.iter().cloned());
            merged.services.extend(manifest.services.iter().cloned());
            merged.effects.extend(manifest.effects.iter().cloned());
        }
        merged
    }

    /// Apply this manifest to a symbol table so completions and diagnostics see it.
    pub fn apply_to(&self, table: &mut SymbolTable) {
        for primitive in &self.primitives {
            table.insert_type(primitive.type_name.clone());
        }
        for property in &self.properties {
            for actor_type in &property.actor_types {
                table.insert_property(actor_type.clone(), property.name.clone());
                table.insert_property_type(
                    actor_type.clone(),
                    property.name.clone(),
                    property.ty.clone(),
                );
            }
        }
        // Extension types also accept the shared common properties (at,
        // opacity, size, ...), which the schema registers per built-in actor
        // type. Merge those so the analyzer does not flag them as unknown.
        if !self.primitives.is_empty() {
            for primitive in &self.primitives {
                let actor_type = &primitive.type_name;
                for spec in COMMON_PROPERTY_SPECS.iter() {
                    table.insert_property(actor_type.clone(), spec.name.to_string());
                    table.insert_property_type_if_absent(
                        actor_type.clone(),
                        spec.name.to_string(),
                        spec.ty.clone(),
                    );
                }
            }
        }
        // Extension effects behave like built-in effects for the analyzer:
        // the type is known, the declared parameters (plus the implicit
        // `enabled`) complete and validate.
        for effect in &self.effects {
            table.insert_type(effect.name.clone());
            table.insert_effect_name(effect.name.clone());
            for param in &effect.params {
                table.insert_property(effect.name.clone(), param.name.clone());
                table.insert_property_type(
                    effect.name.clone(),
                    param.name.clone(),
                    Type::parse(&param.ty).unwrap_or(Type::Any),
                );
            }
            table.insert_property(effect.name.clone(), "enabled");
            table.insert_property_type(effect.name.clone(), "enabled", Type::Bool);
        }
        for callable in &self.callables {
            table.insert_function(callable.qualified_name());
            if callable.namespace.is_empty() {
                table.insert_function(callable.name.clone());
            }
        }
        for service in &self.services {
            table.services.insert(service.name.clone());
        }
    }
}
