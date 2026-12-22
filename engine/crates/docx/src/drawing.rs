//! Pictures: DrawingML (`w:drawing`) and VML (`w:pict`, `w:object`
//! previews) read into typeset pictures.
//!
//! A picture in the line stays in it. One that text wraps around goes on
//! a line of its own, aligned as placed: text doesn't flow beside it. One
//! behind or in front of the text keeps its position on the page.

use crate::styles::{number, universal};
use crate::xml::{Element, Ns};
use typeset::model::{HFrom, Offset, Picture, Position, Sides, VFrom};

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

/// What a `w:drawing`, `w:pict` or `w:object` holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Content<'a> {
    Picture(Drawn<'a>),
    /// Something drawn that isn't a picture (a chart, a shape, a text box),
    /// or a picture linked from outside the document.
    Other,
}

fn emu(value: Option<&str>) -> Option<f32> {
    value.and_then(number).map(|v| v / EMU_PER_PT)
}

/// A `w:drawing`.
pub fn drawing(e: &Element) -> Option<Content<'_>> {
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
    let Some(image) = fill
        .and_then(|f| f.child(Ns::A, "blip"))
        .and_then(|b| b.attr(Ns::R, "embed"))
    else {
        return Some(Content::Other);
    };
    let crop = fill
        .and_then(|f| f.child(Ns::A, "srcRect"))
        .map(|r| {
            // Thousandths of a percent of the image.
            let side = |name| {
                r.attr(Ns::None, name)
                    .and_then(number)
                    .map_or(0.0, |v| v / 100_000.0)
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
    Some(Content::Picture(Drawn {
        image,
        picture: Picture {
            image: 0,
            width,
            height,
            crop,
        },
        place,
        link,
    }))
}

/// Where a `wp:anchor` puts its picture.
fn anchor(frame: &Element) -> Place {
    let axis = |name: &str| {
        let p = frame.child(Ns::Wp, name);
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
    let (h_from, x) = axis("positionH");
    let (v_from, y) = axis("positionV");
    let x_from = match h_from {
        "page" | "leftMargin" => HFrom::Page,
        _ => HFrom::Margin,
    };
    let wraps = ["wrapSquare", "wrapTight", "wrapThrough", "wrapTopAndBottom"]
        .iter()
        .any(|w| frame.child(Ns::Wp, w).is_some());
    if wraps {
        let space = |name| emu(frame.attr(Ns::None, name)).unwrap_or(0.0).max(0.0);
        return Place::Line {
            x,
            x_from,
            space: (space("distT"), space("distB")),
        };
    }
    let y_from = match v_from {
        "page" | "topMargin" => VFrom::Page,
        "margin" => VFrom::Margin,
        "line" => VFrom::Line,
        _ => VFrom::Paragraph,
    };
    Place::Float(Position {
        x,
        x_from,
        y,
        y_from,
        behind: frame
            .attr(Ns::None, "behindDoc")
            .is_some_and(|b| b == "1" || b == "true"),
    })
}

/// A `w:pict` or `w:object`: a VML shape filled with an image, drawn in
/// the line at the size its style gives.
pub fn vml(e: &Element) -> Option<Content<'_>> {
    // The shape filled with an image, past any shape type it uses.
    let found = e
        .elements()
        .filter(|c| c.ns == Ns::V)
        .find_map(|c| Some((c, c.child(Ns::V, "imagedata")?.attr(Ns::R, "id")?)));
    let Some((shape, image)) = found else {
        return e
            .elements()
            .any(|c| c.ns == Ns::V)
            .then_some(Content::Other);
    };
    let style = shape.attr(Ns::None, "style").unwrap_or("");
    let length = |key: &str| {
        style.split(';').find_map(|part| {
            let (k, v) = part.split_once(':')?;
            if k.trim() != key {
                return None;
            }
            let v = v.trim();
            match v.strip_suffix("px") {
                Some(px) => universal(&format!("{px}pt")).map(|pt| pt * 0.75),
                None => universal(v),
            }
        })
    };
    let (width, height) = (length("width")?, length("height")?);
    Some(Content::Picture(Drawn {
        image,
        picture: Picture {
            image: 0,
            width,
            height,
            crop: Sides::default(),
        },
        place: Place::Inline,
        link: None,
    }))
}
