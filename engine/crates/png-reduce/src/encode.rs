//! Indexed PNG writing: the palette ordered with translucent entries first
//! (so `tRNS` can stop early) and then by use, the smallest bit depth that
//! holds it, and no row filters (best for palette images).

const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// zlib level: the highest for most images; for large ones, 6 saves half
/// the time for under 2% in size (measured on a 6 MP photo and a 13 MP
/// screenshot).
fn level(pixels: usize) -> u8 {
    if pixels <= 4_000_000 {
        9
    } else {
        6
    }
}

fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    for (n, slot) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    table
}

struct Writer {
    out: Vec<u8>,
    table: [u32; 256],
}

impl Writer {
    fn chunk(&mut self, kind: &[u8; 4], body: &[u8]) {
        self.out
            .extend_from_slice(&(body.len() as u32).to_be_bytes());
        self.out.extend_from_slice(kind);
        self.out.extend_from_slice(body);
        let crc = kind.iter().chain(body).fold(!0u32, |crc, &b| {
            let i = ((crc ^ u32::from(b)) & 0xff) as usize;
            self.table.get(i).copied().unwrap_or(0) ^ (crc >> 8)
        });
        self.out.extend_from_slice(&(!crc).to_be_bytes());
    }
}

pub struct Image<'a> {
    pub width: u32,
    pub height: u32,
    /// One palette index per pixel.
    pub indices: &'a [u8],
    pub palette: &'a [[u8; 4]],
    /// Written before `PLTE`, then `phys` after it.
    pub colour: &'a [([u8; 4], Vec<u8>)],
    pub phys: Option<&'a [u8]>,
}

/// The image as an indexed PNG, and the number of colours used.
pub fn encode(image: &Image<'_>) -> (Vec<u8>, usize) {
    // Entries in use, translucent first, then most used first.
    let mut uses = vec![0u32; image.palette.len()];
    for &i in image.indices {
        if let Some(n) = uses.get_mut(usize::from(i)) {
            *n += 1;
        }
    }
    let entry = |i: usize| image.palette.get(i).copied().unwrap_or_default();
    let mut order: Vec<usize> = (0..image.palette.len())
        .filter(|&i| uses.get(i).is_some_and(|&n| n > 0))
        .collect();
    order.sort_by_key(|&i| {
        (
            entry(i)[3] == 255,
            std::cmp::Reverse(uses.get(i).copied().unwrap_or(0)),
        )
    });
    let mut new_index = [0u8; 256];
    for (to, &from) in order.iter().enumerate() {
        if let Some(slot) = new_index.get_mut(from) {
            *slot = to as u8;
        }
    }
    let renumber = |i: &u8| new_index.get(usize::from(*i)).copied().unwrap_or(0);
    let n = order.len();
    let depth: usize = match n {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    };

    let width = image.width as usize;
    let row_bytes = (width * depth).div_ceil(8);
    let mut raw = Vec::with_capacity((row_bytes + 1) * image.height as usize);
    for row in image.indices.chunks_exact(width) {
        raw.push(0); // filter: none
        if depth == 8 {
            raw.extend(row.iter().map(renumber));
        } else {
            for group in row.chunks(8 / depth) {
                let byte = group.iter().enumerate().fold(0u8, |byte, (k, i)| {
                    byte | renumber(i) << (8 - depth * (k + 1))
                });
                raw.push(byte);
            }
        }
    }
    let data = miniz_oxide::deflate::compress_to_vec_zlib(&raw, level(image.indices.len()));
    drop(raw);

    let mut w = Writer {
        out: Vec::with_capacity(data.len() + 1024),
        table: crc_table(),
    };
    w.out.extend_from_slice(&SIGNATURE);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&image.width.to_be_bytes());
    ihdr.extend_from_slice(&image.height.to_be_bytes());
    ihdr.extend_from_slice(&[depth as u8, 3, 0, 0, 0]);
    w.chunk(b"IHDR", &ihdr);
    for (kind, body) in image.colour {
        w.chunk(kind, body);
    }
    let plte: Vec<u8> = order
        .iter()
        .flat_map(|&i| {
            let [r, g, b, _] = entry(i);
            [r, g, b]
        })
        .collect();
    w.chunk(b"PLTE", &plte);
    let alphas: Vec<u8> = order
        .iter()
        .map(|&i| entry(i)[3])
        .take_while(|&a| a < 255)
        .collect();
    if !alphas.is_empty() {
        w.chunk(b"tRNS", &alphas);
    }
    if let Some(phys) = image.phys {
        w.chunk(b"pHYs", phys);
    }
    w.chunk(b"IDAT", &data);
    w.chunk(b"IEND", &[]);
    (w.out, n)
}
