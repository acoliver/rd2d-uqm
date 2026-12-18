//! The CPU composition of one presented frame into the logical RGBA buffer.
//!
//! Both the RD presenter (which uploads the buffer as its source texture) and
//! the headless display (which hands it back as the captured frame) compose
//! through here, so a headless capture and a window show the same pixels
//! before any output scaling.

use uqm_engine::graphics::canvas::Canvas;
use uqm_engine::graphics::dcq::Screen;
use uqm_engine::graphics::geometry::Rect;
use uqm_engine::graphics::state::{SCREEN_HEIGHT, SCREEN_WIDTH};
use uqm_engine::host::{Layer, PresentFrame};
use uqm_engine::logging::diagnostic;

/// The logical composition size: the fixed-window RD path never composes at
/// another size (no xBRZ, no scanlines).
pub(crate) const LOGICAL: [u32; 2] = [SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32];

/// Compose the ordered layers over black into a fresh top-first RGBA buffer.
///
/// Canvas words carry RGB in their high three bytes (`0xRRGGBBXX`); the
/// low byte never carries alpha, so `PixelFormat::has_alpha` decides whether
/// a canvas contributes any of its own alpha. Clipping, blending and the
/// draw order match the stock display exactly, minus its filters.
pub(crate) fn compose_layers<'a>(
    frame: &PresentFrame<'_>,
    composed: &'a mut Vec<u8>,
) -> &'a mut [u8] {
    // Opaque black base so the blend math has full destination alpha. Built
    // by row copies: this runs once per captured present, and a per-pixel
    // loop dominates an unoptimized replay.
    let row = [0, 0, 0, 255].repeat(LOGICAL[0] as usize);
    composed.clear();
    for _ in 0..LOGICAL[1] {
        composed.extend_from_slice(&row);
    }
    for layer in &frame.layers {
        match layer {
            Layer::Screen {
                screen,
                canvas,
                alpha,
                rect,
            } => {
                composite_screen(composed, *screen, canvas, *alpha, *rect);
            }
            Layer::Color { rgba } => blend_color(composed, *rgba),
        }
    }
    composed
}

/// Blend one screen canvas into `pixels`, clipped to `rect` when given.
fn composite_screen(
    pixels: &mut [u8],
    screen: i32,
    canvas: &Canvas,
    alpha: u8,
    rect: Option<Rect>,
) {
    if canvas.is_indexed() {
        diagnostic(&format!(
            "RD2D: screen {screen} is indexed; composition skips it"
        ));
        return;
    }
    let width = canvas.width().max(0) as usize;
    let height = canvas.height().max(0) as usize;
    if width == 0 || height == 0 {
        return;
    }
    let words = canvas.words();
    let has_alpha = canvas.format().has_alpha();
    let (clip_x0, clip_y0, clip_x1, clip_y1) = match rect {
        Some(rect) => {
            let x0 = rect.corner.x.max(0) as usize;
            let y0 = rect.corner.y.max(0) as usize;
            let x1 = (rect.corner.x + rect.extent.width).max(0) as usize;
            let y1 = (rect.corner.y + rect.extent.height).max(0) as usize;
            (
                x0,
                y0,
                x1.min(LOGICAL[0] as usize),
                y1.min(LOGICAL[1] as usize),
            )
        }
        None => (0, 0, LOGICAL[0] as usize, LOGICAL[1] as usize),
    };
    if clip_x0 >= clip_x1 || clip_y0 >= clip_y1 {
        return;
    }
    let layer_alpha = u16::from(alpha);
    // Rows and columns past the canvas contribute nothing.
    let clip_x1 = clip_x1.min(width);
    let clip_y1 = clip_y1.min(height);
    if clip_x0 >= clip_x1 {
        return;
    }
    let opaque = layer_alpha == 255 && !has_alpha;
    // Recorded transitions use an eight-bit fixed-point weight (alpha/256).
    // Fades and other screen layers use normalized alpha instead.
    let denominator = if screen == Screen::Transition as i32 {
        256
    } else {
        255
    };
    for y in clip_y0..clip_y1 {
        // SDL composites at absolute canvas coordinates; the source rect
        // equals the destination rect. A clipped patch at (5,7) reads from
        // row 7 of the canvas, not from row 0.
        let source = &words[y * width + clip_x0..y * width + clip_x1];
        let start = (y * LOGICAL[0] as usize + clip_x0) * 4;
        let destination = &mut pixels[start..start + source.len() * 4];
        if opaque {
            for (pixel, word) in destination.as_chunks_mut::<4>().0.iter_mut().zip(source) {
                *pixel = (word | 0xff).to_be_bytes();
            }
            continue;
        }
        for (pixel, word) in destination.as_chunks_mut::<4>().0.iter_mut().zip(source) {
            blend_pixel(
                pixel,
                [
                    (word >> 24) as u8,
                    (word >> 16) as u8,
                    (word >> 8) as u8,
                    if has_alpha { *word as u8 } else { 0xff },
                ],
                layer_alpha,
                denominator,
            );
        }
    }
}

/// Blend one fade colour over the whole frame.
fn blend_color(pixels: &mut [u8], rgba: [u8; 4]) {
    for destination in pixels.as_chunks_mut::<4>().0 {
        // Apply the fade alpha once: preserve the original RGB and set source
        // alpha to 255, then pass the fade amount as the blend multiplier.
        // blend_pixel computes (src * alpha + dst * (255 - alpha)), so passing
        // the fade RGB with alpha=255 and multiplying by the fade amount once
        // gives the correct single application.
        blend_pixel(
            destination,
            [rgba[0], rgba[1], rgba[2], 255],
            u16::from(rgba[3]),
            255,
        );
    }
}

