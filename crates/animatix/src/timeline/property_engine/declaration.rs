//! Declaration- and assignment-time property writes: the central
//! [`write_property_field`] dispatch and the typed track writers it uses.

use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::easing::Easing;
use crate::renderer::types::GradientSpec;
use crate::timeline::dispatch::TrackFieldMut;
use crate::timeline::preserve_instant_delayed_value;
use crate::timeline::property_registry::ActorField;
use crate::timeline::property_track::TrackSlotMut;
use crate::timeline::world::TrackFieldsMut;
use crate::timeline::{ActorCaps, EntityId, PropertyTrack, ShapeType, TrackAccessor, World};

use super::plan::write_property_plan_slot_on;
use super::value::{EnumPropertyValue, PropertyValue};

// Write: ActorField + PropertyValue + timing → keyframes

/// Extract the schema default for a typed track and hand the value to its
/// writer.
///
/// Every typed arm of the tier-2 dispatch is the same default match plus the
/// same writer call; the macro keeps that pairing out of each arm. The context
/// is passed explicitly because `macro_rules!` bodies cannot capture locals.
macro_rules! write_typed_field {
    (
        $writer:ident, $field:expr, $variant:ident, $fallback:expr,
        pv = $pv_default:expr, value = $value:expr, start = $start:expr,
        end = $end:expr, easing = $easing:expr,
        duration = $duration:expr, delay = $delay:expr
    ) => {{
        let default = match $pv_default {
            Some(PropertyValue::$variant(value)) => value,
            _ => $fallback,
        };
        $writer($field, $value, $start, $end, $easing, default, $duration, $delay);
    }};
}

/// Resolve the baseline default for a typed track field, honoring capability-dependent
/// schema defaults (`font_size`, `stroke_width`) before falling back to `ActorField::default_value`.
fn default_for_field(field: ActorField, caps: &ActorCaps) -> Option<PropertyValue> {
    match field {
        ActorField::FontSize => crate::timeline::property_registry::lookup_property("font_size")
            .map(|schema| schema.default_value(caps)),
        ActorField::StrokeWidth => {
            crate::timeline::property_registry::lookup_property("stroke_width")
                .map(|schema| schema.default_value(caps))
        },
        _ => field.default_value(),
    }
}

/// Write a parsed property value into a bundle of tier fields, handling
/// keyframe timing (snapshot start, preserve delayed, write end).
///
/// This is the central dispatch for declaration- and assignment-time property
/// writes, so every property gets the same timing and drop behavior.
///
/// The dispatch works in two tiers:
/// 1. Special cases that need custom extraction/conversion (ShapeType, no-ops, group diagnostics)
/// 2. Uniform dispatch via `default_for_field()` + `TrackFieldMut` for standard fields
pub fn write_property_fields(
    fields: &mut TrackFieldsMut<'_>,
    field: ActorField,
    value: PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let has_duration = t_end_ms > t_start_ms;
    let has_delay = t_start_ms > 0 && !has_duration;

    // ── Tier 1: Special cases ──
    if write_special_field(
        fields,
        field,
        &value,
        t_start_ms,
        t_end_ms,
        easing,
        has_duration,
        has_delay,
        diagnostics,
    ) {
        return;
    }

    // A max-width write changes the wrap layout of already-compiled static
    // text. Drop the build-time glyph caches so `evaluate_text_paths` compiles
    // against the new wrap width instead of replaying the old static paths.
    // Animated text (no `static_paths`) keeps its keyframed path track.
    if field == ActorField::TextMaxWidth
        && let Some(text) = fields.text.as_deref_mut()
        && text.static_paths.is_some()
    {
        text.static_paths = None;
        text.hardware_layout = None;
        text.text_paths = None;
    }

    // ── Tier 2: Uniform dispatch via TrackFieldMut ──
    let pv_default = default_for_field(field, &fields.caps);
    if write_tagged_callout_place(
        fields,
        field,
        &value,
        t_start_ms,
        t_end_ms,
        easing,
        has_duration,
        has_delay,
    ) {
        return;
    }

    if write_tagged_plan_slot(fields, field, &value, t_start_ms, t_end_ms, easing) {
        return;
    }

    if let Some(tf) = fields.field_mut(field) {
        write_track_field(
            field,
            tf,
            value,
            t_start_ms,
            t_end_ms,
            easing,
            pv_default,
            has_duration,
            has_delay,
        );
    }
}

