//! SVG paint and color parsing: hex, `rgb()`/`rgba()`, `hsl()`/`hsla()`, `currentColor`,
//! `none`/`transparent`, `url(#id)`, and standard SVG color keywords.

use elg_paint::Color;

/// Parsed SVG paint specification for `fill` or `stroke`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SvgPaint {
    None,
    CurrentColor,
    Color(Color),
    Url(String),
}

/// Parses an SVG `fill` or `stroke` value.
pub(crate) fn parse_paint(raw: &str) -> Option<SvgPaint> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.eq_ignore_ascii_case("none") {
        return Some(SvgPaint::None);
    }

    if trimmed.eq_ignore_ascii_case("currentcolor") {
        return Some(SvgPaint::CurrentColor);
    }

    if let Some(id) = parse_url_ref(trimmed) {
        return Some(SvgPaint::Url(id.to_owned()));
    }

    parse_color(trimmed).map(SvgPaint::Color)
}

/// Extracts `id` from `url(#id)` (also accepts quoted `url('#id')` or `url("#id")`).
fn parse_url_ref(raw: &str) -> Option<&str> {
    let lower_prefix = raw.get(..4)?;
    if !lower_prefix.eq_ignore_ascii_case("url(") {
        return None;
    }
    let rest = raw.get(4..)?;
    let close = rest.find(')')?;
    let inner = rest[..close].trim().trim_matches(|c| c == '"' || c == '\'');
    let id = inner.strip_prefix('#')?.trim();
    (!id.is_empty()).then_some(id)
}

/// Parses an SVG color value (hex, `rgb()`, `rgba()`, `hsl()`, `hsla()`, or named color).
pub(crate) fn parse_color(raw: &str) -> Option<Color> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.eq_ignore_ascii_case("transparent") {
        return Some(Color::CLEAR);
    }

    if let Some(hex) = trimmed.strip_prefix('#') {
        return parse_hex(hex);
    }

    let lower = trimmed.to_ascii_lowercase();
    if let Some(args) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_rgb_fn(args);
    }

    if let Some(args) = lower
        .strip_prefix("hsla(")
        .or_else(|| lower.strip_prefix("hsl("))
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_hsl_fn(args);
    }

    named_color(&lower).map(Color::from_rgb_u8)
}

fn parse_hex(hex: &str) -> Option<Color> {
    let bytes = hex.as_bytes();
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let pair = |hi: u8, lo: u8| -> Option<f32> {
        Some(f32::from((nibble(hi)? << 4) | nibble(lo)?) / 255.0)
    };
    let single = |b: u8| -> Option<f32> {
        let v = nibble(b)?;
        Some(f32::from((v << 4) | v) / 255.0)
    };

    match bytes {
        [r, g, b] => Some(Color::rgb(single(*r)?, single(*g)?, single(*b)?)),
        [r, g, b, a] => Some(Color::new(
            single(*r)?,
            single(*g)?,
            single(*b)?,
            single(*a)?,
        )),
        [r0, r1, g0, g1, b0, b1] => Some(Color::rgb(
            pair(*r0, *r1)?,
            pair(*g0, *g1)?,
            pair(*b0, *b1)?,
        )),
        [r0, r1, g0, g1, b0, b1, a0, a1] => Some(Color::new(
            pair(*r0, *r1)?,
            pair(*g0, *g1)?,
            pair(*b0, *b1)?,
            pair(*a0, *a1)?,
        )),
        _ => None,
    }
}

fn parse_rgb_fn(args: &str) -> Option<Color> {
    let parts = split_color_args(args);
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }

    let channel = |token: &str| -> Option<f32> {
        if let Some(pct) = token.strip_suffix('%') {
            let v = pct.trim().parse::<f32>().ok()?;
            v.is_finite().then_some((v / 100.0).clamp(0.0, 1.0))
        } else {
            let v = token.parse::<f32>().ok()?;
            v.is_finite().then_some((v / 255.0).clamp(0.0, 1.0))
        }
    };

    let r = channel(parts[0])?;
    let g = channel(parts[1])?;
    let b = channel(parts[2])?;
    let a = if let Some(alpha) = parts.get(3) {
        parse_alpha(alpha)?
    } else {
        1.0
    };

    Some(Color::new(r, g, b, a))
}

fn parse_hsl_fn(args: &str) -> Option<Color> {
    let parts = split_color_args(args);
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }

    let hue_str = parts[0].strip_suffix("deg").unwrap_or(parts[0]);
    let h = hue_str.trim().parse::<f32>().ok()?;
    let s = parts[1].strip_suffix('%')?.trim().parse::<f32>().ok()?;
    let l = parts[2].strip_suffix('%')?.trim().parse::<f32>().ok()?;
    if !h.is_finite() || !s.is_finite() || !l.is_finite() {
        return None;
    }

    let a = if let Some(alpha) = parts.get(3) {
        parse_alpha(alpha)?
    } else {
        1.0
    };

    let h = ((h % 360.0) + 360.0) % 360.0;
    let s = (s / 100.0).clamp(0.0, 1.0);
    let l = (l / 100.0).clamp(0.0, 1.0);

    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;

    let (r1, g1, b1) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    Some(Color::new(r1 + m, g1 + m, b1 + m, a))
}

