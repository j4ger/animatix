//! Fragment-stage shaders for built-in effects across native, WebGPU, and WebGL2.

macro_rules! portable_shader {
    ($name:ident, $shader:ident, $source:literal) => {
        pub(super) const $name: &str = include_str!($source);

        pub(super) fn $shader() -> &'static str {
            static SHADER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            SHADER.get_or_init(|| fragment_owned($name)).as_str()
        }
    };
}

const EFFECT_HEADER: &str =
    concat!(include_str!("effect_context.wgsl"), include_str!("fullscreen_vertex.wgsl"),);

pub(super) fn fragment_owned(body: &'static str) -> String {
    let mut shader = String::with_capacity(EFFECT_HEADER.len() + body.len());
    shader.push_str(EFFECT_HEADER);
    shader.push_str(body);
    shader
}

pub(super) fn cached_shader(
    cell: &'static std::sync::OnceLock<String>,
    body: &'static str,
) -> &'static str {
    cell.get_or_init(|| fragment_owned(body)).as_str()
}

portable_shader!(ATMOSPHERE_FRAGMENT_WGSL, atmosphere, "portable/atmosphere.wgsl");
portable_shader!(BLOOM_FRAGMENT_WGSL, bloom, "portable/bloom.wgsl");
portable_shader!(BLOOM_PREMUL_FRAGMENT_WGSL, bloom_premul, "portable/bloom_premul.wgsl");
portable_shader!(BLUR_FRAGMENT_WGSL, blur, "portable/blur.wgsl");
portable_shader!(BLUR_PREMUL_FRAGMENT_WGSL, blur_premul, "portable/blur_premul.wgsl");
portable_shader!(
    CHROMATIC_ABERRATION_FRAGMENT_WGSL,
    chromatic_aberration,
    "portable/chromatic_aberration.wgsl"
);
portable_shader!(COLOR_GRADE_FRAGMENT_WGSL, color_grade, "portable/color_grade.wgsl");
portable_shader!(DROP_SHADOW_FRAGMENT_WGSL, drop_shadow, "portable/drop_shadow.wgsl");
portable_shader!(DUOTONE_FRAGMENT_WGSL, duotone, "portable/duotone.wgsl");
portable_shader!(EDGE_FRAGMENT_WGSL, edge, "portable/edge.wgsl");
portable_shader!(LENS_DISTORTION_FRAGMENT_WGSL, lens_distortion, "portable/lens_distortion.wgsl");
portable_shader!(LEVELS_FRAGMENT_WGSL, levels, "portable/levels.wgsl");
portable_shader!(MOTION_BLUR_FRAGMENT_WGSL, motion_blur, "portable/motion_blur.wgsl");
portable_shader!(PIXELATE_FRAGMENT_WGSL, pixelate, "portable/pixelate.wgsl");
portable_shader!(POSTERIZE_FRAGMENT_WGSL, posterize, "portable/posterize.wgsl");
portable_shader!(SHARPEN_FRAGMENT_WGSL, sharpen, "portable/sharpen.wgsl");
portable_shader!(SHIMMER_FRAGMENT_WGSL, shimmer, "portable/shimmer.wgsl");
portable_shader!(VIGNETTE_FRAGMENT_WGSL, vignette, "portable/vignette.wgsl");

#[cfg(test)]
mod tests {
    use crate::builtins::EFFECTS;

    #[test]
    fn every_builtin_has_a_portable_fragment_shader() {
        assert_eq!(EFFECTS.len(), 17);
        for descriptor in EFFECTS {
            assert!(
                descriptor.fragment_shader().is_some(),
                "{} has no fragment shader",
                descriptor.type_name()
            );
            assert!(
                descriptor
                    .fragment_shader()
                    .is_some_and(|shader| shader.contains("fn fullscreen_vs")
                        && shader.contains("fn fragment_main")),
                "{} is missing the portable entry points",
                descriptor.type_name()
            );
        }
    }
}
