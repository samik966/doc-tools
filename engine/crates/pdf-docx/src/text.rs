//! Reads the text a page shows (ISO 32000-1, 9.3 and 9.4): each character
//! with where it stands, its size, font and colour. Only what text needs
//! of the graphics state is kept; paths are skipped.

use crate::font::Font;
use hayro_syntax::content::ops::TypedInstruction as Op;
use hayro_syntax::content::TypedIter;
use hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use hayro_syntax::page::{Page, Resources};

/// An affine matrix `[a b c d e f]`, as PDF writes them.
type Matrix = [f32; 6];

const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `m` then `n`: PDF's `m × n`.
fn concat(m: Matrix, n: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = m;
    let [a2, b2, c2, d2, e2, f2] = n;
    [
        a * a2 + b * c2,
        a * b2 + b * d2,
        c * a2 + d * c2,
        c * b2 + d * d2,
        e * a2 + f * c2 + e2,
        e * b2 + f * d2 + f2,
    ]
}

fn apply(m: Matrix, (x, y): (f32, f32)) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// One character as the page shows it, in points from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    pub ch: char,
    /// Left end and width.
    pub x: f32,
    pub width: f32,
    /// The baseline, from the top.
    pub y: f32,
    pub size: f32,
    /// Index in the document's fonts.
    pub font: u16,
    pub color: [u8; 3],
    /// Stroked over its fill (render mode 2 or 6): drawn bold.
    pub heavy: bool,
}

/// A page's text.
#[derive(Debug, Default)]
pub struct PageText {
    pub width: f32,
    pub height: f32,
    pub glyphs: Vec<Glyph>,
    /// Characters not upright on the page, left out.
    pub turned: usize,
    /// Characters whose font gives no text for them.
    pub unknown: usize,
    /// An image covers most of the page: a scan, when it has no text.
    pub covered: bool,
}

/// Fonts met so far, shared by every page, with the dictionary each was
/// read from: pages that share a font object share its index.
#[derive(Default)]
pub struct Fonts {
    pub list: Vec<Font>,
    keys: Vec<Option<hayro_syntax::object::ObjectIdentifier>>,
}

impl Fonts {
    /// The font's index; `None` past `u16::MAX` fonts.
    fn index(&mut self, dict: &Dict) -> Option<u16> {
        let key = dict.obj_id();
        if key.is_some() {
            if let Some(i) = self.keys.iter().position(|k| *k == key) {
                return u16::try_from(i).ok();
            }
        }
        if self.list.len() >= usize::from(u16::MAX) {
            return None;
        }
        self.list.push(Font::read(dict));
        self.keys.push(key);
        u16::try_from(self.list.len() - 1).ok()
    }
}

/// Operators and characters a conversion reads at most, over all pages
/// and every reading of a page: about 3,000 full pages. Bounds the work and
/// memory of nested forms drawn many times over.
pub const MAX_WORK: usize = 16_000_000;

/// The work of drawing a form, past its operators: decoding its stream
/// and resources again each time.
const FORM_WORK: usize = 128;

#[derive(Clone)]
struct State {
    ctm: Matrix,
    color: [u8; 3],
    font: Option<u16>,
    size: f32,
    char_spacing: f32,
    word_spacing: f32,
    scaling: f32,
    leading: f32,
    rise: f32,
    mode: u8,
    /// The fill colour space gives device components; else text is black.
    device: bool,
}

/// Forms inside forms, at most: deeper ones are skipped.
const MAX_DEPTH: u32 = 8;
/// Saved states at most: a stream of unmatched `q` stops saving.
const MAX_SAVED: usize = 256;

struct Reader<'f> {
    fonts: &'f mut Fonts,
    /// Work left, shared by every page; at 0 reading stops.
    work: &'f mut usize,
    /// Fonts given as direct dictionaries, by resource name: they have no
    /// object to be known by. Cleared with each set of resources.
    direct: Vec<(Vec<u8>, Option<u16>)>,
    out: PageText,
    state: State,
    saved: Vec<State>,
    tm: Matrix,
    tlm: Matrix,
}

