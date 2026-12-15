//! Shared native OS-image normalization and linked-playable pixel predicates.

use super::native_window::NativeWindowBounds;

pub(crate) fn normalize_native_capture(
    bytes: &[u8],
    os_bounds: NativeWindowBounds,
    client_bounds: NativeWindowBounds,
    byte_budget: u64,
) -> Result<Vec<u8>, String> {
    use image::GenericImageView as _;

    if !os_bounds.contains(client_bounds) {
        return Err("native capture bounds do not contain the client bounds".to_string());
    }
    let image = super::native_window::decode_png_bounded(bytes, byte_budget)
        .map_err(|error| format!("decode native screenshot: {error}"))?;
    let (width, height) = image.dimensions();
    if os_bounds.width == 0
        || os_bounds.height == 0
        || width % os_bounds.width != 0
        || height % os_bounds.height != 0
    {
        return Err("native screenshot dimensions do not match the observed OS bounds".to_string());
    }
    let scale = width / os_bounds.width;
    if scale == 0 || height / os_bounds.height != scale {
        return Err("native screenshot pixel density is inconsistent".to_string());
    }
    let relative_x = u32::try_from(i64::from(client_bounds.x) - i64::from(os_bounds.x))
        .map_err(|_| "native screenshot client x offset is negative".to_string())?;
    let relative_y = u32::try_from(i64::from(client_bounds.y) - i64::from(os_bounds.y))
        .map_err(|_| "native screenshot client y offset is negative".to_string())?;
    let crop_x = relative_x
        .checked_mul(scale)
        .ok_or_else(|| "native screenshot crop x overflowed".to_string())?;
    let crop_y = relative_y
        .checked_mul(scale)
        .ok_or_else(|| "native screenshot crop y overflowed".to_string())?;
    let crop_width = client_bounds
        .width
        .checked_mul(scale)
        .ok_or_else(|| "native screenshot crop width overflowed".to_string())?;
    let crop_height = client_bounds
        .height
        .checked_mul(scale)
        .ok_or_else(|| "native screenshot crop height overflowed".to_string())?;
    if crop_x
        .checked_add(crop_width)
        .is_none_or(|right| right > width)
        || crop_y
            .checked_add(crop_height)
            .is_none_or(|bottom| bottom > height)
    {
        return Err("native screenshot crop exceeds captured pixels".to_string());
    }
    let cropped = image.crop_imm(crop_x, crop_y, crop_width, crop_height);
    let cropped = convert_capture_to_srgb(bytes, cropped, byte_budget)?;
    let normalized = if scale == 1 {
        cropped
    } else {
        cropped.resize_exact(
            client_bounds.width,
            client_bounds.height,
            image::imageops::FilterType::Lanczos3,
        )
    };
    let mut encoded = std::io::Cursor::new(Vec::new());
    normalized
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|error| format!("encode normalized native screenshot: {error}"))?;
    let encoded = encoded.into_inner();
    if encoded.is_empty() || encoded.len() as u64 > byte_budget {
        return Err("normalized native screenshot exceeds its byte budget".to_string());
    }
    Ok(encoded)
}

/// Verify a native PNG checkpoint against the reference renderer readback PNG
/// by exact decoded 8-bit RGB samples, for the Linux X11 checkpoint consumer.
/// The comparison is backend-neutral: any reference readback of the same
/// committed generation qualifies.
///
/// Both PNGs must match the expected nonzero dimensions. Compare all RGB
/// samples, including those under transparent alpha. Ignore alpha and PNG
/// encoding differences. Do not resample or apply a color profile. Reject
/// 16-bit samples rather than narrowing them.
// Only the Linux X11 transaction verifies checkpoints; its own module is
// cfg-gated, so this consumer follows the same gate instead of being dead
// code on every other platform.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn validate_checkpoint_rgb(
    reference_png: &[u8],
    native_png: &[u8],
    width: u32,
    height: u32,
    byte_budget: u64,
) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("checkpoint dimensions must be nonzero".to_string());
    }
    let reference_rgb = decode_checkpoint_rgb(
        reference_png,
        width,
        height,
        byte_budget,
        "reference readback",
    )?;
    let native_rgb =
        decode_checkpoint_rgb(native_png, width, height, byte_budget, "native capture")?;
    let differing = reference_rgb
        .as_chunks::<3>()
        .0
        .iter()
        .zip(native_rgb.as_chunks::<3>().0)
        .filter(|(left, right)| left != right)
        .count();
    if differing == 0 {
        return Ok(());
    }
    let pixel_count = u64::from(width) * u64::from(height);
    Err(format!(
        "reference readback and native capture differ in RGB at {differing} of {pixel_count} pixels"
    ))
}

