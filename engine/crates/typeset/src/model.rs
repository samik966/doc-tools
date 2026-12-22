//! The document to typeset: sections of paragraphs with resolved formatting.
//! Lengths are in points; nothing here knows about the source format.

use std::rc::Rc;

use crate::font::FaceId;

/// A document: its sections, in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    pub sections: Vec<Section>,
    /// Written to the PDF's document information.
    pub title: Option<String>,
    /// Link targets, referred to by [`RunStyle::link`].
    pub links: Vec<Link>,
    /// Image files, referred to by [`Picture::image`]; each is written once.
    pub images: Vec<ImageData>,
    /// Footnotes, referred to by [`Inline::Note`]: each goes at the foot
    /// of the page its reference lands on, continuing onto the next.
    pub footnotes: Vec<Vec<Block>>,
    /// Endnotes, with their marks: placed after the last section.
    pub endnotes: Vec<Block>,
}

impl Document {
    /// Every paragraph: the sections', the footnotes' and the endnotes'.
    pub fn paragraphs(&self) -> Vec<&Paragraph> {
        let mut out: Vec<&Paragraph> = self.sections.iter().flat_map(Section::paragraphs).collect();
        for blocks in self.footnotes.iter().chain([&self.endnotes]) {
            collect_paragraphs(blocks, &mut out);
        }
        out
    }
}

/// An image file's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageData {
    /// The file as stored: drawn if it is a JPEG or PNG that PDF can hold
    /// as is (see [`Document::undecoded`]), left out otherwise.
    Encoded(Vec<u8>),
    /// Decoded 8-bit RGB and optional alpha, each zlib-compressed.
    Samples {
        width: u32,
        height: u32,
        rgb: Vec<u8>,
        alpha: Option<Vec<u8>>,
    },
}

impl ImageData {
    pub fn as_image(&self) -> pdf_image::Image<'_> {
        match self {
            ImageData::Encoded(data) => pdf_image::Image::Encoded(data),
            ImageData::Samples {
                width,
                height,
                rgb,
                alpha,
            } => pdf_image::Image::Samples {
                width: *width,
                height: *height,
                rgb,
                alpha: alpha.as_deref(),
            },
        }
    }

    /// Bytes held.
    pub fn size(&self) -> usize {
        match self {
            ImageData::Encoded(data) => data.len(),
            ImageData::Samples { rgb, alpha, .. } => rgb.len() + alpha.as_ref().map_or(0, Vec::len),
        }
    }
}

impl Document {
    /// Indexes of the images PDF can't hold as they are (GIF, BMP, PNG with
    /// transparency, …), to be decoded into [`ImageData::Samples`]. Empty
    /// files, from missing parts, are left out.
    pub fn undecoded(&self) -> Vec<usize> {
        self.images
            .iter()
            .enumerate()
            .filter(|(_, image)| {
                matches!(image, ImageData::Encoded(data) if !data.is_empty() && !pdf_image::can_embed(data))
            })
            .map(|(i, _)| i)
            .collect()
    }
}

/// A picture as placed: an image drawn into a box, possibly cropped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picture {
    /// Index into [`Document::images`].
    pub image: usize,
    pub width: f32,
    pub height: f32,
    /// Fraction of the image cut off at each side; the rest fills the box.
    pub crop: Sides<f32>,
}

/// Where a picture outside the text flow goes. Text doesn't wrap around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub x: Offset,
    pub x_from: HFrom,
    pub y: Offset,
    pub y_from: VFrom,
    /// Drawn under the text and fills rather than over them.
    pub behind: bool,
}

/// A picture's place along one axis of the area it is positioned in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Offset {
    /// From the area's start (left or top).
    At(f32),
    Start,
    Center,
    End,
}

/// What a picture is positioned against horizontally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HFrom {
    Page,
    /// The text area between the left and right margins.
    Margin,
    /// The band between the page's left edge and the text area.
    LeftMargin,
    /// The band between the text area and the page's right edge.
    RightMargin,
}

/// What a picture is positioned against vertically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VFrom {
    Page,
    /// The text area between the top and bottom margins.
    Margin,
    /// The band between the page's top edge and the text area.
    TopMargin,
    /// The band between the text area and the page's bottom edge.
    BottomMargin,
    /// The top of the paragraph holding it, on the page.
    Paragraph,
    /// The top of the line holding it.
    Line,
}

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A web or mail address. Only `http`, `https` and `mailto` are written.
    Uri(String),
    /// A paragraph in the document, by one of its [`Paragraph::anchors`].
    Anchor(String),
}

/// A run of pages with the same size and margins.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub page: PageSetup,
    pub start: SectionStart,
    pub blocks: Vec<Block>,
    /// Shared between the sections that inherit them.
    pub headers: PerPage<Rc<[Block]>>,
    pub footers: PerPage<Rc<[Block]>>,
    pub numbering: PageNumbering,
}

impl Section {
    /// A section of `blocks` on pages set up as `page`, starting a new page,
    /// with no headers or footers.
    pub fn new(page: PageSetup, blocks: Vec<Block>) -> Section {
        Section {
            page,
            start: SectionStart::NewPage,
            blocks,
            headers: PerPage::default(),
            footers: PerPage::default(),
            numbering: PageNumbering::default(),
        }
    }

