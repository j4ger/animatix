struct PixelateParams {
    size: f32,
    organic: f32,
    grid_opacity: f32,
    grid_width: f32,
    chroma_jitter: f32,
    seed: f32,
    // WebGL2 requires the uniform struct itself to span a multiple of 16 bytes.
    _pad0: f32,
    _pad1: f32,
}
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: PixelateParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;

fn pixelate_hash_u32(v: u32) -> f32 {
    let h = v * 747796405u + 2891336453u;
    let s = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    return f32(((s >> 22u) ^ s) & 0x00ffffffu) / f32(0x01000000u);
}

fn pixelate_hash2(cell: vec2<i32>, seed_key: u32) -> vec2<f32> {
    let cx = bitcast<u32>(cell.x);
    let cy = bitcast<u32>(cell.y);
    let base = (cx * 0x9e3779b9u) ^ (cy * 0x85ebca6bu) ^ seed_key;
    return vec2<f32>(
        pixelate_hash_u32(base),
        pixelate_hash_u32(base ^ 0x27d4eb2du),
    );
}

fn pixelate_hash3(cell: vec2<i32>, seed_key: u32) -> vec3<f32> {
    let cx = bitcast<u32>(cell.x);
    let cy = bitcast<u32>(cell.y);
    let base = (cx * 0x9e3779b9u) ^ (cy * 0x85ebca6bu) ^ seed_key;
    return vec3<f32>(
        pixelate_hash_u32(base ^ 0x165667b1u),
        pixelate_hash_u32(base ^ 0xd3a2646cu),
        pixelate_hash_u32(base ^ 0xfd7046c5u),
    );
}

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(position.xy);
    if (params.size <= 1.0) {
        return textureLoad(src, coord, 0);
    }

    let max_coord = max(vec2<i32>(ctx.tex_size) - vec2<i32>(1, 1), vec2<i32>(0, 0));
    let cell_size = max(params.size, 1.0);
    let p = position.xy / cell_size;
    let organic = clamp(params.organic, 0.0, 1.0);
    let grid_opacity = clamp(params.grid_opacity, 0.0, 1.0);
    let grid_width = select(clamp(params.grid_width, 0.0, 0.5), 0.06, params.grid_width <= 0.0);
    let chroma_jitter = clamp(params.chroma_jitter, 0.0, 1.0);
    let seed_key = bitcast<u32>(i32(params.seed * 4096.0));

    let base_cell = vec2<i32>(floor(p));
    var sample_pt = (vec2<f32>(base_cell) + vec2<f32>(0.5)) * cell_size;
    var best_cell = base_cell;
    var edge_dist = 1.0;

    if (organic <= 0.001) {
        let f = fract(p);
        edge_dist = 2.0 * min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y));
    } else {
        var d1 = 1e9;
        var d2 = 1e9;
        var best_pt = vec2<f32>(base_cell) + vec2<f32>(0.5);
        for (var dy: i32 = -1; dy <= 1; dy = dy + 1) {
            for (var dx: i32 = -1; dx <= 1; dx = dx + 1) {
                let c = base_cell + vec2<i32>(dx, dy);
                let jitter = pixelate_hash2(c, seed_key) * 0.85 + vec2<f32>(0.075);
                let pt = vec2<f32>(c) + mix(vec2<f32>(0.5), jitter, organic);
                let dist = length(p - pt);
                if (dist < d1) {
                    d2 = d1;
                    d1 = dist;
                    best_pt = pt;
                    best_cell = c;
                } else if (dist < d2) {
                    d2 = dist;
                }
            }
        }
        sample_pt = best_pt * cell_size;
        edge_dist = d2 - d1;
    }

    let sample_coord = clamp(vec2<i32>(floor(sample_pt)), vec2<i32>(0, 0), max_coord);
    let texel = textureLoad(src, sample_coord, 0);
    var rgb = texel.rgb;

    if (chroma_jitter > 0.0) {
        let j = (pixelate_hash3(best_cell, seed_key) - vec3<f32>(0.5)) * (chroma_jitter * 0.18);
        let mean = (j.r + j.g + j.b) / 3.0;
        let tint = j - vec3<f32>(mean * 0.5);
        rgb = clamp(rgb + tint, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    if (grid_opacity > 0.0) {
        let aa = max(1.0 / cell_size, 0.001);
        let line = 1.0 - smoothstep(max(grid_width - aa, 0.0), grid_width + aa, edge_dist);
        rgb = rgb * (1.0 - line * grid_opacity);
    }

    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), texel.a);
}
