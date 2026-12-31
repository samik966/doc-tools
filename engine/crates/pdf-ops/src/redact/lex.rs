//! Content stream operations (ISO 32000-1, 7.8.2): each operator with its
//! operands and the bytes it takes, so a stream can be rewritten an
//! operation at a time. Strings come with their escapes resolved; inline
//! image data is skipped as the `ID` operator's part.

use crate::content::{number, skip_inline_image};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Operand<'a> {
    Number(f32),
    /// A name as written, without its `/`.
    Name(&'a [u8]),
    /// A string's bytes.
    Str(Vec<u8>),
    Array(Vec<Operand<'a>>),
    /// A dictionary's entries, each with the bytes it takes, its key first.
    Dict(Vec<(&'a [u8], Operand<'a>, Range<usize>)>),
    Bool(bool),
    /// `null`, or a token that doesn't read.
    Other,
}

impl Operand<'_> {
    pub(super) fn number(&self) -> Option<f32> {
        match self {
            Operand::Number(n) => Some(*n),
            _ => None,
        }
    }
}

/// One operation: an operator and the operands before it.
#[derive(Debug)]
pub(super) struct Op<'a> {
    pub(super) name: &'a [u8],
    pub(super) operands: Vec<Operand<'a>>,
    /// From its first operand to the end of the operator (for `ID`, past
    /// the image data and its `EI`).
    pub(super) span: Range<usize>,
    /// Whether the op was read as viewers read it: false for `ID` when
    /// the data's end is guessed from the first `EI` after it, and for
    /// every op after operands nested too deep or a number that doesn't
    /// parse.
    pub(super) sure: bool,
}

impl Op<'_> {
    /// The last `N` operands as numbers, when they all are.
    pub(super) fn numbers<const N: usize>(&self) -> Option<[f32; N]> {
        let first = self.operands.len().checked_sub(N)?;
        let mut out = [0.0; N];
        for (slot, operand) in out.iter_mut().zip(self.operands.get(first..)?) {
            *slot = operand.number()?;
        }
        Some(out)
    }
}

/// What the scanner reads next.
enum Token<'a> {
    Operand(Operand<'a>),
    ArrayStart,
    ArrayEnd,
    DictStart,
    DictEnd,
    Keyword(&'a [u8]),
}

/// The components of a colour space named in resources, for inline
/// images.
pub(super) type Spaces<'a> = &'a dyn Fn(&[u8]) -> Option<usize>;

pub(super) struct Ops<'a> {
    data: &'a [u8],
    pos: usize,
    spaces: Option<Spaces<'a>>,
    /// Arrays and dictionaries open around the current operand.
    depth: u32,
    /// Something viewers may read otherwise came up (nesting past
    /// [`MAX_NESTING`], read flat; a number that doesn't parse): every op
    /// from there on is unsure.
    unsure: bool,
    /// The data ended inside a string, array or dictionary.
    open: bool,
}

/// Arrays and dictionaries nested deeper are read flat, so that content
/// can't exhaust the stack.
const MAX_NESTING: u32 = 64;