/// The reference frame of a held presentation: the display's output-sized
/// readback of the pass that produced `frame`.
///
/// The readback is a renderer-side reference, never an OS screenshot. It is
/// bound to the committed generation of the captured frame, so a readback of
/// an earlier or later pass cannot stand in for it, and its pixel count must
/// match its stated size.
///
/// # Errors
///
/// A generation other than the frame's, or a readback whose size and byte
/// length disagree.
#[cfg(any(feature = "debug-process", test))]
pub(crate) fn held_reference_frame(
    frame: &uqm_engine::graphics::presented_frame::PresentedFrame,
    readback: uqm_engine::host::OutputReadback,
) -> Result<uqm_engine::graphics::presented_frame::PresentedFrame, String> {
    if readback.generation != frame.generation {
        return Err(format!(
            "output readback is for generation {} but the held frame is generation {}",
            readback.generation, frame.generation
        ));
    }
    let reference = uqm_engine::graphics::presented_frame::PresentedFrame {
        count: frame.count,
        generation: readback.generation,
        width: readback.width,
        height: readback.height,
        rgba: readback.rgba,
    };
    reference.validate().map_err(str::to_owned)?;
    Ok(reference)
}

/// Decode one checkpoint PNG to exact stored 8-bit RGB samples.
///
/// The encoded input is checked against `byte_budget`, and so is the decoded
/// sample buffer before allocation. The `png` decoder runs with
/// [`png::Transformations::IDENTITY`] so no conversion can discard precision:
/// grayscale and palette images expand to RGB by exact sample mapping, RGB and
/// RGBA keep their stored samples (alpha stays hidden in the output), and any
/// 16-bit bit depth is rejected instead of truncated.
#[cfg(any(target_os = "linux", test))]
fn decode_checkpoint_rgb(
    bytes: &[u8],
    expected_width: u32,
    expected_height: u32,
    byte_budget: u64,
    label: &str,
) -> Result<Vec<u8>, String> {
    if bytes.len() as u64 > byte_budget {
        return Err(format!("{label} PNG exceeds its byte budget"));
    }
    let budget = usize::try_from(byte_budget).unwrap_or(usize::MAX);
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: budget });
    decoder.set_transformations(png::Transformations::IDENTITY);
    let mut reader = decoder
        .read_info()
        .map_err(|error| format!("decode {label} PNG: {error}"))?;
    let info = reader.info();
    if info.animation_control.is_some() {
        return Err(format!("{label} must be a single-frame PNG"));
    }
    let (actual_width, actual_height, bit_depth) = (info.width, info.height, info.bit_depth);
    if (actual_width, actual_height) != (expected_width, expected_height) {
        return Err(format!(
            "{label} PNG is {actual_width}x{actual_height}, expected {expected_width}x{expected_height}"
        ));
    }
    // 16-bit samples have no exact 8-bit counterpart, so narrowing them would
    // silently compare a lossy projection instead of the encoded image.
    if bit_depth == png::BitDepth::Sixteen {
        return Err(format!(
            "{label} PNG stores 16-bit samples; narrowing them would discard precision"
        ));
    }
    let rgb_size = u64::from(expected_width)
        .checked_mul(u64::from(expected_height))
        .and_then(|pixels| pixels.checked_mul(3))
        .and_then(|size| usize::try_from(size).ok())
        .filter(|&size| size <= budget)
        .ok_or_else(|| format!("{label} RGB samples exceed the byte budget"))?;
    let png_size = reader
        .output_buffer_size()
        .filter(|&size| size <= budget)
        .ok_or_else(|| format!("{label} PNG samples exceed the byte budget"))?;
    let mut buffer = vec![0u8; png_size];
    let output = reader
        .next_frame(&mut buffer)
        .map_err(|error| format!("decode {label} PNG pixels: {error}"))?;
    reader
        .finish()
        .map_err(|error| format!("finish {label} PNG: {error}"))?;

    let mut rgb = Vec::with_capacity(rgb_size);
    let depth = output.bit_depth as usize;
    let channels = output.color_type.samples();
    let max_sample = (1u16 << depth) - 1;
    // Read sub-byte palette and grayscale samples row by row so the padding
    // bits at the end of each scanline are never treated as pixels.
    for row in buffer[..output.buffer_size()].chunks_exact(output.line_size) {
        for x in 0..output.width as usize {
            let start = x * channels;
            let sample = || {
                let bit = start * depth;
                (row[bit / 8] >> (8 - depth - bit % 8)) & max_sample as u8
            };
            match output.color_type {
                png::ColorType::Grayscale | png::ColorType::GrayscaleAlpha => {
                    let gray = (u16::from(sample()) * 255 / max_sample) as u8;
                    rgb.extend_from_slice(&[gray; 3]);
                }
                png::ColorType::Indexed => {
                    let entry = usize::from(sample()) * 3;
                    let color = reader
                        .info()
                        .palette
                        .as_deref()
                        .and_then(|palette| palette.get(entry..entry + 3))
                        .ok_or_else(|| format!("{label} PNG uses an invalid palette index"))?;
                    rgb.extend_from_slice(color);
                }
                png::ColorType::Rgb | png::ColorType::Rgba => {
                    rgb.extend_from_slice(&row[start..start + 3]);
                }
            }
        }
    }
    Ok(rgb)
}

