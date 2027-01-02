//! A page's content without what lies under the areas (ISO 32000-1, 8 and
//! 9): glyphs under an area leave their strings, the rest of a line kept
//! in place; drawings mostly under one go; forms drawn under one are
//! rewritten as copies. Content that can't be cut exactly, pictures under
//! an area, text whose glyphs can't be measured, patterns, forms nested
//! too deep, asks for the page to become a picture instead.

use super::font::{Metrics, Writing};
use super::lex::{Op, Operand, Ops};
use hayro_syntax::object::{Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::Resources;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

pub(super) type Matrix = [f32; 6];
pub(super) const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// An area in the page's default user space: left, bottom, right, top.
pub(super) type Area = [f32; 4];

/// `m` then `n`: PDF's `m × n`.
pub(super) fn concat(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

pub(super) fn apply(m: Matrix, (x, y): (f32, f32)) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn invert(m: Matrix) -> Option<Matrix> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let [a, b, c, d, e, f] = m;
    Some([
        d / det,
        -b / det,
        -c / det,
        a / det,
        (c * f - d * e) / det,
        (b * e - a * f) / det,
    ])
}

/// Whether convex polygon `points` and `area` overlap (separating axes).
fn meets(points: &[(f32, f32)], area: &Area) -> bool {
    let [x0, y0, x1, y1] = *area;
    let (mut lo, mut hi) = (
        (f32::INFINITY, f32::INFINITY),
        (f32::NEG_INFINITY, f32::NEG_INFINITY),
    );
    for &(x, y) in points {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    if hi.0 < x0 || lo.0 > x1 || hi.1 < y0 || lo.1 > y1 {
        return false;
    }
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    for (i, &(ax, ay)) in points.iter().enumerate() {
        let (bx, by) = points
            .get((i + 1) % points.len())
            .copied()
            .unwrap_or((ax, ay));
        let normal = (ay - by, bx - ax);
        if normal == (0.0, 0.0) {
            continue;
        }
        let project = |p: &(f32, f32)| p.0 * normal.0 + p.1 * normal.1;
        let range = |ps: &mut dyn Iterator<Item = f32>| {
            ps.fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), v| {
                (l.min(v), h.max(v))
            })
        };
        let (pl, ph) = range(&mut points.iter().map(project));
        let (cl, ch) = range(&mut corners.iter().map(project));
        if ph < cl || pl > ch {
            return false;
        }
    }
    true
}

/// How much of box `b` the areas cover together, counting overlaps once:
/// slab by slab across x, merging what covers each along y.
fn covered(b: [f32; 4], areas: &[Area]) -> f32 {
    let parts: Vec<Area> = areas
        .iter()
        .map(|a| {
            [
                a[0].max(b[0]),
                a[1].max(b[1]),
                a[2].min(b[2]),
                a[3].min(b[3]),
            ]
        })
        .filter(|a| a[0] < a[2] && a[1] < a[3])
        .collect();
    let mut xs: Vec<f32> = parts.iter().flat_map(|a| [a[0], a[2]]).collect();
    xs.sort_unstable_by(f32::total_cmp);
    xs.dedup();
    let mut spans: Vec<(f32, f32)> = Vec::with_capacity(parts.len());
    let mut total = 0.0;
    for x in xs.windows(2) {
        let &[x0, x1] = x else {
            continue;
        };
        spans.clear();
        spans.extend(
            parts
                .iter()
                .filter(|a| a[0] <= x0 && x1 <= a[2])
                .map(|a| (a[1], a[3])),
        );
        spans.sort_unstable_by(|p, q| p.0.total_cmp(&q.0));
        let (mut length, mut reach) = (0.0, f32::NEG_INFINITY);
        for &(y0, y1) in &spans {
            let from = y0.max(reach);
            if y1 > from {
                length += y1 - from;
            }
            reach = reach.max(y1);
        }
        total += (x1 - x0) * length;
    }
    total
}

/// A unit square, or any rectangle, as `m` draws it.
fn quad(m: Matrix, [x0, y0, x1, y1]: [f32; 4]) -> [(f32, f32); 4] {
    [
        apply(m, (x0, y0)),
        apply(m, (x1, y0)),
        apply(m, (x1, y1)),
        apply(m, (x0, y1)),
    ]
}

/// A form rewritten for one place it's drawn: its source, new content,
/// and the forms its new content draws, by name and index in
/// [`Redactor::forms`].
#[derive(Debug)]
pub(super) struct Derived {
    pub(super) source: ObjectIdentifier,
    pub(super) data: Vec<u8>,
    pub(super) x_objects: Vec<(Vec<u8>, usize)>,
    /// Names whose every `Do` now draws a rewritten copy: left out of its
    /// resources, so the original isn't carried along.
    pub(super) dropped: Vec<Vec<u8>>,
}

/// A content stream rewritten.
#[derive(Debug)]
pub(super) struct Rewrite {
    pub(super) data: Vec<u8>,
    pub(super) x_objects: Vec<(Vec<u8>, usize)>,
    /// As [`Derived::dropped`].
    pub(super) dropped: Vec<Vec<u8>>,
}

/// The page can't be cut exactly: it becomes a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Flatten;

/// Forms inside forms, at most.
const MAX_DEPTH: u32 = 8;
/// Saved graphics states, at most.
const MAX_SAVED: usize = 1024;
/// Operations a page may take, forms included, before it's flattened.
const MAX_WORK: usize = 16_000_000;
/// The share of a drawing's box under the areas from which it goes.
const MOSTLY: f32 = 0.5;
/// Segments from which drawings that meet an area, and aren't mostly
/// under it, can't be kept, counted over a stream: text turned to
/// outlines, signatures and charts are such paths, often drawn stroke by
/// stroke, and the part under the area would stay.
const DETAILED: usize = 32;

#[derive(Debug, Clone)]
struct State {
    ctm: Matrix,
    font: Option<Rc<Metrics>>,
    size: f32,
    char_spacing: f32,
    word_spacing: f32,
    scale: f32,
    leading: f32,
    rise: f32,
    line_width: f32,
    fill_pattern: bool,
    stroke_pattern: bool,
}

impl State {
    fn new(ctm: Matrix) -> Self {
        Self {
            ctm,
            font: None,
            size: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            line_width: 1.0,
            fill_pattern: false,
            stroke_pattern: false,
        }
    }
}

