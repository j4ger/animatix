struct Params {
    material: vec4f,
    surface: vec4f,
    sections: array<vec4f, 4>,
    extra: vec4f,
    wireframe_color: vec4f,
    section_cap_color: vec4f,
}
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var base_color: texture_2d<f32>;
@group(0) @binding(2) var base_sampler: sampler;

struct Crop {
    x: vec4f,
    y: vec4f,
}
@group(0) @binding(3) var<uniform> crop: Crop;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) normal: vec3f,
    @location(1) uv: vec2f,
    @location(2) section_distance: vec4f,
    @location(3) model_pos: vec3f,
    @location(4) world_pos: vec3f,
    @location(5) world_normal: vec3f,
    @location(6) @interpolate(flat) color: vec4f,
    @location(7) @interpolate(flat) light: vec4f,
    @location(8) @interpolate(flat) view_dir: vec4f,
    @location(9) @interpolate(flat) world_view_dir: vec3f,
}
@vertex fn vs(
    @location(0) pos: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) row_x: vec4f,
    @location(4) row_y: vec4f,
    @location(5) row_z: vec4f,
    @location(6) row_w: vec4f,
    @location(7) world_x: vec4f,
    @location(8) world_y: vec4f,
    @location(9) world_z: vec4f,
    @location(10) color: vec4f,
    @location(11) light: vec4f,
    @location(12) view_dir: vec4f,
) -> Vertex {
    let p = vec4f(pos, 1.);
    let world_view_dir = vec3f(
        dot(world_x.xyz, view_dir.xyz),
        dot(world_y.xyz, view_dir.xyz),
        dot(world_z.xyz, view_dir.xyz),
    );
    return Vertex(
        vec4f(dot(row_x, p), dot(row_y, p), dot(row_z, p), dot(row_w, p)),
        normal,
        uv,
        vec4f(
            dot(params.sections[0], p),
            dot(params.sections[1], p),
            dot(params.sections[2], p),
            dot(params.sections[3], p)),
        pos,
        vec3f(dot(world_x, p), dot(world_y, p), dot(world_z, p)),
        vec3f(dot(world_x.xyz, normal), dot(world_y.xyz, normal), dot(world_z.xyz, normal)),
        color,
        light,
        view_dir,
        world_view_dir);
}

fn hash3(p: vec3f) -> f32 {
    let q = fract(p * vec3f(0.1031, 0.1030, 0.0973));
    let r = q + dot(q, q.yxz + vec3f(33.33));
    return fract((r.x + r.y) * r.z);
}

fn noise3(p: vec3f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec3f(3.) - 2. * f);
    let n000 = hash3(i + vec3f(0., 0., 0.));
    let n100 = hash3(i + vec3f(1., 0., 0.));
    let n010 = hash3(i + vec3f(0., 1., 0.));
    let n110 = hash3(i + vec3f(1., 1., 0.));
    let n001 = hash3(i + vec3f(0., 0., 1.));
    let n101 = hash3(i + vec3f(1., 0., 1.));
    let n011 = hash3(i + vec3f(0., 1., 1.));
    let n111 = hash3(i + vec3f(1., 1., 1.));
    let nx00 = mix(n000, n100, u.x);
    let nx10 = mix(n010, n110, u.x);
    let nx01 = mix(n001, n101, u.x);
    let nx11 = mix(n011, n111, u.x);
    let nxy0 = mix(nx00, nx10, u.y);
    let nxy1 = mix(nx01, nx11, u.y);
    return mix(nxy0, nxy1, u.z);
}

fn fbm3(p: vec3f) -> f32 {
    var v = 0.;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < 3; i = i + 1) {
        v += amp * noise3(q);
        q = q * 2.07 + vec3f(11.3, 7.1, 5.9);
        amp *= 0.5;
    }
    return v;
}

struct ArchPatternOut {
    albedo: vec3f,
    normal: vec3f,
    roughness: f32,
    metallic: f32,
}