fn convert_capture_to_srgb(
    bytes: &[u8],
    image: image::DynamicImage,
    byte_budget: u64,
) -> Result<image::DynamicImage, String> {
    use image::ImageDecoder as _;
    use moxcms::{ColorProfile, Layout, TransformOptions};

    let mut limits = image::Limits::default();
    limits.max_alloc = Some(byte_budget);
    let mut decoder =
        image::codecs::png::PngDecoder::with_limits(std::io::Cursor::new(bytes), limits)
            .map_err(|error| format!("inspect native screenshot profile: {error}"))?;
    let Some(profile) = decoder
        .icc_profile()
        .map_err(|error| format!("read native screenshot profile: {error}"))?
    else {
        return Ok(image);
    };
    // macOS screenshots carry the display profile; renderer readback is sRGB.
    // Convert before resampling and stripping metadata from the client crop.
    let source = ColorProfile::new_from_slice(&profile)
        .map_err(|error| format!("parse native screenshot profile: {error}"))?;
    let transform = source
        .create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgba,
            TransformOptions::default(),
        )
        .map_err(|error| format!("create native screenshot color transform: {error}"))?;
    let source = image.to_rgba8();
    let mut destination = image::RgbaImage::new(source.width(), source.height());
    transform
        .transform(source.as_raw(), destination.as_mut())
        .map_err(|error| format!("convert native screenshot to sRGB: {error}"))?;
    Ok(image::DynamicImage::ImageRgba8(destination))
}

