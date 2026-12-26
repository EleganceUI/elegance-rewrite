//! Pure-Rust Unicode Bidirectional Algorithm (UAX #9) for paragraph direction detection,
//! directional run splitting, paired bracket resolution, mirroring, and line-level visual
//! reordering.

use std::ops::Range;

/// Base paragraph direction for bidirectional text layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextDirection {
    /// Detect paragraph direction from the first strong directional character (UAX #9 P2/P3),
    /// defaulting to left-to-right when no strong character is present.
    #[default]
    Auto,
    /// Explicit left-to-right paragraph base direction.
    LeftToRight,
    /// Explicit right-to-left paragraph base direction.
    RightToLeft,
}

/// Unicode Bidirectional character categories (UAX #9 Table 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BidiClass {
    /// Left-to-Right (Latin, Greek, Cyrillic, CJK, etc.).
    L,
    /// Right-to-Left (Hebrew, NKo, etc., and RLM).
    R,
    /// Right-to-Left Arabic (Arabic, Syriac, Thaana, and ALM).
    AL,
    /// European Number (`0`..`9`, Extended Arabic-Indic digits).
    EN,
    /// European Number Separator (`+`, `-`).
    ES,
    /// European Number Terminator (`#`, `$`, `%`, currency symbols).
    ET,
    /// Arabic Number (Arabic-Indic digits).
    AN,
    /// Common Number Separator (`,`, `.`, `:`, `/`, NBSP).
    CS,
    /// Nonspacing Mark (combining diacritics, Hebrew points, Arabic harakat).
    Nsm,
    /// Boundary Neutral (zero-width joiners, soft hyphen, format controls).
    BN,
    /// Paragraph Separator (`\n`, `\r`, U+2029).
    B,
    /// Segment Separator (`\t`).
    S,
    /// Whitespace (`' '`, U+2000..U+200A, U+3000).
    WS,
    /// Other Neutral (punctuation, symbols, brackets, emoji).
    ON,
    /// Left-to-Right Embedding (U+202A).
    Lre,
    /// Right-to-Left Embedding (U+202B).
    Rle,
    /// Left-to-Right Override (U+202D).
    Lro,
    /// Right-to-Left Override (U+202E).
    Rlo,
    /// Pop Directional Format (U+202C).
    Pdf,
    /// Left-to-Right Isolate (U+2066).
    Lri,
    /// Right-to-Left Isolate (U+2067).
    Rli,
    /// First Strong Isolate (U+2068).
    Fsi,
    /// Pop Directional Isolate (U+2069).
    Pdi,
}

impl BidiClass {
    fn is_removed_by_x9(self) -> bool {
        matches!(
            self,
            Self::Rle | Self::Lre | Self::Rlo | Self::Lro | Self::Pdf | Self::BN
        )
    }

    fn is_isolate_initiator(self) -> bool {
        matches!(self, Self::Lri | Self::Rli | Self::Fsi)
    }

    fn is_neutral_or_isolate(self) -> bool {
        matches!(
            self,
            Self::B | Self::S | Self::WS | Self::ON | Self::Fsi | Self::Lri | Self::Rli | Self::Pdi
        )
    }
}

