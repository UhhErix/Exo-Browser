// Dual-Kawase diffusion chain: two 5-tap downsample levels to 1/8 and an
// 8-tap upsample back to 1/4 (the clear look stops at 1/4 and returns to 1/2).
// Values keep the captured backdrop's encoding; the glass shader linearizes.
struct Output {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> Output {
    let uv = vec2f(f32(i & 1u), f32(i >> 1u));
    return Output(vec4f(uv * vec2f(2,-2) + vec2f(-1,1), 0, 1), uv);
}

fn tap(uv: vec2f) -> vec3f {
    return textureSampleLevel(source, linear_sampler, uv, 0.0).rgb;
}

@fragment
fn downsample(in: Output) -> @location(0) vec4f {
    let d = 1.0 / vec2f(textureDimensions(source));
    let x = vec2f(d.x, 0.0);
    let y = vec2f(0.0, d.y);
    let uv = in.uv;
    let rgb = tap(uv) * 0.5
            + (tap(uv - x - y) + tap(uv + x - y) + tap(uv - x + y) + tap(uv + x + y)) * 0.125;
    return vec4f(rgb, 1.0);
}

@fragment
fn upsample(in: Output) -> @location(0) vec4f {
    let d = 1.0 / vec2f(textureDimensions(source));
    let x = vec2f(d.x, 0.0);
    let y = vec2f(0.0, d.y);
    let uv = in.uv;
    let axes = tap(uv + x) + tap(uv - x) + tap(uv + y) + tap(uv - y);
    let diagonals = tap(uv + x + y) + tap(uv + x - y) + tap(uv - x + y) + tap(uv - x - y);
    return vec4f((axes * 2.0 + diagonals) / 12.0, 1.0);
}
