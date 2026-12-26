//! Filling interactive forms (ISO 32000-1 §12.7): list a document's
//! fields, set their values with new appearances, and optionally lock them
//! by drawing each widget's appearance into its page and removing the form.

use crate::content::{number, Tokens};
use crate::import::{text_string, Entry, Value};
use crate::stamp::{draw_text, Face, Fonts, Shaped, Show, Text};
use crate::{Error, Files, Geometry, Output, PageSpec};
use hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as SrcName, Number, Object, ObjectIdentifier, Stream,
    String as SrcString,
};
use hayro_syntax::Pdf as Source;
use pdf_font::lines::Lines;
use pdf_writer::{Content, Name, Rect, Ref};
use std::collections::HashSet;

/// Deepest field nesting read.
const MAX_DEPTH: usize = 32;
/// Space between a field's border and its text, in form units.
const PADDING: f32 = 2.0;
/// Size of text in fields whose `/DA` asks for automatic size, at most.
const AUTO_SIZE: f32 = 12.0;
/// Line height of multiline text, per unit of font size.
const LEADING: f32 = 1.15;
/// The smallest automatic size of a multi-line field, as text smaller is
/// hard to read.
const MIN_SIZE: f32 = 4.0;

/// What a field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    CheckBox,
    Radio,
    /// A list box or, with [`Field::combo`], a drop-down.
    Choice,
    /// A push button: no value.
    Button,
    /// A digital signature field: filled by signing, not here.
    Signature,
}

impl FieldKind {
    /// Name used across the wasm boundary.
    pub fn code(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::CheckBox => "checkbox",
            Self::Radio => "radio",
            Self::Choice => "choice",
            Self::Button => "button",
            Self::Signature => "signature",
        }
    }
}

/// A widget: where a field shows on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Widget {
    pub page: usize,
    /// `/Rect` in the page's default user space: x0, y0, x1, y1.
    pub rect: [f32; 4],
    /// Where it shows as the page is displayed (turned by `/Rotate`, cut to
    /// the crop box, scaled by `/UserUnit`): x, y, width, height in points
    /// from the top-left, as marks are placed. Zero for a widget the
    /// document hides (Hidden or NoView, §12.5.3), which a page shouldn't show.
    pub view: [f32; 4],
    /// Flagged Hidden or NoView: viewers don't show it.
    pub hidden: bool,
    /// For a check box or radio button, the state it shows when on.
    pub on: Option<String>,
}

/// A form field with a value of its own (a terminal field, §12.7.3.1).
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Fully qualified name: the names from the top field down, joined by `.`.
    pub name: String,
    pub kind: FieldKind,
    /// Current value: text, the chosen option, or the on state ("" when off);
    /// for a signature field, `signed` when it holds a signature, which a
    /// fill breaks, as the file is written anew.
    pub value: String,
    /// Options of a choice field, as shown; on states of a button.
    pub options: Vec<String>,
    pub read_only: bool,
    pub multiline: bool,
    pub combo: bool,
    /// A list box that takes several options: its value has one per line.
    pub multi_select: bool,
    /// Most characters a text field takes; 0 for no limit.
    pub max_len: u32,
    pub widgets: Vec<Widget>,
}

/// A field as read, with the objects filling it changes.
struct Node<'a> {
    field: Field,
    /// The field the value goes on: the node's nearest dictionary with a
    /// name, as an unnamed node with kids is the same field (§12.7.3.2).
    value_id: ObjectIdentifier,
    /// Unnamed dictionaries from the node up to that field that hold a
    /// value of their own, which would show instead of the new one.
    own_values: Vec<ObjectIdentifier>,
    dict: Dict<'a>,
    /// Export values of a choice field's options, by option.
    exports: Vec<String>,
    widgets: Vec<(ObjectIdentifier, Dict<'a>)>,
    /// For buttons, each widget's on state as stored (names needn't be UTF-8),
    /// and the field's value.
    on: Vec<Option<Vec<u8>>>,
    stored: Option<Vec<u8>>,
    /// A password field: its text is stored but never drawn.
    password: bool,
}

/// The form fields of a document, in the order of the form's field tree.
/// Empty for a document without a form.
///
/// Errors: [`Error::NoInput`] and the file's open error.
pub fn form_fields(file: &Files) -> Result<Vec<Field>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let mut fields: Vec<Field> = read(&src).into_iter().map(|n| n.field).collect();
    for widget in fields.iter_mut().flat_map(|f| f.widgets.iter_mut()) {
        if widget.hidden {
            continue;
        }
        if let Some(g) = Geometry::of(&src, PageSpec::from(widget.page)) {
            widget.view = displayed(&g, widget.rect);
        }
    }
    Ok(fields)
}

/// `rect` (user space: x0, y0, x1, y1) as page `g` is displayed: x, y,
/// width, height in points from the top-left.
fn displayed(g: &Geometry, rect: [f32; 4]) -> [f32; 4] {
    let [x0, y0, x1, y1] = rect;
    // A user-space point, in displayed user units from the bottom-left.
    let view = |x: f32, y: f32| match g.rotate {
        90 => (y - g.y0, g.x1 - x),
        180 => (g.x1 - x, g.y1 - y),
        270 => (g.y1 - y, x - g.x0),
        _ => (x - g.x0, y - g.y0),
    };
    let height = if g.rotate % 180 == 0 {
        g.y1 - g.y0
    } else {
        g.x1 - g.x0
    };
    let (a, b) = (view(x0, y0), view(x1, y1));
    let u = g.user_unit;
    [
        a.0.min(b.0) * u,
        (height - a.1.max(b.1)) * u,
        (a.0 - b.0).abs() * u,
        (a.1 - b.1).abs() * u,
    ]
}

/// The bundled font file filling `file` with `values` needs (see
/// [`crate::stamp_font`]), or `None` when Helvetica can show the text:
/// the values, and with `lock` the stored answers locking draws anew.
///
/// Errors: as for [`fill_form`], but for the font.
pub fn fill_font(
    file: &Files,
    values: &[(&str, &str)],
    lock: bool,
) -> Result<Option<&'static str>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let nodes = read(&src);
    let plan = Plan::new(&src, &nodes, values, lock)?;
    Ok(crate::stamp_font(&plan.text(), false))
}

/// What filling changes, and the text it draws.
struct Plan<'n, 'a> {
    changes: Vec<(&'n Node<'a>, &'n str)>,
    /// Text and choice fields to draw, with the text: the new answers, and,
    /// when locking, answers stored without an appearance that holds its
    /// own resources (or whose appearances the form says are stale).
    redraw: Vec<(&'n Node<'a>, &'n str)>,
    /// How many of `redraw` are new answers.
    changed: usize,
}

impl<'n, 'a> Plan<'n, 'a> {
    fn new(
        src: &'a Source,
        nodes: &'n [Node<'a>],
        values: &[(&'n str, &'n str)],
        lock: bool,
    ) -> Result<Self, Error> {
        if nodes.is_empty() {
            return Err(Error::NoForm);
        }
        let mut changes = Vec::with_capacity(values.len());
        for &(name, value) in values {
            // Fields of one name share a value (§12.7.3.2).
            let mut known = false;
            for node in nodes.iter().filter(|n| n.field.name == name) {
                known = true;
                // A read-only field sent back as it is changes nothing.
                if !(node.field.read_only && node.field.value == value) {
                    changes.push((node, value));
                }
            }
            if !known {
                return Err(Error::BadRequest);
            }
        }
        let text_field = |n: &Node<'_>| matches!(n.field.kind, FieldKind::Text | FieldKind::Choice);
        let mut redraw: Vec<_> = changes
            .iter()
            .copied()
            .filter(|(n, _)| text_field(n))
            .collect();
        let changed = redraw.len();
        if lock {
            let need_appearances = acro_form(src)
                .and_then(|f| f.get::<bool>(b"NeedAppearances"))
                .unwrap_or(false);
            for node in nodes {
                // Only widgets that show are drawn, so only their text counts.
                let mut shown = node.widgets.iter().filter(|(_, w)| !hidden(w)).peekable();
                if shown.peek().is_none() {
                    continue;
                }
                let stale =
                    need_appearances || shown.any(|(_, w)| lockable_appearance(w, None).is_none());
                let untouched = !changes.iter().any(|(n, _)| std::ptr::eq(*n, node));
                // An empty answer too: its old appearance may still show one.
                if untouched && stale && text_field(node) {
                    redraw.push((node, node.field.value.as_str()));
                }
            }
        }
        Ok(Self {
            changes,
            redraw,
            changed,
        })
    }

    /// The texts whose widths lay out shaped answers ([`fill_pieces`]):
    /// each answer's paragraphs, as laid out, their words, alone and with
    /// the space after them, and the clusters of words that may break
    /// ([`breakable`]); a single-line answer's comb [`cells`] too; and a
    /// space. Sorted, once each.
    fn pieces(&self) -> Vec<String> {
        // Kept sorted as it grows: a sort would cost more engine code.
        let mut pieces: Vec<String> = Vec::new();
        let mut add = |piece: &str| {
            if let Err(at) = pieces.binary_search_by(|p| p.as_str().cmp(piece)) {
                if !piece.is_empty() {
                    pieces.insert(at, piece.to_owned());
                }
            }
        };
        add(" ");
        for (node, value) in self.redraw.iter().filter(|(n, _)| !n.password) {
            let shown = shown(&node.field, value);
            let paragraphs = if node.field.multiline {
                paragraphs(&shown)
            } else {
                vec![single_line(&shown)]
            };
            if !node.field.multiline && breakable(&shown) {
                cells(&single_line(&shown), true)
                    .into_iter()
                    .for_each(&mut add);
            }
            for paragraph in paragraphs {
                let mut words = paragraph.split(' ').peekable();
                while let Some(word) = words.next() {
                    add(word);
                    // With the space after it, in the word's font, as a line
                    // shapes it.
                    if words.peek().is_some() {
                        add(&format!("{word} "));
                    }
                    if breakable(word) {
                        clusters(word).into_iter().for_each(&mut add);
                    }
                }
                add(&paragraph);
            }
        }
        pieces
    }

    /// The text drawn, as the fonts see it: tabs are drawn as spaces, and
    /// password fields draw none.
    fn text(&self) -> String {
        self.redraw
            .iter()
            .filter(|(n, _)| !n.password)
            .flat_map(|(n, v)| shown(&n.field, v).chars().collect::<Vec<_>>())
            .map(|c| if c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect()
    }
}

/// Shaped answers for [`fill_form_shaped`]: the texts [`fill_pieces`]
/// lists, shaped, and the lines [`fill_lines`] lists, shaped, with the
/// fonts they were shaped with (`None` when it lists none).
pub struct ShapedAnswers<'a> {
    pub pieces: &'a [u8],
    pub lines: Option<Shaped<'a>>,
}

/// For answers in scripts that need shaping ([`crate::needs_shaping`]): the
/// texts the shape engine measures, one line each, for [`fill_lines`]; none
/// when [`fill_form`] can draw the answers itself. Arguments and errors as
/// for [`fill_form`].
pub fn fill_pieces(
    file: &Files,
    values: &[(&str, &str)],
    lock: bool,
) -> Result<Vec<String>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let nodes = read(&src);
    let plan = Plan::new(&src, &nodes, values, lock)?;
    if !pdf_font::scripts::needs_shaping(&plan.text()) {
        return Ok(Vec::new());
    }
    Ok(plan.pieces())
}

/// The lines filling draws, in order, laid out with `pieces` ([`fill_pieces`],
/// shaped): what the shape engine shapes for [`fill_form_shaped`].
/// [`Error::BadRequest`] for `pieces` that don't match.
pub fn fill_lines(
    file: &Files,
    values: &[(&str, &str)],
    lock: bool,
    pieces: &[u8],
) -> Result<Vec<String>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let nodes = read(&src);
    let plan = Plan::new(&src, &nodes, values, lock)?;
    let measure = Measure::of(&plan, pieces)?;
    let defaults = Defaults::of(&src);
    let mut lines = Vec::new();
    for &(node, value) in &plan.redraw {
        let shown = shown(&node.field, value);
        for (_, widget) in &node.widgets {
            let look = Look::of(&src, &node.dict, widget, &defaults);
            lines.extend(
                look.lines(&measure, &node.field, &shown)
                    .into_iter()
                    .map(|l| l.text),
            );
        }
    }
    Ok(lines)
}

/// [`fill_form`] for answers in scripts that need shaping, drawn as
/// `answers` holds them. [`Error::BadRequest`] for `answers` that don't
/// match the values.
pub fn fill_form_shaped(
    file: &Files,
    values: &[(&str, &str)],
    lock: bool,
    answers: &ShapedAnswers<'_>,
) -> Result<Vec<u8>, Error> {
    fill(file, values, lock, None, Some(answers))
}

/// How answers are measured: by the face, or, for shaped answers, by the
/// widths of their shaped paragraphs and words.
enum Measure<'f> {
    Face(&'f Face),
    /// Texts, sorted, with their widths.
    Shaped {
        texts: Vec<String>,
        widths: Vec<f32>,
    },
}

impl Measure<'_> {
    fn of(plan: &Plan<'_, '_>, pieces: &[u8]) -> Result<Measure<'static>, Error> {
        let texts = plan.pieces();
        let shaped = Lines::decode(pieces).ok_or(Error::BadRequest)?;
        if shaped.lines.len() != texts.len() {
            return Err(Error::BadRequest);
        }
        Ok(Measure::Shaped {
            texts,
            widths: shaped.lines.iter().map(|l| l.width).collect(),
        })
    }

    /// Width of `text` at size 1: a paragraph or word as shaped, other text
    /// as its words, each with the space after it, and a word broken as its
    /// clusters.
    fn width(&self, text: &str) -> f32 {
        match self {
            Measure::Face(face) => face.width(text),
            Measure::Shaped { texts, widths, .. } => {
                let get = |t: &str| {
                    let at = texts.binary_search_by(|p| p.as_str().cmp(t)).ok();
                    at.and_then(|i| widths.get(i).copied())
                };
                // A word as listed, or broken: its clusters.
                let word = |w: &str| {
                    get(w).unwrap_or_else(|| {
                        clusters(w).into_iter().map(|c| get(c).unwrap_or(0.0)).sum()
                    })
                };
                get(text).unwrap_or_else(|| {
                    let space = get(" ").unwrap_or(0.0);
                    let mut words = text.split(' ').peekable();
                    let mut width = 0.0;
                    while let Some(w) = words.next() {
                        width += match words.peek() {
                            Some(_) => get(&format!("{w} ")).unwrap_or_else(|| word(w) + space),
                            None => word(w),
                        };
                    }
                    width
                })
            }
        }
    }

    fn shaped(&self) -> bool {
        matches!(self, Measure::Shaped { .. })
    }
}

/// Set form field values, given as fully qualified names with their new
/// values: text, the option as shown, or a button's on state (empty for
/// off). Every field of a name takes its value. Text and choice fields get
/// new appearances. With `lock`, every widget's appearance is drawn into
/// its page and the form is removed, so the answers can't be changed and
/// look the same in every viewer.
///
/// Errors: [`Error::NoInput`], the file's open error, [`Error::NoForm`]
/// for a document without fields, [`Error::BadRequest`] for a name no field
/// has, a value a field can't take, or the font [`fill_font`] names
/// missing, and [`Error::UnsupportedText`] for text the fonts can't show,
/// stored answers that locking draws anew included.
pub fn fill_form(
    file: &Files,
    values: &[(&str, &str)],
    lock: bool,
    font: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    fill(file, values, lock, font, None)
}

