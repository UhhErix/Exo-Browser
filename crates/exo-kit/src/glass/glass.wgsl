// Window-space glass. Rune's common rounded-corner and clip functions are
// prepended at pipeline creation; the optical model here is independent.
//
// One material across the whole shape: the backdrop is diffused by the blur
// chain and sampled at the refracted ray, saturation is kept, brightness is
// held down by a soft knee everywhere, and black stays exactly black. The body
// is calm (magnification 1: what is under the middle is where it really is);
// the rim lens bends light in a fixed-width band at the edge. It adds nothing
// of its own: no tint, reading patch, rim, glint or glow.
struct Surface {
    bounds: vec4f,
    first: vec4f,
    radii: vec4f,
    second: vec4f,
    radii2: vec4f,
    clip: vec4f,
    fade: vec4u,
    optics: vec4f,  // device scale, blend distance, opacity, fallback
    touch: vec4f,   // bezel widths, press energies
    viewport: vec4f,
    display: vec4f, // fade stops, sRGB blending
    lens: vec4f,    // saturation, knee, tent radius, rim detail
    source: vec4f, // origin and size of this capture in window pixels
    spare: array<vec4u,3>,
}
struct Profile {
    resting: array<vec4f,64>,
    pressed: array<vec4f,64>,
}
@group(0) @binding(0) var soft_tex: texture_2d<f32>;
@group(0) @binding(1) var fine_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var<uniform> g: Surface;
@group(0) @binding(4) var<uniform> curves: Profile;

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u));
    let p = mix(g.bounds.xy, g.bounds.zw, corner);
    let uv = (p - g.viewport.xy) / g.viewport.zw;
    return vec4f(uv * vec2f(2,-2) + vec2f(-1,1), 0, 1);
}

