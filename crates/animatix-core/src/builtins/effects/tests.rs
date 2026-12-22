use crate::effect::{Effect, EffectParamKind, EffectParamSpec, EffectParamValue, EffectParams};

use super::*;

/// Every parameter the built-in effects author, with the effect's name on
/// it. Adding an effect file without adding its table here is a test
/// failure on purpose: this is the only place the whole set is enumerable,
/// and it is what the raster-scaling guard below reads.
fn all_params() -> Vec<(&'static str, &'static [EffectParamSpec])> {
    vec![
        ("Bloom", bloom::BLOOM_PARAMS),
        ("Blur", blur::BLUR_PARAMS),
        ("ChromaKey", chroma_key::CHROMA_KEY_PARAMS),
        ("ChromaticAberration", chromatic_aberration::CHROMATIC_ABERRATION_PARAMS),
        ("ColorGrade", color_grade::COLOR_GRADE_PARAMS),
        ("DropShadow", drop_shadow::DROP_SHADOW_PARAMS),
        ("Duotone", duotone::DUOTONE_PARAMS),
        ("Edge", edge::EDGE_PARAMS),
        ("Grain", grain::GRAIN_PARAMS),
        ("LensDistortion", lens_distortion::LENS_DISTORTION_PARAMS),
        ("Levels", levels::LEVELS_PARAMS),
        ("MotionBlur", motion_blur::MOTION_BLUR_PARAMS),
        ("Outline", outline::OUTLINE_PARAMS),
        ("Pattern", pattern::PATTERN_PARAMS),
        ("Pixelate", pixelate::PIXELATE_PARAMS),
        ("Posterize", posterize::POSTERIZE_PARAMS),
        ("Sharpen", sharpen::SHARPEN_PARAMS),
        ("Vignette", vignette::VIGNETTE_PARAMS),
        ("Wave", wave::WAVE_PARAMS),
    ]
}

/// Bloom's identity is "do nothing": intensity 0 contributes no light back
/// onto the pre-chain original, so a bare `Bloom` stage is skipped.
#[test]
fn bloom_intensity_identity_is_zero() {
    let intensity = bloom::BLOOM_PARAMS
        .iter()
        .find(|p| p.name == "intensity")
        .expect("Bloom.intensity is gone");
    assert!(
        matches!(
            intensity.identity,
            crate::effect::EffectParamValue::F32(value) if value == 0.0
        ),
        "Bloom.intensity identity must be 0 (got {:?})",
        intensity.identity
    );
}

#[test]
fn grain_at_zero_amount_is_identity_even_with_texture_settings() {
    let mut params = EffectParams {
        values: vec![
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(8.0),
            EffectParamValue::Bool(true),
            EffectParamValue::Bool(false),
            EffectParamValue::F32(6.0),
        ],
    };
    assert!(grain::GRAIN.is_identity(&params));
    params.values[0] = EffectParamValue::F32(0.01);
    assert!(!grain::GRAIN.is_identity(&params));
}

/// `threshold` is a gate, not an amount: its identity is 0 (the gate is off),
/// it lands at byte 8 of the 16-byte author uniform, and it is dimensionless.
#[test]
fn bloom_threshold_identity_is_zero_at_offset_eight() {
    let threshold = bloom::BLOOM_PARAMS
        .iter()
        .find(|p| p.name == "threshold")
        .expect("Bloom.threshold is gone");
    assert_eq!(threshold.kind, EffectParamKind::F32);
    assert_eq!((threshold.offset, threshold.size), (8, 4));
    assert!(!threshold.is_pixel(), "threshold is a luma fraction, not scene pixels");
    assert!(
        matches!(threshold.identity, EffectParamValue::F32(value) if value == 0.0),
        "Bloom.threshold identity must be 0 (got {:?})",
        threshold.identity
    );
    assert_eq!(
        bloom::BLOOM.author_uniform_size(),
        16,
        "adding threshold must not grow Bloom's author uniform past 16 bytes"
    );
}

