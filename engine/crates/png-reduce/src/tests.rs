//! Decoder tests build PNGs in every colour type, bit depth, filter and
//! interlace from known pixels; the encoder's output is decoded back.

#![allow(clippy::indexing_slicing, clippy::panic, clippy::needless_range_loop)]

use super::*;

const SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out.extend_from_slice(&[0; 4]); // CRC: not checked
}

/// Pack samples of `depth` bits, MSB first.
fn pack(samples: &[u16], depth: u8) -> Vec<u8> {
    match depth {
        16 => samples.iter().flat_map(|s| s.to_be_bytes()).collect(),
        8 => samples.iter().map(|&s| s as u8).collect(),
        d => {
            let per = 8 / d as usize;
            samples
                .chunks(per)
                .map(|g| {
                    g.iter().enumerate().fold(0u8, |b, (k, &s)| {
                        b | ((s as u8) << (8 - d as usize * (k + 1)))
                    })
                })
                .collect()
        }
    }
}

/// Filter one row with `kind` (0–4), given the previous unfiltered row.
fn filter(kind: u8, row: &[u8], prev: &[u8], step: usize) -> Vec<u8> {
    let up = |i: usize| prev.get(i).copied().unwrap_or(0);
    let left = |i: usize| if i >= step { row[i - step] } else { 0 };
    let ul = |i: usize| if i >= step { up(i - step) } else { 0 };
    let mut out = vec![kind];
    for i in 0..row.len() {
        let p = match kind {
            0 => 0,
            1 => left(i),
            2 => up(i),
            3 => ((u16::from(left(i)) + u16::from(up(i))) / 2) as u8,
            _ => decode_paeth(left(i), up(i), ul(i)),
        };
        out.push(row[i].wrapping_sub(p));
    }
    out
}

fn decode_paeth(a: u8, b: u8, c: u8) -> u8 {
    decode::paeth(a, b, c)
}

struct Spec<'a> {
    w: u32,
    h: u32,
    color: u8,
    depth: u8,
    interlaced: bool,
    /// Samples per pixel, row-major.
    samples: &'a [u16],
    extra: &'a [(&'a [u8; 4], &'a [u8])],
}

fn build(s: &Spec<'_>) -> Vec<u8> {
    let ch = match s.color {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        _ => 4,
    };
    let step = (ch * s.depth as usize).div_ceil(8);
    let passes: Vec<(u32, u32, u32, u32)> = if s.interlaced {
        vec![
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ]
    } else {
        vec![(0, 0, 1, 1)]
    };
    let mut raw = Vec::new();
    let mut kind = 0u8;
    for (x0, y0, dx, dy) in passes {
        let mut prev: Vec<u8> = Vec::new();
        let mut y = y0;
        while y < s.h {
            let mut row = Vec::new();
            let mut x = x0;
            while x < s.w {
                let at = (y * s.w + x) as usize * ch;
                row.extend_from_slice(&s.samples[at..at + ch]);
                x += dx;
            }
            if !row.is_empty() {
                let packed = pack(&row, s.depth);
                raw.extend(filter(kind % 5, &packed, &prev, step));
                kind += 1;
                prev = packed;
            }
            y += dy;
        }
    }
    let mut out = SIG.to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&s.w.to_be_bytes());
    ihdr.extend_from_slice(&s.h.to_be_bytes());
    ihdr.extend_from_slice(&[s.depth, s.color, 0, 0, u8::from(s.interlaced)]);
    chunk(&mut out, b"IHDR", &ihdr);
    for (k, b) in s.extra {
        chunk(&mut out, k, b);
    }
    // Split across small IDAT chunks, as encoders that stream do.
    for part in miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6).chunks(37) {
        chunk(&mut out, b"IDAT", part);
    }
    chunk(&mut out, b"IEND", &[]);
    out
}

fn decode(png: &[u8]) -> decode::Decoded {
    match decode::decode(png, 1 << 24) {
        Ok(d) => d,
        Err(e) => panic!("decode failed: {e:?}"),
    }
}

