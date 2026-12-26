// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Fast-path instanced quad shader for common UI primitives: solid rounded rectangles, MSDF glyphs,
// raster/video images, simple opacity layers, layer drop shadows, and solid path masks.
// Uses the exact same instance layout and bind group layout as the other quad shaders while
// omitting heavy gradients, analytic Gaussian shadows, color matrices, and blend modes so
// first-frame shader compilation on FXC/DX12 stays under ~50 ms.
// Prepended with `quad_common.wgsl`.

struct Varyings {
    @builtin(position) position: vec4f,
    @location(0) local: vec2f,
    @location(1) uv: vec2f,
    @location(2) @interpolate(flat) half_size: vec2f,
    @location(3) @interpolate(flat) shape: vec4f,
    @location(4) @interpolate(flat) color: vec4f,
    @location(5) @interpolate(flat) border_color: vec4f,
    @location(6) @interpolate(flat) params: vec4f,
    @location(7) @interpolate(flat) clip_rect: vec4f,
    @location(8) @interpolate(flat) clip_radii: vec4f,
    @location(9) @interpolate(flat) clip_scissor: vec4f,
}

const kRect = 0.0;
const kGlyph = 1.0;
const kLayer = 2.0;
const kLayerShadow = 3.0;
const kPath = 5.0;
const kImage = 6.0;

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, in: Instance) -> Varyings {
    let corner = vec2f(f32(vertex & 1u), f32(vertex >> 1u));
    let margin = select(0.0, 1.0, in.params.y == kRect);

    let half_size = in.rect.zw * 0.5;
    let center = in.rect.xy + half_size;
    let local = (corner * 2.0 - 1.0) * (half_size + margin);
    var position = center + local;

    if (in.params.y == kLayer || in.params.y == kLayerShadow) {
        position = apply_layer_transform(position, in.gradient, in.extra.zw);
    }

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
    out.clip_rect = in.clip_rect;
    out.clip_radii = in.clip_radii;
    out.clip_scissor = in.clip_scissor;
    return out;
}

fn median(a: f32, b: f32, c: f32) -> f32 {
    return max(min(a, b), min(max(a, b), c));
}

fn shade_rect(in: Varyings) -> vec4f {
    let d = rounded_box_distance(in.local, in.half_size, in.shape);
    let coverage = clamp(0.5 - d, 0.0, 1.0);

    var color = in.color;
    let border_width = in.params.x;
    if (border_width > 0.0) {
        let inside_border = clamp(0.5 - (d + border_width), 0.0, 1.0);
        color = mix(in.border_color, color, inside_border);
    }
    return color * coverage;
}

fn premultiplied(straight: vec4f) -> vec4f {
    return vec4f(straight.rgb * straight.a, straight.a);
}

fn sample_straight(uv: vec2f) -> vec4f {
    let size = vec2i(textureDimensions(image));
    let p = uv * vec2f(size) - 0.5;
    let base = floor(p);
    let f = p - base;
    let last = size - 1;
    let i0 = clamp(vec2i(base), vec2i(0), last);
    let i1 = clamp(vec2i(base) + 1, vec2i(0), last);
    let t00 = premultiplied(textureLoad(image, vec2i(i0.x, i0.y), 0));
    let t10 = premultiplied(textureLoad(image, vec2i(i1.x, i0.y), 0));
    let t01 = premultiplied(textureLoad(image, vec2i(i0.x, i1.y), 0));
    let t11 = premultiplied(textureLoad(image, vec2i(i1.x, i1.y), 0));
    return mix(mix(t00, t10, f.x), mix(t01, t11, f.x), f.y);
}

fn shade_glyph(in: Varyings) -> vec4f {
    let uv = in.uv / vec2f(textureDimensions(image));
    let field = textureSampleLevel(image, image_sampler, uv, 0.0);
    let distance = median(field.r, field.g, field.b) - 0.5;
    let screen_range = max(in.params.x, 1.0);
    let fill_cov = clamp(distance * screen_range + 0.5, 0.0, 1.0);
    let stroke_px = in.params.z;
    if (stroke_px > 0.0) {
        let true_dist = max(distance, field.a - 0.5);
        let outer_cov = clamp(true_dist * screen_range + stroke_px + 0.5, 0.0, 1.0);
        if (in.params.w > 0.5) {
            return in.border_color * outer_cov;
        }
        let stroke_cov = max(outer_cov - fill_cov, 0.0);
        return in.color * fill_cov + in.border_color * stroke_cov;
    }
    return in.color * fill_cov;
}

fn shade_layer(in: Varyings) -> vec4f {
    var color: vec4f;
    if (in.params.w > 0.5) {
        color = textureLoad(image, vec2i(floor(in.uv)), 0);
    } else {
        color = sample_texels(in.uv);
    }
    return color * in.color.a;
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4f {
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);

    let kind = in.params.y;
    var color: vec4f;
    if (kind == kRect) {
        color = shade_rect(in);
    } else if (kind == kGlyph) {
        color = shade_glyph(in);
    } else if (kind == kLayer) {
        color = shade_layer(in);
    } else if (kind == kLayerShadow) {
        color = in.color * sample_texels(in.uv).r;
    } else if (kind == kPath) {
        // Path masks use normalized UVs so a single linear sample averages 2x2 supersampled texels.
        color = in.color * textureSampleLevel(image, image_sampler, in.uv, 0.0).r;
    } else {
        if (in.params.x > 0.5) {
            color = sample_straight(in.uv) * in.color.a;
        } else {
            color = textureSampleGrad(image, image_sampler, in.uv, uv_dx, uv_dy) * in.color.a;
        }
    }
    return color * clip_coverage_at(in.position.xy, in.clip_rect, in.clip_radii, in.clip_scissor);
}
