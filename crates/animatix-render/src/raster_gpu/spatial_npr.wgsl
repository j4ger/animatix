// WebGL2-safe single Rgba16Float opaque-only G-buffer NPR contour composite shader.
// G-buffer layout:
//   rg = octahedral-encoded unit normal in [-1, 1]
//   b  = NDC depth in [0, 1]
//   a  = object ID (>= 1.0 for foreground, 0.0 for background)

struct NprUniform {
    stroke: vec4f,       // [r, g, b, a] straight sRGB contour color
    params: vec4f,       // [width_px, cos_crease, extent_w, extent_h]
    depth_decode: vec4f, // [clip_near, inv_clip_scale, clip_bias, inverse_distance]
    depth_range: vec4f,  // [ref_z, depth_span, 0, 0]
}

@group(0) @binding(0) var gbuf_tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> npr: NprUniform;

struct FullVert {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@vertex fn vs_full(@builtin(vertex_index) idx: u32) -> FullVert {
    let p = array<vec2f, 3>(
        vec2f(-1.0, -1.0),
        vec2f(3.0, -1.0),
        vec2f(-1.0, 3.0),
    )[idx];
    let uv = vec2f(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return FullVert(vec4f(p, 0.0, 1.0), uv);
}

fn oct_decode(e: vec2f) -> vec3f {
    var v = vec3f(e.x, e.y, 1.0 - abs(e.x) - abs(e.y));
    if v.z < 0.0 {
        let sx = select(-1.0, 1.0, v.x >= 0.0);
        let sy = select(-1.0, 1.0, v.y >= 0.0);
        v.x = (1.0 - abs(e.y)) * sx;
        v.y = (1.0 - abs(e.x)) * sy;
    }
    return normalize(v);
}

fn decode_linear_depth(ndc_d: f32) -> f32 {
    let clip_near = npr.depth_decode.x;
    let inv_scale = npr.depth_decode.y;
    let bias = npr.depth_decode.z;
    let inv_d = npr.depth_decode.w;
    let ref_z = npr.depth_range.x;
    let u = (ndc_d - bias) * inv_scale;
    if inv_d > 0.0 {
        let z_cam = (clip_near - u) / max(1.0 - u * inv_d, 1e-4);
        return ref_z - z_cam;
    }
    return u;
}

fn load_gbuf(coord: vec2i) -> vec4f {
    let max_c = vec2i(max(i32(npr.params.z) - 1, 0), max(i32(npr.params.w) - 1, 0));
    let clamped = clamp(coord, vec2i(0, 0), max_c);
    return textureLoad(gbuf_tex, clamped, 0);
}

@fragment fn fs_contour(v: FullVert) -> @location(0) vec4f {
    let px = vec2i(i32(v.pos.x), i32(v.pos.y));
    let c = load_gbuf(px);
    let c_id = c.a;
    let c_n = oct_decode(c.rg);
    let c_d = decode_linear_depth(c.b);

    let r = max(i32(ceil(npr.params.x)), 1);
    let cos_crease = npr.params.y;
    let depth_span = max(npr.depth_range.y, 1e-3);
    let depth_thresh = max(0.03 * depth_span, 1.0);

    var edge = 0.0;
    let offsets = array<vec2i, 4>(
        vec2i(-r, 0),
        vec2i(r, 0),
        vec2i(0, -r),
        vec2i(0, r),
    );
    for (var i = 0; i < 4; i = i + 1) {
        let s = load_gbuf(px + offsets[i]);
        let s_id = s.a;
        let id_diff = abs(c_id - s_id);

        // Silhouette edge: object-ID boundary (foreground vs background or distinct objects)
        if id_diff >= 0.5 && (c_id > 0.5 || s_id > 0.5) {
            edge = 1.0;
        } else if c_id > 0.5 && s_id > 0.5 && id_diff < 0.5 {
            // Same-object foreground pixel checks only (prevents background/object bleed)
            let s_d = decode_linear_depth(s.b);
            let depth_edge = abs(c_d - s_d) > depth_thresh;
            let s_n = oct_decode(s.rg);
            let crease_edge = dot(c_n, s_n) < cos_crease;
            if depth_edge || crease_edge {
                edge = 1.0;
            }
        }
    }

    if edge <= 0.0 {
        discard;
    }
    let a = npr.stroke.a;
    return vec4f(npr.stroke.rgb * a, a);
}

// ---------------------------------------------------------------------------
// Premultiplied alpha-over composite for translucent layer without DoF
// ---------------------------------------------------------------------------
@group(0) @binding(2) var over_tex: texture_2d<f32>;

@fragment fn fs_over(v: FullVert) -> @location(0) vec4f {
    let dims = vec2i(textureDimensions(over_tex, 0));
    let px = clamp(
        vec2i(i32(v.pos.x), i32(v.pos.y)),
        vec2i(0, 0),
        max(dims - vec2i(1, 1), vec2i(0, 0)),
    );
    return textureLoad(over_tex, px, 0);
}