#[test]
fn decodes_every_colour_type_depth_filter_and_interlace() {
    let (w, h) = (13u32, 11u32);
    let n = (w * h) as usize;
    for interlaced in [false, true] {
        for (color, depth) in [
            (0, 1),
            (0, 2),
            (0, 4),
            (0, 8),
            (0, 16),
            (2, 8),
            (2, 16),
            (3, 1),
            (3, 2),
            (3, 4),
            (3, 8),
            (4, 8),
            (4, 16),
            (6, 8),
            (6, 16),
        ] {
            let max = (1u32 << depth) - 1;
            let ch = match color {
                0 | 3 => 1,
                2 => 3,
                4 => 2,
                _ => 4,
            };
            let samples: Vec<u16> = (0..n * ch)
                .map(|i| ((i as u32 * 37 + 5) % (max + 1)) as u16)
                .collect();
            let palette: Vec<u8> = (0..=max.min(255))
                .flat_map(|i| [i as u8, 255 - i as u8, (i * 7) as u8])
                .collect();
            let trns: Vec<u8> = (0..=max.min(255)).map(|i| (i * 13) as u8).collect();
            let extra: Vec<(&[u8; 4], &[u8])> = if color == 3 {
                vec![(b"PLTE", &palette), (b"tRNS", &trns)]
            } else {
                vec![]
            };
            let png = build(&Spec {
                w,
                h,
                color,
                depth,
                interlaced,
                samples: &samples,
                extra: &extra,
            });
            let d = decode(&png);
            assert_eq!((d.width, d.height), (w, h));
            let to8 = |v: u16| -> u8 {
                if depth == 16 {
                    ((u32::from(v) * 255 + 32767) / 65535) as u8
                } else {
                    (u32::from(v) * 255 / max) as u8
                }
            };
            for i in 0..n {
                let s = &samples[i * ch..i * ch + ch];
                let want = match color {
                    0 => [to8(s[0]), to8(s[0]), to8(s[0]), 255],
                    2 => [to8(s[0]), to8(s[1]), to8(s[2]), 255],
                    3 => {
                        let k = s[0] as usize;
                        [
                            palette[3 * k],
                            palette[3 * k + 1],
                            palette[3 * k + 2],
                            trns[k],
                        ]
                    }
                    4 => [to8(s[0]), to8(s[0]), to8(s[0]), to8(s[1])],
                    _ => [to8(s[0]), to8(s[1]), to8(s[2]), to8(s[3])],
                };
                assert_eq!(
                    &d.rgba[i * 4..i * 4 + 4],
                    &want,
                    "type {color} depth {depth} interlaced {interlaced} pixel {i}"
                );
            }
            assert_eq!(d.exact, depth != 16, "type {color} depth {depth}");
        }
    }
}

#[test]
fn applies_trns_to_grey_and_rgb() {
    let grey = build(&Spec {
        w: 2,
        h: 1,
        color: 0,
        depth: 8,
        interlaced: false,
        samples: &[7, 8],
        extra: &[(b"tRNS", &[0, 7])],
    });
    assert_eq!(decode(&grey).rgba, [7, 7, 7, 0, 8, 8, 8, 255]);
    let rgb = build(&Spec {
        w: 2,
        h: 1,
        color: 2,
        depth: 8,
        interlaced: false,
        samples: &[1, 2, 3, 1, 2, 4],
        extra: &[(b"tRNS", &[0, 1, 0, 2, 0, 3])],
    });
    assert_eq!(decode(&rgb).rgba, [1, 2, 3, 0, 1, 2, 4, 255]);
}

#[test]
fn refuses_what_it_cant_honour() {
    let base = |extra: &[(&[u8; 4], &[u8])]| {
        build(&Spec {
            w: 1,
            h: 1,
            color: 6,
            depth: 8,
            interlaced: false,
            samples: &[1, 2, 3, 4],
            extra,
        })
    };
    assert_eq!(
        decode::decode(&base(&[(b"acTL", &[0; 8])]), 99).err(),
        Some(Error::Unsupported)
    );
    assert_eq!(
        decode::decode(&base(&[(b"eXIf", &[0; 8])]), 99).err(),
        Some(Error::Unsupported)
    );
    assert_eq!(
        decode::decode(&base(&[(b"CgBI", &[0; 4])]), 99).err(),
        Some(Error::Unsupported)
    );
    assert_eq!(decode::decode(&base(&[]), 0).err(), Some(Error::TooLarge));
    assert_eq!(decode::decode(b"GIF89a", 99).err(), Some(Error::Unreadable));
    let mut cut = base(&[]);
    cut.truncate(cut.len() - 20);
    assert_eq!(decode::decode(&cut, 99).err(), Some(Error::Unreadable));
}

/// A gradient with soft alpha: far more than 256 colours.
fn gradient(w: u32, h: u32) -> Vec<u8> {
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&[
                (x * 255 / w) as u8,
                (y * 255 / h) as u8,
                ((x + y) % 256) as u8,
                if x < 4 { 0 } else { 255 - (y % 64) as u8 },
            ]);
        }
    }
    rgba
}

fn palette_png(outcome: Outcome) -> (Vec<u8>, usize, bool) {
    match outcome {
        Outcome::Palette {
            png,
            colours,
            exact,
        } => (png, colours, exact),
        other => panic!("no palette: {other:?}"),
    }
}

