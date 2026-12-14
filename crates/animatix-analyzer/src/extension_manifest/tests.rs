use animatix_core::callable::{
    CallableDescriptor, CallableParam, CallablePhase, CallableType, DefaultValue,
};
use animatix_syntax::schema::{
    ChildProcessingKind, PrimitiveCapabilities, PrimitiveCategory, PrimitiveDescriptor,
    PrimitiveSpec, PropertyDescriptor, PropertyValueKind, ServiceDescriptor,
};
use animatix_syntax::typing::Type;

use super::*;
use crate::SymbolTable;

fn primitive_descriptor(type_name: &str) -> PrimitiveDescriptor {
    PrimitiveDescriptor {
        type_name: type_name.to_string(),
        display_name: type_name.to_string(),
        category: PrimitiveCategory::Shape,
        icon_id: String::new(),
        advanced: false,
        capabilities: PrimitiveCapabilities::default(),
        child_processing: ChildProcessingKind::Generic,
        properties: Vec::new(),
    }
}

#[test]
fn applies_primitives_properties_callables_and_services_to_symbols() {
    let manifest = ExtensionManifest {
        primitives: vec![primitive_descriptor("Gauge")],
        properties: vec![PropertyDescriptor {
            id: None,
            name: "level".to_string(),
            actor_types: vec!["Gauge".to_string()],
            ty: Type::Num,
            value_kind: PropertyValueKind::F32,
            injectable: false,
            display_name: None,
            group: None,
            help: None,
        }],
        callables: vec![
            CallableDescriptor {
                namespace: "demo".to_string(),
                name: "throb".to_string(),
                params: vec![CallableParam {
                    name: "target".to_string(),
                    ty: CallableType::Actor,
                    default: None,
                    optional: true,
                    variadic: false,
                    help: String::new(),
                }],
                return_type: CallableType::Timeline,
                phase: CallablePhase::Build,
                help: "Demo timeline callable".to_string(),
                category: "Native".to_string(),
            },
            CallableDescriptor {
                namespace: "demo".to_string(),
                name: "double".to_string(),
                params: Vec::new(),
                return_type: CallableType::Num,
                phase: CallablePhase::BuildAndFrame,
                help: String::new(),
                category: String::new(),
            },
        ],
        services: vec![ServiceDescriptor {
            name: "demo.pulse".to_string(),
            type_info: None,
            help: None,
        }],
        effects: Vec::new(),
    };

    let mut table = SymbolTable::default();
    manifest.apply_to(&mut table);
    assert!(table.has_type("Gauge"));
    assert!(table.has_property("Gauge", "level") && table.has_property("Gauge", "at"));
    assert_eq!(table.property_type("Gauge", "level"), Some(&Type::Num));
    assert!(table.has_function("demo::throb"));
    assert!(table.has_function("demo::double"));
    assert!(table.services.contains("demo.pulse"));
}

#[test]
fn merge_preserves_order_and_duplicates() {
    let a = ExtensionManifest {
        primitives: vec![primitive_descriptor("Gauge")],
        ..Default::default()
    };
    let b = ExtensionManifest {
        primitives: vec![primitive_descriptor("Dial")],
        ..Default::default()
    };
    let merged = ExtensionManifest::merge(&[a, b]);
    assert_eq!(merged.primitives.len(), 2);
    assert_eq!(merged.primitives[0].type_name, "Gauge");
    assert_eq!(merged.primitives[1].type_name, "Dial");
}

#[test]
fn from_runtime_strips_property_ids_and_preserves_descriptors() {
    let primitive = PrimitiveSpec {
        type_name: "Pulse".to_string(),
        display_name: "Pulse".to_string(),
        doc: "Pulse animation primitive.".to_string(),
        default_stub: None,
        category: PrimitiveCategory::Shape,
        icon_id: "extension:pulse".to_string(),
        advanced: false,
        capabilities: PrimitiveCapabilities {
            vector_paths: true,
            is_shape: true,
            ..PrimitiveCapabilities::default()
        },
        child_processing: ChildProcessingKind::Backdrop,
    };
    let property = PropertyDescriptor {
        id: Some(animatix_syntax::schema::PropertyId(1_000_000)),
        name: "glow".to_string(),
        actor_types: vec!["Pulse".to_string()],
        ty: Type::Num,
        value_kind: PropertyValueKind::U32,
        injectable: true,
        display_name: Some("Glow".to_string()),
        group: Some("Pulse".to_string()),
        help: Some("Pulse radius glow amount".to_string()),
    };
    let callable = CallableDescriptor {
        namespace: "demo".to_string(),
        name: "throb".to_string(),
        params: vec![CallableParam {
            name: "strength".to_string(),
            ty: CallableType::Num,
            default: Some(DefaultValue::Num(0.5)),
            optional: true,
            variadic: false,
            help: "Target actor".to_string(),
        }],
        return_type: CallableType::Timeline,
        phase: CallablePhase::Build,
        help: "Demo timeline callable".to_string(),
        category: "Native".to_string(),
    };
    let service = ServiceDescriptor {
        name: "demo.pulse".to_string(),
        type_info: Some("usize".to_string()),
        help: None,
    };

    let manifest =
        ExtensionManifest::from_runtime(&[primitive], &[property], &[callable], &[service], &[]);
    assert_eq!(manifest.primitives.len(), 1);
    assert_eq!(manifest.primitives[0].icon_id, "extension:pulse");
    assert_eq!(manifest.primitives[0].child_processing, ChildProcessingKind::Backdrop);
    assert_eq!(manifest.primitives[0].properties, vec!["glow".to_string()]);
    assert!(manifest.primitives[0].capabilities.has_visual_content);
    assert_eq!(manifest.properties.len(), 1);
    assert_eq!(manifest.properties[0].id, None);
    assert_eq!(manifest.properties[0].value_kind, PropertyValueKind::U32);
    assert_eq!(manifest.callables.len(), 1);
    assert_eq!(manifest.services.len(), 1);
}
