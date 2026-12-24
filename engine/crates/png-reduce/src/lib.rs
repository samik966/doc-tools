//! Makes PNG files smaller by storing them with a palette of at most 256
//! colours (ADR 0018). An image with that few colours keeps every pixel; a
//! fuller one is quantised (median cut, then k-means) and dithered, unless
//! the colours lost would show.
//!
//! Pure Rust, no I/O: the wasm crate `image-wasm` exposes it.

mod decode;
mod encode;
mod quantize;

/// Why an image wasn't reduced.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a PNG, or damaged.
    Unreadable,
    /// Animated, turned by Exif, or with a chunk this decoder can't honour.
    Unsupported,
    /// More pixels than the caller allows.
    TooLarge,
}

impl Error {
    /// Stable code, the same as the web app's `EngineError` codes.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable_image",
            Self::Unsupported => "unsupported_format",
            Self::TooLarge => "too_large",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unreadable => "The PNG can't be read.",
            Self::Unsupported => "This PNG can't be stored with a palette.",
            Self::TooLarge => "The PNG has too many pixels to reduce here.",
        })
    }
}

/// What reduction gave.
#[derive(Debug)]
pub enum Outcome {
    /// An indexed PNG with `colours` entries; `exact` if every pixel is kept.
    Palette {
        png: Vec<u8>,
        colours: usize,
        exact: bool,
    },
    /// Only an exact palette was allowed, and one would lose detail: more
    /// than 256 colours, or 16-bit samples.
    NotLossless,
    /// Reducing to 256 colours would visibly change the image.
    TooDetailed,
}

/// Largest picture decoded, whatever the caller allows: 4 bytes a pixel must
/// stay addressable on wasm32.
const PIXEL_CAP: u64 = 1 << 28;

/// The most mean squared error (in the quantiser's weighted space, before
/// dithering) allowed at `quality` (0–1). Calibrated on samples: a detailed
/// photo at 256 colours (5.3e-4, hard to tell from the original) passes at
/// 75%; a smooth gradient over varying transparency (7.4e-4, visibly banded)
/// passes only at 60%; screenshots and drawings are near 1e-6.
fn max_error(quality: f32) -> f32 {
    let q = quality.clamp(0.0, 1.0);
    0.0096 * (1.0 - q).powi(2)
}

/// Reduce a PNG file. With `quality` `None`, only an exact palette is made.
/// Colour profile, gamma and pixel size chunks are written back unchanged.
pub fn reduce_png(data: &[u8], quality: Option<f32>, max_pixels: u64) -> Result<Outcome, Error> {
    let d = decode::decode(data, max_pixels.min(PIXEL_CAP))?;
    if !d.exact && quality.is_none() {
        return Ok(Outcome::NotLossless);
    }
    let image = Pixels {
        width: d.width,
        height: d.height,
        rgba: &d.rgba,
        colour: &d.colour,
        phys: d.phys.as_deref(),
    };
    // 16-bit samples rounded to 8 already lose precision: never "exact".
    Ok(match image.reduce(quality) {
        Outcome::Palette { png, colours, .. } if !d.exact => Outcome::Palette {
            png,
            colours,
            exact: false,
        },
        other => other,
    })
}

/// Reduce straight RGBA pixels (as drawn on a canvas, colours in sRGB).
///
/// `iccp` is the body of an iCCP chunk describing the pixels' colours (a
/// Display P3 canvas), written into the result as it is.
pub fn reduce_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    quality: Option<f32>,
    iccp: Option<&[u8]>,
) -> Result<Outcome, Error> {
    let pixels = u64::from(width) * u64::from(height);
    if width == 0 || pixels * 4 != rgba.len() as u64 {
        return Err(Error::Unreadable);
    }
    if pixels > PIXEL_CAP {
        return Err(Error::TooLarge);
    }
    let colour: Vec<([u8; 4], Vec<u8>)> =
        iccp.map(|b| (*b"iCCP", b.to_vec())).into_iter().collect();
    Ok(Pixels {
        width,
        height,
        rgba,
        colour: &colour,
        phys: None,
    }
    .reduce(quality))
}

struct Pixels<'a> {
    width: u32,
    height: u32,
    rgba: &'a [u8],
    colour: &'a [([u8; 4], Vec<u8>)],
    phys: Option<&'a [u8]>,
}

impl Pixels<'_> {
    fn reduce(&self, quality: Option<f32>) -> Outcome {
        if let Some(found) = quantize::exact_colours(self.rgba, 256) {
            let palette: Vec<[u8; 4]> = found.colours().map(u32::to_le_bytes).collect();
            let indices: Vec<u8> = self
                .rgba
                .chunks_exact(4)
                .map(|p| found.index(quantize::key(quantize::pixel(p))))
                .collect();
            let (png, colours) = self.encode(&indices, &palette);
            return Outcome::Palette {
                png,
                colours,
                exact: true,
            };
        }
        let Some(quality) = quality else {
            return Outcome::NotLossless;
        };
        let (colours, error) = quantize::palette(self.rgba, 256);
        if error > max_error(quality) {
            return Outcome::TooDetailed;
        }
        let palette: Vec<[u8; 4]> = colours.into_iter().map(quantize::from_space).collect();
        let indices = quantize::remap(self.rgba, self.width as usize, &palette);
        let (png, colours) = self.encode(&indices, &palette);
        Outcome::Palette {
            png,
            colours,
            exact: false,
        }
    }

    fn encode(&self, indices: &[u8], palette: &[[u8; 4]]) -> (Vec<u8>, usize) {
        encode::encode(&encode::Image {
            width: self.width,
            height: self.height,
            indices,
            palette,
            colour: self.colour,
            phys: self.phys,
        })
    }
}

#[cfg(test)]
mod tests;
