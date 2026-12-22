//! The parts of a CMap that text extraction needs (Adobe TN 5014, 5411):
//! code space ranges, to split a string into codes; `bfchar` and
//! `bfrange` mappings, from codes to Unicode; and `cidchar` and `cidrange`
//! mappings, from codes to CIDs.

/// A character map read from an embedded CMap or `ToUnicode` stream.
#[derive(Debug, Default)]
pub struct CMap {
    /// Byte lengths of the code space ranges, with their bounds.
    spaces: Vec<(u8, u32, u32)>,
    /// Code ranges mapped to text, sorted by first code: the first code,
    /// the last, and the text of each code from the first on.
    ranges: Vec<(u32, u32, Target)>,
    /// Code ranges mapped to CIDs, sorted: first code, last, first CID.
    cids: Vec<(u32, u32, u32)>,
}

#[derive(Debug)]
enum Target {
    /// The text of the first code; later codes increment its last character.
    Start(String),
    /// The text of each code in turn.
    Each(Vec<String>),
}

/// Ranges longer than this are cut: a damaged map can't make one lookup
/// table hold millions of entries.
const MAX_EACH: usize = 0x1_0000;

impl CMap {
    /// Read `data`; whatever doesn't parse is skipped.
    pub fn parse(data: &[u8]) -> CMap {
        let mut map = CMap::default();
        let mut tokens = Tokens { data, pos: 0 };
        let mut section = Section::None;
        while let Some(token) = tokens.next() {
            match token {
                Token::Word(b"begincodespacerange") => section = Section::Space,
                Token::Word(b"beginbfchar") => section = Section::Char,
                Token::Word(b"beginbfrange") => section = Section::Range,
                Token::Word(b"begincidchar") => section = Section::CidChar,
                Token::Word(b"begincidrange") => section = Section::CidRange,
                Token::Word(w) if w.starts_with(b"end") => section = Section::None,
                Token::Hex(low) if section != Section::None => {
                    map.entry(section, code(&low), &mut tokens);
                }
                _ => {}
            }
        }
        map.ranges.sort_by_key(|r| r.0);
        map.cids.sort_by_key(|r| r.0);
        map
    }

    fn entry(&mut self, section: Section, (low, len): (u32, u8), tokens: &mut Tokens) {
        match section {
            Section::Space => {
                if let Some(Token::Hex(high)) = tokens.next() {
                    self.spaces.push((len, low, code(&high).0));
                }
            }
            Section::Char => {
                if let Some(Token::Hex(text)) = tokens.next() {
                    self.ranges.push((low, low, Target::Start(utf16(&text))));
                }
            }
            Section::Range => {
                let Some(Token::Hex(high)) = tokens.next() else {
                    return;
                };
                let high = code(&high).0.max(low);
                match tokens.next() {
                    Some(Token::Open) => {
                        let mut each = Vec::new();
                        while let Some(token) = tokens.next() {
                            match token {
                                Token::Hex(t) if each.len() < MAX_EACH => each.push(utf16(&t)),
                                Token::Close => break,
                                _ => {}
                            }
                        }
                        self.ranges.push((low, high, Target::Each(each)));
                    }
                    Some(Token::Hex(t)) => {
                        // Past the last character's plane, codes map to nothing.
                        self.ranges.push((low, high, Target::Start(utf16(&t))));
                    }
                    _ => {}
                }
            }
            Section::CidChar => {
                if let Some(cid) = number(tokens.next()) {
                    self.cids.push((low, low, cid));
                }
            }
            Section::CidRange => {
                let Some(Token::Hex(high)) = tokens.next() else {
                    return;
                };
                if let Some(cid) = number(tokens.next()) {
                    self.cids.push((low, code(&high).0.max(low), cid));
                }
            }
            Section::None => {}
        }
    }

