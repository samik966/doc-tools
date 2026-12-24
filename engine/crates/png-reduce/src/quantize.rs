//! Palette selection: median cut over the image's colour histogram, refined
//! with k-means, in premultiplied RGBA weighted towards green (to which the
//! eye is most sensitive). Then remapping, with Floyd–Steinberg dithering.

/// Channel weights: alpha, red, green, blue.
const WEIGHT: [f32; 4] = [1.0, 0.5, 1.0, 0.45];
/// Distinct colours kept in the histogram before samples are rounded coarser.
const HISTOGRAM_CAP: usize = 1 << 18;
const KMEANS_ROUNDS: usize = 8;
/// Share of each pixel's error passed on to its neighbours: below 1, so flat
/// areas stay calm.
const DITHER: f32 = 0.85;
/// Squared size of the most error one pixel passes on: where the palette has
/// nothing near, a full error would throw the next pixels to distant colours
/// (speckles).
const MAX_DITHER_ERROR: f32 = 0.0025;
/// Slots in the remap's caches of matched colours.
const CACHE_BITS: u32 = 16;

pub type Colour = [f32; 4];

/// Four bytes of a pixel slice as an array.
pub fn pixel(p: &[u8]) -> [u8; 4] {
    match *p {
        [r, g, b, a, ..] => [r, g, b, a],
        _ => [0; 4],
    }
}

/// Straight RGBA to the weighted, premultiplied space.
pub fn to_space([r, g, b, a]: [u8; 4]) -> Colour {
    to_space_mean([r, g, b].map(f32::from), a)
}

/// `to_space` for red, green and blue that may fall between whole values.
fn to_space_mean([r, g, b]: [f32; 3], a: u8) -> Colour {
    let a = f32::from(a) / 255.0;
    let [wa, wr, wg, wb] = WEIGHT;
    [
        a * wa,
        r / 255.0 * a * wr,
        g / 255.0 * a * wg,
        b / 255.0 * a * wb,
    ]
}

pub fn from_space([ca, cr, cg, cb]: Colour) -> [u8; 4] {
    let [wa, wr, wg, wb] = WEIGHT;
    let a = (ca / wa).clamp(0.0, 1.0);
    let a8 = (a * 255.0).round() as u8;
    if a8 == 0 {
        return [0; 4];
    }
    let ch = |v: f32, w: f32| ((v / (w * a)).clamp(0.0, 1.0) * 255.0).round() as u8;
    [ch(cr, wr), ch(cg, wg), ch(cb, wb), a8]
}

pub fn distance(a: &Colour, b: &Colour) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

fn sub(&[a0, a1, a2, a3]: &Colour, &[b0, b1, b2, b3]: &Colour) -> Colour {
    [a0 - b0, a1 - b1, a2 - b2, a3 - b3]
}

fn dot(a: &Colour, b: &Colour) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// A value in 0–1 as the nearest of 0–255. Adding 2²³ leaves the rounded
/// integer in the low mantissa bits: cheaper than `round` and a cast.
fn byte(v: f32) -> u32 {
    (v.clamp(0.0, 1.0) * 255.0 + 8_388_608.0).to_bits() & 0xff
}

/// A pixel as a number, with transparent ones made equal so they share one
/// entry.
pub fn key(p: [u8; 4]) -> u32 {
    if p[3] == 0 {
        0
    } else {
        u32::from_le_bytes(p)
    }
}

fn hash(key: u32, bits: u32) -> usize {
    (key.wrapping_mul(0x9E37_79B1) >> (32 - bits)) as usize
}

/// An open-addressing count of distinct colours.
pub struct Histogram {
    /// (colour, count); a count of 0 marks an empty slot.
    slots: Vec<(u32, u32)>,
    bits: u32,
    len: usize,
    /// Each slot's position among the distinct colours, once numbered.
    positions: Vec<u8>,
}

impl Histogram {
    pub fn new(cap: usize) -> Self {
        let bits = (cap * 2).next_power_of_two().trailing_zeros();
        Self {
            slots: vec![(0, 0); 1 << bits],
            bits,
            len: 0,
            positions: Vec::new(),
        }
    }

    /// The slot holding `key`, or the empty one where it would go.
    fn find(&self, key: u32) -> usize {
        let mask = self.slots.len() - 1;
        let mut i = hash(key, self.bits);
        while let Some(&(k, n)) = self.slots.get(i) {
            if n == 0 || k == key {
                break;
            }
            i = (i + 1) & mask;
        }
        i
    }

