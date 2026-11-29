//! Engine property schemas join core descriptors with `BINDINGS` by name.
//!
//! Core owns names, applicability, storage kinds and authored type hints;
//! bindings own runtime flags, fields, defaults and read sources. Syntax types
//! derive from the core descriptors. Descriptor row order is the serialized
//! `PropertyId`: append rows, never reorder or remove them.

use super::plot::{
    DEFAULT_AXIS_DOMAIN, DEFAULT_PARAMETER_DOMAIN, DEFAULT_PLOT_MAX_DEPTH, DEFAULT_PLOT_RESOLUTION,
    DEFAULT_PLOT_TOLERANCE,
};
use super::property_engine::PropertyValue;
use PropertyFlags as F;
use ValueType as V;

macro_rules! val {
    (f32 $v:expr) => {
        |_| super::property_engine::PropertyValue::F32($v)
    };
    (u32 $v:expr) => {
        |_| super::property_engine::PropertyValue::U32($v)
    };
    (bool $v:expr) => {
        |_| super::property_engine::PropertyValue::Bool($v)
    };
    (str $v:expr) => {
        |_| super::property_engine::PropertyValue::String($v.to_string())
    };
    (vec2 $x:expr, $y:expr) => {
        |_| super::property_engine::PropertyValue::Vec2([$x, $y])
    };
    (vec4 $r:expr, $g:expr, $b:expr, $a:expr) => {
        |_| super::property_engine::PropertyValue::Vec4([$r, $g, $b, $a])
    };
    (color $r:expr, $g:expr, $b:expr, $a:expr) => {
        |_| super::property_engine::PropertyValue::Color([$r, $g, $b, $a])
    };
    (gradient) => {
        |_| super::property_engine::PropertyValue::Gradient(Default::default())
    };
    (point_list) => {
        |_| super::property_engine::PropertyValue::PointList(Vec::new())
    };
    (f32_list) => {
        |_| super::property_engine::PropertyValue::F32List(Vec::new())
    };
    (commands) => {
        |_| super::property_engine::PropertyValue::CommandList(String::new())
    };
    (transform) => {
        |_| super::property_engine::PropertyValue::Transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
    };
    (enum $v:expr) => {
        |_| super::property_engine::PropertyValue::Enum($v.to_string())
    };
    (caps $c:expr) => {
        $c
    };
}

macro_rules! b {
    ($name:literal, $ty:expr, $flags:expr, Tagged, $val:expr $(, $read:expr)?) => {
        PropertyBinding {
            name: $name,
            value_type: $ty,
            flags: $flags,
            field: ActorField::Tagged($name),
            default_value: $val,
            read_source: b!(@read ActorField::Tagged($name) $(, $read)?),
        }
    };
    ($name:literal, $ty:expr, $flags:expr, Tagged($tagged_name:literal), $val:expr $(, $read:expr)?) => {
        PropertyBinding {
            name: $name,
            value_type: $ty,
            flags: $flags,
            field: ActorField::Tagged($tagged_name),
            default_value: $val,
            read_source: b!(@read ActorField::Tagged($tagged_name) $(, $read)?),
        }
    };
    ($name:literal, $ty:expr, $flags:expr, $field:ident, $val:expr $(, $read:expr)?) => {
        PropertyBinding {
            name: $name,
            value_type: $ty,
            flags: $flags,
            field: ActorField::$field,
            default_value: $val,
            read_source: b!(@read ActorField::$field $(, $read)?),
        }
    };
    (@read $field:expr) => {
        ReadSource::Field($field)
    };
    (@read $field:expr, $read:expr) => {
        $read
    };
}

/// One property's engine-side binding.
///
/// Everything here is engine-only; the shared metadata (name, applicability,
/// finite value kind) comes from the core descriptor table, so adding a
/// property cannot leave the two sides disagreeing about what a property is.
#[derive(Clone, Copy)]
struct PropertyBinding {
    /// Canonical name — the join key with the descriptor table.
    name: &'static str,
    /// Fine-grained plan-slot type (adds shape/placement/anchor kinds).
    value_type: ValueType,
    /// Feature flags.
    flags: PropertyFlags,
    /// Storage field or side-effect handler.
    field: ActorField,
    /// Default when the actor does not declare the property.
    default_value: fn(&super::ActorCaps) -> super::property_engine::PropertyValue,
    /// How the property is read at frame time.
    read_source: ReadSource,
}