/// `pack` has to put every authored value where the WGSL struct reads it. The
/// threshold's home is byte 8, after intensity and keep, inside the same
/// one-vec4 uniform.
#[test]
fn bloom_pack_writes_threshold_at_offset_eight() {
    let params = EffectParams {
        values: vec![
            EffectParamValue::F32(0.8),
            EffectParamValue::F32(1.0),
            EffectParamValue::F32(0.55),
        ],
    };
    let mut out = vec![0xffu8; bloom::BLOOM.author_uniform_size() as usize];
    bloom::BLOOM.pack(&params, &mut out);

    assert_eq!(out.len(), 16);
    assert_eq!(&out[0..4], &0.8f32.to_le_bytes(), "intensity lives at offset 0");
    assert_eq!(&out[4..8], &1.0f32.to_le_bytes(), "keep lives at offset 4");
    assert_eq!(&out[8..12], &0.55f32.to_le_bytes(), "threshold must be written at offset 8");
    assert_eq!(&out[12..16], &[0, 0, 0, 0], "pack must clear the struct padding");
}

/// The threshold has to be enforced in the shader, not merely declared: the
/// glow is gated by the running result's luma through `smoothstep`, and the
/// `select` guard keeps threshold 0 pixel-identical to the old behaviour.
#[test]
fn bloom_shader_gates_the_glow_by_threshold_and_luma() {
    let wgsl = bloom::BLOOM.fragment_shader().expect("Bloom fragment shader");
    assert!(wgsl.contains("threshold: f32"), "BloomParams must declare threshold");
    assert!(wgsl.contains("params.threshold"), "the shader must read params.threshold");
    assert!(
        wgsl.contains("let luma = dot(glow.rgb,"),
        "the gate must measure the glow's luma"
    );
    assert!(
        wgsl.contains("smoothstep(")
            && wgsl.contains("soft_knee")
            && wgsl.contains("filmic_shoulder"),
        "the gate must soften in over a soft knee and apply filmic shoulder rolloff"
    );
    assert!(
        wgsl.contains("threshold > 0.0"),
        "threshold 0 must bypass the gate and preserve the old bloom"
    );
}

fn apply_color_matrix(m: &[[f32; 4]; 4], rgba: [f32; 4]) -> [f32; 4] {
    let mut out = [0.0; 4];
    for i in 0..4 {
        out[i] = m[i][0] * rgba[0] + m[i][1] * rgba[1] + m[i][2] * rgba[2] + m[i][3] * rgba[3];
    }
    out
}

#[test]
fn color_grade_invert_identity_full_and_midpoint() {
    let color = [0.2, 0.4, 0.85, 1.0];

    // invert = 0.0 is identity
    let m0 = color_grade::compose_color_matrix_with_invert(1.0, 1.0, 1.0, 0.0, 0.0, 0.0);
    let r0 = apply_color_matrix(&m0, color);
    for i in 0..4 {
        assert!((r0[i] - color[i]).abs() < 1e-6, "invert=0 channel {i} mismatch: {r0:?}");
    }
    let id_params = EffectParams {
        values: vec![
            EffectParamValue::F32(1.0),
            EffectParamValue::F32(1.0),
            EffectParamValue::F32(1.0),
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(0.0),
        ],
    };
    assert!(color_grade::COLOR_GRADE.is_identity(&id_params));

    // invert = 1.0 gives full RGB inversion (1 - c), preserving alpha
    let m1 = color_grade::compose_color_matrix_with_invert(1.0, 1.0, 1.0, 0.0, 0.0, 1.0);
    let r1 = apply_color_matrix(&m1, color);
    let expected1 = [0.8, 0.6, 0.15, 1.0];
    for i in 0..4 {
        assert!((r1[i] - expected1[i]).abs() < 1e-6, "invert=1 channel {i} mismatch: {r1:?}");
    }

    // invert = 0.5 collapses any opaque colour to 0.5 mid-grey
    let m_half = color_grade::compose_color_matrix_with_invert(1.0, 1.0, 1.0, 0.0, 0.0, 0.5);
    let r_half = apply_color_matrix(&m_half, color);
    let expected_half = [0.5, 0.5, 0.5, 1.0];
    for i in 0..4 {
        assert!(
            (r_half[i] - expected_half[i]).abs() < 1e-6,
            "invert=0.5 channel {i} mismatch: {r_half:?}"
        );
    }

    // pack writes the inverted matrix into the 64-byte uniform buffer
    let inv_params = EffectParams {
        values: vec![
            EffectParamValue::F32(1.0),
            EffectParamValue::F32(1.0),
            EffectParamValue::F32(1.0),
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(1.0),
        ],
    };
    assert!(!color_grade::COLOR_GRADE.is_identity(&inv_params));
    let mut out = vec![0xffu8; color_grade::COLOR_GRADE.author_uniform_size() as usize];
    color_grade::COLOR_GRADE.pack(&inv_params, &mut out);
    assert_eq!(&out[0..4], &(-1.0f32).to_le_bytes(), "m0.x should be -1.0 at invert=1.0");
    assert_eq!(&out[12..16], &1.0f32.to_le_bytes(), "m0.w should be 1.0 at invert=1.0");
}

