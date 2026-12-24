//! PNG decoding into canvases, preserving UQM's indexed-colour and tRNS
//! contract (png2sdl.c, derived from SDL_image) and the screen-format
//! conversion the C loader applied to true-colour images.
use super::{Canvas, PixelFormat};
use crate::graphics::geometry::Color;
use png::{BitDepth, ColorType};

/// A decoded image before the animation file's transparency is applied.
#[derive(Debug)]
pub struct Decoded {
    canvas: Canvas,
}

fn samples(row: &[u8], depth: BitDepth, count: usize) -> Vec<u16> {
    let bits = depth as usize;
    (0..count)
        .map(|i| match depth {
            BitDepth::Sixteen => u16::from_be_bytes([row[2 * i], row[2 * i + 1]]),
            BitDepth::Eight => u16::from(row[i]),
            _ => u16::from((row[i * bits / 8] >> (8 - bits - i * bits % 8)) & ((1 << bits) - 1)),
        })
        .collect()
}

/// How a PNG marks its transparent pixels.
enum Transparency {
    Opaque,
    Key(u32),
    /// Each palette entry has its own alpha.
    PaletteAlpha,
}

impl Transparency {
    fn of(info: &png::Info<'_>) -> Result<Self, crate::resource::Cause> {
        let Some(trans) = info.trns.as_deref() else {
            return Ok(Self::Opaque);
        };
        match info.color_type {
            ColorType::Indexed => Ok(Self::of_palette(trans)),
            ColorType::Rgb => {
                let (r, g, b) = if info.bit_depth == BitDepth::Sixteen {
                    (trans[1], trans[3], trans[5])
                } else {
                    (trans[0], trans[1], trans[2])
                };
                Ok(Self::Key(rgba(r, g, b, 0)))
            }
            other => Err(format!("unsupported PNG transparency for {other:?} images").into()),
        }
    }

    /// A single fully transparent entry among opaque ones is a key.
    fn of_palette(trans: &[u8]) -> Self {
        let mut transparent = (0u32..).zip(trans).filter(|(_, &alpha)| alpha == 0);
        let first = transparent.next();
        if transparent.next().is_some() || trans.iter().any(|&alpha| alpha != 0 && alpha != 255) {
            return Self::PaletteAlpha;
        }
        first.map_or(Self::Opaque, |(index, _)| Self::Key(index))
    }
}

/// Converts the samples of one pixel to a canvas pixel.
struct PixelReader<'a> {
    info: &'a png::Info<'a>,
    palette_alpha: bool,
}

impl PixelReader<'_> {
    fn format(&self) -> PixelFormat {
        match self.info.color_type {
            ColorType::Indexed if !self.palette_alpha => PixelFormat::Indexed,
            ColorType::Grayscale => PixelFormat::Indexed,
            ColorType::Rgb => PixelFormat::Rgbx,
            ColorType::Indexed | ColorType::GrayscaleAlpha | ColorType::Rgba => PixelFormat::Rgba,
        }
    }

    fn byte(&self, sample: u16) -> u8 {
        if self.info.bit_depth == BitDepth::Sixteen {
            (sample >> 8) as u8
        } else {
            sample as u8
        }
    }

    fn gray(&self, sample: u16) -> u8 {
        let bits = self.info.bit_depth as u8;
        if bits < 8 {
            (sample * 255 / ((1 << bits) - 1)) as u8
        } else {
            self.byte(sample)
        }
    }

    fn palette_pixel(&self, index: usize) -> Result<u32, crate::resource::Cause> {
        let palette = self.info.palette.as_deref();
        let rgb = palette
            .and_then(|p| p.get(index * 3..index * 3 + 3))
            .ok_or("PNG palette index exceeds PLTE entries")?;
        let trans = self.info.trns.as_deref();
        let alpha = trans.and_then(|t| t.get(index)).copied().unwrap_or(255);
        Ok(rgba(rgb[0], rgb[1], rgb[2], alpha))
    }

    fn pixel(&self, input: &[u16]) -> Result<u32, crate::resource::Cause> {
        let byte = |channel: usize| self.byte(input[channel]);
        Ok(match self.info.color_type {
            ColorType::Indexed if self.palette_alpha => {
                self.palette_pixel(usize::from(input[0]))?
            }
            ColorType::Indexed => u32::from(input[0]),
            ColorType::Grayscale => u32::from(self.gray(input[0])),
            ColorType::GrayscaleAlpha => rgba(byte(0), byte(0), byte(0), byte(1)),
            ColorType::Rgb => rgba(byte(0), byte(1), byte(2), 0),
            ColorType::Rgba => rgba(byte(0), byte(1), byte(2), byte(3)),
        })
    }
}

/// Decode a PNG file.
pub fn decode(bytes: &[u8]) -> Result<Decoded, crate::resource::Cause> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info()?;
    let info = reader.info().clone();
    let width = i32::try_from(info.width)?;
    let height = i32::try_from(info.height)?;
    let mut buffer = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("PNG dimensions overflow")?
    ];
    let output = reader.next_frame(&mut buffer)?;
    let transparency = Transparency::of(&info)?;
    let pixels = PixelReader {
        info: &info,
        palette_alpha: matches!(transparency, Transparency::PaletteAlpha),
    };
    let mut canvas = Canvas::new(pixels.format(), width, height);
    let channels = info.color_type.samples();
    for y in 0..height as usize {
        let row = &buffer[y * output.line_size..(y + 1) * output.line_size];
        let row = samples(row, info.bit_depth, width as usize * channels);
        for x in 0..width as usize {
            let pixel = pixels.pixel(&row[x * channels..(x + 1) * channels])?;
            canvas.set_pixel(x as i32, y as i32, pixel);
        }
    }
    if canvas.is_indexed() {
        let colors = palette_colors(&info);
        canvas.set_palette_colors(0, &colors);
    }
    canvas.set_color_key(match transparency {
        Transparency::Key(key) => Some(key),
        Transparency::Opaque | Transparency::PaletteAlpha => None,
    });
    Ok(Decoded { canvas })
}