/// The composed registry: shared descriptors joined with engine bindings.
///
/// Name-sorted, so the table stays reviewable and the indices returned by
/// [`allowed_property_indices`] keep their order. Composing (rather than
/// re-declaring) is what makes the descriptor table the single source for
/// names and applicability; the join is checked by
/// `every_binding_has_a_descriptor` and `unbound_descriptors_are_pinned`.
pub static PROPERTY_REGISTRY: std::sync::LazyLock<Vec<PropertySchema>> =
    std::sync::LazyLock::new(|| {
        BINDINGS
            .iter()
            .map(|binding| {
                let descriptor =
                    animatix_core::property::descriptor(binding.name).unwrap_or_else(|| {
                        panic!(
                            "property binding `{}` has no descriptor in \
                             animatix_core::property::PROPERTY_DESCRIPTORS",
                            binding.name
                        )
                    });
                PropertySchema {
                    name: binding.name,
                    value_type: binding.value_type,
                    flags: binding.flags,
                    field: binding.field,
                    applicable: descriptor.applicable,
                    default_value: binding.default_value,
                    read_source: binding.read_source,
                }
            })
            .collect()
    });

/// Engine-side bindings for every built-in property, name-sorted.
///
/// A binding carries only what the runtime adds to the shared descriptor in
/// `animatix-core`: the finer [`ValueType`] its plan slot stores, the property
/// flags, the storage field, the default value, and the frame-time read
/// source. Names, applicability, and the finite value kind live in
/// [`animatix_core::property::PROPERTY_DESCRIPTORS`] and are joined in by
/// [`PROPERTY_REGISTRY`]; this is the complete, authoritative binding list.
static BINDINGS: &[PropertyBinding] = &[
    b!(
        "active_color",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 1.0, 0.8, 0.0, 1.0)
    ),
    b!("align", V::String, F::empty(), ContainerLayoutGroup, val!(str "center")),
    b!(
        "anchor",
        V::SceneAnchor,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        PositionBindingGroup,
        val!(str "center"),
        ReadSource::None_
    ),
    b!("arrow", V::Bool, F::ASSIGNABLE_AI, Tagged, val!(bool true)),
    b!("ascent", V::F32, F::ANIMATED.union(F::NO_FRAME_OVERRIDE), Ascent, val!(f32 0.0)),
    b!(
        "at",
        V::Vec2,
        F::SPATIAL_AI,
        PositionBindingGroup,
        val!(vec2 0.0, 0.0),
        ReadSource::Alias(ActorField::Position)
    ),
    b!("backdrop", V::Bool, F::ASSIGNABLE_AI, Tagged, val!(bool false)),
    b!(
        "backdrop_color",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 0.0, 0.0, 0.0, 0.65)
    ),
    b!("backdrop_padding", V::Vec2, F::ASSIGNABLE_AI, Tagged, val!(vec2 16.0, 8.0)),
    b!("backdrop_radius", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 8.0)),
    b!(
        "backdrop_stroke",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 0.0, 0.0, 0.0, 0.0)
    ),
    b!("backdrop_stroke_width", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 1.0)),
    b!(
        "background_color",
        V::Color,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        Color,
        val!(color 0.0, 0.0, 0.0, 1.0),
        ReadSource::None_
    ),
    b!("bar_colors", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "auto")),
    b!("bar_width", V::F32, F::empty(), NoStorage, val!(f32 0.0)),
    b!(
        "baseline",
        V::F32,
        F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
        Baseline,
        val!(f32 0.0)
    ),
    // `blend` and `dash_pattern` are deliberately not INJECTABLE: the frame
    // environment injects every INJECTABLE row of every actor every frame, and a
    // blend name / dash list is written and stamped, never read back. See the note
    // on `fill_gradient`.
    b!(
        "blend",
        V::String,
        F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
        Blend,
        val!(str "normal")
    ),
    b!(
        "bounds",
        V::Vec4,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        Tagged("filter_bounds"),
        val!(vec4 0.0, 0.0, 0.0, 0.0)
    ),
    b!("camera_follow", V::BuildTimeOnly, F::empty(), NoStorage, val!(bool true)),
    b!("caption_enter", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!("caption_exit", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!("caption_mode", V::String, F::ASSIGNABLE_AI, Tagged, val!(str "block")),
    b!(
        "caption_outline",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 0.0, 0.0, 0.0, 1.0)
    ),
    b!("caption_outline_width", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!("caption_page_transition", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!("caption_pause", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!("caption_shadow", V::Vec2, F::ASSIGNABLE_AI, Tagged, |_| PropertyValue::Vec2(
        [0.0; 2]
    )),
    b!(
        "caption_shadow_color",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 0.0, 0.0, 0.0, 0.75)
    ),
    b!(
        "char_progress",
        V::F32,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        CharProgress,
        val!(f32 1.0)
    ),
    b!("clip", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "")),
    b!("code", V::String, F::ANIMATED, TextContent, val!(str "")),
    b!("color", V::Color, F::ASSIGNABLE_AI, Color, val!(color 1.0, 1.0, 1.0, 1.0)),
    b!(
        "cols",
        V::U32,
        F::empty(),
        ContainerLayoutGroup,
        val!(u32 super::layout::DEFAULT_GRID_COLS as u32)
    ),
    b!("comma", V::Bool, F::ASSIGNABLE_AI, Tagged, val!(bool false)),
    b!(
        "commands",
        V::CommandList,
        F::ASSIGNABLE_A
            .union(F::SPATIAL)
            .union(F::PATH_AFFECTING)
            .union(F::NO_FRAME_OVERRIDE),
        Commands,
        val!(commands)
    ),
    b!(
        "contact_shadow",
        V::BuildTimeOnly,
        F::empty(),
        NoStorage,
        val!(str ""),
        ReadSource::None_
    ),
    b!("corner_radius", V::F32, F::PATH_AI, CornerRadius, val!(f32 0.0)),
    b!(
        "crop",
        V::Vec4,
        F::empty(),
        NoStorage,
        val!(vec4 0.0, 0.0, 1.0, 1.0),
        ReadSource::None_
    ),
    b!("dash_offset", V::F32, F::ASSIGNABLE_AI, DashOffset, val!(f32 0.0)),
    b!("dash_pattern", V::F32List, F::ASSIGNABLE_A, DashPattern, val!(f32_list)),
    b!("data", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "auto")),
    b!("decimals", V::U32, F::ASSIGNABLE_AI, Tagged, val!(u32 0)),
    b!("density", V::F32, F::empty(), PlotDomainGroup, val!(f32 16.0)),
    b!(
        "descent",
        V::F32,
        F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
        Descent,
        val!(f32 0.0)
    ),
    b!("diff_file", V::String, F::empty(), Tagged, val!(str "")),
    b!("diff_from", V::String, F::empty(), Tagged, val!(str "")),
    b!("direction", V::String, F::empty(), NoStorage, val!(str "vertical")),
    b!(
        "double_sided",
        V::Bool,
        F::INJECTABLE,
        NoStorage,
        val!(bool true),
        ReadSource::None_
    ),
    b!("elevation", V::F32, F::ASSIGNABLE_AI.union(F::SPATIAL), Tagged, val!(f32 0.0)),
    b!("end", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!(
        "end_behavior",
        V::String,
        F::empty(),
        NoStorage,
        val!(str "hide"),
        ReadSource::None_
    ),
    b!(
        "equation_source",
        V::String,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        Tagged,
        val!(str "")
    ),
    b!("equation_transition", V::F32, F::ASSIGNABLE, Tagged, val!(f32 0.0)),
    b!("fill_gradient", V::Gradient, F::ASSIGNABLE_A, FillGradient, val!(gradient)),
    b!("fill_opacity", V::F32, F::ASSIGNABLE_AI, FillOpacity, val!(f32 1.0)),
    b!("first_line", V::U32, F::empty(), Tagged, val!(u32 1)),
    b!("fit", V::String, F::empty(), NoStorage, val!(str "contain"), ReadSource::None_),
    b!("fit_max_height", V::F32, F::empty(), Tagged, val!(f32 0.0)),
    b!("fit_max_lines", V::U32, F::empty(), Tagged, val!(u32 0)),
    b!("fit_min_size", V::F32, F::empty(), Tagged, val!(f32 0.0)),
    b!("focus_lines", V::Vec2, F::ASSIGNABLE_AI, Tagged, |_| PropertyValue::Vec2(
        [0.0; 2]
    )),
    b!(
        "font_family",
        V::String,
        F::ASSIGNABLE_A,
        FontFamily,
        val!(str crate::renderer::text::DEFAULT_FONT_FAMILY)
    ),
    b!(
        "font_size",
        V::F32,
        F::ASSIGNABLE_A,
        FontSize,
        val!(
            caps | caps | {
                use crate::renderer::text::{TextKind, default_font_size};
                use crate::timeline::actor_caps::TextKind as ActorTextKind;
                if caps.child_processing == animatix_core::caps::ChildProcessingKind::Captions {
                    return PropertyValue::F32(crate::primitives::captions::DEFAULT_FONT_SIZE);
                }
                match caps.text {
                    Some(ActorTextKind::Text) => {
                        PropertyValue::F32(default_font_size(TextKind::Text))
                    },
                    Some(ActorTextKind::Math) => {
                        PropertyValue::F32(default_font_size(TextKind::Math))
                    },
                    Some(ActorTextKind::Typst) => {
                        PropertyValue::F32(default_font_size(TextKind::Typst))
                    },
                    Some(ActorTextKind::Counter) => {
                        PropertyValue::F32(crate::primitives::counter::DEFAULT_FONT_SIZE)
                    },
                    Some(ActorTextKind::Code) | None => {
                        PropertyValue::F32(default_font_size(TextKind::Code))
                    },
                }
            }
        )
    ),
    b!("font_style", V::String, F::ASSIGNABLE_A, FontStyle, val!(str "normal")),
    b!("font_weight", V::F32, F::ASSIGNABLE_A, FontWeight, val!(f32 400.0)),
    b!(
        "fragment_color",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 0.0, 0.0, 0.0, 0.0)
    ),
    b!("fragment_order", V::F32, F::ASSIGNABLE, Tagged, val!(f32 0.0)),
    b!("from", V::Vec2, F::SPATIAL_PATH_AI, LineFrom, |_| ActorField::LineFrom
        .default_value()
        .expect("line start default")),
    b!("func", V::BuildTimeOnly, F::empty(), PlotDomainGroup, val!(str "")),
    b!("gap", V::F32, F::empty(), ContainerLayoutGroup, val!(f32 0.0)),
    b!("gradient_extend", V::String, F::ASSIGNABLE_A, GradientExtend, val!(str "pad")),
    b!("gradient_space", V::String, F::ASSIGNABLE_A, GradientSpace, val!(str "oklab")),
    b!("grid", V::Bool, F::empty(), PlotDomainGroup, val!(bool false)),
    b!("head_size", V::F32, F::PATH_AI, HeadSize, val!(f32 10.0)),
    b!("heading", V::F32, F::empty(), NoStorage, val!(f32 - 90.0), ReadSource::None_),
    b!(
        "height",
        V::F32,
        F::ANIMATED_I
            .union(F::SPATIAL)
            .union(F::PATH_AFFECTING)
            .union(F::NO_FRAME_OVERRIDE),
        Size,
        val!(f32 100.0),
        ReadSource::Component {
            field: ActorField::Size,
            index: 1,
            scale: 2.0
        }
    ),
    b!(
        "highlight_color",
        V::Color,
        F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
        HighlightColor,
        val!(vec4 0.3, 0.5, 1.0, 1.0)
    ),
    b!(
        "highlight_opacity",
        V::F32,
        F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
        HighlightOpacity,
        val!(f32 0.0)
    ),
    b!(
        "highlight_padding",
        V::F32,
        F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
        HighlightPadding,
        val!(f32 4.0)
    ),
    b!(
        "highlight_radius",
        V::F32,
        F::ANIMATED.union(F::NO_FRAME_OVERRIDE),
        HighlightRadius,
        val!(f32 3.0)
    ),
    b!("icon", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "")),
    b!("idle", V::String, F::ASSIGNABLE_AI, Tagged, val!(str "")),
    b!("in_point", V::F32, F::empty(), NoStorage, val!(f32 0.0), ReadSource::None_),
    b!(
        "inactive_color",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 0.6, 0.6, 0.6, 0.8)
    ),
    b!("isolate_opacity", V::Bool, F::empty(), NoStorage, val!(bool false)),
    b!("jitter", V::F32, F::empty(), NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("kind", V::String, F::empty(), PlotDomainGroup, val!(str "cartesian")),
    b!("label", V::String, F::ASSIGNABLE_A, TextContent, val!(str "")),
    b!("label_at", V::Vec2, F::ASSIGNABLE_AI, LabelAt, val!(vec2 0.0, 0.0)),
    b!(
        "label_color",
        V::Color,
        F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
        Tagged("legend_label_color"),
        val!(color 1.0, 1.0, 1.0, 1.0)
    ),
    b!("language", V::String, F::ASSIGNABLE_A, Language, val!(str "")),
    b!("legend", V::Sum(LEGEND_SUM_VARIANTS), F::ASSIGNABLE_A, Tagged, val!(bool true)),
    b!("letter_spacing", V::F32, F::ASSIGNABLE_A, LetterSpacing, val!(f32 0.0)),
    b!("levels", V::Vec2, F::empty(), PlotDomainGroup, val!(vec2 0.0, 1.0)),
    b!("lifetime", V::F32, F::empty(), NoStorage, val!(f32 2.0), ReadSource::None_),
    b!(
        "light_dir",
        V::Vec3,
        F::INJECTABLE,
        NoStorage,
        |_| PropertyValue::Vec3([0.; 3]),
        ReadSource::None_
    ),
    b!("line_cap", V::U32, F::ASSIGNABLE_AI, LineCap, val!(u32 0)),
    b!("line_height", V::F32, F::ASSIGNABLE_A, LineHeight, val!(f32 1.2)),
    b!("line_join", V::U32, F::ASSIGNABLE_AI, LineJoin, val!(u32 0)),
    b!("line_numbers", V::Bool, F::empty(), Tagged, val!(bool false)),
    b!(
        "max_depth",
        V::F32,
        F::empty(),
        PlotDomainGroup,
        val!(f32 DEFAULT_PLOT_MAX_DEPTH as f32)
    ),
    b!(
        "max_height",
        V::F32,
        F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
        MaxHeight,
        val!(f32 f32::INFINITY)
    ),
    b!("max_item_width", V::F32, F::SPATIAL_AI, MaxItemWidth, val!(f32 f32::INFINITY)),
    b!("max_lines", V::U32, F::ASSIGNABLE_AI, Tagged, val!(u32 2)),
    b!("max_value", V::F32, F::empty(), NoStorage, val!(f32 0.0)),
    b!("max_width", V::F32, F::ASSIGNABLE_A, TextMaxWidth, val!(f32 0.0)),
    b!(
        "min_height",
        V::F32,
        F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
        MinHeight,
        val!(f32 0.0)
    ),
    b!(
        "min_width",
        V::F32,
        F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
        MinWidth,
        val!(f32 0.0)
    ),
    b!(
        "motion",
        V::String,
        F::empty(),
        NoStorage,
        val!(str "linear"),
        ReadSource::None_
    ),
    b!("mount", V::String, F::INJECTABLE, NoStorage, val!(str ""), ReadSource::None_),
    b!(
        "offset",
        V::Vec2,
        F::SPATIAL_AI.union(F::NO_FRAME_OVERRIDE),
        PositionBindingGroup,
        val!(vec2 0.0, 0.0),
        ReadSource::None_
    ),
    b!("opacity", V::F32, F::PRESENCE_AI, Opacity, val!(f32 1.0)),
    b!("order", V::String, F::INJECTABLE, NoStorage, val!(str ""), ReadSource::None_),
    b!(
        "origin",
        V::BuildTimeOnly,
        F::empty(),
        NoStorage,
        val!(str ""),
        ReadSource::None_
    ),
    b!("out_point", V::F32, F::empty(), NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("overflow", V::String, F::ASSIGNABLE_A, Overflow, val!(str "visible")),
    b!("padding", V::F32, F::empty(), ContainerLayoutGroup, val!(f32 0.0)),
    b!("parallax", V::F32, F::empty(), NoStorage, val!(f32 1.0)),
    b!(
        "particle_angle",
        V::Vec2,
        F::empty(),
        NoStorage,
        val!(vec2 0.0, 0.0),
        ReadSource::None_
    ),
    b!(
        "particle_animation",
        V::BuildTimeOnly,
        F::empty(),
        NoStorage,
        val!(str ""),
        ReadSource::None_
    ),
    b!(
        "particle_exit",
        V::String,
        F::empty(),
        NoStorage,
        val!(str "shrink"),
        ReadSource::None_
    ),
    b!(
        "particle_scale",
        V::Vec2,
        F::empty(),
        NoStorage,
        val!(vec2 1.0, 1.0),
        ReadSource::None_
    ),
    b!(
        "particle_shape",
        V::BuildTimeOnly,
        F::empty(),
        NoStorage,
        val!(str ""),
        ReadSource::None_
    ),
    b!("particle_size", V::F32, F::empty(), NoStorage, val!(f32 4.0), ReadSource::None_),
    b!(
        "particle_spin",
        V::Vec2,
        F::empty(),
        NoStorage,
        val!(vec2 0.0, 0.0),
        ReadSource::None_
    ),
    b!(
        "particle_style",
        V::String,
        F::empty(),
        NoStorage,
        val!(str "bubble"),
        ReadSource::None_
    ),
    b!(
        "perspective",
        V::F32,
        F::ASSIGNABLE_AI.union(F::SPATIAL),
        Tagged,
        val!(f32 800.0)
    ),
    b!(
        "place",
        V::Enum(&["auto", "top", "bottom", "left", "right", "above", "below"]),
        F::ASSIGNABLE,
        Tagged("callout_place"),
        val!(enum "right")
    ),
    b!(
        "points",
        V::PointList,
        F::ASSIGNABLE_A
            .union(F::SPATIAL)
            .union(F::PATH_AFFECTING)
            .union(F::NO_FRAME_OVERRIDE),
        Points,
        val!(point_list)
    ),
    b!("pop_scale", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 1.15)),
    b!("position", V::Vec2, F::SPATIAL_AI, Position, val!(vec2 0.0, 0.0)),
    b!("prefix", V::String, F::ASSIGNABLE_AI, Tagged, val!(str "")),
    b!("radius", V::F32, F::SPATIAL_AI, NoStorage, val!(f32 1.), ReadSource::None_),
    b!(
        "radius_x",
        V::F32,
        F::SPATIAL_PATH_AI,
        Size,
        val!(f32 50.0),
        ReadSource::Component {
            field: ActorField::Size,
            index: 0,
            scale: 1.0
        }
    ),
    b!(
        "radius_y",
        V::F32,
        F::SPATIAL_PATH_AI,
        Size,
        val!(f32 50.0),
        ReadSource::Component {
            field: ActorField::Size,
            index: 1,
            scale: 1.0
        }
    ),
    b!(
        "rate",
        V::F32,
        F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
        NoStorage,
        val!(f32 0.0),
        ReadSource::None_
    ),
    b!(
        "resolution",
        V::F32,
        F::empty(),
        PlotDomainGroup,
        val!(f32 DEFAULT_PLOT_RESOLUTION as f32)
    ),
    b!("role", V::String, F::empty(), Tagged, val!(str "")),
    b!(
        "rotate_deg",
        V::Vec3,
        F::SPATIAL_AI,
        NoStorage,
        |_| PropertyValue::Vec3([0.; 3]),
        ReadSource::None_
    ),
    b!("rotate_x", V::F32, F::ASSIGNABLE_AI.union(F::SPATIAL), Tagged, val!(f32 0.0)),
    b!("rotate_y", V::F32, F::ASSIGNABLE_AI.union(F::SPATIAL), Tagged, val!(f32 0.0)),
    b!("rotation", V::F32, F::SPATIAL_AI, Rotation, val!(f32 0.0)),
    b!("routing", V::String, F::ASSIGNABLE_AI, Tagged, val!(str "elbow")),
    b!("scale", V::F32, F::SPATIAL_AI, Scale, val!(f32 1.0)),
    b!("seed", V::F32, F::empty(), NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("selected_span", V::String, F::ASSIGNABLE_AI, Tagged, val!(str "")),
    b!("shade", V::String, F::INJECTABLE, NoStorage, val!(str ""), ReadSource::None_),
    b!("shadow", V::Vec4, F::ASSIGNABLE_AI, Tagged, val!(vec4 0.0, 4.0, 12.0, 0.0)),
    b!(
        "shadow_color",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 0.0, 0.0, 0.0, 0.25)
    ),
    b!("shared_id", V::String, F::ASSIGNABLE, Tagged, val!(str "")),
    b!(
        "shared_text_transition",
        V::String,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        Tagged,
        val!(str "")
    ),
    b!("shift", V::Vec2, F::SPATIAL_AI, MotionOffset, val!(vec2 0.0, 0.0)),
    b!("show_axis", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "true")),
    b!("show_labels", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "true")),
    b!(
        "size",
        V::Vec2,
        F::ALL.union(F::SPATIAL).union(F::PATH_AFFECTING),
        Size,
        val!(vec2 50.0, 50.0)
    ),
    b!("solo", V::Bool, F::ASSIGNABLE, Tagged, val!(bool false)),
    b!("source", V::String, F::ASSIGNABLE, AudioSource, val!(str "")),
    b!("span_color", V::Color, F::ASSIGNABLE_AI, Tagged, val!(color 0.0, 0.0, 0.0, 0.0)),
    b!("span_opacity", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 1.0)),
    b!("span_progress", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 1.0)),
    b!("speed", V::F32, F::empty(), NoStorage, val!(f32 75.0), ReadSource::None_),
    b!("split_by", V::String, F::ASSIGNABLE_A, Tagged, val!(str "char")),
    b!("split_mask", V::Bool, F::ASSIGNABLE_A, Tagged, val!(bool false)),
    b!("split_offset_y", V::F32, F::ASSIGNABLE_A, Tagged, val!(f32 0.0)),
    b!("split_stagger", V::F32, F::ASSIGNABLE_A, Tagged, val!(f32 0.0)),
    b!("spread", V::F32, F::empty(), NoStorage, val!(f32 24.0), ReadSource::None_),
    b!(
        "standoff",
        V::F32,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        CalloutStandoff,
        val!(f32 40.0)
    ),
    b!("start", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!(
        "stroke",
        V::Color,
        F::ASSIGNABLE_AI,
        StrokeColor,
        val!(color 1.0, 1.0, 1.0, 1.0)
    ),
    b!("stroke_gradient", V::Gradient, F::ASSIGNABLE_A, StrokeGradient, val!(gradient)),
    b!("stroke_progress", V::F32, F::ASSIGNABLE_AI, StrokeProgress, val!(f32 1.0)),
    b!(
        "stroke_width",
        V::F32,
        F::ASSIGNABLE_AI,
        StrokeWidth,
        |caps| PropertyValue::F32(caps.default_stroke_width())
    ),
    b!("suffix", V::String, F::ASSIGNABLE_AI, Tagged, val!(str "")),
    b!(
        "swatch_size",
        V::F32,
        F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
        Tagged("legend_swatch_size"),
        val!(f32 16.0)
    ),
    b!("t_domain", V::Vec2, F::empty(), PlotDomainGroup, |_| PropertyValue::Vec2(
        DEFAULT_PARAMETER_DOMAIN.map(|value| value as f32)
    )),
    b!("tab_width", V::U32, F::empty(), Tagged, val!(u32 4)),
    b!("target", V::BuildTimeOnly, F::ASSIGNABLE, CalloutTarget, val!(str "")),
    b!("text", V::String, F::ASSIGNABLE_A, TextContent, val!(str "")),
    b!("text_align", V::String, F::ASSIGNABLE_A, TextAlign, val!(str "left")),
    b!("text_anchor", V::String, F::ASSIGNABLE_A, TextAnchor, val!(str "center")),
    b!("text_cursor", V::Bool, F::ASSIGNABLE_AI, Tagged, val!(bool false)),
    b!("text_file", V::String, F::empty(), Tagged, val!(str "")),
    b!("text_max_width", V::F32, F::ASSIGNABLE_A, TextMaxWidth, val!(f32 240.0)),
    b!("text_spans", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "")),
    b!("tick_labels", V::String, F::empty(), PlotDomainGroup, val!(str "auto")),
    b!("ticks", V::Bool, F::empty(), PlotDomainGroup, val!(bool false)),
    b!(
        "title",
        V::String,
        F::ASSIGNABLE_A.union(F::NO_FRAME_OVERRIDE),
        Tagged("legend_title"),
        val!(str "")
    ),
    b!("to", V::Vec2, F::SPATIAL_PATH_AI, LineTo, |_| ActorField::LineTo
        .default_value()
        .expect("line end default")),
    b!(
        "to_offset",
        V::Vec2,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        CalloutToOffset,
        val!(vec2 0.0, 0.0)
    ),
    b!(
        "tolerance",
        V::F32,
        F::empty(),
        PlotDomainGroup,
        val!(f32 DEFAULT_PLOT_TOLERANCE as f32)
    ),
    b!("transcript", V::String, F::ASSIGNABLE, Tagged, val!(str "")),
    b!("transform", V::Transform, F::SPATIAL_AI, Transform, val!(transform)),
    b!("transition_time", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!("typst_modules", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "")),
    b!("unfocused_opacity", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.25)),
    b!("url", V::String, F::ASSIGNABLE, ImageData, val!(str "")),
    b!("value", V::F32, F::ASSIGNABLE_AI, Tagged, val!(f32 0.0)),
    b!("vertical_align", V::String, F::empty(), NoStorage, val!(str "center")),
    b!(
        "view",
        V::Union(&[V::String, V::Vec2]),
        F::SPATIAL_AI,
        NoStorage,
        val!(str ""),
        ReadSource::None_
    ),
    b!(
        "volume",
        V::F32,
        F::ASSIGNABLE_AI.union(F::NO_FRAME_OVERRIDE),
        AudioVolume,
        val!(f32 1.0)
    ),
    b!(
        "width",
        V::F32,
        F::ANIMATED_I.union(F::SPATIAL).union(F::PATH_AFFECTING),
        Size,
        val!(f32 100.0),
        ReadSource::Component {
            field: ActorField::Size,
            index: 0,
            scale: 2.0
        }
    ),
    b!(
        "word_backdrop_color",
        V::Color,
        F::ASSIGNABLE_AI,
        Tagged,
        val!(color 0.0, 0.0, 0.0, 0.0)
    ),
    b!("word_spacing", V::F32, F::ASSIGNABLE_A, WordSpacing, val!(f32 0.0)),
    b!("x_domain", V::Vec2, F::empty(), PlotDomainGroup, |_| PropertyValue::Vec2(
        DEFAULT_AXIS_DOMAIN.map(|value| value as f32)
    )),
    b!("x_range", V::Vec2, F::empty(), PlotDomainGroup, val!(vec2 - 10.0, 10.0)),
    b!("x_scale", V::String, F::empty(), NoStorage, val!(str "linear")),
    b!("x_ticks", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "")),
    b!(
        "xyz",
        V::Vec3,
        F::SPATIAL_AI,
        NoStorage,
        |_| PropertyValue::Vec3([0.; 3]),
        ReadSource::None_
    ),
    b!("y_domain", V::Vec2, F::empty(), PlotDomainGroup, |_| PropertyValue::Vec2(
        DEFAULT_AXIS_DOMAIN.map(|value| value as f32)
    )),
    b!("y_range", V::Vec2, F::empty(), PlotDomainGroup, val!(vec2 - 10.0, 10.0)),
    b!("y_scale", V::String, F::empty(), NoStorage, val!(str "linear")),
    b!("y_ticks", V::BuildTimeOnly, F::empty(), NoStorage, val!(str "")),
];

mod lookup;
mod types;

pub use lookup::*;
pub use types::*;