/// A path under construction.
#[derive(Default)]
struct Path {
    /// Its box in default user space; none before its first point.
    bounds: Option<[f32; 4]>,
    /// Where its construction operators are, and how many segments it has.
    spans: Vec<Range<usize>>,
    segments: usize,
    clip: bool,
}

/// One element of a rewritten `TJ` array.
enum Piece {
    Codes(Vec<u8>),
    Shift(f32),
}

pub(super) struct Redactor<'a> {
    areas: &'a [Area],
    /// Reads for text alone, as a redacted page is checked: drawings and
    /// pictures under the areas (the boxes, a page's picture) stay.
    text_only: bool,
    /// Fonts read, by where their dictionary lies: a direct one shares
    /// the id of the object holding it.
    fonts: HashMap<(usize, usize), Rc<Metrics>>,
    pub(super) forms: Vec<Derived>,
    /// What forms without resources draw, by form and resources.
    inherited: HashMap<(ObjectIdentifier, usize, usize), Vec<Vec<u8>>>,
    work: usize,
    /// Forms that show no text and draw nothing else, by form and, for
    /// one without resources, the colour spaces its inline images name.
    quiet: HashMap<(ObjectIdentifier, usize), bool>,
    /// Forms decoded, by stream, and their bytes in all, within
    /// [`CONTENT_BYTES`].
    streams: HashMap<ObjectIdentifier, Rc<Vec<u8>>>,
    held: usize,
    /// Bytes of forms read so far, each time drawn, within [`READ_BYTES`].
    read: usize,
    /// Bytes of the copies of forms written so far, within
    /// [`CONTENT_BYTES`].
    copied: usize,
}

/// One content stream being read, and its rewrite so far.
struct Run<'d> {
    data: &'d [u8],
    out: Vec<u8>,
    /// Bytes of `data` copied to `out` so far.
    copied: usize,
    /// Something under an area left.
    cut: bool,
    x_objects: Vec<(Vec<u8>, usize)>,
    /// XObject names drawn as they are, and those drawn as copies.
    drawn: HashSet<Vec<u8>>,
    replaced: HashSet<Vec<u8>>,
}

impl Run<'_> {
    /// Copy up to `at`, then write `with` in place of `at..end`. Places
    /// come in order; one before what's been written can't be cut.
    fn replace(&mut self, at: usize, end: usize, with: &[u8]) -> Result<(), Flatten> {
        let before = self.data.get(self.copied..at).ok_or(Flatten)?;
        self.out.extend_from_slice(before);
        // What's written can't run into the token before it.
        let joins = |c: Option<&u8>| c.is_some_and(|&c| super::lex::is_regular(c));
        if joins(self.out.last()) && joins(with.first()) {
            self.out.push(b' ');
        }
        self.out.extend_from_slice(with);
        self.copied = end;
        Ok(())
    }
}

impl<'a> Redactor<'a> {
    pub(super) fn new(areas: &'a [Area]) -> Self {
        Self {
            areas,
            text_only: false,
            fonts: HashMap::new(),
            forms: Vec::new(),
            work: MAX_WORK,
            inherited: HashMap::new(),
            quiet: HashMap::new(),
            streams: HashMap::new(),
            held: 0,
            read: 0,
            copied: 0,
        }
    }

    /// A reader for text alone: see [`Redactor::text_only`].
    pub(super) fn checking(areas: &'a [Area]) -> Self {
        Self {
            text_only: true,
            ..Self::new(areas)
        }
    }

    /// The names `stream`, without resources of its own, draws from
    /// `resources`, into `drawn`; read once for each form and resources.
    /// When it can't be read, every name counts.
    fn inherited(
        &mut self,
        stream: &Stream<'_>,
        resources: &Resources<'_>,
        depth: u32,
        drawn: &mut HashSet<Vec<u8>>,
    ) -> Result<(), Flatten> {
        let x = resources.x_objects.data();
        let key = (stream.obj_id(), x.as_ptr() as usize, x.len());
        if !self.inherited.contains_key(&key) {
            let (mut names, mut seen) = (Vec::new(), Vec::new());
            // What it draws isn't known: every name may be.
            let read = inherited(
                stream,
                resources,
                depth,
                &mut names,
                &mut seen,
                &mut self.work,
            );
            if read.is_err() {
                names = resources.x_objects.keys().map(|k| k.to_vec()).collect();
            }
            self.inherited.insert(key, names);
        }
        for name in self.inherited.get(&key).into_iter().flatten() {
            if !drawn.contains(name) {
                drawn.insert(name.clone());
            }
        }
        Ok(())
    }

