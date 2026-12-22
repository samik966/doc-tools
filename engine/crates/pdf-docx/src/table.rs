//! Tables drawn with borders (a lattice): the grid their lines form, and
//! the cells they bound, merged where a line between them is missing.
//! Shading boxes count as lines of no width, so a table drawn with shading
//! alone is found too.

use crate::text::{Fill, Rule};

/// Line ends closer than this meet; positions closer than this are one.
const SNAP: f32 = 2.0;
/// Lines a page may have for tables to be looked for: past it, a drawing.
const MAX_SEGMENTS: usize = 2_000;

/// A border: thickness in points and colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    pub width: f32,
    pub color: [u8; 3],
}

/// A cell of a grid: the rows and columns it covers (end exclusive), its
/// borders (top, right, bottom, left) and shading.
#[derive(Debug, Clone, PartialEq)]
pub struct GridCell {
    pub r0: usize,
    pub c0: usize,
    pub r1: usize,
    pub c1: usize,
    pub borders: [Option<Border>; 4],
    pub fill: Option<[u8; 3]>,
}

/// A table's grid: column and row boundaries, left to right and top to
/// bottom, and its cells in reading order.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
    pub cells: Vec<GridCell>,
}

impl Grid {
    /// Left, right, top and bottom.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let first = |v: &[f32]| v.first().copied().unwrap_or(0.0);
        let last = |v: &[f32]| v.last().copied().unwrap_or(0.0);
        (
            first(&self.xs),
            last(&self.xs),
            first(&self.ys),
            last(&self.ys),
        )
    }

    pub fn area(&self) -> f32 {
        let (x0, x1, y0, y1) = self.bounds();
        (x1 - x0) * (y1 - y0)
    }

    /// The cell the point lies in.
    pub fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        let c = self.xs.partition_point(|&v| v <= x).checked_sub(1)?;
        let r = self.ys.partition_point(|&v| v <= y).checked_sub(1)?;
        self.cells
            .iter()
            .position(|cell| (cell.r0..cell.r1).contains(&r) && (cell.c0..cell.c1).contains(&c))
    }
}

/// Lines merged along their length: horizontal or vertical, the position
/// across, extent, and the thickest width and its colour.
#[derive(Debug, Clone, Copy)]
struct Segment {
    horizontal: bool,
    at: f32,
    from: f32,
    to: f32,
    width: f32,
    color: [u8; 3],
}

/// The tables a page's lines draw, largest first.
pub fn grids(rules: &[Rule], fills: &[Fill]) -> Vec<Grid> {
    let segments = merge(rules);
    if segments.len() > MAX_SEGMENTS {
        return Vec::new();
    }
    let mut out: Vec<Grid> = components(&segments)
        .into_iter()
        .filter_map(|part| grid(&part, fills))
        .collect();
    out.sort_by(|a, b| b.area().total_cmp(&a.area()));
    out
}

/// Collinear lines that touch or overlap, joined.
fn merge(rules: &[Rule]) -> Vec<Segment> {
    let mut sorted: Vec<Segment> = rules
        .iter()
        .map(|r| Segment {
            horizontal: r.horizontal,
            at: r.at,
            from: r.from,
            to: r.to,
            width: r.width,
            color: r.color,
        })
        .collect();
    sorted.sort_by(|a, b| {
        a.horizontal
            .cmp(&b.horizontal)
            .then(a.at.total_cmp(&b.at))
            .then(a.from.total_cmp(&b.from))
    });
    let mut out: Vec<Segment> = Vec::with_capacity(sorted.len());
    for s in sorted {
        // Compare with the last few kept at about this position: those
        // at one position are apart and in order, so the last reaches
        // furthest; a few more cover positions a little apart.
        let joined = out
            .iter_mut()
            .rev()
            .take(8)
            .take_while(|o| o.horizontal == s.horizontal && (s.at - o.at).abs() <= SNAP)
            .find(|o| s.from <= o.to + SNAP && o.from <= s.to + SNAP);
        match joined {
            Some(o) => {
                o.from = o.from.min(s.from);
                o.to = o.to.max(s.to);
                if s.width > o.width {
                    o.width = s.width;
                    o.color = s.color;
                }
            }
            None => out.push(s),
        }
    }
    out
}