/// Tier-1 dispatch: fields that need custom extraction/conversion or are
/// intentional no-ops.
///
/// Returns `true` when the write was handled here (including a deliberate drop)
/// and the caller must not fall through to the uniform tier.
fn write_special_field(
    fields: &mut TrackFieldsMut<'_>,
    field: ActorField,
    value: &PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    has_duration: bool,
    has_delay: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    match field {
        // ShapeType needs U32/Enum -> ShapeType conversion
        ActorField::ShapeType => {
            let st = match value {
                PropertyValue::U32(v) => Some(ShapeType::from(*v)),
                PropertyValue::Enum(name) => ShapeType::from_name(name),
                _ => None,
            };
            if let Some(st) = st {
                // Shape tier may be absent in track-only test helpers.
                let Some(shape) = fields.shape.as_deref_mut() else {
                    tracing::debug!(
                        "shape_type write for '{}' dropped: no shape tier in this field bundle",
                        fields.label
                    );
                    return true;
                };
                write_shape_type(
                    &mut shape.shape_type,
                    st,
                    t_start_ms,
                    t_end_ms,
                    easing,
                    ShapeType::Rect,
                    has_duration,
                    has_delay,
                );
            }
            true
        },
        // No-ops: set via other means, not keyframed directly
        ActorField::PlacementMode
        | ActorField::PositionBinding
        | ActorField::MorphOptions
        | ActorField::VectorPaths
        | ActorField::TextPaths
        | ActorField::ImageData
        | ActorField::SvgPaths => true,
        // Audio source cannot be animated; volume can be animated via the volume fields.
        ActorField::AudioSource => {
            diagnostics.push(Diagnostic::warning(
                DiagnosticCode::UnimplementedProperty,
                DiagnosticPhase::Build,
                format!(
                    "`{}.source` cannot be animated yet: audio `source` is snapshotted \
                     from the declaration, so this write is dropped. Set `source: …` on the Audio \
                     declaration instead.",
                    fields.label
                ),
            ));
            true
        },
        // Group fields: produce a diagnostic
        ActorField::PositionBindingGroup
        | ActorField::VectorShapeGroup
        | ActorField::PlotDomainGroup
        | ActorField::ContainerLayoutGroup => {
            let field_name = match field {
                ActorField::PositionBindingGroup => "position",
                ActorField::VectorShapeGroup => "shape",
                ActorField::PlotDomainGroup => "plot domain",
                ActorField::ContainerLayoutGroup => "layout",
                _ => unreachable!(),
            };
            diagnostics.push(Diagnostic::warning(
                DiagnosticCode::InvalidModifierValue,
                DiagnosticPhase::Build,
                format!(
                    "Cannot set '{}' directly; use its individual properties instead.",
                    field_name
                ),
            ));
            true
        },
        _ => false, // Fall through to tier 2
    }
}

/// Write the tagged `callout_place` property to its typed geometry track.
///
/// Returns `true` when `field` names the tagged `callout_place` property, even
/// when the write is dropped.
fn write_tagged_callout_place(
    fields: &mut TrackFieldsMut<'_>,
    field: ActorField,
    value: &PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    has_duration: bool,
    has_delay: bool,
) -> bool {
    if field != ActorField::Tagged("callout_place") {
        return false;
    }
    // Geometry tier may be absent in track-only test helpers.
    let Some(geometry) = fields.geometry.as_deref_mut() else {
        tracing::debug!(
            "callout_place write for '{}' dropped: no geometry tier in this field bundle",
            fields.label
        );
        return true;
    };
    let Some(place) = (match value {
        PropertyValue::Enum(choice) => {
            crate::timeline::animation_track::CalloutPlace::from_str(choice)
        },
        _ => None,
    }) else {
        tracing::warn!(
            "callout_place write for '{}' dropped: expected a placement name, got {value:?}",
            fields.label
        );
        return true;
    };
    let callout_track = &mut geometry.extras_mut().callout_place;
    if has_duration {
        callout_track
            .ensure(crate::timeline::animation_track::CalloutPlace::Right)
            .seed_keyframe(t_start_ms);
    } else if has_delay {
        preserve_instant_delayed_value(callout_track, t_start_ms);
    }
    callout_track
        .ensure(crate::timeline::animation_track::CalloutPlace::Right)
        .add_keyframe(t_end_ms, place, easing);
    // Typed track is canonical; tagged is a legacy read-only fallback.
    true
}

