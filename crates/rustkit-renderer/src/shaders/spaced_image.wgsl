// CSS background-repeat: space with gaps or scaled source pixels.
// Sample a virtual transparent tile using the current texture. This keeps
// the fractional gap edges filtered without allocating an intermediate.
struct Uniforms {
    viewport_size: vec2<f32>,
    _padding: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
    @location(2) @interpolate(flat) tile: vec4<f32>,
};

@vertex
fn vs_main(@location(0) position: vec2<f32>, @location(1) uv: vec2<f32>,
           @location(2) tint: vec4<f32>, @location(3) tile: vec4<f32>) -> Varyings {
    let pos = position * 2.0 / uniforms.viewport_size;
    return Varyings(vec4<f32>(pos.x - 1.0, 1.0 - pos.y, 0.0, 1.0), uv, tint, tile);
}

fn premultiplied_texel(at: vec2<i32>, last: vec2<i32>) -> vec4<f32> {
    let color = textureLoad(image, clamp(at, vec2<i32>(0), last), 0);
    return vec4<f32>(color.rgb * color.a, color.a);
}

// Uploaded images use straight alpha. Filtering their RGB before multiplying
// by alpha would blend the color of transparent neighbors into the tile.
fn sample_source(uv: vec2<f32>, wrap: vec2<bool>) -> vec4<f32> {
    let color = textureSampleLevel(image, image_sampler, uv, 0.0);
    if color.a == 1.0 { return color; }
    if color.a == 0.0 { return vec4<f32>(0.0); }
    let dims = textureDimensions(image, 0);
    let last = vec2<i32>(dims) - vec2<i32>(1);
    let pos = uv * vec2<f32>(dims) - vec2<f32>(0.5);
    let p = vec2<i32>(floor(pos));
    let f = fract(pos);
    // Each axis can extend at most one texel beyond the source.
    let q = p + vec2<i32>(1);
    let lo = select(p, last, wrap & (p < vec2<i32>(0)));
    let hi = select(q, vec2<i32>(0), wrap & (q > last));
    let a = premultiplied_texel(lo, last);
    let b = premultiplied_texel(vec2<i32>(hi.x, lo.y), last);
    let c = premultiplied_texel(vec2<i32>(lo.x, hi.y), last);
    let d = premultiplied_texel(hi, last);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// tile.xy is the padded size in texels, negative on a single, clamped
// axis. tile.zw is the image extent in that grid, before the gap.
fn padded_texel(at: vec2<f32>, tile: vec4<f32>) -> vec4<f32> {
    let size = abs(tile.xy);
    let wrapped = at - floor(at / size) * size;
    let centre = select(clamp(at, vec2<f32>(0.0), size - vec2<f32>(1.0)), wrapped, tile.xy > vec2<f32>(0.0)) + vec2<f32>(0.5);
    // Signed distance to the right/bottom edge, including their corner.
    let d = centre - tile.zw;
    let distance = length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
    let coverage = clamp(0.5 - distance, 0.0, 1.0);
    if coverage == 0.0 { return vec4<f32>(0.0); }
    return sample_source(centre / tile.zw, vec2<bool>(false)) * coverage;
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4<f32> {
    let wrap = in.tile.xy > vec2<f32>(0.0);
    let uv = select(in.uv, fract(in.uv), wrap);
    // With no padding, -tile is the visible source rectangle. Keep
    // the half-texel filter footprint inside its non-repeating axes.
    if in.tile.z < 0.0 {
        let half_texel = vec2<f32>(0.5) / vec2<f32>(textureDimensions(image, 0));
        let start = -in.tile.xy;
        let end = -in.tile.zw;
        let mid = (start + end) * 0.5;
        let crop = clamp(uv, min(mid, start + half_texel), max(mid, end - half_texel));
        let direct = sample_source(select(crop, uv, wrap), wrap);
        return vec4<f32>(direct.rgb * in.tint.rgb, direct.a) * in.tint.a;
    }
    let pos = uv * abs(in.tile.xy) - vec2<f32>(0.5);
    let p = floor(pos);
    let f = fract(pos);
    let a = padded_texel(p, in.tile);
    let b = padded_texel(p + vec2<f32>(1.0, 0.0), in.tile);
    let c = padded_texel(p + vec2<f32>(0.0, 1.0), in.tile);
    let d = padded_texel(p + vec2<f32>(1.0), in.tile);
    let filtered = mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
    return vec4<f32>(filtered.rgb * in.tint.rgb, filtered.a) * in.tint.a;
}
