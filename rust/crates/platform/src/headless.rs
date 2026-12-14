//! The headless display: the explicit no-window policy for replay and for
//! test or proof subprocesses that are not native evidence.
//!
//! It composes each presented frame into the logical RGBA buffer on the CPU
//! (the same composition the RD presenter uploads) and, when the frame is
//! captured, hands that buffer back at the configured output size by nearest
//! scaling with the logical aspect kept. It opens no window, reads no events
//! and shows nothing, so a deterministic run needs no desktop.
//!
//! It is never chosen by an interactive launch: the process platform picks it
//! for a replay, and `--headless-display` picks it for a scripted run. It has
//! no OS window, so it cannot publish native-window evidence.

use crate::compose::{compose_layers, LOGICAL};
use uqm_engine::graphics::presentation_diagnostics::PresentationSample;
use uqm_engine::graphics::presented_frame::PresentedFrame;
#[cfg(feature = "debug-process")]
use uqm_engine::host::WindowToken;
use uqm_engine::host::{Display, PresentFrame};

/// A display that composes frames in memory.
pub struct HeadlessDisplay {
    output: (u32, u32),
    composed: Vec<u8>,
    presentation_count: u64,
    samples: Vec<PresentationSample>,
}

impl HeadlessDisplay {
    /// Open a display whose captured frames are `width` by `height`.
    ///
    /// # Errors
    ///
    /// A non-positive size.
    pub fn open(width: i32, height: i32) -> Result<Self, String> {
        Ok(Self {
            output: output_size(width, height)?,
            composed: Vec::new(),
            presentation_count: 0,
            samples: Vec::new(),
        })
    }
}

fn output_size(width: i32, height: i32) -> Result<(u32, u32), String> {
    match (u32::try_from(width), u32::try_from(height)) {
        (Ok(width @ 1..), Ok(height @ 1..)) => Ok((width, height)),
        _ => Err("invalid video dimensions".into()),
    }
}

/// The logical frame at the output size: nearest scaling by the largest
/// factor that fits, centered, with black bars where the aspect differs.
fn scale_to_output(logical: &[u8], (width, height): (u32, u32)) -> Vec<u8> {
    let [logical_width, logical_height] = LOGICAL;
    if (width, height) == (logical_width, logical_height) {
        return logical.to_vec();
    }
    let scale = (f64::from(width) / f64::from(logical_width))
        .min(f64::from(height) / f64::from(logical_height));
    let view_width = (f64::from(logical_width) * scale).round() as u32;
    let view_height = (f64::from(logical_height) * scale).round() as u32;
    let left = (width - view_width.min(width)) / 2;
    let top = (height - view_height.min(height)) / 2;
    let mut output = vec![0; width as usize * height as usize * 4];
    for pixel in output.as_chunks_mut::<4>().0 {
        pixel[3] = u8::MAX;
    }
    for y in 0..view_height.min(height) {
        let source_y = ((f64::from(y) / scale) as u32).min(logical_height - 1);
        for x in 0..view_width.min(width) {
            let source_x = ((f64::from(x) / scale) as u32).min(logical_width - 1);
            let from = (source_y * logical_width + source_x) as usize * 4;
            let to = ((top + y) * width + left + x) as usize * 4;
            output[to..to + 4].copy_from_slice(&logical[from..from + 4]);
        }
    }
    output
}

