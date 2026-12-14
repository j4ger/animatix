use crate::effect::uniform_size_for;

use super::*;

/// Declared parameters follow the host layout rule (each offset aligned to
/// its kind: scalars 4, vec2 8, vec4 16; sequential with alignment gaps),
/// so packers can rely on the offsets and the derived uniform size fills a
/// valid buffer.
#[test]
fn declared_param_layout_follows_host_rule() {
    for effect in EFFECTS {
        let mut offset = 0u32;
        for spec in effect.params() {
            let (size, align) = crate::effect::kind_layout(spec.kind);
            offset = offset.next_multiple_of(align);
            assert_eq!(spec.offset, offset, "{}.{} offset", effect.type_name(), spec.name);
            assert_eq!(spec.size, size, "{}.{} size", effect.type_name(), spec.name);
            offset += size;
        }
        assert_eq!(effect.author_uniform_size() % 16, 0);
        // The uniform buffer must cover every declared parameter; effects
        // with hand-padded WGSL structs (ColorGrade's 4×4 matrix) may be
        // larger than the parameter layout.
        assert!(
            effect.author_uniform_size() >= uniform_size_for(effect.params()),
            "{} uniform size under-covers its parameters",
            effect.type_name()
        );
    }
}

#[test]
fn every_effect_is_addressable_by_id_and_type() {
    for declared in EFFECTS {
        let id = crate::effect::EffectId::new(declared.type_name());
        assert_eq!(
            effect(&id).map(|effect| effect.type_name().to_owned()).as_deref(),
            Some(declared.type_name()),
            "{} is not reachable by id",
            declared.type_name()
        );
        assert_eq!(
            effect_for_type(declared.type_name())
                .map(|effect| effect.type_name().to_owned())
                .as_deref(),
            Some(declared.type_name()),
            "{} is not reachable by type name",
            declared.type_name()
        );
    }
}

/// The persisted identity is the authored name, so a serialized stage kind
/// round-trips through serde as a bare string.
#[test]
#[cfg(feature = "serde")]
fn effect_id_serializes_as_the_authored_name() {
    let id = crate::effect::EffectId::new("Blur");
    let json = serde_json::to_string(&id).expect("serialize EffectId");
    assert_eq!(json, "\"Blur\"");
    let round: crate::effect::EffectId = serde_json::from_str(&json).expect("deserialize EffectId");
    assert_eq!(round, id);
}

#[test]
fn built_in_type_names_are_unique() {
    let mut seen = std::collections::HashSet::new();
    for effect in EFFECTS {
        assert!(seen.insert(effect.type_name()), "duplicate type name {}", effect.type_name());
    }
}
