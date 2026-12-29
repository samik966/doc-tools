//! Pictures: DrawingML (`w:drawing`) and VML (`w:pict`, `w:object`
//! previews) read into typeset pictures.
//!
//! A picture in the line stays in it. One that text wraps around goes on
//! a line of its own, aligned as placed: text doesn't flow beside it. One
//! behind or in front of the text keeps its position on the page.

use crate::styles::{decimal, number, universal};
use crate::xml::{Element, Ns};
use typeset::model::{HFrom, Offset, Picture, Position, Sides, VFrom, Wrap, WrapSide};

/// English Metric Units per point (ISO 29500 §20.1.2.1).
const EMU_PER_PT: f32 = 12_700.0;

/// A picture as the document places it; `image` is its relationship id.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn<'a> {
    pub image: &'a str,
    pub picture: Picture,
    pub place: Place,
    /// Relationship id of the picture's hyperlink.
    pub link: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// In the line.
    Inline,
    /// On a line of its own above the paragraph, at `x` across the area
    /// it is positioned in, with space above and below.
    Line {
        x: Offset,
        x_from: HFrom,
        space: (f32, f32),
    },
    /// At a fixed place, text not moved by it.
    Float(Position),
}

/// The picture a `w:drawing`, `w:pict` or `w:object` holds; `None` for
/// anything else drawn (a chart, a shape, a text box).
pub fn read(e: &Element) -> Option<Drawn<'_>> {
    if e.is(Ns::W, "drawing") {
        drawing(e)
    } else {
        vml(e)
    }
}

/// `e`'s child `name`, or the one in the fallback of an `mc:AlternateContent`
/// child, as Word 2010 writes `wp14` positions.
fn child_or_fallback<'e>(e: &'e Element, ns: Ns, name: &str) -> Option<&'e Element> {
    e.child(ns, name).or_else(|| {
        e.children_named(Ns::Mc, "AlternateContent")
            .filter_map(|a| a.child(Ns::Mc, "Fallback"))
            .find_map(|f| f.child(ns, name))
    })
}

fn emu(value: Option<&str>) -> Option<f32> {
    value.and_then(number).map(|v| v / EMU_PER_PT)
}

/// A `w:drawing`.
fn drawing(e: &Element) -> Option<Drawn<'_>> {
    let frame = e
        .elements()
        .find(|c| c.is(Ns::Wp, "inline") || c.is(Ns::Wp, "anchor"))?;
    let extent = frame.child(Ns::Wp, "extent")?;
    let (width, height) = (
        emu(extent.attr(Ns::None, "cx"))?,
        emu(extent.attr(Ns::None, "cy"))?,
    );
    let pic = frame
        .child(Ns::A, "graphic")
        .and_then(|g| g.child(Ns::A, "graphicData"))
        .and_then(|d| d.child(Ns::Pic, "pic"));
    let fill = pic.and_then(|p| p.child(Ns::Pic, "blipFill"));
    let image = fill
        .and_then(|f| f.child(Ns::A, "blip"))
        .and_then(|b| b.attr(Ns::R, "embed"))?;
    let crop = fill
        .and_then(|f| f.child(Ns::A, "srcRect"))
        .map(|r| {
            // Thousandths of a percent of the image; a percentage in Strict.
            let side = |name| {
                r.attr(Ns::None, name)
                    .map_or(0.0, |v| match v.strip_suffix('%') {
                        Some(percent) => decimal(percent).map_or(0.0, |p| p / 100.0),
                        None => number(v).map_or(0.0, |v| v / 100_000.0),
                    })
            };
            Sides {
                top: side("t"),
                right: side("r"),
                bottom: side("b"),
                left: side("l"),
            }
        })
        .unwrap_or_default();
    let link = frame
        .child(Ns::Wp, "docPr")
        .and_then(|d| d.child(Ns::A, "hlinkClick"))
        .and_then(|h| h.attr(Ns::R, "id"));
    let place = if frame.is(Ns::Wp, "inline") {
        Place::Inline
    } else {
        anchor(frame)
    };
    Some(Drawn {
        image,
        picture: Picture {
            image: 0,
            width,
            height,
            crop,
        },
        place,
        link,
    })
}