/// Classifies `c` into its Unicode `Bidi_Class`.
pub(crate) fn bidi_class(c: char) -> BidiClass {
    let cp = c as u32;

    match c {
        '\u{202A}' => return BidiClass::Lre,
        '\u{202B}' => return BidiClass::Rle,
        '\u{202C}' => return BidiClass::Pdf,
        '\u{202D}' => return BidiClass::Lro,
        '\u{202E}' => return BidiClass::Rlo,
        '\u{2066}' => return BidiClass::Lri,
        '\u{2067}' => return BidiClass::Rli,
        '\u{2068}' => return BidiClass::Fsi,
        '\u{2069}' => return BidiClass::Pdi,
        '\u{200E}' => return BidiClass::L,
        '\u{200F}' => return BidiClass::R,
        '\u{061C}' => return BidiClass::AL,
        '\n' | '\r' | '\u{0085}' | '\u{2029}' => return BidiClass::B,
        '\t' | '\u{000B}' | '\u{001F}' => return BidiClass::S,
        ' ' | '\u{000C}' | '\u{2028}' | '\u{3000}' => return BidiClass::WS,
        '0'..='9' => return BidiClass::EN,
        '+' | '-' => return BidiClass::ES,
        '#' | '$' | '%' => return BidiClass::ET,
        ',' | '.' | ':' | '/' | '\u{00A0}' => return BidiClass::CS,
        'A'..='Z' | 'a'..='z' => return BidiClass::L,
        _ => {}
    }

    if cp < 0x80 {
        return if cp <= 0x08 || (0x0E..=0x1B).contains(&cp) || cp == 0x7F {
            BidiClass::BN
        } else {
            BidiClass::ON
        };
    }

    // Combining marks and variation selectors (NSM).
    if matches!(
        cp,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0711
            | 0x0730..=0x074A
            | 0x07A6..=0x07B0
            | 0x07EB..=0x07F3
            | 0x07FD
            | 0x0816..=0x0819
            | 0x081B..=0x0823
            | 0x0825..=0x0827
            | 0x0829..=0x082D
            | 0x0859..=0x085B
            | 0x0897..=0x089F
            | 0x08CA..=0x08E1
            | 0x08E3..=0x0902
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xE0100..=0xE01EF
    ) {
        return BidiClass::Nsm;
    }

    // Hebrew (R).
    if matches!(cp, 0x0590..=0x05FF | 0xFB1D..=0xFB4F) {
        return BidiClass::R;
    }

    // Arabic block special digits, terminators, separators, and punctuation.
    if (0x0600..=0x06FF).contains(&cp) {
        return match cp {
            0x0600..=0x0605 | 0x0660..=0x0669 | 0x066B..=0x066C | 0x06DD => BidiClass::AN,
            0x0609..=0x060A | 0x066A => BidiClass::ET,
            0x060C => BidiClass::CS,
            0x0606..=0x0607 | 0x060E..=0x060F | 0x066D | 0x06DE | 0x06E9 => BidiClass::ON,
            0x06F0..=0x06F9 => BidiClass::EN,
            _ => BidiClass::AL,
        };
    }

    // Arabic Supplement, Arabic Extended-A/B, Presentation Forms, Syriac, Thaana (AL).
    if matches!(
        cp,
        0x0700..=0x074F
            | 0x0750..=0x07BF
            | 0x0860..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFE
            | 0x1EE00..=0x1EEFF
    ) {
        return BidiClass::AL;
    }

    // NKo, Samaritan, Mandaic, and historic RTL scripts (R).
    if matches!(
        cp,
        0x07C0..=0x085F | 0x10800..=0x10FFF | 0x1E800..=0x1EC6F | 0x1ED00..=0x1EDFF
    ) {
        return BidiClass::R;
    }

    // Whitespace, boundary neutrals, currency, and common symbols/punctuation.
    if matches!(cp, 0x2000..=0x200A | 0x1680 | 0x205F) {
        return BidiClass::WS;
    }

    if matches!(
        cp,
        0x0080..=0x0084 | 0x0086..=0x009F | 0x00AD | 0x200B..=0x200D | 0x2060..=0x2064 | 0xFEFF
    ) {
        return BidiClass::BN;
    }

    if matches!(
        cp,
        0x00A2..=0x00A5 | 0x00B0..=0x00B1 | 0x20A0..=0x20CF | 0x2212..=0x2213
    ) {
        return BidiClass::ET;
    }

    if matches!(
        cp,
        0x00A1..=0x00BF
            | 0x2010..=0x2027
            | 0x2030..=0x205E
            | 0x2190..=0x27BF
            | 0x2900..=0x2BFF
            | 0x3001..=0x3020
            | 0xFE10..=0xFE1F
            | 0xFE30..=0xFE6F
            | 0x1F000..=0x1FAFF
    ) {
        return BidiClass::ON;
    }

    BidiClass::L
}

/// Returns the mirrored counterpart of `c` in right-to-left text (UAX #9 L4), if `c` has one.
pub fn mirrored_char(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        ')' => Some('('),
        '[' => Some(']'),
        ']' => Some('['),
        '{' => Some('}'),
        '}' => Some('{'),
        '<' => Some('>'),
        '>' => Some('<'),
        '\u{00AB}' => Some('\u{00BB}'),
        '\u{00BB}' => Some('\u{00AB}'),
        '\u{2039}' => Some('\u{203A}'),
        '\u{203A}' => Some('\u{2039}'),
        '\u{27E8}' => Some('\u{27E9}'),
        '\u{27E9}' => Some('\u{27E8}'),
        '\u{3008}' => Some('\u{3009}'),
        '\u{3009}' => Some('\u{3008}'),
        '\u{300A}' => Some('\u{300B}'),
        '\u{300B}' => Some('\u{300A}'),
        '\u{300C}' => Some('\u{300D}'),
        '\u{300D}' => Some('\u{300C}'),
        '\u{300E}' => Some('\u{300F}'),
        '\u{300F}' => Some('\u{300E}'),
        '\u{3010}' => Some('\u{3011}'),
        '\u{3011}' => Some('\u{3010}'),
        _ => None,
    }
}

