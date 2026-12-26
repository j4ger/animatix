use std::collections::HashSet;

use super::*;

mod macro_test {
    use super::*;

    declare_property_descriptors! {
        "test_prop" => (Applicable::Everything, F32) @ "geometry",
        "test_color" => (Applicable::AllDrawables, Vec4),
        "test_enum" => (Applicable::Everything, String, Enum(&["alpha", "beta"])) @ "style",
    }

    #[test]
    fn test_declare_property_descriptors_macro() {
        assert_eq!(PROPERTY_DESCRIPTORS.len(), 3);
        assert_eq!(PROPERTY_DESCRIPTORS[0].name, "test_prop");
        assert_eq!(PROPERTY_DESCRIPTORS[0].value_kind, PropertyValueKind::F32);
        assert_eq!(PROPERTY_DESCRIPTORS[0].doc_group, "geometry");
        assert_eq!(PROPERTY_DESCRIPTORS[1].name, "test_color");
        assert_eq!(PROPERTY_DESCRIPTORS[1].value_kind, PropertyValueKind::Vec4);
        assert_eq!(PROPERTY_DESCRIPTORS[1].doc_group, "");
        assert_eq!(PROPERTY_DESCRIPTORS[2].name, "test_enum");
        assert_eq!(
            PROPERTY_DESCRIPTORS[2].authored_type,
            AuthoredTypeHint::Enum(&["alpha", "beta"])
        );
        assert_eq!(PROPERTY_DESCRIPTORS[2].doc_group, "style");
    }
}

#[test]
fn all_descriptor_names_are_unique() {
    let mut seen = HashSet::with_capacity(PROPERTY_DESCRIPTORS.len());
    for desc in PROPERTY_DESCRIPTORS {
        assert!(seen.insert(desc.name), "duplicate property descriptor name `{}`", desc.name);
    }
}

#[test]
fn every_descriptor_has_known_non_empty_doc_group() {
    let known: HashSet<&str> = DOC_GROUPS.iter().copied().collect();
    assert_eq!(known.len(), DOC_GROUPS.len(), "DOC_GROUPS contains duplicate group ids");
    let mut used = HashSet::new();
    for desc in PROPERTY_DESCRIPTORS {
        assert!(
            !desc.doc_group.is_empty(),
            "descriptor `{}` is missing a doc_group",
            desc.name
        );
        assert!(
            known.contains(desc.doc_group),
            "descriptor `{}` references unknown doc_group `{}`",
            desc.name,
            desc.doc_group
        );
        used.insert(desc.doc_group);
    }
    for group in DOC_GROUPS {
        assert!(
            used.contains(group),
            "DOC_GROUPS entry `{group}` has no properties in PROPERTY_DESCRIPTORS"
        );
    }
}

fn assert_key_matches<T>(key: PropKey<T>, expected_kind: PropertyValueKind) {
    let idx = key.id.0 as usize;
    assert!(
        idx < PROPERTY_DESCRIPTORS.len(),
        "PropKey `{}` id {:?} out of bounds",
        key.name,
        key.id
    );
    let desc = &PROPERTY_DESCRIPTORS[idx];
    assert_eq!(
        desc.name, key.name,
        "PropKey `{}` id {:?} points to `{}`",
        key.name, key.id, desc.name
    );
    assert_eq!(
        descriptor_id(key.name),
        Some(key.id),
        "descriptor_id(`{}`) disagrees with PropKey id",
        key.name
    );
    assert_eq!(
        desc.value_kind, expected_kind,
        "PropKey `{}` expected {:?}, descriptor has {:?}",
        key.name, expected_kind, desc.value_kind
    );
}

#[test]
fn typed_keys_match_descriptors_and_value_kinds() {
    use PropertyValueKind as K;

    for key in [
        keys::ELEVATION,
        keys::ROTATE_X,
        keys::ROTATE_Y,
        keys::VALUE,
        keys::BACKDROP_RADIUS,
        keys::BACKDROP_STROKE_WIDTH,
        keys::POP_SCALE,
        keys::TRANSITION_TIME,
        keys::START,
        keys::END,
        keys::SPAN_OPACITY,
        keys::SPAN_PROGRESS,
        keys::UNFOCUSED_OPACITY,
        keys::SPLIT_STAGGER,
        keys::SPLIT_OFFSET_Y,
        keys::CAPTION_ENTER,
        keys::CAPTION_EXIT,
        keys::CAPTION_PAGE_TRANSITION,
        keys::CAPTION_PAUSE,
        keys::CAPTION_OUTLINE_WIDTH,
        keys::SCALE_X,
        keys::SCALE_Y,
        keys::STROKE_START,
        keys::STROKE_END,
        keys::START_ANGLE,
        keys::END_ANGLE,
        keys::INNER_RADIUS,
        keys::FEATHER,
    ] {
        assert_key_matches(key, K::F32);
    }

    for key in [
        keys::DECIMALS,
        keys::MAX_LINES,
        keys::TAB_WIDTH,
        keys::FIRST_LINE,
        keys::FIT_MAX_LINES,
        keys::TICK_COUNT,
    ] {
        assert_key_matches(key, K::U32);
    }

    for key in [
        keys::SOLO,
        keys::BACKDROP,
        keys::ARROW,
        keys::COMMA,
        keys::LINE_NUMBERS,
        keys::SPLIT_MASK,
        keys::TEXT_CURSOR,
    ] {
        assert_key_matches(key, K::Bool);
    }

    for key in [
        keys::BACKDROP_PADDING,
        keys::FOCUS_LINES,
        keys::CAPTION_SHADOW,
    ] {
        assert_key_matches(key, K::Vec2);
    }

    for key in [
        keys::SHADOW,
        keys::SHADOW_COLOR,
        keys::ACTIVE_COLOR,
        keys::INACTIVE_COLOR,
        keys::BACKDROP_COLOR,
        keys::BACKDROP_STROKE,
        keys::CAPTION_OUTLINE,
        keys::CAPTION_SHADOW_COLOR,
        keys::WORD_BACKDROP_COLOR,
        keys::SPAN_COLOR,
    ] {
        assert_key_matches(key, K::Vec4);
    }

    for key in [
        keys::IDLE,
        keys::ROLE,
        keys::ROUTING,
        keys::PREFIX,
        keys::SUFFIX,
        keys::SHARED_ID,
        keys::SHARED_TEXT_TRANSITION,
        keys::CAPTION_MODE,
        keys::MASK_MODE,
        keys::SELECTED_SPAN,
        keys::SPLIT_BY,
        keys::ORIENTATION,
        keys::UNIT,
        keys::TRANSCRIPT,
        keys::TEXT_FILE,
        keys::DIFF_FROM,
        keys::DIFF_FILE,
    ] {
        assert_key_matches(key, K::String);
    }
}
