//! Colours and the colour-space conversions the renderer needs.

use elg_animation::Interpolate;

/// Converts an sRGB-encoded channel (0 to 1) to linear light.
pub fn srgb_to_linear(c: f32) -> f32 {
    if !c.is_finite() {
        return 0.0;
    }
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts a linear-light channel (0 to 1) to its sRGB encoding.
pub fn linear_to_srgb(c: f32) -> f32 {
    if !c.is_finite() {
        return 0.0;
    }
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Colour space used when blending colours or interpolating gradient stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    /// Channel-by-channel sRGB.
    #[default]
    Srgb,
    /// Perceptually uniform Oklab (Cartesian L, a, b).
    Oklab,
    /// Perceptually uniform Oklch (polar L, C, h with shortest-arc hue).
    Oklch,
}

/// Converts a linear-light sRGB triple to Oklab `(L, a, b)`.
pub(crate) fn linear_srgb_to_oklab(r: f32, g: f32, b: f32) -> [f32; 3] {
    let l = 0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;

    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();

    [
        0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_,
        1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_,
        0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_,
    ]
}

/// Converts an Oklab `(L, a, b)` triple to clamped linear-light sRGB `[r, g, b]`.
pub(crate) fn oklab_to_linear_srgb([lab_l, lab_a, lab_b]: [f32; 3]) -> [f32; 3] {
    let l_ = lab_l + 0.396_337_78 * lab_a + 0.215_803_76 * lab_b;
    let m_ = lab_l - 0.105_561_346 * lab_a - 0.063_854_17 * lab_b;
    let s_ = lab_l - 0.089_484_18 * lab_a - 1.291_485_5 * lab_b;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s;
    let b = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;

    [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
}

/// Chroma threshold below which an Oklab colour is treated as achromatic (hue is carried from the
/// other endpoint when interpolating in Oklch).
const ACHROMATIC_CHROMA: f32 = 1e-4;

/// Blends `a` toward `b` by `t` in `space`, returning `[r, g, b, a]` in linear premultiplied form.
pub(crate) fn mix_linear_premultiplied_in(
    a: Color,
    b: Color,
    t: f32,
    space: ColorSpace,
) -> [f32; 4] {
    let t = if t.is_finite() { t } else { 0.0 };

    match space {
        ColorSpace::Srgb => {
            let pa = a.premultiplied_srgb();
            let pb = b.premultiplied_srgb();
            let mixed: [f32; 4] = std::array::from_fn(|i| pa[i] + (pb[i] - pa[i]) * t);
            let alpha = mixed[3];

            if !(alpha > 0.0 && alpha.is_finite()) {
                return [0.0; 4];
            }

            let alpha = alpha.min(1.0);
            [
                srgb_to_linear(mixed[0] / alpha) * alpha,
                srgb_to_linear(mixed[1] / alpha) * alpha,
                srgb_to_linear(mixed[2] / alpha) * alpha,
                alpha,
            ]
        }
        ColorSpace::Oklab | ColorSpace::Oklch => {
            let a_clamped = a.clamped();
            let b_clamped = b.clamped();
            let alpha_a = a_clamped.a;
            let alpha_b = b_clamped.a;
            let out_a = (alpha_a + (alpha_b - alpha_a) * t).clamp(0.0, 1.0);

            if out_a <= 1e-6 {
                return [0.0; 4];
            }

            let lab_a = linear_srgb_to_oklab(
                srgb_to_linear(a_clamped.r),
                srgb_to_linear(a_clamped.g),
                srgb_to_linear(a_clamped.b),
            );
            let lab_b = linear_srgb_to_oklab(
                srgb_to_linear(b_clamped.r),
                srgb_to_linear(b_clamped.g),
                srgb_to_linear(b_clamped.b),
            );

            let lerp_premul =
                |va: f32, vb: f32| (va * alpha_a + (vb * alpha_b - va * alpha_a) * t) / out_a;
            let out_l = lerp_premul(lab_a[0], lab_b[0]);

            let mixed_lab = match space {
                ColorSpace::Oklab => [
                    out_l,
                    lerp_premul(lab_a[1], lab_b[1]),
                    lerp_premul(lab_a[2], lab_b[2]),
                ],
                ColorSpace::Oklch => {
                    let ca = lab_a[1].hypot(lab_a[2]);
                    let cb = lab_b[1].hypot(lab_b[2]);
                    let out_c = lerp_premul(ca, cb).max(0.0);
                    let a_has_hue = alpha_a > 1e-6 && ca >= ACHROMATIC_CHROMA;
                    let b_has_hue = alpha_b > 1e-6 && cb >= ACHROMATIC_CHROMA;

                    let hue = match (a_has_hue, b_has_hue) {
                        (true, true) => {
                            let ha = lab_a[2].atan2(lab_a[1]);
                            let hb = lab_b[2].atan2(lab_b[1]);
                            let mut dh = hb - ha;

                            if dh > std::f32::consts::PI {
                                dh -= std::f32::consts::TAU;
                            } else if dh < -std::f32::consts::PI {
                                dh += std::f32::consts::TAU;
                            }

                            ha + dh * t
                        }
                        (true, false) => lab_a[2].atan2(lab_a[1]),
                        (false, true) => lab_b[2].atan2(lab_b[1]),
                        (false, false) => 0.0,
                    };

                    let (sin_h, cos_h) = hue.sin_cos();
                    [out_l, out_c * cos_h, out_c * sin_h]
                }
                ColorSpace::Srgb => unreachable!(),
            };

            let [lr, lg, lb] = oklab_to_linear_srgb(mixed_lab);
            [lr * out_a, lg * out_a, lb * out_a, out_a]
        }
    }
}

/// A colour in sRGB with straight (not premultiplied) alpha. Channels are 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Color {
    /// Red.
    pub r: f32,
    /// Green.
    pub g: f32,
    /// Blue.
    pub b: f32,
    /// Opacity.
    pub a: f32,
}

impl Color {
    /// Fully transparent.
    pub const CLEAR: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    /// Opaque black.
    pub const BLACK: Self = Self::rgb(0.0, 0.0, 0.0);
    /// Opaque white.
    pub const WHITE: Self = Self::rgb(1.0, 1.0, 1.0);

    /// A colour from all four channels.
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// An opaque colour.
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self::new(r, g, b, 1.0)
    }

    /// An opaque colour from `0xRRGGBB`.
    pub fn hex(rgb: u32) -> Self {
        let channel = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
        Self::rgb(channel(16), channel(8), channel(0))
    }

    /// A colour from `0xRRGGBB` and an opacity.
    pub fn hex_with_alpha(rgb: u32, alpha: f32) -> Self {
        Self::hex(rgb).with_alpha(alpha)
    }

    /// The same colour with its opacity replaced.
    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    /// The same colour with its opacity multiplied by `factor`.
    pub fn with_opacity(self, factor: f32) -> Self {
        Self {
            a: self.a * factor,
            ..self
        }
    }

    /// Blends toward `other` by `t`, channel by channel in sRGB, alpha included.
    pub fn mix(self, other: Color, t: f32) -> Color {
        Color::new(
            self.r + (other.r - self.r) * t,
            self.g + (other.g - self.g) * t,
            self.b + (other.b - self.b) * t,
            self.a + (other.a - self.a) * t,
        )
    }

    /// Blends toward `other` by `t` in `space`.
    ///
    /// In [`ColorSpace::Srgb`] this matches [`mix`](Self::mix). In [`ColorSpace::Oklab`] and
    /// [`ColorSpace::Oklch`] channels are blended premultiplied by alpha and converted back to
    /// straight sRGB, carrying the chromatic endpoint's hue across achromatic or transparent
    /// endpoints.
    pub fn mix_in(self, other: Color, t: f32, space: ColorSpace) -> Color {
        match space {
            ColorSpace::Srgb => self.mix(other, t),
            ColorSpace::Oklab | ColorSpace::Oklch => {
                let [r, g, b, a] = mix_linear_premultiplied_in(self, other, t, space);

                if a <= 0.0 {
                    return Color::CLEAR;
                }

                Color::new(
                    linear_to_srgb(r / a),
                    linear_to_srgb(g / a),
                    linear_to_srgb(b / a),
                    a,
                )
            }
        }
    }

    /// `[r, g, b, a]` in linear light with the colour channels multiplied by alpha. This is what
    /// the renderer blends with.
    pub fn to_linear_premultiplied(self) -> [f32; 4] {
        let a = if self.a.is_finite() {
            self.a.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if a <= 0.0 {
            return [0.0; 4];
        }
        [
            srgb_to_linear(self.r) * a,
            srgb_to_linear(self.g) * a,
            srgb_to_linear(self.b) * a,
            a,
        ]
    }

    /// The colour channels multiplied by alpha, still sRGB-encoded.
    pub fn premultiplied_srgb(self) -> [f32; 4] {
        let a = if self.a.is_finite() {
            self.a.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if a <= 0.0 {
            return [0.0; 4];
        }
        let ch = |v: f32| if v.is_finite() { v * a } else { 0.0 };
        [ch(self.r), ch(self.g), ch(self.b), a]
    }

    /// The same colour with every channel limited to 0 to 1 and NaN counted as 0.
    pub fn clamped(self) -> Color {
        let c = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        Color::new(c(self.r), c(self.g), c(self.b), c(self.a))
    }
}

impl Interpolate for Color {
    fn interpolate(&self, to: &Self, t: f64) -> Self {
        self.mix(*to, t as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_round_trips_and_has_the_known_midpoint() {
        for i in 0..=20 {
            let c = i as f32 / 20.0;
            assert!((linear_to_srgb(srgb_to_linear(c)) - c).abs() < 1e-5);
        }
        assert!((srgb_to_linear(0.5) - 0.214_041).abs() < 1e-5);
        assert_eq!((srgb_to_linear(0.0), srgb_to_linear(1.0)), (0.0, 1.0));
    }

    #[test]
    fn premultiplied_linear_scales_the_decoded_channels_by_alpha() {
        let [r, g, b, a] = Color::new(0.5, 1.0, 0.0, 0.5).to_linear_premultiplied();
        assert!((r - 0.107_02).abs() < 1e-4 && (g - 0.5).abs() < 1e-6 && b == 0.0 && a == 0.5);
    }

    #[test]
    fn mix_and_interpolate_work_in_srgb_including_alpha() {
        let mid = Color::BLACK.mix(Color::CLEAR.with_alpha(0.0), 0.5);
        assert_eq!((mid.r, mid.a), (0.0, 0.5));
        assert_eq!(Color::WHITE.interpolate(&Color::BLACK, 0.25).r, 0.75);
    }

    #[test]
    fn hex_and_opacity() {
        let c = Color::hex(0xFF8000);
        assert_eq!((c.r, c.a), (1.0, 1.0));
        assert!((c.g - 128.0 / 255.0).abs() < 1e-6 && c.b == 0.0);
        assert_eq!(c.with_opacity(0.5).with_opacity(0.5).a, 0.25);
    }

    #[test]
    fn clamping_removes_nan_and_out_of_range_channels() {
        let c = Color::new(f32::NAN, 2.0, -1.0, 0.5).clamped();
        assert_eq!((c.r, c.g, c.b, c.a), (0.0, 1.0, 0.0, 0.5));
    }

    #[test]
    fn a_colour_from_hex_takes_an_opacity_of_its_own() {
        let c = Color::hex_with_alpha(0x0000FF, 0.25);

        assert_eq!((c.r, c.g, c.b, c.a), (0.0, 0.0, 1.0, 0.25));
    }

    #[test]
    fn non_finite_and_out_of_range_alpha_do_not_leak_nan_into_premultiplied_colours() {
        assert_eq!(
            Color::new(0.5, 0.5, 0.5, f32::NAN).to_linear_premultiplied(),
            [0.0; 4]
        );
        assert_eq!(
            Color::new(f32::NAN, f32::INFINITY, 1.0, 1.0).to_linear_premultiplied(),
            [0.0, 0.0, 1.0, 1.0]
        );
        assert_eq!(
            Color::new(1.0, 0.5, 0.0, 2.0).premultiplied_srgb(),
            [1.0, 0.5, 0.0, 1.0]
        );
        assert_eq!(
            Color::new(1.0, 0.5, 0.0, f32::NAN).premultiplied_srgb(),
            [0.0; 4]
        );
    }

    #[test]
    fn oklab_round_trips_across_primary_and_gray_colours() {
        for color in [
            Color::BLACK,
            Color::WHITE,
            Color::rgb(0.5, 0.5, 0.5),
            Color::rgb(1.0, 0.0, 0.0),
            Color::rgb(0.0, 1.0, 0.0),
            Color::rgb(0.0, 0.0, 1.0),
            Color::rgb(1.0, 1.0, 0.0),
            Color::rgb(0.25, 0.6, 0.85),
        ] {
            let lab = linear_srgb_to_oklab(
                srgb_to_linear(color.r),
                srgb_to_linear(color.g),
                srgb_to_linear(color.b),
            );
            let [lr, lg, lb] = oklab_to_linear_srgb(lab);
            let back = Color::rgb(linear_to_srgb(lr), linear_to_srgb(lg), linear_to_srgb(lb));

            assert!(
                (back.r - color.r).abs() < 1e-4
                    && (back.g - color.g).abs() < 1e-4
                    && (back.b - color.b).abs() < 1e-4,
                "{color:?} -> {back:?}"
            );
        }
    }

    #[test]
    fn mix_in_distinguishes_srgb_oklab_and_oklch_and_keeps_hue_vivid_in_oklch() {
        let blue = Color::rgb(0.0, 0.0, 1.0);
        let yellow = Color::rgb(1.0, 1.0, 0.0);

        let srgb = blue.mix_in(yellow, 0.5, ColorSpace::Srgb);
        let oklab = blue.mix_in(yellow, 0.5, ColorSpace::Oklab);
        let oklch = blue.mix_in(yellow, 0.5, ColorSpace::Oklch);

        assert_eq!(srgb, Color::rgb(0.5, 0.5, 0.5));
        // Oklab midpoint between blue and yellow is noticeably brighter than sRGB gray.
        assert!(oklab.g > 0.6, "oklab midpoint: {oklab:?}");
        // Oklch sweeps around the shortest hue arc through vivid green/cyan.
        assert!(
            oklch.g > 0.7 && oklch.r < 0.25,
            "oklch midpoint should stay saturated green-cyan: {oklch:?}"
        );

        // Endpoints round-trip cleanly.
        let at_start = blue.mix_in(yellow, 0.0, ColorSpace::Oklch);
        let at_end = blue.mix_in(yellow, 1.0, ColorSpace::Oklch);
        assert!((at_start.b - 1.0).abs() < 1e-4 && at_start.r < 1e-4);
        assert!((at_end.r - 1.0).abs() < 1e-4 && (at_end.g - 1.0).abs() < 1e-4);
    }

    #[test]
    fn mix_in_oklch_carries_chromatic_hue_from_achromatic_and_transparent_endpoints() {
        let red = Color::rgb(1.0, 0.0, 0.0);

        // Mixing white to red in Oklch carries red's hue so the path matches Oklab along the
        // same constant-hue ray rather than rotating from an arbitrary achromatic hue.
        let pink_lch = Color::WHITE.mix_in(red, 0.5, ColorSpace::Oklch);
        let pink_lab = Color::WHITE.mix_in(red, 0.5, ColorSpace::Oklab);
        assert!(
            (pink_lch.r - pink_lab.r).abs() < 1e-4
                && (pink_lch.g - pink_lab.g).abs() < 1e-4
                && (pink_lch.b - pink_lab.b).abs() < 1e-4,
            "white -> red should match constant-hue Oklab ray: lch={pink_lch:?} lab={pink_lab:?}"
        );

        // Mixing transparent into red stays pure red at half alpha.
        let faded = Color::CLEAR.mix_in(red, 0.5, ColorSpace::Oklab);
        assert!((faded.a - 0.5).abs() < 1e-4);
        assert!(
            (faded.r - 1.0).abs() < 1e-3 && faded.g < 1e-3 && faded.b < 1e-3,
            "clear -> red should not darken: {faded:?}"
        );

        // Non-finite t never leaks NaN.
        let safe = blue_red_safe();
        assert!(
            [safe.r, safe.g, safe.b, safe.a]
                .iter()
                .all(|v| v.is_finite())
        );
    }

    fn blue_red_safe() -> Color {
        Color::rgb(0.0, 0.0, 1.0).mix_in(Color::rgb(1.0, 0.0, 0.0), f32::NAN, ColorSpace::Oklch)
    }
}
