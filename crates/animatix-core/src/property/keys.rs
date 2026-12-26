use super::PropKey;

// f32 tagged properties
pub const ELEVATION: PropKey<f32> = PropKey::for_name("elevation");
pub const ROTATE_X: PropKey<f32> = PropKey::for_name("rotate_x");
pub const ROTATE_Y: PropKey<f32> = PropKey::for_name("rotate_y");
pub const VALUE: PropKey<f32> = PropKey::for_name("value");
pub const BACKDROP_RADIUS: PropKey<f32> = PropKey::for_name("backdrop_radius");
pub const WORD_BACKDROP_RADIUS: PropKey<f32> = PropKey::for_name("word_backdrop_radius");
pub const WORD_BACKDROP_TRANSITION: PropKey<f32> =
    PropKey::for_name("word_backdrop_transition");
pub const BACKDROP_STROKE_WIDTH: PropKey<f32> = PropKey::for_name("backdrop_stroke_width");
pub const POP_SCALE: PropKey<f32> = PropKey::for_name("pop_scale");
pub const TRANSITION_TIME: PropKey<f32> = PropKey::for_name("transition_time");
pub const START: PropKey<f32> = PropKey::for_name("start");
pub const END: PropKey<f32> = PropKey::for_name("end");
pub const SPAN_OPACITY: PropKey<f32> = PropKey::for_name("span_opacity");
pub const SPAN_PROGRESS: PropKey<f32> = PropKey::for_name("span_progress");
pub const UNFOCUSED_OPACITY: PropKey<f32> = PropKey::for_name("unfocused_opacity");
pub const SPLIT_STAGGER: PropKey<f32> = PropKey::for_name("split_stagger");
pub const SPLIT_OFFSET_Y: PropKey<f32> = PropKey::for_name("split_offset_y");
pub const CAPTION_ENTER: PropKey<f32> = PropKey::for_name("caption_enter");
pub const CAPTION_EXIT: PropKey<f32> = PropKey::for_name("caption_exit");
pub const CAPTION_PAGE_TRANSITION: PropKey<f32> = PropKey::for_name("caption_page_transition");
pub const CAPTION_PAUSE: PropKey<f32> = PropKey::for_name("caption_pause");
pub const CAPTION_OUTLINE_WIDTH: PropKey<f32> = PropKey::for_name("caption_outline_width");
pub const SCALE_X: PropKey<f32> = PropKey::for_name("scale_x");
pub const SCALE_Y: PropKey<f32> = PropKey::for_name("scale_y");
pub const STROKE_START: PropKey<f32> = PropKey::for_name("stroke_start");
pub const STROKE_END: PropKey<f32> = PropKey::for_name("stroke_end");
pub const START_ANGLE: PropKey<f32> = PropKey::for_name("start_angle");
pub const END_ANGLE: PropKey<f32> = PropKey::for_name("end_angle");
pub const INNER_RADIUS: PropKey<f32> = PropKey::for_name("inner_radius");
pub const FEATHER: PropKey<f32> = PropKey::for_name("feather");

// u32 tagged properties
pub const DECIMALS: PropKey<u32> = PropKey::for_name("decimals");
pub const MAX_LINES: PropKey<u32> = PropKey::for_name("max_lines");
pub const TAB_WIDTH: PropKey<u32> = PropKey::for_name("tab_width");
pub const FIRST_LINE: PropKey<u32> = PropKey::for_name("first_line");
pub const FIT_MAX_LINES: PropKey<u32> = PropKey::for_name("fit_max_lines");
pub const TICK_COUNT: PropKey<u32> = PropKey::for_name("tick_count");

// bool tagged properties
pub const SOLO: PropKey<bool> = PropKey::for_name("solo");
pub const BACKDROP: PropKey<bool> = PropKey::for_name("backdrop");
pub const ARROW: PropKey<bool> = PropKey::for_name("arrow");
pub const COMMA: PropKey<bool> = PropKey::for_name("comma");
pub const ROLL: PropKey<bool> = PropKey::for_name("roll");
pub const COORD: PropKey<String> = PropKey::for_name("coord");
pub const CHILD_COORD: PropKey<String> = PropKey::for_name("child_coord");
pub const LINE_NUMBERS: PropKey<bool> = PropKey::for_name("line_numbers");
pub const SPLIT_MASK: PropKey<bool> = PropKey::for_name("split_mask");
pub const TEXT_CURSOR: PropKey<bool> = PropKey::for_name("text_cursor");

// [f32; 2] tagged properties
pub const BACKDROP_PADDING: PropKey<[f32; 2]> = PropKey::for_name("backdrop_padding");
pub const FOCUS_LINES: PropKey<[f32; 2]> = PropKey::for_name("focus_lines");
pub const CAPTION_SHADOW: PropKey<[f32; 2]> = PropKey::for_name("caption_shadow");
pub const WORD_BACKDROP_PADDING: PropKey<[f32; 2]> = PropKey::for_name("word_backdrop_padding");

// [f32; 4] (Vec4 / Color) tagged properties
pub const SHADOW: PropKey<[f32; 4]> = PropKey::for_name("shadow");
pub const SHADOW_COLOR: PropKey<[f32; 4]> = PropKey::for_name("shadow_color");
pub const ACTIVE_COLOR: PropKey<[f32; 4]> = PropKey::for_name("active_color");
pub const INACTIVE_COLOR: PropKey<[f32; 4]> = PropKey::for_name("inactive_color");
pub const BACKDROP_COLOR: PropKey<[f32; 4]> = PropKey::for_name("backdrop_color");
pub const BACKDROP_STROKE: PropKey<[f32; 4]> = PropKey::for_name("backdrop_stroke");
pub const CAPTION_OUTLINE: PropKey<[f32; 4]> = PropKey::for_name("caption_outline");
pub const CAPTION_SHADOW_COLOR: PropKey<[f32; 4]> = PropKey::for_name("caption_shadow_color");
pub const WORD_BACKDROP_COLOR: PropKey<[f32; 4]> = PropKey::for_name("word_backdrop_color");
pub const SPAN_COLOR: PropKey<[f32; 4]> = PropKey::for_name("span_color");

// String tagged properties
pub const IDLE: PropKey<String> = PropKey::for_name("idle");
pub const ROLE: PropKey<String> = PropKey::for_name("role");
pub const ROUTING: PropKey<String> = PropKey::for_name("routing");
pub const PREFIX: PropKey<String> = PropKey::for_name("prefix");
pub const SUFFIX: PropKey<String> = PropKey::for_name("suffix");
pub const SHARED_ID: PropKey<String> = PropKey::for_name("shared_id");
pub const SHARED_TEXT_TRANSITION: PropKey<String> = PropKey::for_name("shared_text_transition");
pub const CAPTION_MODE: PropKey<String> = PropKey::for_name("caption_mode");
pub const MASK_MODE: PropKey<String> = PropKey::for_name("mask_mode");
pub const SELECTED_SPAN: PropKey<String> = PropKey::for_name("selected_span");
pub const SPLIT_BY: PropKey<String> = PropKey::for_name("split_by");
pub const ORIENTATION: PropKey<String> = PropKey::for_name("orientation");
pub const UNIT: PropKey<String> = PropKey::for_name("unit");
pub const TRANSCRIPT: PropKey<String> = PropKey::for_name("transcript");
pub const TEXT_FILE: PropKey<String> = PropKey::for_name("text_file");
pub const DIFF_FROM: PropKey<String> = PropKey::for_name("diff_from");
pub const DIFF_FILE: PropKey<String> = PropKey::for_name("diff_file");
