//! Build an analyzer manifest from runtime extension descriptors.

use animatix_core::callable::CallableDescriptor;
use animatix_core::caps::ActorCategory;
use animatix_syntax::schema::{
    PrimitiveCategory, PrimitiveDescriptor, PrimitiveSpec, PropertyDescriptor, ServiceDescriptor,
};

use super::manifest::{ExtensionManifest, ManifestEffect};

impl ExtensionManifest {
    /// Build a manifest from runtime descriptors, stripping runtime property ids.
    ///
    /// This is the single-source path for generating analyzer metadata from an
    /// in-process extension context.
    pub fn from_runtime(
        primitives: &[PrimitiveSpec],
        properties: &[PropertyDescriptor],
        callables: &[CallableDescriptor],
        services: &[ServiceDescriptor],
        effects: &[ManifestEffect],
    ) -> Self {
        Self {
            effects: effects.to_vec(),
            primitives: primitives
                .iter()
                .map(|spec| {
                    let declared = properties
                        .iter()
                        .filter(|property| {
                            property.actor_types.iter().any(|ty| ty == &spec.type_name)
                        })
                        .map(|property| property.name.clone())
                        .collect();
                    let mut capabilities = spec.capabilities;
                    capabilities.has_visual_content =
                        capabilities.inferred_has_visual_content(actor_category(spec.category));
                    PrimitiveDescriptor {
                        type_name: spec.type_name.clone(),
                        display_name: spec.display_name.clone(),
                        category: spec.category,
                        icon_id: spec.icon_id.clone(),
                        advanced: spec.advanced,
                        capabilities,
                        child_processing: spec.child_processing,
                        properties: declared,
                    }
                })
                .collect(),
            properties: properties
                .iter()
                .map(|property| PropertyDescriptor {
                    id: None,
                    name: property.name.clone(),
                    actor_types: property.actor_types.clone(),
                    ty: property.ty.clone(),
                    value_kind: property.value_kind,
                    injectable: property.injectable,
                    display_name: property.display_name.clone(),
                    group: property.group.clone(),
                    help: property.help.clone(),
                })
                .collect(),
            callables: callables.to_vec(),
            services: services.to_vec(),
        }
    }
}

fn actor_category(category: PrimitiveCategory) -> ActorCategory {
    match category {
        PrimitiveCategory::Shape => ActorCategory::Shape,
        PrimitiveCategory::Text => ActorCategory::Text,
        PrimitiveCategory::Media => ActorCategory::Media,
        PrimitiveCategory::Plot => ActorCategory::Plot,
        PrimitiveCategory::Container => ActorCategory::Container,
        PrimitiveCategory::Annotation => ActorCategory::Annotation,
    }
}