fn eval_arch_pattern(
    pat: i32,
    model_pos: vec3f,
    n_in: vec3f,
    base_lin: vec3f,
    roughness: f32,
    metallic: f32,
    model_fw: f32,
    phase: f32,
) -> ArchPatternOut {
    let an = abs(n_in);
    var uv2 = model_pos.xy;
    var t_axis = vec3f(1.0, 0.0, 0.0);
    var b_axis = vec3f(0.0, 1.0, 0.0);
    if an.x >= an.y && an.x >= an.z {
        uv2 = model_pos.yz;
        t_axis = vec3f(0.0, 1.0, 0.0);
        b_axis = vec3f(0.0, 0.0, 1.0);
    } else if an.y >= an.z {
        uv2 = model_pos.xz;
        t_axis = vec3f(1.0, 0.0, 0.0);
        b_axis = vec3f(0.0, 0.0, 1.0);
    }

    var albedo = base_lin;
    var n = n_in;
    var r = roughness;
    var metal = metallic;

    if pat == 10 {
        // Wet asphalt: high-frequency aggregate grain + animated low-frequency puddle mask.
        let hi_fade = clamp(1.0 - model_fw * 0.45, 0.0, 1.0);
        let grain = noise3(model_pos * 0.42);
        let puddle_raw = fbm3(model_pos * 0.022 + vec3f(phase * 0.04, 0.0, 0.0));
        let puddle = smoothstep(0.46, 0.64, puddle_raw);
        let grain_mod = mix(0.84, 1.08, grain);
        albedo = albedo * mix(1.0, grain_mod, hi_fade * (1.0 - puddle * 0.75));
        albedo = albedo * mix(1.0, 0.72, puddle);
        let dry_r = max(r, 0.72);
        r = mix(dry_r, 0.07, puddle);
        let e = 0.25;
        let gx = noise3(model_pos * 0.42 + vec3f(e, 0.0, 0.0)) - noise3(model_pos * 0.42 - vec3f(e, 0.0, 0.0));
        let gy = noise3(model_pos * 0.42 + vec3f(0.0, e, 0.0)) - noise3(model_pos * 0.42 - vec3f(0.0, e, 0.0));
        let gz = noise3(model_pos * 0.42 + vec3f(0.0, 0.0, e)) - noise3(model_pos * 0.42 - vec3f(0.0, 0.0, e));
        let bump_w = 0.22 * hi_fade * (1.0 - puddle * 0.92);
        n = normalize(n + vec3f(gx, gy, gz) * bump_w);
    } else if pat == 11 {
        // Architectural tile: dominant-axis 2D grid, AA grout seams, per-tile tone variation & bevel.
        let scale = 0.06;
        let tc = uv2 * scale;
        let cell = floor(tc);
        let f = fract(tc);
        let tile_fw = max(model_fw * scale, 1e-4);
        let grout_w = 0.06;
        let dx = min(f.x, 1.0 - f.x);
        let dy = min(f.y, 1.0 - f.y);
        let edge = min(dx, dy);
        let grout = 1.0 - smoothstep(max(0.0, grout_w - tile_fw * 0.75), grout_w + tile_fw * 0.75, edge);
        let tile_hash = hash3(vec3f(cell, 1.7));
        let tile_var = mix(0.93, 1.05, tile_hash);
        albedo = mix(albedo * tile_var, albedo * 0.36, grout);
        r = mix(clamp(r, 0.14, 0.92), 0.94, grout);
        let bevel_w = 0.045;
        let bevel_aa = clamp(1.0 - tile_fw * 4.0, 0.0, 1.0);
        let bx = (1.0 - smoothstep(grout_w, grout_w + bevel_w, dx)) * select(1.0, -1.0, f.x < 0.5);
        let by = (1.0 - smoothstep(grout_w, grout_w + bevel_w, dy)) * select(1.0, -1.0, f.y < 0.5);
        n = normalize(n + (t_axis * bx + b_axis * by) * (0.28 * bevel_aa * (1.0 - grout * 0.5)));
    } else if pat == 12 {
        // Animated concentric raindrop ripples across 4 tiled layers on dominant 2D plane.
        let aa_fade = clamp(1.0 - model_fw * 0.08, 0.0, 1.0);
        var grad = vec2f(0.0, 0.0);
        var crest_sum = 0.0;
        for (var i = 0; i < 4; i = i + 1) {
            let fi = f32(i);
            let freq_grid = 0.045 + fi * 0.013;
            let p = uv2 * freq_grid + vec2f(fi * 3.17, fi * 5.41);
            let cell = floor(p);
            let local = fract(p) - 0.5;
            let h1 = hash3(vec3f(cell, fi * 13.7 + 1.3));
            let h2 = hash3(vec3f(cell, fi * 7.9 + 5.1));
            let h3 = hash3(vec3f(cell, fi * 19.3 + 9.7));
            let center = vec2f((h1 - 0.5) * 0.45, (h2 - 0.5) * 0.45);
            let delta = local - center;
            let d = length(delta);
            let life = fract(phase * (0.35 + fi * 0.08) + h3);
            let ring_r = life * 0.46;
            let env = (1.0 - life) * smoothstep(0.0, 0.08, life) * exp(-abs(d - ring_r) * 14.0);
            let wave_arg = (d - ring_r) * 52.0;
            let dir = delta / max(d, 1e-4);
            grad = grad + dir * (cos(wave_arg) * env);
            crest_sum = crest_sum + max(0.0, sin(wave_arg)) * env;
        }
        n = normalize(n + (t_axis * grad.x + b_axis * grad.y) * (0.28 * aa_fade));
        r = min(r, 0.14);
        albedo = albedo * (1.0 + clamp(crest_sum * 0.14 * aa_fade, 0.0, 0.18));
    }

    return ArchPatternOut(albedo, n, r, metal);
}