/// Opening/closing bracket classification for UAX #9 Rule N0.
fn paired_bracket(c: char) -> Option<(char, bool)> {
    match c {
        '(' => Some((')', true)),
        ')' => Some(('(', false)),
        '[' => Some((']', true)),
        ']' => Some(('[', false)),
        '{' => Some(('}', true)),
        '}' => Some(('{', false)),
        '\u{27E8}' => Some(('\u{27E9}', true)),
        '\u{27E9}' => Some(('\u{27E8}', false)),
        '\u{3008}' => Some(('\u{3009}', true)),
        '\u{3009}' => Some(('\u{3008}', false)),
        '\u{300A}' => Some(('\u{300B}', true)),
        '\u{300B}' => Some(('\u{300A}', false)),
        '\u{300C}' => Some(('\u{300D}', true)),
        '\u{300D}' => Some(('\u{300C}', false)),
        '\u{300E}' => Some(('\u{300F}', true)),
        '\u{300F}' => Some(('\u{300E}', false)),
        '\u{3010}' => Some(('\u{3011}', true)),
        '\u{3011}' => Some(('\u{3010}', false)),
        _ => None,
    }
}

/// A contiguous logical slice of a paragraph sharing one resolved BiDi embedding level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BidiRun {
    /// Byte range within the paragraph.
    pub range: Range<usize>,
    /// Resolved UAX #9 embedding level (even = LTR, odd = RTL).
    pub level: u8,
}

impl BidiRun {
    /// Whether this run flows right-to-left.
    pub const fn is_rtl(&self) -> bool {
        self.level % 2 == 1
    }
}

/// Resolved bidirectional analysis of a single paragraph.
#[derive(Debug, Clone)]
pub(crate) struct BidiParagraph {
    pub base_level: u8,
    pub is_pure_ltr: bool,
    char_starts: Vec<usize>,
    original_classes: Vec<BidiClass>,
    resolved_levels: Vec<u8>,
}

/// Maximum explicit embedding depth defined by UAX #9 (BD2).
const MAX_DEPTH: u8 = 125;

#[derive(Clone, Copy)]
struct StatusEntry {
    level: u8,
    override_status: Option<BidiClass>,
    isolate: bool,
}

impl BidiParagraph {
    /// Runs UAX #9 bidirectional level resolution on a single paragraph `text`.
    pub(crate) fn analyze(text: &str, direction: TextDirection) -> Self {
        if text.is_empty() {
            let base_level = u8::from(direction == TextDirection::RightToLeft);

            return Self {
                base_level,
                is_pure_ltr: base_level == 0,
                char_starts: Vec::new(),
                original_classes: Vec::new(),
                resolved_levels: Vec::new(),
            };
        }

        // Fast path: when base direction is not forced RTL and the paragraph contains no RTL or
        // explicit directional characters, every character resolves to level 0 with zero heap work.
        if direction != TextDirection::RightToLeft && !may_need_bidi(text) {
            return Self {
                base_level: 0,
                is_pure_ltr: true,
                char_starts: Vec::new(),
                original_classes: Vec::new(),
                resolved_levels: Vec::new(),
            };
        }

        let mut chars = Vec::new();
        let mut char_starts = Vec::new();
        let mut original_classes = Vec::new();

        for (byte, ch) in text.char_indices() {
            chars.push(ch);
            char_starts.push(byte);
            original_classes.push(bidi_class(ch));
        }

        let base_level = match direction {
            TextDirection::LeftToRight => 0,
            TextDirection::RightToLeft => 1,
            TextDirection::Auto => first_strong_level(&original_classes, 0, original_classes.len()),
        };

        let mut classes = original_classes.clone();
        let mut levels = vec![base_level; chars.len()];

        resolve_explicit_levels(&original_classes, base_level, &mut classes, &mut levels);
        resolve_runs(
            &chars,
            &original_classes,
            &mut classes,
            &mut levels,
            base_level,
        );

        Self {
            base_level,
            is_pure_ltr: false,
            char_starts,
            original_classes,
            resolved_levels: levels,
        }
    }

    /// Whether the paragraph's resolved base direction is right-to-left.
    #[cfg(test)]
    pub(crate) fn is_rtl(&self) -> bool {
        self.base_level % 2 == 1
    }