    /// Every paragraph: the body's, then the headers' and footers', with
    /// those in table cells.
    pub fn paragraphs(&self) -> Vec<&Paragraph> {
        let mut out = Vec::new();
        let parts = std::iter::once(&self.blocks[..])
            .chain(self.headers.all().map(|b| &b[..]))
            .chain(self.footers.all().map(|b| &b[..]));
        for blocks in parts {
            collect_paragraphs(blocks, &mut out);
        }
        out
    }
}

/// The paragraphs of `blocks`, those in table cells included.
pub fn collect_paragraphs<'a>(blocks: &'a [Block], out: &mut Vec<&'a Paragraph>) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => out.push(p),
            Block::Table(t) => {
                for cell in t.rows.iter().flat_map(|r| &r.cells) {
                    collect_paragraphs(&cell.blocks, out);
                }
            }
        }
    }
}

/// Where a section starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionStart {
    /// On the current page when the page size matches.
    Continuous,
    NewPage,
    /// On the next page with an odd / even number, leaving a blank page if needed.
    OddPage,
    EvenPage,
}

/// Something that varies by page, as a section's header or footer does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PerPage<T> {
    pub default: T,
    /// For the section's first page, when it differs.
    pub first: Option<T>,
    /// For even-numbered pages, when they differ.
    pub even: Option<T>,
}

impl<T> PerPage<T> {
    /// The value for a page: the section's first, or one numbered `number`.
    pub fn for_page(&self, first: bool, number: u32) -> &T {
        match (&self.first, &self.even) {
            (Some(value), _) if first => value,
            (_, Some(value)) if number % 2 == 0 => value,
            _ => &self.default,
        }
    }

    pub fn map<U>(&self, mut f: impl FnMut(&T) -> U) -> PerPage<U> {
        PerPage {
            default: f(&self.default),
            first: self.first.as_ref().map(&mut f),
            even: self.even.as_ref().map(&mut f),
        }
    }

    fn all(&self) -> impl Iterator<Item = &T> {
        std::iter::once(&self.default)
            .chain(self.first.as_ref())
            .chain(self.even.as_ref())
    }
}

/// How a section's pages are numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageNumbering {
    /// The first page's number; continues the previous section when `None`.
    pub start: Option<u32>,
    pub format: NumberFormat,
}

impl Default for PageNumbering {
    fn default() -> Self {
        PageNumbering {
            start: None,
            format: NumberFormat::Decimal,
        }
    }
}

/// How a number is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberFormat {
    Decimal,
    LowerRoman,
    UpperRoman,
    /// a, b, … z, aa, bb, …
    LowerLetter,
    UpperLetter,
}

impl NumberFormat {
    pub fn format(self, n: u32) -> String {
        match self {
            NumberFormat::Decimal => n.to_string(),
            NumberFormat::LowerRoman => roman(n).to_ascii_lowercase(),
            NumberFormat::UpperRoman => roman(n),
            NumberFormat::LowerLetter => letters(n).to_ascii_lowercase(),
            NumberFormat::UpperLetter => letters(n),
        }
    }
}

/// A, B, … Z, AA, BB, …: the letter repeats for each round of the alphabet,
/// at most 50 times.
fn letters(n: u32) -> String {
    if n == 0 {
        return String::new();
    }
    let letter = char::from(b'A' + ((n - 1) % 26) as u8);
    std::iter::repeat_n(letter, ((n - 1) / 26 + 1).min(50) as usize).collect()
}

/// Roman numerals; numbers past 3999 are written in decimal.
fn roman(n: u32) -> String {
    if n == 0 || n > 3999 {
        return n.to_string();
    }
    const PARTS: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    let mut rest = n;
    for (value, digits) in PARTS {
        while rest >= value {
            out.push_str(digits);
            rest -= value;
        }
    }
    out
}

/// Page size and margins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSetup {
    pub width: f32,
    pub height: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
    /// From the top edge to the header / from the bottom edge to the footer.
    pub header: f32,
    pub footer: f32,
    /// The body starts at `top` / ends at `bottom` even when the header or
    /// footer reaches past it (Word's negative page margins).
    pub top_fixed: bool,
    pub bottom_fixed: bool,
    /// Distance between default tab stops.
    pub tab_stop: f32,
}

impl Default for PageSetup {
    /// US Letter with 1 inch margins and half-inch tab stops, Word's defaults.
    fn default() -> Self {
        PageSetup {
            width: 612.0,
            height: 792.0,
            top: 72.0,
            right: 72.0,
            bottom: 72.0,
            left: 72.0,
            header: 36.0,
            footer: 36.0,
            top_fixed: false,
            bottom_fixed: false,
            tab_stop: 36.0,
        }
    }
}

/// A block-level element.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

