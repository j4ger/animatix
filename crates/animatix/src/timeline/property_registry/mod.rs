//! Engine property schemas join core descriptors with `BINDINGS` by name.
//!
//! Core owns names, applicability, storage kinds and authored type hints;
//! bindings own fields, defaults and read sources. Syntax types
//! derive from the core descriptors. Descriptor row order is the serialized
//! `PropertyId`: append rows, never reorder or remove them.

use super::plot::{DEFAULT_PLOT_MAX_DEPTH, DEFAULT_PLOT_RESOLUTION, DEFAULT_PLOT_TOLERANCE};
use super::property_engine::PropertyValue;
use ValueType as V;

mod default_value;

pub use default_value::DefaultValue;

macro_rules! val {
    (f32 $v:expr) => {
        DefaultValue::F32($v)
    };
    (u32 $v:expr) => {
        DefaultValue::U32($v)
    };
    (bool $v:expr) => {
        DefaultValue::Bool($v)
    };
    (str $v:expr) => {
        DefaultValue::Str($v)
    };
    (vec2 $x:expr, $y:expr) => {
        DefaultValue::Vec2([$x, $y])
    };
    (vec3 $x:expr, $y:expr, $z:expr) => {
        DefaultValue::Vec3([$x, $y, $z])
    };
    (vec4 $r:expr, $g:expr, $b:expr, $a:expr) => {
        DefaultValue::Vec4([$r, $g, $b, $a])
    };
    (color $r:expr, $g:expr, $b:expr, $a:expr) => {
        DefaultValue::Color([$r, $g, $b, $a])
    };
    (gradient) => {
        DefaultValue::Gradient
    };
    (point_list) => {
        DefaultValue::PointList
    };
    (f32_list) => {
        DefaultValue::F32List
    };
    (commands) => {
        DefaultValue::CommandList
    };
    (transform) => {
        DefaultValue::Transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
    };
    (enum $v:expr) => {
        DefaultValue::Enum($v)
    };
    (caps $c:expr) => {
        DefaultValue::Dynamic($c)
    };
}