/// Straight-alpha source-over of `source` (already scaled to `alpha`'s
/// contribution) onto one destination pixel.
fn blend_pixel(destination: &mut [u8], source: [u8; 4], alpha: u16, denominator: u16) {
    let source_alpha = u16::from(source[3]) * alpha / 255;
    if source_alpha == 0 {
        return;
    }
    if source_alpha == 255 {
        destination.copy_from_slice(&source);
        return;
    }
    let inverse = denominator - source_alpha;
    for (destination, source_channel) in destination.iter_mut().zip(source) {
        *destination = ((u16::from(source_channel) * source_alpha
            + u16::from(*destination) * inverse)
            / denominator) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::graphics::canvas::PixelFormat as CanvasFormat;

    fn canvas(format: CanvasFormat, width: i32, height: i32, words: &[u32]) -> Canvas {
        let mut canvas = Canvas::new(format, width, height);
        canvas.words_mut().copy_from_slice(words);
        canvas
    }

    #[test]
    fn transition_weights_are_fixed_point_except_at_opaque_endpoint() {
        let source = canvas(CanvasFormat::Rgbx, 1, 1, &[0x00ffff00]);
        let mut pixel = [255, 0, 0, 255];
        let transition = Screen::Transition as i32;
        composite_screen(&mut pixel, transition, &source, 0, None);
        assert_eq!(pixel, [255, 0, 0, 255]);
        composite_screen(&mut pixel, transition, &source, 128, None);
        assert_eq!(pixel, [127, 127, 127, 255]);
        composite_screen(&mut pixel, transition, &source, 255, None);
        assert_eq!(pixel, [0, 255, 255, 255]);
        blend_color(&mut pixel, [255, 0, 0, 128]);
        assert_eq!(pixel, [128, 127, 127, 255]);
    }

    #[test]
    fn composition_is_opaque_base_then_clipped_transition_then_fade_then_patch() {
        // The presentation contract: layer order, clip behaviour outside the
        // clip, and the RGB channel order of canvas words.
        let base = canvas(
            CanvasFormat::Rgbx,
            2,
            2,
            &[0xff000000, 0x00ff0000, 0x0000ff00, 0xffffff00],
        );
        let transition = canvas(CanvasFormat::Rgba, 2, 2, &[0x00ffffff, 0, 0, 0]);
        // The patch verifies absolute-coordinate compositing (SDL parity):
        // a 2x2 Rgbx canvas whose distinctive colour is NOT at the clip's
        // origin. Under the fix the source rect equals the destination rect,
        // so a clip at (1,1) with size (1,1) reads the canvas pixel at (1,1)
        // (0x123456), not a tile offset from the clip. If compositing used
        // tile-relative coordinates it would read pixel (0,0) (black) instead.
        let patch = canvas(
            CanvasFormat::Rgbx,
            2,
            2,
            &[0x00000000, 0x00000000, 0x00000000, 0x12345600],
        );
        let frame = PresentFrame {
            force_redraw: 1,
            transition: 1,
            fade: 0,
            layers: vec![
                Layer::Screen {
                    screen: 0,
                    canvas: &base,
                    alpha: 255,
                    rect: None,
                },
                Layer::Screen {
                    screen: 1,
                    canvas: &transition,
                    alpha: 128,
                    rect: Some(Rect::new(0, 0, 1, 1)),
                },
                Layer::Color {
                    rgba: [0, 0, 0, 64],
                },
                Layer::Screen {
                    screen: 2,
                    canvas: &patch,
                    alpha: 255,
                    rect: Some(Rect::new(1, 1, 1, 1)),
                },
            ],
        };
        let mut composed = Vec::new();
        let composed = compose_layers(&frame, &mut composed);
        let pixel = |index: usize| {
            [
                composed[index * 4],
                composed[index * 4 + 1],
                composed[index * 4 + 2],
                composed[index * 4 + 3],
            ]
        };
        // Red base, clipped cyan transition at half alpha over red (0,0),
        // then a uniform fade toward black, then a clipped patch at (1,0).
        // Under absolute coordinates (SDL parity), the patch canvas's
        // source pixel (1,0) reads from canvas position (1,0), which holds
        // 0x123456. The patch is opaque and replaces the faded base.
        // Pixel (1,0): patch at (1,0) over faded base. Opaque patch replaces dest.
        let patched = pixel(LOGICAL[0] as usize + 1);
        assert_eq!(patched, [0x12, 0x34, 0x56, 0xff]);
        // Pixel 0: half-alpha cyan over red, faded by 64/255 toward black.
        // Cyan over red at 128 alpha: (127, 128, 128). Fade: *191/255.
        let faded = pixel(0);
        assert_eq!(faded, [95, 95, 95, 0xff]);
        // Row (0,1) has no clip/patch effects, just the base green faded by 64/255.
        // The second row is [red,green,blue,white], so pixel (0,1) is faded green.
        let green_base = pixel(1);
        assert_eq!(green_base, [0, 191, 0, 255]);
    }

    #[test]
    fn canvas_word_channels_map_to_rgba_in_order() {
        let source = canvas(CanvasFormat::Rgbx, 1, 1, &[0xa1b2c300]);
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers: vec![Layer::Screen {
                screen: 0,
                canvas: &source,
                alpha: 255,
                rect: None,
            }],
        };
        let mut composed = Vec::new();
        let composed = compose_layers(&frame, &mut composed);
        // The high three bytes are R, G, B; the low byte never leaks in.
        let first = 0;
        assert_eq!(composed[first * 4], 0xa1);
        assert_eq!(composed[first * 4 + 1], 0xb2);
        assert_eq!(composed[first * 4 + 2], 0xc3);
        assert_eq!(composed[first * 4 + 3], 0xff);
    }
}