/// The text page `page` shows.
pub fn read(page: &Page, fonts: &mut Fonts, work: &mut usize) -> PageText {
    let (width, height) = page.render_dimensions();
    let base = page.initial_transform(true).as_coeffs().map(|v| v as f32);
    let shown = read_as(page, fonts, work, base, width, height);
    if shown.turned <= shown.glyphs.len() {
        return shown;
    }
    // Most text is turned as the page is shown: read it the quarter turn
    // round that sets the most upright, as a reader would turn the page.
    let turns: [(Matrix, f32, f32); 3] = [
        ([0.0, 1.0, -1.0, 0.0, height, 0.0], height, width),
        ([-1.0, 0.0, 0.0, -1.0, width, height], width, height),
        ([0.0, -1.0, 1.0, 0.0, 0.0, width], height, width),
    ];
    turns
        .into_iter()
        .map(|(turn, w, h)| read_as(page, fonts, work, concat(base, turn), w, h))
        .chain([shown])
        .max_by_key(|t| t.glyphs.len())
        .unwrap_or_default()
}

/// The page's text with `base` mapping it to a `width` × `height` page.
fn read_as(
    page: &Page,
    fonts: &mut Fonts,
    work: &mut usize,
    base: Matrix,
    width: f32,
    height: f32,
) -> PageText {
    let mut reader = Reader {
        fonts,
        work,
        direct: Vec::new(),
        out: PageText {
            width,
            height,
            ..PageText::default()
        },
        state: State {
            ctm: base,
            color: [0, 0, 0],
            font: None,
            size: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            scaling: 1.0,
            leading: 0.0,
            rise: 0.0,
            mode: 0,
            device: true,
        },
        saved: Vec::new(),
        tm: IDENTITY,
        tlm: IDENTITY,
    };
    let mut ops = page.typed_operations();
    reader.run(&mut ops, page.resources(), 0);
    let mut out = reader.out;
    out.glyphs.shrink_to_fit();
    out
}