    /// Count a colour; false once more than `cap` are distinct.
    pub fn add(&mut self, key: u32, cap: usize) -> bool {
        let i = self.find(key);
        let full = self.len == cap;
        match self.slots.get_mut(i) {
            Some((_, n)) if *n > 0 => *n += 1,
            Some(_) if full => return false,
            Some(slot) => {
                *slot = (key, 1);
                self.len += 1;
            }
            None => return false,
        }
        true
    }

    pub fn entries(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.slots.iter().copied().filter(|&(_, n)| n > 0)
    }

    /// The distinct colours, in the order `index` numbers them.
    pub fn colours(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries().map(|(k, _)| k)
    }

    /// Number the distinct colours, for `index`. At most 256.
    fn number(&mut self) {
        let mut next = 0u8;
        self.positions = self
            .slots
            .iter()
            .map(|&(_, n)| {
                let at = next;
                if n > 0 {
                    next = next.wrapping_add(1);
                }
                at
            })
            .collect();
    }

    /// A counted colour's position among `colours()`.
    pub fn index(&self, key: u32) -> u8 {
        self.positions.get(self.find(key)).copied().unwrap_or(0)
    }
}

/// The image's distinct colours, if at most `cap` (at most 256).
pub fn exact_colours(rgba: &[u8], cap: usize) -> Option<Histogram> {
    let mut h = Histogram::new(cap);
    for p in rgba.chunks_exact(4) {
        if !h.add(key(pixel(p)), cap) {
            return None;
        }
    }
    h.number();
    Some(h)
}

struct Entry {
    c: Colour,
    w: f32,
}

/// Histogram entries, with red, green and blue rounded to fewer bits until
/// they fit; alpha is never rounded, so opaque stays opaque. A rounded
/// entry's colour is the mean of its pixels. Also returns the squared error
/// of the pixels around their entry's colour, which no palette removes.
fn histogram(rgba: &[u8]) -> (Vec<Entry>, f64) {
    for shift in 0..8u32 {
        let m = 0xffu8 << shift;
        let mask = u32::from_le_bytes([m, m, m, 0xff]);
        let mut h = Histogram::new(HISTOGRAM_CAP);
        if !rgba
            .chunks_exact(4)
            .all(|p| h.add(key(pixel(p)) & mask, HISTOGRAM_CAP))
        {
            continue;
        }
        if shift == 0 {
            let entries = h
                .entries()
                .map(|(k, n)| Entry {
                    c: to_space(k.to_le_bytes()),
                    w: n as f32,
                })
                .collect();
            return (entries, 0.0);
        }
        // Each entry's channel sums and sums of squares, from its pixels.
        let mut sums = vec![[0u64; 6]; h.slots.len()];
        for p in rgba.chunks_exact(4) {
            let px = pixel(p);
            if px[3] == 0 {
                continue;
            }
            if let Some(s) = sums.get_mut(h.find(key(px) & mask)) {
                let [r, g, b, _] = px.map(u64::from);
                *s = [
                    s[0] + r,
                    s[1] + g,
                    s[2] + b,
                    s[3] + r * r,
                    s[4] + g * g,
                    s[5] + b * b,
                ];
            }
        }
        let mut spread = 0.0f64;
        let entries = h
            .slots
            .iter()
            .zip(&sums)
            .filter(|((_, n), _)| *n > 0)
            .map(|(&(k, n), s)| {
                let a = k.to_le_bytes()[3];
                if a == 0 {
                    return Entry {
                        c: [0.0; 4],
                        w: n as f32,
                    };
                }
                let n64 = n as f64;
                let mean = [s[0], s[1], s[2]].map(|v| v as f64 / n64);
                let alpha = f64::from(a) / 255.0;
                for (k, (sum_sq, m)) in [s[3], s[4], s[5]].iter().zip(mean).enumerate() {
                    let variance = (*sum_sq as f64 / n64 - m * m).max(0.0);
                    let scale =
                        alpha * f64::from(WEIGHT.get(k + 1).copied().unwrap_or(1.0)) / 255.0;
                    spread += n64 * variance * scale * scale;
                }
                Entry {
                    c: to_space_mean(mean.map(|v| v as f32), a),
                    w: n as f32,
                }
            })
            .collect();
        return (entries, spread);
    }
    (Vec::new(), 0.0)
}