/// Route a tagged property through the actor plan.
///
/// Returns `true` when the plan accepted the write; `callout_place` stays on
/// its typed track and returns `false`.
fn write_tagged_plan_slot(
    fields: &mut TrackFieldsMut<'_>,
    field: ActorField,
    value: &PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
) -> bool {
    // Route tagged properties through the actor plan.
    if let ActorField::Tagged(name) = field
        && name != "callout_place"
        && let Some(id) = crate::timeline::property_registry::plan_slot_id_for_tagged(name)
        && let Some(plan) = fields.property_plan.as_mut()
    {
        let kind = plan
            .get(id)
            .map(|slot| slot.kind)
            .or_else(|| {
                crate::timeline::property_registry::property_schema_by_id(id).map(|schema| {
                    crate::timeline::plan::property_kind_from_value_type(schema.value_type)
                })
            })
            .unwrap_or(crate::timeline::PropertyKind::Generic);
        // A first lift interpolates from the receiving plane even when its
        // declaration omitted elevation. Allocate this seed only on first use.
        if name == "elevation" && t_end_ms > 0 {
            let slot = plan.ensure_slot(id, kind);
            if slot.track.sample(0).is_none() {
                slot.track.add_keyframe(0, PropertyValue::F32(0.));
            }
        }
        if write_property_plan_slot_on(plan, id, kind, value.clone(), t_start_ms, t_end_ms, easing)
        {
            return true;
        }
    }
    false
}

/// Tier-2 dispatch: write `value` into the track selected by `tf`, using the
/// schema default (`pv_default`) when the typed payload does not match.
fn write_blend_mode_field(
    slot: &mut TrackSlotMut<'_, crate::timeline::animation_track::BlendMode>,
    pv_default: Option<PropertyValue>,
    value: PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    has_duration: bool,
    has_delay: bool,
) {
    use crate::timeline::animation_track::BlendMode;
    let default = match pv_default {
        Some(PropertyValue::String(ref d) | PropertyValue::Enum(ref d)) => {
            BlendMode::from_str_name(d).unwrap_or(BlendMode::Normal)
        },
        _ => BlendMode::Normal,
    };
    if let PropertyValue::String(ref name) | PropertyValue::Enum(ref name) = value {
        let mode = BlendMode::from_str_name(name).unwrap_or_else(|| {
            tracing::warn!(
                "unknown blend mode '{name}' (expected a CSS mix-mode name); treating as normal"
            );
            BlendMode::Normal
        });
        write_track_slot(
            slot,
            mode,
            t_start_ms,
            t_end_ms,
            easing,
            default,
            has_duration,
            has_delay,
        );
    }
}