#[test]
fn keeps_every_pixel_of_an_image_with_few_colours() {
    let colours = [
        [255, 0, 0, 255],
        [0, 0, 0, 0],
        [9, 9, 9, 0],
        [1, 2, 3, 77],
        [40, 50, 60, 255],
    ];
    let rgba: Vec<u8> = (0..20 * 9).flat_map(|i| colours[i * 7 % 5]).collect();
    let png = build(&Spec {
        w: 20,
        h: 9,
        color: 6,
        depth: 8,
        interlaced: false,
        samples: &rgba.iter().map(|&v| u16::from(v)).collect::<Vec<_>>(),
        extra: &[
            (b"gAMA", &[0, 0, 177, 143]),
            (b"pHYs", &[0, 0, 11, 19, 0, 0, 11, 19, 1]),
            (b"tEXt", b"Comment\0hi"),
        ],
    });
    let (out, n, exact) =
        palette_png(reduce_png(&png, None, 1 << 20).unwrap_or_else(|e| panic!("{e:?}")));
    assert!(exact);
    assert_eq!(n, 4, "the two transparent colours are one");
    let d = decode(&out);
    for (got, want) in d.rgba.chunks(4).zip(rgba.chunks(4)) {
        if want[3] == 0 {
            assert_eq!(got[3], 0);
        } else {
            assert_eq!(got, want);
        }
    }
    assert_eq!(d.colour, vec![(*b"gAMA", vec![0, 0, 177, 143])]);
    assert_eq!(
        d.phys.as_deref(),
        Some(&[0, 0, 11, 19, 0, 0, 11, 19, 1][..])
    );
    assert!(!out.windows(4).any(|w| w == b"tEXt"));
    // 4 colours fit in 2 bits.
    assert_eq!(out[24], 2);
}

#[test]
fn reduces_a_full_colour_image_to_256_colours() {
    let (w, h) = (96, 80);
    let rgba = gradient(w, h);
    assert!(matches!(
        reduce_rgba(&rgba, w, h, None, None),
        Ok(Outcome::NotLossless)
    ));
    let (png, n, exact) =
        palette_png(reduce_rgba(&rgba, w, h, Some(0.6), None).unwrap_or_else(|e| panic!("{e:?}")));
    assert!(!exact);
    assert!(n <= 256 && n > 128, "{n} colours");
    let d = decode(&png);
    // Transparent stays transparent; the rest stays close on average.
    let mut total = 0u64;
    for (got, want) in d.rgba.chunks(4).zip(rgba.chunks(4)) {
        if want[3] == 0 {
            assert_eq!(got[3], 0);
        }
        total += got
            .iter()
            .zip(want)
            .map(|(&a, &b)| u64::from(a.abs_diff(b)))
            .sum::<u64>();
    }
    let mean = total as f64 / (rgba.len() as f64);
    assert!(mean < 6.0, "mean error {mean}");
}

#[test]
fn reduces_16_bit_only_when_loss_is_allowed() {
    let samples: Vec<u16> = (0..4 * 4 * 3).map(|i| (i * 1000) as u16).collect();
    let png = build(&Spec {
        w: 4,
        h: 4,
        color: 2,
        depth: 16,
        interlaced: false,
        samples: &samples,
        extra: &[],
    });
    assert!(matches!(
        reduce_png(&png, None, 99),
        Ok(Outcome::NotLossless)
    ));
    let (_, _, exact) =
        palette_png(reduce_png(&png, Some(0.75), 99).unwrap_or_else(|e| panic!("{e:?}")));
    assert!(!exact);
}

#[test]
fn rejects_rgba_of_the_wrong_length() {
    assert_eq!(
        reduce_rgba(&[0; 15], 2, 2, None, None).err(),
        Some(Error::Unreadable)
    );
}

#[test]
fn keeps_an_opaque_image_with_very_many_colours_opaque() {
    // Noise: more than 2^18 distinct colours, so the histogram rounds.
    let (w, h) = (600u32, 450u32);
    let mut v = 1u32;
    let rgba: Vec<u8> = (0..w * h)
        .flat_map(|_| {
            v ^= v << 13;
            v ^= v >> 17;
            v ^= v << 5;
            let [r, g, b, _] = v.to_le_bytes();
            [r, g, b, 255]
        })
        .collect();
    let (png, _, _) =
        palette_png(reduce_rgba(&rgba, w, h, Some(0.0), None).unwrap_or_else(|e| panic!("{e:?}")));
    assert!(!png.windows(4).any(|c| c == b"tRNS"));
    assert!(decode(&png).rgba.chunks(4).all(|p| p[3] == 255));
}

