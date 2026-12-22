//! Pictures in the flow: which a page's pictures are kept, and the
//! paragraphs that show them.

use super::*;

/// A picture kept, before it becomes a paragraph: where it lies on its
/// page, in points from the top-left corner.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pic {
    pub(super) page: usize,
    pub(super) x0: f32,
    pub(super) x1: f32,
    pub(super) top: f32,
    pub(super) bottom: f32,
    pub(super) image: usize,
    pub(super) view: View,
}

/// Pictures a page keeps at most.
const MAX_PICTURES: usize = 200;

/// The page's pictures, less those `skip` marks (headers and footers),
/// those drawn twice in one place, and backgrounds: a picture behind most
/// of the page with text on it, or one with lines of text running across
/// it, as a watermark has. Comparing pictures with text spends `work`;
/// `read` reads a picture kept, and says whether Word can show it.
pub(super) fn keep(
    page: &PageText,
    n: usize,
    frags: &[Fragment],
    skip: &[bool],
    work: &mut usize,
    read: &mut dyn FnMut(usize) -> bool,
) -> Vec<Pic> {
    let mut out: Vec<Pic> = Vec::new();
    let area = page.width * page.height;
    for (i, p) in page.pictures.iter().enumerate() {
        if skip.get(i).copied().unwrap_or(false) || out.len() >= MAX_PICTURES {
            continue;
        }
        let pic = Pic {
            page: n,
            x0: p.x0,
            x1: p.x1,
            top: p.y0,
            bottom: p.y1,
            image: p.image,
            view: p.view,
        };
        if pic.x1 - pic.x0 < 4.0 || pic.bottom - pic.top < 4.0 {
            continue;
        }
        let twice = out.iter().any(|q| {
            q.image == pic.image
                && (q.x0 - pic.x0).abs() < 1.0
                && (q.top - pic.top).abs() < 1.0
                && (q.x1 - pic.x1).abs() < 1.0
        });
        if twice {
            continue;
        }
        *work = work.saturating_sub(frags.len() / 16 + 1);
        let over = |f: &&Fragment| {
            f.x0 < pic.x1 && pic.x0 < f.x1 && f.top < pic.bottom && pic.top < f.bottom
        };
        let across = frags
            .iter()
            .filter(over)
            .filter(|f| f.x0 < pic.x0 - 2.0 || f.x1 > pic.x1 + 2.0)
            .count();
        let big = (pic.x1 - pic.x0) * (pic.bottom - pic.top) >= 0.4 * area;
        if across >= 2 || (big && frags.iter().any(|f| over(&f))) {
            continue;
        }
        // Read only now, so pictures left out take no memory.
        if read(pic.image) {
            out.push(pic);
        }
    }
    out
}

impl Context<'_> {
    /// The paragraph of pictures side by side, between `left` and `right`
    /// and at most `tall` high; `last` is as for text paragraphs.
    pub(super) fn figure(
        &self,
        pics: &[Pic],
        (left, right, tall): (f32, f32, f32),
        last: &mut Option<(usize, f32)>,
        cell: bool,
    ) -> Option<Paragraph> {
        let first = pics.first()?;
        let page = first.page;
        let x0 = pics.iter().map(|p| p.x0).fold(f32::MAX, f32::min);
        let x1 = pics.iter().map(|p| p.x1).fold(f32::MIN, f32::max);
        let top = pics.iter().map(|p| p.top).fold(f32::MAX, f32::min);
        let bottom = pics.iter().map(|p| p.bottom).fold(f32::MIN, f32::max);
        let width: f32 = pics.iter().map(|p| p.x1 - p.x0).sum();
        let room = (right - left).max(1.0);
        // Shrunk to fit the text area: no picture is made larger.
        let scale = 1.0_f32
            .min(room / width.max(1.0))
            .min(tall.max(1.0) / (bottom - top).max(1.0));
        let figures = pics
            .iter()
            .map(|p| Figure {
                image: p.image,
                view: p.view,
                width: (p.x1 - p.x0) * scale,
                height: (p.bottom - p.top) * scale,
            })
            .collect();
        let middle = (x0 + x1) / 2.0 - (left + right) / 2.0;
        let (align, indent) = if middle.abs() < 0.05 * room && x0 - left > 10.0 {
            (Align::Center, 0.0)
        } else if right - x1 < 4.0 && x0 - left > 0.3 * room {
            (Align::Right, 0.0)
        } else {
            (
                Align::Left,
                (x0 - left).clamp(0.0, (room - width * scale).max(0.0)),
            )
        };
        let page_break = !cell && page > 0 && last.is_none_or(|(p, _)| p != page);
        let before = match *last {
            Some((p, baseline)) if p == page && top > baseline => {
                (top - baseline - 3.0).clamp(0.0, 400.0)
            }
            _ => 0.0,
        };
        *last = Some((page, bottom));
        Some(Paragraph {
            runs: Vec::new(),
            align,
            indent,
            first_line: 0.0,
            before,
            line: 0.0,
            heading: None,
            page_break,
            page,
            list: None,
            tab: None,
            figures,
            size: 0.0,
            marker: None,
        })
    }
}