/// Weighted mean, squared error and weight of a run of entries.
fn stats(entries: &[Entry]) -> (Colour, f32, f32) {
    let mut sum = [0.0f64; 4];
    let mut w = 0.0f64;
    for e in entries {
        for (s, c) in sum.iter_mut().zip(e.c) {
            *s += f64::from(c * e.w);
        }
        w += f64::from(e.w);
    }
    let mean = sum.map(|s| (s / w.max(f64::MIN_POSITIVE)) as f32);
    let error: f32 = entries.iter().map(|e| distance(&e.c, &mean) * e.w).sum();
    (mean, error, w as f32)
}

/// A run of `entries` (start, end) and its squared error.
type Box = (usize, usize, f32);

/// Split the box with the most error at the weighted median of its widest
/// channel. False when no box can be split.
fn split(entries: &mut [Entry], boxes: &mut Vec<Box>) -> bool {
    let Some(at) = boxes
        .iter()
        .enumerate()
        .filter(|(_, b)| b.1 - b.0 > 1 && b.2 > 0.0)
        .max_by(|a, b| a.1 .2.total_cmp(&b.1 .2))
        .map(|(i, _)| i)
    else {
        return false;
    };
    let Some(&(lo, hi, _)) = boxes.get(at) else {
        return false;
    };
    let Some(run) = entries.get_mut(lo..hi) else {
        return false;
    };
    let (mean, _, total) = stats(run);
    let variance = |c: usize| -> f32 {
        let m = mean.get(c).copied().unwrap_or(0.0);
        run.iter()
            .map(|e| (e.c.get(c).copied().unwrap_or(0.0) - m).powi(2) * e.w)
            .sum()
    };
    let channel = (0..4)
        .max_by(|&a, &b| variance(a).total_cmp(&variance(b)))
        .unwrap_or(0);
    let along = |e: &Entry| e.c.get(channel).copied().unwrap_or(0.0);
    run.sort_unstable_by(|a, b| along(a).total_cmp(&along(b)));
    let mut acc = 0.0;
    let mut cut = 1;
    for (i, e) in run.iter().enumerate() {
        acc += e.w;
        if acc >= total / 2.0 {
            cut = i.clamp(1, run.len() - 1);
            break;
        }
    }
    let mid = lo + cut;
    let error = |range: std::ops::Range<usize>| entries.get(range).map_or(0.0, |r| stats(r).1);
    let (left, right) = ((lo, mid, error(lo..mid)), (mid, hi, error(mid..hi)));
    if let Some(b) = boxes.get_mut(at) {
        *b = left;
    }
    boxes.push(right);
    true
}

/// Up to `n` colours for the image, and the mean squared error of mapping
/// each pixel to its nearest one (before dithering).
pub fn palette(rgba: &[u8], n: usize) -> (Vec<Colour>, f32) {
    let (mut entries, spread) = histogram(rgba);
    // Fully transparent pixels keep a colour of their own: merged into
    // another, they would show.
    let clear = entries
        .iter()
        .position(|e| e.c[0] == 0.0)
        .map(|i| entries.swap_remove(i).w);
    let n = if clear.is_some() { n - 1 } else { n };
    if entries.is_empty() {
        return (vec![[0.0; 4]], 0.0);
    }
    // Opaque and translucent pixels never share a colour: a mean of both
    // would make opaque pixels slightly see-through.
    entries.sort_unstable_by_key(|e| !opaque(&e.c));
    let solid = entries.partition_point(|e| opaque(&e.c));
    let mut boxes: Vec<Box> = [(0, solid), (solid, entries.len())]
        .into_iter()
        .filter(|(lo, hi)| hi > lo)
        .map(|(lo, hi)| (lo, hi, entries.get(lo..hi).map_or(0.0, |r| stats(r).1)))
        .collect();
    while boxes.len() < n && split(&mut entries, &mut boxes) {}
    let mut colours: Vec<Colour> = boxes
        .iter()
        .filter_map(|&(lo, hi, _)| entries.get(lo..hi).map(|r| stats(r).0))
        .collect();

    // k-means over the histogram: each colour moves to the mean of the
    // entries nearest to it, until the error stops falling.
    // Averaged over visible pixels: a transparent margin hides no banding.
    let total = entries.iter().map(|e| e.w).sum::<f32>();
    let mut error = f32::INFINITY;
    for _ in 0..KMEANS_ROUNDS {
        let solid = Nearest::among(&colours, Some(true));
        let soft = Nearest::among(&colours, Some(false));
        let mut sums = vec![([0.0f64; 4], 0.0f64); colours.len()];
        let mut sse = 0.0f64;
        let mut guess = 0;
        for e in &entries {
            let group = if opaque(&e.c) { &solid } else { &soft };
            let (i, d) = group.find(&e.c, guess);
            guess = i;
            sse += f64::from(d * e.w);
            if let Some((sum, w)) = sums.get_mut(i) {
                for (s, c) in sum.iter_mut().zip(e.c) {
                    *s += f64::from(c * e.w);
                }
                *w += f64::from(e.w);
            }
        }
        let mse = ((sse + spread) / f64::from(total.max(1.0))) as f32;
        let settled = mse >= error * 0.995;
        error = error.min(mse);
        if settled {
            break;
        }
        for (colour, (sum, w)) in colours.iter_mut().zip(&sums) {
            if *w > 0.0 {
                *colour = sum.map(|s| (s / w) as f32);
            }
        }
    }
    if clear.is_some() {
        colours.push([0.0; 4]);
    }
    (colours, error)
}