/// Whether a horizontal and a vertical line meet.
fn meet(h: &Segment, v: &Segment) -> bool {
    v.at >= h.from - SNAP && v.at <= h.to + SNAP && h.at >= v.from - SNAP && h.at <= v.to + SNAP
}

/// Lines that meet, in groups.
fn components(segments: &[Segment]) -> Vec<Vec<Segment>> {
    let mut parent: Vec<usize> = (0..segments.len()).collect();
    for (i, a) in segments.iter().enumerate() {
        for (j, b) in segments.iter().enumerate().skip(i + 1) {
            let touch = match (a.horizontal, b.horizontal) {
                (true, false) => meet(a, b),
                (false, true) => meet(b, a),
                _ => false,
            };
            if touch {
                let (ra, rb) = (find(&mut parent, i), find(&mut parent, j));
                if let Some(slot) = parent.get_mut(ra) {
                    *slot = rb;
                }
            }
        }
    }
    let mut groups: Vec<(usize, Vec<Segment>)> = Vec::new();
    for (i, s) in segments.iter().enumerate() {
        let r = find(&mut parent, i);
        match groups.iter_mut().find(|g| g.0 == r) {
            Some(g) => g.1.push(*s),
            None => groups.push((r, vec![*s])),
        }
    }
    groups.into_iter().map(|g| g.1).collect()
}

/// Positions closer than `SNAP`, as one: the mean of each cluster.
fn cluster(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    let mut out: Vec<(f32, f32, usize)> = Vec::new(); // last, sum, count
    for v in values {
        match out.last_mut() {
            Some(c) if v - c.0 <= SNAP => {
                c.0 = v;
                c.1 += v;
                c.2 += 1;
            }
            _ => out.push((v, v, 1)),
        }
    }
    out.into_iter().map(|c| c.1 / c.2 as f32).collect()
}

/// Of `lines` at one position, the thickest that covers `mid`.
fn line_at<'a>(lines: Option<&Vec<&'a Segment>>, mid: f32) -> Option<&'a Segment> {
    lines?
        .iter()
        .copied()
        .filter(|s| s.from - SNAP <= mid && mid <= s.to + SNAP)
        .max_by(|a, b| a.width.total_cmp(&b.width))
}

/// The lines at each of `bounds`.
fn index<'a>(lines: &[&'a Segment], bounds: &[f32]) -> Vec<Vec<&'a Segment>> {
    bounds
        .iter()
        .map(|&b| {
            lines
                .iter()
                .copied()
                .filter(|s| (s.at - b).abs() <= SNAP)
                .collect()
        })
        .collect()
}

/// Path-halving find of a union-find forest.
fn find(group: &mut [usize], mut i: usize) -> usize {
    while let Some(&g) = group.get(i) {
        if g == i {
            break;
        }
        let up = group.get(g).copied().unwrap_or(g);
        if let Some(slot) = group.get_mut(i) {
            *slot = up;
        }
        i = up;
    }
    i
}

fn border(s: Option<&Segment>) -> Option<Border> {
    s.filter(|s| s.width > 0.0).map(|s| Border {
        width: s.width,
        color: s.color,
    })
}

