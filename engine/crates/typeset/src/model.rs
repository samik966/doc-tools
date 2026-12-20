//! The document to typeset: sections of paragraphs with resolved formatting.
//! Lengths are in points; nothing here knows about the source format.

use crate::font::FaceId;

/// A document: its sections, in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    pub sections: Vec<Section>,
    /// Written to the PDF's document information.
    pub title: Option<String>,
}

/// A run of pages with the same size and margins.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub page: PageSetup,
    /// Start on a new page. Otherwise the section continues the previous
    /// page when the page size matches.
    pub new_page: bool,
    pub blocks: Vec<Block>,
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
            tab_stop: 36.0,
        }
    }
}

/// A block-level element.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Paragraph),
}

/// A paragraph: inline content with paragraph formatting.
#[derive(Debug, Clone, PartialEq)]
pub struct Paragraph {
    pub style: ParagraphStyle,
    pub inlines: Vec<Inline>,
    /// Formatting of the paragraph mark: sets the height of an empty paragraph.
    pub mark: RunStyle,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Baseline {
    Normal,
    Superscript,
    Subscript,
}