#[test]
fn pixelate_identity_packing_support_and_shader() {
    let mut params = EffectParams {
        values: vec![
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(0.5),
            EffectParamValue::F32(0.4),
            EffectParamValue::F32(0.08),
            EffectParamValue::F32(0.3),
            EffectParamValue::F32(7.0),
        ],
    };
    assert!(pixelate::PIXELATE.is_identity(&params));
    assert_eq!(pixelate::PIXELATE.support(&params), 0.0);

    params.values[0] = EffectParamValue::F32(1.0);
    assert!(pixelate::PIXELATE.is_identity(&params));

    params.values[0] = EffectParamValue::F32(12.0);
    assert!(!pixelate::PIXELATE.is_identity(&params));
    assert_eq!(pixelate::PIXELATE.support(&params), 12.0);

    assert_eq!(pixelate::PIXELATE.author_uniform_size(), 32);
    let mut out = vec![0xffu8; pixelate::PIXELATE.author_uniform_size() as usize];
    pixelate::PIXELATE.pack(&params, &mut out);
    assert_eq!(&out[0..4], &12.0f32.to_le_bytes());
    assert_eq!(&out[4..8], &0.5f32.to_le_bytes());
    assert_eq!(&out[8..12], &0.4f32.to_le_bytes());
    assert_eq!(&out[12..16], &0.08f32.to_le_bytes());
    assert_eq!(&out[16..20], &0.3f32.to_le_bytes());
    assert_eq!(&out[20..24], &7.0f32.to_le_bytes());
    assert_eq!(&out[24..32], &[0u8; 8], "pack must zero trailing struct padding");

    let wgsl = pixelate::PIXELATE.fragment_shader().expect("Pixelate fragment shader");
    assert!(wgsl.contains("struct PixelateParams"));
    assert!(wgsl.contains("params.size <= 1.0"));
    assert!(wgsl.contains("params.organic"));
    assert!(wgsl.contains("params.grid_opacity"));
    assert!(wgsl.contains("params.chroma_jitter"));
}

#[test]
fn outline_identity_packing_support_and_shader() {
    let mut params = EffectParams {
        values: vec![
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(1.0),
            EffectParamValue::Vec4([1.0, 0.25, 0.5, 0.8]),
        ],
    };
    assert!(outline::OUTLINE.is_identity(&params));
    assert_eq!(outline::OUTLINE.support(&params), 0.0);
    assert!(outline::OUTLINE.is_translation_invariant());

    params.values[0] = EffectParamValue::F32(3.2);
    params.values[1] = EffectParamValue::F32(2.1);
    assert!(!outline::OUTLINE.is_identity(&params));
    assert_eq!(outline::OUTLINE.support(&params), 6.0);

    // Zero opacity skips outline even when width/softness are positive.
    let mut zero_op = params.clone();
    zero_op.values[2] = EffectParamValue::F32(0.0);
    assert!(outline::OUTLINE.is_identity(&zero_op));

    assert_eq!(outline::OUTLINE.author_uniform_size(), 32);
    let mut out = vec![0xffu8; outline::OUTLINE.author_uniform_size() as usize];
    outline::OUTLINE.pack(&params, &mut out);
    assert_eq!(&out[0..4], &3.2f32.to_le_bytes());
    assert_eq!(&out[4..8], &2.1f32.to_le_bytes());
    assert_eq!(&out[8..12], &1.0f32.to_le_bytes());
    assert_eq!(&out[12..16], &[0u8; 4], "pack must zero padding before color");
    assert_eq!(&out[16..20], &1.0f32.to_le_bytes());
    assert_eq!(&out[20..24], &0.25f32.to_le_bytes());
    assert_eq!(&out[24..28], &0.5f32.to_le_bytes());
    assert_eq!(&out[28..32], &0.8f32.to_le_bytes());

    let wgsl = outline::OUTLINE.fragment_shader().expect("Outline fragment shader");
    assert!(wgsl.contains("struct OutlineParams"));
    assert!(wgsl.contains("smoothstep("));
    assert!(wgsl.contains("out_premul / out_alpha"));
}

