//! Tables drawn with borders (a lattice): the grid their lines form, and
//! the cells they bound, merged where a line between them is missing.
//! Shading boxes count as lines of no width, so a table drawn with shading
//! alone is found too.

use crate::text::{Fill, Rule};

/// Line ends closer than this meet; positions closer than this are one.
const SNAP: f32 = 2.0;
/// Lines a page may have for tables to be looked for: past it, a drawing.
const MAX_SEGMENTS: usize = 2_000;
/// Grid units a table may have.
const MAX_UNITS: usize = 5_000;

/// A border: thickness in points and colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    pub width: f32,
    pub color: [u8; 3],
    pub dashed: bool,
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
    /// For each grid unit, row by row, the cell it is in.
    units: Vec<usize>,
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
        let cols = self.xs.len().checked_sub(1)?;
        let c = self.xs.partition_point(|&v| v <= x).checked_sub(1)?;
        let r = self.ys.partition_point(|&v| v <= y).checked_sub(1)?;
        if c >= cols {
            return None;
        }
        self.units.get(r * cols + c).copied()
    }
}

/// The tables a page's lines draw, largest first. Finding which lines
/// meet costs `work`, one per pair compared; out of it, none are found.
pub fn grids(rules: &[Rule], fills: &[Fill], work: &mut usize) -> Vec<Grid> {
    let segments = merge(rules);
    if segments.len() > MAX_SEGMENTS {
        return Vec::new();
    }
    let Some(parts) = components(&segments, work) else {
        return Vec::new();
    };
    let mut out: Vec<Grid> = parts
        .into_iter()
        .filter_map(|part| grid(&part, fills, work))
        .collect();
    out.sort_by(|a, b| b.area().total_cmp(&a.area()));
    out
}

/// Collinear lines that touch or overlap, joined; the thickest gives the
/// width, colour and dash.
fn merge(rules: &[Rule]) -> Vec<Rule> {
    let mut sorted: Vec<Rule> = rules.to_vec();
    sorted.sort_by(|a, b| {
        a.horizontal
            .cmp(&b.horizontal)
            .then(a.at.total_cmp(&b.at))
            .then(a.from.total_cmp(&b.from))
    });
    let mut out: Vec<Rule> = Vec::with_capacity(sorted.len());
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
                    (o.width, o.color, o.dashed) = (s.width, s.color, s.dashed);
                }
            }
            None => out.push(s),
        }
    }
    out
}

/// Lines that meet, in groups: each horizontal line against the vertical
/// ones within its length, found by position. `None` when out of work.
fn components(segments: &[Rule], work: &mut usize) -> Option<Vec<Vec<Rule>>> {
    let mut parent: Vec<usize> = (0..segments.len()).collect();
    let mut verticals: Vec<usize> = (0..segments.len())
        .filter(|&i| segments.get(i).is_some_and(|s| !s.horizontal))
        .collect();
    let at = |i: &usize| segments.get(*i).map_or(0.0, |s| s.at);
    verticals.sort_by(|a, b| at(a).total_cmp(&at(b)));
    for (i, h) in segments.iter().enumerate().filter(|(_, s)| s.horizontal) {
        let start = verticals.partition_point(|j| at(j) < h.from - SNAP);
        for &j in verticals.iter().skip(start) {
            let Some(v) = segments.get(j) else { continue };
            if v.at > h.to + SNAP {
                break;
            }
            *work = work.checked_sub(1)?;
            if h.at >= v.from - SNAP && h.at <= v.to + SNAP {
                let (ra, rb) = (find(&mut parent, i), find(&mut parent, j));
                if let Some(slot) = parent.get_mut(ra) {
                    *slot = rb;
                }
            }
        }
    }
    let mut roots: Vec<(usize, usize)> = (0..segments.len())
        .map(|i| (find(&mut parent, i), i))
        .collect();
    roots.sort_unstable();
    let mut groups: Vec<Vec<Rule>> = Vec::new();
    let mut last = None;
    for (root, i) in roots {
        let Some(s) = segments.get(i) else { continue };
        match groups.last_mut() {
            Some(g) if last == Some(root) => g.push(*s),
            _ => groups.push(vec![*s]),
        }
        last = Some(root);
    }
    Some(groups)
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
fn line_at<'a>(lines: Option<&Vec<&'a Rule>>, mid: f32) -> Option<&'a Rule> {
    lines?
        .iter()
        .copied()
        .filter(|s| s.from - SNAP <= mid && mid <= s.to + SNAP)
        .max_by(|a, b| a.width.total_cmp(&b.width))
}

/// The lines at each of `bounds`.
fn index<'a>(lines: &[&'a Rule], bounds: &[f32]) -> Vec<Vec<&'a Rule>> {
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

fn border(s: Option<&Rule>) -> Option<Border> {
    s.filter(|s| s.width > 0.0).map(|s| Border {
        width: s.width,
        color: s.color,
        dashed: s.dashed,
    })
}

