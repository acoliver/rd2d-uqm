//! Contract D: the output-sized readback of one committed present, for
//! proof builds. The pixels are those of the last successful final pass,
//! bound to the committed generation and its size.

/// The output-sized pixels of the last successful final pass.
///
/// `generation` is the committed presentation generation the pixels belong
/// to; `width` and `height` are the pixel dimensions of `rgba` (four bytes
/// per pixel, RGBA8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputReadback {
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_records_generation_and_exact_pixel_bytes() {
        let readback = OutputReadback {
            generation: 7,
            width: 2,
            height: 1,
            rgba: vec![0x10, 0x20, 0x30, 0xff, 0x40, 0x50, 0x60, 0xff],
        };
        assert_eq!(readback.generation, 7);
        let pixels = u64::from(readback.width) * u64::from(readback.height);
        assert_eq!(readback.rgba.len(), pixels as usize * 4);
    }
}