impl<'a> Ops<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            spaces: None,
            depth: 0,
            unsure: false,
            open: false,
        }
    }

    /// Ops of content whose inline images may name colour spaces in
    /// resources, which `spaces` resolves.
    pub(super) fn with_spaces(data: &'a [u8], spaces: Spaces<'a>) -> Self {
        Self {
            data,
            pos: 0,
            spaces: Some(spaces),
            depth: 0,
            unsure: false,
            open: false,
        }
    }

    /// Whether the data ended inside a string, array or dictionary, so
    /// that what follows it would be read as part of that.
    pub(super) fn ends_open(&self) -> bool {
        self.open
    }

    /// Past white space and comments.
    fn skip_space(&mut self) {
        while let Some(&c) = self.data.get(self.pos) {
            match c {
                b'%' => {
                    while self
                        .data
                        .get(self.pos)
                        .is_some_and(|&b| b != b'\n' && b != b'\r')
                    {
                        self.pos += 1;
                    }
                }
                c if is_space(c) => self.pos += 1,
                _ => return,
            }
        }
    }

    /// The next token and where it starts.
    fn token(&mut self) -> Option<(Token<'a>, usize)> {
        self.skip_space();
        let start = self.pos;
        let c = *self.data.get(start)?;
        self.pos += 1;
        let token = match c {
            b'/' => Token::Operand(Operand::Name(self.regular())),
            b'(' => Token::Operand(Operand::Str(self.literal())),
            b'<' if self.data.get(self.pos) == Some(&b'<') => {
                self.pos += 1;
                Token::DictStart
            }
            b'<' => Token::Operand(Operand::Str(self.hex())),
            b'>' if self.data.get(self.pos) == Some(&b'>') => {
                self.pos += 1;
                Token::DictEnd
            }
            b'[' => Token::ArrayStart,
            b']' => Token::ArrayEnd,
            c if is_regular(c) => {
                self.pos = start;
                let word = self.regular();
                match number(word) {
                    Some(n) => Token::Operand(Operand::Number(n)),
                    None if matches!(word, b"true" | b"false") => {
                        Token::Operand(Operand::Bool(word == b"true"))
                    }
                    None if word == b"null" => Token::Operand(Operand::Other),
                    // Viewers make something of `--5` or `5-3`.
                    None if word
                        .first()
                        .is_some_and(|c| c.is_ascii_digit() || b"+-.".contains(c)) =>
                    {
                        self.unsure = true;
                        Token::Operand(Operand::Other)
                    }
                    None => Token::Keyword(word),
                }
            }
            // A stray delimiter (`)`, `>`, `{`, `}`): read as nothing.
            _ => Token::Operand(Operand::Other),
        };
        Some((token, start))
    }

    /// The regular characters from here (7.2.3).
    fn regular(&mut self) -> &'a [u8] {
        let start = self.pos;
        while self.data.get(self.pos).is_some_and(|&c| is_regular(c)) {
            self.pos += 1;
        }
        self.data.get(start..self.pos).unwrap_or_default()
    }

    /// A literal string's bytes, after its `(` (7.3.4.2).
    fn literal(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut depth = 1usize;
        while let Some(&c) = self.data.get(self.pos) {
            self.pos += 1;
            match c {
                b'\\' => {
                    let Some(&e) = self.data.get(self.pos) else {
                        break;
                    };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut value = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.data.get(self.pos) {
                                    Some(&d @ b'0'..=b'7') => {
                                        value = value * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            // High-order overflow is ignored.
                            out.push((value & 0xff) as u8);
                        }
                        // A line continuation.
                        b'\r' => {
                            if self.data.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                // An end of line in any form reads as `\n`.
                b'\r' => {
                    if self.data.get(self.pos) == Some(&b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                }
                _ => out.push(c),
            }
        }
        if depth > 0 {
            self.open = true;
        }
        out
    }

    /// A hexadecimal string's bytes, after its `<` (7.3.4.3).
    fn hex(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut high: Option<u8> = None;
        while let Some(&c) = self.data.get(self.pos) {
            self.pos += 1;
            let digit = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                b'>' => return Self::pad(out, high),
                _ => continue,
            };
            match high.take() {
                Some(h) => out.push(h << 4 | digit),
                None => high = Some(digit),
            }
        }
        self.open = true;
        Self::pad(out, high)
    }

    /// Hex string bytes, an odd last digit followed by a 0.
    fn pad(mut out: Vec<u8>, high: Option<u8>) -> Vec<u8> {
        if let Some(h) = high {
            out.push(h << 4);
        }
        out
    }

    /// The rest of an array, after its `[`.
    fn array(&mut self) -> Operand<'a> {
        let mut items = Vec::new();
        loop {
            let Some((token, start)) = self.token() else {
                self.open = true;
                break;
            };
            match self.value(token) {
                Some(value) => items.push(value),
                None if matches!(self.data.get(start), Some(b']')) => break,
                // A keyword ends the array where it stands; viewers
                // differ on that.
                None => {
                    self.pos = start;
                    self.unsure = true;
                    break;
                }
            }
        }
        Operand::Array(items)
    }

    /// The rest of a dictionary, after its `<<`.
    fn dict(&mut self) -> Operand<'a> {
        let mut entries = Vec::new();
        loop {
            let Some((token, start)) = self.token() else {
                self.open = true;
                break;
            };
            let key = match token {
                Token::Operand(Operand::Name(key)) => key,
                Token::DictEnd => break,
                Token::Keyword(_) => {
                    self.pos = start;
                    self.unsure = true;
                    break;
                }
                _ => continue,
            };
            let Some((token, at)) = self.token() else {
                self.open = true;
                break;
            };
            match self.value(token) {
                Some(value) => entries.push((key, value, start..self.pos)),
                None => {
                    self.pos = at;
                    if !matches!(self.data.get(at), Some(b'>')) {
                        // Viewers take a keyword for the value.
                        self.unsure = true;
                        break;
                    }
                }
            }
        }
        Operand::Dict(entries)
    }

    /// The operand a token starts, or none for a keyword or a closing one.
    fn value(&mut self, token: Token<'a>) -> Option<Operand<'a>> {
        match token {
            Token::Operand(operand) => Some(operand),
            Token::ArrayStart | Token::DictStart if self.depth >= MAX_NESTING => {
                self.unsure = true;
                Some(Operand::Other)
            }
            Token::ArrayStart => {
                self.depth += 1;
                let array = self.array();
                self.depth -= 1;
                Some(array)
            }
            Token::DictStart => {
                self.depth += 1;
                let dict = self.dict();
                self.depth -= 1;
                Some(dict)
            }
            Token::ArrayEnd | Token::DictEnd | Token::Keyword(_) => None,
        }
    }
}

impl<'a> Iterator for Ops<'a> {
    type Item = Op<'a>;

    fn next(&mut self) -> Option<Op<'a>> {
        let mut operands = Vec::new();
        let mut first = None;
        loop {
            let (token, start) = self.token()?;
            first.get_or_insert(start);
            if let Token::Keyword(name) = token {
                let mut sure = true;
                if name == b"ID" {
                    let rest = self.data.get(self.pos..).unwrap_or_default();
                    let (after, known) = match image_end(&operands, rest, self.spaces) {
                        // Some viewers end the data at an `EI` within it.
                        Some(end) => (
                            rest.get(end..).unwrap_or_default(),
                            !rest.get(..end.saturating_sub(2)).is_some_and(holds_end),
                        ),
                        None => (skip_inline_image(rest), false),
                    };
                    self.pos = self.data.len() - after.len();
                    sure = known;
                }
                let sure = sure && !self.unsure;
                return Some(Op {
                    name,
                    operands,
                    span: first.unwrap_or(start)..self.pos,
                    sure,
                });
            }
            if let Some(value) = self.value(token) {
                operands.push(value);
            }
        }
    }
}