fn fill(
    file: &Files,
    values: &[(&str, &str)],
    lock: bool,
    font: Option<&[u8]>,
    answers: Option<&ShapedAnswers<'_>>,
) -> Result<Vec<u8>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let nodes = read(&src);
    let plan = Plan::new(&src, &nodes, values, lock)?;
    let (face, measured) = match answers {
        Some(answers) => {
            let none = Lines::default().encode();
            let lines = answers.lines.unwrap_or(Shaped {
                fonts: &[],
                lines: &none,
            });
            let face = Face::shaped(&lines, false)?;
            (face, Some(Measure::of(&plan, answers.pieces)?))
        }
        None => {
            let text = plan.text();
            if pdf_font::scripts::needs_shaping(&text) {
                return Err(Error::UnsupportedText);
            }
            (Face::for_text(&text, false, font)?, None)
        }
    };
    let measure = measured.unwrap_or(Measure::Face(&face));
    // The next shaped line to draw.
    let mut next = 0;
    let Plan {
        changes,
        redraw,
        changed,
    } = plan;
    let defaults = Defaults::of(&src);

    let mut out = Output::sized_for(file.size(0));
    let fonts = Fonts::new(&mut out, &face);
    // Widget → its new normal appearance and box.
    let mut appearances: Vec<(ObjectIdentifier, Ref, [f32; 6], [f32; 4])> = Vec::new();
    // Object → entries it's written with.
    let mut entries: Vec<(ObjectIdentifier, Vec<Entry>)> = Vec::new();
    // Entries of the form dictionary.
    let mut form_entries: Vec<Entry> = Vec::new();
    // Widget → the state it shows, for buttons.
    let mut states: Vec<(ObjectIdentifier, Vec<u8>)> = Vec::new();
    let mut importer = out.importer(&src);

    for (k, &(node, value)) in redraw.iter().enumerate() {
        let f = &node.field;
        if k < changed {
            if f.read_only {
                return Err(Error::BadRequest);
            }
            if f.max_len > 0 && value.chars().count() > f.max_len as usize {
                return Err(Error::BadRequest);
            }
            // A rich text value (`/RV`) would show instead of the new one.
            let mut set: Vec<Entry> = vec![(b"RV", None)];
            if f.kind == FieldKind::Choice {
                set.extend(choice_entries(&src, node, value)?);
            } else {
                set.push((b"V", Some(Value::Str(encode_text(value)))));
            }
            push(&mut entries, node.value_id, set);
            for &own in &node.own_values {
                push(
                    &mut entries,
                    own,
                    vec![(b"V", None), (b"RV", None), (b"I", None)],
                );
            }
        }
        // A list box's selections show one after another.
        let shown = shown(f, value);
        for (id, widget) in &node.widgets {
            let look = Look::of(&src, &node.dict, widget, &defaults);
            let xobject = importer.output().alloc();
            let lines = look.lines(&measure, f, &shown);
            let bbox = look.write(importer.output(), xobject, &face, &fonts, lines, &mut next)?;
            push(
                &mut entries,
                *id,
                vec![(b"AP", Some(Value::Appearance(xobject)))],
            );
            appearances.push((*id, xobject, look.matrix, bbox));
        }
    }

    for &(node, value) in &changes {
        let f = &node.field;
        match f.kind {
            FieldKind::Text | FieldKind::Choice => {}
            FieldKind::CheckBox | FieldKind::Radio => {
                if f.read_only {
                    return Err(Error::BadRequest);
                }
                // The state as stored, found by the name shown.
                let on = if value.is_empty() || value == "Off" {
                    None
                } else {
                    let at = f
                        .widgets
                        .iter()
                        .position(|w| w.on.as_deref() == Some(value));
                    let raw = at.and_then(|i| node.on.get(i)).cloned().flatten();
                    // Another field of the name may hold the state: this one
                    // is then off (§12.7.3.2).
                    let elsewhere = || {
                        changes.iter().any(|(n, _)| {
                            n.field.name == f.name
                                && n.field
                                    .widgets
                                    .iter()
                                    .any(|w| w.on.as_deref() == Some(value))
                        })
                    };
                    match raw {
                        Some(raw) => Some(raw),
                        None if elsewhere() => None,
                        None => return Err(Error::BadRequest),
                    }
                };
                let v = on.clone().unwrap_or_else(|| b"Off".to_vec());
                push(
                    &mut entries,
                    node.value_id,
                    vec![(b"V", Some(Value::Name(v)))],
                );
                for &own in &node.own_values {
                    push(&mut entries, own, vec![(b"V", None)]);
                }
                for ((id, widget), raw) in node.widgets.iter().zip(&node.on) {
                    let state = match (&on, raw) {
                        (Some(on), Some(raw)) if on == raw => on.clone(),
                        _ => b"Off".to_vec(),
                    };
                    let drawn =
                        state == b"Off" || normal_appearance(widget, Some(&state)).is_some();
                    if !widget.contains_key(b"AP") || !drawn {
                        // Viewers draw it; locking draws a mark below.
                        form_entries.push((b"NeedAppearances", Some(Value::Bool(true))));
                    }
                    push(
                        &mut entries,
                        *id,
                        vec![(b"AS", Some(Value::Name(state.clone())))],
                    );
                    states.push((*id, state));
                }
            }
            FieldKind::Button | FieldKind::Signature => return Err(Error::BadRequest),
        }
    }

    // Catalog entries left out.
    let mut skip: Vec<&'static [u8]> = Vec::new();
    // Unembedded Helvetica (and `/NeedAppearances`) break PDF/A
    // conformance, so the copy mustn't claim it, as for stamps.
    let pdfa = crate::stamp::declares_pdfa(&src);
    let count = src.pages().len();
    let mut specs: Vec<PageSpec> = (0..count).map(PageSpec::from).collect();
    if lock {
        // Buttons shown on with no appearance for it get a mark.
        for node in &nodes {
            if !matches!(node.field.kind, FieldKind::CheckBox | FieldKind::Radio) {
                continue;
            }
            for ((id, widget), raw) in node.widgets.iter().zip(&node.on) {
                // Without `/AS`, the field's value says whether it's on.
                let state = shown_state(&states, *id, widget)
                    .or_else(|| node.stored.clone().filter(|v| Some(v) == raw.as_ref()));
                if let Some(stream) = lockable_appearance(widget, state.as_deref()) {
                    let (matrix, bbox) = frame(stream.dict());
                    let xobject = importer.target(stream.obj_id());
                    appearances.push((*id, xobject, matrix, bbox));
                } else if state.is_some() && state == *raw {
                    let [x0, y0, x1, y1] = rect(widget);
                    let xobject = importer.output().alloc();
                    let radio = node.field.kind == FieldKind::Radio;
                    let bbox = write_mark(importer.output(), xobject, x1 - x0, y1 - y0, radio);
                    appearances.push((*id, xobject, IDENTITY, bbox));
                }
            }
        }
        let mut widgets = Vec::new();
        let mut kept: Vec<ObjectIdentifier> = Vec::new();
        for (spec, page) in specs.iter_mut().zip(src.pages().iter()) {
            let mut drawn: Vec<(Ref, [f32; 6])> = Vec::new();
            for annot in page
                .raw()
                .get::<Array<'_>>(b"Annots")
                .iter()
                .flat_map(Array::raw_iter)
            {
                let MaybeRef::Ref(r) = annot else { continue };
                let id = ObjectIdentifier::from(r);
                let Some(widget) = src.xref().get::<Dict<'_>>(id) else {
                    continue;
                };
                if widget.get::<SrcName<'_>>(b"Subtype").as_deref() != Some(b"Widget") {
                    continue;
                }
                if hidden(&widget) || screen_only_button(&src, &widget) {
                    widgets.push(id);
                    continue;
                }
                let at = rect(&widget);
                match appearances.iter().find(|a| a.0 == id) {
                    Some(&(_, xobject, matrix, bbox)) => {
                        drawn.push((xobject, place(matrix, bbox, at)));
                        widgets.push(id);
                    }
                    None => {
                        let state = shown_state(&states, id, &widget);
                        if let Some(stream) = lockable_appearance(&widget, state.as_deref()) {
                            let (matrix, bbox) = frame(stream.dict());
                            let xobject = importer.target(stream.obj_id());
                            drawn.push((xobject, place(matrix, bbox, at)));
                            widgets.push(id);
                        } else if normal_appearance(&widget, state.as_deref()).is_none() {
                            // Nothing shows: an empty field, a button off.
                            widgets.push(id);
                        } else {
                            // It stays an annotation, with what's left of the
                            // form, as it can't be drawn without its `/DR`
                            // (a signature, a button).
                            kept.push(root(&src, id));
                        }
                    }
                }
            }
            if drawn.is_empty() {
                continue;
            }
            let Some(g) = Geometry::of(&src, *spec) else {
                continue;
            };
            let mut content = Content::new();
            for (i, (_, m)) in drawn.iter().enumerate() {
                content.save_state();
                content.transform(*m);
                content.x_object(Name(format!("W{i}").as_bytes()));
                content.restore_state();
            }
            let content = content.finish();
            let overlay = importer.output().alloc();
            let mut form = importer.output().writer().form_xobject(overlay, &content);
            form.bbox(Rect::new(g.x0, g.y0, g.x1, g.y1));
            let mut resources = form.resources();
            let mut x_objects = resources.x_objects();
            for (i, (xobject, _)) in drawn.iter().enumerate() {
                x_objects.pair(Name(format!("W{i}").as_bytes()), *xobject);
            }
            drop(x_objects);
            drop(resources);
            drop(form);
            spec.overlay = Some(overlay);
        }
        importer.leave_out(widgets);
        if kept.is_empty() {
            skip.push(b"AcroForm");
        } else {
            // What's left of the form: the fields of widgets kept, and the
            // resources their appearances use (`/DR`).
            kept.sort_unstable();
            kept.dedup();
            let fields = kept.into_iter().map(|id| importer.target(id)).collect();
            form_entries.push((b"Fields", Some(Value::Refs(fields))));
            form_entries.push((b"NeedAppearances", None));
            form_entries.push((b"XFA", None));
        }
        skip.push(b"NeedsRendering");
    } else if acro_form(&src).is_some_and(|f| f.contains_key(b"XFA")) {
        // An XFA form would show instead of the fields just filled, and
        // `/NeedsRendering` asks for one.
        form_entries.push((b"XFA", None));
        skip.push(b"NeedsRendering");
    }
    // A later entry for a key replaces an earlier one.
    let mut unique: Vec<Entry> = Vec::with_capacity(form_entries.len());
    for entry in form_entries {
        match unique.iter_mut().find(|(key, _)| *key == entry.0) {
            Some(old) => *old = entry,
            None => unique.push(entry),
        }
    }
    let form_entries = unique;
    if !form_entries.is_empty() && !skip.contains(&&b"AcroForm"[..]) {
        // The form is an object of its own, or written with the catalog.
        let root = src.xref().get::<Dict<'_>>(src.xref().root_id());
        match root.and_then(|r| r.get_ref(b"AcroForm")) {
            Some(r) => push(&mut entries, r.into(), form_entries),
            None => importer.set_form_entries(form_entries),
        }
    }
    if pdfa {
        skip.extend([&b"Metadata"[..], b"OutputIntents"]);
    }
    importer.skip_catalog_entries(&skip);
    // Locked, they still matter to widgets kept as annotations (`/AS`).
    for (id, set) in entries {
        importer.set_entries(id, set);
    }
    if let Face::Shaped { lines, .. } = &face {
        if lines.lines.len() != next {
            return Err(Error::BadRequest);
        }
    }
    fonts.write(importer.output(), &face)?;
    importer.catalog();
    importer.pages(&specs);
    importer.finish();
    Ok(out.finish())
}

/// The state a button widget shows: as set here, or as stored.
fn shown_state(
    states: &[(ObjectIdentifier, Vec<u8>)],
    id: ObjectIdentifier,
    widget: &Dict<'_>,
) -> Option<Vec<u8>> {
    states
        .iter()
        .find(|s| s.0 == id)
        .map(|s| s.1.clone())
        .or_else(|| {
            widget
                .get::<SrcName<'_>>(b"AS")
                .map(|s| s.as_ref().to_vec())
        })
}

/// Write a check mark (or, for a radio button, a dot) filling a `w` × `h`
/// box as form XObject `id`, for a button stored without an appearance.
fn write_mark(out: &mut Output, id: Ref, w: f32, h: f32, radio: bool) -> [f32; 4] {
    let (w, h) = (w.max(0.0), h.max(0.0));
    let side = w.min(h);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut content = Content::new();
    content.set_fill_gray(0.0);
    if radio {
        // A circle of four Bézier arcs (§8.5.2.2), radius a quarter side.
        let r = side / 4.0;
        let k = r * 0.552_284_8;
        content.move_to(cx + r, cy);
        content.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
        content.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
        content.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
        content.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
        content.fill_nonzero();
    } else {
        let s = side * 0.8;
        let (x, y) = (cx - s / 2.0, cy - s / 2.0);
        content.set_stroke_gray(0.0);
        content.set_line_width((side / 8.0).max(0.5));
        content.move_to(x + s * 0.1, y + s * 0.5);
        content.line_to(x + s * 0.4, y + s * 0.15);
        content.line_to(x + s * 0.9, y + s * 0.85);
        content.stroke();
    }
    let content = content.finish();
    out.writer()
        .form_xobject(id, &content)
        .bbox(Rect::new(0.0, 0.0, w, h));
    [0.0, 0.0, w, h]
}

/// The text a field's appearance shows for `value`: a list box's
/// selections one after another.
fn shown(field: &Field, value: &str) -> String {
    if field.multi_select {
        value.replace('\n', ", ")
    } else {
        value.to_owned()
    }
}

/// The entries a choice field is written with for `value`: an option as
/// shown, typed text for an editable drop-down, or, for a list box taking
/// several, the options one per line. `/V` holds export values; `/I`, the
/// options' positions when there are several.
fn choice_entries(src: &Source, node: &Node<'_>, value: &str) -> Result<Vec<Entry>, Error> {
    let f = &node.field;
    let picked: Vec<&str> = if f.multi_select {
        value.split('\n').filter(|v| !v.is_empty()).collect()
    } else {
        Some(value).filter(|v| !v.is_empty()).into_iter().collect()
    };
    let mut at = Vec::with_capacity(picked.len());
    let mut stored = Vec::with_capacity(picked.len());
    for &item in &picked {
        match f.options.iter().position(|o| o == item) {
            Some(i) => {
                at.push(i as i32);
                stored.push(encode_text(
                    node.exports.get(i).map_or(item, String::as_str),
                ));
            }
            // A drop-down that takes typed text (`Edit`) keeps it.
            None if f.combo && flags(src, &node.dict) & EDIT != 0 => {
                stored.push(encode_text(item));
            }
            None => return Err(Error::BadRequest),
        }
    }
    at.sort_unstable();
    let positions = (at.len() > 1).then_some(Value::Ints(at));
    let v = match stored.len() {
        0 => None,
        1 => stored.pop().map(Value::Str),
        _ => Some(Value::Strs(stored)),
    };
    Ok(vec![(b"I", positions), (b"V", v)])
}

