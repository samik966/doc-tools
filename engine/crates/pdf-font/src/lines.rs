//! Shaped lines of positioned glyphs: what the shape engine returns and text
//! stamps draw, passed between the two engines as bytes.
//!
//! Format, little-endian: `u32` line count; per line an `f32` width and a
//! `u32` glyph count, then per glyph `u8` font, `u16` glyph id, `f32` x and
//! `f32` y; then a `u32` count of text entries, each `u8` font, `u16` glyph,
//! `u16` byte length and that many bytes of UTF-8. Lengths are in ems: font
//! size 1, x from the start of the line, y up from the baseline.

/// A glyph placed on a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// Index into the fonts the line was shaped with.
    pub font: u8,
    pub id: u16,
    pub x: f32,
    pub y: f32,
}

/// One line of glyphs in visual order, left to right.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
}

/// Shaped lines, with the text each glyph was formed from (for `ToUnicode`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lines {
    pub lines: Vec<Line>,
    /// Font, glyph and text; one entry per glyph that starts a cluster.
    pub text: Vec<(u8, u16, String)>,
}

impl Lines {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(self.lines.len() as u32).to_le_bytes());
        for line in &self.lines {
            out.extend_from_slice(&line.width.to_le_bytes());
            out.extend_from_slice(&(line.glyphs.len() as u32).to_le_bytes());
            for g in &line.glyphs {
                out.push(g.font);
                out.extend_from_slice(&g.id.to_le_bytes());
                out.extend_from_slice(&g.x.to_le_bytes());
                out.extend_from_slice(&g.y.to_le_bytes());
            }
        }
        out.extend_from_slice(&(self.text.len() as u32).to_le_bytes());
        for (font, glyph, text) in &self.text {
            // Cut at a character boundary: a cluster this long is no real text.
            let mut end = text.len().min(usize::from(u16::MAX));
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let bytes = text.as_bytes().get(..end).unwrap_or_default();
            out.push(*font);
            out.extend_from_slice(&glyph.to_le_bytes());
            out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    /// `None` for data that ends early or holds invalid UTF-8.
    pub fn decode(data: &[u8]) -> Option<Lines> {
        let mut r = Reader(data);
        let count = r.u32()? as usize;
        // Every line takes at least 8 bytes: no allocation past the data.
        let mut lines = Vec::with_capacity(count.min(data.len() / 8));
        for _ in 0..count {
            let width = r.f32()?;
            let glyphs = r.u32()? as usize;
            let mut line = Line {
                glyphs: Vec::with_capacity(glyphs.min(data.len() / 11)),
                width,
            };
            for _ in 0..glyphs {
                line.glyphs.push(Glyph {
                    font: r.u8()?,
                    id: r.u16()?,
                    x: r.f32()?,
                    y: r.f32()?,
                });
            }
            lines.push(line);
        }
        let entries = r.u32()? as usize;
        let mut text = Vec::with_capacity(entries.min(data.len() / 5));
        for _ in 0..entries {
            let (font, glyph) = (r.u8()?, r.u16()?);
            let len = usize::from(r.u16()?);
            let bytes = r.take(len)?;
            text.push((font, glyph, String::from_utf8(bytes.to_vec()).ok()?));
        }
        let valid = lines
            .iter()
            .flat_map(|l: &Line| l.glyphs.iter().map(|g| [g.x, g.y]).chain([[l.width, 0.0]]))
            .flatten()
            .all(f32::is_finite);
        (valid && r.0.is_empty()).then_some(Lines { lines, text })
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (head, rest) = (self.0.get(..n)?, self.0.get(n..)?);
        self.0 = rest;
        Some(head)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    #[test]
    fn round_trips_and_rejects_damage() {
        let lines = Lines {
            lines: vec![
                Line {
                    glyphs: vec![
                        Glyph {
                            font: 0,
                            id: 7,
                            x: 0.0,
                            y: 0.0,
                        },
                        Glyph {
                            font: 1,
                            id: 300,
                            x: 0.5,
                            y: -0.1,
                        },
                    ],
                    width: 1.25,
                },
                Line::default(),
            ],
            text: vec![(0, 7, "क्ष".into()), (1, 300, "3".into())],
        };
        let data = lines.encode();
        assert_eq!(Lines::decode(&data), Some(lines));
        assert_eq!(Lines::decode(&data[..data.len() - 1]), None);
        let mut longer = data.clone();
        longer.push(0);
        assert_eq!(Lines::decode(&longer), None);
        assert_eq!(Lines::decode(&u32::MAX.to_le_bytes()), None);
    }
}