    /// The names drawn by Type 3 glyphs, tiling patterns and soft-mask
    /// groups in `resources` that use its names, into `drawn`.
    fn glyphs_and_masks(
        &mut self,
        resources: &Resources<'_>,
        depth: u32,
        drawn: &mut HashSet<Vec<u8>>,
    ) -> Result<(), Flatten> {
        let mut streams: Vec<Stream<'_>> = Vec::new();
        for font in fonts(resources) {
            if font.get::<Dict<'_>>(b"Resources").is_some() {
                continue;
            }
            if let Some(procs) = font.get::<Dict<'_>>(b"CharProcs") {
                streams.extend(
                    procs
                        .keys()
                        .filter_map(|g| procs.get::<Stream<'_>>(g.as_ref())),
                );
            }
        }
        // Tiling patterns, whose cells draw by the caller's names too.
        for key in resources.patterns.keys() {
            let cell = resources.patterns.get::<Stream<'_>>(key.as_ref());
            streams.extend(cell.filter(|c| c.dict().get::<Dict<'_>>(b"Resources").is_none()));
        }
        for key in resources.ext_g_states.keys() {
            let group = resources
                .ext_g_states
                .get::<Dict<'_>>(key.as_ref())
                .and_then(|gs| gs.get::<Dict<'_>>(b"SMask"))
                .and_then(|mask| mask.get::<Stream<'_>>(b"G"));
            streams.extend(group.filter(|g| g.dict().get::<Dict<'_>>(b"Resources").is_none()));
        }
        for stream in streams {
            self.inherited(&stream, resources, depth, drawn)?;
        }
        Ok(())
    }

    /// Whether `points` meet an area; points out of range (a matrix
    /// overflowing, which viewers in double precision still place) do.
    fn meets_any(&self, points: &[(f32, f32)]) -> bool {
        let lost = points
            .iter()
            .any(|&(x, y)| !x.is_finite() || !y.is_finite());
        !self.areas.is_empty() && lost || self.areas.iter().any(|a| meets(points, a))
    }

    fn font(&mut self, resources: &Resources<'_>, name: &[u8]) -> Rc<Metrics> {
        let Some(dict) = Name::new(name).and_then(|n| resources.get_font(&n)) else {
            return Rc::new(Metrics::unknown());
        };
        self.metrics(&dict)
    }

    fn metrics(&mut self, dict: &Dict<'_>) -> Rc<Metrics> {
        let data = dict.data();
        self.fonts
            .entry((data.as_ptr() as usize, data.len()))
            .or_insert_with(|| Rc::new(Metrics::read(dict)))
            .clone()
    }

    /// Content stream `data` without what lies under the areas, drawn with
    /// `ctm`: none when nothing does. `top`: a page's own content, closed
    /// so that what follows it starts from the default state.
    pub(super) fn run(
        &mut self,
        data: &[u8],
        resources: &Resources<'_>,
        ctm: Matrix,
        depth: u32,
        top: bool,
    ) -> Result<Option<Rewrite>, Flatten> {
        self.run_from(data, resources, State::new(ctm), depth, top)
    }

    /// As [`Redactor::run`], from `state`: a form starts from the graphics
    /// state, text state included, where it's drawn (8.10.1).
    fn run_from(
        &mut self,
        data: &[u8],
        resources: &Resources<'_>,
        mut state: State,
        depth: u32,
        top: bool,
    ) -> Result<Option<Rewrite>, Flatten> {
        let mut run = Run {
            data,
            out: Vec::new(),
            copied: 0,
            cut: false,
            x_objects: Vec::new(),
            drawn: HashSet::new(),
            replaced: HashSet::new(),
        };
        let mut saved: Vec<State> = Vec::new();
        let (mut in_text, mut strays) = (false, false);
        // Segments of drawings that meet an area and stay.
        let mut partly = 0usize;
        // Text objects (true) and marked-content sequences (optional
        // content among them) open, in the order they were opened.
        let mut open: Vec<bool> = Vec::new();
        let (mut tm, mut tlm) = (IDENTITY, IDENTITY);
        // The text position is unknown since the line started: a font that
        // can't be measured showed text, with the pen running this way.
        let mut lost: Option<Writing> = None;
        // The path being built, kept until it's painted: viewers keep it
        // across other operators.
        let mut path = Path::default();
        let mut names = 0u32;
        let spaces = |name: &[u8]| components(resources, name);
        let mut ops = Ops::with_spaces(data, &spaces);
        for op in ops.by_ref() {
            self.work = self.work.checked_sub(1).ok_or(Flatten)?;
            if !op.sure {
                return Err(Flatten);
            }
            match op.name {
                b"q" if saved.len() < MAX_SAVED => saved.push(state.clone()),
                b"q" => return Err(Flatten),
                b"Q" => match saved.pop() {
                    Some(s) => state = s,
                    // Viewers ignore it; written as is, it would undo the
                    // state the output starts from.
                    None => {
                        run.replace(op.span.start, op.span.end, b"")?;
                        strays = true;
                    }
                },
                b"cm" => {
                    if let Some(m) = op.numbers::<6>() {
                        state.ctm = concat(m, state.ctm);
                    }
                }
                b"w" => {
                    if let Some([w]) = op.numbers::<1>() {
                        state.line_width = w;
                    }
                }
                b"scn" | b"SCN" | b"sc" | b"SC" | b"g" | b"G" | b"rg" | b"RG" | b"k" | b"K"
                | b"cs" | b"CS" => {
                    // Only a pattern colour has a name, past `cs`.
                    let pattern = matches!(op.name, b"scn" | b"SCN")
                        && matches!(op.operands.last(), Some(Operand::Name(_)));
                    if op.name.iter().any(u8::is_ascii_uppercase) {
                        state.stroke_pattern = pattern;
                    } else {
                        state.fill_pattern = pattern;
                    }
                }
                b"BT" => {
                    if !in_text {
                        open.push(true);
                    }
                    in_text = true;
                    tm = IDENTITY;
                    tlm = IDENTITY;
                    lost = None;
                }
                b"ET" => {
                    in_text = false;
                    close(&mut open, true);
                }
                b"Tf" => {
                    // Viewers read the last two operands.
                    let last = op.operands.len().saturating_sub(2);
                    if let (Some(Operand::Name(name)), Some(size)) = (
                        op.operands.get(last),
                        op.operands.get(last + 1).and_then(Operand::number),
                    ) {
                        state.font = Some(self.font(resources, name));
                        state.size = size;
                    } else {
                        // Which font and size viewers make of it isn't
                        // known: its text could be anywhere.
                        state.font = Some(Rc::new(Metrics::anywhere()));
                    }
                }
                b"Tc" | b"Tw" | b"Tz" | b"TL" | b"Ts" => {
                    if let Some([v]) = op.numbers::<1>() {
                        match op.name {
                            b"Tc" => state.char_spacing = v,
                            b"Tw" => state.word_spacing = v,
                            b"Tz" => state.scale = v / 100.0,
                            b"TL" => state.leading = v,
                            _ => state.rise = v,
                        }
                    }
                }
                b"Td" | b"TD" => {
                    if let Some([x, y]) = op.numbers::<2>() {
                        if op.name == b"TD" {
                            state.leading = -y;
                        }
                        tlm = concat([1.0, 0.0, 0.0, 1.0, x, y], tlm);
                        tm = tlm;
                        lost = None;
                    }
                }
                b"Tm" => {
                    if let Some(m) = op.numbers::<6>() {
                        tlm = m;
                        tm = m;
                        lost = None;
                    }
                }
                b"T*" => {
                    tlm = concat([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading], tlm);
                    tm = tlm;
                    lost = None;
                }
                // Text is shown inside text objects (9.4): viewers place
                // text shown outside one in ways that differ.
                b"Tj" | b"TJ" | b"'" | b"\"" if !in_text && !self.areas.is_empty() => {
                    return Err(Flatten);
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    // With too few operands, some viewers skip it, others
                    // still move to the next line.
                    let needed = if op.name == b"\"" { 3 } else { 1 };
                    if op.operands.len() < needed && !self.areas.is_empty() {
                        return Err(Flatten);
                    }
                    let mut prefix = Vec::new();
                    if op.name != b"Tj" && op.name != b"TJ" {
                        if op.name == b"\"" {
                            let last = op.operands.len().saturating_sub(3);
                            let spacing = op
                                .operands
                                .get(last)
                                .and_then(Operand::number)
                                .zip(op.operands.get(last + 1).and_then(Operand::number));
                            if let Some((aw, ac)) = spacing {
                                state.word_spacing = aw;
                                state.char_spacing = ac;
                                write_number(&mut prefix, aw);
                                prefix.extend_from_slice(b" Tw ");
                                write_number(&mut prefix, ac);
                                prefix.extend_from_slice(b" Tc ");
                            }
                        }
                        prefix.extend_from_slice(b"T* ");
                        tlm = concat([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading], tlm);
                        tm = tlm;
                        lost = None;
                    }
                    if let Some(new) = self.show(&op, &state, &mut tm, &mut lost)? {
                        prefix.extend_from_slice(&new);
                        prefix.push(b'\n');
                        run.replace(op.span.start, op.span.end, &prefix)?;
                        run.cut = true;
                    }
                }
                // Paths aren't built inside text objects (8.2): some viewers
                // then move the text to the path's current point.
                b"m" | b"l" | b"c" | b"v" | b"y" | b"re" | b"h"
                    if in_text && !self.areas.is_empty() =>
                {
                    return Err(Flatten);
                }
                b"m" | b"l" | b"c" | b"v" | b"y" | b"re" => {
                    // Their last operands, as viewers read them; with too
                    // few, viewers skip them.
                    let numbers: Vec<f32> = match op.name {
                        b"m" | b"l" => op.numbers::<2>().map(Vec::from),
                        b"c" => op.numbers::<6>().map(Vec::from),
                        _ => op.numbers::<4>().map(Vec::from),
                    }
                    .unwrap_or_default();
                    let mut points: Vec<(f32, f32)> = numbers
                        .chunks_exact(2)
                        .filter_map(|p| Some(apply(state.ctm, (*p.first()?, *p.get(1)?))))
                        .collect();
                    if let (b"re", [x, y, w, h]) = (op.name, numbers.as_slice()) {
                        points = quad(state.ctm, [*x, *y, x + w, y + h]).to_vec();
                    }
                    let b = path.bounds.get_or_insert([
                        f32::INFINITY,
                        f32::INFINITY,
                        f32::NEG_INFINITY,
                        f32::NEG_INFINITY,
                    ]);
                    for (x, y) in points {
                        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                    }
                    path.segments += if op.name == b"re" { 4 } else { 1 };
                    path.spans.push(op.span.clone());
                }
                b"W" | b"W*" => path.clip = true,
                b"h" => path.spans.push(op.span.clone()),
                name if is_paint(name) => {
                    let path = std::mem::take(&mut path);
                    if let Some(b) = path.bounds {
                        let drops = self.drops(name, b, &state)?;
                        if drops == Some(false) {
                            partly += path.segments;
                            if partly >= DETAILED {
                                return Err(Flatten);
                            }
                        }
                        if drops == Some(true) {
                            if path.clip {
                                // The clip stays: only the painting goes.
                                run.replace(op.span.start, op.span.end, b"n")?;
                            } else {
                                for span in &path.spans {
                                    run.replace(span.start, span.end, b"")?;
                                }
                                run.replace(op.span.start, op.span.end, b"")?;
                            }
                            run.cut = true;
                        }
                    }
                }
                b"gs" => {
                    if let Some(Operand::Name(name)) = op.operands.last() {
                        self.graphics_state(resources, name, &mut state);
                    }
                }
                // XObjects, inline images and shadings aren't drawn inside
                // text objects (8.2): viewers that draw one there differ on
                // what it shows.
                b"Do" | b"ID" | b"sh" if in_text && !self.areas.is_empty() => {
                    return Err(Flatten);
                }
                b"Do" => {
                    if let Some(Operand::Name(name)) = op.operands.last() {
                        if let Some(new) = self.x_object(
                            name,
                            resources,
                            &state,
                            depth,
                            &mut names,
                            &mut run.drawn,
                        )? {
                            let mut with = b"/".to_vec();
                            with.extend_from_slice(&new.0);
                            with.extend_from_slice(b" Do");
                            run.replace(op.span.start, op.span.end, &with)?;
                            run.x_objects.push(new);
                            run.replaced.insert(decoded(name));
                            run.cut = true;
                        } else {
                            run.drawn.insert(decoded(name));
                        }
                    }
                }
                b"ID" => {
                    // Where its data ends was guessed: what follows may
                    // have been read as part of it.
                    let under =
                        !self.text_only && self.meets_any(&quad(state.ctm, [0.0, 0.0, 1.0, 1.0]));
                    if !op.sure || under {
                        return Err(Flatten);
                    }
                }
                b"BMC" => open.push(false),
                b"EMC" => close(&mut open, false),
                b"BDC" | b"DP" => {
                    if op.name == b"BDC" {
                        open.push(false);
                    }
                    if let Some(new) = without_text(&op, data) {
                        run.replace(op.span.start, op.span.end, &new)?;
                        run.cut = true;
                    }
                }
                _ => {}
            }
        }
        // A path built and never painted would be filled with the boxes.
        let pending = top && (path.bounds.is_some() || !path.spans.is_empty());
        if pending {
            run.cut = true;
        }
        // Content ending inside a string, array or dictionary would take
        // in the boxes drawn after it.
        if top && ops.ends_open() && !self.areas.is_empty() {
            return Err(Flatten);
        }
        // Unbalanced page content is written balanced, so the boxes after
        // it are drawn from the default state.
        if top && (strays || !saved.is_empty() || !open.is_empty()) {
            run.cut = true;
        }
        if !run.cut {
            return Ok(None);
        }
        let Run {
            mut out,
            copied,
            x_objects,
            mut drawn,
            replaced,
            ..
        } = run;
        if !replaced.is_empty() {
            self.glyphs_and_masks(resources, depth, &mut drawn)?;
        }
        // In a set: pages may draw millions of times.
        let mut dropped: Vec<Vec<u8>> = replaced.difference(&drawn).cloned().collect();
        dropped.sort_unstable();
        out.extend_from_slice(data.get(copied..).unwrap_or_default());
        if top {
            let mut whole = b"q\n".to_vec();
            whole.append(&mut out);
            whole.push(b'\n');
            if pending {
                whole.extend_from_slice(b"n\n");
            }
            // Closed innermost first.
            for &text in open.iter().rev() {
                whole.extend_from_slice(if text { b"ET\n" } else { b"EMC\n" });
            }
            whole.extend_from_slice(&b"Q\n".repeat(saved.len() + 1));
            out = whole;
        }
        Ok(Some(Rewrite {
            data: out,
            x_objects,
            dropped,
        }))
    }

    /// A text-showing operation without its glyphs under the areas: none
    /// when it keeps them all.
    fn show(
        &mut self,
        op: &Op<'_>,
        state: &State,
        tm: &mut Matrix,
        lost: &mut Option<Writing>,
    ) -> Result<Option<Vec<u8>>, Flatten> {
        let unknown = Metrics::unknown();
        let font = state.font.as_deref().unwrap_or(&unknown);
        let size = state.size;
        let h = state.scale;
        let place = concat(*tm, state.ctm);
        // The pen ran another way, or either way, from where it was lost:
        // the glyphs could be anywhere.
        if lost.is_some_and(|w| w != font.writing || w == Writing::Unknown)
            && !self.areas.is_empty()
        {
            return Err(Flatten);
        }
        let items: Vec<&Operand<'_>> = match op.operands.last() {
            Some(Operand::Array(items)) if op.name == b"TJ" => items.iter().collect(),
            Some(s @ Operand::Str(_)) if op.name != b"TJ" => vec![s],
            // Operands a lenient viewer may still show: as for a font that
            // can't be measured.
            _ => {
                if self.line_meets(place, font, state) {
                    return Err(Flatten);
                }
                *lost = Some(font.writing);
                return Ok(None);
            }
        };
        // Every code, or none when one can't be read.
        let codes: Option<Vec<Vec<super::font::Code>>> = items
            .iter()
            .map(|item| match item {
                Operand::Str(bytes) => {
                    let mut rest = bytes.as_slice();
                    let mut out = Vec::with_capacity(rest.len());
                    while !rest.is_empty() {
                        let code = font.code(rest)?;
                        out.push(code);
                        rest = rest.get(code.len..)?;
                    }
                    Some(out)
                }
                _ => Some(Vec::new()),
            })
            .collect();
        let Some(codes) = codes.filter(|_| lost.is_none()) else {
            // Where the glyphs fall along the line isn't known: the line as
            // a whole must clear the areas.
            if self.line_meets(place, font, state) {
                return Err(Flatten);
            }
            *lost = Some(font.writing);
            return Ok(None);
        };
        let mut pieces: Vec<Piece> = Vec::new();
        let mut cut = false;
        let shift = |pieces: &mut Vec<Piece>, n: f32| match pieces.last_mut() {
            Some(Piece::Shift(m)) => *m += n,
            _ => pieces.push(Piece::Shift(n)),
        };
        for (item, codes) in items.iter().zip(&codes) {
            match item {
                Operand::Str(bytes) => {
                    let mut at = 0usize;
                    for code in codes {
                        let bytes = bytes.get(at..at + code.len).unwrap_or_default();
                        at += code.len;
                        let spacing =
                            state.char_spacing + if code.space { state.word_spacing } else { 0.0 };
                        let glyph = concat(
                            [size * h, 0.0, 0.0, size, 0.0, state.rise],
                            concat(*tm, state.ctm),
                        );
                        let (left, right) = if code.width.abs() < 0.05 {
                            (-0.3, 0.3)
                        } else {
                            (code.width.min(0.0), code.width.max(0.0))
                        };
                        let (left, right) = (left.min(font.reach.0), right.max(font.reach.1));
                        let under =
                            self.meets_any(&quad(glyph, [left, font.descent, right, font.ascent]));
                        if under {
                            if size == 0.0 {
                                return Err(Flatten);
                            }
                            cut = true;
                            shift(&mut pieces, -(code.width + spacing / size) * 1000.0);
                        } else {
                            match pieces.last_mut() {
                                Some(Piece::Codes(c)) => c.extend_from_slice(bytes),
                                _ => pieces.push(Piece::Codes(bytes.to_vec())),
                            }
                        }
                        let advance = (code.width * size + spacing) * h;
                        *tm = concat([1.0, 0.0, 0.0, 1.0, advance, 0.0], *tm);
                    }
                }
                Operand::Number(n) => {
                    shift(&mut pieces, *n);
                    *tm = concat([1.0, 0.0, 0.0, 1.0, -n / 1000.0 * size * h, 0.0], *tm);
                }
                _ => {}
            }
        }
        if !cut {
            return Ok(None);
        }
        let mut out = b"[".to_vec();
        for piece in &pieces {
            match piece {
                Piece::Codes(bytes) => {
                    out.push(b'<');
                    for b in bytes {
                        for nibble in [b >> 4, b & 15] {
                            out.push(HEX.get(usize::from(nibble)).copied().unwrap_or(b'0'));
                        }
                    }
                    out.push(b'>');
                }
                Piece::Shift(n) => {
                    out.push(b' ');
                    write_number(&mut out, *n);
                    out.push(b' ');
                }
            }
        }
        out.extend_from_slice(b"] TJ");
        Ok(Some(out))
    }

    /// Whether the line text at `place` is on meets an area, wherever along
    /// it the glyphs are.
    fn line_meets(&self, place: Matrix, font: &Metrics, state: &State) -> bool {
        if font.anywhere {
            return !self.areas.is_empty();
        }
        let Some(inverse) = invert(place) else {
            return !self.areas.is_empty();
        };
        if font.writing != Writing::Across {
            // Down a column around the origin, wider than a glyph each
            // side, scaled as glyphs are.
            let reach = 1.5 * state.size.abs() * state.scale.abs().max(1.0);
            let column = self.areas.iter().any(|&[x0, y0, x1, y1]| {
                let xs = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|p| apply(inverse, p).0);
                let (l, h) = xs
                    .iter()
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), &x| {
                        (l.min(x), h.max(x))
                    });
                h >= -reach && l <= reach
            });
            if column || font.writing == Writing::Down {
                return column;
            }
        }
        let (a, b) = (
            state.rise + state.size * font.descent,
            state.rise + state.size * font.ascent,
        );
        let (low, high) = (a.min(b), a.max(b));
        self.areas.iter().any(|&[x0, y0, x1, y1]| {
            let ys = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|p| apply(inverse, p).1);
            let (l, h) = ys
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), &y| {
                    (l.min(y), h.max(y))
                });
            h >= low && l <= high
        })
    }

    /// Whether a drawing with box `b` goes, mostly under the areas, or
    /// stays though it meets them; none when it doesn't meet them.
    /// Patterns, whose cells may hold anything, can't be cut.
    fn drops(&self, paint: &[u8], b: [f32; 4], state: &State) -> Result<Option<bool>, Flatten> {
        if paint == b"n" || self.text_only {
            return Ok(None);
        }
        if !b.iter().all(|v| v.is_finite()) {
            return if self.areas.is_empty() {
                Ok(None)
            } else {
                Err(Flatten)
            };
        }
        let stroke = matches!(paint, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*");
        let fill = paint != b"S" && paint != b"s";
        let grow = if stroke {
            // As far as the line reaches in any direction.
            let [a, b, c, d, ..] = state.ctm;
            let most = (a.abs() + c.abs()).max(b.abs() + d.abs());
            (state.line_width * most / 2.0).max(0.5)
        } else {
            0.5
        };
        let [x0, y0, x1, y1] = [b[0] - grow, b[1] - grow, b[2] + grow, b[3] + grow];
        let under = covered([x0, y0, x1, y1], self.areas);
        if under <= 0.0 {
            return Ok(None);
        }
        if (fill && state.fill_pattern) || (stroke && state.stroke_pattern) {
            return Err(Flatten);
        }
        Ok(Some(under >= MOSTLY * (x1 - x0) * (y1 - y0)))
    }

    /// Applies what `gs` sets that measuring depends on (8.4.5): the font
    /// and size, and the line width.
    fn graphics_state(&mut self, resources: &Resources<'_>, name: &[u8], state: &mut State) {
        let Some(gs) = resources
            .ext_g_states
            .get::<Dict<'_>>(decoded(name).as_slice())
        else {
            return;
        };
        if let Some(w) = gs.get::<f32>(b"LW") {
            state.line_width = w;
        }
        if let Some(font) = gs.get::<hayro_syntax::object::Array<'_>>(b"Font") {
            let mut items = font.flex_iter();
            match (items.next::<Dict<'_>>(), items.next::<f32>()) {
                (Some(dict), Some(size)) => {
                    state.font = Some(self.metrics(&dict));
                    state.size = size;
                }
                // A font that can't be read may draw anywhere, as with
                // `Tf`.
                _ => state.font = Some(Rc::new(Metrics::anywhere())),
            }
        }
    }

    /// For `Do`: the name of a rewritten copy of a form drawn under an
    /// area, with its index in `forms`; none to draw it as it is.
    fn x_object(
        &mut self,
        name: &[u8],
        resources: &Resources<'_>,
        state: &State,
        depth: u32,
        names: &mut u32,
        drawn: &mut HashSet<Vec<u8>>,
    ) -> Result<Option<(Vec<u8>, usize)>, Flatten> {
        let Some(stream) = Name::new(name).and_then(|n| resources.get_x_object(&n)) else {
            return Ok(None);
        };
        let dict = stream.dict();
        // A form without resources of its own draws by its caller's names,
        // which must stay in the caller's resources.
        let form = dict.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Form");
        if form && dict.get::<Dict<'_>>(b"Resources").is_none() {
            self.inherited(&stream, resources, depth, drawn)?;
        }
        match dict.get::<Name<'_>>(b"Subtype").as_deref() {
            Some(b"Image") => {
                if !self.text_only && self.meets_any(&quad(state.ctm, [0.0, 0.0, 1.0, 1.0])) {
                    return Err(Flatten);
                }
                Ok(None)
            }
            Some(b"Form") => {
                // Viewers place one whose matrix doesn't read in ways that
                // differ.
                let m = match dict.get::<[f32; 6]>(b"Matrix") {
                    Some(m) => Some(m),
                    None if dict.contains_key(b"Matrix") => None,
                    None => Some(IDENTITY),
                };
                let Some(m) = m else {
                    return if self.areas.is_empty() {
                        Ok(None)
                    } else {
                        Err(Flatten)
                    };
                };
                let ctm = concat(m, state.ctm);
                if self.areas.is_empty() {
                    return Ok(None);
                }
                let under = match dict.get::<[f32; 4]>(b"BBox") {
                    Some(b) => self.meets_any(&quad(ctm, b)),
                    None => true,
                };
                let inner = State {
                    ctm,
                    ..state.clone()
                };
                if under {
                    if depth >= MAX_DEPTH {
                        return Err(Flatten);
                    }
                    let data = self.decoded(&stream)?.ok_or(Flatten)?;
                    return self.form(&stream, &data, resources, inner, depth, names);
                }
                // Away from the areas, only its text matters, clipped but
                // still extracted: read when it may show any, and kept as
                // it is when it can't be decoded.
                let own = dict.get::<Dict<'_>>(b"Resources").map(Resources::new);
                let scope = match own {
                    Some(_) => 0,
                    None => resources.color_spaces.data().as_ptr() as usize,
                };
                let id = (stream.obj_id(), scope);
                if self.quiet.get(&id) == Some(&true) {
                    return Ok(None);
                }
                let Some(data) = self.decoded(&stream)? else {
                    return Ok(None);
                };
                let names_in = own.as_ref().unwrap_or(resources);
                let spaces = |name: &[u8]| components(names_in, name);
                let quiet = !Ops::with_spaces(&data, &spaces)
                    .any(|op| !op.sure || matches!(op.name, b"Tj" | b"TJ" | b"'" | b"\"" | b"Do"));
                self.quiet.insert(id, quiet);
                if quiet || depth >= MAX_DEPTH {
                    return Ok(None);
                }
                self.form(&stream, &data, resources, inner, depth, names)
            }
            _ => Ok(None),
        }
    }

    /// A form's content, decoded once: none when it can't be.
    fn decoded(&mut self, stream: &Stream<'_>) -> Result<Option<Rc<Vec<u8>>>, Flatten> {
        let id = stream.obj_id();
        if let Some(data) = self.streams.get(&id) {
            return Ok(Some(data.clone()));
        }
        let Ok(data) = strict(stream) else {
            return Ok(None);
        };
        self.held = self.held.saturating_add(data.len());
        if self.held > CONTENT_BYTES {
            return Err(Flatten);
        }
        let data = Rc::new(data.into_owned());
        self.streams.insert(id, data.clone());
        Ok(Some(data))
    }

    /// A form drawn under an area, rewritten: see [`Redactor::x_object`].
    fn form(
        &mut self,
        stream: &Stream<'_>,
        data: &[u8],
        resources: &Resources<'_>,
        state: State,
        depth: u32,
        names: &mut u32,
    ) -> Result<Option<(Vec<u8>, usize)>, Flatten> {
        self.read = self.read.saturating_add(data.len());
        if self.read > READ_BYTES {
            return Err(Flatten);
        }
        let own = stream
            .dict()
            .get::<Dict<'_>>(b"Resources")
            .map(Resources::new);
        let Some(rewrite) = self.run_from(
            data,
            own.as_ref().unwrap_or(resources),
            state,
            depth + 1,
            false,
        )?
        else {
            return Ok(None);
        };
        // Forms it draws are named in its own resources.
        if own.is_none() && !rewrite.x_objects.is_empty() {
            return Err(Flatten);
        }
        self.copied = self.copied.saturating_add(rewrite.data.len());
        if self.copied > CONTENT_BYTES {
            return Err(Flatten);
        }
        self.forms.push(Derived {
            source: stream.obj_id(),
            data: rewrite.data,
            x_objects: rewrite.x_objects,
            dropped: rewrite.dropped,
        });
        let name = loop {
            *names += 1;
            let candidate = format!("DtRedact{names}").into_bytes();
            if !resources.x_objects.contains_key(candidate.as_slice()) {
                break candidate;
            }
        };
        Ok(Some((name, self.forms.len() - 1)))
    }
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// Content inflates to at most this many 32 KB rounds (64 MB) per stream;
/// a larger stream is flattened rather than held in memory.
const CONTENT_LIMIT: usize = 2048;
/// The most content a page or its copies of forms may hold, decoded.
pub(super) const CONTENT_BYTES: usize = CONTENT_LIMIT * 32 * 1024;
/// The most bytes of forms a page may have read, each time one is drawn.
const READ_BYTES: usize = 4 * CONTENT_BYTES;

