// BeauCold's Liquid Glass. Positions are physical pixels of the window.

struct Panel {
    // x, y, width, height of the panel.
    rect: vec4<f32>,
    // window width, height, scale factor, 1 to encode the output as sRGB.
    window: vec4<f32>,
    // tint (linear RGB) and how much of it.
    tint: vec4<f32>,
    // corner radius, blur level, bevel width, dark (0/1).
    params: vec4<f32>,
    // where the backdrop is drawn: offset x, y, size w, h.
    cover: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Panel;
@group(0) @binding(1) var backdrop: texture_2d<f32>;
@group(0) @binding(2) var smooth_sampler: sampler;

// One triangle covering the area iced gives the panel.
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

// Linear light to sRGB, for a surface that stores colours as they are.
fn encode(c: vec3<f32>) -> vec3<f32> {
    if (u.window.w < 0.5) {
        return c;
    }
    let low = c * 12.92;
    let high = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3<f32>(0.0031308));
}

fn backdrop_uv(p: vec2<f32>) -> vec2<f32> {
    return (p - u.cover.xy) / u.cover.zw;
}

// Signed distance to a rounded rectangle centred on the origin.
fn rounded(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// The whole window's backdrop, with rounded corners: outside them it writes
// nothing (see-through), and a faint light rim traces the edge.
@fragment
fn fs_backdrop(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let half = u.window.xy * 0.5;
    let d = rounded(pos.xy - half, half, u.params.x);
    let coverage = clamp(0.5 - d, 0.0, 1.0);
    var c = textureSampleLevel(backdrop, smooth_sampler, backdrop_uv(pos.xy), 0.0).rgb;
    let rim = smoothstep(-1.2 * u.window.z, -0.2 * u.window.z, d);
    c = mix(c, vec3<f32>(1.0), rim * 0.22);
    // Premultiplied, for the see-through window.
    return vec4<f32>(encode(c) * coverage, coverage);
}