/// The grid of one group of lines, if it makes a table: two lines or more
/// each way, two columns or more, and two cells or more, each a rectangle
/// of the grid.
fn grid(part: &[Rule], fills: &[Fill], work: &mut usize) -> Option<Grid> {
    let (hs, vs): (Vec<&Rule>, Vec<&Rule>) = part.iter().partition(|s| s.horizontal);
    // A rule meeting a divider is a page layout, not a table.
    if hs.len() < 2 || vs.len() < 2 {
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
    if cols < 2 || rows < 1 || cols * rows > MAX_UNITS {
        return None;
    }
    let mid = |v: &[f32], i: usize| match (v.get(i), v.get(i + 1)) {
        (Some(a), Some(b)) => (a + b) / 2.0,
        _ => 0.0,
    };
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
    // Each group's first and last column, last row, and size.
    let mut extent: Vec<(usize, usize, usize, usize)> = vec![(usize::MAX, 0, 0, 0); rows * cols];
    for unit in 0..rows * cols {
        let root = find(&mut group, unit);
        if let Some(e) = extent.get_mut(root) {
            let (r, c) = (unit / cols, unit % cols);
            *e = (e.0.min(c), e.1.max(c), e.2.max(r), e.3 + 1);
        }
    }
    // Shading: each unit takes the smallest box over its middle. Boxes
    // are painted largest first, each unit painted counting as work.
    let mids = |v: &[f32], n: usize| (0..n).map(|i| mid(v, i)).collect::<Vec<f32>>();
    let (mx, my) = (mids(&xs, cols), mids(&ys, rows));
    let mut boxes: Vec<&Fill> = fills.iter().collect();
    boxes.sort_by(|a, b| {
        ((b.x1 - b.x0) * (b.y1 - b.y0)).total_cmp(&((a.x1 - a.x0) * (a.y1 - a.y0)))
    });
    let mut shade: Vec<Option<[u8; 3]>> = vec![None; rows * cols];
    for f in boxes {
        let span = |m: &[f32], lo: f32, hi: f32| {
            m.partition_point(|&v| v < lo - SNAP)..m.partition_point(|&v| v <= hi + SNAP)
        };
        let (rs, cs) = (span(&my, f.y0, f.y1), span(&mx, f.x0, f.x1));
        for r in rs {
            for c in cs.clone() {
                *work = work.checked_sub(1)?;
                if let Some(slot) = shade.get_mut(r * cols + c) {
                    *slot = Some(f.color);
                }
            }
        }
    }
    let mut cells: Vec<GridCell> = Vec::new();
    for unit in 0..rows * cols {
        if find(&mut group, unit) != unit {
            continue;
        }
        let (r0, c0) = (unit / cols, unit % cols);
        let (first_col, last_col, last_row, size) = extent.get(unit).copied()?;
        let (r1, c1) = (last_row + 1, last_col + 1);
        // A group is a rectangle when it starts at its root's column and
        // fills its bounds; otherwise this isn't a table.
        if first_col != c0 || size != (r1 - r0) * (c1 - c0) {
            return None;
        }
        let (first_y, first_x) = (mid(&ys, r0), mid(&xs, c0));
        let borders = [
            border(line_at(by_y.get(r0), first_x)),
            border(line_at(by_x.get(c1), first_y)),
            border(line_at(by_y.get(r1), first_x)),
            border(line_at(by_x.get(c0), first_y)),
        ];
        let fill = shade
            .get((r0 + r1 - 1) / 2 * cols + (c0 + c1 - 1) / 2)
            .copied()
            .flatten();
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
    let mut units = vec![0; rows * cols];
    for (k, cell) in cells.iter().enumerate() {
        for r in cell.r0..cell.r1 {
            for c in cell.c0..cell.c1 {
                if let Some(u) = units.get_mut(r * cols + c) {
                    *u = k;
                }
            }
        }
    }
    Some(Grid {
        xs,
        ys,
        cells,
        units,
    })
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
            dashed: false,
        }
    }

    fn found(rules: &[Rule], fills: &[Fill]) -> Vec<Grid> {
        let mut work = usize::MAX;
        grids(rules, fills, &mut work)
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
        let grids = found(&rules, &[]);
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
    fn leaves_cells_that_are_not_rectangles() {
        // Two by three, with lines left out so that a staircase of four
        // units is one region: (0,1), (0,2), (1,1) and (1,0).
        let rules = [
            h(100.0, 50.0, 350.0),
            h(120.0, 50.0, 150.0),
            h(120.0, 250.0, 350.0),
            h(140.0, 50.0, 350.0),
            v(50.0, 100.0, 140.0),
            v(150.0, 100.0, 120.0),
            v(250.0, 120.0, 140.0),
            v(350.0, 100.0, 140.0),
        ];
        assert!(found(&rules, &[]).is_empty());
    }

    #[test]
    fn stops_when_out_of_work() {
        let rules = [
            h(100.0, 50.0, 350.0),
            h(200.0, 50.0, 350.0),
            v(50.0, 100.0, 200.0),
            v(200.0, 100.0, 200.0),
            v(350.0, 100.0, 200.0),
        ];
        let mut work = 3;
        assert!(grids(&rules, &[], &mut work).is_empty());
        assert_eq!(work, 0);
    }

    #[test]
    fn leaves_a_lone_box_and_separate_lines() {
        let frame = [
            h(100.0, 50.0, 350.0),
            h(200.0, 50.0, 350.0),
            v(50.0, 100.0, 200.0),
            v(350.0, 100.0, 200.0),
        ];
        assert!(found(&frame, &[]).is_empty());
        assert!(found(&[h(100.0, 50.0, 350.0), h(300.0, 50.0, 350.0)], &[]).is_empty());
        // A rule under a heading meeting a column divider: a page layout.
        assert!(found(&[h(50.0, 50.0, 550.0), v(200.0, 50.0, 800.0)], &[]).is_empty());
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
        let g = &found(&rules, &fills)[0];
        assert_eq!(g.cells.len(), 2);
        assert_eq!(g.cells[1].fill, Some([100, 100, 100]));
        assert_eq!(g.cells[0].borders, [None; 4]);
    }
}
