//! Reads the text a page shows (ISO 32000-1, 9.3 and 9.4): each character
//! with where it stands, its size, font and colour; and the straight lines
//! and filled boxes it draws (8.5), which may be table borders and shading,
//! the pictures it draws (8.9), and its links to the web (12.5.6.5). Only
//! what these need of the graphics state is kept.

use crate::font::Font;
use crate::image::Images;
use hayro_syntax::content::ops::TypedInstruction as Op;
use hayro_syntax::content::TypedIter;
use hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use hayro_syntax::page::{Page, Resources};
use std::collections::HashMap;
use std::fmt::Write;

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
    /// The link it is in: from 1, in the document's links; 0 for none.
    pub link: u32,
}

/// A picture the page draws upright, in points from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picture {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// Index in the document's pictures.
    pub image: usize,
    pub view: View,
}

/// How a picture shows its image: the share cut off each side, left, top,
/// right and bottom of the image as stored, and whether it is mirrored
/// across and upside down.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct View {
    pub crop: [f32; 4],
    pub flip: (bool, bool),
}

/// What pages share besides fonts: pictures, and link targets.
#[derive(Default)]
pub struct Assets<'a> {
    pub images: Images<'a>,
    /// Web and mail addresses, each once.
    pub links: Vec<String>,
    /// Each address's index in `links`.
    known: HashMap<String, u32>,
}

/// A straight, upright line the page draws: a stroked segment, or a filled
/// box thin enough to be one. In points from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rule {
    pub horizontal: bool,
    /// Its y when horizontal, its x when vertical.
    pub at: f32,
    /// Where it starts and ends along its length.
    pub from: f32,
    pub to: f32,
    /// Thickness; 0 for an edge of a filled box, which shows no line.
    pub width: f32,
    pub color: [u8; 3],
    pub dashed: bool,
}

/// A filled upright box larger than a line: a cell's shading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fill {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub color: [u8; 3],
}

/// A page's text.
#[derive(Debug, Default)]
pub struct PageText {
    pub width: f32,
    pub height: f32,
    pub glyphs: Vec<Glyph>,
    pub rules: Vec<Rule>,
    pub fills: Vec<Fill>,
    pub pictures: Vec<Picture>,
    /// Characters not upright on the page, left out.
    pub turned: usize,
    /// Characters whose font gives no text for them.
    pub unknown: usize,
    /// An image covers most of the page: a scan, when it has no text.
    pub covered: bool,
    /// Pictures drawn turned or skewed, left out.
    pub skewed: usize,
}

impl PageText {
    /// Give back the room its lists kept while growing: every page's text is
    /// held until the document is rebuilt.
    pub fn shrink(&mut self) {
        self.glyphs.shrink_to_fit();
        self.rules.shrink_to_fit();
        self.fills.shrink_to_fit();
        self.pictures.shrink_to_fit();
    }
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
    stroke: [u8; 3],
    stroke_device: bool,
    line_width: f32,
    /// Strokes are dashed or dotted.
    dashed: bool,
    /// The clipping path's bounds, on the page.
    clip: [f32; 4],
}

/// The path being built, in page space: its straight segments and boxes.
#[derive(Default)]
struct Path {
    segments: Vec<[f32; 4]>,
    boxes: Vec<[f32; 4]>,
    start: (f32, f32),
    current: (f32, f32),
    /// The bounds of every point given, curves' control points included.
    extent: Option<[f32; 4]>,
    /// `W` or `W*` makes the path the clipping path when it ends.
    clip: bool,
}

/// Lines and boxes a page keeps at most: past that it is a drawing, not
/// a table.
const MAX_RULES: usize = 20_000;

/// Boxes thinner than this are lines.
const THIN: f32 = 2.5;

/// Forms inside forms, at most: deeper ones are skipped.
const MAX_DEPTH: u32 = 8;
/// Saved states at most: a stream of unmatched `q` stops saving.
const MAX_SAVED: usize = 256;

struct Reader<'f, 'a> {
    fonts: &'f mut Fonts,
    assets: &'f mut Assets<'a>,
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
    path: Path,
}

/// The text page `page` shows.
pub fn read<'a>(
    page: &Page<'a>,
    fonts: &mut Fonts,
    assets: &mut Assets<'a>,
    work: &mut usize,
) -> PageText {
    let (width, height) = page.render_dimensions();
    let base = page.initial_transform(true).as_coeffs().map(|v| v as f32);
    let shown = read_as(page, fonts, assets, work, base, width, height);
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
        .map(|(turn, w, h)| read_as(page, fonts, assets, work, concat(base, turn), w, h))
        .chain([shown])
        .max_by_key(|t| t.glyphs.len())
        .unwrap_or_default()
}