    /// Resolved UAX #9 embedding level for the character starting at `byte` within the paragraph.
    pub(crate) fn level_at_byte(&self, byte: usize) -> u8 {
        if self.is_pure_ltr {
            return 0;
        }

        match self.char_starts.binary_search(&byte) {
            Ok(index) => self.resolved_levels[index],
            Err(index) => index
                .checked_sub(1)
                .and_then(|prev| self.resolved_levels.get(prev).copied())
                .unwrap_or(self.base_level),
        }
    }

    /// Original `BidiClass` of the character starting at `byte` within the paragraph.
    pub(crate) fn original_class_at_byte(&self, byte: usize) -> BidiClass {
        if self.is_pure_ltr {
            return BidiClass::L;
        }

        match self.char_starts.binary_search(&byte) {
            Ok(index) => self.original_classes[index],
            Err(index) => index
                .checked_sub(1)
                .and_then(|prev| self.original_classes.get(prev).copied())
                .unwrap_or(BidiClass::L),
        }
    }

    /// Logical directional runs of `text` in byte order.
    #[cfg(test)]
    pub(crate) fn logical_runs(&self, text: &str) -> Vec<BidiRun> {
        if text.is_empty() {
            return Vec::new();
        }

        if self.is_pure_ltr {
            return vec![BidiRun {
                range: 0..text.len(),
                level: 0,
            }];
        }

        let mut runs: Vec<BidiRun> = Vec::new();

        for (index, &start) in self.char_starts.iter().enumerate() {
            let end = self
                .char_starts
                .get(index + 1)
                .copied()
                .unwrap_or(text.len());
            let level = self.resolved_levels[index];

            match runs.last_mut() {
                Some(last) if last.level == level && last.range.end == start => {
                    last.range.end = end;
                }
                _ => runs.push(BidiRun {
                    range: start..end,
                    level,
                }),
            }
        }

        runs
    }
}

/// Quick scan for characters that can trigger non-zero BiDi levels or explicit overrides.
fn may_need_bidi(text: &str) -> bool {
    text.chars().any(|c| {
        let cp = c as u32;

        cp >= 0x0590
            && matches!(
                bidi_class(c),
                BidiClass::R
                    | BidiClass::AL
                    | BidiClass::AN
                    | BidiClass::Rle
                    | BidiClass::Rlo
                    | BidiClass::Lre
                    | BidiClass::Lro
                    | BidiClass::Pdf
                    | BidiClass::Rli
                    | BidiClass::Lri
                    | BidiClass::Fsi
                    | BidiClass::Pdi
            )
    })
}

/// UAX #9 Rules P2/P3: determines the paragraph or FSI isolate direction from the first strong
/// character at top isolate depth in `classes[start..end]`.
fn first_strong_level(classes: &[BidiClass], start: usize, end: usize) -> u8 {
    let mut isolate_depth = 0_usize;

    for &class in &classes[start..end] {
        if class.is_isolate_initiator() {
            isolate_depth += 1;
            continue;
        }

        if class == BidiClass::Pdi {
            isolate_depth = isolate_depth.saturating_sub(1);
            continue;
        }

        if isolate_depth == 0 {
            match class {
                BidiClass::L => return 0,
                BidiClass::R | BidiClass::AL => return 1,
                _ => {}
            }
        }
    }

    0
}

fn next_odd(level: u8) -> Option<u8> {
    let next = (level + 1) | 1;

    (next <= MAX_DEPTH).then_some(next)
}

fn next_even(level: u8) -> Option<u8> {
    let next = (level + 2) & !1;

    (next <= MAX_DEPTH).then_some(next)
}