/// Add `set` to the entries `id` is written with, a later value of a key
/// replacing an earlier one: a field and its only widget can be one
/// object, and two nodes of one field share the field.
fn push(entries: &mut Vec<(ObjectIdentifier, Vec<Entry>)>, id: ObjectIdentifier, set: Vec<Entry>) {
    let Some((_, existing)) = entries.iter_mut().find(|(object, _)| *object == id) else {
        entries.push((id, set));
        return;
    };
    for entry in set {
        match existing.iter_mut().find(|(key, _)| *key == entry.0) {
            Some(old) => *old = entry,
            None => existing.push(entry),
        }
    }
}

/// Field flags (§12.7.3.1, §12.7.4).
const READ_ONLY: u32 = 1;
const MULTILINE: u32 = 1 << 12;
const PASSWORD: u32 = 1 << 13;
const RADIO: u32 = 1 << 15;
const PUSH_BUTTON: u32 = 1 << 16;
const COMBO: u32 = 1 << 17;
const EDIT: u32 = 1 << 18;
const MULTI_SELECT: u32 = 1 << 21;
const COMB: u32 = 1 << 24;

/// The catalog's interactive form dictionary.
fn acro_form<'a>(src: &'a Source) -> Option<Dict<'a>> {
    src.xref()
        .get::<Dict<'_>>(src.xref().root_id())?
        .get::<Dict<'_>>(b"AcroForm")
}

/// The field or ancestor that holds `key` (inheritable entries, §12.7.3.1).
fn owner<'a>(src: &'a Source, field: &Dict<'a>, key: &[u8]) -> Option<Dict<'a>> {
    let mut field = field.clone();
    for _ in 0..MAX_DEPTH {
        if field.contains_key(key) {
            return Some(field);
        }
        field = src
            .xref()
            .get::<Dict<'_>>(field.get_ref(b"Parent")?.into())?;
    }
    None
}

fn flags(src: &Source, field: &Dict<'_>) -> u32 {
    owner(src, field, b"Ff")
        .and_then(|d| d.get::<Number>(b"Ff"))
        .map_or(0, |n| n.as_f64() as i64 as u32)
}

/// Whether a widget isn't shown (annotation flags Hidden or NoView).
fn hidden(widget: &Dict<'_>) -> bool {
    widget
        .get::<Number>(b"F")
        .is_some_and(|n| (n.as_f64() as i64) & (2 | 32) != 0)
}

/// Whether a widget is a push button that doesn't print (no Print flag):
/// such buttons (Print, Submit, Reset) act on screen, and locking would
/// draw them into the page for good. Other widgets without the flag still
/// show their answers, as many generators leave it out.
fn screen_only_button(src: &Source, widget: &Dict<'_>) -> bool {
    let prints = widget
        .get::<Number>(b"F")
        .is_some_and(|n| (n.as_f64() as i64) & 4 != 0);
    !prints
        && owner(src, widget, b"FT")
            .and_then(|d| d.get::<SrcName<'_>>(b"FT"))
            .is_some_and(|ft| ft.as_ref() == b"Btn")
        && flags(src, widget) & PUSH_BUTTON != 0
}

/// Give `node`'s radio buttons without a named state numbers that no
/// button in `others` or in `node` uses, as each part of a group was
/// numbered from 0.
fn renumber(node: &mut Node<'_>, others: &[Vec<u8>]) {
    let mut next = 0usize;
    for i in 0..node.widgets.len() {
        let fallback = node
            .widgets
            .get(i)
            .is_some_and(|(_, w)| named_state(w).is_none());
        let used = |on: &[Option<Vec<u8>>], name: &Vec<u8>| {
            others.contains(name)
                || on
                    .iter()
                    .enumerate()
                    .any(|(j, o)| j != i && o.as_ref() == Some(name))
        };
        let Some(Some(state)) = node.on.get(i) else {
            continue;
        };
        if !fallback || !used(&node.on, state) {
            continue;
        }
        let fresh = loop {
            let name = next.to_string().into_bytes();
            next += 1;
            if !used(&node.on, &name) {
                break name;
            }
        };
        let text = name_text(&fresh);
        if let Some(w) = node.field.widgets.get_mut(i) {
            w.on = Some(text.clone());
        }
        if let Some(slot) = node.on.get_mut(i) {
            *slot = Some(fresh);
        }
        let widgets = &node.field.widgets;
        node.field
            .options
            .retain(|o| widgets.iter().any(|w| w.on.as_ref() == Some(o)));
        node.field.options.push(text);
    }
}

/// Dictionaries from `id` up to (not including) `field` that hold a `/V`.
fn below(src: &Source, id: ObjectIdentifier, field: ObjectIdentifier) -> Vec<ObjectIdentifier> {
    let mut found = Vec::new();
    let mut at = id;
    for _ in 0..32 {
        if at == field {
            break;
        }
        let Some(dict) = src.xref().get::<Dict<'_>>(at) else {
            break;
        };
        if dict.contains_key(b"V") {
            found.push(at);
        }
        let Some(parent) = dict.get_ref(b"Parent") else {
            break;
        };
        at = parent.into();
    }
    found
}

/// The top field above `id`, following `/Parent`.
fn root(src: &Source, id: ObjectIdentifier) -> ObjectIdentifier {
    let mut at = id;
    for _ in 0..32 {
        match src
            .xref()
            .get::<Dict<'_>>(at)
            .and_then(|d| d.get_ref(b"Parent"))
        {
            Some(parent) => at = parent.into(),
            None => break,
        }
    }
    at
}

/// Every terminal field of the form with its widgets.
fn read(src: &Source) -> Vec<Node<'_>> {
    let Some(form) = acro_form(src) else {
        return Vec::new();
    };
    // Widget → page, from the pages' annotation lists.
    let mut pages: Vec<(ObjectIdentifier, usize)> = Vec::new();
    for (index, page) in src.pages().iter().enumerate() {
        for annot in page
            .raw()
            .get::<Array<'_>>(b"Annots")
            .iter()
            .flat_map(Array::raw_iter)
        {
            if let MaybeRef::Ref(r) = annot {
                pages.push((r.into(), index));
            }
        }
    }
    let mut nodes = Vec::new();
    let mut seen = HashSet::new();
    for field in form
        .get::<Array<'_>>(b"Fields")
        .iter()
        .flat_map(Array::raw_iter)
    {
        // Fields are the roots (§12.7.3.1): a kid listed too is walked,
        // with its full name, from its top field.
        if let MaybeRef::Ref(r) = field {
            walk(
                src,
                root(src, r.into()),
                "",
                &pages,
                &mut seen,
                &mut nodes,
                0,
            );
        }
    }
    // Unnamed nodes with kids are their named field (§12.7.3.2): one node
    // each, with all its widgets.
    let mut merged: Vec<Node<'_>> = Vec::with_capacity(nodes.len());
    for node in nodes {
        match merged.iter_mut().find(|m| m.value_id == node.value_id) {
            Some(m) => {
                let mut node = node;
                if m.field.kind == FieldKind::Radio {
                    // Each side's fallback numbers move off the other's states.
                    let theirs: Vec<Vec<u8>> = m.on.iter().flatten().cloned().collect();
                    renumber(&mut node, &theirs);
                    let ours: Vec<Vec<u8>> = node.on.iter().flatten().cloned().collect();
                    renumber(m, &ours);
                }
                for option in node.field.options {
                    if !m.field.options.contains(&option) {
                        m.field.options.push(option);
                    }
                }
                if m.field.value.is_empty() {
                    m.field.value = node.field.value;
                }
                m.field.widgets.extend(node.field.widgets);
                m.widgets.extend(node.widgets);
                m.on.extend(node.on);
                m.own_values.extend(node.own_values);
            }
            None => merged.push(node),
        }
    }
    merged
}

fn walk<'a>(
    src: &'a Source,
    id: ObjectIdentifier,
    parent: &str,
    pages: &[(ObjectIdentifier, usize)],
    seen: &mut HashSet<ObjectIdentifier>,
    nodes: &mut Vec<Node<'a>>,
    depth: usize,
) {
    if depth > MAX_DEPTH || !seen.insert(id) {
        return;
    }
    let Some(dict) = src.xref().get::<Dict<'_>>(id) else {
        return;
    };
    let name = match dict.get::<SrcString<'_>>(b"T") {
        Some(t) if parent.is_empty() => partial_name(t.as_bytes()),
        Some(t) => format!("{parent}.{}", partial_name(t.as_bytes())),
        None => parent.to_owned(),
    };
    // Kids with a name are fields; kids without are this field's widgets.
    let mut widgets = Vec::new();
    let kids = dict.get::<Array<'_>>(b"Kids");
    for kid in kids.iter().flat_map(Array::raw_iter) {
        let MaybeRef::Ref(r) = kid else { continue };
        let kid_id = ObjectIdentifier::from(r);
        let Some(kid) = src.xref().get::<Dict<'_>>(kid_id) else {
            continue;
        };
        // A kid without a name but with kids of its own is the same field
        // (§12.7.3.2), with its widgets below.
        if kid.contains_key(b"T") || kid.contains_key(b"Kids") {
            walk(src, kid_id, &name, pages, seen, nodes, depth + 1);
        } else if seen.insert(kid_id) {
            widgets.push((kid_id, kid));
        }
    }
    if kids.is_none() {
        widgets.push((id, dict.clone()));
    } else if widgets.is_empty() {
        return;
    }
    if let Some(node) = node(src, id, dict, name, widgets, pages) {
        nodes.push(node);
    }
}

fn node<'a>(
    src: &'a Source,
    id: ObjectIdentifier,
    dict: Dict<'a>,
    name: String,
    widgets: Vec<(ObjectIdentifier, Dict<'a>)>,
    pages: &[(ObjectIdentifier, usize)],
) -> Option<Node<'a>> {
    let ft = owner(src, &dict, b"FT")?.get::<SrcName<'_>>(b"FT")?;
    let value_id = owner(src, &dict, b"T")
        .and_then(|named| named.obj_id())
        .unwrap_or(id);
    let ff = flags(src, &dict);
    let kind = match ft.as_ref() {
        b"Tx" => FieldKind::Text,
        b"Ch" => FieldKind::Choice,
        b"Sig" => FieldKind::Signature,
        b"Btn" if ff & PUSH_BUTTON != 0 => FieldKind::Button,
        b"Btn" if ff & RADIO != 0 => FieldKind::Radio,
        b"Btn" => FieldKind::CheckBox,
        _ => return None,
    };
    let v = owner(src, &dict, b"V");
    let has_value = v.is_some();
    let stored = v
        .as_ref()
        .and_then(|d| d.get::<SrcName<'_>>(b"V"))
        .map(|n| n.as_ref().to_vec());
    let mut options = Vec::new();
    let mut exports = Vec::new();
    let mut value = match kind {
        // A text field's value may be a text stream (§12.7.4.3).
        FieldKind::Text => match v.and_then(|d| d.get::<Object<'_>>(b"V")) {
            Some(Object::String(s)) => text_string(s.as_bytes()),
            Some(Object::Stream(s)) => s.decoded().map(|d| text_string(&d)).unwrap_or_default(),
            _ => String::new(),
        },
        FieldKind::Choice => {
            let opt = owner(src, &dict, b"Opt").and_then(|d| d.get::<Array<'_>>(b"Opt"));
            for item in opt.iter().flat_map(|a| a.iter::<Object<'_>>()) {
                let (export, shown) = match item {
                    Object::String(s) => (s.clone(), s),
                    Object::Array(pair) => {
                        let mut it = pair.iter::<SrcString<'_>>();
                        let Some(export) = it.next() else { continue };
                        (export.clone(), it.next().unwrap_or(export))
                    }
                    _ => continue,
                };
                exports.push(text_string(export.as_bytes()));
                options.push(text_string(shown.as_bytes()));
            }
            let current: Vec<String> = match v.and_then(|d| d.get::<Object<'_>>(b"V")) {
                Some(Object::String(s)) => vec![text_string(s.as_bytes())],
                Some(Object::Array(a)) => a
                    .iter::<SrcString<'_>>()
                    .map(|s| text_string(s.as_bytes()))
                    .collect(),
                _ => Vec::new(),
            };
            // As shown, one per line: a list box can hold several.
            let shown: Vec<String> = current
                .into_iter()
                .map(|c| match exports.iter().position(|e| *e == c) {
                    Some(i) => options.get(i).cloned().unwrap_or(c),
                    None => c,
                })
                .collect();
            shown.join("\n")
        }
        FieldKind::CheckBox | FieldKind::Radio => v
            .and_then(|d| d.get::<SrcName<'_>>(b"V"))
            .filter(|n| n.as_ref() != b"Off")
            .map(|n| name_text(n.as_ref()))
            .unwrap_or_default(),
        FieldKind::Button => String::new(),
        // Filling rewrites the file, which breaks a signature it holds.
        FieldKind::Signature => {
            if v.is_some_and(|d| d.contains_key(b"V")) {
                "signed".into()
            } else {
                String::new()
            }
        }
    };
    let max_len = owner(src, &dict, b"MaxLen")
        .and_then(|d| d.get::<Number>(b"MaxLen"))
        .map_or(0, |n| n.as_f64().max(0.0) as u32);
    let mut placed = Vec::with_capacity(widgets.len());
    let mut kept = Vec::with_capacity(widgets.len());
    let mut raw_on = Vec::with_capacity(widgets.len());

    let button = matches!(kind, FieldKind::CheckBox | FieldKind::Radio);
    let widgets: Vec<_> = widgets
        .into_iter()
        .filter(|(wid, _)| pages.iter().any(|p| p.0 == *wid))
        .collect();
    // On states the widgets name; the rest get one below.
    let mut named: Vec<Option<Vec<u8>>> = widgets
        .iter()
        .map(|(_, w)| if button { named_state(w) } else { None })
        .collect();
    let taken: Vec<Vec<u8>> = named.iter().flatten().cloned().collect();
    let mut next = 0usize;
    for state in named.iter_mut().filter(|s| button && s.is_none()) {
        *state = Some(if kind == FieldKind::Radio {
            // Each radio button needs a state of its own, unlike the
            // others': the field's value names one of them, not all.
            loop {
                let name = next.to_string().into_bytes();
                next += 1;
                if !taken.contains(&name) {
                    break name;
                }
            }
        } else {
            stored
                .clone()
                .filter(|s| s != b"Off")
                .unwrap_or_else(|| b"Yes".to_vec())
        });
    }
    for ((wid, widget), raw) in widgets.into_iter().zip(named) {
        let Some(&(_, page)) = pages.iter().find(|p| p.0 == wid) else {
            continue;
        };
        let on = raw.as_deref().map(name_text);
        if let Some(on) = &on {
            if !options.contains(on) {
                options.push(on.clone());
            }
        }
        placed.push(Widget {
            page,
            rect: rect(&widget),
            view: [0.0; 4],
            hidden: hidden(&widget),
            on,
        });
        kept.push((wid, widget));
        raw_on.push(raw);
    }
    // Without a value, a button shows the state of its widgets' `/AS`, as
    // locking draws it.
    if button && !has_value {
        let shown = kept
            .iter()
            .zip(&raw_on)
            .zip(&placed)
            .find(|(((_, w), raw), _)| {
                w.get::<SrcName<'_>>(b"AS")
                    .is_some_and(|s| s.as_ref() != b"Off" && raw.as_deref() == Some(s.as_ref()))
            });
        if let Some((_, widget)) = shown {
            value = widget.on.clone().unwrap_or_default();
        }
    }
    Some(Node {
        field: Field {
            name,
            kind,
            value,
            options,
            read_only: ff & READ_ONLY != 0,
            multiline: kind == FieldKind::Text && ff & MULTILINE != 0,
            combo: kind == FieldKind::Choice && ff & COMBO != 0,
            multi_select: kind == FieldKind::Choice && ff & (COMBO | MULTI_SELECT) == MULTI_SELECT,
            max_len,
            widgets: placed,
        },
        value_id,
        own_values: below(src, id, value_id),
        dict,
        exports,
        widgets: kept,
        on: raw_on,
        stored,
        password: kind == FieldKind::Text && ff & PASSWORD != 0,
    })
}

/// The on state a button widget names, as stored: its normal appearance's
/// state other than `Off`, or else its `/AS` other than `Off`.
fn named_state(widget: &Dict<'_>) -> Option<Vec<u8>> {
    let named = widget
        .get::<Dict<'_>>(b"AP")
        .and_then(|ap| ap.get::<Dict<'_>>(b"N"))
        .and_then(|states| {
            let on = states
                .keys()
                .find(|k| k.as_ref() != b"Off")
                .map(|k| k.as_ref().to_vec());
            on
        });
    named.or_else(|| {
        widget
            .get::<SrcName<'_>>(b"AS")
            .map(|s| s.as_ref().to_vec())
            .filter(|s| s != b"Off")
    })
}

/// A field's partial name (`/T`) as text, without NUL characters, which
/// some generators pad names with, and which separate names across the
/// wasm boundary.
fn partial_name(t: &[u8]) -> String {
    text_string(t).replace('\0', "")
}

/// A name as text: UTF-8 when it is, else Latin-1, so every name shows.
fn name_text(name: &[u8]) -> String {
    match std::str::from_utf8(name) {
        Ok(text) => text.to_owned(),
        Err(_) => name.iter().map(|&b| char::from(b)).collect(),
    }
}

/// Numbers of an array, normalised as a rectangle: x0, y0, x1, y1.
fn rect_of(array: Option<Array<'_>>) -> Option<[f32; 4]> {
    let n: Vec<f32> = array?.iter::<Number>().map(|n| n.as_f32()).collect();
    match n.as_slice() {
        &[a, b, c, d] if [a, b, c, d].iter().all(|v| v.is_finite()) => {
            Some([a.min(c), b.min(d), a.max(c), b.max(d)])
        }
        _ => None,
    }
}

fn rect(widget: &Dict<'_>) -> [f32; 4] {
    rect_of(widget.get::<Array<'_>>(b"Rect")).unwrap_or_default()
}

/// A widget's normal appearance stream, for `state` when it has several.
fn normal_appearance<'a>(widget: &Dict<'a>, state: Option<&[u8]>) -> Option<Stream<'a>> {
    let ap = widget.get::<Dict<'_>>(b"AP")?;
    if let Some(stream) = ap.get::<Stream<'_>>(b"N") {
        return Some(stream);
    }
    ap.get::<Dict<'_>>(b"N")?.get::<Stream<'_>>(state?)
}

/// A widget's normal appearance, as [`normal_appearance`], when it can be
/// drawn without the form: the resources it names must be its own, as the
/// form's default resources go with the form.
fn lockable_appearance<'a>(widget: &Dict<'a>, state: Option<&[u8]>) -> Option<Stream<'a>> {
    normal_appearance(widget, state).filter(|stream| {
        // Drawn with `Do`, it must be a form XObject with a box (§8.10.2),
        // which some generators leave out of appearances.
        let form = stream.dict().get::<SrcName<'_>>(b"Subtype").as_deref() == Some(b"Form")
            && stream.dict().contains_key(b"BBox");
        let resources = stream.dict().get::<Dict<'_>>(b"Resources");
        form && stream
            .decoded()
            .is_ok_and(|data| !missing_resource(&data, resources.as_ref()))
    })
}