fn parse_alpha(token: &str) -> Option<f32> {
    if let Some(pct) = token.strip_suffix('%') {
        let v = pct.trim().parse::<f32>().ok()?;
        v.is_finite().then_some((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v = token.parse::<f32>().ok()?;
        v.is_finite().then_some(v.clamp(0.0, 1.0))
    }
}

fn split_color_args(args: &str) -> Vec<&str> {
    args.split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .collect()
}

trait FromRgbU8 {
    fn from_rgb_u8(rgb: (u8, u8, u8)) -> Self;
}

impl FromRgbU8 for Color {
    fn from_rgb_u8((r, g, b): (u8, u8, u8)) -> Self {
        Self::rgb(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
        )
    }
}

/// Maps standard SVG color keywords (lowercase) to sRGB byte triples.
fn named_color(name: &str) -> Option<(u8, u8, u8)> {
    let rgb = match name {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "lime" => (0, 255, 0),
        "green" => (0, 128, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "silver" => (192, 192, 192),
        "gray" | "grey" => (128, 128, 128),
        "darkgray" | "darkgrey" => (169, 169, 169),
        "lightgray" | "lightgrey" => (211, 211, 211),
        "dimgray" | "dimgrey" => (105, 105, 105),
        "slategray" | "slategrey" => (112, 128, 144),
        "lightslategray" | "lightslategrey" => (119, 136, 153),
        "darkslategray" | "darkslategrey" => (47, 79, 79),
        "maroon" => (128, 0, 0),
        "olive" => (128, 128, 0),
        "purple" => (128, 0, 128),
        "teal" => (0, 128, 128),
        "navy" => (0, 0, 128),
        "orange" => (255, 165, 0),
        "darkorange" => (255, 140, 0),
        "orangered" => (255, 69, 0),
        "gold" => (255, 215, 0),
        "pink" => (255, 192, 203),
        "hotpink" => (255, 105, 180),
        "deeppink" => (255, 20, 147),
        "crimson" => (220, 20, 60),
        "tomato" => (255, 99, 71),
        "coral" => (255, 127, 80),
        "salmon" => (250, 128, 114),
        "darkred" => (139, 0, 0),
        "firebrick" => (178, 34, 34),
        "indianred" => (205, 92, 92),
        "brown" => (165, 42, 42),
        "chocolate" => (210, 105, 30),
        "sienna" => (160, 82, 45),
        "tan" => (210, 180, 140),
        "beige" => (245, 245, 220),
        "ivory" => (255, 255, 240),
        "linen" => (250, 240, 230),
        "snow" => (255, 250, 250),
        "whitesmoke" => (245, 245, 245),
        "gainsboro" => (220, 220, 220),
        "indigo" => (75, 0, 130),
        "violet" => (238, 130, 238),
        "plum" => (221, 160, 221),
        "orchid" => (218, 112, 214),
        "lavender" => (230, 230, 250),
        "rebeccapurple" => (102, 51, 153),
        "blueviolet" => (138, 43, 226),
        "mediumpurple" => (147, 112, 219),
        "slateblue" => (106, 90, 205),
        "royalblue" => (65, 105, 225),
        "dodgerblue" => (30, 144, 255),
        "cornflowerblue" => (100, 149, 237),
        "deepskyblue" => (0, 191, 255),
        "skyblue" => (135, 206, 235),
        "lightblue" => (173, 216, 230),
        "steelblue" => (70, 130, 180),
        "darkblue" => (0, 0, 139),
        "mediumblue" => (0, 0, 205),
        "midnightblue" => (25, 25, 112),
        "turquoise" => (64, 224, 208),
        "darkturquoise" => (0, 206, 209),
        "darkcyan" => (0, 139, 139),
        "aquamarine" => (127, 255, 212),
        "seagreen" => (46, 139, 87),
        "mediumseagreen" => (60, 179, 113),
        "forestgreen" => (34, 139, 34),
        "limegreen" => (50, 205, 50),
        "darkgreen" => (0, 100, 0),
        "lightgreen" => (144, 238, 144),
        "springgreen" => (0, 255, 127),
        "yellowgreen" => (154, 205, 50),
        "chartreuse" => (127, 255, 0),
        "khaki" => (240, 230, 140),
        "goldenrod" => (218, 165, 32),
        "wheat" => (245, 222, 179),
        _ => return None,
    };
    Some(rgb)
}
