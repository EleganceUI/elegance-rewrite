// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Focused shader for gradient fills (linear, radial, elliptical, angular) and backdrop materials
// on rounded rects and paths. Computing the gradient position before a single `gradient_color`
// call prevents FXC from inlining the stop-search loop 8 times across paint modes and primitives.
// Prepended with `quad_common.wgsl`, `common_srgb.wgsl`, and `quad_stops.wgsl`.

@group(2) @binding(0) var second: texture_2d<f32>;
@group(2) @binding(1) var second_sampler: sampler;

struct Varyings {
    @builtin(position) position: vec4f,
    @location(0) local: vec2f,
    @location(1) uv: vec2f,
    @location(2) @interpolate(flat) half_size: vec2f,
    @location(3) @interpolate(flat) shape: vec4f,
    @location(4) @interpolate(flat) color: vec4f,
    @location(5) @interpolate(flat) border_color: vec4f,
    @location(6) @interpolate(flat) params: vec4f,
    @location(7) @interpolate(flat) gradient: vec4f,
    @location(8) @interpolate(flat) clip_rect: vec4f,
    @location(9) @interpolate(flat) clip_radii: vec4f,
    @location(10) @interpolate(flat) extra: vec4f,
    @location(11) @interpolate(flat) clip_scissor: vec4f,
}

const kRect = 0.0;
const kGlyph = 1.0;
const kLinear = 1.0;
const kRadial = 2.0;
const kElliptical = 3.0;
const kAngular = 4.0;
const kBackdrop = 5.0;
const kTau = 6.283185307179586;

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, in: Instance) -> Varyings {
    let corner = vec2f(f32(vertex & 1u), f32(vertex >> 1u));
    let margin = select(0.0, 1.0, in.params.y == kRect);

    let half_size = in.rect.zw * 0.5;
    let center = in.rect.xy + half_size;
    let local = (corner * 2.0 - 1.0) * (half_size + margin);
    let position = center + local;
    let ndc = position / frame.viewport.xy * 2.0 - 1.0;

    var out: Varyings;
    out.position = vec4f(ndc.x, -ndc.y, 0.0, 1.0);
    out.local = local;
    out.uv = mix(in.shape.xy, in.shape.zw, corner);
    out.half_size = half_size;
    out.shape = in.shape;
    out.color = in.color;
    out.border_color = in.border_color;
    out.params = in.params;
    out.gradient = in.gradient;
    out.clip_rect = in.clip_rect;
    out.clip_radii = in.clip_radii;
    out.extra = in.extra;
    out.clip_scissor = in.clip_scissor;
    return out;
}

fn to_linear(premultiplied: vec4f) -> vec4f {
    let a = premultiplied.a;
    let straight = select(vec3f(0.0), premultiplied.rgb / a, a > 0.0);
    return vec4f(srgb_to_linear(straight) * a, a);
}

fn stop_color(index: i32) -> vec4f {
    let c = stops_at(2 * index);
    return vec4f(c.rgb * c.a, c.a);
}

fn ign(p: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(floor(p), vec2f(0.06711056, 0.00583715))));
}

// Dithers interpolated gradient values in straight sRGB before linear conversion to break up
// 8-bit quantization banding while leaving exact flat stop colors untouched.
fn dither_srgb(premultiplied: vec4f, p: vec2f, dither_rgb: bool, dither_a: bool) -> vec4f {
    let a = premultiplied.a;
    if (a <= 0.0) {
        return vec4f(0.0);
    }
    let d = (ign(p) - 0.5) * (0.99 / 255.0);
    var straight = premultiplied.rgb / a;
    if (dither_rgb) {
        straight = clamp(straight + vec3f(d), vec3f(0.0), vec3f(1.0));
    }
    let out_a = select(a, clamp(a + d, 0.0, 1.0), dither_a);
    return vec4f(srgb_to_linear(straight) * out_a, out_a);
}