#[test]
fn wave_identity_packing_support_and_shader() {
    let mut params = EffectParams {
        values: vec![
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(40.0),
            EffectParamValue::F32(1.5),
            EffectParamValue::F32(45.0),
            EffectParamValue::Bool(true),
            EffectParamValue::Vec2([0.25, 0.75]),
        ],
    };
    assert!(wave::WAVE.is_identity(&params));
    assert_eq!(wave::WAVE.support(&params), 0.0);
    assert!(!wave::WAVE.is_translation_invariant());
    assert_eq!(wave::WAVE.scene_point_param(), Some("center"));

    params.values[0] = EffectParamValue::F32(-5.2);
    assert!(!wave::WAVE.is_identity(&params));
    assert_eq!(wave::WAVE.support(&params), 6.0);

    assert_eq!(wave::WAVE.author_uniform_size(), 32);
    let mut out = vec![0xffu8; wave::WAVE.author_uniform_size() as usize];
    wave::WAVE.pack(&params, &mut out);
    assert_eq!(&out[0..4], &(-5.2f32).to_le_bytes());
    assert_eq!(&out[4..8], &40.0f32.to_le_bytes());
    assert_eq!(&out[8..12], &1.5f32.to_le_bytes());
    assert_eq!(&out[12..16], &45.0f32.to_le_bytes());
    assert_eq!(&out[16..20], &1u32.to_le_bytes());
    assert_eq!(&out[20..24], &[0u8; 4], "pack must zero padding before center");
    assert_eq!(&out[24..28], &0.25f32.to_le_bytes());
    assert_eq!(&out[28..32], &0.75f32.to_le_bytes());

    let wgsl = wave::WAVE.fragment_shader().expect("Wave fragment shader");
    assert!(wgsl.contains("struct WaveParams"));
    assert!(wgsl.contains("params.radial != 0u"));
    assert!(wgsl.contains("premul_sum / alpha_sum"));
}

#[test]
fn chroma_key_identity_packing_support_and_shader() {
    let mut params = EffectParams {
        values: vec![
            EffectParamValue::F32(0.0),
            EffectParamValue::F32(0.25),
            EffectParamValue::F32(0.1),
            EffectParamValue::F32(0.5),
            EffectParamValue::Vec4([0.0, 1.0, 0.0, 1.0]),
        ],
    };
    assert!(chroma_key::CHROMA_KEY.is_identity(&params));
    assert_eq!(chroma_key::CHROMA_KEY.support(&params), 0.0);
    assert!(chroma_key::CHROMA_KEY.is_translation_invariant());

    params.values[0] = EffectParamValue::F32(1.0);
    params.values[4] = EffectParamValue::Vec4([0.1, 0.9, 0.2, 1.0]);
    assert!(!chroma_key::CHROMA_KEY.is_identity(&params));
    assert_eq!(chroma_key::CHROMA_KEY.support(&params), 0.0);

    assert_eq!(chroma_key::CHROMA_KEY.author_uniform_size(), 32);
    let mut out = vec![0xffu8; chroma_key::CHROMA_KEY.author_uniform_size() as usize];
    chroma_key::CHROMA_KEY.pack(&params, &mut out);
    assert_eq!(&out[0..4], &1.0f32.to_le_bytes());
    assert_eq!(&out[4..8], &0.25f32.to_le_bytes());
    assert_eq!(&out[8..12], &0.1f32.to_le_bytes());
    assert_eq!(&out[12..16], &0.5f32.to_le_bytes());
    assert_eq!(&out[16..20], &0.1f32.to_le_bytes());
    assert_eq!(&out[20..24], &0.9f32.to_le_bytes());
    assert_eq!(&out[24..28], &0.2f32.to_le_bytes());
    assert_eq!(&out[28..32], &1.0f32.to_le_bytes());

    let wgsl = chroma_key::CHROMA_KEY.fragment_shader().expect("ChromaKey fragment shader");
    assert!(wgsl.contains("struct ChromaKeyParams"));
    assert!(wgsl.contains("rgb_to_cbcr"));
    assert!(wgsl.contains("smoothstep("));
    assert!(wgsl.contains("params.spill"));
}