#[test]
fn keeps_opaque_pixels_opaque_beside_soft_edges() {
    // Opaque noise inside, a soft transparent edge around it.
    let (w, h) = (200u32, 160u32);
    let mut v = 7u32;
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            v ^= v << 13;
            v ^= v >> 17;
            v ^= v << 5;
            let [r, g, b, _] = v.to_le_bytes();
            let edge = x.min(y).min(w - 1 - x).min(h - 1 - y);
            let a = if edge >= 12 { 255 } else { (edge * 21) as u8 };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    let (png, _, _) =
        palette_png(reduce_rgba(&rgba, w, h, Some(0.0), None).unwrap_or_else(|e| panic!("{e:?}")));
    let out = decode(&png).rgba;
    for (o, i) in out.chunks(4).zip(rgba.chunks(4)) {
        assert_eq!(o[3] == 255, i[3] == 255, "{i:?} became {o:?}");
    }
}

#[test]
fn judges_banding_by_visible_pixels_only() {
    // The fixture is refused at 75%; a wide transparent margin mustn't
    // change that.
    let inner = decode(include_bytes!("../../../../tests/fixtures/gradient.png"));
    let (w, h) = (inner.width as usize, inner.height as usize);
    let (pw, ph) = (w * 3, h * 3);
    let mut rgba = vec![0u8; pw * ph * 4];
    for y in 0..h {
        let to = ((y + h) * pw + w) * 4;
        rgba[to..to + w * 4].copy_from_slice(&inner.rgba[y * w * 4..(y + 1) * w * 4]);
    }
    let reduce =
        |rgba: &[u8], w: usize, h: usize| reduce_rgba(rgba, w as u32, h as u32, Some(0.75), None);
    assert!(matches!(
        reduce(&inner.rgba, w, h),
        Ok(Outcome::TooDetailed)
    ));
    assert!(matches!(reduce(&rgba, pw, ph), Ok(Outcome::TooDetailed)));
}

#[test]
fn carries_only_the_first_colour_chunks_before_the_image_data() {
    let rgba: Vec<u16> = (0..4 * 4).flat_map(|i| [i * 9, 0, 0, 255]).collect();
    let mut png = build(&Spec {
        w: 4,
        h: 4,
        color: 6,
        depth: 8,
        interlaced: false,
        samples: &rgba,
        extra: &[(b"gAMA", &[0, 0, 177, 143]), (b"gAMA", &[0, 1, 0, 0])],
    });
    // A late sRGB and pHYs, before IEND: ignored by decoders, so dropped.
    let iend = png.len() - 12;
    let tail = png.split_off(iend);
    chunk(&mut png, b"sRGB", &[0]);
    chunk(&mut png, b"pHYs", &[0, 0, 11, 19, 0, 0, 11, 19, 1]);
    png.extend_from_slice(&tail);
    let d = decode(&png);
    assert_eq!(d.colour, vec![(*b"gAMA", vec![0, 0, 177, 143])]);
    assert_eq!(d.phys, None);
}

#[test]
fn takes_the_first_palette_and_transparency() {
    let indices: Vec<u16> = (0..4 * 2).map(|i| i % 2).collect();
    let png = |extra: &[(&[u8; 4], &[u8])]| {
        build(&Spec {
            w: 4,
            h: 2,
            color: 3,
            depth: 8,
            interlaced: false,
            samples: &indices,
            extra,
        })
    };
    let plte: &[u8] = &[10, 20, 30, 40, 50, 60];
    // Repeated tRNS: the first wins.
    let d = decode(&png(&[
        (b"PLTE", plte),
        (b"tRNS", &[255, 0]),
        (b"tRNS", &[0, 255]),
    ]));
    assert_eq!(&d.rgba[..8], &[10, 20, 30, 255, 40, 50, 60, 0]);
    // tRNS before PLTE is ignored; a second PLTE too.
    let d = decode(&png(&[
        (b"tRNS", &[0, 0]),
        (b"PLTE", plte),
        (b"PLTE", &[1, 1, 1, 2, 2, 2]),
    ]));
    assert_eq!(&d.rgba[..8], &[10, 20, 30, 255, 40, 50, 60, 255]);
}

#[test]
fn writes_the_colour_profile_it_is_given() {
    let rgba: Vec<u8> = (0..8 * 8)
        .flat_map(|i| [i as u8 * 3, 200, 0, 255])
        .collect();
    let iccp = b"P3\0\0compressed profile";
    let (png, _, _) =
        palette_png(reduce_rgba(&rgba, 8, 8, None, Some(iccp)).unwrap_or_else(|e| panic!("{e:?}")));
    let d = decode(&png);
    assert_eq!(d.colour, vec![(*b"iCCP", iccp.to_vec())]);
    let at = |k: &[u8]| png.windows(4).position(|w| w == k);
    assert!(at(b"iCCP") < at(b"PLTE"));
}
