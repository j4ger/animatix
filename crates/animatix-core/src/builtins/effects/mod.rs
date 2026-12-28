//! Built-in effect definitions. Each file is the single source for one
//! effect: parameters (name, kind, identity), WGSL passes, `pack`, and
//! `support`.

mod atmosphere;
mod bloom;
mod blur;
mod chroma_key;
mod chromatic_aberration;
mod color_grade;
mod drop_shadow;
mod duotone;
mod edge;
mod grain;
mod lens_distortion;
mod levels;
mod motion_blur;
mod outline;
mod pattern;
mod pixelate;
mod portable;
mod posterize;
mod sharpen;
mod shimmer;
mod vignette;
mod wave;

pub use atmosphere::{ATMOSPHERE, Atmosphere};
pub use bloom::{BLOOM, Bloom};
pub use blur::{BLUR, BLUR_EFFECT_ID, Blur, blur_effect_id};
pub use chroma_key::{CHROMA_KEY, ChromaKey};
pub use chromatic_aberration::{CHROMATIC_ABERRATION, ChromaticAberration};
pub use color_grade::{
    COLOR_GRADE, ColorGrade, compose_color_matrix, compose_color_matrix_with_invert,
};
pub use drop_shadow::{DROP_SHADOW, DropShadow};
pub use duotone::{DUOTONE, Duotone};
pub use edge::{EDGE, Edge};
pub use grain::{GRAIN, Grain};
pub use lens_distortion::{LENS_DISTORTION, LensDistortion};
pub use levels::{LEVELS, Levels};
pub use motion_blur::{MOTION_BLUR, MotionBlur};
pub use outline::{OUTLINE, Outline};
pub use pattern::{PATTERN, Pattern};
pub use pixelate::{PIXELATE, Pixelate};
pub use posterize::{POSTERIZE, Posterize};
pub use sharpen::{SHARPEN, Sharpen};
pub use shimmer::{SHIMMER, Shimmer};
pub use vignette::{VIGNETTE, Vignette};
pub use wave::{WAVE, Wave};

#[cfg(test)]
mod tests;
