//! ASCII banner fonts, as Core's `ascii.font.ts` has them.
//!
//! The glyph tables come from cfonts (GPL-3.0) and are copied from Core; see `README.md` next to this file. A
//! [`Font`] is a handle to one immutable table, so a font needs no parse step and no owner: [`Font::ALL`] lists the
//! tables, [`Font::from_name`] picks one by name, and [`Font::measure`] sizes text without rendering it.
//!
//! Characters are uppercased before lookup, so a lowercase character reaches its uppercase glyph. A character with no
//! glyph, and a space, measure as the space glyph. Glyph rows keep Core's inline `<cN>…</cN>` colour tags;
//! `Font::segments` splits text into runs, taking a 1-based tag index down to 0 and leaving an index past the font's
//! [`Font::colors`] for the caller to fall back to 0.
//!
//! `generated.rs` is built from `data/*.json` by `packages/rust/scripts/gen-fonts.py`.

use std::fmt;

mod generated;

use generated::{BLOCK, GLYPH_ORDER, GRID, HUGE, PALLET, SHADE, SLICK, TINY};

/// The immutable table behind one [`Font`].
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct FontData {
    /// The font's name, as [`Font::from_name`] matches it.
    pub(crate) name: &'static str,
    /// The rows of one glyph.
    pub(crate) lines: u32,
    /// The rows painted above and below the glyphs, counted in [`Font::measure`]'s height.
    pub(crate) buffer: &'static [&'static str],
    /// The rows painted between glyphs.
    pub(crate) letterspace: &'static [&'static str],
    /// The columns between glyphs.
    pub(crate) letterspace_size: u32,
    /// How many colours the glyph rows tag.
    pub(crate) colors: u32,
    /// One glyph-row slice per key of [`GLYPH_ORDER`].
    pub(crate) chars: &'static [&'static [&'static str]],
}

/// The glyph key that every character with no glyph, and a space, measure as.
const SPACE: char = ' ';

/// A glyph position for `character`, or `None` when the font has no glyph for it.
fn glyph_index(character: char) -> Option<usize> {
    GLYPH_ORDER.chars().position(|key| key == character)
}

/// The uppercase form of `character`, when it is a single character, so a lowercase character finds its uppercase
/// glyph. A character whose uppercase form grows, such as `ß`, has no glyph here, as in Core.
fn uppercase(character: char) -> Option<char> {
    let mut uppercase = character.to_uppercase();
    let first = uppercase.next()?;
    uppercase.next().is_none().then_some(first)
}

/// The columns `row` paints, ignoring its colour tags.
fn row_width(row: &str) -> u32 {
    row.chars().filter(|character| *character != '<').count() as u32
}

/// The columns `glyph` paints: its first row, as Core measures with `charDef[0]`.
fn glyph_width(glyph: &[&str]) -> u32 {
    glyph.first().map_or(0, |row| row_width(row))
}

/// One run of text and the 0-based colour index it asks for.
type Segment = (String, usize);

/// The number a tag at `at` carries and the offset just past its `>`, for a `<cN>` or a `</cN>` tag.
fn tag(text: &str, at: usize) -> Option<(usize, usize)> {
    let mut characters = text.get(at..)?.char_indices();
    if characters.next()?.1 != '<' {
        return None;
    }

    let mut character = characters.next()?.1;
    if character == '/' {
        character = characters.next()?.1;
    }
    if character != 'c' {
        return None;
    }

    let mut digits = String::new();
    for (offset, character) in characters {
        if character == '>' {
            return Some((digits.parse().ok()?, at + offset + 1));
        }
        if !character.is_ascii_digit() {
            return None;
        }
        digits.push(character);
    }
    None
}

/// The text end of a `<cN>` tag opening at `at`, and the 0-based index it asks for.
fn open_tag(text: &str, at: usize) -> Option<(usize, usize)> {
    tag(text, at).map(|(number, end)| (end, number.saturating_sub(1)))
}

/// The start and end of a `</cN>` tag at or after `from`.
fn close_tag(text: &str, from: usize) -> Option<(usize, usize)> {
    let mut scan = from;
    while let Some(offset) = text.get(scan..)?.find("</c") {
        let at = scan + offset;
        if let Some((_, end)) = tag(text, at) {
            return Some((at, end));
        }
        scan = at + 1;
    }
    None
}

/// One ASCII banner font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Font(&'static FontData);

impl Font {
    /// The block font.
    pub const BLOCK: Self = Self(&BLOCK);
    /// The grid font.
    pub const GRID: Self = Self(&GRID);
    /// The tall font.
    pub const HUGE: Self = Self(&HUGE);
    /// The pallet font.
    pub const PALLET: Self = Self(&PALLET);
    /// The shaded font.
    pub const SHADE: Self = Self(&SHADE);
    /// The rounded font.
    pub const SLICK: Self = Self(&SLICK);
    /// The smallest font.
    pub const TINY: Self = Self(&TINY);

    /// Every font, in name order.
    pub const ALL: &'static [Self] =
        &[Self::BLOCK, Self::GRID, Self::HUGE, Self::PALLET, Self::SHADE, Self::SLICK, Self::TINY];

