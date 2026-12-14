// Shared PBR and legacy-diffuse lighting helpers for `spatial.wgsl` and `spatial_mesh.wgsl`.

fn spatial_legacy_diffuse(base_srgb: vec3f, n: vec3f, light_dir: vec3f, two_sided: bool) -> vec3f {
    let ndl = dot(n, light_dir);
    let lit = select(max(0., ndl), abs(ndl), two_sided);
    let shade = pow(0.4 + 0.6 * lit, 1. / 2.2);
    return base_srgb * shade;
}

fn spatial_rim_tint(base_lin: vec3f, base_mix: f32) -> vec3f {
    return mix(
        vec3f(0.68, 0.84, 1.0),
        min(base_lin * 1.4 + vec3f(0.18), vec3f(1.)),
        base_mix,
    );
}

fn spatial_pbr_linear(
    base_lin: vec3f,
    n: vec3f,
    light_dir: vec3f,
    v: vec3f,
    ndv: f32,
    two_sided: bool,
    metallic: f32,
    roughness: f32,
    rim_tint: vec3f,
    fresnel: f32,
    total_emissive: f32,
    refl_y_sign: f32,
) -> vec3f {
    let ndl = dot(n, light_dir);
    let lit = select(max(0., ndl), abs(ndl), two_sided);

    // Subtle cool studio fill light opposite the key light for shadow dimensionality.
    let fill_dir = normalize(vec3f(-light_dir.x * 0.85, 0.42 * refl_y_sign, 0.58));
    let ndf = dot(n, fill_dir);
    let fill_lit = select(max(0., ndf), abs(ndf), two_sided);

    let h_raw = light_dir + v;
    let h = h_raw / max(length(h_raw), 1e-6);
    let ndh_raw = dot(n, h);
    let ndh = select(max(0., ndh_raw), abs(ndh_raw), two_sided);

    let m = clamp(metallic, 0., 1.);
    let r = clamp(roughness, 0.04, 1.);
    let smoothness = 1. - r;
    let smooth2 = smoothness * smoothness;
    // Physically grounded Schlick F0 & roughness-energy falloff:
    // dielectrics (m=0) have subtle 4% F0 without a harsh plastic dot; high metallic keeps sharp mirror glints.
    let f0 = mix(vec3f(0.04), base_lin * 0.88 + vec3f(0.12), m);
    let one_minus_ndh = clamp(1.0 - ndh, 0.0, 1.0);
    let om2 = one_minus_ndh * one_minus_ndh;
    let spec_fresnel = f0 + (vec3f(1.0) - f0) * (om2 * om2 * one_minus_ndh);
    let shininess = mix(mix(6., 48., smooth2), mix(16., 240., smooth2), m);
    let spec_gate = smoothstep(0., 0.12, lit);
    let spec_energy = mix(0.32, 1.85, m) * smooth2;
    let spec_lobe = pow(ndh, shininess) * spec_energy * spec_gate;

    let diff_weight = mix(0.20 + 0.78 * lit, 0.06 + 0.28 * lit, m);
    let fill_bounce = vec3f(0.10, 0.16, 0.28) * fill_lit * mix(0.32, 0.14, m);
    let env_scale = m * (0.20 + 0.65 * smoothness);
    var env_term = vec3f(0.0);
    if env_scale > 0.001 {
        let refl_y = clamp((2. * ndv * n.y - v.y) * refl_y_sign, -1., 1.);
        let oh = 1. - abs(refl_y);
        let horizon = oh * oh * oh;
        let env_sky = mix(vec3f(0.04, 0.06, 0.12), vec3f(0.65, 0.75, 0.92), smoothstep(-0.3, 0.85, refl_y))
            + vec3f(0.20, 0.24, 0.34) * horizon;
        env_term = base_lin * env_sky * env_scale;
    }

    return base_lin * diff_weight
        + base_lin * fill_bounce
        + spec_fresnel * spec_lobe
        + env_term
        + rim_tint * fresnel
        + base_lin * (total_emissive * 1.25);
}

fn spatial_tonemap_srgb(linear: vec3f) -> vec3f {
    let mapped = clamp(
        linear / (vec3f(1.) + 0.22 * max(linear, vec3f(0.))),
        vec3f(0.),
        vec3f(1.),
    );
    return pow(mapped, vec3f(1. / 2.2));
}