pub(crate) fn validate_playable_screenshot_difference(
    stable: &[u8],
    playable: &[u8],
) -> Result<(), String> {
    let stable = image::load_from_memory(stable)
        .map_err(|error| format!("decode stable native screenshot: {error}"))?
        .to_rgba8();
    let playable = image::load_from_memory(playable)
        .map_err(|error| format!("decode playable native screenshot: {error}"))?
        .to_rgba8();
    if stable.dimensions() != playable.dimensions() {
        return Err("stable and playable native screenshots have different dimensions".to_string());
    }
    let pixel_count = u64::from(stable.width()) * u64::from(stable.height());
    if pixel_count == 0 {
        return Err("native screenshots contain no pixels".to_string());
    }
    let materially_changed = stable
        .pixels()
        .zip(playable.pixels())
        .filter(|(before, after)| {
            before.0[..3]
                .iter()
                .zip(&after.0[..3])
                .any(|(left, right)| left.abs_diff(*right) >= 24)
        })
        .count() as u64;
    let minimum_changed = pixel_count.div_ceil(100);
    if materially_changed < minimum_changed {
        return Err(format!(
            "playable screenshot differs materially at only {materially_changed}/{pixel_count} pixels; expected at least {minimum_changed}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder as _;

    fn tagged_png(profile: Vec<u8>) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder.set_icc_profile(profile).unwrap();
        encoder
            .write_image(
                &[97, 211, 62, 255].repeat(16),
                4,
                4,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn display_p3_capture_is_converted_to_renderer_srgb_before_resampling() {
        let bytes =
            tagged_png(include_bytes!("../../tests/fixtures/native/display-p3.icc").to_vec());
        let bounds = NativeWindowBounds {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };
        let normalized = normalize_native_capture(&bytes, bounds, bounds, 65536).unwrap();
        let pixels = image::load_from_memory(&normalized).unwrap().to_rgba8();
        assert_eq!(pixels.dimensions(), (2, 2));
        // The pmid-59 OS green (97,211,62) represents renderer sRGB (0,214,0).
        for pixel in pixels.pixels() {
            for (actual, expected) in pixel.0.into_iter().zip([0u8, 214, 0, 255]) {
                assert!(actual.abs_diff(expected) <= 2, "{pixel:?}");
            }
        }
    }

    #[test]
    fn malformed_embedded_profile_is_rejected() {
        let bytes = tagged_png(b"not an ICC profile".to_vec());
        let bounds = NativeWindowBounds {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        };
        assert!(normalize_native_capture(&bytes, bounds, bounds, 65536).is_err());
    }

    /// Encode exact 8-bit samples with the `png` crate so each test chooses
    /// color type, bit depth and palette independently of the `image` encoder.
    fn sample_png(
        width: u32,
        height: u32,
        color_type: png::ColorType,
        depth: png::BitDepth,
        palette: Option<&[u8]>,
        samples: &[u8],
    ) -> Vec<u8> {
        let mut output = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut output, width, height);
            encoder.set_color(color_type);
            encoder.set_depth(depth);
            if let Some(palette) = palette {
                encoder.set_palette(palette);
            }
            encoder
                .write_header()
                .unwrap_or_else(|error| panic!("write PNG header: {error}"))
                .write_image_data(samples)
                .unwrap_or_else(|error| panic!("write PNG data: {error}"));
        }
        output
    }

    fn readback(
        generation: u64,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> uqm_engine::host::OutputReadback {
        uqm_engine::host::OutputReadback {
            generation,
            width,
            height,
            rgba,
        }
    }

    /// The held-frame proof as the X11 transaction runs it: the reference is
    /// the readback of the held generation, the other side an OS capture.
    fn compare_held_frame(
        readback: &uqm_engine::host::OutputReadback,
        committed_generation: u64,
        native_png: &[u8],
        width: u32,
        height: u32,
        byte_budget: u64,
    ) -> Result<(), String> {
        let frame = uqm_engine::graphics::presented_frame::PresentedFrame {
            count: 1,
            generation: committed_generation,
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
        };
        let reference = held_reference_frame(&frame, readback.clone())?;
        if (reference.width, reference.height) != (width, height) {
            return Err(format!(
                "output readback is {}x{} but the held client is {width}x{height}",
                reference.width, reference.height
            ));
        }
        validate_checkpoint_rgb(
            &reference.encode_png()?,
            native_png,
            width,
            height,
            byte_budget,
        )
    }

    const HELD_PIXELS: [u8; 16] = [
        10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 1, 2, 3, 255,
    ];

    fn native_of(rgba: &[u8]) -> Vec<u8> {
        sample_png(2, 2, png::ColorType::Rgba, png::BitDepth::Eight, None, rgba)
    }

    #[test]
    fn a_native_capture_equal_to_the_same_generation_readback_is_accepted() {
        let held = readback(7, 2, 2, HELD_PIXELS.to_vec());
        assert_eq!(
            compare_held_frame(&held, 7, &native_of(&HELD_PIXELS), 2, 2, 65536),
            Ok(())
        );
        // Alpha is not part of the comparison.
        let mut translucent = HELD_PIXELS;
        translucent[3] = 9;
        assert_eq!(
            compare_held_frame(&held, 7, &native_of(&translucent), 2, 2, 65536),
            Ok(())
        );
    }

    #[test]
    fn a_stale_or_resized_readback_cannot_vouch_for_the_held_frame() {
        let native = native_of(&HELD_PIXELS);
        let stale = readback(6, 2, 2, HELD_PIXELS.to_vec());
        let error = compare_held_frame(&stale, 7, &native, 2, 2, 65536).unwrap_err();
        assert!(error.contains("generation 6"), "{error}");
        let resized = readback(7, 4, 1, HELD_PIXELS.to_vec());
        let error = compare_held_frame(&resized, 7, &native, 2, 2, 65536).unwrap_err();
        assert!(error.contains("4x1"), "{error}");
    }

    #[test]
    fn a_readback_that_differs_from_the_native_capture_by_one_pixel_is_refused() {
        let mut other = HELD_PIXELS;
        other[4] ^= 1;
        let held = readback(7, 2, 2, other.to_vec());
        let error =
            compare_held_frame(&held, 7, &native_of(&HELD_PIXELS), 2, 2, 65536).unwrap_err();
        assert!(error.contains("1 of 4 pixels"), "{error}");
    }

    #[test]
    fn a_readback_with_the_wrong_byte_length_is_refused() {
        let short = readback(7, 2, 2, HELD_PIXELS[..12].to_vec());
        assert!(compare_held_frame(&short, 7, &native_of(&HELD_PIXELS), 2, 2, 65536).is_err());
    }

    #[test]
    fn the_held_reference_frame_keeps_the_captured_count_and_the_readback_pixels() {
        use uqm_engine::graphics::presented_frame::PresentedFrame;
        let frame = PresentedFrame {
            count: 12,
            generation: 7,
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        };
        let reference =
            held_reference_frame(&frame, readback(7, 2, 2, HELD_PIXELS.to_vec())).unwrap();
        assert_eq!(
            (
                reference.count,
                reference.generation,
                reference.width,
                reference.height
            ),
            (12, 7, 2, 2)
        );
        assert_eq!(reference.rgba, HELD_PIXELS);
        assert!(held_reference_frame(&frame, readback(8, 2, 2, HELD_PIXELS.to_vec())).is_err());
        assert!(held_reference_frame(&frame, readback(7, 2, 2, vec![0; 15])).is_err());
        assert!(held_reference_frame(&frame, readback(7, 0, 2, Vec::new())).is_err());
    }

    #[test]
    fn rgb_rgba_and_palette_encodings_compare_equal_on_decoded_rgb() {
        // One 2x2 image stored as RGB, RGBA and palette. The RGBA variant
        // carries different alpha values, including zero, which never compare.
        let rgb = sample_png(
            2,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &[10, 20, 30, 40, 50, 60, 70, 80, 90, 10, 20, 30],
        );
        let rgba = sample_png(
            2,
            2,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &[
                10, 20, 30, 255, 40, 50, 60, 128, 70, 80, 90, 7, 10, 20, 30, 0,
            ],
        );
        let palette = sample_png(
            2,
            2,
            png::ColorType::Indexed,
            png::BitDepth::Eight,
            Some(&[10, 20, 30, 40, 50, 60, 70, 80, 90]),
            &[0, 1, 2, 0],
        );
        for other in [rgb.clone(), rgba, palette] {
            assert_eq!(validate_checkpoint_rgb(&rgb, &other, 2, 2, 65536), Ok(()));
        }
    }

    #[test]
    fn packed_palette_rows_match_without_reading_padding_bits() {
        let rgb = sample_png(
            3,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &[1, 2, 3, 4, 5, 6, 1, 2, 3, 4, 5, 6, 1, 2, 3, 4, 5, 6],
        );
        let packed = sample_png(
            3,
            2,
            png::ColorType::Indexed,
            png::BitDepth::One,
            Some(&[1, 2, 3, 4, 5, 6]),
            &[0b0101_1111, 0b1010_0000],
        );
        assert_eq!(validate_checkpoint_rgb(&rgb, &packed, 3, 2, 65536), Ok(()));
    }

    #[test]
    fn invalid_palette_index_is_not_coerced_to_a_valid_color() {
        let invalid = sample_png(
            1,
            1,
            png::ColorType::Indexed,
            png::BitDepth::One,
            Some(&[1, 2, 3]),
            &[0b1000_0000],
        );
        let err = validate_checkpoint_rgb(&invalid, &invalid, 1, 1, 65536)
            .expect_err("palette index outside PLTE must fail");
        assert!(err.contains("invalid palette index"), "{err}");
    }

    #[test]
    fn truncated_end_chunk_is_rejected() {
        let valid = sample_png(
            1,
            1,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &[1, 2, 3],
        );
        let truncated = &valid[..valid.len() - 12];
        assert!(validate_checkpoint_rgb(&valid, truncated, 1, 1, 65536).is_err());
    }

    #[test]
    fn hidden_rgb_under_alpha_is_compared() {
        // Alpha is ignored, but RGB stored under a transparent alpha still is.
        let opaque = sample_png(
            2,
            2,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &[
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 5, 5, 5, 255,
            ],
        );
        let hidden = sample_png(
            2,
            2,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &[10, 20, 30, 0, 40, 50, 61, 0, 70, 80, 90, 0, 5, 5, 5, 0],
        );
        let error = validate_checkpoint_rgb(&opaque, &hidden, 2, 2, 65536)
            .expect_err("RGB under alpha must compare");
        assert!(error.contains("1 of 4 pixels"), "{error}");
    }

    #[test]
    fn a_single_pixel_mismatch_fails_with_its_sample_count() {
        let pattern = [
            10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160, 170, 180,
        ];
        let left = sample_png(
            3,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &pattern,
        );
        let mut changed = pattern;
        changed[5 * 3] ^= 1;
        let right = sample_png(
            3,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &changed,
        );
        let error =
            validate_checkpoint_rgb(&left, &right, 3, 2, 65536).expect_err("one pixel must fail");
        assert!(error.contains("1 of 6 pixels"), "{error}");
    }

    #[test]
    fn both_valid_images_at_the_same_wrong_dimension_are_rejected() {
        // Identical, valid PNGs cannot satisfy wrong expected dimensions.
        let pattern = [7u8, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18];
        let bytes = sample_png(
            2,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &pattern,
        );
        for (width, height) in [(3, 2), (2, 3), (1, 1), (320, 240)] {
            let error = validate_checkpoint_rgb(&bytes, &bytes, width, height, 65536)
                .expect_err("dimension mismatch must fail");
            assert!(error.contains("expected"), "{error}");
        }
    }

    #[test]
    fn invalid_png_and_invalid_expectations_are_rejected() {
        let invalid = b"not a png at all".to_vec();
        assert!(validate_checkpoint_rgb(&invalid, &invalid, 2, 2, 65536).is_err());
        let pattern = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let bytes = sample_png(
            2,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &pattern,
        );
        assert!(validate_checkpoint_rgb(&bytes, &invalid, 2, 2, 65536).is_err());
        assert!(validate_checkpoint_rgb(&invalid, &bytes, 2, 2, 65536).is_err());
        assert!(validate_checkpoint_rgb(&bytes, &bytes, 0, 2, 65536).is_err());
        assert!(validate_checkpoint_rgb(&bytes, &bytes, 2, 0, 65536).is_err());
        assert!(validate_checkpoint_rgb(&bytes, &bytes, 0, 0, 65536).is_err());
    }

    #[test]
    fn encoded_and_decoded_resource_limits_are_enforced() {
        let bytes = sample_png(
            2,
            2,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &[9; 16],
        );
        // The encoded input is over the budget, and exactly at it is not.
        assert!(validate_checkpoint_rgb(&bytes, &bytes, 2, 2, bytes.len() as u64 - 1).is_err());
        assert!(validate_checkpoint_rgb(&bytes, &bytes, 2, 2, bytes.len() as u64).is_ok());
        // A solid 64x64 image compresses far below its decoded sample count,
        // so a budget between the two rejects the decoded buffer, not the
        // encoded input.
        let solid = sample_png(
            64,
            64,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &[9; 64 * 64 * 4],
        );
        let decoded = 64 * 64 * 4;
        assert!(solid.len() < decoded);
        assert!(validate_checkpoint_rgb(&solid, &solid, 64, 64, solid.len() as u64 + 1).is_err());
        assert!(validate_checkpoint_rgb(&solid, &solid, 64, 64, decoded as u64).is_ok());
        // A zero budget rejects everything.
        assert!(validate_checkpoint_rgb(&bytes, &bytes, 2, 2, 0).is_err());
    }

    #[test]
    fn sixteen_bit_samples_are_rejected_instead_of_narrowed() {
        // 2x2 RGB at 16 bits is 2 * 2 * 3 * 2 sample bytes.
        let deep_samples: Vec<u8> = [0x12u8, 0x34].into_iter().cycle().take(24).collect();
        let deep = sample_png(
            2,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Sixteen,
            None,
            &deep_samples,
        );
        let shallow = sample_png(
            2,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &[0x12; 12],
        );
        let error = validate_checkpoint_rgb(&deep, &shallow, 2, 2, 65536)
            .expect_err("16-bit must not compare");
        assert!(error.contains("16-bit"), "{error}");
        // Both sides 16-bit is rejected too, before any sample comparison.
        assert!(validate_checkpoint_rgb(&deep, &deep, 2, 2, 65536).is_err());
    }
}