/// UAX #9 Rules X1-X8: resolves explicit embedding, override, and isolate levels.
fn resolve_explicit_levels(
    original: &[BidiClass],
    base_level: u8,
    classes: &mut [BidiClass],
    levels: &mut [u8],
) {
    let mut stack = vec![StatusEntry {
        level: base_level,
        override_status: None,
        isolate: false,
    }];
    let mut overflow_isolate: usize = 0;
    let mut overflow_embedding: usize = 0;
    let mut valid_isolates: usize = 0;

    for i in 0..original.len() {
        let class = original[i];
        let top = *stack.last().expect("status stack is never empty");

        match class {
            BidiClass::Rle | BidiClass::Lre | BidiClass::Rlo | BidiClass::Lro => {
                let target = if matches!(class, BidiClass::Rle | BidiClass::Rlo) {
                    next_odd(top.level)
                } else {
                    next_even(top.level)
                };
                let override_status = match class {
                    BidiClass::Rlo => Some(BidiClass::R),
                    BidiClass::Lro => Some(BidiClass::L),
                    _ => None,
                };

                levels[i] = top.level;
                if let Some(level) = target
                    && overflow_isolate == 0
                    && overflow_embedding == 0
                {
                    stack.push(StatusEntry {
                        level,
                        override_status,
                        isolate: false,
                    });
                } else if overflow_isolate == 0 {
                    overflow_embedding += 1;
                }
            }
            BidiClass::Rli | BidiClass::Lri | BidiClass::Fsi => {
                levels[i] = top.level;
                if let Some(over) = top.override_status {
                    classes[i] = over;
                }

                let is_rtl = match class {
                    BidiClass::Rli => true,
                    BidiClass::Lri => false,
                    BidiClass::Fsi => first_strong_level(original, i + 1, original.len()) == 1,
                    _ => false,
                };
                let target = if is_rtl {
                    next_odd(top.level)
                } else {
                    next_even(top.level)
                };

                if let Some(level) = target
                    && overflow_isolate == 0
                    && overflow_embedding == 0
                {
                    valid_isolates += 1;
                    stack.push(StatusEntry {
                        level,
                        override_status: None,
                        isolate: true,
                    });
                } else {
                    overflow_isolate += 1;
                }
            }
            BidiClass::Pdi => {
                if overflow_isolate > 0 {
                    overflow_isolate -= 1;
                } else if valid_isolates > 0 {
                    overflow_embedding = 0;
                    while let Some(popped) = stack.pop() {
                        if popped.isolate {
                            break;
                        }
                    }
                    valid_isolates -= 1;
                }
                let current = *stack.last().expect("status stack is never empty");
                levels[i] = current.level;
                if let Some(over) = current.override_status {
                    classes[i] = over;
                }
            }
            BidiClass::Pdf => {
                levels[i] = top.level;
                if overflow_isolate > 0 {
                    // Ignored inside overflowing isolate.
                } else if overflow_embedding > 0 {
                    overflow_embedding -= 1;
                } else if !top.isolate && stack.len() >= 2 {
                    stack.pop();
                }
            }
            BidiClass::B => {
                levels[i] = base_level;
            }
            _ => {
                levels[i] = top.level;
                if let Some(over) = top.override_status
                    && !class.is_removed_by_x9()
                {
                    classes[i] = over;
                }
            }
        }
    }
}

/// Level-run representation for weak, neutral, and implicit resolution.
struct LevelRun {
    indices: Vec<usize>,
    level: u8,
    sos: BidiClass,
    eos: BidiClass,
}

fn dir_for_level(level: u8) -> BidiClass {
    if level % 2 == 1 {
        BidiClass::R
    } else {
        BidiClass::L
    }
}

/// Builds level runs (ignoring X9-removed formatting characters) and resolves weak (W1-W7),
/// neutral/bracket (N0-N2), and implicit (I1-I2) types on each run.
fn resolve_runs(
    chars: &[char],
    original: &[BidiClass],
    classes: &mut [BidiClass],
    levels: &mut [u8],
    base_level: u8,
) {
    // Collect maximal level runs of non-X9 characters.
    let mut raw_runs: Vec<(u8, Vec<usize>)> = Vec::new();

    for i in 0..original.len() {
        if original[i].is_removed_by_x9() {
            continue;
        }

        let level = levels[i];
        match raw_runs.last_mut() {
            Some((run_level, indices)) if *run_level == level => indices.push(i),
            _ => raw_runs.push((level, vec![i])),
        }
    }

    let mut runs = Vec::with_capacity(raw_runs.len());

    for (idx, (level, indices)) in raw_runs.iter().enumerate() {
        let prev_level = if idx == 0 {
            base_level
        } else {
            raw_runs[idx - 1].0
        };
        let next_level = raw_runs
            .get(idx + 1)
            .map_or(base_level, |(next_lvl, _)| *next_lvl);

        runs.push(LevelRun {
            indices: indices.clone(),
            level: *level,
            sos: dir_for_level((*level).max(prev_level)),
            eos: dir_for_level((*level).max(next_level)),
        });
    }

    for run in &runs {
        resolve_weak(run, classes);
        resolve_brackets(chars, original, run, classes);
        resolve_neutrals(run, classes);
        resolve_implicit(run, classes, levels);
    }

    // Assign X9-removed characters the level of their preceding non-removed character so runs do
    // not fragment around invisible controls.
    for i in 0..original.len() {
        if original[i].is_removed_by_x9() {
            levels[i] = if i == 0 { base_level } else { levels[i - 1] };
        }
    }
}