impl Display for HeadlessDisplay {
    fn present(
        &mut self,
        frame: &PresentFrame<'_>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        self.samples.push(PresentationSample::Preprocess {
            force_redraw: frame.force_redraw,
            transition_amount: frame.transition,
            fade_amount: frame.fade,
        });
        self.presentation_count = self.presentation_count.saturating_add(1);
        let generation = capture(self.presentation_count, &self.samples);
        self.samples.clear();
        // Only a captured frame is ever read, so only it is composed.
        generation.map(|generation| {
            compose_layers(frame, &mut self.composed);
            PresentedFrame {
                count: self.presentation_count,
                generation,
                width: self.output.0,
                height: self.output.1,
                rgba: scale_to_output(&self.composed, self.output),
            }
        })
    }

    fn record(&mut self, sample: PresentationSample) {
        self.samples.push(sample);
    }

    /// There is no OS window: token and window number are zero, which native
    /// evidence rejects, so a headless run can never be taken for one.
    #[cfg(feature = "debug-process")]
    fn native_window(&mut self, _show: bool) -> (WindowToken, u32, (i32, i32, u32, u32)) {
        (WindowToken(0), 0, (0, 0, self.output.0, self.output.1))
    }

    fn reconfigure(&mut self, _flags: i32, width: i32, height: i32) -> Result<(), String> {
        self.output = output_size(width, height)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::graphics::canvas::{Canvas, PixelFormat};
    use uqm_engine::host::Layer;

    fn solid(word: u32) -> Canvas {
        let [width, height] = LOGICAL;
        let mut canvas = Canvas::new(PixelFormat::Rgbx, width as i32, height as i32);
        canvas.words_mut().fill(word);
        canvas
    }

    fn present(
        display: &mut HeadlessDisplay,
        canvas: &Canvas,
        generation: Option<u64>,
    ) -> Option<PresentedFrame> {
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers: vec![Layer::Screen {
                screen: 0,
                canvas,
                alpha: 255,
                rect: None,
            }],
        };
        display.present(&frame, &mut |_, _| generation)
    }

    #[test]
    fn a_captured_frame_carries_the_composed_pixels_count_and_generation() {
        let mut display = HeadlessDisplay::open(320, 240).unwrap();
        let canvas = solid(0x1020_3000);
        assert_eq!(present(&mut display, &canvas, None), None);
        let frame = present(&mut display, &canvas, Some(7)).unwrap();
        assert_eq!((frame.count, frame.generation), (2, 7));
        assert_eq!((frame.width, frame.height), (320, 240));
        assert_eq!(frame.validate(), Ok(()));
        assert!(frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == [0x10, 0x20, 0x30, 0xff]));
    }

    #[test]
    fn a_larger_output_repeats_each_logical_pixel_and_keeps_the_aspect() {
        let mut display = HeadlessDisplay::open(640, 480).unwrap();
        let mut canvas = solid(0);
        canvas.words_mut()[0] = 0xff00_0000;
        let frame = present(&mut display, &canvas, Some(1)).unwrap();
        assert_eq!((frame.width, frame.height), (640, 480));
        let pixel = |x: usize, y: usize| {
            let at = (y * 640 + x) * 4;
            [frame.rgba[at], frame.rgba[at + 1], frame.rgba[at + 2]]
        };
        assert_eq!(pixel(0, 0), [0xff, 0, 0]);
        assert_eq!(pixel(1, 1), [0xff, 0, 0]);
        assert_eq!(pixel(2, 0), [0, 0, 0]);

        let mut wide = HeadlessDisplay::open(800, 480).unwrap();
        let mut canvas = solid(0x00ff_0000);
        canvas.words_mut()[0] = 0xff00_0000;
        let frame = present(&mut wide, &canvas, Some(1)).unwrap();
        let at = |x: usize| (240 * 800 + x) * 4;
        // 800x480 holds a 640x480 picture centered with 80 pixel bars.
        assert_eq!(frame.rgba[at(10)..at(10) + 4], [0, 0, 0, 0xff]);
        assert_eq!(frame.rgba[at(80)..at(80) + 4], [0, 0xff, 0, 0xff]);
        assert_eq!(frame.rgba[at(719)..at(719) + 4], [0, 0xff, 0, 0xff]);
        assert_eq!(frame.rgba[at(730)..at(730) + 4], [0, 0, 0, 0xff]);
    }

    #[test]
    fn reconfigure_resizes_captured_frames_and_refuses_an_invalid_size() {
        let mut display = HeadlessDisplay::open(320, 240).unwrap();
        assert!(display.reconfigure(0, 0, 480).is_err());
        assert!(display.reconfigure(0, 640, -1).is_err());
        display.reconfigure(0, 640, 480).unwrap();
        let frame = present(&mut display, &solid(0), Some(1)).unwrap();
        assert_eq!((frame.width, frame.height), (640, 480));
        assert!(HeadlessDisplay::open(0, 240).is_err());
    }

    #[cfg(feature = "debug-process")]
    #[test]
    fn a_headless_display_has_no_window_identity_to_publish() {
        let mut display = HeadlessDisplay::open(320, 240).unwrap();
        let (token, number, bounds) = display.native_window(true);
        assert_eq!((token, number), (WindowToken(0), 0));
        assert_eq!(bounds, (0, 0, 320, 240));
    }
}