fn palette_colors(info: &png::Info<'_>) -> Vec<Color> {
    if info.color_type == ColorType::Grayscale {
        (0..=255).map(|v| Color::rgb(v, v, v)).collect()
    } else {
        info.palette
            .as_deref()
            .unwrap_or_default()
            .as_chunks::<3>()
            .0
            .iter()
            .take(1 << info.bit_depth as u8)
            .map(|c| Color::rgb(c[0], c[1], c[2]))
            .collect()
    }
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from(r) << 24 | u32::from(g) << 16 | u32::from(b) << 8 | u32::from(a)
}

impl Decoded {
    pub fn is_indexed(&self) -> bool {
        self.canvas.is_indexed()
    }

    /// The decoded pixels without the screen-format conversion, for font
    /// glyphs which only read their intensity or alpha.
    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    /// Apply an animation entry's transparency: a palette index for indexed
    /// images, black for `0` on true-colour images, none for `-1`.
    pub fn apply_transparency(&mut self, transparent: i32) {
        if self.canvas.is_indexed() {
            if transparent >= 0 {
                self.canvas.set_transparent_index(transparent);
            }
        } else if transparent == 0 {
            self.canvas.set_color_key(Some(0));
        }
        if transparent == -1 {
            self.canvas.set_transparent_index(-1);
        }
    }

    /// The image in display format: indexed images unchanged, true-colour
    /// images as `TFB_DisplayFormatAlpha` converted them. A keyed RGBA image
    /// loses the alpha of its key-coloured pixels and stops blending.
    pub fn into_display_canvas(self) -> Canvas {
        let mut canvas = self.canvas;
        if canvas.format() == PixelFormat::Rgba {
            match canvas.color_key() {
                Some(key) => {
                    let key = key & 0xffff_ff00;
                    for pixel in canvas.words_mut() {
                        if *pixel & 0xffff_ff00 == key {
                            *pixel &= 0xffff_ff00;
                        }
                    }
                    canvas.set_color_key(Some(key));
                    canvas.set_blend(false);
                }
                None => canvas.set_blend(true),
            }
        } else if canvas.format() == PixelFormat::Rgbx {
            canvas.set_blend(false);
        }
        canvas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(
        color: ColorType,
        depth: BitDepth,
        width: u32,
        data: &[u8],
        plte: Option<&[u8]>,
        trns: Option<&[u8]>,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, 1);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if let Some(plte) = plte {
                encoder.set_palette(plte.to_vec());
            }
            if let Some(trns) = trns {
                encoder.set_trns(trns.to_vec());
            }
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn indexed_with_one_transparent_entry_becomes_a_keyed_palette() {
        let png = encode(
            ColorType::Indexed,
            BitDepth::Eight,
            2,
            &[0, 1],
            Some(&[1, 2, 3, 4, 5, 6]),
            Some(&[255, 0]),
        );
        let decoded = decode(&png).unwrap();
        assert!(decoded.is_indexed());
        assert_eq!(decoded.canvas().color_key(), Some(1));
        assert_eq!(decoded.canvas().palette().unwrap()[1], Color::rgb(4, 5, 6));
        assert_eq!(
            decoded.canvas().palette().unwrap()[2],
            Color::rgb(255, 255, 255)
        );
    }

    #[test]
    fn partially_transparent_palettes_expand_to_rgba() {
        let png = encode(
            ColorType::Indexed,
            BitDepth::Eight,
            1,
            &[0],
            Some(&[9, 8, 7]),
            Some(&[128]),
        );
        let canvas = decode(&png).unwrap().into_display_canvas();
        assert_eq!(canvas.format(), PixelFormat::Rgba);
        assert_eq!(canvas.words(), &[0x0908_0780]);
        assert!(canvas.blend());
    }

    #[test]
    fn rgb_images_become_rgbx_and_black_keys_follow_the_animation_entry() {
        let png = encode(
            ColorType::Rgb,
            BitDepth::Eight,
            2,
            &[0, 0, 0, 1, 2, 3],
            None,
            None,
        );
        let mut decoded = decode(&png).unwrap();
        decoded.apply_transparency(0);
        let canvas = decoded.into_display_canvas();
        assert_eq!(canvas.words(), &[0, 0x0102_0300]);
        assert_eq!(canvas.color_key(), Some(0));
        assert!(!canvas.blend());
    }

    #[test]
    fn keyed_rgba_images_clear_key_alpha_and_stop_blending() {
        let png = encode(
            ColorType::Rgba,
            BitDepth::Eight,
            2,
            &[0, 0, 0, 200, 1, 2, 3, 255],
            None,
            None,
        );
        let mut decoded = decode(&png).unwrap();
        decoded.apply_transparency(0);
        let canvas = decoded.into_display_canvas();
        assert_eq!(canvas.words(), &[0, 0x0102_03ff]);
        assert!(!canvas.blend());
    }
}
