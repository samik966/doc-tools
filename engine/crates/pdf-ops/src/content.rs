//! Reading content streams without parsing every operator.

/// Keywords, numbers and names (with their `/`) of a content stream
/// (§7.2), skipping strings, comments and inline image data. Lenient by design: a malformed
/// token never stops the scan, the way viewers keep rendering past one.
pub(crate) struct Tokens<'a>(pub(crate) &'a [u8]);

/// Regular characters (§7.2.3): neither white space nor delimiters. One
/// `match`, which compiles to a table lookup, since the scan tests every byte.
fn is_regular(c: u8) -> bool {
    !matches!(
        c,
        b'\0'
            | b'\t'
            | b'\n'
            | 0x0c
            | b'\r'
            | b' '
            | b'('
            | b')'
            | b'<'
            | b'>'
            | b'['
            | b']'
            | b'{'
            | b'}'
            | b'/'
            | b'%'
    )
}

impl<'a> Iterator for Tokens<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        loop {
            let (&c, rest) = self.0.split_first()?;
            match c {
                b'%' => {
                    let end = rest.iter().position(|&b| b == b'\n' || b == b'\r');
                    self.0 = end.and_then(|e| rest.get(e..)).unwrap_or_default();
                }
                b'(' => self.0 = skip_string(rest),
                b'<' if rest.first() == Some(&b'<') => self.0 = rest.get(1..).unwrap_or_default(),
                b'<' => {
                    let end = rest
                        .iter()
                        .position(|&b| b == b'>')
                        .map_or(rest.len(), |e| e + 1);
                    self.0 = rest.get(end..).unwrap_or_default();
                }
                b'/' => {
                    let len = rest
                        .iter()
                        .position(|&b| !is_regular(b))
                        .map_or(self.0.len(), |e| e + 1);
                    let (token, rest) = self.0.split_at(len);
                    self.0 = rest;
                    return Some(token);
                }
                c if is_regular(c) => {
                    let len = self
                        .0
                        .iter()
                        .position(|&b| !is_regular(b))
                        .unwrap_or(self.0.len());
                    let (token, rest) = self.0.split_at(len);
                    self.0 = if token == b"ID" {
                        skip_inline_image(rest)
                    } else {
                        rest
                    };
                    return Some(token);
                }
                _ => self.0 = rest,
            }
        }
    }
}

/// Past the `)` closing a literal string, honouring nesting and escapes.
fn skip_string(mut s: &[u8]) -> &[u8] {
    let mut depth = 1usize;
    while let Some((&c, rest)) = s.split_first() {
        s = rest;
        match c {
            b'\\' => s = s.get(1..).unwrap_or_default(),
            b'(' => depth += 1,
            b')' if depth == 1 => return s,
            b')' => depth -= 1,
            _ => {}
        }
    }
    s
}

/// Past the `EI` ending inline image data: whitespace, `EI`, then whitespace
/// or the end of the stream.
pub(crate) fn skip_inline_image(s: &[u8]) -> &[u8] {
    let found = s.windows(4).position(
        |w| matches!(w, [a, b'E', b'I', d] if a.is_ascii_whitespace() && d.is_ascii_whitespace()),
    );
    match found {
        Some(i) => s.get(i + 3..).unwrap_or_default(),
        None => &[],
    }
}

/// A PDF number (§7.3.3): an optional sign, digits and at most one point.
pub(crate) fn number(token: &[u8]) -> Option<f32> {
    let (negative, digits) = match token.split_first()? {
        (b'-', rest) => (true, rest),
        (b'+', rest) => (false, rest),
        _ => (false, token),
    };
    let (mut value, mut scale, mut point, mut any) = (0f64, 1f64, false, false);
    for &c in digits {
        match c {
            b'0'..=b'9' => {
                let d = f64::from(c - b'0');
                if point {
                    scale /= 10.0;
                    value += d * scale;
                } else {
                    value = value * 10.0 + d;
                }
                any = true;
            }
            b'.' if !point => point = true,
            _ => return None,
        }
    }
    let value = if negative { -value } else { value } as f32;
    (any && value.is_finite()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yields_keywords_numbers_and_names() {
        let content = b"q 1 0 0 1 .5 -2. cm/Im#201 Do (a (b) \\) c) Tj Q % note\n<</K 1>> BDC BI /W 1 ID x EI EMC";
        let tokens: Vec<&[u8]> = Tokens(content).collect();
        let expected: [&[u8]; 20] = [
            b"q", b"1", b"0", b"0", b"1", b".5", b"-2.", b"cm", b"/Im#201", b"Do", b"Tj", b"Q",
            b"/K", b"1", b"BDC", b"BI", b"/W", b"1", b"ID", b"EMC",
        ];
        assert_eq!(tokens, expected);
    }

    #[test]
    fn reads_numbers() {
        assert_eq!(number(b"12"), Some(12.0));
        assert_eq!(number(b"-.5"), Some(-0.5));
        assert_eq!(number(b"+3."), Some(3.0));
        for bad in [&b"."[..], b"-", b"1.2.3", b"1e5", b"cm", b""] {
            assert_eq!(number(bad), None, "{bad:?}");
        }
    }
}