/// A table: rows of cells on a grid of columns.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// Width of each grid column.
    pub columns: Vec<f32>,
    /// From the left edge of the text area to the table's left edge.
    pub indent: f32,
    /// Placement in the text area; `Left` uses `indent`, and `Justify`
    /// counts as `Left`.
    pub align: Align,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The cells that start in this row, left to right.
    pub cells: Vec<Cell>,
    pub height: RowHeight,
    /// Repeated at the top of each page the table continues on (leading
    /// rows only).
    pub header: bool,
    /// Moved whole to the next page rather than split.
    pub cant_split: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RowHeight {
    Auto,
    AtLeast(f32),
    Exact(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// The first grid column covered, and how many columns and rows.
    pub column: usize,
    pub span: usize,
    pub rows: usize,
    pub blocks: Vec<Block>,
    /// Space between the cell's edges and its content.
    pub padding: Sides<f32>,
    /// Borders on the cell's outer edges: the bottom one on its last row.
    pub borders: Sides<Option<Border>>,
    pub shading: Option<[u8; 3]>,
    pub valign: VAlign,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sides<T> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

/// A line along a cell edge, centred on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    pub width: f32,
    pub color: [u8; 3],
}

/// A paragraph: inline content with paragraph formatting.
#[derive(Debug, Clone, PartialEq)]
pub struct Paragraph {
    pub style: ParagraphStyle,
    pub inlines: Vec<Inline>,
    /// Formatting of the paragraph mark: sets the height of an empty paragraph.
    pub mark: RunStyle,
    /// Level in the document outline (0 is the top), for headings.
    pub outline: Option<u8>,
    /// Names links can point to.
    pub anchors: Vec<String>,
}

/// Paragraph formatting.
#[derive(Debug, Clone, PartialEq)]
pub struct ParagraphStyle {
    pub align: Align,
    pub indent_left: f32,
    pub indent_right: f32,
    /// Extra indent of the first line; negative for a hanging indent.
    pub first_line: f32,
    pub space_before: f32,
    pub space_after: f32,
    pub line: LineSpacing,
    /// Ignore the spacing between this paragraph and a neighbour with the
    /// same `style_id`.
    pub contextual_spacing: bool,
    /// Identifies the named style, for contextual spacing.
    pub style_id: Option<String>,
    pub page_break_before: bool,
    /// Avoid a single line of the paragraph alone at the top or bottom of a page.
    pub widow_control: bool,
    /// Keep on the same page as the next paragraph.
    pub keep_next: bool,
    /// Don't split across pages.
    pub keep_lines: bool,
    /// Custom tab stops, by position. Default stops follow the last one.
    pub tabs: Vec<TabStop>,
}

/// A custom tab stop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabStop {
    /// From the left edge of the text area.
    pub pos: f32,
    pub align: TabAlign,
    /// Drawn repeated across the tab's space, e.g. dots in a table of contents.
    pub leader: Option<char>,
}

/// Where text sits against a tab stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabAlign {
    Left,
    Center,
    Right,
    /// The first `.` sits on the stop.
    Decimal,
}

impl Default for ParagraphStyle {
    fn default() -> Self {
        ParagraphStyle {
            align: Align::Left,
            indent_left: 0.0,
            indent_right: 0.0,
            first_line: 0.0,
            space_before: 0.0,
            space_after: 0.0,
            line: LineSpacing::Multiple(1.0),
            contextual_spacing: false,
            style_id: None,
            page_break_before: false,
            widow_control: true,
            keep_next: false,
            keep_lines: false,
            tabs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    /// Stretch spaces to fill the line, except on the last line.
    Justify,
}

/// Height of a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineSpacing {
    /// A multiple of the natural height of the line's tallest font.
    Multiple(f32),
    Exact(f32),
    AtLeast(f32),
}

/// Inline content.
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String, RunStyle),
    /// Advance to the next tab stop.
    Tab(RunStyle),
    /// End the line here, but not the paragraph.
    LineBreak,
    /// Continue on a new page.
    PageBreak,
    /// A number filled in where the page is known.
    Field(Field, RunStyle),
    /// A picture in the line, its bottom on the baseline.
    Picture(Picture, RunStyle),
    /// A footnote reference: index into [`Document::footnotes`], and the
    /// mark shown, in its style.
    Note(usize, String, RunStyle),
    /// A picture at a fixed place on the page, drawn where its line is,
    /// with a link over it: an index into [`Document::links`].
    Float(Picture, Position, Option<usize>),
}

/// A field whose value depends on where it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub kind: FieldKind,
    /// The page numbering's format for a page number when `None`; decimal for counts.
    pub format: Option<NumberFormat>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// The page's number.
    Page,
    /// Pages in the document / in the section.
    Pages,
    SectionPages,
}

/// Character formatting.
#[derive(Debug, Clone, PartialEq)]
pub struct RunStyle {
    pub face: FaceId,
    /// Font size in points.
    pub size: f32,
    pub color: [u8; 3],
    pub underline: bool,
    pub strike: bool,
    pub baseline: Baseline,
    /// Background behind the text (highlight or shading).
    pub background: Option<[u8; 3]>,
    /// Extra space after each character, in points (negative condenses).
    pub char_spacing: f32,
    /// Index into [`Document::links`].
    pub link: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Baseline {
    Normal,
    Superscript,
    Subscript,
}
