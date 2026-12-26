//! SVG `transform` attribute parser (`translate`, `scale`, `rotate`, `skewX`, `skewY`, `matrix`).

use elg_geometry::Transform2D;

/// Maximum number of transform functions allowed in a single attribute.
const MAX_TRANSFORMS: usize = 64;

/// Maximum magnitude accepted for numeric transform arguments.
const MAX_NUMBER: f32 = 1e9;

/// Parses an SVG `transform` list into a single [`Transform2D`].
///
/// SVG composes a list `A B C` as `M_A * M_B * M_C` (so `C` applies to local points first, then
/// `B`, then `A`). Returns `None` if malformed or if any value is non-finite.
pub(crate) fn parse_transform(input: &str) -> Option<Transform2D> {
    let mut cursor = input.trim();
    if cursor.is_empty() {
        return Some(Transform2D::IDENTITY);
    }

    let mut result = Transform2D::IDENTITY;
    let mut count = 0_usize;

    while !cursor.is_empty() {
        count += 1;
        if count > MAX_TRANSFORMS {
            return None;
        }

        let open = cursor.find('(')?;
        let func = cursor[..open].trim();
        let after_open = &cursor[open + 1..];
        let close = after_open.find(')')?;
        let args_str = &after_open[..close];
        let args = parse_number_list(args_str)?;

        let local = match func {
            "translate" => match args.as_slice() {
                [tx] => Transform2D::translation(*tx, 0.0),
                [tx, ty] => Transform2D::translation(*tx, *ty),
                _ => return None,
            },
            "scale" => match args.as_slice() {
                [sx] => Transform2D::scale(*sx, *sx),
                [sx, sy] => Transform2D::scale(*sx, *sy),
                _ => return None,
            },
            "rotate" => match args.as_slice() {
                [angle] => Transform2D::rotation(*angle),
                [angle, cx, cy] => Transform2D::translation(-*cx, -*cy)
                    .then(Transform2D::rotation(*angle))
                    .then(Transform2D::translation(*cx, *cy)),
                _ => return None,
            },
            "skewX" => match args.as_slice() {
                [angle] => Transform2D::skew(*angle, 0.0),
                _ => return None,
            },
            "skewY" => match args.as_slice() {
                [angle] => Transform2D::skew(0.0, *angle),
                _ => return None,
            },
            "matrix" => match args.as_slice() {
                [a, b, c, d, e, f] => Transform2D::from_matrix(*a, *b, *c, *d, *e, *f),
                _ => return None,
            },
            _ => return None,
        };

        if !local.is_finite() {
            return None;
        }

        // SVG applies later transforms in the list before earlier ones: result = result * local,
        // which in `Transform2D::then` (next * self) is `local.then(result)`.
        result = local.then(result);

        cursor = after_open[close + 1..]
            .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    }

    result.is_finite().then_some(result)
}

/// Parses a whitespace- or comma-separated list of finite SVG numbers.
pub(crate) fn parse_number_list(input: &str) -> Option<Vec<f32>> {
    let mut values = Vec::new();
    let bytes = input.as_bytes();
    let mut pos = 0;

    while pos < bytes.len() {
        while pos < bytes.len() && (bytes[pos].is_ascii_whitespace() || bytes[pos] == b',') {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }

        let (num, next) = read_number(input, pos)?;
        values.push(num);
        pos = next;
    }

    Some(values)
}

/// Reads one finite SVG float starting at `start` and returns `(value, next_byte_index)`.
pub(crate) fn read_number(input: &str, start: usize) -> Option<(f32, usize)> {
    let bytes = input.as_bytes();
    let mut end = start;

    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };

    if matches!(bytes.get(end), Some(b'+' | b'-')) {
        end += 1;
    }

    let whole = digits(end);
    end += whole;

    let mut frac = 0;
    if bytes.get(end) == Some(&b'.') {
        frac = digits(end + 1);
        end += 1 + frac;
    }

    if whole + frac == 0 {
        return None;
    }

    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exp = end + 1;
        if matches!(bytes.get(exp), Some(b'+' | b'-')) {
            exp += 1;
        }
        let exp_digits = digits(exp);
        if exp_digits > 0 {
            end = exp + exp_digits;
        }
    }

    let value = input[start..end].parse::<f32>().ok()?;
    if value.is_finite() && value.abs() <= MAX_NUMBER {
        Some((value, end))
    } else {
        None
    }
}