/// The grid of one group of lines, if it makes a table: two columns or
/// more, and two cells or more, each a rectangle of the grid.
fn grid(part: &[Segment], fills: &[Fill]) -> Option<Grid> {
    let (hs, vs): (Vec<&Segment>, Vec<&Segment>) = part.iter().partition(|s| s.horizontal);
    if hs.is_empty() || vs.is_empty() {
        return None;
    }
    // Boundaries: where the lines run, and the ends of the other way's
    // lines, for tables open at the sides.
    let mut xs: Vec<f32> = vs.iter().map(|s| s.at).collect();
    xs.extend(hs.iter().flat_map(|s| [s.from, s.to]));
    let mut ys: Vec<f32> = hs.iter().map(|s| s.at).collect();
    ys.extend(vs.iter().flat_map(|s| [s.from, s.to]));
    let (xs, ys) = (cluster(xs), cluster(ys));
    let (cols, rows) = (xs.len().checked_sub(1)?, ys.len().checked_sub(1)?);
    if cols < 2 || rows < 1 || cols * rows > 5_000 {
        return None;
    }
    let mid = |v: &[f32], i: usize| match (v.get(i), v.get(i + 1)) {
        (Some(a), Some(b)) => (a + b) / 2.0,
        _ => 0.0,
    };
    let at = |v: &[f32], i: usize| v.get(i).copied().unwrap_or(0.0);
    // The lines at each boundary.
    let (by_x, by_y) = (index(&vs, &xs), index(&hs, &ys));
    // Merge grid units no line separates; a group's root is its first unit.
    let mut group: Vec<usize> = (0..rows * cols).collect();
    let union = |group: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (find(group, a), find(group, b));
        if let Some(slot) = group.get_mut(ra.max(rb)) {
            *slot = ra.min(rb);
        }
    };
    for r in 0..rows {
        for c in 0..cols {
            if c + 1 < cols && line_at(by_x.get(c + 1), mid(&ys, r)).is_none() {
                union(&mut group, r * cols + c, r * cols + c + 1);
            }
            if r + 1 < rows && line_at(by_y.get(r + 1), mid(&xs, c)).is_none() {
                union(&mut group, r * cols + c, (r + 1) * cols + c);
            }
        }
    }
    // Each group's last row and column, and its size.
    let mut extent: Vec<(usize, usize, usize)> = vec![(0, 0, 0); rows * cols];
    for unit in 0..rows * cols {
        let root = find(&mut group, unit);
        if let Some(e) = extent.get_mut(root) {
            *e = (e.0.max(unit / cols), e.1.max(unit % cols), e.2 + 1);
        }
    }
    let fills: Vec<&Fill> = {
        let (x0, x1, y0, y1) = (at(&xs, 0), at(&xs, cols), at(&ys, 0), at(&ys, rows));
        fills
            .iter()
            .filter(|f| f.x0 < x1 && x0 < f.x1 && f.y0 < y1 && y0 < f.y1)
            .collect()
    };
    let mut cells: Vec<GridCell> = Vec::new();
    for unit in 0..rows * cols {
        if find(&mut group, unit) != unit {
            continue;
        }
        let (r0, c0) = (unit / cols, unit % cols);
        let (last_row, last_col, size) = extent.get(unit).copied()?;
        let (r1, c1) = (last_row + 1, last_col + 1);
        // Groups that aren't rectangles: not a table.
        if size != (r1 - r0) * (c1 - c0) {
            return None;
        }
        let (cx, cy) = (
            (at(&xs, c0) + at(&xs, c1)) / 2.0,
            (at(&ys, r0) + at(&ys, r1)) / 2.0,
        );
        let (first_y, first_x) = (mid(&ys, r0), mid(&xs, c0));
        let borders = [
            border(line_at(by_y.get(r0), first_x)),
            border(line_at(by_x.get(c1), first_y)),
            border(line_at(by_y.get(r1), first_x)),
            border(line_at(by_x.get(c0), first_y)),
        ];
        let fill = fills
            .iter()
            .filter(|f| {
                f.x0 - SNAP <= cx && cx <= f.x1 + SNAP && f.y0 - SNAP <= cy && cy <= f.y1 + SNAP
            })
            .min_by(|a, b| {
                ((a.x1 - a.x0) * (a.y1 - a.y0)).total_cmp(&((b.x1 - b.x0) * (b.y1 - b.y0)))
            })
            .map(|f| f.color);
        cells.push(GridCell {
            r0,
            c0,
            r1,
            c1,
            borders,
            fill,
        });
    }
    // A box with nothing drawn inside is a frame, not a table.
    if cells.len() < 2 {
        return None;
    }
    Some(Grid { xs, ys, cells })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::*;

    fn h(at: f32, from: f32, to: f32) -> Rule {
        Rule {
            horizontal: true,
            at,
            from,
            to,
            width: 0.5,
            color: [0, 0, 0],
        }
    }

    fn v(at: f32, from: f32, to: f32) -> Rule {
        Rule {
            horizontal: false,
            ..h(at, from, to)
        }
    }

    #[test]
    fn finds_cells_and_merges_where_lines_are_missing() {
        // Three columns, three rows; the first column's lower two rows are
        // one cell, and the header spans the last two columns.
        let rules = [
            h(100.0, 50.0, 350.0),
            h(120.0, 50.0, 350.0),
            h(140.0, 150.0, 350.0),
            h(160.0, 50.0, 350.0),
            v(50.0, 100.0, 160.0),
            v(150.0, 100.0, 160.0),
            v(250.0, 120.0, 160.0),
            v(350.0, 100.0, 160.0),
        ];
        let grids = grids(&rules, &[]);
        assert_eq!(grids.len(), 1);
        let g = &grids[0];
        assert_eq!(g.xs, [50.0, 150.0, 250.0, 350.0]);
        assert_eq!(g.ys, [100.0, 120.0, 140.0, 160.0]);
        let spans: Vec<(usize, usize, usize, usize)> =
            g.cells.iter().map(|c| (c.r0, c.c0, c.r1, c.c1)).collect();
        assert_eq!(
            spans,
            [
                (0, 0, 1, 1),
                (0, 1, 1, 3),
                (1, 0, 3, 1),
                (1, 1, 2, 2),
                (1, 2, 2, 3),
                (2, 1, 3, 2),
                (2, 2, 3, 3)
            ]
        );
        assert_eq!(g.cell_at(60.0, 150.0), Some(2));
        assert!(g.cells[0].borders.iter().all(Option::is_some));
    }

    #[test]
    fn leaves_a_lone_box_and_separate_lines() {
        let frame = [
            h(100.0, 50.0, 350.0),
            h(200.0, 50.0, 350.0),
            v(50.0, 100.0, 200.0),
            v(350.0, 100.0, 200.0),
        ];
        assert!(grids(&frame, &[]).is_empty());
        assert!(grids(&[h(100.0, 50.0, 350.0), h(300.0, 50.0, 350.0)], &[]).is_empty());
    }

    #[test]
    fn reads_a_table_drawn_with_shading_alone() {
        // Two shaded cells side by side: their edges, of no width, bound them.
        let fills = [
            Fill {
                x0: 50.0,
                y0: 100.0,
                x1: 150.0,
                y1: 120.0,
                color: [200, 200, 200],
            },
            Fill {
                x0: 150.0,
                y0: 100.0,
                x1: 250.0,
                y1: 120.0,
                color: [100, 100, 100],
            },
        ];
        let mut rules = Vec::new();
        for f in &fills {
            rules.extend(
                [
                    h(f.y0, f.x0, f.x1),
                    h(f.y1, f.x0, f.x1),
                    v(f.x0, f.y0, f.y1),
                    v(f.x1, f.y0, f.y1),
                ]
                .map(|r| Rule { width: 0.0, ..r }),
            );
        }
        let g = &grids(&rules, &fills)[0];
        assert_eq!(g.cells.len(), 2);
        assert_eq!(g.cells[1].fill, Some([100, 100, 100]));
        assert_eq!(g.cells[0].borders, [None; 4]);
    }
}