macro_rules! b {
    ($name:literal, $ty:expr, Tagged, $val:expr $(, $read:expr)?) => {
        PropertyBinding {
            name: $name,
            value_type: $ty,
            field: ActorField::Tagged($name),
            default_value: $val,
            read_source: b!(@read ActorField::Tagged($name) $(, $read)?),
        }
    };
    ($name:literal, $ty:expr, Tagged($tagged_name:literal), $val:expr $(, $read:expr)?) => {
        PropertyBinding {
            name: $name,
            value_type: $ty,
            field: ActorField::Tagged($tagged_name),
            default_value: $val,
            read_source: b!(@read ActorField::Tagged($tagged_name) $(, $read)?),
        }
    };
    ($name:literal, $ty:expr, $field:ident, $val:expr $(, $read:expr)?) => {
        PropertyBinding {
            name: $name,
            value_type: $ty,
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

/// Concise binding for a standard `Tagged` property whose storage name matches
/// its canonical name and whose runtime `ValueType` is implied by its default.
macro_rules! tagged {
    ($name:literal, f32 $v:expr) => {
        b!($name, V::F32, Tagged, val!(f32 $v))
    };
    ($name:literal, u32 $v:expr) => {
        b!($name, V::U32, Tagged, val!(u32 $v))
    };
    ($name:literal, bool $v:expr) => {
        b!($name, V::Bool, Tagged, val!(bool $v))
    };
    ($name:literal, str $v:expr) => {
        b!($name, V::String, Tagged, val!(str $v))
    };
    ($name:literal, vec2 $x:expr, $y:expr) => {
        b!($name, V::Vec2, Tagged, val!(vec2 $x, $y))
    };
    ($name:literal, vec4 $r:expr, $g:expr, $b:expr, $a:expr) => {
        b!($name, V::Vec4, Tagged, val!(vec4 $r, $g, $b, $a))
    };
    ($name:literal, color $r:expr, $g:expr, $b:expr, $a:expr) => {
        b!($name, V::Color, Tagged, val!(color $r, $g, $b, $a))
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
    /// Storage field or side-effect handler.
    field: ActorField,
    /// Default when the actor does not declare the property.
    default_value: DefaultValue,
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
                    flags: descriptor.flags,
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
/// `animatix-core`: the finer [`ValueType`] its plan slot stores, the storage field, the default value, and the frame-time read
/// source. Names, applicability, and the finite value kind live in
/// [`animatix_core::property::PROPERTY_DESCRIPTORS`] and are joined in by
/// [`PROPERTY_REGISTRY`]; this is the complete, authoritative binding list.
static BINDINGS: &[PropertyBinding] = &[
    b!(
        "above",
        V::PositionBinding,
        PositionBindingGroup,
        val!(str ""),
        ReadSource::None_
    ),
    b!("acceleration", V::Vec2, NoStorage, val!(vec2 0.0, 0.0), ReadSource::None_),
    tagged!("active_color", color 1.0, 0.8, 0.0, 1.0),
    b!(
        "align",
        V::Enum(&["start", "center", "end"]),
        ContainerLayoutGroup,
        val!(enum "center")
    ),
    b!("align_to_velocity", V::Bool, NoStorage, val!(bool false), ReadSource::None_),
    b!("along", V::BuildTimeOnly, NoStorage, val!(str ""), ReadSource::None_),
    b!(
        "anchor",
        V::SceneAnchor,
        PositionBindingGroup,
        val!(str "center"),
        ReadSource::None_
    ),
    b!(
        "anchor_z",
        V::Enum(&["center", "bottom", "top"]),
        NoStorage,
        val!(enum "center"),
        ReadSource::None_
    ),
    tagged!("arrow", bool true),
    b!("ascent", V::F32, Ascent, val!(f32 0.0)),
    b!(
        "at",
        V::Vec2,
        PositionBindingGroup,
        val!(vec2 0.0, 0.0),
        ReadSource::Alias(ActorField::Position)
    ),
    tagged!("backdrop", bool false),
    tagged!("backdrop_color", color 0.0, 0.0, 0.0, 0.65),
    tagged!("backdrop_padding", vec2 16.0, 8.0),
    tagged!("backdrop_radius", f32 8.0),
    tagged!("backdrop_stroke", color 0.0, 0.0, 0.0, 0.0),
    tagged!("backdrop_stroke_width", f32 1.0),
    b!(
        "background_color",
        V::Color,
        Color,
        val!(color 0.0, 0.0, 0.0, 1.0),
        ReadSource::None_
    ),
    b!("bar_colors", V::BuildTimeOnly, NoStorage, val!(str "auto")),
    b!("bar_width", V::F32, NoStorage, val!(f32 0.0)),
    b!("baseline", V::F32, Baseline, val!(f32 0.0)),
    b!(
        "below",
        V::PositionBinding,
        PositionBindingGroup,
        val!(str ""),
        ReadSource::None_
    ),
    b!("bevel", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    // `blend` and `dash_pattern` are deliberately not INJECTABLE: the frame
    // environment injects every INJECTABLE row of every actor every frame, and a
    // blend name / dash list is written and stamped, never read back. See the note
    // on `fill_gradient`.
    b!(
        "blend",
        V::Enum(animatix_core::property::BLEND_MODES),
        Blend,
        val!(enum "normal")
    ),
    tagged!("boil_fps", f32 0.0),
    b!("bounds", V::Vec4, Tagged("filter_bounds"), val!(vec4 0.0, 0.0, 0.0, 0.0)),
    b!("camera_follow", V::Bool, NoStorage, val!(bool true)),
    tagged!("caption_enter", f32 0.0),
    tagged!("caption_exit", f32 0.0),
    b!(
        "caption_mode",
        V::Enum(animatix_core::property::CAPTION_MODE_VALUES),
        Tagged,
        val!(enum "block")
    ),
    tagged!("caption_outline", color 0.0, 0.0, 0.0, 1.0),
    tagged!("caption_outline_width", f32 0.0),
    tagged!("caption_page_transition", f32 0.0),
    tagged!("caption_pause", f32 0.0),
    tagged!("caption_shadow", vec2 0.0, 0.0),
    tagged!("caption_shadow_color", color 0.0, 0.0, 0.0, 0.75),
    b!("char_progress", V::F32, CharProgress, val!(f32 1.0)),
    b!(
        "child_coord",
        V::Enum(animatix_core::property::COORD_SPACE_VALUES),
        Tagged,
        val!(enum "local")
    ),
    b!("clip", V::BuildTimeOnly, NoStorage, val!(str "")),
    b!("clip_viewport", V::Bool, NoStorage, val!(bool false), ReadSource::None_),
    b!("code", V::String, TextContent, val!(str "")),
    b!("color", V::Color, Color, val!(color 1.0, 1.0, 1.0, 1.0)),
    b!("color_domain", V::BuildTimeOnly, NoStorage, val!(str "auto"), ReadSource::None_),
    b!(
        "cols",
        V::U32,
        ContainerLayoutGroup,
        val!(u32 super::layout::DEFAULT_GRID_COLS as u32)
    ),
    tagged!("comma", bool false),
    b!("commands", V::CommandList, Commands, val!(commands)),
    b!("cone_deg", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("contact_shadow", V::BuildTimeOnly, NoStorage, val!(str ""), ReadSource::None_),
    b!(
        "coord",
        V::Enum(animatix_core::property::COORD_SPACE_VALUES),
        Tagged,
        val!(enum "local")
    ),
    b!("corner_radius", V::F32, CornerRadius, val!(f32 0.0)),
    b!("crease_deg", V::F32, NoStorage, val!(f32 35.0), ReadSource::None_),
    b!("crop", V::Vec4, Tagged, val!(vec4 0.0, 0.0, 1.0, 1.0)),
    b!("dash_offset", V::F32, DashOffset, val!(f32 0.0)),
    b!("dash_pattern", V::F32List, DashPattern, val!(f32_list)),
    b!("data", V::BuildTimeOnly, NoStorage, val!(str "auto")),
    tagged!("decimals", u32 0),
    b!("density", V::F32, PlotDomainGroup, val!(f32 16.0)),
    b!("depth", V::F32, NoStorage, val!(f32 40.0), ReadSource::None_),
    b!("descent", V::F32, Descent, val!(f32 0.0)),
    tagged!("diff_file", str ""),
    tagged!("diff_from", str ""),
    b!(
        "direction",
        V::Enum(&[
            "vertical",
            "horizontal",
            "up",
            "down",
            "left",
            "right",
            "auto"
        ]),
        Tagged,
        val!(enum "vertical")
    ),
    b!("dof_blur", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("dof_focus", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("dof_range", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("domain", V::Vec2, PlotDomainGroup, val!(vec2 0.0, std::f64::consts::TAU as f32)),
    b!("double_sided", V::Bool, NoStorage, val!(bool true), ReadSource::None_),
    b!("drag", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("duck_gain", V::F32, NoStorage, val!(f32 0.22), ReadSource::None_),
    b!("duck_under", V::String, NoStorage, val!(str ""), ReadSource::None_),
    tagged!("elevation", f32 0.0),
    b!("emissive", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    tagged!("end", f32 0.0),
    tagged!("end_angle", f32 std::f64::consts::TAU as f32),
    b!(
        "end_behavior",
        V::Enum(&["hide", "hold"]),
        NoStorage,
        val!(enum "hide"),
        ReadSource::None_
    ),
    b!("fade_in", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("fade_out", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    tagged!("feather", f32 0.0),
    b!("field", V::BuildTimeOnly, NoStorage, val!(str ""), ReadSource::None_),
    b!(
        "field_mode",
        V::Enum(&["velocity", "force"]),
        NoStorage,
        val!(enum "velocity"),
        ReadSource::None_
    ),
    b!("field_strength", V::F32, NoStorage, val!(f32 1.0), ReadSource::None_),
    tagged!("fill_density", f32 1.0),
    b!("fill_gradient", V::Gradient, FillGradient, val!(gradient)),
    tagged!("fill_offset", vec2 0.0, 0.0),
    b!("fill_opacity", V::F32, FillOpacity, val!(f32 1.0)),
    b!(
        "fill_style",
        V::Enum(&["solid", "hachure", "cross_hatch", "zigzag", "dots", "wash"]),
        Tagged,
        val!(enum "solid")
    ),
    b!("fill_to", V::BuildTimeOnly, NoStorage, val!(str "none"), ReadSource::None_),
    tagged!("first_line", u32 1),
    b!("fit", V::Enum(&["contain", "cover", "fill"]), Tagged, val!(enum "contain")),
    tagged!("fit_max_height", f32 0.0),
    tagged!("fit_max_lines", u32 0),
    tagged!("fit_min_size", f32 0.0),
    tagged!("focus_lines", vec2 0.0, 0.0),
    b!(
        "fog_color",
        V::Color,
        NoStorage,
        val!(color 0.0, 0.0, 0.0, 0.0),
        ReadSource::None_
    ),
    b!("fog_density", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("fog_far", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("fog_near", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!(
        "font_family",
        V::String,
        FontFamily,
        val!(str crate::renderer::text::DEFAULT_FONT_FAMILY)
    ),
    b!(
        "font_size",
        V::F32,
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
    b!(
        "font_style",
        V::Enum(&["normal", "italic", "oblique"]),
        FontStyle,
        val!(enum "normal")
    ),
    b!("font_weight", V::F32, FontWeight, val!(f32 400.0)),
    b!("from", V::Vec2, LineFrom, val!(vec2 - 50.0, 0.0)),
    b!("func", V::BuildTimeOnly, PlotDomainGroup, val!(str "")),
    b!("gap", V::F32, ContainerLayoutGroup, val!(f32 0.0)),
    b!(
        "gradient_extend",
        V::Enum(&["pad", "repeat", "reflect"]),
        GradientExtend,
        val!(enum "pad")
    ),
    b!("gradient_space", V::Enum(&["oklab", "srgb"]), GradientSpace, val!(enum "oklab")),
    b!("grid", V::Bool, PlotDomainGroup, val!(bool false)),
    b!("head_size", V::F32, HeadSize, val!(f32 10.0)),
    b!("heading", V::F32, NoStorage, val!(f32 - 90.0), ReadSource::None_),
    b!(
        "height",
        V::F32,
        Size,
        val!(f32 100.0),
        ReadSource::Component {
            field: ActorField::Size,
            index: 1,
            scale: 2.0
        }
    ),
    b!("hidden_stroke", V::Color, HiddenStrokeColor, val!(color 0.0, 0.0, 0.0, 0.0)),
    b!("hide", V::BuildTimeOnly, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("highlight_color", V::Color, HighlightColor, val!(vec4 0.3, 0.5, 1.0, 1.0)),
    b!("highlight_opacity", V::F32, HighlightOpacity, val!(f32 0.0)),
    b!("highlight_padding", V::F32, HighlightPadding, val!(f32 4.0)),
    b!("highlight_radius", V::F32, HighlightRadius, val!(f32 3.0)),
    b!("icon", V::String, NoStorage, val!(str "")),
    b!("idle", V::Enum(&["none", "float", "breath"]), Tagged, val!(enum "none")),
    b!("in_point", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    tagged!("inactive_color", color 0.6, 0.6, 0.6, 0.8),
    tagged!("inner_radius", f32 0.0),
    b!("intensity", V::F32, NoStorage, val!(f32 1.0), ReadSource::None_),
    tagged!("invert", bool false),
    b!("isolate_opacity", V::Bool, NoStorage, val!(bool false)),
    b!("jitter", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    tagged!("keep_clip", bool false),
    b!(
        "kind",
        V::Enum(&["cartesian", "polar", "parametric", "implicit"]),
        PlotDomainGroup,
        val!(enum "cartesian")
    ),
    b!("label", V::String, TextContent, val!(str "")),
    b!("label_at", V::Vec2, LabelAt, val!(vec2 0.0, 0.0)),
    b!(
        "label_color",
        V::Color,
        Tagged("legend_label_color"),
        val!(color 1.0, 1.0, 1.0, 1.0)
    ),
    b!("language", V::String, Language, val!(str "")),
    b!(
        "left_of",
        V::PositionBinding,
        PositionBindingGroup,
        val!(str ""),
        ReadSource::None_
    ),
    b!("legend", V::Sum(LEGEND_SUM_VARIANTS), Tagged, val!(bool true)),
    b!("letter_spacing", V::F32, LetterSpacing, val!(f32 0.0)),
    b!("levels", V::Union(&[V::F32, V::F32List]), PlotDomainGroup, val!(f32_list)),
    b!("lifetime", V::F32, NoStorage, val!(f32 2.0), ReadSource::None_),
    b!("light_dir", V::Vec3, NoStorage, val!(vec3 0.0, 0.0, 0.0), ReadSource::None_),
    b!(
        "lighting",
        V::Enum(animatix_core::property::SPACE3D_LIGHTING_PRESETS),
        NoStorage,
        val!(enum "default"),
        ReadSource::None_
    ),
    b!(
        "line_cap",
        V::Enum(&animatix_core::property::LINE_CAPS),
        LineCap,
        val!(enum "butt")
    ),
    b!("line_height", V::F32, LineHeight, val!(f32 1.2)),
    b!(
        "line_join",
        V::Enum(&animatix_core::property::LINE_JOINS),
        LineJoin,
        val!(enum "miter")
    ),
    tagged!("line_numbers", bool false),
    b!("look_at", V::Vec3, NoStorage, val!(vec3 0.0, 0.0, 0.0), ReadSource::None_),
    b!("loop", V::Bool, NoStorage, val!(bool false), ReadSource::None_),
    tagged!("loop_path", bool false),
    b!(
        "mask_mode",
        V::Enum(animatix_core::property::MASK_MODE_VALUES),
        Tagged,
        val!(enum "clip")
    ),
    b!("max_depth", V::F32, PlotDomainGroup, val!(f32 DEFAULT_PLOT_MAX_DEPTH as f32)),
    b!("max_height", V::F32, MaxHeight, val!(f32 f32::INFINITY)),
    b!("max_item_width", V::F32, MaxItemWidth, val!(f32 f32::INFINITY)),
    tagged!("max_lines", u32 2),
    b!("max_value", V::F32, NoStorage, val!(f32 0.0)),
    b!("metallic", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("min_height", V::F32, MinHeight, val!(f32 0.0)),
    b!("min_width", V::F32, MinWidth, val!(f32 0.0)),
    b!(
        "motion",
        V::Enum(&["linear", "drift", "ballistic"]),
        NoStorage,
        val!(enum "linear"),
        ReadSource::None_
    ),
    b!(
        "mount",
        V::Enum(&animatix_core::spatial::PLANE_MOUNTS),
        NoStorage,
        val!(enum ""),
        ReadSource::None_
    ),
    b!("offset", V::Vec2, PositionBindingGroup, val!(vec2 0.0, 0.0), ReadSource::None_),
    b!(
        "op",
        V::Enum(&["union", "subtract", "intersect"]),
        Tagged("op"),
        val!(enum "union")
    ),
    b!("opacity", V::F32, Opacity, val!(f32 1.0)),
    tagged!("orient", bool false),
    b!(
        "orientation",
        V::Enum(&["vertical", "horizontal", "v", "h"]),
        Tagged,
        val!(enum "vertical")
    ),
    b!("origin", V::BuildTimeOnly, NoStorage, val!(str ""), ReadSource::None_),
    b!(
        "out_of_range",
        V::Enum(&["clamp", "mask", "omit"]),
        NoStorage,
        val!(enum "clamp"),
        ReadSource::None_
    ),
    b!("out_point", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!(
        "overflow",
        V::Enum(&["visible", "clip", "ellipsis"]),
        Overflow,
        val!(enum "visible")
    ),
    b!("padding", V::F32, ContainerLayoutGroup, val!(f32 0.0)),
    b!("palette", V::BuildTimeOnly, NoStorage, val!(str ""), ReadSource::None_),
    b!("parallax", V::F32, NoStorage, val!(f32 1.0)),
    b!("particle_angle", V::Vec2, NoStorage, val!(vec2 0.0, 0.0), ReadSource::None_),
    b!(
        "particle_animation",
        V::BuildTimeOnly,
        NoStorage,
        val!(str ""),
        ReadSource::None_
    ),
    b!(
        "particle_exit",
        V::Enum(&["shrink", "none"]),
        NoStorage,
        val!(enum "shrink"),
        ReadSource::None_
    ),
    b!("particle_scale", V::Vec2, NoStorage, val!(vec2 1.0, 1.0), ReadSource::None_),
    b!("particle_shape", V::BuildTimeOnly, NoStorage, val!(str ""), ReadSource::None_),
    b!("particle_size", V::F32, NoStorage, val!(f32 4.0), ReadSource::None_),
    b!("particle_spin", V::Vec2, NoStorage, val!(vec2 0.0, 0.0), ReadSource::None_),
    b!(
        "particle_style",
        V::Enum(&["bubble", "dust", "spark"]),
        NoStorage,
        val!(enum "bubble"),
        ReadSource::None_
    ),
    b!("path_align", V::Enum(&["start", "center", "end"]), Tagged, val!(enum "start")),
    tagged!("path_offset", f32 0.0),
    tagged!("path_upright", bool false),
    b!("pattern_phase", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("pattern_speed", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("penumbra", V::F32, NoStorage, val!(f32 0.3), ReadSource::None_),
    b!("perspective", V::F32, NoStorage, val!(f32 800.0)),
    b!("pivot", V::Vec2, Pivot, val!(vec2 0.0, 0.0)),
    b!(
        "place",
        V::Enum(&["auto", "top", "bottom", "left", "right", "above", "below"]),
        Tagged("callout_place"),
        val!(enum "right")
    ),
    b!("playback_rate", V::F32, NoStorage, val!(f32 1.0), ReadSource::None_),
    tagged!("point_radius", f32 4.0),
    b!(
        "point_shape",
        V::Enum(&["circle", "square", "diamond", "cross", "ring"]),
        NoStorage,
        val!(enum "circle")
    ),
    b!("points", V::PointList, Points, val!(point_list)),
    tagged!("pop_scale", f32 1.15),
    b!("position", V::Vec2, Position, val!(vec2 0.0, 0.0)),
    tagged!("prefix", str ""),
    b!("prewarm", V::Bool, NoStorage, val!(bool false), ReadSource::None_),
    tagged!("progress", f32 0.0),
    b!("radius", V::F32, NoStorage, val!(f32 1.), ReadSource::None_),
    b!(
        "radius_x",
        V::F32,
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
        Size,
        val!(f32 50.0),
        ReadSource::Component {
            field: ActorField::Size,
            index: 1,
            scale: 1.0
        }
    ),
    b!("rate", V::F32, NoStorage, val!(f32 0.0), ReadSource::EmitterRate),
    b!(
        "render_style",
        V::Enum(&["none", "sketch", "risograph", "blueprint", "ink", "chalk"]),
        Tagged,
        val!(enum "none")
    ),
    b!("resolution", V::F32, PlotDomainGroup, val!(f32 DEFAULT_PLOT_RESOLUTION as f32)),
    b!(
        "right_of",
        V::PositionBinding,
        PositionBindingGroup,
        val!(str ""),
        ReadSource::None_
    ),
    b!("rim", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    tagged!("role", str ""),
    tagged!("roll", bool true),
    b!("rotate_deg", V::Vec3, NoStorage, val!(vec3 0.0, 0.0, 0.0), ReadSource::None_),
    tagged!("rotate_x", f32 0.0),
    tagged!("rotate_y", f32 0.0),
    b!("rotation", V::F32, Rotation, val!(f32 0.0)),
    b!("roughness", V::F32, NoStorage, val!(f32 1.0), ReadSource::None_),
    b!(
        "routing",
        V::Enum(&["elbow", "l_bend", "straight", "curved", "bezier"]),
        Tagged,
        val!(enum "elbow")
    ),
    b!("scale", V::F32, Scale, val!(f32 1.0)),
    tagged!("scale_x", f32 1.0),
    tagged!("scale_y", f32 1.0),
    b!(
        "section_cap_color",
        V::Color,
        NoStorage,
        val!(color 0.0, 0.0, 0.0, 0.0),
        ReadSource::None_
    ),
    b!("section_hatch", V::Bool, NoStorage, val!(bool false), ReadSource::None_),
    b!(
        "section_normal",
        V::Vec3,
        NoStorage,
        val!(vec3 0.0, 0.0, 0.0),
        ReadSource::None_
    ),
    b!("section_offset", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("seed", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("segments", V::F32, NoStorage, val!(f32 48.0), ReadSource::None_),
    tagged!("selected_span", str ""),
    b!(
        "shade",
        V::Enum(&["matte", "flat"]),
        NoStorage,
        val!(enum "matte"),
        ReadSource::None_
    ),
    tagged!("shadow", vec4 0.0, 4.0, 12.0, 0.0),
    b!("shadow_bias", V::F32, NoStorage, val!(f32 0.0015), ReadSource::None_),
    tagged!("shadow_color", color 0.0, 0.0, 0.0, 0.25),
    b!("shadows", V::Bool, NoStorage, val!(bool true), ReadSource::None_),
    tagged!("shared_id", str ""),
    b!(
        "shared_text_transition",
        V::Enum(&["none", "fade_through"]),
        Tagged,
        val!(enum "none")
    ),
    tagged!("sharpness", f32 0.5),
    b!("shift", V::Vec2, MotionOffset, val!(vec2 0.0, 0.0)),
    b!("show_axis", V::Bool, NoStorage, val!(bool true)),
    b!("show_labels", V::Bool, NoStorage, val!(bool true)),
    b!(
        "silhouette_stroke",
        V::Color,
        NoStorage,
        val!(color 0.0, 0.0, 0.0, 0.0),
        ReadSource::None_
    ),
    b!("silhouette_width", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!(
        "size",
        V::Vec2,
        Size,
        val!(vec2 50.0, 50.0),
        ReadSource::ScaledField {
            field: ActorField::Size,
            scale: 2.0,
        }
    ),
    tagged!("sketch_passes", u32 2),
    tagged!("sketch_roughness", f32 0.0),
    tagged!("sketch_seed", u32 0),
    tagged!("solo", bool false),
    b!("source", V::String, AudioSource, val!(str "")),
    tagged!("span_color", color 0.0, 0.0, 0.0, 0.0),
    tagged!("span_opacity", f32 1.0),
    tagged!("span_progress", f32 1.0),
    b!("speed", V::F32, NoStorage, val!(f32 75.0), ReadSource::None_),
    b!(
        "split_by",
        V::Enum(&["char", "word", "line", "words", "lines"]),
        Tagged,
        val!(enum "char")
    ),
    tagged!("split_mask", bool false),
    tagged!("split_offset_y", f32 0.0),
    tagged!("split_stagger", f32 0.0),
    b!("spot_dir", V::Vec3, NoStorage, val!(vec3 0.0, 0.0, -1.0), ReadSource::None_),
    b!("spread", V::F32, NoStorage, val!(f32 24.0), ReadSource::None_),
    b!("spread_box", V::Vec2, NoStorage, val!(vec2 0.0, 0.0), ReadSource::None_),
    b!("standoff", V::F32, CalloutStandoff, val!(f32 40.0)),
    tagged!("start", f32 0.0),
    tagged!("start_angle", f32 0.0),
    b!("stroke", V::Color, StrokeColor, val!(color 1.0, 1.0, 1.0, 1.0)),
    b!(
        "stroke_brush",
        V::Enum(&["uniform", "tapered", "calligraphy", "chalk"]),
        Tagged,
        val!(enum "uniform")
    ),
    tagged!("stroke_end", f32 1.0),
    b!("stroke_gradient", V::Gradient, StrokeGradient, val!(gradient)),
    tagged!("stroke_overshoot", f32 0.0),
    b!("stroke_progress", V::F32, StrokeProgress, val!(f32 1.0)),
    tagged!("stroke_start", f32 0.0),
    b!(
        "stroke_width",
        V::F32,
        StrokeWidth,
        val!(caps | caps | PropertyValue::F32(caps.default_stroke_width()))
    ),
    tagged!("suffix", str ""),
    b!(
        "surface_pattern",
        V::Enum(&[
            "none",
            "brushed",
            "grain",
            "grid",
            "marble",
            "trail",
            "dashed",
            "pulse",
            "star",
            "magma",
            "wet_asphalt",
            "tile",
            "ripple",
        ]),
        NoStorage,
        val!(enum "none"),
        ReadSource::None_
    ),
    b!("swatch_size", V::F32, Tagged("legend_swatch_size"), val!(f32 16.0)),
    b!("sweep_deg", V::F32, NoStorage, val!(f32 360.0), ReadSource::None_),
    b!(
        "t_domain",
        V::Vec2,
        PlotDomainGroup,
        val!(vec2 0.0, std::f64::consts::TAU as f32)
    ),
    tagged!("tab_width", u32 4),
    b!("taper", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    b!("target", V::BuildTimeOnly, CalloutTarget, val!(str "")),
    b!("text", V::String, TextContent, val!(str "")),
    b!(
        "text_align",
        V::Enum(&["left", "center", "right", "justify"]),
        TextAlign,
        val!(enum "left")
    ),
    b!(
        "text_anchor",
        V::Enum(&["left", "center", "right", "start", "end"]),
        TextAnchor,
        val!(enum "center")
    ),
    tagged!("text_cursor", bool false),
    tagged!("text_file", str ""),
    b!("text_max_width", V::F32, TextMaxWidth, val!(f32 240.0)),
    tagged!("text_path", str ""),
    b!("text_spans", V::BuildTimeOnly, NoStorage, val!(str "")),
    tagged!("tick_count", u32 5),
    b!(
        "tick_labels",
        V::Enum(&["auto", "both", "x", "y", "none"]),
        PlotDomainGroup,
        val!(enum "auto")
    ),
    b!("ticks", V::Bool, PlotDomainGroup, val!(bool false)),
    b!("title", V::String, Tagged("legend_title"), val!(str "")),
    b!("to", V::Vec2, LineTo, val!(vec2 50.0, 0.0)),
    b!("to_offset", V::Vec2, CalloutToOffset, val!(vec2 0.0, 0.0)),
    b!("tolerance", V::F32, PlotDomainGroup, val!(f32 DEFAULT_PLOT_TOLERANCE as f32)),
    b!("top_radius", V::F32, NoStorage, val!(f32 0.0), ReadSource::None_),
    tagged!("transcript", str ""),
    b!("transform", V::Transform, Transform, val!(transform)),
    tagged!("transition_time", f32 0.0),
    b!("tube_radius", V::F32, NoStorage, val!(f32 18.0), ReadSource::None_),
    tagged!("unfocused_opacity", f32 0.25),
    tagged!("unit", str ""),
    b!("url", V::String, ImageData, val!(str "")),
    tagged!("value", f32 0.0),
    b!(
        "vertical_align",
        V::Enum(&["center", "baseline", "top", "bottom"]),
        NoStorage,
        val!(enum "center")
    ),
    b!(
        "view",
        V::Union(&[
            V::Enum(&animatix_core::property::CAMERA_VIEWS),
            V::String,
            V::Vec2,
            V::Vec3,
        ]),
        NoStorage,
        val!(str ""),
        ReadSource::None_
    ),
    b!("visible", V::Bool, NoStorage, val!(bool true), ReadSource::None_),
    b!("volume", V::F32, AudioVolume, val!(f32 1.0)),
    b!(
        "width",
        V::F32,
        Size,
        val!(f32 100.0),
        ReadSource::Component {
            field: ActorField::Size,
            index: 0,
            scale: 2.0
        }
    ),
    tagged!("word_backdrop_color", color 0.0, 0.0, 0.0, 0.0),
    tagged!("word_backdrop_padding", vec2 4.0, 2.0),
    tagged!("word_backdrop_radius", f32 3.0),
    tagged!("word_backdrop_transition", f32 0.0),
    b!("word_spacing", V::F32, WordSpacing, val!(f32 0.0)),
    b!("word_timings", V::F32List, Tagged, val!(f32_list)),
    b!("x_domain", V::Vec2, PlotDomainGroup, val!(vec2 - 10.0, 10.0)),
    b!("x_range", V::Vec3, PlotDomainGroup, val!(vec3 - 10.0, 10.0, 1.0)),
    b!("x_scale", V::Enum(&["linear", "log"]), NoStorage, val!(enum "linear")),
    b!("x_tick_labels", V::BuildTimeOnly, NoStorage, val!(str "")),
    b!("x_ticks", V::BuildTimeOnly, NoStorage, val!(str "")),
    b!("xyz", V::Vec3, NoStorage, val!(vec3 0.0, 0.0, 0.0), ReadSource::None_),
    b!("y_domain", V::Vec2, PlotDomainGroup, val!(vec2 - 10.0, 10.0)),
    b!("y_range", V::Vec3, PlotDomainGroup, val!(vec3 - 10.0, 10.0, 1.0)),
    b!("y_scale", V::Enum(&["linear", "log"]), NoStorage, val!(enum "linear")),
    b!("y_tick_labels", V::BuildTimeOnly, NoStorage, val!(str "")),
    b!("y_ticks", V::BuildTimeOnly, NoStorage, val!(str "")),
    b!("z_index", V::F32, ZIndex, val!(f32 0.0)),
];

const _: () = {
    const fn str_lt(a: &str, b: &str) -> bool {
        let (a, b) = (a.as_bytes(), b.as_bytes());
        let len = if a.len() < b.len() { a.len() } else { b.len() };
        let mut i = 0;
        while i < len {
            if a[i] != b[i] {
                return a[i] < b[i];
            }
            i += 1;
        }
        a.len() < b.len()
    }

    let mut i = 1;
    while i < BINDINGS.len() {
        assert!(
            str_lt(BINDINGS[i - 1].name, BINDINGS[i].name),
            "BINDINGS must stay strictly sorted by canonical property name",
        );
        i += 1;
    }
};

mod lookup;
mod types;

pub use lookup::*;
pub use types::*;
