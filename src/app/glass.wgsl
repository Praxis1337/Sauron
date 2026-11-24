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
@group(0) @binding(3) var title_mask: texture_2d<f32>;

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

@fragment
fn fs_backdrop(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(encode(textureSampleLevel(backdrop, smooth_sampler, backdrop_uv(pos.xy), 0.0).rgb), 1.0);
}

// Signed distance to a rounded rectangle centred on the origin.
fn rounded(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// The frosted backdrop: a tent of nine samples on a high pyramid level.
fn frosted(uv: vec2<f32>, lod: f32) -> vec3<f32> {
    let texel = exp2(lod) / vec2<f32>(textureDimensions(backdrop, 0));
    var c = textureSampleLevel(backdrop, smooth_sampler, uv, lod).rgb * 4.0;
    c += textureSampleLevel(backdrop, smooth_sampler, uv + vec2<f32>(texel.x, 0.0), lod).rgb * 2.0;
    c += textureSampleLevel(backdrop, smooth_sampler, uv - vec2<f32>(texel.x, 0.0), lod).rgb * 2.0;
    c += textureSampleLevel(backdrop, smooth_sampler, uv + vec2<f32>(0.0, texel.y), lod).rgb * 2.0;
    c += textureSampleLevel(backdrop, smooth_sampler, uv - vec2<f32>(0.0, texel.y), lod).rgb * 2.0;
    c += textureSampleLevel(backdrop, smooth_sampler, uv + texel, lod).rgb;
    c += textureSampleLevel(backdrop, smooth_sampler, uv - texel, lod).rgb;
    c += textureSampleLevel(backdrop, smooth_sampler, uv + vec2<f32>(texel.x, -texel.y), lod).rgb;
    c += textureSampleLevel(backdrop, smooth_sampler, uv + vec2<f32>(-texel.x, texel.y), lod).rgb;
    return c / 16.0;
}

@fragment
fn fs_glass(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy;
    let half = u.rect.zw * 0.5;
    let centre = u.rect.xy + half;
    let r = min(u.params.x, min(half.x, half.y));
    let q = p - centre;
    let d = rounded(q, half, r);
    let coverage = clamp(0.5 - d, 0.0, 1.0);
    if (coverage <= 0.0) {
        discard;
    }
    // The surface's slope: which way the edge faces here.
    let e = vec2<f32>(1.0, 0.0);
    let slope = vec2<f32>(
        rounded(q + e.xy, half, r) - rounded(q - e.xy, half, r),
        rounded(q + e.yx, half, r) - rounded(q - e.yx, half, r),
    );
    let n = slope / max(length(slope), 1e-4);
    // 0 in the flat middle, rising to 1 at the rim: the bevel.
    let bevel = u.params.z;
    let rim = smoothstep(-bevel, 0.0, d);
    let bend = rim * rim;
    // Refraction: the bevel magnifies what's behind, pulling it inward.
    let lensed = p - n * bend * bevel * 0.85;
    // Dispersion: red and blue split a little at the rim.
    let split = n * bend * 1.6 * u.window.z;
    let lod = u.params.y;
    var color = vec3<f32>(
        frosted(backdrop_uv(lensed + split), lod).r,
        frosted(backdrop_uv(lensed), lod).g,
        frosted(backdrop_uv(lensed - split), lod).b,
    );
    // Tint, then a faint lift so text on it stays readable.
    color = mix(color, u.tint.rgb, u.tint.a);
    // Specular highlights: crisp glass hairline around the perimeter plus
    // directional light from the top left and a softer reflection opposite.
    let light = normalize(vec2<f32>(-0.55, -0.85));
    let edge = smoothstep(-2.4 * u.window.z, 0.0, d);
    let hairline = smoothstep(-1.5 * u.window.z, -0.25 * u.window.z, d);
    let dark = u.params.w;
    let border_lift = hairline * mix(0.34, 0.14, dark);
    let shine = pow(max(dot(n, light), 0.0), 2.4) * edge * mix(0.48, 0.30, dark);
    let back = pow(max(dot(n, -light), 0.0), 3.0) * edge * 0.12;
    // A soft sheen along the top of the panel.
    let sheen = (1.0 - smoothstep(0.0, 0.35, (p.y - u.rect.y) / max(u.rect.w, 1.0))) * mix(0.07, 0.03, dark);
    color = mix(color, vec3<f32>(1.0), clamp(border_lift, 0.0, 1.0)) + vec3<f32>(shine + back + sheen);
    return vec4<f32>(encode(color), coverage);
}

// Sculpted 3D Liquid Glass typography: samples a 4x-supersampled SDF + smooth
// bevel normal + contact shadow texture (`title_mask`) so each letter stroke
// acts as a curved glass lens over the backdrop.
@fragment
fn fs_title(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy;
    let tuv = (p - u.rect.xy) / max(u.rect.zw, vec2<f32>(1.0));
    if (tuv.x < 0.0 || tuv.x > 1.0 || tuv.y < 0.0 || tuv.y > 1.0) {
        discard;
    }
    let m = textureSampleLevel(title_mask, smooth_sampler, tuv, 0.0);
    let scale = u.window.z;
    let sd_range = u.tint.x;
    let d_logical = (0.5 - m.a) * sd_range;
    let d = d_logical * scale;
    let coverage = clamp(0.5 - d, 0.0, 1.0);
    let dark = u.params.w;

    // Soft ambient contact shadow beneath each letter.
    let shadow_col = mix(vec3<f32>(0.16, 0.07, 0.03), vec3<f32>(0.0, 0.0, 0.02), dark);
    let shadow_a = m.b * mix(0.28, 0.52, dark);
    if (coverage <= 0.0) {
        if (shadow_a <= 0.003) {
            discard;
        }
        return vec4<f32>(encode(shadow_col), shadow_a);
    }

    // Smooth outward-pointing 2D normal on the curved glyph stroke.
    let raw_n = m.rg * 2.0 - vec2<f32>(1.0);
    let n = raw_n / max(length(raw_n), 1e-4);

    // Cylindrical glass dome across the letter stroke: 0 in the deep spine, 1 at the rim.
    let bevel = 2.1 * scale;
    let rim = smoothstep(-bevel, 0.0, d);
    let dome = sqrt(max(1.0 - rim * rim, 0.0));

    // Refract & disperse the backdrop through the curved glass letterform.
    let lensed = p - n * (rim * 10.0 * scale);
    let split = n * (rim * rim * 2.2 * scale);
    let lod = max(u.params.y - 0.8, 0.0);
    let bg = vec3<f32>(
        frosted(backdrop_uv(lensed + split), lod).r,
        frosted(backdrop_uv(lensed), lod).g,
        frosted(backdrop_uv(lensed - split), lod).b,
    );
    let luma = dot(bg, vec3<f32>(0.299, 0.587, 0.114));
    let vivid_bg = clamp(mix(vec3<f32>(luma), bg, 1.75), vec3<f32>(0.0), vec3<f32>(1.0));

    // Light mode: deep smoked obsidian-quartz glass (crisp contrast + refracted
    // backdrop glow + glossy sky sheen). Dark mode: luminous frosted ice crystal.
    let crown = smoothstep(0.62, 0.12, tuv.y);
    let light_core = vec3<f32>(0.014, 0.012, 0.020) + vivid_bg * 0.065;
    let light_bevel = vivid_bg * 0.34 + vec3<f32>(0.06, 0.065, 0.085);
    var light_glass = mix(light_bevel, light_core, dome);
    light_glass = light_glass + (vivid_bg * 0.10 + vec3<f32>(0.075, 0.085, 0.115)) * crown * dome;

    let dark_core = mix(vivid_bg, vec3<f32>(0.84, 0.87, 0.98), 0.74);
    let dark_bevel = mix(vivid_bg, vec3<f32>(0.95, 0.97, 1.0), 0.62);
    var dark_glass = mix(dark_bevel, dark_core, dome) + vec3<f32>(0.08) * crown * dome;

    var glass_col = mix(light_glass, dark_glass, dark);

    // Razor-crisp 1.2px top-left specular rim highlight + subtle opposite caustic.
    let light_dir = normalize(vec2<f32>(-0.52, -0.85));
    let rim_band = smoothstep(-1.25 * scale, -0.02 * scale, d);
    let inner_band = smoothstep(-1.9 * scale, -0.15 * scale, d);
    let facing = max(dot(n, light_dir), 0.0);
    let opposite = max(dot(n, -light_dir), 0.0);
    let spec_edge = pow(facing, 2.4) * rim_band * mix(0.72, 0.88, dark);
    let spec_glint = pow(facing, 6.0) * rim_band * mix(0.22, 0.30, dark);
    let caustic = pow(opposite, 2.8) * inner_band * mix(0.18, 0.24, dark);

    glass_col = mix(glass_col, vec3<f32>(1.0), clamp(spec_edge, 0.0, 0.88));
    glass_col = glass_col
        + vec3<f32>(spec_glint)
        + mix(vivid_bg, vec3<f32>(0.78, 0.90, 1.0), 0.6) * caustic;

    let out_a = coverage + shadow_a * (1.0 - coverage);
    let out_rgb = (glass_col * coverage + shadow_col * shadow_a * (1.0 - coverage)) / max(out_a, 1e-4);
    return vec4<f32>(encode(out_rgb), out_a);
}