/// Whether a colour in the weighted space is fully opaque.
fn opaque(c: &Colour) -> bool {
    c[0] >= WEIGHT[0]
}

/// The direction of most variance, by power iteration on the covariance.
fn principal(colours: &[Colour]) -> Colour {
    let n = colours.len().max(1) as f32;
    let mut mean = [0.0; 4];
    for c in colours {
        for (m, v) in mean.iter_mut().zip(c) {
            *m += v / n;
        }
    }
    let mut cov = [[0.0f32; 4]; 4];
    for c in colours {
        let d = sub(c, &mean);
        for (row, di) in cov.iter_mut().zip(d) {
            for (cell, dj) in row.iter_mut().zip(d) {
                *cell += di * dj;
            }
        }
    }
    let mut v = [0.5f32; 4];
    for _ in 0..16 {
        let next = cov.map(|row| dot(&row, &v));
        let len = dot(&next, &next).sqrt();
        if len < 1e-12 {
            return [0.0, 0.0, 1.0, 0.0];
        }
        v = next.map(|x| x / len);
    }
    v
}

/// Nearest-colour search: the palette sorted along its principal direction,
/// searched outwards from the pixel's position on it, with a shortcut for
/// the previous pixel's colour.
pub struct Nearest {
    colours: Vec<Colour>,
    axis: Colour,
    /// (position along the axis, palette index), sorted.
    sorted: Vec<(f32, usize)>,
    /// A quarter of the squared distance to each colour's nearest other: a
    /// pixel closer than that to a colour has no nearer one.
    safe: Vec<f32>,
}

impl Nearest {
    pub fn new(colours: &[Colour]) -> Self {
        Self::among(colours, None)
    }

    /// Searches only the opaque colours (`Some(true)`) or the translucent
    /// ones (`Some(false)`); indices stay those of `colours`. With none of
    /// that kind, searches them all.
    pub fn among(colours: &[Colour], opaque_only: Option<bool>) -> Self {
        let kind = |c: &Colour| opaque_only.is_none_or(|o| opaque(c) == o);
        let any = colours.iter().any(kind);
        let member = |c: &Colour| !any || kind(c);
        let kept: Vec<Colour> = colours.iter().copied().filter(|c| member(c)).collect();
        let axis = principal(&kept);
        drop(kept);
        let mut sorted: Vec<(f32, usize)> = colours
            .iter()
            .enumerate()
            .filter(|(_, c)| member(c))
            .map(|(i, c)| (dot(c, &axis), i))
            .collect();
        sorted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        // Others are infinitely far: a guess among them is never kept.
        let safe = colours
            .iter()
            .enumerate()
            .map(|(i, a)| {
                if !member(a) {
                    return -1.0;
                }
                colours
                    .iter()
                    .enumerate()
                    .filter(|&(j, b)| j != i && member(b))
                    .map(|(_, b)| distance(a, b))
                    .fold(f32::INFINITY, f32::min)
                    / 4.0
            })
            .collect();
        let colours = colours
            .iter()
            .map(|c| if member(c) { *c } else { [f32::INFINITY; 4] })
            .collect();
        Self {
            colours,
            axis,
            sorted,
            safe,
        }
    }