fn number(n: hayro_syntax::object::Number) -> f32 {
    let v = n.as_f32();
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn gray(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn cmyk(c: f32, m: f32, y: f32, k: f32) -> [u8; 3] {
    let k = 1.0 - k.clamp(0.0, 1.0);
    [
        gray((1.0 - c.clamp(0.0, 1.0)) * k),
        gray((1.0 - m.clamp(0.0, 1.0)) * k),
        gray((1.0 - y.clamp(0.0, 1.0)) * k),
    ]
}

impl Reader<'_> {
    fn run(&mut self, ops: &mut TypedIter, resources: &Resources, depth: u32) {
        while let Some(op) = ops.next() {
            if *self.work == 0 {
                return;
            }
            *self.work -= 1;
            match op {
                Op::SaveState(_) if self.saved.len() < MAX_SAVED => {
                    self.saved.push(self.state.clone());
                }
                Op::RestoreState(_) => {
                    if let Some(state) = self.saved.pop() {
                        self.state = state;
                    }
                }
                Op::Transform(t) => {
                    let m = [t.0, t.1, t.2, t.3, t.4, t.5].map(number);
                    self.state.ctm = concat(m, self.state.ctm);
                }
                Op::NonStrokeColorDeviceGray(g) => self.state.color = [gray(number(g.0)); 3],
                Op::NonStrokeColorDeviceRgb(c) => {
                    self.state.color = [gray(number(c.0)), gray(number(c.1)), gray(number(c.2))];
                }
                Op::NonStrokeColorCmyk(c) => {
                    self.state.color = cmyk(number(c.0), number(c.1), number(c.2), number(c.3));
                }
                Op::ColorSpaceNonStroke(name) => {
                    self.state.device = device_space(name.0, resources);
                    self.state.color = [0, 0, 0];
                }
                Op::NonStrokeColor(c) => self.components(c.0.iter().map(|&n| number(n))),
                Op::NonStrokeColorNamed(c) => self.components(c.0.iter().map(|&n| number(n))),
                Op::BeginText(_) => {
                    self.tm = IDENTITY;
                    self.tlm = IDENTITY;
                }
                Op::CharacterSpacing(v) => self.state.char_spacing = number(v.0),
                Op::WordSpacing(v) => self.state.word_spacing = number(v.0),
                Op::HorizontalScaling(v) => self.state.scaling = number(v.0) / 100.0,
                Op::TextLeading(v) => self.state.leading = number(v.0),
                Op::TextRise(v) => self.state.rise = number(v.0),
                Op::TextRenderingMode(v) => self.state.mode = number(v.0) as u8,
                Op::TextFont(f) => {
                    self.state.font = self.font(f.0, resources);
                    self.state.size = number(f.1);
                }
                Op::NextLine(t) => self.next_line(number(t.0), number(t.1)),
                Op::NextLineAndSetLeading(t) => {
                    self.state.leading = -number(t.1);
                    self.next_line(number(t.0), number(t.1));
                }
                Op::SetTextMatrix(t) => {
                    self.tm = [t.0, t.1, t.2, t.3, t.4, t.5].map(number);
                    self.tlm = self.tm;
                }
                Op::NextLineUsingLeading(_) => self.next_line(0.0, -self.state.leading),
                Op::ShowText(s) => self.show(s.0.as_ref()),
                Op::NextLineAndShowText(s) => {
                    self.next_line(0.0, -self.state.leading);
                    self.show(s.0.as_ref());
                }
                Op::ShowTextWithParameters(t) => {
                    self.state.word_spacing = number(t.0);
                    self.state.char_spacing = number(t.1);
                    self.next_line(0.0, -self.state.leading);
                    self.show(t.2.as_ref());
                }
                Op::ShowTexts(items) => {
                    for item in items.0.iter::<hayro_syntax::object::Object>() {
                        match item {
                            hayro_syntax::object::Object::String(s) => self.show(s.as_ref()),
                            hayro_syntax::object::Object::Number(n) => {
                                let tx = -number(n) / 1000.0 * self.state.size * self.state.scaling;
                                self.tm = concat([1.0, 0.0, 0.0, 1.0, tx, 0.0], self.tm);
                            }
                            _ => {}
                        }
                    }
                }
                Op::XObject(name) => self.x_object(name.0, resources, depth),
                Op::InlineImage(_) => {}
                _ => {}
            }
        }
    }

    /// The font a `Tf` names, read once per font object, or per name for
    /// a direct dictionary.
    fn font(&mut self, name: &Name, resources: &Resources) -> Option<u16> {
        let key = name.as_ref();
        if let Some((_, index)) = self.direct.iter().find(|d| d.0 == key) {
            return *index;
        }
        let dict = resources.get_font(name)?;
        let index = self.fonts.index(&dict);
        if dict.obj_id().is_none() {
            self.direct.push((key.to_vec(), index));
        }
        index
    }

    /// `sc` and `scn` in a device colour space, told by their count.
    fn components(&mut self, values: impl Iterator<Item = f32>) {
        if !self.state.device {
            return;
        }
        let v: Vec<f32> = values.collect();
        self.state.color = match v[..] {
            [g] => [gray(g); 3],
            [r, g, b] => [gray(r), gray(g), gray(b)],
            [c, m, y, k] => cmyk(c, m, y, k),
            _ => self.state.color,
        };
    }

    fn next_line(&mut self, tx: f32, ty: f32) {
        self.tlm = concat([1.0, 0.0, 0.0, 1.0, tx, ty], self.tlm);
        self.tm = self.tlm;
    }

    fn show(&mut self, bytes: &[u8]) {
        let Some(font) = self
            .state
            .font
            .and_then(|i| Some((i, self.fonts.list.get(usize::from(i))?)))
        else {
            // No font, or past the most fonts kept.
            self.out.unknown += bytes.len();
            return;
        };
        let (index, font) = font;
        let s = &self.state;
        let mut rest = bytes;
        while let Some(code) = font.code(rest) {
            rest = rest.get(code.len..).unwrap_or(&[]);
            let advance = (code.width * s.size
                + s.char_spacing
                + if code.space { s.word_spacing } else { 0.0 })
                * s.scaling;
            let m = concat(self.tm, s.ctm);
            let start = apply(m, (0.0, s.rise));
            self.tm = concat([1.0, 0.0, 0.0, 1.0, advance, 0.0], self.tm);
            let end = apply(concat(self.tm, s.ctm), (0.0, s.rise));
            // Upright in the page's top-down space: x right, y down.
            let upright = m[0] > 0.0
                && m[3] < 0.0
                && m[1].abs() < 0.01 * m[0]
                && m[2].abs() < 0.01 * m[0].abs();
            let size = (s.size * m[3]).abs().max(1.0);
            if *self.work == 0 {
                return;
            }
            *self.work -= 1;
            // Off the page as shown: cut away, or outside the crop box.
            let (w, h) = (self.out.width, self.out.height);
            if !(-1.0..=w + 1.0).contains(&start.0) || !(-1.0..=h + 1.0).contains(&start.1) {
                continue;
            }
            if code.text.is_empty() {
                self.out.unknown += 1;
                continue;
            }
            if !upright {
                self.out.turned += code.text.chars().count();
                continue;
            }
            let count = code.text.chars().count() as f32;
            let width = (end.0 - start.0) / count;
            for (i, ch) in code.text.chars().enumerate() {
                self.out.glyphs.push(Glyph {
                    ch,
                    x: start.0 + width * i as f32,
                    width,
                    y: start.1,
                    size,
                    font: index,
                    color: s.color,
                    heavy: matches!(s.mode, 2 | 6),
                });
            }
        }
    }

    /// A form is read in place; an image is only checked for covering the page.
    fn x_object(&mut self, name: &Name, resources: &Resources, depth: u32) {
        let Some(stream) = resources.get_x_object(name) else {
            return;
        };
        let dict = stream.dict();
        match dict.get::<Name>(b"Subtype").as_ref().map(|n| n.as_str()) {
            Some("Form") if depth < MAX_DEPTH => self.form(&stream, resources, depth),
            Some("Image") => {
                // The unit square, as the image's corners on the page.
                let (x0, y0) = apply(self.state.ctm, (0.0, 0.0));
                let (x1, y1) = apply(self.state.ctm, (1.0, 1.0));
                let area = ((x1 - x0) * (y1 - y0)).abs();
                if area > 0.5 * self.out.width * self.out.height {
                    self.out.covered = true;
                }
            }
            _ => {}
        }
    }

    fn form(&mut self, stream: &Stream, resources: &Resources, depth: u32) {
        if *self.work < FORM_WORK {
            *self.work = 0;
            return;
        }
        *self.work -= FORM_WORK;
        let Ok(data) = stream.decoded() else {
            return;
        };
        let dict = stream.dict();
        let saved = (self.state.clone(), self.tm, self.tlm);
        if let Some(m) = dict.get::<[f32; 6]>(b"Matrix") {
            self.state.ctm = concat(
                m.map(|v| if v.is_finite() { v } else { 0.0 }),
                self.state.ctm,
            );
        }
        let own = dict.get::<Dict>(b"Resources").map(Resources::new);
        let direct = own.as_ref().map(|_| std::mem::take(&mut self.direct));
        let depth_saved = self.saved.len();
        let mut ops = TypedIter::new(&data);
        self.run(&mut ops, own.as_ref().unwrap_or(resources), depth + 1);
        // A form's `q` and `Q` don't reach outside it.
        self.saved.truncate(depth_saved);
        if let Some(direct) = direct {
            self.direct = direct;
        }
        (self.state, self.tm, self.tlm) = saved;
    }
}

/// Whether the colour space `name` sets has device components: gray, RGB
/// or CMYK, also as ICC or CIE-based spaces. Separation, DeviceN, Indexed,
/// Pattern and Lab colours aren't converted: their text is black.
fn device_space(name: &Name, resources: &Resources) -> bool {
    match name.as_str() {
        "DeviceGray" | "DeviceRGB" | "DeviceCMYK" | "G" | "RGB" | "CMYK" => return true,
        "Pattern" => return false,
        _ => {}
    }
    let family = match resources.get_color_space(name) {
        Some(Object::Name(n)) => n.as_str().to_owned(),
        Some(Object::Array(a)) => first_name(&a),
        _ => return false,
    };
    matches!(
        family.as_str(),
        "DeviceGray" | "DeviceRGB" | "DeviceCMYK" | "ICCBased" | "CalGray" | "CalRGB"
    )
}

fn first_name(array: &Array) -> String {
    array
        .iter::<Name>()
        .next()
        .map(|n| n.as_str().to_owned())
        .unwrap_or_default()
}