/// A content stream's data, decoded strictly: hayro recovers what it can
/// of damaged Flate data, and content it drops would be copied as it was
/// stored, under the areas. Image filters don't belong in content.
pub(super) fn strict<'a>(stream: &Stream<'a>) -> Result<std::borrow::Cow<'a, [u8]>, Flatten> {
    use hayro_syntax::Filter;
    let filters = stream.filters();
    if filters.iter().any(|f| {
        matches!(
            f,
            Filter::DctDecode | Filter::JpxDecode | Filter::Jbig2Decode | Filter::CcittFaxDecode
        )
    }) {
        return Err(Flatten);
    }
    // Flate is measured whole, so it must come first; LZW has no such
    // check.
    let later = filters.get(1..).unwrap_or_default();
    if filters.contains(&Filter::LzwDecode) || later.contains(&Filter::FlateDecode) {
        return Err(Flatten);
    }
    if filters.first() == Some(&Filter::FlateDecode)
        && super::lex::inflated_length(&stream.raw_data(), CONTENT_LIMIT).is_none()
    {
        return Err(Flatten);
    }
    // Run-length data must read whole too: a short last run is dropped
    // here and shown by others.
    let limit = CONTENT_BYTES;
    if later.contains(&Filter::RunLengthDecode)
        || (filters.first() == Some(&Filter::RunLengthDecode)
            && run_length(&stream.raw_data()).is_none_or(|n| n > limit))
    {
        return Err(Flatten);
    }
    let data = stream.decoded().map_err(|_| Flatten)?;
    if data.len() > limit {
        return Err(Flatten);
    }
    Ok(data)
}