    /// The nearest colour's index and squared distance.
    pub fn find(&self, c: &Colour, guess: usize) -> (usize, f32) {
        let mut best = match self.colours.get(guess) {
            Some(g) => (guess, distance(c, g)),
            None => (0, f32::INFINITY),
        };
        if self.safe.get(guess).is_some_and(|&s| best.1 <= s) {
            return best;
        }
        // |a·u − b·u| ≤ |a − b| for a unit u: a colour further along the
        // axis than the best distance can't be nearer.
        let v = dot(c, &self.axis);
        let start = self.sorted.partition_point(|&(k, _)| k < v);
        let mut check = |&(k, i): &(f32, usize)| -> bool {
            if (k - v).powi(2) >= best.1 {
                return false;
            }
            if let Some(p) = self.colours.get(i) {
                let d = distance(c, p);
                if d < best.1 {
                    best = (i, d);
                }
            }
            true
        };
        let (below, above) = self.sorted.split_at(start.min(self.sorted.len()));
        let mut up = above.iter();
        let mut down = below.iter().rev();
        let (mut going_up, mut going_down) = (true, true);
        while going_up || going_down {
            if going_up {
                going_up = up.next().is_some_and(&mut check);
            }
            if going_down {
                going_down = down.next().is_some_and(&mut check);
            }
        }
        best
    }
}

/// A direct-mapped cache from a colour key to a palette index.
struct Cache(Vec<(u32, u16)>);

const EMPTY: u16 = u16::MAX;
/// Marks a source colour that is not in the palette exactly.
const INEXACT: u16 = u16::MAX - 1;

impl Cache {
    fn new() -> Self {
        Self(vec![(0, EMPTY); 1 << CACHE_BITS])
    }
    fn get(&self, key: u32) -> Option<u16> {
        match self.0.get(hash(key, CACHE_BITS)) {
            Some(&(k, i)) if k == key && i != EMPTY => Some(i),
            _ => None,
        }
    }
    fn set(&mut self, key: u32, i: u16) {
        if let Some(slot) = self.0.get_mut(hash(key, CACHE_BITS)) {
            *slot = (key, i);
        }
    }
}

/// Add `share` of `err` to the error waiting at `i`.
fn spread(row: &mut [Colour], i: usize, err: &Colour, share: f32) {
    if let Some(e) = row.get_mut(i) {
        for (v, d) in e.iter_mut().zip(err) {
            *v += d * share;
        }
    }
}