fn write_track_field(
    field: ActorField,
    tf: TrackFieldMut<'_>,
    value: PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    pv_default: Option<PropertyValue>,
    has_duration: bool,
    has_delay: bool,
) {
    match tf {
        TrackFieldMut::F32(mut f) => write_typed_field!(
            write_f32_into,
            &mut f,
            F32,
            0.0,
            pv = pv_default,
            value = value,
            start = t_start_ms,
            end = t_end_ms,
            easing = easing,
            duration = has_duration,
            delay = has_delay
        ),
        TrackFieldMut::Vec2(mut f) => write_typed_field!(
            write_vec2_into,
            &mut f,
            Vec2,
            [0.0, 0.0],
            pv = pv_default,
            value = value,
            start = t_start_ms,
            end = t_end_ms,
            easing = easing,
            duration = has_duration,
            delay = has_delay
        ),
        TrackFieldMut::Vec4(mut f) => write_typed_field!(
            write_vec4_into,
            &mut f,
            Vec4,
            [1.0, 1.0, 1.0, 1.0],
            pv = pv_default,
            value = value,
            start = t_start_ms,
            end = t_end_ms,
            easing = easing,
            duration = has_duration,
            delay = has_delay
        ),
        TrackFieldMut::Transform(mut f) => write_typed_field!(
            write_transform_into,
            &mut f,
            Transform,
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            pv = pv_default,
            value = value,
            start = t_start_ms,
            end = t_end_ms,
            easing = easing,
            duration = has_duration,
            delay = has_delay
        ),
        TrackFieldMut::String(mut f) => {
            let default = match pv_default {
                Some(PropertyValue::String(value) | PropertyValue::Enum(value)) => value,
                _ => String::new(),
            };
            write_string_into(
                &mut f,
                value,
                t_start_ms,
                t_end_ms,
                easing,
                default,
                has_duration,
                has_delay,
            );
        },
        TrackFieldMut::BlendMode(mut f) => write_blend_mode_field(
            &mut f,
            pv_default,
            value,
            t_start_ms,
            t_end_ms,
            easing,
            has_duration,
            has_delay,
        ),
        TrackFieldMut::U32(mut f) => {
            let default = match pv_default {
                Some(PropertyValue::U32(d)) => d,
                _ => 0,
            };
            // U32 tracks accept F32 keyframes (clamping negatives) as well as
            // enum-backed wire codes for `line_cap` and `line_join`.
            let value = match value {
                PropertyValue::F32(v) => Some(v.max(0.0) as u32),
                PropertyValue::U32(v) => Some(v),
                PropertyValue::Enum(s) | PropertyValue::String(s) => match field {
                    ActorField::LineCap => animatix_core::property::parse_line_cap(&s),
                    ActorField::LineJoin => animatix_core::property::parse_line_join(&s),
                    _ => None,
                },
                _ => None,
            };
            if let Some(value) = value {
                write_track_slot(
                    &mut f,
                    value,
                    t_start_ms,
                    t_end_ms,
                    easing,
                    default,
                    has_duration,
                    has_delay,
                );
            }
        },
        TrackFieldMut::PointList(mut f) => write_typed_field!(
            write_point_list_into,
            &mut f,
            PointList,
            Vec::new(),
            pv = pv_default,
            value = value,
            start = t_start_ms,
            end = t_end_ms,
            easing = easing,
            duration = has_duration,
            delay = has_delay
        ),
        TrackFieldMut::F32List(mut f) => write_typed_field!(
            write_f32_list_into,
            &mut f,
            F32List,
            Vec::new(),
            pv = pv_default,
            value = value,
            start = t_start_ms,
            end = t_end_ms,
            easing = easing,
            duration = has_duration,
            delay = has_delay
        ),
        TrackFieldMut::Gradient(mut f) => write_typed_field!(
            write_gradient_into,
            &mut f,
            Gradient,
            GradientSpec::default(),
            pv = pv_default,
            value = value,
            start = t_start_ms,
            end = t_end_ms,
            easing = easing,
            duration = has_duration,
            delay = has_delay
        ),
        // Typed `callout_place`; the tagged name is handled above.
        TrackFieldMut::CalloutPlace(mut f) => {
            if let PropertyValue::Enum(choice) = &value
                && let Some(place) =
                    crate::timeline::animation_track::CalloutPlace::from_str(choice)
            {
                write_track_slot(
                    &mut f,
                    place,
                    t_start_ms,
                    t_end_ms,
                    easing,
                    crate::timeline::animation_track::CalloutPlace::Right,
                    has_duration,
                    has_delay,
                );
            }
        },
    }
}
/// Write a parsed property value to the correct track field for `id`,
/// routing through the entity's tier bundle.
pub fn write_property_field(
    world: &mut World,
    id: EntityId,
    field: ActorField,
    value: PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    diagnostics: &mut Vec<Diagnostic>,
) {
    ensure_plan_for_tagged(world, id, &field);
    if let Some(mut fields) = world.fields_mut(id) {
        write_property_fields(&mut fields, field, value, t_start_ms, t_end_ms, easing, diagnostics);
    }
}

/// Allocate the sparse plan slot before building the tier bundle when the write
/// targets a registered tagged property.
pub(crate) fn ensure_plan_for_tagged(world: &mut World, id: EntityId, field: &ActorField) {
    if let ActorField::Tagged(name) = field
        && *name != "callout_place"
        && crate::timeline::property_registry::plan_slot_id_for_tagged(name).is_some()
    {
        world.property_plan_mut(id);
    }
}

// Internal write helpers

/// Write one typed track with the keyframe timing shared by every property
/// writer: snapshot the value at `t_start_ms` when the write spans a duration,
/// fence an instant delayed write, then write the target at `t_end_ms`.
fn write_track_slot<
    T: Clone + crate::timeline::property_track::Interpolate + Default,
    A: TrackAccessor<T> + ?Sized,