fn gradient_color(in: Varyings, position: f32) -> vec4f {
    let first = i32(in.params.w);
    let count = i32(in.extra.x);
    if (count <= 0) {
        return vec4f(0.0);
    }
    let t = clamp(position, 0.0, 1.0);
    var previous = stop_color(first);
    var previous_location = stops_at(2 * first + 1).x;
    if (t <= previous_location) {
        return to_linear(previous);
    }
    for (var i = 1; i < count; i++) {
        let color = stop_color(first + i);
        let location = stops_at(2 * (first + i) + 1).x;
        if (t <= location) {
            let f = (t - previous_location) / max(location - previous_location, 1e-6);
            let mixed = mix(previous, color, f);
            let dither_rgb = any(previous.rgb != color.rgb);
            let dither_a = previous.a != color.a;
            return dither_srgb(mixed, in.position.xy, dither_rgb, dither_a);
        }
        previous = color;
        previous_location = location;
    }
    return to_linear(previous);
}

fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn noise(p: vec2f) -> f32 {
    let q = vec2u(max(p, vec2f(0.0)));
    return f32(pcg(q.x + pcg(q.y))) / 4294967295.0;
}

fn backdrop_color(in: Varyings, p: vec2f) -> vec4f {
    let uv = (p - in.gradient.xy) / in.gradient.z / vec2f(textureDimensions(second));
    var color = textureSampleLevel(second, second_sampler, uv, 0.0);
    if (in.params.w > 0.0) {
        color = apply_matrix(color, i32(in.params.w) - 1);
    }
    if (in.gradient.w > 0.0) {
        var s = to_straight_srgb(color);
        s = vec4f(s.rgb + (noise(p) - 0.5) * in.gradient.w, s.a);
        color = from_straight_srgb(s);
    }
    return color;
}

fn fill_color(in: Varyings) -> vec4f {
    let p = in.position.xy;
    let paint = in.params.z;
    if (paint == kBackdrop) {
        return backdrop_color(in, p);
    }
    var pos = 0.0;
    if (paint == kLinear) {
        let start = in.gradient.xy;
        let direction = in.gradient.zw - start;
        pos = dot(p - start, direction) / max(dot(direction, direction), 1e-6);
    } else if (paint == kRadial) {
        let distance = length(p - in.gradient.xy);
        pos = (distance - in.gradient.z) / max(in.gradient.w - in.gradient.z, 1e-6);
    } else if (paint == kElliptical) {
        let distance = length((p - in.gradient.xy) / max(in.gradient.zw, vec2f(1e-6)));
        pos = (distance - in.extra.z) / max(in.extra.w - in.extra.z, 1e-6);
    } else if (paint == kAngular) {
        let v = p - in.gradient.xy;
        let raw_angle = select(0.0, atan2(v.y, v.x), any(v != vec2f(0.0)));
        var angle = raw_angle - in.gradient.z;
        angle = angle - floor(angle / kTau) * kTau;
        pos = angle / max(in.gradient.w - in.gradient.z, 1e-6);
    } else {
        return in.color;
    }
    return gradient_color(in, pos);
}

fn median(a: f32, b: f32, c: f32) -> f32 {
    return max(min(a, b), min(max(a, b), c));
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4f {
    var color = fill_color(in);
    if (in.params.y == kRect) {
        let d = rounded_box_distance(in.local, in.half_size, in.shape);
        let coverage = clamp(0.5 - d, 0.0, 1.0);
        let border_width = in.params.x;
        if (border_width > 0.0) {
            let inside_border = clamp(0.5 - (d + border_width), 0.0, 1.0);
            color = mix(in.border_color, color, inside_border);
        }
        color *= coverage;
    } else if (in.params.y == kGlyph) {
        let uv = in.uv / vec2f(textureDimensions(image));
        let field = textureSampleLevel(image, image_sampler, uv, 0.0);
        let distance = median(field.r, field.g, field.b) - 0.5;
        let screen_range = max(in.params.x, 1.0);
        let coverage = clamp(distance * screen_range + 0.5, 0.0, 1.0);
        color *= coverage;
    } else {
        // Path masks use normalized UVs so a single linear sample averages 2x2 supersampled texels.
        color *= textureSampleLevel(image, image_sampler, in.uv, 0.0).r;
    }
    return color * clip_coverage_at(in.position.xy, in.clip_rect, in.clip_radii, in.clip_scissor);
}
