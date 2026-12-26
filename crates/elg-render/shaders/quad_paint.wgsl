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
const kLinear = 1.0;
const kRadial = 2.0;
const kElliptical = 3.0;
const kAngular = 4.0;
const kBackdrop = 5.0;
const kPi = 3.141592653589793;
const kTau = 6.283185307179586;

const kSpreadRepeat = 1u;
const kSpreadReflect = 2u;
const kSpaceSrgb = 0u;
const kSpaceOklab = 1u;
const kSpaceOklch = 2u;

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

fn apply_spread(position: f32, spread: u32) -> f32 {
    if (spread == kSpreadRepeat) {
        return clamp(position - floor(position), 0.0, 1.0);
    }
    if (spread == kSpreadReflect) {
        let m = position - floor(position * 0.5) * 2.0;
        return clamp(1.0 - abs(m - 1.0), 0.0, 1.0);
    }
    return clamp(position, 0.0, 1.0);
}

fn cbrt_f32(x: f32) -> f32 {
    return sign(x) * pow(max(abs(x), 1e-20), 1.0 / 3.0);
}

fn linear_srgb_to_oklab(c: vec3f) -> vec3f {
    let l = 0.41222147 * c.r + 0.53633255 * c.g + 0.051445995 * c.b;
    let m = 0.2119035 * c.r + 0.6806995 * c.g + 0.10739696 * c.b;
    let s = 0.08830246 * c.r + 0.28171885 * c.g + 0.6299787 * c.b;
    let l_ = cbrt_f32(l);
    let m_ = cbrt_f32(m);
    let s_ = cbrt_f32(s);
    return vec3f(
        0.21045426 * l_ + 0.7936178 * m_ - 0.004072047 * s_,
        1.9779985 * l_ - 2.4285922 * m_ + 0.4505937 * s_,
        0.025904037 * l_ + 0.78277177 * m_ - 0.80867577 * s_,
    );
}

fn oklab_to_linear_srgb(lab: vec3f) -> vec3f {
    let l_ = lab.x + 0.39633778 * lab.y + 0.21580376 * lab.z;
    let m_ = lab.x - 0.105561346 * lab.y - 0.06385417 * lab.z;
    let s_ = lab.x - 0.08948418 * lab.y - 1.2914855 * lab.z;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    return clamp(
        vec3f(
            4.0767417 * l - 3.3077116 * m + 0.23096994 * s,
            -1.268438 * l + 2.6097574 * m - 0.34131938 * s,
            -0.0041960863 * l - 0.7034186 * m + 1.7076147 * s,
        ),
        vec3f(0.0),
        vec3f(1.0),
    );
}

fn mix_perceptual_srgb(a: vec4f, b: vec4f, f: f32, color_space: u32) -> vec4f {
    let out_a = clamp(mix(a.a, b.a, f), 0.0, 1.0);
    if (out_a <= 1e-6) {
        return vec4f(0.0);
    }
    let lab_a = linear_srgb_to_oklab(srgb_to_linear(a.rgb));
    let lab_b = linear_srgb_to_oklab(srgb_to_linear(b.rgb));
    let out_l = mix(lab_a.x * a.a, lab_b.x * b.a, f) / out_a;
    var mixed_lab = vec3f(
        out_l,
        mix(lab_a.y * a.a, lab_b.y * b.a, f) / out_a,
        mix(lab_a.z * a.a, lab_b.z * b.a, f) / out_a,
    );
    if (color_space == kSpaceOklch) {
        let ca = length(lab_a.yz);
        let cb = length(lab_b.yz);
        let out_c = max(mix(ca * a.a, cb * b.a, f) / out_a, 0.0);
        let a_has_hue = a.a > 1e-6 && ca >= 1e-4;
        let b_has_hue = b.a > 1e-6 && cb >= 1e-4;
        var hue = 0.0;
        if (a_has_hue && b_has_hue) {
            let ha = atan2(lab_a.z, lab_a.y);
            let hb = atan2(lab_b.z, lab_b.y);
            var dh = hb - ha;
            if (dh > kPi) {
                dh -= kTau;
            } else if (dh < -kPi) {
                dh += kTau;
            }
            hue = ha + dh * f;
        } else if (a_has_hue) {
            hue = atan2(lab_a.z, lab_a.y);
        } else if (b_has_hue) {
            hue = atan2(lab_b.z, lab_b.y);
        }
        mixed_lab = vec3f(out_l, out_c * cos(hue), out_c * sin(hue));
    }
    let lin = oklab_to_linear_srgb(mixed_lab);
    return vec4f(linear_to_srgb(lin) * out_a, out_a);
}

fn gradient_color(in: Varyings, position: f32) -> vec4f {
    let first = i32(in.params.w);
    let count = i32(in.extra.x);
    if (count <= 0) {
        return vec4f(0.0);
    }
    let flags = u32(max(in.extra.y, 0.0) + 0.5);
    let spread = flags & 3u;
    let color_space = flags >> 2u;
    let t = apply_spread(position, spread);
    var prev_raw = stops_at(2 * first);
    var prev_location = stops_at(2 * first + 1).x;
    if (t <= prev_location) {
        return to_linear(vec4f(prev_raw.rgb * prev_raw.a, prev_raw.a));
    }
    var next_raw = prev_raw;
    var f = 0.0;
    var found = false;
    for (var i = 1; i < count; i++) {
        let raw = stops_at(2 * (first + i));
        let location = stops_at(2 * (first + i) + 1).x;
        if (t <= location) {
            next_raw = raw;
            f = (t - prev_location) / max(location - prev_location, 1e-6);
            found = true;
            break;
        }
        prev_raw = raw;
        prev_location = location;
    }
    if (!found) {
        return to_linear(vec4f(prev_raw.rgb * prev_raw.a, prev_raw.a));
    }
    let dither_rgb = any(prev_raw.rgb != next_raw.rgb);
    let dither_a = prev_raw.a != next_raw.a;
    var mixed: vec4f;
    if (color_space == kSpaceSrgb) {
        let pa = vec4f(prev_raw.rgb * prev_raw.a, prev_raw.a);
        let pb = vec4f(next_raw.rgb * next_raw.a, next_raw.a);
        mixed = mix(pa, pb, f);
    } else {
        mixed = mix_perceptual_srgb(prev_raw, next_raw, f, color_space);
    }
    return dither_srgb(mixed, in.position.xy, dither_rgb, dither_a);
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
    } else {
        // Path masks use normalized UVs so a single linear sample averages 2x2 supersampled texels.
        color *= textureSampleLevel(image, image_sampler, in.uv, 0.0).r;
    }
    return color * clip_coverage_at(in.position.xy, in.clip_rect, in.clip_radii, in.clip_scissor);
}