/// How many bytes run-length data (7.4.5) decodes to, read to its end or
/// its end marker; none when a run is cut short.
fn run_length(data: &[u8]) -> Option<usize> {
    let (mut at, mut out) = (0usize, 0usize);
    while let Some(&n) = data.get(at) {
        let (next, length) = match n {
            128 => return Some(out),
            0..=127 => (at + 2 + usize::from(n), usize::from(n) + 1),
            _ => (at + 2, 257 - usize::from(n)),
        };
        if next > data.len() {
            return None;
        }
        (at, out) = (next, out + length);
    }
    Some(out)
}

/// Close the innermost open text object (`text`) or marked-content
/// sequence; one closed without being open is a stray left as it is.
fn close(open: &mut Vec<bool>, text: bool) {
    if let Some(at) = open.iter().rposition(|&t| t == text) {
        open.remove(at);
    }
}

/// The fonts `resources` names, and those its graphics states set.
pub(super) fn fonts<'a>(resources: &Resources<'a>) -> Vec<Dict<'a>> {
    let mut out: Vec<Dict<'a>> = resources
        .fonts
        .keys()
        .filter_map(|k| resources.fonts.get::<Dict<'a>>(k.as_ref()))
        .collect();
    for key in resources.ext_g_states.keys() {
        let font = resources
            .ext_g_states
            .get::<Dict<'a>>(key.as_ref())
            .and_then(|gs| gs.get::<hayro_syntax::object::Array<'a>>(b"Font"))
            .and_then(|f| f.flex_iter().next::<Dict<'a>>());
        out.extend(font);
    }
    out
}

/// The XObject names that form `stream`, without resources of its own,
/// draws from `resources`, and those its own such forms draw, into `out`.
fn inherited(
    stream: &Stream<'_>,
    resources: &Resources<'_>,
    depth: u32,
    out: &mut Vec<Vec<u8>>,
    seen: &mut Vec<ObjectIdentifier>,
    work: &mut usize,
) -> Result<(), Flatten> {
    if seen.contains(&stream.obj_id()) {
        return Ok(());
    }
    // Past it, what it draws isn't known.
    if depth >= MAX_DEPTH {
        return Err(Flatten);
    }
    seen.push(stream.obj_id());
    let data = strict(stream)?;
    let spaces = |name: &[u8]| components(resources, name);
    for op in Ops::with_spaces(&data, &spaces) {
        *work = work.checked_sub(1).ok_or(Flatten)?;
        // Text after a guessed image end could be taken for its data.
        if !op.sure {
            return Err(Flatten);
        }
        let (b"Do", Some(Operand::Name(name))) = (op.name, op.operands.last()) else {
            continue;
        };
        let name = decoded(name);
        let inner = Name::new(&name).and_then(|n| resources.get_x_object(&n));
        if !out.contains(&name) {
            out.push(name);
        }
        if let Some(inner) = inner.filter(|s| s.dict().get::<Dict<'_>>(b"Resources").is_none()) {
            inherited(&inner, resources, depth + 1, out, seen, work)?;
        }
    }
    Ok(())
}

/// The components of colour space `name` in `resources` (8.6), for an
/// inline image's data length.
pub(super) fn components(resources: &Resources<'_>, name: &[u8]) -> Option<usize> {
    let space = resources
        .color_spaces
        .get::<Object<'_>>(decoded(name).as_slice())?;
    let family = |n: &[u8]| match n {
        b"DeviceGray" | b"CalGray" | b"Indexed" | b"Separation" => Some(1),
        b"DeviceRGB" | b"CalRGB" | b"Lab" => Some(3),
        b"DeviceCMYK" => Some(4),
        _ => None,
    };
    match space {
        Object::Name(n) => family(&n),
        Object::Array(items) => {
            let mut parts = items.flex_iter();
            let kind = parts.next::<Name<'_>>()?;
            match kind.as_ref() {
                b"ICCBased" => {
                    let n = parts.next::<Stream<'_>>()?.dict().get::<u32>(b"N")?;
                    usize::try_from(n).ok().filter(|n| (1..=4).contains(n))
                }
                b"DeviceN" => Some(
                    parts
                        .next::<hayro_syntax::object::Array<'_>>()?
                        .raw_iter()
                        .count(),
                ),
                other => family(other),
            }
        }
        _ => None,
    }
}

/// A name as written in content, with its `#xx` escapes resolved, as
/// resource dictionaries key it.
fn decoded(name: &[u8]) -> Vec<u8> {
    Name::new(name).map_or_else(|| name.to_vec(), |n| n.as_ref().to_vec())
}

fn is_paint(name: &[u8]) -> bool {
    matches!(
        name,
        b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n"
    )
}

/// A marked-content operation without the text it carries for its content
/// (`ActualText`, `Alt`, `E`, 14.9): none when it carries none.
fn without_text(op: &Op<'_>, data: &[u8]) -> Option<Vec<u8>> {
    let last = op.operands.len().saturating_sub(2);
    let (Some(Operand::Name(tag)), Some(Operand::Dict(entries))) =
        (op.operands.get(last), op.operands.get(last + 1))
    else {
        return None;
    };
    // Keys as viewers read them, `#xx` escapes decoded.
    let carries = |key: &[u8]| matches!(decoded(key).as_slice(), b"ActualText" | b"Alt" | b"E");
    if !entries.iter().any(|(key, ..)| carries(key)) {
        return None;
    }
    let mut out = b"/".to_vec();
    out.extend_from_slice(tag);
    out.extend_from_slice(b" <<");
    for (key, _, span) in entries {
        if !carries(key) {
            out.push(b' ');
            out.extend_from_slice(data.get(span.clone()).unwrap_or_default());
        }
    }
    out.extend_from_slice(b" >> ");
    out.extend_from_slice(op.name);
    Some(out)
}

/// `n` as PDF writes numbers: at most four decimals, no exponent.
fn write_number(out: &mut Vec<u8>, n: f32) {
    let n = if n.is_finite() { n } else { 0.0 };
    let mut text = format!("{n:.4}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".into();
    }
    out.extend_from_slice(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::{covered, run_length, write_number};

    #[test]
    fn measures_run_length_data() {
        assert_eq!(run_length(&[0x81, b' ', 0x02, b'a', b'b', b'c']), Some(131));
        assert_eq!(run_length(&[0x00, b'a', 128, 0x05]), Some(1));
        // A literal run of six bytes with two there.
        assert_eq!(run_length(&[0x05, b'a', b'b']), None);
    }

    #[test]
    fn measures_the_union_of_many_areas_quickly() {
        let b = [0.0, 0.0, 100.0, 100.0];
        // Two overlapping halves, and one inside them.
        let areas = [
            [0.0, 0.0, 60.0, 100.0],
            [40.0, 0.0, 100.0, 50.0],
            [10.0, 10.0, 20.0, 20.0],
        ];
        assert_eq!(covered(b, &areas), 6000.0 + 40.0 * 50.0);
        // A search with a thousand hits on a page.
        let hits: Vec<[f32; 4]> = (0..1000)
            .map(|i| {
                let (x, y) = ((i % 40) as f32 * 2.5, (i / 40) as f32 * 4.0);
                [x, y, x + 2.0, y + 3.0]
            })
            .collect();
        let started = std::time::Instant::now();
        assert!((covered(b, &hits) - 6000.0).abs() < 1.0);
        assert!(started.elapsed().as_secs() < 5);
    }

    #[test]
    fn writes_numbers_without_exponents_or_trailing_zeros() {
        let cases: [(f32, &str); 8] = [
            (0.0, "0"),
            (-0.00001, "0"),
            (12.5, "12.5"),
            (-300.0, "-300"),
            (0.0625, "0.0625"),
            (-0.05, "-0.05"),
            (1e9, "1000000000"),
            (f32::NAN, "0"),
        ];
        for (n, text) in cases {
            let mut out = Vec::new();
            write_number(&mut out, n);
            assert_eq!(String::from_utf8(out).unwrap(), text, "{n}");
        }
    }
}