/// Where a `wp:anchor` puts its picture.
fn anchor(frame: &Element) -> Place {
    let axis = |name: &str| {
        let p = child_or_fallback(frame, Ns::Wp, name);
        let from = p
            .and_then(|p| p.attr(Ns::None, "relativeFrom"))
            .unwrap_or("");
        let offset = p
            .and_then(|p| {
                if let Some(o) = p.child(Ns::Wp, "posOffset") {
                    return number(&o.text()).map(|v| Offset::At(v / EMU_PER_PT));
                }
                Some(match p.child(Ns::Wp, "align")?.text().trim() {
                    "center" => Offset::Center,
                    "right" | "bottom" | "outside" => Offset::End,
                    _ => Offset::Start,
                })
            })
            .unwrap_or(Offset::At(0.0));
        (from, offset)
    };
    let (h_from, mut x) = axis("positionH");
    let (v_from, mut y) = axis("positionV");
    // Inside and outside are taken as on an odd page: left and right.
    let mut x_from = match h_from {
        "page" => HFrom::Page,
        "leftMargin" | "insideMargin" => HFrom::LeftMargin,
        "rightMargin" | "outsideMargin" => HFrom::RightMargin,
        _ => HFrom::Margin,
    };
    let mut y_from = match v_from {
        "page" => VFrom::Page,
        "topMargin" | "insideMargin" => VFrom::TopMargin,
        "bottomMargin" | "outsideMargin" => VFrom::BottomMargin,
        "margin" => VFrom::Margin,
        "line" => VFrom::Line,
        _ => VFrom::Paragraph,
    };
    // A simple position is the picture's corner on the page.
    let simple = frame
        .attr(Ns::None, "simplePos")
        .is_some_and(|b| b == "1" || b == "true");
    if let Some(corner) = frame.child(Ns::Wp, "simplePos").filter(|_| simple) {
        let at = |name| Offset::At(emu(corner.attr(Ns::None, name)).unwrap_or(0.0));
        (x, x_from, y, y_from) = (at("x"), HFrom::Page, at("y"), VFrom::Page);
    }
    let space = |name| emu(frame.attr(Ns::None, name)).unwrap_or(0.0).max(0.0);
    // Text flows beside a picture placed from its paragraph's top, at or
    // below it; it goes around the picture's box, the outline of a tight
    // wrap aside. Text measured before it can't move, so one reaching above
    // its paragraph gets a line of its own.
    let beside = ["wrapSquare", "wrapTight", "wrapThrough"]
        .iter()
        .find_map(|w| frame.child(Ns::Wp, w))
        .filter(|_| {
            y_from == VFrom::Paragraph
                && (y == Offset::Start || matches!(y, Offset::At(d) if d >= 0.0))
        });
    if let Some(wrap) = beside {
        let side = match wrap.attr(Ns::None, "wrapText") {
            Some("left") => WrapSide::Left,
            Some("right") => WrapSide::Right,
            _ => WrapSide::Wider,
        };
        return Place::Float(Position {
            x,
            x_from,
            y,
            y_from,
            behind: false,
            wrap: Some(Wrap {
                side,
                dist: Sides {
                    top: space("distT"),
                    right: space("distR"),
                    bottom: space("distB"),
                    left: space("distL"),
                },
            }),
        });
    }
    let wraps = ["wrapSquare", "wrapTight", "wrapThrough", "wrapTopAndBottom"]
        .iter()
        .any(|w| frame.child(Ns::Wp, w).is_some());
    if wraps {
        return Place::Line {
            x,
            x_from,
            space: (space("distT"), space("distB")),
        };
    }
    Place::Float(Position {
        x,
        x_from,
        y,
        y_from,
        behind: frame
            .attr(Ns::None, "behindDoc")
            .is_some_and(|b| b == "1" || b == "true"),
        wrap: None,
    })
}

/// A `w:pict` or `w:object`: a VML shape filled with an image, drawn in
/// the line at the size its style gives.
fn vml(e: &Element) -> Option<Drawn<'_>> {
    // The shape filled with an image, past any shape type it uses.
    let (shape, image) = e
        .elements()
        .filter(|c| c.ns == Ns::V)
        .find_map(|c| Some((c, c.child(Ns::V, "imagedata")?.attr(Ns::R, "id")?)))?;
    let style = shape.attr(Ns::None, "style").unwrap_or("");
    let length = |key: &str| {
        style.split(';').find_map(|part| {
            let (k, v) = part.split_once(':')?;
            if k.trim() != key {
                return None;
            }
            // CSS lengths; a bare number is in pixels, 0.75 pt each.
            let v = v.trim();
            let px = v.strip_suffix("px").unwrap_or(v);
            decimal(px).map(|px| px * 0.75).or_else(|| universal(v))
        })
    };
    let (width, height) = (length("width")?, length("height")?);
    Some(Drawn {
        image,
        picture: Picture {
            image: 0,
            width,
            height,
            crop: Sides::default(),
        },
        place: Place::Inline,
        link: None,
    })
}