/// Palette indices for every pixel, dithered with Floyd–Steinberg in a
/// serpentine scan. `palette` is what will be written, so the error is
/// measured against it.
pub fn remap(rgba: &[u8], width: usize, palette: &[[u8; 4]]) -> Vec<u8> {
    let colours: Vec<Colour> = palette.iter().map(|&p| to_space(p)).collect();
    let nearest = Nearest::new(&colours);
    // Opaque pixels are matched to opaque colours only, and take no alpha
    // error from translucent neighbours; translucent ones to translucent
    // colours, as the palette was made.
    let solid = Nearest::among(&colours, Some(true));
    let soft = Nearest::among(&colours, Some(false));
    let mut out = vec![0u8; rgba.len() / 4];
    // Error for this row and the next, one pixel of margin on each side.
    let mut here = vec![[0.0f32; 4]; width + 2];
    let mut next = vec![[0.0f32; 4]; width + 2];
    let mut guess = 0;
    // Dithered colours repeat: remembered at 8 bits a channel, which moves
    // a pixel by at most half a step before it is matched.
    let mut dithered = Cache::new();
    let mut dithered_solid = Cache::new();
    // Source colours in the palette exactly, for areas with no error.
    let mut exact = Cache::new();
    for (y, (line, indices)) in rgba
        .chunks_exact(width * 4)
        .zip(out.chunks_exact_mut(width))
        .enumerate()
    {
        let forward = y % 2 == 0;
        for step in 0..width {
            let x = if forward { step } else { width - 1 - step };
            let p = pixel(line.get(x * 4..).unwrap_or_default());
            let e = here.get(x + 1).copied().unwrap_or_default();
            let index = indices.get_mut(x);
            // Invisible, or no error arriving and a colour in the palette:
            // nothing to dither, as across the flat areas of screenshots.
            if p[3] == 0 || e == [0.0; 4] {
                let k = key(p);
                let i = exact.get(k).unwrap_or_else(|| {
                    let (i, d) = nearest.find(&to_space(p), guess);
                    let i = if d == 0.0 || p[3] == 0 {
                        i as u16
                    } else {
                        INEXACT
                    };
                    exact.set(k, i);
                    i
                });
                if i < 256 {
                    if let Some(o) = index {
                        *o = i as u8;
                    }
                    guess = usize::from(i);
                    continue;
                }
            }
            let base = to_space(p);
            let is_solid = p[3] == 255;
            let a = if is_solid {
                WEIGHT[0]
            } else {
                (base[0] + e[0]).clamp(0.0, WEIGHT[0])
            };
            let alpha = a / WEIGHT[0];
            let c: Colour = [
                a,
                (base[1] + e[1]).clamp(0.0, WEIGHT[1] * alpha),
                (base[2] + e[2]).clamp(0.0, WEIGHT[2] * alpha),
                (base[3] + e[3]).clamp(0.0, WEIGHT[3] * alpha),
            ];
            let k = c
                .iter()
                .zip(WEIGHT)
                .fold(0u32, |k, (&v, w)| (k << 8) | byte(v / w));
            let (cache, search) = if is_solid {
                (&mut dithered_solid, &solid)
            } else {
                (&mut dithered, &soft)
            };
            let i = match cache.get(k) {
                Some(i) => usize::from(i),
                None => {
                    let (i, _) = search.find(&c, guess);
                    cache.set(k, i as u16);
                    i
                }
            };
            guess = i;
            if let Some(o) = index {
                *o = i as u8;
            }
            let q = colours.get(i).copied().unwrap_or_default();
            let mut err = sub(&c, &q).map(|v| v * DITHER);
            let size = dot(&err, &err);
            if size > MAX_DITHER_ERROR {
                let scale = (MAX_DITHER_ERROR / size).sqrt();
                err = err.map(|v| v * scale);
            }
            // Ahead in this row, then behind, below and ahead in the next.
            let (ahead, behind) = if forward { (x + 2, x) } else { (x, x + 2) };
            spread(&mut here, ahead, &err, 7.0 / 16.0);
            spread(&mut next, behind, &err, 3.0 / 16.0);
            spread(&mut next, x + 1, &err, 5.0 / 16.0);
            spread(&mut next, ahead, &err, 1.0 / 16.0);
        }
        std::mem::swap(&mut here, &mut next);
        next.fill([0.0; 4]);
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)]
    use super::*;

    #[test]
    fn space_round_trips() {
        for p in [
            [0, 0, 0, 255],
            [255, 128, 3, 255],
            [10, 200, 90, 128],
            [255, 255, 255, 1],
        ] {
            let back = from_space(to_space(p));
            for c in 0..4 {
                assert!(
                    (i16::from(back[c]) - i16::from(p[c])).abs() <= 1,
                    "{p:?} -> {back:?}"
                );
            }
        }
        assert_eq!(from_space(to_space([9, 9, 9, 0])), [0; 4]);
    }

    #[test]
    fn nearest_matches_a_full_search() {
        let colours: Vec<Colour> = (0..200u32)
            .map(|i| {
                let v = i.wrapping_mul(2_654_435_761);
                to_space([
                    v as u8,
                    (v >> 8) as u8,
                    (v >> 16) as u8,
                    255 - (i % 3 * 60) as u8,
                ])
            })
            .collect();
        let nearest = Nearest::new(&colours);
        for j in 0..2000u32 {
            let v = j.wrapping_mul(40_503).wrapping_add(17);
            let c = to_space([v as u8, (v >> 5) as u8, (v >> 11) as u8, (v >> 3) as u8 | 1]);
            let full = colours
                .iter()
                .map(|p| distance(&c, p))
                .fold(f32::INFINITY, f32::min);
            let (_, d) = nearest.find(&c, (j % 200) as usize);
            assert!((d - full).abs() < 1e-7);
        }
    }

    #[test]
    fn few_colours_are_found_exactly() {
        let mut rgba = Vec::new();
        for i in 0..1000 {
            rgba.extend_from_slice(&[[255, 0, 0, 255], [0, 0, 255, 255], [0, 255, 0, 128]][i % 3]);
        }
        let (colours, error) = palette(&rgba, 256);
        assert_eq!(colours.len(), 3);
        assert!(error < 1e-9);
    }
}