    /// The font named `name`, or `None` when no font has that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "block" => Self::BLOCK,
            "grid" => Self::GRID,
            "huge" => Self::HUGE,
            "pallet" => Self::PALLET,
            "shade" => Self::SHADE,
            "slick" => Self::SLICK,
            "tiny" => Self::TINY,
            _ => return None,
        })
    }

    /// The font's name.
    pub fn name(&self) -> &'static str {
        self.0.name
    }

    /// The rows of one glyph.
    pub fn lines(&self) -> u32 {
        self.0.lines
    }

    /// The rows painted above and below the glyphs.
    pub fn buffer(&self) -> &'static [&'static str] {
        self.0.buffer
    }

    /// The rows painted between glyphs.
    pub fn letterspace(&self) -> &'static [&'static str] {
        self.0.letterspace
    }

    /// The columns between glyphs.
    pub fn letterspace_size(&self) -> u32 {
        self.0.letterspace_size
    }

    /// How many colours the glyph rows tag.
    pub fn colors(&self) -> u32 {
        self.0.colors
    }

    /// The glyph rows of the uppercase form of `character`.
    pub(crate) fn glyph(&self, character: char) -> Option<&'static [&'static str]> {
        self.0.chars.get(glyph_index(uppercase(character)?)?).copied()
    }

    /// The glyph rows every character with no glyph measures as.
    pub(crate) fn space(&self) -> Option<&'static [&'static str]> {
        self.0.chars.get(glyph_index(SPACE)?).copied()
    }

    /// The columns `character` paints: its glyph's width, or the space glyph's when the font has none for it.
    pub(crate) fn glyph_width(&self, character: char) -> u32 {
        self.glyph(character).map(glyph_width).or_else(|| self.space().map(glyph_width)).unwrap_or(1)
    }

    /// `text` as the characters it draws, each with the colour index of its tag run. Tag text itself draws nothing.
    pub(crate) fn cells(&self, text: &str) -> Vec<(char, usize)> {
        let mut cells = Vec::new();
        for (run, index) in self.segments(text) {
            cells.extend(run.chars().map(|character| (character, index)));
        }
        cells
    }

    /// The width and height of `text` in cells.
    ///
    /// The width is the sum of the glyph widths with one letterspace between glyphs and never after the last, so
    /// empty text is 0 wide; a glyph's width is its first row, as Core measures. The height is the glyph rows.
    pub fn measure(&self, text: &str) -> (u32, u32) {
        let cells = self.cells(text);
        let mut width = 0;

        for (position, (character, _)) in cells.iter().enumerate() {
            width += self.glyph_width(*character);

            if position + 1 < cells.len() {
                width += self.0.letterspace_size;
            }
        }

        (width, self.0.lines)
    }

    /// `text` split into runs, each with the 0-based index of the `<cN>` tag it sat in.
    ///
    /// Text outside a tag is one run with index 0, and an index below 1 is clamped to 0. A `<cN>` with no closing
    /// tag stays plain text.
    pub(crate) fn segments(&self, text: &str) -> Vec<Segment> {
        let mut segments = Vec::new();
        let mut plain_start = 0;
        let mut scan = 0;

        while let Some(offset) = text.get(scan..).and_then(|rest| rest.find("<c")) {
            let at = scan + offset;
            let Some((open_end, index)) = open_tag(text, at) else {
                scan = at + 1;
                continue;
            };
            let Some((close_start, close_end)) = close_tag(text, open_end) else {
                scan = at + 1;
                continue;
            };

            if let Some(plain) = text.get(plain_start..at)
                && !plain.is_empty()
            {
                segments.push((plain.to_string(), 0));
            }
            if let Some(tagged) = text.get(open_end..close_start) {
                segments.push((tagged.to_string(), index));
            }

            plain_start = close_end;
            scan = close_end;
        }

        if let Some(plain) = text.get(plain_start..)
            && !plain.is_empty()
        {
            segments.push((plain.to_string(), 0));
        }

        segments
    }
}

impl fmt::Display for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_sums_glyph_widths_and_one_letterspace() {
        let font = Font::TINY;
        let single = font.measure("A").0;
        let double = font.measure("AB").0;
        assert_eq!(single, glyph_width(font.glyph('A').expect("a glyph")));
        assert_eq!(double, single * 2 + 1);
        assert_eq!(font.measure(""), (0, font.lines()));
        // The buffer rows are not part of the height, as Core measures it.
        assert_eq!(font.measure("A").1, font.lines());
    }

    #[test]
    fn measure_falls_back_to_the_space_glyph() {
        let font = Font::TINY;
        assert_eq!(font.measure("~"), font.measure(" "));
        // An uppercase form that grows has no glyph either.
        assert_eq!(font.measure("ß"), font.measure(" "));
    }

    #[test]
    fn from_name_knows_tiny_and_rejects_other_names() {
        assert_eq!(Font::from_name("tiny"), Some(Font::TINY));
        assert_eq!(Font::from_name("nope"), None);
        assert_eq!(Font::TINY.name(), "tiny");
        assert_eq!(Font::ALL.len(), 7);
    }

    #[test]
    fn segments_split_tagged_text_into_zero_based_runs() {
        let font = Font::TINY;
        assert_eq!(font.segments("<c1>a</c1>b"), vec![("a".to_string(), 0), ("b".to_string(), 0)]);
        assert_eq!(font.segments("<c0>a</c0>"), vec![("a".to_string(), 0)]);
        assert_eq!(font.segments("x<c2>y</c2>"), vec![("x".to_string(), 0), ("y".to_string(), 1)]);
        assert_eq!(font.segments("x<c1>y"), vec![("x<c1>y".to_string(), 0)]);
    }
}