/// A parameter measured in scene pixels has to shrink when the chain runs
/// below scene resolution, or the effect visually grows as the frame
/// shrinks. The renderer scales whatever is marked, so the mark has to be
/// deliberate — this pins the set, and the WGSL of each entry is why it is
/// on the list (`params.radius` / `params.offset` / `params.size` stepping
/// source pixels).
#[test]
fn pixel_unit_parameters_are_exactly_the_known_fourteen() {
    let mut marked: Vec<String> = all_params()
        .iter()
        .flat_map(|(effect, params)| {
            params
                .iter()
                .filter(|p| p.is_pixel())
                .map(move |p| format!("{effect}.{}", p.name))
        })
        .collect();
    marked.sort();
    assert_eq!(
        marked,
        vec![
            "Blur.radius",
            "ChromaticAberration.offset",
            "DropShadow.offset",
            "DropShadow.softness",
            "LensDistortion.amount",
            "MotionBlur.length",
            "Outline.softness",
            "Outline.width",
            "Pattern.size",
            "Pattern.spacing",
            "Pixelate.size",
            "Sharpen.radius",
            "Wave.amplitude",
            "Wave.wavelength",
        ]
    );
}

/// `Vignette.radius` and `Grain.seed` are unitless, so marking them by their
/// name would be wrong — they must stay untouched when the raster shrinks.
#[test]
fn normalized_lookalikes_are_not_marked_as_pixels() {
    for (effect, name) in [("Vignette", "radius"), ("Grain", "seed")] {
        let params = all_params()
            .into_iter()
            .find(|(e, _)| *e == effect)
            .unwrap_or_else(|| panic!("{effect} is not in the table list"))
            .1;
        let spec = params
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("{effect}.{name} is gone"));
        assert!(!spec.is_pixel(), "{effect}.{name} is a fraction, not scene pixels");
    }
}

/// `EffectContext` is host-owned: one declaration in
/// `effect_context.wgsl`, prepended to every built-in effect shader. A
/// per-file copy would drift from `EffectContextUniform` silently — the
/// shader compiles either way, but the host would write the wrong bytes.
#[test]
fn every_effect_embeds_the_shared_effect_context_once() {
    let shared = include_str!("effect_context.wgsl");
    assert_eq!(
        shared.matches("struct EffectContext").count(),
        1,
        "effect_context.wgsl must define EffectContext exactly once"
    );
    let expected_struct = "\
struct EffectContext {
    tex_size: vec2<u32>,
    _pad0: vec2<u32>,
    inv_size: vec2<f32>,
    _pad1: vec2<f32>,
    pass_index: u32,
    pass_count: u32,
    time_ms: f32,
    _pad2: f32,
}";
    assert!(
        shared.contains(expected_struct),
        "effect_context.wgsl must keep the host EffectContextUniform field layout"
    );

    assert!(
        !crate::builtins::EFFECTS.is_empty(),
        "the test must cover every built-in effect"
    );
    for effect in crate::builtins::EFFECTS {
        let name = effect.type_name();
        let wgsl = effect
            .fragment_shader()
            .unwrap_or_else(|| panic!("{name} has no fragment shader"));
        assert!(
            wgsl.starts_with(shared),
            "{name} must prepend effect_context.wgsl instead of declaring its own copy"
        );
        assert_eq!(
            wgsl.matches("struct EffectContext").count(),
            1,
            "{name} must contain exactly one EffectContext declaration"
        );
    }
}

#[test]
fn only_animated_grain_reports_uses_time_ms() {
    let shared = include_str!("effect_context.wgsl");
    for effect in crate::builtins::EFFECTS {
        let name = effect.type_name();
        let wgsl = effect.fragment_shader().expect("fragment shader");
        let body = wgsl.strip_prefix(shared).expect("shared context prefix");
        let shader_reads_time = body.contains("time_ms");

        let mut params = EffectParams {
            values: effect.params().iter().map(|spec| spec.identity).collect(),
        };
        if name == "Grain" {
            assert!(shader_reads_time, "Grain shader must read time_ms");
            assert!(!effect.uses_time_ms(&params), "identity Grain must not use time_ms");
            params.values[0] = EffectParamValue::F32(0.2);
            params.values[3] = EffectParamValue::Bool(false);
            assert!(!effect.uses_time_ms(&params), "static Grain must not use time_ms");
            params.values[3] = EffectParamValue::Bool(true);
            assert!(effect.uses_time_ms(&params), "animated Grain must use time_ms");
        } else {
            assert!(
                !shader_reads_time,
                "{name} reads time_ms in WGSL without overriding uses_time_ms"
            );
            assert!(!effect.uses_time_ms(&params), "{name} must not report uses_time_ms");
        }
    }
}