    /// The CID of `code`: by the map's CID mappings, 0 (`.notdef`) for a
    /// code they leave out, or the code itself in a map without any.
    pub fn cid(&self, code: u32) -> u32 {
        if self.cids.is_empty() {
            return code;
        }
        let i = self.cids.partition_point(|r| r.0 <= code);
        self.cids
            .get(..i)
            .and_then(|r| r.iter().rev().find(|r| code <= r.1))
            .map_or(0, |r| r.2.saturating_add(code - r.0))
    }

    /// The length of the code at the start of `bytes`, by the code space
    /// ranges; without any, `default`.
    pub fn code_length(&self, bytes: &[u8], default: u8) -> u8 {
        for &(len, low, high) in &self.spaces {
            let Some(code) = bytes.get(..usize::from(len)) else {
                continue;
            };
            // Each byte within its own bounds (TN 5014, 4.2): <8140> to
            // <9FFC> doesn't hold <8A20>.
            let within = code.iter().enumerate().all(|(i, &b)| {
                let shift = 8 * (usize::from(len) - 1 - i);
                let byte = |v: u32| (v >> shift) as u8;
                (byte(low)..=byte(high)).contains(&b)
            });
            if within {
                return len;
            }
        }
        // A code in no range takes the shortest length (TN 5014, 5.2).
        self.spaces.iter().map(|s| s.0).min().unwrap_or(default)
    }

    /// The text `code` maps to.
    pub fn lookup(&self, code: u32) -> Option<String> {
        let i = self.ranges.partition_point(|r| r.0 <= code);
        // Ranges may overlap: the last that starts at or before the code wins.
        self.ranges
            .get(..i)?
            .iter()
            .rev()
            .find_map(|(low, high, target)| {
                if code > *high {
                    return None;
                }
                let offset = code - low;
                match target {
                    Target::Each(each) => each.get(offset as usize).cloned(),
                    Target::Start(start) => {
                        let mut text = start.clone();
                        let last = text.pop()?;
                        text.push(char::from_u32(last as u32 + offset)?);
                        Some(text)
                    }
                }
            })
    }
}

/// The first `len` bytes of `bytes`, big-endian.
pub fn read_code(bytes: &[u8], len: u8) -> Option<u32> {
    let code = bytes.get(..len as usize)?;
    Some(code.iter().fold(0, |c, &b| (c << 8) | u32::from(b)))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Section {
    None,
    Space,
    Char,
    Range,
    CidChar,
    CidRange,
}

fn number(token: Option<Token>) -> Option<u32> {
    match token {
        // A plain decimal; std's parser would add its error machinery.
        Some(Token::Word(w)) if !w.is_empty() && w.iter().all(u8::is_ascii_digit) => {
            w.iter().try_fold(0u32, |n, &d| {
                n.checked_mul(10)?.checked_add(u32::from(d - b'0'))
            })
        }
        _ => None,
    }
}

enum Token<'a> {
    /// A hex string's bytes: a code or UTF-16BE text, by its place.
    Hex(Vec<u8>),
    Word(&'a [u8]),
    Open,
    Close,
}

/// A hex string as a code: its value and byte length (at most 4).
fn code(bytes: &[u8]) -> (u32, u8) {
    let len = bytes.len().clamp(1, 4) as u8;
    (read_code(bytes, len).unwrap_or(0), len)
}

struct Tokens<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Tokens<'a> {
    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let b = *self.data.get(self.pos)?;
            match b {
                b'%' => {
                    while self
                        .data
                        .get(self.pos)
                        .is_some_and(|&c| c != b'\n' && c != b'\r')
                    {
                        self.pos += 1;
                    }
                }
                b'<' if self.data.get(self.pos + 1) == Some(&b'<') => self.pos += 2,
                b'>' if self.data.get(self.pos + 1) == Some(&b'>') => self.pos += 2,
                b'<' => return Some(self.hex()),
                b'[' => {
                    self.pos += 1;
                    return Some(Token::Open);
                }
                b']' => {
                    self.pos += 1;
                    return Some(Token::Close);
                }
                b'(' => {
                    // Literal strings aren't used for codes here: skip.
                    while self.data.get(self.pos).is_some_and(|&c| c != b')') {
                        self.pos += 1;
                    }
                    self.pos += 1;
                }
                _ if b.is_ascii_whitespace() || b == b'/' || b == b'{' || b == b'}' => {
                    self.pos += 1
                }
                _ => {
                    let start = self.pos;
                    while self
                        .data
                        .get(self.pos)
                        .is_some_and(|&c| !c.is_ascii_whitespace() && !b"<>[]()/%{}".contains(&c))
                    {
                        self.pos += 1;
                    }
                    return Some(Token::Word(self.data.get(start..self.pos)?));
                }
            }
        }
    }

    fn hex(&mut self) -> Token<'a> {
        self.pos += 1;
        let mut bytes = Vec::new();
        let mut half: Option<u8> = None;
        while let Some(&c) = self.data.get(self.pos) {
            self.pos += 1;
            if c == b'>' {
                break;
            }
            let Some(v) = (c as char).to_digit(16) else {
                continue;
            };
            let v = v as u8;
            match half.take() {
                Some(h) => bytes.push(h << 4 | v),
                None => half = Some(v),
            }
        }
        if let Some(h) = half {
            bytes.push(h << 4);
        }
        Token::Hex(bytes)
    }
}

