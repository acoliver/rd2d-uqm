//! Opt-in presentation-attempt identifier for external window sampling.
use super::super::{
    canvas::{Canvas, PixelFormat},
    geometry::Rect,
    state::{SCREEN_HEIGHT, SCREEN_WIDTH},
};
use crate::host::Layer;

const SYNC: [u8; 2] = [0xd3, 0x91];
const OFFSET: usize = 8;
const CELL: usize = 8;

pub(crate) struct WindowFrameMarker {
    canvas: Canvas,
    attempt: u64,
}

impl WindowFrameMarker {
    pub(super) fn enabled() -> Option<Self> {
        (std::env::var("UQM_WINDOW_FRAME_MARKER").as_deref() == Ok("1")).then(|| {
            eprintln!("UQM_WINDOW_FRAME_MARKER: protocol=1 x=8 y=8 cell=8 columns=8 rows=6");
            Self::new()
        })
    }

    pub(super) fn new() -> Self {
        Self {
            canvas: Canvas::new(PixelFormat::Rgbx, SCREEN_WIDTH, SCREEN_HEIGHT),
            attempt: 0,
        }
    }

    pub(super) fn next(&mut self) -> (u64, Layer<'_>) {
        self.attempt += 1;
        assert!(self.attempt < (1 << 24), "window marker attempt exhausted");
        let bytes = encode(self.attempt as u32);
        let stride = SCREEN_WIDTH as usize;
        for (row, byte) in bytes.iter().enumerate() {
            for dy in 0..CELL {
                let start = (OFFSET + row * CELL + dy) * stride + OFFSET;
                let line = &mut self.canvas.words_mut()[start..start + 8 * CELL];
                for (col, tile) in line.as_chunks_mut::<CELL>().0.iter_mut().enumerate() {
                    let white = *byte & (0x80 >> col) != 0;
                    tile.fill(if white { 0xffff_ff00 } else { 0 });
                }
            }
        }
        (
            self.attempt,
            Layer::Screen {
                screen: 0,
                canvas: &self.canvas,
                alpha: 255,
                rect: Some(Rect::new(8, 8, 64, 48)),
            },
        )
    }
}

fn encode(attempt: u32) -> [u8; 6] {
    let [_, a, b, c] = attempt.to_be_bytes();
    let mut crc: u8 = 0;
    for byte in [a, b, c] {
        crc ^= byte;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 0x80 != 0 { 0x07 } else { 0 };
        }
    }
    [SYNC[0], SYNC[1], a, b, c, crc]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_payload_and_tile_geometry() {
        assert_eq!(encode(1), [0xd3, 0x91, 0, 0, 1, 7]);
        assert_eq!(encode(0xabcdef), [0xd3, 0x91, 0xab, 0xcd, 0xef, 0x23]);
        let mut marker = WindowFrameMarker::new();
        for expected in 1..=3 {
            let (
                count,
                Layer::Screen {
                    canvas,
                    alpha,
                    rect,
                    ..
                },
            ) = marker.next()
            else {
                panic!("expected an opaque clipped screen layer");
            };
            assert_eq!(count, expected);
            assert_eq!(rect, Some(Rect::new(8, 8, 64, 48)));
            assert_eq!(alpha, 255);
            for (y, byte) in encode(count as u32).into_iter().enumerate() {
                for x in 0..8 {
                    let color = if byte & (0x80 >> x) != 0 {
                        0xffff_ff00
                    } else {
                        0
                    };
                    assert_eq!(canvas.pixel(12 + x * 8, 12 + (y as i32) * 8), color);
                }
            }
        }
    }
}