/// Where an inline image's data ends in `rest` (just past `ID`), with its
/// `EI`, as viewers find it (8.9.7): from its size when unfiltered, from
/// the filter's own end marker for ASCIIHex, ASCII85, Flate and DCT. None
/// when that can't be worked out, or no `EI` follows.
/// Whether inline image data holds `EI` between white space, where a
/// viewer reading for it may end the data.
fn holds_end(data: &[u8]) -> bool {
    data.windows(4)
        .any(|w| matches!(w, [a, b'E', b'I', b] if is_space(*a) && !is_regular(*b)))
}

fn image_end(entries: &[Operand<'_>], rest: &[u8], spaces: Option<Spaces<'_>>) -> Option<usize> {
    let get = |short: &[u8], long: &[u8]| {
        entries
            .chunks_exact(2)
            .find(
                |pair| matches!(pair.first(), Some(Operand::Name(k)) if *k == short || *k == long),
            )
            .and_then(|pair| pair.get(1))
    };
    // One whitespace byte separates `ID` from the data.
    let data = rest.get(1..)?;
    let filter = match get(b"F", b"Filter") {
        None => None,
        Some(Operand::Name(f)) => Some(*f),
        Some(Operand::Array(items)) => match items.as_slice() {
            [] => None,
            [Operand::Name(f)] => Some(*f),
            _ => return None,
        },
        Some(_) => return None,
    };
    let length = match filter {
        None => {
            let number = |short: &[u8], long: &[u8]| -> Option<usize> {
                let n = get(short, long)?.number()?;
                (n >= 0.0 && n.fract() == 0.0 && n <= 1e6).then_some(n as usize)
            };
            let mask = matches!(get(b"IM", b"ImageMask"), Some(Operand::Bool(true)));
            let bits = if mask {
                1
            } else {
                number(b"BPC", b"BitsPerComponent")?
            };
            let components = match get(b"CS", b"ColorSpace") {
                _ if mask => 1,
                Some(Operand::Name(b"G" | b"DeviceGray" | b"CalGray")) => 1,
                Some(Operand::Name(b"RGB" | b"DeviceRGB" | b"CalRGB")) => 3,
                Some(Operand::Name(b"CMYK" | b"DeviceCMYK")) => 4,
                Some(Operand::Array(items))
                    if matches!(items.first(), Some(Operand::Name(b"I" | b"Indexed"))) =>
                {
                    1
                }
                Some(Operand::Name(name)) => spaces?(name)?,
                _ => return None,
            };
            let row = number(b"W", b"Width")?
                .checked_mul(components)?
                .checked_mul(bits)?
                .div_ceil(8);
            row.checked_mul(number(b"H", b"Height")?)?
        }
        Some(b"AHx" | b"ASCIIHexDecode") => data.iter().position(|&b| b == b'>')? + 1,
        Some(b"A85" | b"ASCII85Decode") => data.windows(2).position(|w| w == b"~>")? + 2,
        Some(b"Fl" | b"FlateDecode") => {
            // Its checksum may follow, or not.
            let end = inflated_length(data, INLINE_LIMIT)?;
            let with_sum = end + 4;
            if ends_image(data, with_sum).is_some() {
                with_sum
            } else {
                end
            }
        }
        Some(b"DCT" | b"DCTDecode") => data.windows(2).position(|w| w == [0xFF, 0xD9])? + 2,
        Some(_) => return None,
    };
    ends_image(data, length)
}

/// Where image data of `length` bytes ends with what follows it: optional
/// white space and `EI`; none when that doesn't follow.
fn ends_image(data: &[u8], length: usize) -> Option<usize> {
    let after = data.get(length..)?;
    let spaces = after.iter().take_while(|&&b| is_space(b)).count();
    let tail = after.get(spaces..)?;
    let ends = tail.starts_with(b"EI") && tail.get(2).is_none_or(|&b| !is_regular(b) || b == b'/');
    ends.then_some(1 + length + spaces + 2)
}

/// Output an inline image may inflate to, in 32 KB rounds: 4 KB is the
/// most the spec allows; 4 MB is far past anything a viewer draws.
const INLINE_LIMIT: usize = 128;

/// How many bytes of `data` Flate data takes, from its zlib header if it
/// has one to the end of its deflate data (a checksum after it is left to
/// the caller), inflating at most `rounds` times 32 KB; none when it's
/// damaged, cut short or larger.
pub(super) fn inflated_length(data: &[u8], rounds: usize) -> Option<usize> {
    use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
    use miniz_oxide::inflate::TINFLStatus;
    // A ring buffer: the output is only counted through.
    let mut out = vec![0; 32 * 1024];
    // Readers take raw deflate data, and don't check the checksum: the
    // header is skipped when there is one, and the deflate data's own end
    // is the end.
    let header = match data {
        [a, b, ..] if a & 0x0f == 8 && (u16::from(*a) << 8 | u16::from(*b)) % 31 == 0 => {
            // A preset dictionary isn't something PDF data can use.
            if b & 0x20 != 0 {
                return None;
            }
            2
        }
        _ => 0,
    };
    let flags = inflate_flags::TINFL_FLAG_HAS_MORE_INPUT;
    let mut state = DecompressorOxide::new();
    let (mut at, mut out_at) = (header, 0usize);
    for _ in 0..rounds {
        let input = data.get(at..)?;
        let (status, read, written) = decompress(&mut state, input, &mut out, out_at, flags);
        at += read;
        out_at = (out_at + written) % out.len();
        match status {
            TINFLStatus::Done => return Some(at),
            TINFLStatus::HasMoreOutput => {}
            _ => return None,
        }
    }
    None
}

fn is_space(c: u8) -> bool {
    matches!(c, b'\0' | b'\t' | b'\n' | 0x0c | b'\r' | b' ')
}

/// Whether `c` is a regular character (7.2.3): one that runs on into a
/// token beside it.
pub(super) fn is_regular(c: u8) -> bool {
    !is_space(c)
        && !matches!(
            c,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(data: &[u8]) -> Vec<(String, Vec<Operand<'_>>, Range<usize>)> {
        Ops::new(data)
            .map(|op| {
                (
                    String::from_utf8_lossy(op.name).into_owned(),
                    op.operands,
                    op.span,
                )
            })
            .collect()
    }

    #[test]
    fn reads_operands_and_spans() {
        let data = b"q 1 0 0 1 72 720 cm BT /F1 12 Tf (a\\)b\\101\\\n) Tj [<00 4>-250(c)] TJ ET Q";
        let read = ops(data);
        let names: Vec<&str> = read.iter().map(|(n, ..)| n.as_str()).collect();
        assert_eq!(names, ["q", "cm", "BT", "Tf", "Tj", "TJ", "ET", "Q"]);
        assert_eq!(read[3].1, [Operand::Name(b"F1"), Operand::Number(12.0)]);
        assert_eq!(read[4].1, [Operand::Str(b"a)bA".to_vec())]);
        assert_eq!(
            read[5].1,
            [Operand::Array(vec![
                Operand::Str(vec![0x00, 0x40]),
                Operand::Number(-250.0),
                Operand::Str(b"c".to_vec()),
            ])]
        );
        assert_eq!(&data[read[1].2.clone()], b"1 0 0 1 72 720 cm");
    }

    #[test]
    fn reads_dictionaries_with_the_bytes_of_each_entry() {
        let data = b"/Span <</ActualText (secret) /MCID 3>> BDC";
        let read = ops(data);
        let Operand::Dict(entries) = &read[0].1[1] else {
            panic!("{:?}", read[0].1);
        };
        assert_eq!(entries.len(), 2);
        assert_eq!(&data[entries[0].2.clone()], b"/ActualText (secret)");
        assert_eq!(&data[entries[1].2.clone()], b"/MCID 3");
        assert_eq!(read[0].0, "BDC");
    }

    #[test]
    fn measures_zlib_data_within_a_limit() {
        let zlib = miniz_oxide::deflate::compress_to_vec_zlib(&[b' '; 100_000], 6);
        let mut data = zlib.clone();
        data.extend_from_slice(b" EI");
        // Up to its checksum, which readers don't check.
        assert_eq!(inflated_length(&data, 4), Some(zlib.len() - 4));
        // 64 KB of output allowed: too little.
        assert_eq!(inflated_length(&data, 2), None);
        assert_eq!(inflated_length(&zlib[..zlib.len() / 2], 4), None);
        // Raw deflate data, without a header.
        let raw = miniz_oxide::deflate::compress_to_vec(b"q Q", 6);
        assert_eq!(inflated_length(&raw, 4), Some(raw.len()));
    }

    #[test]
    fn reads_deep_nesting_flat_and_unsure() {
        let mut data = "[".repeat(100_000);
        data.push_str(" Tj 1 0 0 1 0 0 cm");
        let all: Vec<_> = Ops::new(data.as_bytes()).collect();
        assert!(!all.is_empty() && all.iter().all(|op| !op.sure));
        assert!(Ops::new(b"[[1]] Tj").all(|op| op.sure));
    }

    #[test]
    fn skips_inline_image_data() {
        let data = b"BI /W 2 /H 1 /BPC 8 /CS /G ID \x00EI\xff EI Q";
        let names: Vec<String> = ops(data).into_iter().map(|(n, ..)| n).collect();
        assert_eq!(names, ["BI", "ID", "Q"]);
    }
}