fn shade_material(
    base: vec3f,
    normal: vec3f,
    model_pos: vec3f,
    world_pos: vec3f,
    world_normal: vec3f,
    world_view_dir: vec3f,
    uv: vec2f,
    light_dir: vec3f,
    view_dir: vec3f,
    two_sided: bool,
    metallic: f32,
    roughness: f32,
    rim: f32,
    emissive: f32,
    pattern_id: f32,
    pattern_phase: f32,
    section_edge: f32,
    uv_fw: vec2f,
    model_fw: f32,
    shadow: f32,
    frag_depth: f32,
    inv_w: f32,
) -> vec4f {
    let len = length(normal);
    if len <= 1e-6 {
        return vec4f(base, 1.0);
    }
    var n = normal / len;
    var base_srgb = clamp(base, vec3f(0.), vec3f(1.));
    var r = clamp(roughness, 0.04, 1.);

    let has_pl = spatial_has_point_lights();
    let has_fog = spatial_has_fog();
    // Legacy pure-Lambertian path when all extended material parameters are at default.
    if metallic <= 0.0 && roughness >= 0.999 && rim <= 0.0 && emissive <= 0.0 && pattern_id < 0.5 && section_edge <= 0.0 && lighting_profile.shadow_ao.w < 0.5 && !has_pl && !has_fog {
        return vec4f(spatial_legacy_diffuse(base_srgb, n, light_dir, two_sided, shadow), 1.0);
    }

    // Procedural 3D surface texture & micro-bump perturbation (seamless in model space).
    let pat = i32(round(pattern_id));
    if pat == 1 {
        // Brushed lathe metal: fine circumferential & axial micro-grooves with procedural mip-fade.
        let hi_fade = clamp(1.0 - model_fw * 14.0, 0.15, 1.0);
        let radial = length(model_pos.xy);
        let band = sin(radial * 48.0 + model_pos.z * 62.0 + noise3(model_pos * 12.0) * 3.2);
        let micro = noise3(vec3f(model_pos.x * 24.0, model_pos.y * 24.0, model_pos.z * 6.0)) - 0.5;
        let groove = (band * 0.5 + micro * 0.6) * hi_fade;
        base_srgb = clamp(base_srgb * (1.0 + groove * 0.085), vec3f(0.), vec3f(1.));
        r = clamp(r + groove * 0.075, 0.05, 0.98);
        let bump = vec3f(
            cos(radial * 48.0) * 0.055,
            sin(model_pos.z * 62.0) * 0.055,
            micro * 0.045,
        ) * hi_fade;
        n = normalize(n + bump);
    } else if pat == 2 {
        // Volcanic obsidian / cast mineral micro-grain with procedural mip-fade.
        let hi_fade = clamp(1.0 - model_fw * 12.0, 0.18, 1.0);
        let g1 = fbm3(model_pos * 14.0);
        let g2 = noise3(model_pos * 34.0);
        let grain = ((g1 * 0.65 + g2 * 0.35) - 0.5) * hi_fade;
        base_srgb = clamp(base_srgb * (1.0 + grain * 0.16), vec3f(0.), vec3f(1.));
        r = clamp(r + grain * 0.14, 0.06, 0.98);
        let gx = noise3(model_pos * 22.0 + vec3f(0.15, 0., 0.)) - noise3(model_pos * 22.0 - vec3f(0.15, 0., 0.));
        let gy = noise3(model_pos * 22.0 + vec3f(0., 0.15, 0.)) - noise3(model_pos * 22.0 - vec3f(0., 0.15, 0.));
        let gz = noise3(model_pos * 22.0 + vec3f(0., 0., 0.15)) - noise3(model_pos * 22.0 - vec3f(0., 0., 0.15));
        n = normalize(n + vec3f(gx, gy, gz) * (0.18 * hi_fade));
    } else if pat == 3 && !two_sided {
        // Engraved celestial meridian / latitude grid with angular fwidth AA and polar moire fade.
        let plen = max(length(model_pos), 1e-4);
        let u_dir = model_pos / plen;
        let lat_rad = asin(clamp(u_dir.y, -1., 1.));
        let lat = lat_rad * (6.0 / 3.14159265);
        let lon = atan2(u_dir.z, u_dir.x) * (6.0 / 3.14159265);
        let ang_fw = (model_fw / plen) * (6.0 / 3.14159265);
        let fw_lat = max(ang_fw * 1.25, 0.012);
        let fw_lon = max((ang_fw / max(cos(lat_rad), 0.12)) * 1.25, 0.012);
        let half_w = 0.028;
        let d_lat = abs(fract(lat + 0.5) - 0.5);
        let d_lon = abs(fract(lon + 0.5) - 0.5);
        let l_lat = (1.0 - smoothstep(max(0.0, half_w - fw_lat * 0.5), half_w + fw_lat * 0.5, d_lat))
            * clamp((2.0 * half_w) / max(fw_lat * 0.85, 2.0 * half_w), 0.20, 1.0);
        let l_lon = (1.0 - smoothstep(max(0.0, half_w - fw_lon * 0.5), half_w + fw_lon * 0.5, d_lon))
            * clamp((2.0 * half_w) / max(fw_lon * 0.85, 2.0 * half_w), 0.15, 1.0);
        let line = max(l_lat, l_lon);
        base_srgb = mix(base_srgb, clamp(base_srgb * 1.45 + vec3f(0.14, 0.11, 0.05), vec3f(0.), vec3f(1.)), line * 0.55);
        r = clamp(r - line * 0.15, 0.05, 0.98);
    } else if pat == 4 {
        // Flowing 3D marble / mineral veining.
        let warp = fbm3(model_pos * 3.8);
        let vein = abs(sin((model_pos.x * 4.5 + model_pos.y * 3.2 + warp * 5.2)));
        let ridge = pow(1.0 - vein, 5.0);
        base_srgb = mix(base_srgb * (0.88 + 0.22 * warp), clamp(base_srgb * 1.65 + vec3f(0.18, 0.14, 0.09), vec3f(0.), vec3f(1.)), ridge * 0.52);
        r = clamp(r - ridge * 0.14, 0.05, 0.98);
    }
    var pat_alpha = 1.0;
    var pat_emissive_boost = 0.0;
    if pat == 3 && two_sided {
        // Anisotropic screen-space fwidth anti-aliased holographic spacetime grid.
        let grid_freq = 12.0;
        let fw = max(uv_fw * grid_freq, vec2f(1e-4));
        let gx = abs(fract(uv.x * grid_freq + 0.5) - 0.5);
        let gy = abs(fract(uv.y * grid_freq + 0.5) - 0.5);
        let half_w = 0.036;
        let aa_x = max(fw.x * 1.25, 0.012);
        let aa_y = max(fw.y * 1.25, 0.012);
        let lx = (1.0 - smoothstep(max(0.0, half_w - aa_x * 0.5), half_w + aa_x * 0.5, gx))
            * clamp((2.0 * half_w) / max(fw.x * 0.85, 2.0 * half_w), 0.25, 1.0);
        let ly = (1.0 - smoothstep(max(0.0, half_w - aa_y * 0.5), half_w + aa_y * 0.5, gy))
            * clamp((2.0 * half_w) / max(fw.y * 0.85, 2.0 * half_w), 0.25, 1.0);
        let gline = max(lx, ly);
        let radial = length((uv - vec2f(0.5, 0.5)) * 2.0);
        let edge_fade = 1.0 - smoothstep(0.58, 0.98, radial);
        let ripple = 0.85 + 0.15 * sin((radial * 4.0 - pattern_phase * 2.0) * 3.14159265);
        pat_alpha = mix(0.05, 0.86, gline) * edge_fade;
        pat_emissive_boost = gline * 0.78 * ripple * edge_fade;
        base_srgb = mix(base_srgb * 0.38, clamp(base_srgb * 1.48 + base_srgb * base_srgb * 0.30, vec3f(0.), vec3f(1.)), gline);
    } else if pat == 5 {
        // Comet-tail longitudinal fade + incandescent head flare + subtle plasma flow along curve UV.x.
        let u = clamp(uv.x, 0.0, 1.0);
        let tail = smoothstep(0.0, 0.30, u) * pow(u, 1.85);
        let head = pow(u, 6.0);
        let shimmer = 0.88 + 0.12 * sin((uv.x * 4.0 - pattern_phase * 2.0) * 6.2831853);
        pat_alpha = tail;
        pat_emissive_boost = (tail * 0.40 * shimmer) + head * 2.10;
        base_srgb = mix(base_srgb * 0.70, clamp(base_srgb * 1.35 + vec3f(0.38, 0.34, 0.26), vec3f(0.), vec3f(1.)), head);
    } else if pat == 6 {
        // Precision astrolabe dashed graduation ticks with screen-space fwidth AA.
        let phase = fract((uv.x - pattern_phase) * 22.0);
        let p_fw = max(uv_fw.x * 22.0 * 1.25, 0.02);
        let duty = 0.43;
        let raw_dash = smoothstep(0.0, p_fw, phase)
            * (1.0 - smoothstep(max(p_fw, duty - p_fw * 0.5), min(1.0, duty + p_fw * 0.5), phase));
        let dash = mix(raw_dash, duty, clamp((p_fw - 0.35) * 1.8, 0.0, 1.0));
        pat_alpha = dash * 0.80;
        pat_emissive_boost = dash * 0.26;
    } else if pat == 7 {
        // Low-key orbital filament carrying flowing harmonic energy pulse packets.
        let wave = pow(0.5 + 0.5 * cos((uv.x - pattern_phase) * 18.849556), 10.0);
        pat_alpha = mix(0.30, 0.96, wave);
        pat_emissive_boost = wave * 1.65;
        base_srgb = mix(base_srgb * 0.65, clamp(base_srgb * 1.4 + vec3f(0.28, 0.28, 0.28), vec3f(0.), vec3f(1.)), wave);
    } else if pat == 8 {
        // Boiling stellar photosphere: 3D convective granulation + physical limb darkening.
        let vlen_s = max(length(view_dir), 1e-6);
        let ndv_s = clamp(dot(n, view_dir / vlen_s), 0.0, 1.0);
        let drift = vec3f(pattern_phase * 0.45, -pattern_phase * 0.32, pattern_phase * 0.28);
        let gran1 = fbm3(model_pos * 5.2 + drift);
        let gran2 = noise3(model_pos * 13.5 - drift * 1.6);
        let cell = clamp(gran1 * 0.68 + gran2 * 0.32, 0.0, 1.0);
        // Physical limb darkening: hot incandescent core, deeper fiery chromosphere toward silhouette
        let limb = mix(0.42, 1.0, pow(ndv_s, 0.55));
        let core_hot = pow(ndv_s, 1.6) * (0.45 + 0.55 * cell);
        let sunspot = smoothstep(0.22, 0.58, cell);
        let cool_rim = base_srgb * vec3f(0.82, 0.44, 0.24);
        let hot_core = clamp(base_srgb * 1.35 + vec3f(0.32, 0.28, 0.22), vec3f(0.), vec3f(1.));
        base_srgb = mix(cool_rim, hot_core, clamp(limb * sunspot + core_hot * 0.35, 0.0, 1.0));
        r = 1.0;
        pat_emissive_boost = (0.35 + 0.65 * limb) * (0.65 + 0.55 * cell);
    } else if pat == 9 {
        // Charred dark volcanic crust fractured by incandescent magma fissures.
        let warp = fbm3(model_pos * 4.2 + vec3f(pattern_phase * 0.12, 0.0, 0.0));
        let vein1 = abs(sin(model_pos.x * 5.4 + model_pos.y * 3.8 + warp * 6.2));
        let vein2 = abs(sin(model_pos.y * 4.6 - model_pos.z * 5.2 + warp * 5.4));
        let crack = clamp(pow(1.0 - vein1, 7.5) + pow(1.0 - vein2, 8.5) * 0.75, 0.0, 1.0);
        let crust_grain = 0.78 + 0.22 * noise3(model_pos * 18.0);
        let dark_crust = base_srgb * (0.20 * crust_grain);
        let lava_core = clamp(base_srgb * 1.65 + vec3f(0.45, 0.22, 0.04), vec3f(0.), vec3f(1.));
        base_srgb = mix(dark_crust, lava_core, crack);
        r = mix(0.92, 0.45, crack);
        pat_emissive_boost = crack * 2.10;
    }

    if pat_alpha < 0.015 {
        return vec4f(0.0, 0.0, 0.0, 0.0);
    }

    var base_lin = pow(base_srgb, vec3f(2.2));
    var metal = metallic;
    if pat >= 10 {
        let arch = eval_arch_pattern(pat, model_pos, n, base_lin, r, metal, model_fw, pattern_phase);
        base_lin = arch.albedo;
        n = arch.normal;
        r = arch.roughness;
        metal = arch.metallic;
    }
    let vlen = max(length(view_dir), 1e-6);
    let v = view_dir / vlen;
    let ndv_raw = dot(n, v);
    let ndv = select(max(0., ndv_raw), abs(ndv_raw), two_sided);

    let rim_w = clamp(rim, 0., 2.);
    let em = clamp(emissive, 0., 3.);
    let fresnel = pow(clamp(1. - ndv, 0., 1.), 4.0) * rim_w;
    let rim_tint = spatial_rim_tint(base_lin, select(0.45, 0.85, pat == 8 || pat == 9));
    let cut_glow = vec3f(1.0, 0.58, 0.16) * (section_edge * 0.75);

    var linear: vec3f;
    if pat == 8 {
        linear = base_lin * (0.15 + (em + pat_emissive_boost) * 1.25)
            + rim_tint * fresnel
            + cut_glow;
    } else {
        linear = spatial_pbr_linear(
            base_lin,
            n,
            light_dir,
            v,
            ndv,
            two_sided,
            metal,
            r,
            rim_tint,
            rim_w,
            em + pat_emissive_boost,
            1.0,
            shadow,
        ) + spatial_eval_point_lights(
            base_lin,
            world_pos,
            world_normal,
            world_view_dir,
            two_sided,
            metal,
            r,
        ) + cut_glow;
    }
    if has_fog {
        linear = spatial_apply_fog(linear, frag_depth, inv_w, em + pat_emissive_boost);
    }
    return vec4f(spatial_tonemap_srgb(linear), pat_alpha);
}