/// Whether content names a resource (§7.8.3) that `resources` doesn't
/// hold: a font, XObject, graphics state, shading, colour space other than
/// a device one, pattern or property list.
fn missing_resource(content: &[u8], resources: Option<&Dict<'_>>) -> bool {
    missing_resource_in(content, resources, 0)
}

/// [`missing_resource`], also in the form XObjects `content` draws that
/// have no resources of their own and so use `resources`.
fn missing_resource_in(content: &[u8], resources: Option<&Dict<'_>>, depth: usize) -> bool {
    let (mut last, mut last_name): (&[u8], &[u8]) = (b"", b"");
    for token in Tokens(content) {
        let named = last.starts_with(b"/");
        let (category, name): (&[u8], &[u8]) = match token {
            // `/F1 9 Tf`: the name comes before the size.
            b"Tf" => (b"Font", last_name),
            b"Do" if named => (b"XObject", last),
            b"gs" if named => (b"ExtGState", last),
            b"sh" if named => (b"Shading", last),
            b"cs" | b"CS" if named && !last.starts_with(b"/Device") && last != b"/Pattern" => {
                (b"ColorSpace", last)
            }
            b"scn" | b"SCN" if named => (b"Pattern", last),
            // Unless the operand is an inline dictionary, ending in `>>`.
            b"BDC" | b"DP" if named && !after_dictionary(content, token) => (b"Properties", last),
            _ => (b"", b""),
        };
        if !category.is_empty() {
            let held = resources
                .and_then(|r| r.get::<Dict<'_>>(category))
                .is_some_and(|d| d.contains_key(name.get(1..).unwrap_or_default()));
            if !held {
                return true;
            }
            if category == b"XObject" {
                let inner = resources
                    .and_then(|r| r.get::<Dict<'_>>(b"XObject"))
                    .and_then(|d| d.get::<Stream<'_>>(name.get(1..).unwrap_or_default()));
                // A form, not an image, drawn with the resources it's in.
                let inherits = |f: &Stream<'_>| {
                    f.dict().get::<SrcName<'_>>(b"Subtype").as_deref() == Some(b"Form")
                        && !f.dict().contains_key(b"Resources")
                };
                if let Some(form) = inner.filter(inherits) {
                    let nested = form.decoded().ok();
                    if depth >= 8
                        || nested
                            .is_none_or(|data| missing_resource_in(&data, resources, depth + 1))
                    {
                        return true;
                    }
                }
            }
        }
        if token.starts_with(b"/") {
            last_name = token;
        }
        last = token;
    }
    false
}

/// Whether `token`, a slice of `content`, follows a dictionary's `>>`.
fn after_dictionary(content: &[u8], token: &[u8]) -> bool {
    let at = (token.as_ptr() as usize).saturating_sub(content.as_ptr() as usize);
    content
        .get(..at)
        .unwrap_or_default()
        .iter()
        .rev()
        .find(|c| !c.is_ascii_whitespace())
        == Some(&b'>')
}

/// A form XObject's `/Matrix` and `/BBox`.
fn frame(form: &Dict<'_>) -> ([f32; 6], [f32; 4]) {
    let matrix: Vec<f32> = form
        .get::<Array<'_>>(b"Matrix")
        .iter()
        .flat_map(|a| a.iter::<Number>())
        .map(|n| n.as_f32())
        .collect();
    let matrix = match matrix.as_slice() {
        &[a, b, c, d, e, f] => [a, b, c, d, e, f],
        _ => IDENTITY,
    };
    (
        matrix,
        rect_of(form.get::<Array<'_>>(b"BBox")).unwrap_or_default(),
    )
}

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// The matrix drawing an appearance of `matrix` and `bbox` into `rect`
/// (§12.5.5, algorithm 8.1): the box, transformed, is scaled and moved onto
/// the rectangle; the appearance's own matrix is applied by `Do`.
fn place(matrix: [f32; 6], bbox: [f32; 4], rect: [f32; 4]) -> [f32; 6] {
    let [a, b, c, d, e, f] = matrix;
    let corners = [
        (bbox[0], bbox[1]),
        (bbox[2], bbox[1]),
        (bbox[0], bbox[3]),
        (bbox[2], bbox[3]),
    ]
    .map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (x, y) in corners {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    let scale = |to: f32, from: f32| if from > 0.0 { to / from } else { 1.0 };
    let sx = scale(rect[2] - rect[0], x1 - x0);
    let sy = scale(rect[3] - rect[1], y1 - y0);
    [sx, 0.0, 0.0, sy, rect[0] - x0 * sx, rect[1] - y0 * sy]
}

/// Text as a PDF text string: PDFDocEncoding where ASCII, else UTF-16BE.
fn encode_text(text: &str) -> Vec<u8> {
    if text.is_ascii() {
        return text.as_bytes().to_vec();
    }
    let mut out = vec![0xFE, 0xFF];
    out.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    out
}

/// The form-level defaults (`/DA`, `/Q`) fields inherit last.
struct Defaults {
    appearance: Vec<u8>,
    quadding: i64,
}

impl Defaults {
    fn of(src: &Source) -> Self {
        let form = acro_form(src);
        Self {
            appearance: form
                .as_ref()
                .and_then(|f| f.get::<SrcString<'_>>(b"DA"))
                .map(|s| s.as_bytes().to_vec())
                .unwrap_or_default(),
            quadding: form
                .and_then(|f| f.get::<Number>(b"Q"))
                .map_or(0, |n| n.as_f64() as i64),
        }
    }
}

/// How a widget's text is drawn.
struct Look {
    /// Font size; 0 to fit.
    size: f32,
    /// Fill colour operands: 1 (gray), 3 (RGB) or 4 (CMYK) numbers.
    color: Vec<f32>,
    quadding: i64,
    /// Width and height of the widget, as its text runs.
    width: f32,
    height: f32,
    /// The appearance's `/Matrix`, turning the text with the widget (`/MK /R`).
    matrix: [f32; 6],
    flags: u32,
    /// Background and border colours (`/MK /BG`, `/BC`), and border width.
    background: Vec<f32>,
    border: Vec<f32>,
    border_width: f32,
}

impl Look {
    fn of(src: &Source, field: &Dict<'_>, widget: &Dict<'_>, defaults: &Defaults) -> Self {
        let da = owner(src, widget, b"DA")
            .and_then(|d| d.get::<SrcString<'_>>(b"DA"))
            .map(|s| s.as_bytes().to_vec())
            .unwrap_or_else(|| defaults.appearance.clone());
        let (size, color) = parse_appearance(&da);
        let quadding = owner(src, widget, b"Q")
            .and_then(|d| d.get::<Number>(b"Q"))
            .map_or(defaults.quadding, |n| n.as_f64() as i64);
        let [x0, y0, x1, y1] = rect(widget);
        let (w, h) = (x1 - x0, y1 - y0);
        let mk = widget.get::<Dict<'_>>(b"MK");
        let colour = |key: &[u8]| -> Vec<f32> {
            mk.as_ref()
                .and_then(|mk| mk.get::<Array<'_>>(key))
                .map(|a| {
                    a.iter::<Number>()
                        .map(|n| n.as_f32().clamp(0.0, 1.0))
                        .collect()
                })
                .unwrap_or_default()
        };
        let border_width = widget
            .get::<Dict<'_>>(b"BS")
            .and_then(|bs| bs.get::<Number>(b"W"))
            .map_or(1.0, |n| n.as_f32())
            .clamp(0.0, 12.0);
        let turn = mk
            .as_ref()
            .and_then(|mk| mk.get::<Number>(b"R"))
            .map_or(0, |n| (n.as_f64() as i64).rem_euclid(360));
        let (width, height, matrix) = match turn {
            90 => (h, w, [0.0, 1.0, -1.0, 0.0, 0.0, 0.0]),
            180 => (w, h, [-1.0, 0.0, 0.0, -1.0, 0.0, 0.0]),
            270 => (h, w, [0.0, -1.0, 1.0, 0.0, 0.0, 0.0]),
            _ => (w, h, IDENTITY),
        };
        Self {
            size,
            color,
            quadding,
            width,
            height,
            matrix,
            flags: flags(src, field),
            background: colour(b"BG"),
            border: colour(b"BC"),
            border_width,
        }
    }

    /// Write the appearance of `lines` as form XObject `id`; returns its
    /// box. Shaped lines are drawn from `next` on.
    fn write(
        &self,
        out: &mut Output,
        id: Ref,
        face: &Face,
        fonts: &Fonts,
        lines: Vec<Line>,
        next: &mut usize,
    ) -> Result<[f32; 4], Error> {
        let (w, h) = (self.width.max(0.0), self.height.max(0.0));
        let mut content = Content::new();
        if set_colour(&mut content, &self.background, false) {
            content.rect(0.0, 0.0, w, h).fill_nonzero();
        }
        let b = self.border_width;
        if b > 0.0 && set_colour(&mut content, &self.border, true) {
            content.set_line_width(b);
            content
                .rect(b / 2.0, b / 2.0, (w - b).max(0.0), (h - b).max(0.0))
                .stroke();
        }
        content.begin_marked_content(Name(b"Tx"));
        if !lines.is_empty() {
            content.save_state();
            content
                .rect(1.0, 1.0, (w - 2.0).max(0.0), (h - 2.0).max(0.0))
                .clip_nonzero()
                .end_path();
            if !set_colour(&mut content, &self.color, false) {
                content.set_fill_gray(0.0);
            }
            // One baseline for the widget's cells: the font of its first.
            let cap = face.line_cap_height(*next);
            for line in lines {
                let (show, width) = match face {
                    Face::Shaped { .. } => {
                        let shaped = face.shaped_line(*next, line.text)?;
                        *next += 1;
                        shaped
                    }
                    _ => {
                        let width = face.width(&line.text);
                        (Show::Codes(face.encode(&line.text)), width)
                    }
                };
                let x = line.x.unwrap_or_else(|| self.x_for(width * line.size));
                // Centred on the cap height, as viewers draw single-line fields.
                let y = line.y.unwrap_or((self.height - cap * line.size) / 2.0);
                let text = Text {
                    show,
                    size: line.size,
                    gray: 0.0,
                    matrix: [1.0, 0.0, 0.0, 1.0, x, y],
                };
                draw_text(&mut content, &text);
            }
            content.restore_state();
        }
        content.end_marked_content();
        let content = content.finish();
        let bbox = [0.0, 0.0, w, h];
        let mut form = out.writer().form_xobject(id, &content);
        form.bbox(Rect::new(0.0, 0.0, w, h));
        if self.matrix != IDENTITY {
            form.matrix(self.matrix);
        }
        let mut resources = form.resources();
        let mut fs = resources.fonts();
        for (i, font) in fonts.names.iter().enumerate() {
            fs.pair(Name(format!("F{i}").as_bytes()), *font);
        }
        Ok(bbox)
    }

    /// Where a line `width` wide starts, by `/Q`.
    fn x_for(&self, width: f32) -> f32 {
        match self.quadding {
            1 => (self.width - width) / 2.0,
            2 => self.width - PADDING - width,
            _ => PADDING,
        }
    }

    /// The lines of `value` drawn in the widget: none for a password field.
    /// Shaped text is broken inside words only where [`breakable`]; a comb
    /// field draws its [`cells`], or, shaped and not [`breakable`], one
    /// line, as its letters join.
    fn lines(&self, measure: &Measure<'_>, field: &Field, value: &str) -> Vec<Line> {
        if self.flags & PASSWORD != 0 || value.is_empty() {
            return Vec::new();
        }
        let (w, h) = (self.width, self.height);
        let line = |text: String, size: f32, y: Option<f32>| Line {
            text,
            size,
            x: None,
            y,
        };
        let mut out = Vec::new();
        if field.multiline {
            let room = (w - 2.0 * PADDING).max(0.0);
            // Automatic size: the largest, to 12 pt, whose lines fit the box
            // (the last line needs only its own size, not the leading), each
            // as wide as it (a word that can't break may be wider).
            let fits = |size: f32| {
                let lines = wrap(measure, value, size, room);
                let count = lines.len().max(1) as f32;
                size * (1.0 + (count - 1.0) * LEADING) <= h - 2.0 * PADDING
                    && lines.iter().all(|l| measure.width(l) * size <= room)
            };
            let size = if self.size > 0.0 {
                self.size
            } else {
                let mut size = AUTO_SIZE;
                while size > MIN_SIZE && !fits(size) {
                    size -= 0.5;
                }
                size
            };
            let mut y = h - PADDING - size;
            for text in wrap(measure, value, size, room) {
                if y < -size {
                    break;
                }
                out.push(line(text, size, Some(y)));
                y -= size * LEADING;
            }
        } else {
            let value = single_line(value);
            let unit = measure.width(&value);
            // Letters that join can't be split into cells.
            let joined = measure.shaped() && !breakable(&value);
            let comb = self.flags & COMB != 0 && field.max_len > 0 && !joined;
            let size = if self.size > 0.0 {
                self.size
            } else {
                let fit_height = (h - 2.0 * PADDING) / LEADING;
                let fit_width = if unit > 0.0 && !comb {
                    (w - 2.0 * PADDING) / unit
                } else {
                    f32::MAX
                };
                fit_height.min(fit_width).clamp(1.0, AUTO_SIZE)
            };
            if comb {
                let cell = w / field.max_len as f32;
                for (i, c) in cells(&value, measure.shaped()).into_iter().enumerate() {
                    let s = c.to_owned();
                    let x = cell * i as f32 + (cell - measure.width(&s) * size) / 2.0;
                    out.push(Line {
                        x: Some(x),
                        ..line(s, size, None)
                    });
                }
            } else {
                out.push(line(value, size, None));
            }
        }
        // Nothing to draw, nor to shape.
        out.retain(|l| !l.text.trim().is_empty());
        out
    }
}

/// A line of an answer, placed in its widget: `x` is set for comb cells,
/// and otherwise follows `/Q` once the line's width is known; without `y`,
/// a single line (or comb cell) is centred on the cap height of the font
/// the widget's first line is drawn in.
struct Line {
    text: String,
    size: f32,
    x: Option<f32>,
    y: Option<f32>,
}

/// Set the fill or stroke colour to `colour`'s 1, 3 or 4 components;
/// `false` for none (transparent, `/MK` §12.5.6.19).
fn set_colour(content: &mut Content, colour: &[f32], stroke: bool) -> bool {
    match (colour, stroke) {
        (&[g], false) => content.set_fill_gray(g),
        (&[g], true) => content.set_stroke_gray(g),
        (&[r, g, b], false) => content.set_fill_rgb(r, g, b),
        (&[r, g, b], true) => content.set_stroke_rgb(r, g, b),
        (&[c, m, y, k], false) => content.set_fill_cmyk(c, m, y, k),
        (&[c, m, y, k], true) => content.set_stroke_cmyk(c, m, y, k),
        _ => return false,
    };
    true
}

/// The paragraphs of multiline `text`: split at its line breaks (`\r\n`
/// counts as one), with tabs as spaces and other control characters left
/// out.
fn paragraphs(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split(['\n', '\r'])
        .map(|p| {
            p.chars()
                .map(|c| if c == '\t' { ' ' } else { c })
                .filter(|c| !c.is_control())
                .collect()
        })
        .collect()
}

/// Single-line `text` as drawn: without control characters.
fn single_line(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// `text` broken into lines no wider than `room` at `size`: at its line
/// breaks, then between words, then between the clusters of a word too long
/// for a line (shaped, only a word that [`breakable`] allows).
fn wrap(measure: &Measure<'_>, text: &str, size: f32, room: f32) -> Vec<String> {
    let fits = |s: &str| measure.width(s) * size <= room;
    let mut lines = Vec::new();
    for paragraph in paragraphs(text) {
        let mut current = String::new();
        for word in paragraph.split(' ') {
            let joined = if current.is_empty() {
                word.to_owned()
            } else {
                format!("{current} {word}")
            };
            if fits(&joined) {
                current = joined;
                continue;
            }
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            if measure.shaped() && !breakable(word) {
                current = word.to_owned();
                continue;
            }
            for cluster in clusters(word) {
                let before = current.len();
                current.push_str(cluster);
                if !fits(&current) && before > 0 {
                    current.truncate(before);
                    lines.push(std::mem::replace(&mut current, cluster.to_owned()));
                }
            }
        }
        lines.push(current);
    }
    lines
}

/// Whether a word may break inside: not in scripts whose letters join or
/// reorder across a break (Hebrew, Arabic and the scripts after it to
/// Sinhala, and their presentation forms). Scripts written without spaces
/// between words (Chinese, Japanese, Korean, Thai, Lao, Khmer, Myanmar)
/// break between clusters, as Latin text too long for a line does.
fn breakable(word: &str) -> bool {
    !word
        .chars()
        .any(|c| matches!(u32::from(c), 0x590..=0xDFF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

/// Whether `c` is drawn on or beside the character before it: a combining
/// mark, a vowel sign, a joiner or a variation selector.
fn mark(c: char) -> bool {
    matches!(u32::from(c), 0x300..=0x36F | 0x483..=0x489 | 0xE30..=0xE3A | 0xE45..=0xE4E | 0xEB0..=0xEBC | 0xEC6 | 0xEC8..=0xECE | 0x102B..=0x103E | 0x1056..=0x1059 | 0x105E..=0x1060 | 0x1062..=0x1064 | 0x1067..=0x106D | 0x1071..=0x1074 | 0x1082..=0x108D | 0x108F | 0x109A..=0x109D | 0x1160..=0x11FF | 0x17B4..=0x17D3 | 0x17DD | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200C..=0x200D | 0x20D0..=0x20FF | 0x3099..=0x309A | 0xA9E5 | 0xAA7B..=0xAA7D | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xE0100..=0xE01EF)
}

/// Whether `c` ties the character after it to the one before: a Myanmar
/// virama or Khmer coeng, stacking the next consonant under it.
fn joiner(c: char) -> bool {
    matches!(u32::from(c), 0x1039 | 0x17D2)
}

/// `word` split where a line may break: before each character but the
/// [`mark`]s, closing punctuation and quotes, small kana, iteration marks
/// and ellipses (which a line mustn't start with), and the characters a
/// joiner (Khmer coeng, Myanmar virama, a Thai or Lao vowel written before
/// its consonant, opening punctuation and quotes) ties to the one after.
fn clusters(word: &str) -> Vec<&str> {
    let attaches = |c: char| {
        mark(c)
            || matches!(u32::from(c), 0x2019 | 0x201D | 0x2025..=0x2026 | 0x3001..=0x3002 | 0x3005 | 0x3009 | 0x300B | 0x300D | 0x300F | 0x3011 | 0x3015 | 0x3017 | 0x3019 | 0x301B | 0x3041 | 0x3043 | 0x3045 | 0x3047 | 0x3049 | 0x3063 | 0x3083 | 0x3085 | 0x3087 | 0x308E | 0x309D..=0x309E | 0x30A1 | 0x30A3 | 0x30A5 | 0x30A7 | 0x30A9 | 0x30C3 | 0x30E3 | 0x30E5 | 0x30E7 | 0x30EE | 0x30F5..=0x30F6 | 0x30FB..=0x30FE | 0xFF01 | 0xFF09 | 0xFF0C | 0xFF0E | 0xFF1A..=0xFF1B | 0xFF1F | 0xFF3D | 0xFF5D)
    };
    let ties = |c: char| {
        joiner(c)
            || matches!(u32::from(c), 0xE40..=0xE44 | 0xEC0..=0xEC4 | 0x2018 | 0x201C | 0x3008 | 0x300A | 0x300C | 0x300E | 0x3010 | 0x3014 | 0x3016 | 0x3018 | 0x301A | 0xFF08 | 0xFF3B | 0xFF5B)
    };
    split(word, attaches, ties)
}

/// `text` split before each character but those `attaches` keeps with the
/// one before, and those after a character `ties` keeps with the next.
fn split(text: &str, attaches: impl Fn(char) -> bool, ties: impl Fn(char) -> bool) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut tied = false;
    for (at, c) in text.char_indices() {
        if at > start && !attaches(c) && !tied {
            out.push(&text[start..at]);
            start = at;
        }
        tied = ties(c);
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// A comb field's cells: a character each, as viewers draw them; shaped,
/// a character with its [`mark`]s, and the consonant a [`joiner`] stacks
/// under it, so they stay together.
fn cells(value: &str, shaped: bool) -> Vec<&str> {
    split(value, |c| shaped && mark(c), |c| shaped && joiner(c))
}

/// Font size and fill colour of a default appearance string (`/DA`,
/// §12.7.3.3): the operands of its last `Tf`, and of `g`, `rg` or `k`.
fn parse_appearance(da: &[u8]) -> (f32, Vec<f32>) {
    let (mut size, mut color) = (0.0, vec![0.0]);
    let mut operands: Vec<f32> = Vec::new();
    for token in Tokens(da) {
        if let Some(n) = number(token) {
            operands.push(n);
            continue;
        }
        let want = match token {
            b"Tf" => 1,
            b"g" => 1,
            b"rg" => 3,
            b"k" => 4,
            _ => 0,
        };
        if want > 0 && operands.len() >= want {
            let last = operands.split_off(operands.len() - want);
            if token == b"Tf" {
                size = last
                    .first()
                    .copied()
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .unwrap_or(0.0);
            } else if last.iter().all(|v| v.is_finite()) {
                color = last.iter().map(|v| v.clamp(0.0, 1.0)).collect();
            }
        }
        if !token.starts_with(b"/") {
            operands.clear();
        }
    }
    (size, color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::qpdf_check;

    /// A one-page form: a text field, a check box, a radio group of two, a
    /// drop-down, and a multiline field, as a generator would write it.
    fn form_pdf() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R 6 0 R 9 0 R 10 0 R] /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 11 0 R >> >> >> >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [4 0 R 5 0 R 7 0 R 8 0 R 9 0 R 10 0 R] >>",
            "<< /FT /Tx /T (name) /Type /Annot /Subtype /Widget /Rect [10 350 210 370] /P 3 0 R /DA (/Helv 10 Tf 0 0 1 rg) /MaxLen 30 >>",
            "<< /FT /Btn /T (agree) /V /Off /AS /Off /Type /Annot /Subtype /Widget /Rect [10 320 22 332] /P 3 0 R /AP << /N << /Yes 12 0 R /Off 13 0 R >> >> >>",
            "<< /FT /Btn /Ff 49152 /T (size) /V /S /Kids [7 0 R 8 0 R] >>",
            "<< /Parent 6 0 R /Type /Annot /Subtype /Widget /Rect [10 290 22 302] /AS /S /AP << /N << /S 12 0 R /Off 13 0 R >> >> >>",
            "<< /Parent 6 0 R /Type /Annot /Subtype /Widget /Rect [40 290 52 302] /AS /Off /AP << /N << /L 12 0 R /Off 13 0 R >> >> >>",
            "<< /FT /Ch /Ff 131072 /T (country) /Opt [[(in) (India)] [(fr) (France)]] /V (in) /Type /Annot /Subtype /Widget /Rect [10 250 210 270] >>",
            "<< /FT /Tx /Ff 4096 /T (notes) /Type /Annot /Subtype /Widget /Rect [10 100 210 200] /F 4 >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ];
        build(&objects, &["0 0 1 rg 0 0 12 12 re f", ""])
    }

    /// A PDF of `objects`, numbered from 1, then form XObjects of 12 × 12
    /// drawing `streams`, numbered on.
    fn build(objects: &[&str], streams: &[&str]) -> Vec<u8> {
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
        }
        let first = objects.len() + 1;
        for (i, data) in streams.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend(
                format!(
                    "{} 0 obj\n<< /Type /XObject /Subtype /Form /BBox [0 0 12 12] /Length {} >>\nstream\n{data}\nendstream\nendobj\n",
                    i + first,
                    data.len()
                )
                .bytes(),
            );
        }
        let xref = pdf.len();
        pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).bytes());
        for o in &offsets {
            pdf.extend(format!("{o:010} 00000 n \n").bytes());
        }
        pdf.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                offsets.len() + 1
            )
            .bytes(),
        );
        pdf
    }

    fn files(pdf: Vec<u8>) -> Files {
        Files::from_vecs(vec![pdf])
    }

    #[test]
    fn lists_fields() {
        let fields = form_fields(&files(form_pdf())).unwrap();
        let names: Vec<_> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["name", "agree", "size", "country", "notes"]);
        let size = &fields[2];
        assert_eq!(size.kind, FieldKind::Radio);
        assert_eq!(size.value, "S");
        assert_eq!(size.options, ["S", "L"]);
        assert_eq!(size.widgets.len(), 2);
        assert_eq!(size.widgets[1].rect, [40.0, 290.0, 52.0, 302.0]);
        let g = |rotate| Geometry {
            x0: 0.0,
            y0: 0.0,
            x1: 600.0,
            y1: 800.0,
            rotate,
            user_unit: 1.0,
        };
        // Upright: from the top-left; turned pages carry the box with them.
        let r = [100.0, 700.0, 300.0, 720.0];
        assert_eq!(displayed(&g(0), r), [100.0, 80.0, 200.0, 20.0]);
        assert_eq!(displayed(&g(90), r), [700.0, 100.0, 20.0, 200.0]);
        assert_eq!(displayed(&g(180), r), [300.0, 700.0, 200.0, 20.0]);
        assert_eq!(displayed(&g(270), r), [80.0, 300.0, 20.0, 200.0]);
        let country = &fields[3];
        assert!(country.combo);
        assert_eq!(country.value, "India");
        assert_eq!(country.options, ["India", "France"]);
        assert_eq!(fields[0].max_len, 30);
        assert!(fields[4].multiline);
        assert_eq!(fields[1].value, "");
    }

    #[test]
    fn no_form_lists_nothing() {
        let pdf = crate::test_util::fixture("text-2p.pdf");
        assert!(form_fields(&files(pdf.clone())).unwrap().is_empty());
        assert_eq!(fill_form(&files(pdf), &[], false, None), Err(Error::NoForm));
    }

    fn fill(values: &[(&str, &str)], lock: bool) -> Vec<u8> {
        let out = fill_form(&files(form_pdf()), values, lock, None).unwrap();
        qpdf_check(&out);
        out
    }

    const VALUES: [(&str, &str); 5] = [
        ("name", "Ada Lovelace"),
        ("agree", "Yes"),
        ("size", "L"),
        ("country", "France"),
        (
            "notes",
            "First line\nA second line long enough to wrap inside the box",
        ),
    ];

    #[test]
    fn fills_and_reads_back() {
        let out = fill(&VALUES, false);
        let fields = form_fields(&files(out)).unwrap();
        let values: Vec<_> = fields.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(values, ["Ada Lovelace", "Yes", "L", "France", VALUES[4].1]);
    }

    #[test]
    fn sets_states_and_appearances() {
        let out = fill(&VALUES, false);
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("/V/fr") || text.contains("/V(fr)"),
            "export value stored"
        );
        assert!(text.contains("(Ada Lovelace) Tj"));
        assert!(text.contains("0 0 1 rg"), "the field's colour");
        assert_eq!(text.matches("/AS/L").count(), 1);
        assert_eq!(text.matches("/AS/Yes").count(), 1);
    }

    #[test]
    fn non_latin_text_takes_the_bundled_font() {
        let pdf = files(form_pdf());
        assert_eq!(fill_font(&pdf, &[("name", "Ada")], false), Ok(None));
        assert!(fill_font(&pdf, &[("name", "Ада")], false)
            .unwrap()
            .is_some());
        let without = fill_form(&files(form_pdf()), &[("name", "Ада")], false, None);
        assert_eq!(without, Err(Error::BadRequest));
    }

    #[test]
    fn locks_answers_into_pages() {
        let out = fill(&VALUES, true);
        assert!(form_fields(&files(out.clone())).unwrap().is_empty());
        let text = String::from_utf8_lossy(&out);
        assert!(!text.contains("/AcroForm"));
        assert!(!text.contains("/Widget"));
        assert!(text.contains("(Ada Lovelace) Tj"));
        assert!(text.contains("/W0 Do"));
    }

    #[test]
    fn rejects_bad_values() {
        let pdf = files(form_pdf());
        for values in [
            [("missing", "x")],
            [("agree", "Maybe")],
            [("country", "Spain")],
            [("name", "x".repeat(31).leak() as &str)],
        ] {
            assert_eq!(
                fill_form(&pdf, &values, false, None),
                Err(Error::BadRequest)
            );
        }
    }

    #[test]
    fn clears_a_check_box() {
        let out = fill(&[("agree", "Yes")], false);
        let out = fill_form(&files(out), &[("agree", "")], false, None).unwrap();
        assert_eq!(form_fields(&files(out)).unwrap()[1].value, "");
    }

    /// A one-page document whose form holds the fields `fields` (objects 4
    /// on, each a widget on the page), with the form dictionary `form`
    /// (`/Fields` added), and then a 12 × 12 appearance stream.
    fn custom(form: &str, fields: &[&str]) -> Vec<u8> {
        custom_with(form, fields, "0 0 12 12 re f")
    }

    /// As [`custom`], with the appearance stream drawing `stream`.
    fn custom_with(form: &str, fields: &[&str], stream: &str) -> Vec<u8> {
        let ids: Vec<String> = (4..4 + fields.len()).map(|i| format!("{i} 0 R")).collect();
        let ids = ids.join(" ");
        let catalog =
            format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{ids}] {form} >> >>");
        let page =
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [{ids}] >>");
        let mut objects = vec![
            catalog.as_str(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            page.as_str(),
        ];
        objects.extend_from_slice(fields);
        build(&objects, &[stream])
    }

    /// `texts` shaped with the bundled fonts they need: the fonts used and
    /// the encoded lines.
    fn shape_all(texts: &[String]) -> (Vec<Vec<u8>>, Vec<u8>) {
        let names = pdf_font::scripts::fonts_for(&texts.join("\n"), false);
        let files: Vec<Vec<u8>> = names
            .iter()
            .map(|n| {
                let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../web/src/platform/fonts")
                    .join(format!("{n}.woff"));
                std::fs::read(path).unwrap()
            })
            .collect();
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let strs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let (lines, used) = text_shape::shape(&refs, &strs, None).unwrap();
        (
            used.iter().map(|&i| files[i].clone()).collect(),
            lines.encode(),
        )
    }

    #[test]
    fn fills_answers_that_need_shaping() {
        let pdf = files(form_pdf());
        // Plain answers are drawn as before, with nothing to shape.
        assert_eq!(fill_pieces(&pdf, &[("name", "Ada")], false), Ok(vec![]));
        let arabic = "مرحبا بكم في هذا النموذج الطويل مرحبا بكم في هذا النموذج الطويل";
        let values = [("name", "नमस्ते दुनिया"), ("notes", arabic)];
        assert_eq!(
            fill_form(&pdf, &values, false, None),
            Err(Error::UnsupportedText)
        );
        let pieces = fill_pieces(&pdf, &values, true).unwrap();
        for piece in ["नमस्ते", "नमस्ते ", "दुनिया", " "] {
            assert!(pieces.contains(&piece.to_owned()), "{piece}");
        }
        // The last word of a paragraph has no space after it.
        assert!(!pieces.contains(&"दुनिया ".to_owned()));
        let (_, measured) = shape_all(&pieces);
        let lines = fill_lines(&pdf, &values, true, &measured).unwrap();
        // The long answer wraps between words, in its 200 point box; locking
        // draws the stored choice too.
        let (last, wrapped) = lines.split_last().unwrap();
        assert_eq!(lines[0], "नमस्ते दुनिया");
        assert!(wrapped.len() > 2, "{lines:?}");
        assert_eq!(wrapped[1..].join(" "), arabic);
        assert_eq!(last, "India");
        let (fonts, shaped) = shape_all(&lines);
        let refs: Vec<&[u8]> = fonts.iter().map(Vec::as_slice).collect();
        let answers = ShapedAnswers {
            pieces: &measured,
            lines: Some(Shaped {
                fonts: &refs,
                lines: &shaped,
            }),
        };
        let out = fill_form_shaped(&pdf, &values, true, &answers).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out).into_owned();
        assert_eq!(
            text.matches("/ActualText").count(),
            lines.len(),
            "a span per line"
        );
        assert!(!text.contains("/AcroForm"));
        // Each line is centred on its own font: the Latin one on the Latin font.
        let (mixed_fonts, mixed) = shape_all(&["Ada".to_owned(), "नई".to_owned()]);
        let mixed_refs: Vec<&[u8]> = mixed_fonts.iter().map(Vec::as_slice).collect();
        let face = Face::shaped(
            &Shaped {
                fonts: &mixed_refs,
                lines: &mixed,
            },
            false,
        )
        .unwrap();
        assert_ne!(face.line_cap_height(0), face.line_cap_height(1));

        // Lines or widths that don't match the answers are refused.
        let one = shape_all(&lines[..1]).1;
        let fewer = ShapedAnswers {
            lines: Some(Shaped {
                fonts: &refs,
                lines: &one,
            }),
            ..answers
        };
        assert_eq!(
            fill_form_shaped(&pdf, &values, true, &fewer),
            Err(Error::BadRequest)
        );
        let none = ShapedAnswers {
            lines: None,
            ..answers
        };
        assert_eq!(
            fill_form_shaped(&pdf, &values, true, &none),
            Err(Error::BadRequest)
        );
        let other = shape_all(&pieces[1..]).1;
        assert_eq!(
            fill_lines(&pdf, &values, true, &other),
            Err(Error::BadRequest)
        );
    }

    #[test]
    fn shrinks_a_word_that_cannot_break_to_fit() {
        let pdf = files(custom(
            "/DA (/Helv 0 Tf 0 g)",
            &["<< /FT /Tx /Ff 4096 /T (notes) /Type /Annot /Subtype /Widget /Rect [10 100 110 200] >>"],
        ));
        let values = [("notes", "والمستشفياتوالمستشفيات")];
        let pieces = fill_pieces(&pdf, &values, false).unwrap();
        let (_, measured) = shape_all(&pieces);
        let lines = fill_lines(&pdf, &values, false, &measured).unwrap();
        assert_eq!(lines, [values[0].1]);
        let (fonts, shaped) = shape_all(&lines);
        let refs: Vec<&[u8]> = fonts.iter().map(Vec::as_slice).collect();
        let answers = ShapedAnswers {
            pieces: &measured,
            lines: Some(Shaped {
                fonts: &refs,
                lines: &shaped,
            }),
        };
        let out = fill_form_shaped(&pdf, &values, false, &answers).unwrap();
        let text = String::from_utf8_lossy(&out);
        let size: f32 = text
            .split(" Tf")
            .next()
            .and_then(|before| before.rsplit(' ').next())
            .unwrap()
            .parse()
            .unwrap();
        // One line fits the height at 12 pt, but not the width.
        assert!((MIN_SIZE..12.0).contains(&size), "{size}");
    }

    #[test]
    fn puts_a_cluster_in_each_comb_cell_unless_letters_join() {
        let pdf = files(custom(
            "/DA (/Helv 10 Tf 0 g)",
            &["<< /FT /Tx /Ff 16777216 /MaxLen 8 /T (code) /Type /Annot /Subtype /Widget /Rect [10 50 190 70] >>"],
        ));
        let lines = |value: &str| {
            let values = [("code", value)];
            let pieces = fill_pieces(&pdf, &values, false).unwrap();
            fill_lines(&pdf, &values, false, &shape_all(&pieces).1).unwrap()
        };
        assert_eq!(lines("สวัสดี"), ["ส", "วั", "ส", "ดี"]);
        // Plain, a character per cell, as viewers draw them.
        assert_eq!(cells("O’Neil", false).len(), 6);
        assert_eq!(cells("“A”", true), ["“", "A", "”"]);
        assert_eq!(cells("ក្កក", true), ["ក្ក", "ក"]);
        // Kana keep their cells too (the CJK fonts are cut at build time).
        assert!(breakable("ヤマダ"));
        assert_eq!(cells("ヤマダ", true), ["ヤ", "マ", "ダ"]);
        assert_eq!(lines("مرحبا"), ["مرحبا"]);
    }

    #[test]
    fn breaks_shaped_text_without_spaces_and_keeps_comb_cells() {
        let pdf = files(custom(
            "/DA (/Helv 10 Tf 0 g)",
            &[
                "<< /FT /Tx /Ff 4096 /T (notes) /Type /Annot /Subtype /Widget /Rect [10 100 110 300] >>",
                "<< /FT /Tx /Ff 16777216 /MaxLen 9 /T (code) /Type /Annot /Subtype /Widget /Rect [10 50 190 70] >>",
            ],
        ));
        let thai = "สวัสดีครับยินดีต้อนรับสู่แบบฟอร์มนี้".repeat(3);
        let values = [("notes", thai.as_str()), ("code", "123456789")];
        let pieces = fill_pieces(&pdf, &values, false).unwrap();
        let (_, measured) = shape_all(&pieces);
        let lines = fill_lines(&pdf, &values, false, &measured).unwrap();
        // Thai, written without spaces, breaks between clusters in its
        // 100 point box: no mark starts a line.
        let (wrapped, cells) = lines.split_at(lines.len() - 9);
        assert!(wrapped.len() > 2, "{lines:?}");
        assert_eq!(wrapped.concat(), thai);
        for line in wrapped {
            let first = line.chars().next().unwrap();
            assert!(!matches!(u32::from(first), 0xE30..=0xE3A | 0xE45..=0xE4E));
        }
        // The plain comb answer keeps a digit per cell.
        assert_eq!(cells, ["1", "2", "3", "4", "5", "6", "7", "8", "9"]);
        let (fonts, shaped) = shape_all(&lines);
        let refs: Vec<&[u8]> = fonts.iter().map(Vec::as_slice).collect();
        let answers = ShapedAnswers {
            pieces: &measured,
            lines: Some(Shaped {
                fonts: &refs,
                lines: &shaped,
            }),
        };
        qpdf_check(&fill_form_shaped(&pdf, &values, false, &answers).unwrap());
        // Words of joining scripts aren't broken.
        assert_eq!(clusters("ab\u{301}c"), ["a", "b\u{301}", "c"]);
        assert_eq!(clusters("เก"), ["เก"]);
        assert_eq!(clusters("กา"), ["กา"]);
        assert_eq!(clusters("「表」。"), ["「表」。"]);
        assert_eq!(clusters("“你”…人々"), ["“你”…", "人々"]);
        assert_eq!(clusters("申请"), ["申", "请"]);
        assert!(breakable("สวัสดี") && breakable("中文") && !breakable("نموذج"));
    }

    #[test]
    fn wraps_tabs_and_windows_line_breaks() {
        let face = Face::for_text("", false, None).unwrap();
        let lines = wrap(&Measure::Face(&face), "Item\tQty\r\nApples\t3", 10.0, 500.0);
        assert_eq!(lines, ["Item Qty", "Apples 3"]);
    }

    #[test]
    fn skips_a_malformed_option() {
        let pdf = custom(
            "",
            &["<< /FT /Ch /Ff 131072 /T (c) /Opt [[(a) (A)] [] [/x] [(b) (B)]] /Subtype /Widget /Rect [0 0 50 20] >>"],
        );
        let fields = form_fields(&files(pdf)).unwrap();
        assert!(fields[0].options.len() == 2 && fields[0].options.contains(&"B".to_string()));
    }

    #[test]
    fn locking_removes_widgets_of_unread_fields() {
        let pdf = custom(
            "",
            &[
                "<< /FT /Tx /T (a) /Subtype /Widget /Rect [0 0 50 20] >>",
                "<< /T (odd) /Subtype /Widget /Rect [0 30 50 50] >>",
            ],
        );
        let out = fill_form(&files(pdf), &[("a", "x")], true, None).unwrap();
        qpdf_check(&out);
        assert!(!String::from_utf8_lossy(&out).contains("/Widget"));
    }

    #[test]
    fn keeps_state_names_that_are_not_utf8() {
        let pdf = custom(
            "",
            &["<< /FT /Btn /T (ok) /V /Off /AS /Off /Subtype /Widget /Rect [0 0 12 12] /AP << /N << /S#ED 5 0 R /Off 5 0 R >> >> >>"],
        );
        let fields = form_fields(&files(pdf.clone())).unwrap();
        assert_eq!(fields[0].options, ["S\u{ed}"]);
        let out = fill_form(&files(pdf), &[("ok", "S\u{ed}")], false, None).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("/AS/S#ED"));
    }

    #[test]
    fn ticks_a_check_box_without_appearances() {
        let pdf = custom(
            "",
            &["<< /FT /Btn /T (ok) /Subtype /Widget /Rect [0 0 12 12] >>"],
        );
        assert_eq!(
            form_fields(&files(pdf.clone())).unwrap()[0].options,
            ["Yes"]
        );
        let out = fill_form(&files(pdf.clone()), &[("ok", "Yes")], false, None).unwrap();
        qpdf_check(&out);
        assert!(String::from_utf8_lossy(&out).contains("/NeedAppearances true"));
        let out = fill_form(&files(pdf), &[("ok", "Yes")], true, None).unwrap();
        qpdf_check(&out);
        assert!(
            String::from_utf8_lossy(&out).contains(" l\n"),
            "a drawn tick"
        );
    }

    #[test]
    fn drops_the_rich_value() {
        let pdf = custom(
            "",
            &["<< /FT /Tx /Ff 33554432 /T (r) /V (Old) /RV (<body>Old</body>) /Subtype /Widget /Rect [0 0 90 20] >>"],
        );
        let out = fill_form(&files(pdf), &[("r", "New")], false, None).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(!text.contains("/RV"));
        assert!(text.contains("(New)"));
    }

    #[test]
    fn removes_xfa_from_a_form_in_the_catalog() {
        let pdf = custom(
            "/XFA [(x) 1 0 R]",
            &["<< /FT /Tx /T (a) /Subtype /Widget /Rect [0 0 50 20] >>"],
        );
        let out = fill_form(&files(pdf), &[("a", "x")], false, None).unwrap();
        qpdf_check(&out);
        assert!(!String::from_utf8_lossy(&out).contains("/XFA"));
    }

    #[test]
    fn locking_draws_answers_stored_without_appearances() {
        let pdf = custom(
            "/NeedAppearances true",
            &["<< /FT /Tx /T (n) /V (Jane Doe) /Subtype /Widget /Rect [0 0 120 20] >>"],
        );
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        assert!(String::from_utf8_lossy(&out).contains("(Jane Doe) Tj"));
    }

    fn liberation() -> Vec<u8> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../web/src/platform/fonts/liberation-sans-regular-ext.woff");
        std::fs::read(path).unwrap()
    }

    #[test]
    fn locking_asks_for_the_font_of_stored_answers() {
        let pdf = files(custom(
            "/NeedAppearances true",
            &[
                "<< /FT /Tx /T (n) /V <FEFF041804320430043D> /Subtype /Widget /Rect [0 0 120 20] >>",
                "<< /FT /Btn /T (ok) /Subtype /Widget /Rect [0 30 12 42] >>",
            ],
        ));
        let values = [("ok", "Yes")];
        assert_eq!(fill_font(&pdf, &values, false), Ok(None));
        let font = fill_font(&pdf, &values, true).unwrap();
        assert_eq!(font, Some("liberation-sans-regular-ext"));
        // Without it, the answer would be lost: refused instead.
        assert_eq!(fill_form(&pdf, &values, true, None), Err(Error::BadRequest));
        let out = fill_form(&pdf, &values, true, Some(&liberation())).unwrap();
        qpdf_check(&out);
        assert!(String::from_utf8_lossy(&out).contains("/ToUnicode"));
    }

    #[test]
    fn draws_tabs_as_spaces_for_the_font() {
        let pdf = files(form_pdf());
        let src = pdf.open(0).unwrap();
        let nodes = read(&src);
        let plan = Plan::new(&src, &nodes, &[("notes", "a\tb\nc")], false).unwrap();
        assert_eq!(plan.text(), "a bc");
    }

    #[test]
    fn fills_every_field_of_a_name() {
        let pdf = custom(
            "",
            &[
                "<< /FT /Tx /T (d) /Subtype /Widget /Rect [0 0 90 20] >>",
                "<< /FT /Tx /T (d) /Subtype /Widget /Rect [0 30 90 50] >>",
            ],
        );
        let out = fill_form(&files(pdf), &[("d", "2026-12-25")], false, None).unwrap();
        let fields = form_fields(&files(out)).unwrap();
        assert!(fields.iter().all(|f| f.value == "2026-12-25"));
        assert_eq!(fields.len(), 2);
    }

    #[test]
    fn radio_buttons_without_appearances_keep_apart() {
        let pdf = custom(
            "",
            &[
                "<< /FT /Btn /Ff 49152 /T (r) /V /A /Kids [5 0 R 6 0 R] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [0 0 12 12] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [20 0 32 12] >>",
            ],
        );
        let fields = form_fields(&files(pdf.clone())).unwrap();
        assert_eq!(fields[0].options, ["0", "1"]);
        let out = fill_form(&files(pdf), &[("r", "1")], true, None).unwrap();
        qpdf_check(&out);
        // One dot: a filled circle path.
        assert_eq!(String::from_utf8_lossy(&out).matches(" c\n").count(), 4);
    }

    #[test]
    fn locking_redraws_appearances_that_need_the_form_fonts() {
        let pdf = custom_with(
            "/DR << /Font << /Helv << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>",
            &["<< /FT /Tx /T (n) /V (Old answer) /Subtype /Widget /Rect [0 0 120 20] /AP << /N 5 0 R >> >>"],
            "BT /Helv 10 Tf 2 5 Td (Old answer) Tj ET",
        );
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("/F0 12 Tf") || text.contains("/F0"),
            "drawn anew in its own font"
        );
        assert!(text.contains("(Old answer) Tj"));
    }

    #[test]
    fn locking_draws_a_tick_stored_only_in_the_value() {
        let pdf = custom(
            "",
            &["<< /FT /Btn /T (ok) /V /Yes /Subtype /Widget /Rect [0 0 12 12] >>"],
        );
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        assert!(
            String::from_utf8_lossy(&out).contains(" l\n"),
            "a drawn tick"
        );
    }

    #[test]
    fn locking_redraws_a_cleared_answer_when_appearances_are_stale() {
        let pdf = custom_with(
            "/NeedAppearances true",
            &["<< /FT /Tx /T (n) /V () /Subtype /Widget /Rect [0 0 120 20] /AP << /N 5 0 R >> >>"],
            "BT 2 5 Td (Old answer) Tj ET",
        );
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        assert!(!String::from_utf8_lossy(&out).contains("Old answer"));
    }

    #[test]
    fn radio_fallback_states_avoid_named_ones() {
        let pdf = custom(
            "",
            &[
                "<< /FT /Btn /Ff 49152 /T (r) /Kids [5 0 R 6 0 R] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [0 0 12 12] /AS /Off >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [20 0 32 12] /AS /Off /AP << /N << /0 7 0 R /Off 7 0 R >> >> >>",
            ],
        );
        let fields = form_fields(&files(pdf.clone())).unwrap();
        assert_eq!(fields[0].options, ["1", "0"]);
        let out = fill_form(&files(pdf), &[("r", "0")], false, None).unwrap();
        assert_eq!(String::from_utf8_lossy(&out).matches("/AS/0").count(), 1);
    }

    #[test]
    fn finds_content_that_needs_resources() {
        for content in [
            "/F1 9 Tf",
            "/Im0 Do",
            "/GS0 gs",
            "/Sh0 sh",
            "/CS0 cs",
            "/P0 scn",
            "/OC /MC0 BDC",
        ] {
            assert!(missing_resource(content.as_bytes(), None), "{content}");
        }
        for content in ["0 g 0 0 5 5 re f", "/DeviceRGB cs 1 0 0 scn", "/Tx BMC EMC"] {
            assert!(!missing_resource(content.as_bytes(), None), "{content}");
        }
    }

    #[test]
    fn fills_a_list_box_that_takes_several() {
        let pdf = custom(
            "",
            &["<< /FT /Ch /Ff 2097152 /T (l) /Opt [(a) (b) (c)] /V [(a) (c)] /I [0 2] /Subtype /Widget /Rect [0 0 90 60] >>"],
        );
        let field = &form_fields(&files(pdf.clone())).unwrap()[0];
        assert!(field.multi_select);
        assert_eq!(field.value, "a\nc");
        let out = fill_form(&files(pdf), &[("l", "b\nc")], false, None).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("/I[1 2]") || text.contains("/I [1 2]"),
            "positions"
        );
        assert_eq!(form_fields(&files(out)).unwrap()[0].value, "b\nc");
    }

    #[test]
    fn counts_list_box_separators_for_the_font() {
        let pdf = files(custom(
            "",
            &["<< /FT /Ch /Ff 2097152 /T (l) /Opt [<FEFF04100434043E> <FEFF0411043E0431>] /Subtype /Widget /Rect [0 0 90 60] >>"],
        ));
        let src = pdf.open(0).unwrap();
        let nodes = read(&src);
        let plan = Plan::new(&src, &nodes, &[("l", "Адо\nБоб")], false).unwrap();
        assert_eq!(plan.text(), "Адо, Боб");
    }

    #[test]
    fn drops_nul_from_names() {
        let pdf = custom(
            "",
            &["<< /FT /Tx /T (name\\000) /Subtype /Widget /Rect [0 0 90 20] >>"],
        );
        let fields = form_fields(&files(pdf.clone())).unwrap();
        assert_eq!(fields[0].name, "name");
        let out = fill_form(&files(pdf), &[("name", "Ada")], false, None).unwrap();
        assert_eq!(form_fields(&files(out)).unwrap()[0].value, "Ada");
    }

    #[test]
    fn no_longer_claims_pdfa() {
        let xmp = "<x:xmpmeta><pdfaid:part>2</pdfaid:part></x:xmpmeta>";
        let catalog = "<< /Type /Catalog /Pages 2 0 R /Metadata 5 0 R /OutputIntents [] /AcroForm << /Fields [4 0 R] >> >>";
        let metadata = format!(
            "<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream",
            xmp.len()
        );
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [4 0 R] >>",
                "<< /FT /Tx /T (a) /Subtype /Widget /Rect [0 0 90 20] >>",
                &metadata,
            ],
            &[],
        );
        for lock in [false, true] {
            let out = fill_form(&files(pdf.clone()), &[("a", "x")], lock, None).unwrap();
            qpdf_check(&out);
            let text = String::from_utf8_lossy(&out);
            assert!(
                !text.contains("/OutputIntents") && !text.contains("pdfaid"),
                "lock {lock}"
            );
        }
    }

    #[test]
    fn locking_redraws_appearances_whose_resources_lack_the_font() {
        // Object 5 is the appearance: its dictionary is built here, as
        // `custom_with` writes a stream without resources.
        let content = "BT /Helv 10 Tf 2 5 Td (Jane) Tj ET";
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>";
        let stream = format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 90 20] /Resources << /ProcSet [/PDF /Text] >> /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [4 0 R] >>",
                "<< /FT /Tx /T (n) /V (Jane) /Subtype /Widget /Rect [0 0 90 20] /AP << /N 5 0 R >> >>",
                &stream,
            ],
            &[],
        );
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("/F0"), "drawn anew in a font of its own");
        assert!(!text.contains("/Helv 10 Tf"));
    }

    #[test]
    fn finds_widgets_below_an_unnamed_kid() {
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>";
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [6 0 R 7 0 R] >>",
                "<< /FT /Tx /T (addr) /Kids [5 0 R] >>",
                "<< /Parent 4 0 R /Kids [6 0 R 7 0 R] >>",
                "<< /Parent 5 0 R /Subtype /Widget /Rect [0 0 90 20] >>",
                "<< /Parent 5 0 R /Subtype /Widget /Rect [0 30 90 50] >>",
            ],
            &[],
        );
        let fields = form_fields(&files(pdf.clone())).unwrap();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "addr");
        assert_eq!(fields[0].widgets.len(), 2);
        let out = fill_form(&files(pdf), &[("addr", "1 Main St")], false, None).unwrap();
        qpdf_check(&out);
        assert_eq!(
            String::from_utf8_lossy(&out)
                .matches("(1 Main St) Tj")
                .count(),
            2
        );
    }

    #[test]
    fn sets_the_value_on_the_named_field() {
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>";
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [6 0 R] >>",
                "<< /FT /Ch /T (c) /Opt [(A) (B)] /V (A) /Kids [5 0 R] >>",
                "<< /Parent 4 0 R /Kids [6 0 R] >>",
                "<< /Parent 5 0 R /Subtype /Widget /Rect [0 0 90 20] >>",
            ],
            &[],
        );
        let out = fill_form(&files(pdf.clone()), &[("c", "")], false, None).unwrap();
        assert_eq!(form_fields(&files(out)).unwrap()[0].value, "");
        let out = fill_form(&files(pdf), &[("c", "B")], false, None).unwrap();
        qpdf_check(&out);
        assert_eq!(form_fields(&files(out)).unwrap()[0].value, "B");
    }

    #[test]
    fn writes_a_shared_value_once() {
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>";
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [5 0 R 7 0 R] >>",
                "<< /FT /Tx /T (a) /Kids [5 0 R 6 0 R] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [0 0 90 20] >>",
                "<< /Parent 4 0 R /Kids [7 0 R] >>",
                "<< /Parent 6 0 R /Subtype /Widget /Rect [0 30 90 50] >>",
            ],
            &[],
        );
        let out = fill_form(&files(pdf), &[("a", "x")], false, None).unwrap();
        qpdf_check(&out);
        assert_eq!(String::from_utf8_lossy(&out).matches("/V(x)").count(), 1);
    }

    #[test]
    fn locking_redraws_appearances_that_are_not_forms() {
        let content = "BT 2 5 Td (Jane) Tj ET";
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>";
        let stream = format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [4 0 R] >>",
                "<< /FT /Tx /T (n) /V (Jane) /Subtype /Widget /Rect [0 0 90 20] /AP << /N 5 0 R >> >>",
                &stream,
            ],
            &[],
        );
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        // Drawn anew: the old stream isn't referenced by the overlay.
        assert!(text.contains("/F0"));
    }

    #[test]
    fn locking_leaves_out_screen_only_buttons() {
        let pdf = custom(
            "",
            &[
                "<< /FT /Btn /Ff 65536 /T (print) /Subtype /Widget /Rect [0 0 50 20] /AP << /N 6 0 R >> >>",
                "<< /FT /Tx /T (a) /V (x) /Subtype /Widget /Rect [0 30 50 50] >>",
            ],
        );
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("/W0 Do") && !text.contains("/W1 Do"),
            "only the answer"
        );
    }

    #[test]
    fn hidden_fields_need_no_font_to_lock() {
        let pdf = files(custom(
            "/NeedAppearances true",
            &[
                "<< /FT /Tx /T (h) /F 2 /V <FEFF0645> /Subtype /Widget /Rect [0 0 50 20] >>",
                "<< /FT /Tx /T (a) /Subtype /Widget /Rect [0 30 50 50] >>",
            ],
        ));
        assert_eq!(fill_font(&pdf, &[("a", "x")], true), Ok(None));
        let out = fill_form(&pdf, &[("a", "x")], true, None).unwrap();
        qpdf_check(&out);
        // Listed, but without a place on the page.
        let fields = form_fields(&pdf).unwrap();
        let w = |i: usize| fields.get(i).and_then(|f| f.widgets.first()).unwrap();
        assert!(w(0).hidden && w(0).view == [0.0; 4]);
        assert!(!w(1).hidden && w(1).view[2] == 50.0);
    }

    #[test]
    fn clears_a_value_below_the_named_field() {
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>";
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [6 0 R] >>",
                "<< /FT /Tx /T (addr) /Kids [5 0 R] >>",
                "<< /Parent 4 0 R /V (old) /Kids [6 0 R] >>",
                "<< /Parent 5 0 R /Subtype /Widget /Rect [0 0 90 20] >>",
            ],
            &[],
        );
        let out = fill_form(&files(pdf), &[("addr", "new")], false, None).unwrap();
        qpdf_check(&out);
        assert_eq!(form_fields(&files(out)).unwrap()[0].value, "new");
    }

    #[test]
    fn walks_fields_from_their_roots() {
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 4 0 R] >> >>";
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [5 0 R] >>",
                "<< /FT /Tx /T (addr) /Kids [5 0 R] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [0 0 90 20] >>",
            ],
            &[],
        );
        let fields = form_fields(&files(pdf)).unwrap();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "addr");
        assert_eq!(fields[0].widgets.len(), 1);
    }

    #[test]
    fn marks_signed_fields() {
        let pdf = custom(
            "",
            &[
                "<< /FT /Sig /T (s) /V << /Type /Sig >> /Subtype /Widget /Rect [0 0 90 20] >>",
                "<< /FT /Sig /T (t) /Subtype /Widget /Rect [0 30 90 50] >>",
            ],
        );
        let fields = form_fields(&files(pdf)).unwrap();
        assert_eq!(fields[0].value, "signed");
        assert_eq!(fields[1].value, "");
    }

    #[test]
    fn drops_needs_rendering_with_xfa() {
        let catalog = "<< /Type /Catalog /Pages 2 0 R /NeedsRendering true /AcroForm << /Fields [4 0 R] /XFA [(x) 5 0 R] >> >>";
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [4 0 R] >>",
                "<< /FT /Tx /T (a) /Subtype /Widget /Rect [0 0 90 20] >>",
                "<< /Length 0 >>\nstream\n\nendstream",
            ],
            &[],
        );
        for lock in [false, true] {
            let out = fill_form(&files(pdf.clone()), &[("a", "x")], lock, None).unwrap();
            qpdf_check(&out);
            assert!(
                !String::from_utf8_lossy(&out).contains("NeedsRendering"),
                "lock {lock}"
            );
        }
    }

    fn page_with(objects: &[&str], annots: &str, fields: &str) -> Vec<u8> {
        let catalog =
            format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{fields}] >> >>");
        let page =
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [{annots}] >>");
        let mut all = vec![
            catalog.as_str(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            page.as_str(),
        ];
        all.extend_from_slice(objects);
        build(&all, &[])
    }

    #[test]
    fn walks_kids_listed_without_their_parent() {
        let pdf = page_with(
            &[
                "<< /FT /Btn /Ff 49152 /T (r) /Kids [5 0 R 6 0 R] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [0 0 12 12] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [20 0 32 12] >>",
            ],
            "5 0 R 6 0 R",
            "5 0 R 6 0 R",
        );
        let fields = form_fields(&files(pdf)).unwrap();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "r");
        assert_eq!(fields[0].widgets.len(), 2);
    }

    #[test]
    fn locking_keeps_widgets_it_cannot_draw() {
        // A signature whose appearance uses a font only the form has.
        let content = "BT /Helv 9 Tf (Signed) Tj ET";
        let stream = format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 90 20] /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        let pdf = page_with(
            &["<< /FT /Sig /T (s) /V << >> /Subtype /Widget /F 4 /Rect [0 0 90 20] /AP << /N 5 0 R >> >>", &stream],
            "4 0 R",
            "4 0 R",
        );
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        // Kept, with what's left of the form.
        assert!(text.contains("/Widget") && text.contains("/AcroForm"));
    }

    #[test]
    fn inline_properties_need_no_resources() {
        assert!(!missing_resource(
            b"/Span << /Lang (en-US) >> BDC 0 g EMC",
            None
        ));
        assert!(!missing_resource(
            b"/Artifact <</Type /Pagination>>BDC EMC",
            None
        ));
        assert!(missing_resource(b"/OC /MC0 BDC EMC", None));
    }

    #[test]
    fn reads_a_button_shown_on_without_a_value() {
        let pdf = custom(
            "",
            &["<< /FT /Btn /T (agree) /AS /Yes /AP << /N << /Yes 5 0 R /Off 5 0 R >> >> /Subtype /Widget /Rect [0 0 12 12] >>"],
        );
        assert_eq!(form_fields(&files(pdf)).unwrap()[0].value, "Yes");
    }

    #[test]
    fn clears_values_all_the_way_to_the_named_field() {
        let pdf = page_with(
            &[
                "<< /FT /Tx /T (a) /Kids [5 0 R] >>",
                "<< /Parent 4 0 R /V (old) /Kids [6 0 R] >>",
                "<< /Parent 5 0 R /Kids [7 0 R] >>",
                "<< /Parent 6 0 R /Subtype /Widget /Rect [0 0 90 20] >>",
            ],
            "7 0 R",
            "4 0 R",
        );
        let out = fill_form(&files(pdf), &[("a", "new")], false, None).unwrap();
        qpdf_check(&out);
        assert_eq!(form_fields(&files(out)).unwrap()[0].value, "new");
    }

    #[test]
    fn locking_draws_buttons_whose_appearance_needs_the_form() {
        let content = "BT /ZaDb 9 Tf (4) Tj ET";
        let on = format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 12 12] /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        let pdf = page_with(
            &[
                "<< /FT /Btn /T (agree) /V /Off /AS /Off /Subtype /Widget /Rect [0 0 12 12] /AP << /N << /Yes 5 0 R >> >> >>",
                &on,
            ],
            "4 0 R",
            "4 0 R",
        );
        let out = fill_form(&files(pdf), &[("agree", "Yes")], true, None).unwrap();
        qpdf_check(&out);
        // Its appearance needs the form's font, so a tick is drawn instead.
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains(" l\n") && !text.contains("/AS/Off"));
    }

    #[test]
    fn fills_a_radio_group_split_by_an_unnamed_node() {
        let pdf = page_with(
            &[
                "<< /FT /Btn /Ff 49152 /T (g) /Kids [5 0 R 6 0 R] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [0 0 12 12] /AS /Off /AP << /N << /A 8 0 R /Off 8 0 R >> >> >>",
                "<< /Parent 4 0 R /Kids [7 0 R] >>",
                "<< /Parent 6 0 R /Subtype /Widget /Rect [20 0 32 12] /AS /Off /AP << /N << /B 8 0 R /Off 8 0 R >> >> >>",
                "<< /Type /XObject /Subtype /Form /BBox [0 0 12 12] /Length 0 >>\nstream\n\nendstream",
            ],
            "5 0 R 7 0 R",
            "4 0 R",
        );
        let fields = form_fields(&files(pdf.clone())).unwrap();
        assert_eq!(fields.len(), 1);
        assert!(fields[0].options.len() == 2 && fields[0].options.contains(&"B".to_string()));
        let out = fill_form(&files(pdf), &[("g", "B")], false, None).unwrap();
        qpdf_check(&out);
        assert_eq!(form_fields(&files(out)).unwrap()[0].value, "B");
    }

    #[test]
    fn checks_nested_forms_for_resources() {
        let pdf = files(page_with(
            &[
                "<< /XObject << /FRM 5 0 R >> >>",
                "<< /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Length 13 >>\nstream\n/Helv 9 Tf Q\nendstream",
                "<< /XObject << /FRM 7 0 R >> >>",
                "<< /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Length 5 >>\nstream\n0 g f\nendstream",
            ],
            "",
            "",
        ));
        let src = pdf.open(0).unwrap();
        let held = |n| {
            src.xref()
                .get::<Dict<'_>>(ObjectIdentifier::new(n, 0))
                .unwrap()
        };
        assert!(missing_resource(b"/FRM Do", Some(&held(4))));
        assert!(!missing_resource(b"/FRM Do", Some(&held(6))));
    }

    #[test]
    fn numbers_split_radio_buttons_apart() {
        let pdf = page_with(
            &[
                "<< /FT /Btn /Ff 49152 /T (g) /Kids [5 0 R 6 0 R] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [0 0 12 12] >>",
                "<< /Parent 4 0 R /Kids [7 0 R] >>",
                "<< /Parent 6 0 R /Subtype /Widget /Rect [20 0 32 12] >>",
            ],
            "5 0 R 7 0 R",
            "4 0 R",
        );
        let fields = form_fields(&files(pdf.clone())).unwrap();
        assert_eq!(fields[0].options.len(), 2);
        let first = fields[0].options[0].clone();
        let out = fill_form(&files(pdf), &[("g", &first)], true, None).unwrap();
        qpdf_check(&out);
        assert_eq!(
            String::from_utf8_lossy(&out).matches(" c\n").count(),
            4,
            "one dot"
        );
    }

    #[test]
    fn images_need_no_resources_of_their_own() {
        let pdf = files(page_with(
            &[
                "<< /XObject << /Im0 5 0 R >> >>",
                "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 9 >>\nstream\n/F1 9 Tf\nendstream",
            ],
            "",
            "",
        ));
        let src = pdf.open(0).unwrap();
        let held = src
            .xref()
            .get::<Dict<'_>>(ObjectIdentifier::new(4, 0))
            .unwrap();
        assert!(!missing_resource(b"/Im0 Do", Some(&held)));
    }

    #[test]
    fn numbers_fallbacks_off_named_states_in_later_parts() {
        let pdf = page_with(
            &[
                "<< /FT /Btn /Ff 49152 /T (g) /Kids [5 0 R 6 0 R] >>",
                "<< /Parent 4 0 R /Subtype /Widget /Rect [0 0 12 12] >>",
                "<< /Parent 4 0 R /Kids [7 0 R] >>",
                "<< /Parent 6 0 R /Subtype /Widget /Rect [20 0 32 12] /AP << /N << /0 8 0 R /Off 8 0 R >> >> >>",
                "<< /Type /XObject /Subtype /Form /BBox [0 0 12 12] /Length 0 >>\nstream\n\nendstream",
            ],
            "5 0 R 7 0 R",
            "4 0 R",
        );
        let fields = form_fields(&files(pdf)).unwrap();
        let mut on: Vec<_> = fields[0]
            .widgets
            .iter()
            .map(|w| w.on.clone().unwrap())
            .collect();
        on.dedup();
        assert_eq!(on.len(), 2, "{on:?}");
        assert!(on.contains(&"0".to_string()));
        assert_eq!(fields[0].options.len(), 2);
    }

    #[test]
    fn shrinks_automatic_multiline_text_to_fit() {
        let pdf = custom(
            "/DA (/Helv 0 Tf 0 g)",
            &["<< /FT /Tx /Ff 4096 /T (m) /Subtype /Widget /Rect [0 0 200 14] >>"],
        );
        let out = fill_form(&files(pdf), &[("m", "one\ntwo")], false, None).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        assert!(!text.contains(" 12 Tf"), "smaller than 12 pt");
        assert_eq!(text.matches(") Tj").count(), 2, "both lines");
    }

    #[test]
    fn fills_buttons_of_one_name_with_different_states() {
        let pdf = custom(
            "",
            &[
                "<< /FT /Btn /T (pay) /Subtype /Widget /Rect [0 0 12 12] /AP << /N << /Card 6 0 R /Off 6 0 R >> >> >>",
                "<< /FT /Btn /T (pay) /Subtype /Widget /Rect [20 0 32 12] /AP << /N << /Cash 6 0 R /Off 6 0 R >> >> >>",
            ],
        );
        let out = fill_form(&files(pdf), &[("pay", "Card")], false, None).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("/AS/Card") && text.contains("/AS/Off"));
    }

    #[test]
    fn asks_viewers_to_draw_a_state_without_appearance() {
        let pdf = custom(
            "",
            &["<< /FT /Btn /T (ok) /AS /Off /Subtype /Widget /Rect [0 0 12 12] /AP << /N << /Off 6 0 R >> >> >>"],
        );
        let out = fill_form(&files(pdf), &[("ok", "Yes")], false, None).unwrap();
        qpdf_check(&out);
        assert!(String::from_utf8_lossy(&out).contains("/NeedAppearances true"));
    }

    #[test]
    fn takes_read_only_fields_sent_back_as_they_are() {
        let pdf = files(custom(
            "",
            &[
                "<< /FT /Tx /Ff 1 /T (id) /V (A-17) /Subtype /Widget /Rect [0 0 90 20] >>",
                "<< /FT /Tx /T (name) /Subtype /Widget /Rect [0 30 90 50] >>",
            ],
        ));
        fill_form(&pdf, &[("id", "A-17"), ("name", "Ada")], false, None).unwrap();
        assert_eq!(
            fill_form(&pdf, &[("id", "B-1")], false, None),
            Err(Error::BadRequest)
        );
    }

    #[test]
    fn locking_keeps_the_form_resources_widgets_kept_need() {
        let content = "BT /Helv 9 Tf (Signed) Tj ET";
        let stream = format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 90 20] /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 6 0 R] /DR << /Font << /Helv 7 0 R >> >> /NeedAppearances true >> >>";
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [4 0 R 6 0 R] >>",
                "<< /FT /Sig /T (s) /V << >> /Subtype /Widget /F 4 /Rect [0 0 90 20] /AP << /N 5 0 R >> >>",
                &stream,
                "<< /FT /Tx /T (a) /Subtype /Widget /Rect [0 30 90 50] >>",
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            ],
            &[],
        );
        let out = fill_form(&files(pdf), &[("a", "x")], true, None).unwrap();
        qpdf_check(&out);
        let fields = form_fields(&files(out.clone())).unwrap();
        assert_eq!(fields.len(), 1, "only the signature stays a field");
        assert_eq!(fields[0].name, "s");
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("/DR") && !text.contains("NeedAppearances"));
    }

    #[test]
    fn reads_a_value_kept_as_a_stream() {
        let value = "A long answer";
        let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /NeedAppearances true >> >>";
        let stream = format!("<< /Length {} >>\nstream\n{value}\nendstream", value.len());
        let pdf = build(
            &[
                catalog,
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Annots [4 0 R] >>",
                "<< /FT /Tx /Ff 4096 /T (n) /V 5 0 R /Subtype /Widget /Rect [0 0 200 60] >>",
                &stream,
            ],
            &[],
        );
        assert_eq!(form_fields(&files(pdf.clone())).unwrap()[0].value, value);
        let out = fill_form(&files(pdf), &[], true, None).unwrap();
        qpdf_check(&out);
        assert!(String::from_utf8_lossy(&out).contains("(A long answer) Tj"));
    }

    #[test]
    fn password_text_needs_no_font() {
        let pdf = files(custom(
            "",
            &["<< /FT /Tx /Ff 8192 /T (p) /Subtype /Widget /Rect [0 0 90 20] >>"],
        ));
        assert_eq!(fill_font(&pdf, &[("p", "пароль")], false), Ok(None));
        let out = fill_form(&pdf, &[("p", "كلمة")], false, None).unwrap();
        qpdf_check(&out);
    }

    #[test]
    fn reads_default_appearance() {
        assert_eq!(parse_appearance(b"/Helv 0 Tf 0 g"), (0.0, vec![0.0]));
        assert_eq!(
            parse_appearance(b"0.5 0 1 rg /F1 9.5 Tf"),
            (9.5, vec![0.5, 0.0, 1.0])
        );
        assert_eq!(parse_appearance(b"/F1 Tf"), (0.0, vec![0.0]));
    }

    #[test]
    fn places_appearance_on_rect() {
        let m = place(
            IDENTITY,
            [0.0, 0.0, 10.0, 20.0],
            [100.0, 200.0, 120.0, 210.0],
        );
        assert_eq!(m, [2.0, 0.0, 0.0, 0.5, 100.0, 200.0]);
        // Turned a quarter: the box's 10 × 20 becomes 20 × 10.
        let m = place(
            [0.0, 1.0, -1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 10.0, 20.0],
            [0.0, 0.0, 20.0, 10.0],
        );
        assert_eq!(m, [1.0, 0.0, 0.0, 1.0, 20.0, 0.0]);
    }
}