/// UTF-16BE bytes as text; unpaired surrogates become U+FFFD.
pub fn utf16(bytes: &[u8]) -> String {
    let units = bytes.chunks(2).map(|c| {
        u16::from_be_bytes([
            c.first().copied().unwrap_or(0),
            c.get(1).copied().unwrap_or(0),
        ])
    });
    char::decode_utf16(units)
        .map(|c| c.unwrap_or('\u{FFFD}'))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::*;

    #[test]
    fn maps_chars_and_ranges() {
        let map = CMap::parse(
            b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap
            1 begincodespacerange <0000> <FFFF> endcodespacerange
            2 beginbfchar <0003> <0020> <0024> <00660069> endbfchar
            2 beginbfrange <0010> <0012> <0041> <0020> <0021> [<00E9> <D83DDE00>] endbfrange
            endcmap CMapName currentdict /CMap defineresource pop end end",
        );
        assert_eq!(map.lookup(3).as_deref(), Some(" "));
        assert_eq!(map.lookup(0x24).as_deref(), Some("fi"));
        assert_eq!(map.lookup(0x12).as_deref(), Some("C"));
        assert_eq!(map.lookup(0x21).as_deref(), Some("😀"));
        assert_eq!(map.lookup(0x13), None);
        assert_eq!(map.code_length(&[0, 3], 1), 2);
    }

    #[test]
    fn splits_codes_by_their_spaces() {
        let map = CMap::parse(b"2 begincodespacerange <00> <80> <8140> <FFFF> endcodespacerange");
        assert_eq!(map.code_length(&[0x41, 0x42], 2), 1);
        assert_eq!(map.code_length(&[0x81, 0x40], 2), 2);
        // Bytes are bounded one by one: 0x40 is below the low byte 0x80.
        let map = CMap::parse(b"1 begincodespacerange <8180> <9FFC> endcodespacerange");
        assert_eq!(map.code_length(&[0x8A, 0x40], 1), 2);
        let map = CMap::parse(b"2 begincodespacerange <00> <7F> <8180> <9FFC> endcodespacerange");
        assert_eq!(map.code_length(&[0x8A, 0x40], 2), 1);
    }

    #[test]
    fn maps_codes_to_cids() {
        let map = CMap::parse(
            b"1 begincidchar <0041> 3 endcidchar 1 begincidrange <0100> <01FF> 500 endcidrange",
        );
        assert_eq!(map.cid(0x41), 3);
        assert_eq!(map.cid(0x105), 505);
        assert_eq!(map.cid(0x42), 0);
        assert_eq!(CMap::default().cid(0x42), 0x42);
    }
}