fn luminance(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

// Linear-light output on an sRGB attachment, perceptual output on a target
// whose renderer blends in sRGB.
fn linear(c: vec3f) -> vec3f {
    if g.display.z < 0.5 { return c; }
    return select(pow(max((c+0.055)/1.055, vec3f(0)), vec3f(2.4)),
                  c/12.92, c <= vec3f(0.04045));
}

fn encode(c: vec3f) -> vec3f {
    if g.display.z < 0.5 { return c; }
    return select(1.055 * pow(max(c, vec3f(0)), vec3f(1.0/2.4)) - 0.055,
                  c*12.92, c <= vec3f(0.0031308));
}

// Evaluate the gradient at the actual fragment, rather than across a 2x2
// derivative quad. This matters at a pinch point: neighbouring rays can
// face in opposite directions while the distance barely changes.
fn profile(p: vec2f, rect: vec4f, corners: vec4f) -> vec3f {
    let h = rect.zw * 0.5;
    let q = p - rect.xy - h;
    let pair = select(corners.xy, corners.wz, q.y > 0.0);
    let r = min(select(pair.x, pair.y, q.x > 0.0), min(h.x, h.y));
    if r < 0.0 {
        let radius = min(-r, min(h.x, h.y));
        let dx = vec2f(0.5, 0.0);
        let dy = dx.yx;
        return vec3f(sd_continuous(q,h,radius),
                     sd_continuous(q+dx,h,radius) - sd_continuous(q-dx,h,radius),
                     sd_continuous(q+dy,h,radius) - sd_continuous(q-dy,h,radius));
    }
    let v = abs(q) - h + r;
    let radial = max(v,vec2f(0));
    let len = length(radial);
    let axis = select(vec2f(0,1), vec2f(1,0), v.x > v.y);
    let normal = sign(q) * select(axis, radial/max(len,0.0001), len>0.0001);
    return vec3f(min(0.0,max(v.x,v.y)) + len-r, normal);
}

// Nine-tap tent over the blurred backdrop. The low-resolution texels are
// already smooth, and the tent hides the grid while content moves slowly.
fn mean_at(uv: vec2f, radius: f32) -> vec3f {
    let v = radius / vec2f(textureDimensions(soft_tex));
    let x = vec2f(v.x,0);
    let y = vec2f(0,v.y);
    let axes = textureSampleLevel(soft_tex,linear_sampler,uv+x,0.0).rgb
             + textureSampleLevel(soft_tex,linear_sampler,uv-x,0.0).rgb
             + textureSampleLevel(soft_tex,linear_sampler,uv+y,0.0).rgb
             + textureSampleLevel(soft_tex,linear_sampler,uv-y,0.0).rgb;
    let diagonals = textureSampleLevel(soft_tex,linear_sampler,uv+x+y,0.0).rgb
                  + textureSampleLevel(soft_tex,linear_sampler,uv+x-y,0.0).rgb
                  + textureSampleLevel(soft_tex,linear_sampler,uv-x+y,0.0).rgb
                  + textureSampleLevel(soft_tex,linear_sampler,uv-x-y,0.0).rgb;
    return textureSampleLevel(soft_tex,linear_sampler,uv,0.0).rgb*0.25 + axes*0.125 + diagonals*0.0625;
}

fn entry(i: u32, pressure: f32) -> f32 {
    return mix(curves.resting[i / 4u][i % 4u], curves.pressed[i / 4u][i % 4u], pressure);
}

fn bend(t: f32, pressure: f32) -> f32 {
    let index = t * 255.0;
    let i = u32(index);
    let a = entry(i, pressure);
    let b = entry(min(i + 1u, 255u), pressure);
    let u = fract(index);
    return mix(a, b, u);
}

@fragment
fn fragment(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = pos.xy + g.viewport.xy;
    let first = profile(p, g.first, g.radii);
    var d = first.x;
    var grad = first.yz;
    var weight = 0.0;
    let bridge = g.optics.y;
    if bridge > 0.0 {
        let other = profile(p, g.second, g.radii2);
        weight = clamp(0.5 + 0.5 * (d-other.x) / bridge, 0.0, 1.0);
        // This polynomial union's derivative is exactly the weighted
        // combination of the two distance gradients.
        d = mix(d, other.x, weight) - bridge * weight * (1.0-weight);
        grad = mix(grad, other.yz, weight);
    }
    // Nothing past the outline: no shadow, ring or glow.
    if d > 0.5 { return vec4f(0); }
    // Opposing faces cancel as the neck closes. Do not amplify a vanishing
    // gradient into a full-strength bend.
    let normal = grad * inverseSqrt(max(0.44, dot(grad,grad)));
    let coverage = clamp(0.5 - d, 0.0, 1.0);
    let opacity = g.optics.z * clip_alpha_stops(p, g.clip, g.fade, g.display.xy);
    let alpha = opacity * coverage;
    if g.optics.w > 0.5 { return vec4f(0.0, 0.0, 0.0, alpha); }
    let pressure = mix(g.touch.z, g.touch.w, weight);
    let uv_step = 1.0 / g.source.zw;
    let uv = (p - g.source.xy) * uv_step;

    let bezel = mix(g.touch.x, g.touch.y, weight);
    let t = clamp(-d / max(0.0001, bezel), 0.0, 1.0);
    let ray = uv + normal * bezel * bend(t, pressure) * uv_step;

    // Follow the same ray into the first downsample where the glass curves.
    // The centre and the saddle between joined controls keep the full diffusion.
    var backdrop = mean_at(ray, g.lens.z);
    if g.lens.w > 0.0 && bezel > 0.0 && t < 0.5 {
        let detail = textureSampleLevel(fine_tex, linear_sampler, ray, 0.0).rgb;
        let focus = (1.0 - smoothstep(0.0, 0.5, t)) * dot(normal, normal);
        backdrop = mix(backdrop, detail, g.lens.w * focus);
    }
    let soft = linear(backdrop);
    let grey = vec3f(luminance(soft));
    var colour = mix(grey, soft, g.lens.x);
    colour = max(colour, vec3f(0.0));
    let luma = luminance(colour);
    let knee = g.lens.y;
    let over = max(0.0, luma - knee);
    let held = knee + over / (1.0 + 16.0 * over);
    colour *= select(1.0, held / max(luma, 0.0001), luma > knee);
    return vec4f(encode(colour)*alpha, alpha);
}