@fragment fn fs(v: Vertex) -> @location(0) vec4f {
    // Measure the footprint on the actual raster grid before any lane is discarded.
    let uv_dx = dpdx(v.uv);
    let uv_dy = dpdy(v.uv);
    let uv_fw = abs(uv_dx) + abs(uv_dy);
    let model_fw = length(fwidth(v.model_pos));
    let sec_fw = fwidth(v.section_distance);
    let inv_z_span = params.material.y;
    let pat_u_fallback = v.model_pos.z * inv_z_span + 0.5;
    let pat_u_fw_fallback = abs(fwidth(pat_u_fallback));
    let pat_uv = select(vec2f(pat_u_fallback, 0.5), v.uv, inv_z_span <= 0.0);
    let pat_uv_fw = select(vec2f(pat_u_fw_fallback, 0.01), uv_fw, inv_z_span <= 0.0);
    let wn_abs = abs(v.world_normal);
    var hatch_uv = v.world_pos.xy;
    if wn_abs.x >= wn_abs.y && wn_abs.x >= wn_abs.z {
        hatch_uv = v.world_pos.yz;
    } else if wn_abs.y >= wn_abs.z {
        hatch_uv = v.world_pos.xz;
    }
    let hatch_coord = (hatch_uv.x + hatch_uv.y) * 0.16;
    let hatch_fw = max(fwidth(hatch_coord), 0.02);
    if crop.x.w != 0.0 {
        let pixel = vec3f(v.position.xy, 1.0);
        let local = vec2f(dot(crop.x.xyz, pixel), dot(crop.y.xyz, pixel));
        if any(local < vec2f(0.0)) || any(local >= vec2f(1.0)) { discard; }
    }
    if any(v.section_distance < vec4f(-1e-5)) {
        discard;
    }
    let has_sec_style = v.view_dir.w > 0.5
        && (params.section_cap_color.a > 0.01 || params.extra.w > 0.5);
    var section_edge = 0.0;
    if v.view_dir.w > 0.5 && !has_sec_style {
        // Ignore section planes coplanar with the surface (e.g. generated section caps where
        // fwidth(section_distance) ≈ 0) so cap interiors keep their own material color & shading.
        var min_sec = 1e9;
        var min_sec_fw = 0.0;
        if sec_fw.x > 1e-4 && v.section_distance.x < min_sec { min_sec = v.section_distance.x; min_sec_fw = sec_fw.x; }
        if sec_fw.y > 1e-4 && v.section_distance.y < min_sec { min_sec = v.section_distance.y; min_sec_fw = sec_fw.y; }
        if sec_fw.z > 1e-4 && v.section_distance.z < min_sec { min_sec = v.section_distance.z; min_sec_fw = sec_fw.z; }
        if sec_fw.w > 1e-4 && v.section_distance.w < min_sec { min_sec = v.section_distance.w; min_sec_fw = sec_fw.w; }
        if min_sec_fw > 1e-4 {
            let edge_w = max(0.048, min_sec_fw * 1.5);
            section_edge = 1.0 - smoothstep(0.0, edge_w, max(min_sec, 0.0));
        }
    }
    var base = v.color.rgb;
    if params.material.x > 0. {
        let texel = textureSampleGrad(base_color, base_sampler, v.uv, uv_dx, uv_dy).rgb;
        base = base * texel;
    }
    var is_cut_surface = false;
    var is_cut_backface = false;
    if has_sec_style {
        let is_coplanar_cap = (sec_fw.x <= 1e-4 && abs(v.section_distance.x) < 0.02)
            || (sec_fw.y <= 1e-4 && abs(v.section_distance.y) < 0.02)
            || (sec_fw.z <= 1e-4 && abs(v.section_distance.z) < 0.02)
            || (sec_fw.w <= 1e-4 && abs(v.section_distance.w) < 0.02);
        is_cut_backface = params.material.z <= 0.5 && dot(v.normal, v.view_dir.xyz) < -0.02;
        is_cut_surface = is_coplanar_cap || is_cut_backface;
        if is_cut_surface {
            if params.section_cap_color.a > 0.01 {
                base = mix(base, params.section_cap_color.rgb, params.section_cap_color.a);
            }
            if params.extra.w > 0.5 {
                let h_dist = abs(fract(hatch_coord) - 0.5);
                let hatch_aa_fade = clamp(1.0 - (hatch_fw - 0.35) * 1.6, 0.0, 1.0);
                let hatch_line = (1.0 - smoothstep(
                    max(0.0, 0.11 - hatch_fw * 0.5),
                    0.11 + hatch_fw * 0.5,
                    h_dist,
                )) * hatch_aa_fade;
                let luma = dot(base, vec3f(0.299, 0.587, 0.114));
                let hatch_ink = select(
                    clamp(base * 0.48, vec3f(0.0), vec3f(1.0)),
                    clamp(base * 1.52 + vec3f(0.12), vec3f(0.0), vec3f(1.0)),
                    luma < 0.35,
                );
                base = mix(base, hatch_ink, hatch_line * 0.72);
            }
        }
    }
    var wire_a = 0.0;
    if params.extra.y > 0.0 && params.extra.z > 0.0 && params.wireframe_color.a > 0.0 {
        let cells = params.extra.z;
        let u_cell = v.uv.x * cells;
        let v_cell = v.uv.y * cells;
        let fw_u = max(length(vec2f(uv_dx.x, uv_dy.x)) * cells, 1e-6);
        let fw_v = max(length(vec2f(uv_dx.y, uv_dy.y)) * cells, 1e-6);
        let px_u = abs(fract(u_cell + 0.5) - 0.5) / fw_u;
        let px_v = abs(fract(v_cell + 0.5) - 0.5) / fw_v;
        let width_px = params.extra.y;
        let eff_half = max(width_px * 0.5, 0.5);
        let subpx_gain = min(width_px, 1.0);
        let graze_u = clamp((1.0 / fw_u - width_px) * 0.5, 0.18, 1.0);
        let graze_v = clamp((1.0 / fw_v - width_px) * 0.5, 0.18, 1.0);
        let cov_u = (1.0 - smoothstep(eff_half - 0.5, eff_half + 0.5, px_u)) * subpx_gain * graze_u;
        let cov_v = (1.0 - smoothstep(eff_half - 0.5, eff_half + 0.5, px_v)) * subpx_gain * graze_v;
        wire_a = clamp(params.wireframe_color.a * max(cov_u, cov_v), 0.0, 1.0);
    }

    let shade_normal = select(v.normal, -v.normal, is_cut_backface);
    let wn_len = length(v.world_normal);
    let wn_raw = select(vec3f(0.0, 0.0, 1.0), v.world_normal / wn_len, wn_len > 1e-6);
    let wn = select(wn_raw, -wn_raw, is_cut_backface);
    var shadow = 1.0;
    if v.light.w > 0.0 {
        var shadow_n = wn;
        if params.material.z > 0.0 && dot(shadow_n, -shadow_uniform.light_vp_z.xyz) < 0.0 {
            shadow_n = -shadow_n;
        }
        shadow = sample_shadow_pcf(v.world_pos, shadow_n);
    }
    let world_view_dir = v.world_view_dir;
    if wire_a <= 0.0 {
        if v.light.w > 0. {
            let lit = shade_material(
                base,
                shade_normal,
                v.model_pos,
                v.world_pos,
                wn,
                world_view_dir,
                pat_uv,
                v.light.xyz,
                v.view_dir.xyz,
                params.material.z > 0.,
                params.material.w,
                params.surface.x,
                params.surface.y,
                params.surface.z,
                params.surface.w,
                params.extra.x,
                section_edge,
                pat_uv_fw,
                model_fw,
                shadow,
                v.position.z,
                v.position.w,
            );
            let base_a = clamp(v.color.a * lit.a, 0.0, 1.0);
            let out_a = spatial_glass_alpha(
                base_a,
                shade_normal,
                v.view_dir.xyz,
                params.material.z > 0.,
                params.surface.x,
                params.material.w,
            );
            if out_a < 0.015 {
                discard;
            }
            // Spatial depth buffer composites as premultiplied RGBA over the 2D backdrop.
            let pm_rgb = floor(clamp(lit.rgb * out_a, vec3f(0.), vec3f(1.)) * 255.) / 255.;
            return vec4f(pm_rgb, out_a);
        }
        if v.color.a < 0.015 {
            discard;
        }
        if params.material.x > 0. {
            let pm = floor(clamp(base * v.color.a, vec3f(0.), vec3f(1.)) * 255.) / 255.;
            return vec4f(pm, v.color.a);
        }
        return vec4f(v.color.rgb * v.color.a, v.color.a);
    }

    var fill_rgb = base;
    var fill_a = clamp(v.color.a, 0.0, 1.0);
    if fill_a > 0.0 && v.light.w > 0. {
        let lit = shade_material(
            base,
            shade_normal,
            v.model_pos,
            v.world_pos,
            wn,
            world_view_dir,
            pat_uv,
            v.light.xyz,
            v.view_dir.xyz,
            params.material.z > 0.,
            params.material.w,
            params.surface.x,
            params.surface.y,
            params.surface.z,
            params.surface.w,
            params.extra.x,
            section_edge,
            pat_uv_fw,
            model_fw,
            shadow,
            v.position.z,
            v.position.w,
        );
        fill_rgb = lit.rgb;
        fill_a = spatial_glass_alpha(
            clamp(fill_a * lit.a, 0.0, 1.0),
            shade_normal,
            v.view_dir.xyz,
            params.material.z > 0.,
            params.surface.x,
            params.material.w,
        );
    }
    let out_a = wire_a + fill_a * (1.0 - wire_a);
    if out_a < 0.015 {
        discard;
    }
    let wire_rgb = clamp(params.wireframe_color.rgb, vec3f(0.), vec3f(1.));
    let pm_rgb = floor(clamp(wire_rgb * wire_a + fill_rgb * fill_a * (1.0 - wire_a), vec3f(0.), vec3f(1.)) * 255.) / 255.;
    return vec4f(pm_rgb, out_a);
}