#[test]
fn pattern_identity_packing_and_clamping() {
    let identity = EffectParams {
        values: pattern::PATTERN.params().iter().map(|spec| spec.identity).collect(),
    };
    assert!(pattern::PATTERN.is_identity(&identity));
    assert_eq!(pattern::PATTERN.author_uniform_size(), 48);

    // Non-zero opacity activates the effect; out-of-range inputs are clamped cleanly.
    let params = EffectParams {
        values: vec![
            EffectParamValue::U32(9),
            EffectParamValue::F32(4.0),
            EffectParamValue::F32(0.05),
            EffectParamValue::F32(1.5),
            EffectParamValue::Vec4([0.2, 0.4, 0.6, 0.8]),
            EffectParamValue::F32(1.0),
        ],
    };
    assert!(!pattern::PATTERN.is_identity(&params));

    let mut out = vec![0xffu8; pattern::PATTERN.author_uniform_size() as usize];
    pattern::PATTERN.pack(&params, &mut out);
    assert_eq!(u32::from_le_bytes(out[0..4].try_into().unwrap()), 2, "kind clamps to 2");
    assert_eq!(
        f32::from_le_bytes(out[4..8].try_into().unwrap()),
        16.0,
        "spacing clamps >= 16.0"
    );
    assert_eq!(f32::from_le_bytes(out[8..12].try_into().unwrap()), 0.25, "size clamps >= 0.25");
    assert_eq!(
        f32::from_le_bytes(out[12..16].try_into().unwrap()),
        1.0,
        "opacity clamps <= 1.0"
    );
    assert_eq!(f32::from_le_bytes(out[16..20].try_into().unwrap()), 0.2);
    assert_eq!(f32::from_le_bytes(out[20..24].try_into().unwrap()), 0.4);
    assert_eq!(f32::from_le_bytes(out[24..28].try_into().unwrap()), 0.6);
    assert_eq!(f32::from_le_bytes(out[28..32].try_into().unwrap()), 0.8);
    assert_eq!(
        f32::from_le_bytes(out[32..36].try_into().unwrap()),
        2.0,
        "major_every clamps >= 2.0"
    );
    assert_eq!(&out[36..48], &[0u8; 12], "struct tail padding must be zeroed");

    let wgsl = pattern::PATTERN.fragment_shader().expect("Pattern fragment shader");
    assert!(wgsl.contains("struct PatternParams"));
    assert!(wgsl.contains("fwidth("));
    assert!(wgsl.contains("params.major_every"));

    // Identity edge cases: zero color alpha, negative opacity, and NaN inputs.
    let zero_alpha = EffectParams {
        values: vec![
            EffectParamValue::U32(0),
            EffectParamValue::F32(32.0),
            EffectParamValue::F32(f32::NAN),
            EffectParamValue::F32(0.2),
            EffectParamValue::Vec4([1.0, 1.0, 1.0, 0.0]),
            EffectParamValue::F32(4.0),
        ],
    };
    assert!(pattern::PATTERN.is_identity(&zero_alpha), "color.a == 0 is identity");
    let mut nan_out = vec![0u8; pattern::PATTERN.author_uniform_size() as usize];
    pattern::PATTERN.pack(&zero_alpha, &mut nan_out);
    assert_eq!(
        f32::from_le_bytes(nan_out[8..12].try_into().unwrap()),
        1.25,
        "NaN size falls back to DEFAULT_SIZE"
    );

    let nan_opacity = EffectParams {
        values: vec![
            EffectParamValue::U32(0),
            EffectParamValue::F32(32.0),
            EffectParamValue::F32(1.25),
            EffectParamValue::F32(f32::NAN),
            EffectParamValue::Vec4([1.0, 1.0, 1.0, 1.0]),
            EffectParamValue::F32(4.0),
        ],
    };
    assert!(pattern::PATTERN.is_identity(&nan_opacity), "NaN opacity is identity");
}