/// UAX #9 Rules W1-W7.
fn resolve_weak(run: &LevelRun, classes: &mut [BidiClass]) {
    let idx = &run.indices;

    // W1: Nonspacing marks inherit the type of the preceding character (or sos).
    let mut prev = run.sos;
    for &i in idx {
        if classes[i] == BidiClass::Nsm {
            classes[i] = if prev.is_isolate_initiator() || prev == BidiClass::Pdi {
                BidiClass::ON
            } else {
                prev
            };
        }
        prev = classes[i];
    }

    // W2: EN changes to AN when the last strong type was AL.
    let mut last_strong = run.sos;
    for &i in idx {
        match classes[i] {
            BidiClass::L | BidiClass::R | BidiClass::AL => last_strong = classes[i],
            BidiClass::EN if last_strong == BidiClass::AL => classes[i] = BidiClass::AN,
            _ => {}
        }
    }

    // W3: Change all ALs to R.
    for &i in idx {
        if classes[i] == BidiClass::AL {
            classes[i] = BidiClass::R;
        }
    }

    // W4: Single ES between two ENs becomes EN; single CS between two ENs or two ANs takes that type.
    for pos in 1..idx.len().saturating_sub(1) {
        let cur = idx[pos];
        let before = classes[idx[pos - 1]];
        let after = classes[idx[pos + 1]];

        match classes[cur] {
            BidiClass::ES if before == BidiClass::EN && after == BidiClass::EN => {
                classes[cur] = BidiClass::EN;
            }
            BidiClass::CS if before == BidiClass::EN && after == BidiClass::EN => {
                classes[cur] = BidiClass::EN;
            }
            BidiClass::CS if before == BidiClass::AN && after == BidiClass::AN => {
                classes[cur] = BidiClass::AN;
            }
            _ => {}
        }
    }

    // W5: Sequences of ETs adjacent to EN become EN.
    let mut pos = 0;
    while pos < idx.len() {
        if classes[idx[pos]] != BidiClass::ET {
            pos += 1;
            continue;
        }

        let start = pos;
        while pos < idx.len() && classes[idx[pos]] == BidiClass::ET {
            pos += 1;
        }

        let adjacent_en = (start > 0 && classes[idx[start - 1]] == BidiClass::EN)
            || (pos < idx.len() && classes[idx[pos]] == BidiClass::EN);

        if adjacent_en {
            for &i in &idx[start..pos] {
                classes[i] = BidiClass::EN;
            }
        }
    }

    // W6: Remaining separators and terminators become ON.
    for &i in idx {
        if matches!(classes[i], BidiClass::ES | BidiClass::ET | BidiClass::CS) {
            classes[i] = BidiClass::ON;
        }
    }

    // W7: EN becomes L when the last strong type (or sos) is L.
    let mut last_strong = run.sos;
    for &i in idx {
        match classes[i] {
            BidiClass::L | BidiClass::R => last_strong = classes[i],
            BidiClass::EN if last_strong == BidiClass::L => classes[i] = BidiClass::L,
            _ => {}
        }
    }
}

/// Strong type as seen by N0/N1 (EN and AN act like R).
fn strong_for_neutral(class: BidiClass) -> Option<BidiClass> {
    match class {
        BidiClass::L => Some(BidiClass::L),
        BidiClass::R | BidiClass::EN | BidiClass::AN => Some(BidiClass::R),
        _ => None,
    }
}