/// The page's text with `base` mapping it to a `width` × `height` page.
fn read_as<'a>(
    page: &Page<'a>,
    fonts: &mut Fonts,
    assets: &mut Assets<'a>,
    work: &mut usize,
    base: Matrix,
    width: f32,
    height: f32,
) -> PageText {
    let mut reader = Reader {
        fonts,
        assets,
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
            stroke: [0, 0, 0],
            stroke_device: true,
            line_width: 1.0,
            dashed: false,
            clip: [0.0, 0.0, width, height],
        },
        saved: Vec::new(),
        tm: IDENTITY,
        tlm: IDENTITY,
        path: Path::default(),
    };
    let mut ops = page.typed_operations();
    reader.run(&mut ops, page.resources(), 0);
    let links = links(page, base, reader.assets, reader.work);
    let mut out = reader.out;
    mark(&mut out, &links);
    out.glyphs.shrink_to_fit();
    out.rules.shrink_to_fit();
    out
}

/// Pictures a page records at most.
const MAX_PICTURES: usize = 1000;

/// Link annotations a page keeps at most.
const MAX_LINKS: usize = 500;

/// The page's links to web and mail addresses: the boxes each covers, its
/// quadrilaterals' bounds or else its rectangle, mapped by `base`, and its
/// index in `assets.links`, from 1. Each annotation spends `work`.
fn links(page: &Page, base: Matrix, assets: &mut Assets, work: &mut usize) -> Vec<([f32; 4], u32)> {
    let Some(annots) = page.raw().get::<Array>(b"Annots") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = 0;
    for annot in annots.iter::<Dict>() {
        if seen >= MAX_LINKS || *work == 0 {
            break;
        }
        *work -= 1;
        if annot.get::<Name>(b"Subtype").as_ref().map(|n| n.as_str()) != Some("Link") {
            continue;
        }
        seen += 1;
        let Some(action) = annot.get::<Dict>(b"A") else {
            continue;
        };
        if action.get::<Name>(b"S").as_ref().map(|n| n.as_str()) != Some("URI") {
            continue;
        }
        let Some(uri) = action
            .get::<hayro_syntax::object::String>(b"URI")
            .and_then(|u| address(u.as_bytes()))
        else {
            continue;
        };
        // Each quadrilateral's corners, or the rectangle's.
        let quads: Vec<f32> = annot
            .get::<Array>(b"QuadPoints")
            .map(|q| q.iter::<f32>().take(8 * 64).collect())
            .unwrap_or_default();
        let mut shapes: Vec<Vec<(f32, f32)>> = quads
            .chunks_exact(8)
            .map(|q| {
                q.chunks_exact(2)
                    .filter_map(|p| match p {
                        &[x, y] => Some(apply(base, (x, y))),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        if shapes.is_empty() {
            let Some([ax, ay, bx, by]) = annot.get::<[f32; 4]>(b"Rect") else {
                continue;
            };
            shapes.push(vec![apply(base, (ax, ay)), apply(base, (bx, by))]);
        }
        let next = assets.links.len() as u32;
        let at = *assets.known.entry(uri).or_insert_with_key(|uri| {
            assets.links.push(uri.clone());
            next
        });
        for points in shapes {
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for (x, y) in points {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
            out.push(([x0, y0, x1, y1], at + 1));
        }
    }
    out
}

/// A web or mail address as a link target: `http`, `https` and `mailto`
/// only, with spaces, quotes and bytes past ASCII percent-encoded.
fn address(bytes: &[u8]) -> Option<String> {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace())?;
    let text = bytes.get(start..)?;
    let lower: Vec<u8> = text.iter().take(8).map(u8::to_ascii_lowercase).collect();
    let known = [&b"http://"[..], b"https://", b"mailto:"]
        .iter()
        .any(|s| lower.starts_with(s));
    if !known || text.len() > 2048 {
        return None;
    }
    let end = text
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(0, |e| e + 1);
    let mut out = String::with_capacity(end);
    for &b in text.get(..end)? {
        if b <= b' '
            || b >= 0x7F
            || matches!(
                b,
                b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}'
            )
        {
            let _ = write!(out, "%{b:02X}");
        } else {
            out.push(char::from(b));
        }
    }
    Some(out)
}

/// Glyphs whose middle lies in a link get its index. Glyphs are found by
/// bands of the page, so each link looks at those near it.
fn mark(out: &mut PageText, links: &[([f32; 4], u32)]) {
    const BAND: f32 = 8.0;
    if links.is_empty() {
        return;
    }
    let bands = (out.height / BAND).clamp(0.0, 100_000.0) as usize + 1;
    let band = |y: f32| ((y / BAND).max(0.0) as usize).min(bands - 1);
    let mut by_band: Vec<Vec<u32>> = vec![Vec::new(); bands];
    for (i, g) in out.glyphs.iter().enumerate() {
        if let Some(b) = by_band.get_mut(band(g.y - 0.3 * g.size)) {
            b.push(i as u32);
        }
    }
    for ([x0, y0, x1, y1], link) in links {
        for b in by_band.iter().take(band(*y1) + 1).skip(band(*y0)) {
            for &i in b {
                if let Some(g) = out.glyphs.get_mut(i as usize) {
                    let (x, y) = (g.x + g.width / 2.0, g.y - 0.3 * g.size);
                    if *x0 <= x && x <= *x1 && *y0 <= y && y <= *y1 {
                        g.link = *link;
                    }
                }
            }
        }
    }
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

pub(crate) fn cmyk(c: f32, m: f32, y: f32, k: f32) -> [u8; 3] {
    let k = 1.0 - k.clamp(0.0, 1.0);
    [
        gray((1.0 - c.clamp(0.0, 1.0)) * k),
        gray((1.0 - m.clamp(0.0, 1.0)) * k),
        gray((1.0 - y.clamp(0.0, 1.0)) * k),
    ]
}

impl<'a> Reader<'_, 'a> {
    fn run(&mut self, ops: &mut TypedIter, resources: &Resources<'a>, depth: u32) {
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
                Op::ColorSpaceStroke(name) => {
                    self.state.stroke_device = device_space(name.0, resources);
                    self.state.stroke = [0, 0, 0];
                }
                Op::StrokeColorDeviceGray(g) => self.state.stroke = [gray(number(g.0)); 3],
                Op::StrokeColorDeviceRgb(c) => {
                    self.state.stroke = [gray(number(c.0)), gray(number(c.1)), gray(number(c.2))];
                }
                Op::StrokeColorCmyk(c) => {
                    self.state.stroke = cmyk(number(c.0), number(c.1), number(c.2), number(c.3));
                }
                Op::StrokeColor(c) if self.state.stroke_device => {
                    let v: Vec<f32> = c.0.iter().map(|&n| number(n)).collect();
                    self.state.stroke = device_color(&v).unwrap_or(self.state.stroke);
                }
                Op::StrokeColorNamed(c) if self.state.stroke_device => {
                    let v: Vec<f32> = c.0.iter().map(|&n| number(n)).collect();
                    self.state.stroke = device_color(&v).unwrap_or(self.state.stroke);
                }
                Op::LineWidth(w) => self.state.line_width = number(w.0).abs(),
                Op::DashPattern(d) => {
                    self.state.dashed =
                        d.0.iter::<hayro_syntax::object::Number>()
                            .any(|n| number(n) > 0.0);
                }
                Op::MoveTo(p) => {
                    let at = apply(self.state.ctm, (number(p.0), number(p.1)));
                    self.path.start = at;
                    self.path.current = at;
                    self.reach(&[at]);
                }
                Op::LineTo(p) => {
                    let at = apply(self.state.ctm, (number(p.0), number(p.1)));
                    self.segment(at);
                }
                Op::CubicTo(c) => {
                    self.curve(&[c.0, c.1, c.2, c.3, c.4, c.5].map(number));
                }
                Op::CubicStartTo(c) => self.curve(&[c.0, c.1, c.2, c.3].map(number)),
                Op::CubicEndTo(c) => self.curve(&[c.0, c.1, c.2, c.3].map(number)),
                Op::ClipNonZero(_) | Op::ClipEvenOdd(_) => self.path.clip = true,
                Op::ClosePath(_) => self.segment(self.path.start),
                Op::RectPath(r) => self.rect([r.0, r.1, r.2, r.3].map(number)),
                Op::StrokePath(_) => self.paint(true, false),
                Op::CloseAndStrokePath(_) => {
                    self.segment(self.path.start);
                    self.paint(true, false);
                }
                Op::FillPathNonZero(_)
                | Op::FillPathNonZeroCompatibility(_)
                | Op::FillPathEvenOdd(_) => {
                    self.paint(false, true);
                }
                Op::FillAndStrokeNonZero(_) | Op::FillAndStrokeEvenOdd(_) => self.paint(true, true),
                Op::CloseFillAndStrokeNonZero(_) | Op::CloseFillAndStrokeEvenOdd(_) => {
                    self.segment(self.path.start);
                    self.paint(true, true);
                }
                Op::EndPath(_) => {
                    let path = std::mem::take(&mut self.path);
                    self.clip(&path);
                }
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
        self.state.color = device_color(&v).unwrap_or(self.state.color);
    }

    /// A curve's points, the last its end, in user space.
    fn curve(&mut self, xy: &[f32]) {
        let points: Vec<(f32, f32)> = xy
            .chunks_exact(2)
            .filter_map(|p| Some(apply(self.state.ctm, (*p.first()?, *p.get(1)?))))
            .collect();
        self.reach(&points);
        if let Some(&end) = points.last() {
            self.path.current = end;
        }
    }

    /// Widen the path's bounds to take `points`.
    fn reach(&mut self, points: &[(f32, f32)]) {
        for &(x, y) in points {
            let e = self.path.extent.get_or_insert([x, y, x, y]);
            *e = [e[0].min(x), e[1].min(y), e[2].max(x), e[3].max(y)];
        }
    }

    /// A path ending as the clipping path: the clip narrows to its bounds.
    fn clip(&mut self, path: &Path) {
        if let (true, Some(e)) = (path.clip, path.extent) {
            let c = &mut self.state.clip;
            *c = [
                c[0].max(e[0]),
                c[1].max(e[1]),
                c[2].min(e[2]),
                c[3].min(e[3]),
            ];
        }
    }

    fn segment(&mut self, to: (f32, f32)) {
        self.reach(&[to]);
        let (x, y) = self.path.current;
        if self.path.segments.len() < MAX_RULES {
            self.path.segments.push([x, y, to.0, to.1]);
        }
        self.path.current = to;
    }

    /// `re`: its edges, and the box itself when it stays upright.
    fn rect(&mut self, [x, y, w, h]: [f32; 4]) {
        let m = self.state.ctm;
        let corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|p| apply(m, p));
        let [a, b, c, d] = corners;
        self.path.start = a;
        self.path.current = a;
        for p in [b, c, d, a] {
            self.segment(p);
        }
        let upright =
            (m[1].abs() < 1e-3 && m[2].abs() < 1e-3) || (m[0].abs() < 1e-3 && m[3].abs() < 1e-3);
        if upright && self.path.boxes.len() < MAX_RULES {
            self.path
                .boxes
                .push([a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)]);
        }
    }

    /// Paint the path: upright stroked segments become rules; filled boxes
    /// become rules when thin, shading otherwise, with their edges as rules
    /// of no width, which bound cells drawn by shading alone.
    fn paint(&mut self, stroke: bool, fill: bool) {
        let path = std::mem::take(&mut self.path);
        self.clip(&path);
        let out = &mut self.out;
        let kept = out.rules.len() + out.fills.len();
        let full = |out: &PageText| out.rules.len() >= MAX_RULES;
        if stroke {
            let [a, b, c, d, ..] = self.state.ctm;
            let width = self.state.line_width.max(0.1) * (a * d - b * c).abs().sqrt();
            for [x0, y0, x1, y1] in path.segments.iter().copied() {
                if full(out) {
                    break;
                }
                if let Some(rule) = upright(x0, y0, x1, y1, width, self.state.stroke) {
                    out.rules.push(Rule {
                        dashed: self.state.dashed,
                        ..rule
                    });
                }
            }
        }
        if fill && self.state.color != [255, 255, 255] {
            let color = self.state.color;
            for [x0, y0, x1, y1] in path.boxes {
                if full(out) {
                    break;
                }
                let (w, h) = (x1 - x0, y1 - y0);
                if w.min(h) <= THIN {
                    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
                    let rule = if w >= h {
                        upright(x0, cy, x1, cy, h.max(0.1), color)
                    } else {
                        upright(cx, y0, cx, y1, w.max(0.1), color)
                    };
                    out.rules.extend(rule);
                } else if w * h < 0.5 * out.width * out.height {
                    // Shading in a colour read from a device space; a box in
                    // another (a spot colour, a pattern) still bounds a cell.
                    if self.state.device {
                        out.fills.push(Fill {
                            x0,
                            y0,
                            x1,
                            y1,
                            color,
                        });
                    }
                    for (sx0, sy0, sx1, sy1) in [
                        (x0, y0, x1, y0),
                        (x0, y1, x1, y1),
                        (x0, y0, x0, y1),
                        (x1, y0, x1, y1),
                    ] {
                        out.rules.extend(upright(sx0, sy0, sx1, sy1, 0.0, color));
                    }
                }
            }
        }
        // What a page keeps counts against the work, as its characters do.
        let added = out.rules.len() + out.fills.len() - kept;
        *self.work = self.work.saturating_sub(added);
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
                    link: 0,
                });
            }
        }
    }

    /// A form is read in place; an image is only checked for covering the page.
    fn x_object(&mut self, name: &Name, resources: &Resources<'a>, depth: u32) {
        let Some(stream) = resources.get_x_object(name) else {
            return;
        };
        let dict = stream.dict();
        match dict.get::<Name>(b"Subtype").as_ref().map(|n| n.as_str()) {
            Some("Form") if depth < MAX_DEPTH => self.form(&stream, resources, depth),
            Some("Image") => self.picture(&stream),
            _ => {}
        }
    }

    /// An image drawn: the unit square, as the CTM maps it onto the page,
    /// cut to the clipping path's bounds and the page.
    fn picture(&mut self, stream: &Stream<'a>) {
        let m = self.state.ctm;
        // The image's top-left and bottom-right corners (8.9.5).
        let (ax, ay) = apply(m, (0.0, 1.0));
        let (bx, by) = apply(m, (1.0, 0.0));
        let (x0, y0, x1, y1) = (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by));
        let c = self.state.clip;
        let shown = [x0.max(c[0]), y0.max(c[1]), x1.min(c[2]), y1.min(c[3])];
        let [sx0, sy0, sx1, sy1] = shown;
        // Specks and spacers aren't pictures; past the cap, a page draws a
        // pattern, not pictures.
        if !(sx1 - sx0 >= 2.0 && sy1 - sy0 >= 2.0) || self.out.pictures.len() >= MAX_PICTURES {
            return;
        }
        // Turned pictures would show unturned.
        if m[1].abs() + m[2].abs() > 0.01 * (m[0].abs() + m[3].abs()) {
            self.out.skewed += 1;
            return;
        }
        if (sx1 - sx0) * (sy1 - sy0) > 0.5 * self.out.width * self.out.height {
            self.out.covered = true;
        }
        let (w, h) = ((x1 - x0).max(1e-3), (y1 - y0).max(1e-3));
        let cut = [
            (sx0 - x0) / w,
            (sy0 - y0) / h,
            (x1 - sx1) / w,
            (y1 - sy1) / h,
        ];
        let flip = (bx < ax, by < ay);
        let [l, t, r, b] = cut;
        let (l, r) = if flip.0 { (r, l) } else { (l, r) };
        let (t, b) = if flip.1 { (b, t) } else { (t, b) };
        let image = self.assets.images.index(stream);
        self.out.pictures.push(Picture {
            x0: sx0,
            y0: sy0,
            x1: sx1,
            y1: sy1,
            image,
            view: View {
                crop: [l, t, r, b],
                flip,
            },
        });
    }

    fn form(&mut self, stream: &Stream<'a>, resources: &Resources<'a>, depth: u32) {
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

/// A colour from device components, told by their count.
fn device_color(v: &[f32]) -> Option<[u8; 3]> {
    match *v {
        [g] => Some([gray(g); 3]),
        [r, g, b] => Some([gray(r), gray(g), gray(b)]),
        [c, m, y, k] => Some(cmyk(c, m, y, k)),
        _ => None,
    }
}

/// The segment as a rule, when it is horizontal or vertical and not a dot.
fn upright(x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: [u8; 3]) -> Option<Rule> {
    let (dx, dy) = ((x1 - x0).abs(), (y1 - y0).abs());
    let rule = |horizontal, at, a: f32, b: f32| Rule {
        horizontal,
        at,
        from: a.min(b),
        to: a.max(b),
        width,
        color,
        dashed: false,
    };
    if dy < 0.5 && dx >= 1.0 {
        Some(rule(true, (y0 + y1) / 2.0, x0, x1))
    } else if dx < 0.5 && dy >= 1.0 {
        Some(rule(false, (x0 + x1) / 2.0, y0, y1))
    } else {
        None
    }
}