>(
    field: &mut A,
    value: T,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    default: T,
    has_duration: bool,
    has_delay: bool,
) {
    let target = field.ensure(default);
    write_track_core(target, value, t_start_ms, t_end_ms, easing, has_duration, has_delay);
}

/// Core body of [`write_track_slot`] over a concrete track, factored off the
/// `TrackAccessor` wrapper so it is not re-monomorphized for inline, boxed and
/// slot-mut storage of the same value type.
fn write_track_core<T: crate::timeline::property_track::Interpolate>(
    target: &mut crate::timeline::property_track::PropertyTrack<T>,
    value: T,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    has_duration: bool,
    has_delay: bool,
) {
    if has_duration {
        target.seed_keyframe(t_start_ms);
    } else if has_delay {
        // The fence helper uses Rust's `T::default()` for a missing track,
        // which is not necessarily this property's semantic default (scale
        // and opacity start at 1, an affine transform starts at identity).
        // `ensure` above left an existing authored track unchanged.
        crate::timeline::position::preserve_instant_delayed_value_in(target, t_start_ms);
    }
    target.add_keyframe(t_end_ms, value, easing);
}

macro_rules! define_write_into {
    ($fn_name:ident, $ty:ty, $variant:ident) => {
        pub(crate) fn $fn_name<A: TrackAccessor<$ty> + ?Sized>(
            field: &mut A,
            value: PropertyValue,
            t_start_ms: u64,
            t_end_ms: u64,
            easing: Easing,
            default: $ty,
            has_duration: bool,
            has_delay: bool,
        ) {
            let PropertyValue::$variant(value) = value else {
                return;
            };
            write_track_slot(
                field,
                value,
                t_start_ms,
                t_end_ms,
                easing,
                default,
                has_duration,
                has_delay,
            );
        }
    };
}

define_write_into!(write_f32_into, f32, F32);
define_write_into!(write_vec2_into, [f32; 2], Vec2);
define_write_into!(write_transform_into, [f32; 6], Transform);
define_write_into!(write_point_list_into, Vec<[f32; 2]>, PointList);
define_write_into!(write_f32_list_into, Vec<f32>, F32List);
define_write_into!(write_gradient_into, GradientSpec, Gradient);

pub(crate) fn write_f32(
    field: &mut Option<PropertyTrack<f32>>,
    value: PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    default: f32,
    has_duration: bool,
    has_delay: bool,
) {
    write_f32_into(field, value, t_start_ms, t_end_ms, easing, default, has_duration, has_delay);
}

pub(crate) fn write_vec2(
    field: &mut Option<PropertyTrack<[f32; 2]>>,
    value: PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    default: [f32; 2],
    has_duration: bool,
    has_delay: bool,
) {
    write_vec2_into(field, value, t_start_ms, t_end_ms, easing, default, has_duration, has_delay);
}

/// Convert a property value to a color, warning and dropping when it is not one.
fn color_value(value: PropertyValue) -> Option<[f32; 4]> {
    match value {
        PropertyValue::Vec4(v) => Some(v),
        PropertyValue::Color(v) => Some(v),
        other => {
            tracing::warn!(
                "write_vec4: expected a color, got {other:?}; the assignment is dropped"
            );
            None
        },
    }
}

pub(crate) fn write_vec4_into<A: TrackAccessor<[f32; 4]> + ?Sized>(
    field: &mut A,
    value: PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    default: [f32; 4],
    has_duration: bool,
    has_delay: bool,
) {
    let Some(value) = color_value(value) else {
        return;
    };
    write_track_slot(field, value, t_start_ms, t_end_ms, easing, default, has_duration, has_delay);
}

pub(crate) fn write_shape_type(
    field: &mut Option<PropertyTrack<ShapeType>>,
    value: ShapeType,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    default: ShapeType,
    has_duration: bool,
    has_delay: bool,
) {
    write_track_slot(field, value, t_start_ms, t_end_ms, easing, default, has_duration, has_delay);
}

pub(crate) fn write_string_into<A: TrackAccessor<String> + ?Sized>(
    field: &mut A,
    value: PropertyValue,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    default: String,
    has_duration: bool,
    has_delay: bool,
) {
    let (PropertyValue::String(value)
    | PropertyValue::Enum(value)
    | PropertyValue::CommandList(value)) = value
    else {
        return;
    };
    write_track_slot(field, value, t_start_ms, t_end_ms, easing, default, has_duration, has_delay);
}