/// UAX #9 Rule N0: paired bracket resolution (BD16 + N0).
fn resolve_brackets(
    chars: &[char],
    original: &[BidiClass],
    run: &LevelRun,
    classes: &mut [BidiClass],
) {
    let idx = &run.indices;
    let embedding_dir = dir_for_level(run.level);
    let opposite_dir = if embedding_dir == BidiClass::L {
        BidiClass::R
    } else {
        BidiClass::L
    };

    // BD16: identify matching bracket pairs (max stack depth 63 per UAX #9).
    let mut open_stack: Vec<(usize, char)> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();

    for (pos, &char_idx) in idx.iter().enumerate() {
        if classes[char_idx] != BidiClass::ON {
            continue;
        }

        let Some((partner, is_open)) = paired_bracket(chars[char_idx]) else {
            continue;
        };

        if is_open {
            if open_stack.len() >= 63 {
                break;
            }
            open_stack.push((pos, partner));
        } else if let Some(found) = open_stack
            .iter()
            .rposition(|&(_, expected)| expected == chars[char_idx])
        {
            let (open_pos, _) = open_stack[found];
            open_stack.truncate(found);
            pairs.push((open_pos, pos));
        }
    }

    pairs.sort_by_key(|&(open_pos, _)| open_pos);

    for (open_pos, close_pos) in pairs {
        let mut has_embedding = false;
        let mut has_opposite = false;

        for &char_idx in &idx[(open_pos + 1)..close_pos] {
            if let Some(strong) = strong_for_neutral(classes[char_idx]) {
                if strong == embedding_dir {
                    has_embedding = true;
                    break;
                } else if strong == opposite_dir {
                    has_opposite = true;
                }
            }
        }

        let resolved = if has_embedding {
            Some(embedding_dir)
        } else if has_opposite {
            let mut context = run.sos;
            for &char_idx in idx[..open_pos].iter().rev() {
                if let Some(strong) = strong_for_neutral(classes[char_idx]) {
                    context = strong;
                    break;
                }
            }
            Some(if context == opposite_dir {
                opposite_dir
            } else {
                embedding_dir
            })
        } else {
            None
        };

        if let Some(dir) = resolved {
            classes[idx[open_pos]] = dir;
            classes[idx[close_pos]] = dir;

            // Any NSMs immediately following either bracket inherit its resolved direction.
            for bracket_pos in [open_pos, close_pos] {
                let mut next = bracket_pos + 1;
                while next < idx.len() && original[idx[next]] == BidiClass::Nsm {
                    classes[idx[next]] = dir;
                    next += 1;
                }
            }
        }
    }
}

/// UAX #9 Rules N1 and N2.
fn resolve_neutrals(run: &LevelRun, classes: &mut [BidiClass]) {
    let idx = &run.indices;
    let embedding_dir = dir_for_level(run.level);
    let mut pos = 0;

    while pos < idx.len() {
        if !classes[idx[pos]].is_neutral_or_isolate() {
            pos += 1;
            continue;
        }

        let start = pos;
        while pos < idx.len() && classes[idx[pos]].is_neutral_or_isolate() {
            pos += 1;
        }

        let before = if start == 0 {
            run.sos
        } else {
            strong_for_neutral(classes[idx[start - 1]]).unwrap_or(run.sos)
        };
        let after = if pos >= idx.len() {
            run.eos
        } else {
            strong_for_neutral(classes[idx[pos]]).unwrap_or(run.eos)
        };

        let resolved = if before == after {
            before
        } else {
            embedding_dir
        };

        for &i in &idx[start..pos] {
            classes[i] = resolved;
        }
    }
}

/// UAX #9 Rules I1 and I2.
fn resolve_implicit(run: &LevelRun, classes: &[BidiClass], levels: &mut [u8]) {
    let odd = run.level % 2 == 1;

    for &i in &run.indices {
        let delta = if !odd {
            match classes[i] {
                BidiClass::R => 1,
                BidiClass::AN | BidiClass::EN => 2,
                _ => 0,
            }
        } else {
            match classes[i] {
                BidiClass::L | BidiClass::AN | BidiClass::EN => 1,
                _ => 0,
            }
        };

        levels[i] = levels[i].saturating_add(delta);
    }
}

/// Applies UAX #9 Rule L1 (trailing whitespace and segment/paragraph separator level reset) and
/// Rule L2 (visual run reordering) to a line whose items have `(original_class, resolved_level)`.
///
/// Returns the visual indices into the input slice (left to right) together with each item's
/// effective post-L1 level.
pub(crate) fn reorder_line(items: &[(BidiClass, u8)], base_level: u8) -> Vec<(usize, u8)> {
    let mut line_levels: Vec<u8> = items.iter().map(|&(_, level)| level).collect();

    // L1: Reset S/B and any preceding WS/isolates/BN, plus trailing WS/isolates/BN at line end,
    // to the paragraph base level.
    let resettable = |class: BidiClass| {
        matches!(
            class,
            BidiClass::WS
                | BidiClass::Fsi
                | BidiClass::Lri
                | BidiClass::Rli
                | BidiClass::Pdi
                | BidiClass::BN
        )
    };

    for i in 0..items.len() {
        if matches!(items[i].0, BidiClass::S | BidiClass::B) {
            line_levels[i] = base_level;
            let mut back = i;
            while back > 0 && resettable(items[back - 1].0) {
                back -= 1;
                line_levels[back] = base_level;
            }
        }
    }

    let mut tail = items.len();
    while tail > 0 && resettable(items[tail - 1].0) {
        tail -= 1;
        line_levels[tail] = base_level;
    }

    let mut order: Vec<(usize, u8)> = line_levels.into_iter().enumerate().collect();

    // L2: From the highest level down to the lowest odd level, reverse any contiguous sequence
    // of items at that level or higher.
    let mut max_level = 0_u8;
    let mut min_odd = u8::MAX;

    for &(_, level) in &order {
        max_level = max_level.max(level);
        if level % 2 == 1 {
            min_odd = min_odd.min(level);
        }
    }

    if min_odd <= max_level {
        for level in (min_odd..=max_level).rev() {
            let mut i = 0;
            while i < order.len() {
                if order[i].1 < level {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < order.len() && order[i].1 >= level {
                    i += 1;
                }
                order[start..i].reverse();
            }
        }
    }

    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visual_chars(text: &str, direction: TextDirection) -> String {
        let para = BidiParagraph::analyze(text, direction);
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let items: Vec<(BidiClass, u8)> = chars
            .iter()
            .map(|&(byte, _)| (para.original_class_at_byte(byte), para.level_at_byte(byte)))
            .collect();
        let ordered = reorder_line(&items, para.base_level);

        ordered
            .into_iter()
            .map(|(idx, level)| {
                let c = chars[idx].1;
                if level % 2 == 1 {
                    mirrored_char(c).unwrap_or(c)
                } else {
                    c
                }
            })
            .collect()
    }

    #[test]
    fn pure_ltr_takes_fast_path_and_keeps_level_zero() {
        let para = BidiParagraph::analyze("Hello, world! 123", TextDirection::Auto);

        assert!(para.is_pure_ltr);
        assert!(!para.is_rtl());
        assert_eq!(para.logical_runs("Hello, world! 123").len(), 1);
        assert_eq!(
            visual_chars("Hello, world! 123", TextDirection::Auto),
            "Hello, world! 123"
        );
    }

    #[test]
    fn auto_detects_hebrew_and_arabic_rtl_base_direction() {
        let hebrew = BidiParagraph::analyze("שלום עולם", TextDirection::Auto);
        let arabic = BidiParagraph::analyze("مرحبا بالعالم", TextDirection::Auto);

        assert!(hebrew.is_rtl());
        assert!(arabic.is_rtl());
        assert_eq!(hebrew.level_at_byte(0), 1);
        assert_eq!(arabic.level_at_byte(0), 1);
    }

    #[test]
    fn mixed_ltr_paragraph_reorders_rtl_and_numbers_per_uax9() {
        // Logical: "abc " + Hebrew "אבג" + " 123"
        // In LTR paragraph: "abc " (0), "אבג " (1), "123" (2) -> visual "abc 123 גבא"
        let text = "abc \u{05D0}\u{05D1}\u{05D2} 123";
        let visual = visual_chars(text, TextDirection::LeftToRight);

        assert_eq!(visual, "abc 123 \u{05D2}\u{05D1}\u{05D0}");
    }

    #[test]
    fn rtl_paragraph_keeps_embedded_latin_and_digits_left_to_right() {
        // Logical: Hebrew "אב" + " " + "Hi 42"
        // Visual (RTL base): "Hi 42 בא"
        let text = "\u{05D0}\u{05D1} Hi 42";
        let visual = visual_chars(text, TextDirection::Auto);

        assert_eq!(visual, "Hi 42 \u{05D1}\u{05D0}");
    }

    #[test]
    fn explicit_rtl_base_direction_orders_punctuation_and_trailing_spaces() {
        // Forced RTL base on neutral-bounded text: "abc!" -> "!abc" visually.
        let visual = visual_chars("abc!", TextDirection::RightToLeft);

        assert_eq!(visual, "!abc");
    }

    #[test]
    fn paired_brackets_resolve_and_mirror_in_rtl_context() {
        // Hebrew "א(ב)" -> visually "(ב)א" with mirrored parens around RTL content.
        let text = "\u{05D0}(\u{05D1})";
        let visual = visual_chars(text, TextDirection::Auto);

        assert_eq!(visual, "(\u{05D1})\u{05D0}");
        assert_eq!(mirrored_char('('), Some(')'));
        assert_eq!(mirrored_char('['), Some(']'));
        assert_eq!(mirrored_char('a'), None);
    }

    #[test]
    fn arabic_indic_numbers_stay_left_to_right_inside_arabic() {
        // Arabic "أب ١٢٣" -> visual "١٢٣ بأ"
        let text = "\u{0623}\u{0628} \u{0661}\u{0662}\u{0663}";
        let visual = visual_chars(text, TextDirection::Auto);

        assert_eq!(visual, "\u{0661}\u{0662}\u{0663} \u{0628}\u{0623}");
    }
}
