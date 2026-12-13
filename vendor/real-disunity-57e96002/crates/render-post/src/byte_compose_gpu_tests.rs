//! Numeric GPU readback verification of [`ByteCompose`](super::ByteCompose) against the UQM RD
//! byte-composition contract.
//!
//! One compact 3x2 fixture runs the whole pipeline in record order: a 3x2 `Rgbx` canvas whose
//! stored alpha bytes must be ignored (`has_alpha == 0`), a full-size 3x2 `RGBA` canvas clipped
//! to `x = 1, y = 0..2` (one partially transparent pixel, one fully transparent pixel), one
//! full-frame kind-1 fade (which must fade every destination texel, including the opaque black
//! base), then a full-size canvas clipped to `x = 2, y = 1` whose opaque patch is the canvas's
//! last word. A final record with a wholly off-destination clip (negative coordinates arrived
//! as wrapped `u32`) must never sample. Expected pixels are literal RGBA bytes derived here
//! with the legacy integer formula only: every channel composites as
//! `(s * a + d * (255 - a)) / 255` with integer truncation, `a = (source_alpha * opacity) / 255`,
//! `has_alpha == 0` or `kind == 1` force the source alpha opaque, and the `rgba8unorm` store of
//! `d / 255.0` quantizes back to exactly `d` under round-to-nearest. The shader is not
//! consulted. Both `bottom_first` settings run the same fixture; bottom-first addresses source
//! rows from the bottom while the destination write stays at `y`. The readback deliberately
//! uses padded rows so the staging unpadding path is exercised.

use super::*;

/// Destination extent: 3 wide, so a 12-byte row is not a multiple of the 256-byte
/// `bytes_per_row` copy alignment and the padded readback path is exercised.
const EXTENT: [u32; 2] = [3, 2];

/// Packed `0xRRGGBBAA` words, top-first rows per layer, concatenated in layer order exactly as
/// the packer writes them: canvas A (offset 0), canvas B (offset 6), patch canvas C (offset 12).
const PIXELS: [u32; 18] = [
    // Canvas A: 3x2 Rgbx, six distinct colors whose non-zero alpha bytes must be ignored.
    0x11223344, 0x55667788, 0x99AABBCC, //
    0xDDEEFF01, 0x02030405, 0x06070809, //
    // Canvas B: 3x2 RGBA. Row 0: opaque filler, red at source alpha 128, green at source alpha
    // 0. Row 1: opaque filler, blue at source alpha 64, opaque yellow.
    0x000000FF, 0xF0000080, 0x00F00000, //
    0x000000FF, 0x0000F040, 0xF0F000FF, //
    // Canvas C: 3x2 RGBA filler words that the clip never samples; the opaque patch lives at
    // canvas position (2, 1), the last word.
    0x12345678, 0x9ABCDEF0, 0x12345678, //
    0x9ABCDEF0, 0x12345678, 0xF0E0D0FF, //
];

/// One layer record's twelve `u32` fields: `[kind, offset, width, height, x0, y0, x1, y1,
/// opacity, has_alpha, packed_fade, unused]`. Clip coordinates are absolute destination
/// coordinates, and the clip rectangle also bounds the source lookup: a canvas contributes only
/// where it covers the destination pixel (`p.x < width` and `row < height`), so a patch must
/// come with a canvas that covers its destination.
const RECORDS: [[u32; 12]; 5] = [
    // A: kind 0, offset 0, 3x2 Rgbx covering the full frame, stored alpha ignored.
    [0, 0, 3, 2, 0, 0, 3, 2, 255, 0, 0, 0],
    // B: kind 0, offset 6, full-size 3x2 RGBA clipped to x = 1..3, y = 0..2.
    [0, 6, 3, 2, 1, 0, 3, 2, 255, 1, 0, 0],
    // Fade: kind 1, full frame, weight 128 over packed color 0x804020FF.
    [1, 0, 0, 0, 0, 0, 3, 2, 128, 0, 0x804020FF, 0],
    // C: kind 0, offset 12, full-size 3x2 RGBA clipped to x = 2..3, y = 1..2, composited
    // after the fade; the opaque patch is canvas word (2, 1).
    [0, 12, 3, 2, 2, 1, 3, 2, 255, 1, 0, 0],
    // Wholly clipped: negative coordinates arrive as wrapped u32, so every destination texel
    // fails the clip test and this record never samples.
    [0, 0, 1, 1, u32::MAX, u32::MAX, 0, 0, 255, 1, 0, 0],
];

/// Literal expected bytes, top-first (row 0 then row 1), derived by hand from the fixture with
/// the legacy integer formula over the opaque black base `[0, 0, 0, 255]`:
///
/// - A (opaque, source alpha forced 255): row 0 `(0x11,0x22,0x33) (0x55,0x66,0x77)
///   (0x99,0xAA,0xBB)`, row 1 `(0xDD,0xEE,0xFF) (0x02,0x03,0x04) (0x06,0x07,0x08)`, alpha 255.
/// - B at (1,0): red 240 at alpha 128 over `(0x55,0x66,0x77,255)` gives `(162,50,59,191)`;
///   (2,0): green at alpha 0 is a no-op; (1,1): blue 240 at alpha 64 over `(0x02,0x03,0x04,255)`
///   gives `(1,2,63,207)`; (2,1): opaque yellow gives `(240,240,0,255)`.
/// - Fade `(128,64,32)` at weight 128 over every texel: `(17,34,51,255) -> (72,49,41,255)`,
///   `(162,50,59,191) -> (144,57,45,223)`, `(153,170,187,255) -> (140,116,109,255)`,
///   `(221,238,255,255) -> (174,150,143,255)`, `(1,2,63,207) -> (64,33,47,231)`,
///   `(240,240,0,255) -> (183,151,16,255)`.
/// - C's opaque patch `(240,224,208,255)` replaces the faded texel at (2,1).
const EXPECTED_TOP_FIRST: [[u8; 4]; 6] = [
    [72, 49, 41, 255],
    [144, 57, 45, 223],
    [140, 116, 109, 255],
    [174, 150, 143, 255],
    [64, 33, 47, 231],
    [240, 224, 208, 255],
];

/// Literal expected bytes, bottom-first: destination row `y` samples stored row `1 - y` while
/// clips test the flipped row. Canvas A's rows swap; canvas B is full height so both rows
/// composite, its stored row 1 (blue/yellow) landing at destination row 0 and stored row 0
/// (red, alpha-0 green) at row 1; canvas C's clip `y = 1` selects flipped row 1, i.e.
/// destination row 0, sampling canvas row 1, the patch word. The result is the top-first
/// literal with its rows swapped, pixel for pixel.
const EXPECTED_BOTTOM_FIRST: [[u8; 4]; 6] = [
    [174, 150, 143, 255],
    [64, 33, 47, 231],
    [240, 224, 208, 255],
    [72, 49, 41, 255],
    [144, 57, 45, 223],
    [140, 116, 109, 255],
];

/// Writes one composed frame with `bottom_first` and `layers` records, dispatches, and reads
/// the destination back through a deliberately padded staging buffer, returning the exact
/// stored bytes with the row padding stripped.
fn compose_and_read_back(bottom_first: bool, layers: u32) -> Vec<u8> {
    let (device, queue) = crate::gpu_tests::gpu();
    let compose = ByteCompose::new(&device, wgpu::TextureFormat::Rgba8Unorm);

    let pixel_words: Vec<u8> = PIXELS.iter().flat_map(|word| word.to_le_bytes()).collect();
    let record_bytes: Vec<u8> = RECORDS
        .iter()
        .flatten()
        .flat_map(|field| field.to_le_bytes())
        .collect();
    let pixels = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("byte compose gpu test pixels"),
        size: pixel_words.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&pixels, 0, &pixel_words);
    let records = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("byte compose gpu test records"),
        size: record_bytes.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&records, 0, &record_bytes);
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("byte compose gpu test uniform"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let destination = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("byte compose gpu test destination"),
        size: wgpu::Extent3d {
            width: EXTENT[0],
            height: EXTENT[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = destination.create_view(&wgpu::TextureViewDescriptor::default());

    let frame = ByteComposeFrame {
        pixels: &pixels,
        records: &records,
        extent: EXTENT,
        layers,
        bottom_first,
    };
    queue.write_buffer(&uniform, 0, &ByteCompose::uniform_bytes(&frame));
    let group = compose
        .bind_group(&device, &frame, &uniform, &view)
        .unwrap();
    let [x, y, z] = compose.dispatch(&frame).unwrap();

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("byte compose gpu test dispatch"),
            timestamp_writes: None,
        });
        pass.set_pipeline(compose.pipeline());
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(x, y, z);
    }
    // A 3-wide destination stores 12-byte rows; the 256-byte pitch keeps every readback row
    // padded, which is the alignment `copy_texture_to_buffer` requires for `bytes_per_row`.
    let pitch = 256u32;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("byte compose gpu test readback"),
        size: u64::from(pitch) * u64::from(EXTENT[1]),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &destination,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: Some(EXTENT[1]),
            },
        },
        destination.size(),
    );
    let submission = queue.submit([encoder.finish()]);

    staging.slice(..).map_async(wgpu::MapMode::Read, |result| {
        result.unwrap_or_else(|error| panic!("readback map failed: {error}"));
    });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(30)),
        })
        .unwrap();
    let padded = staging.slice(..).get_mapped_range().unwrap().to_vec();
    staging.unmap();
    crate::unpad_rows(
        pitch,
        usize::try_from(EXTENT[0] * 4).unwrap(),
        EXTENT[1],
        &padded,
    )
    .unwrap()
}

fn assert_exact_bytes(actual: &[u8], expected: &[[u8; 4]], setting: &str) {
    assert_eq!(actual.len(), expected.len() * 4, "{setting}");
    for (index, (pixel, expected)) in actual.chunks_exact(4).zip(expected).enumerate() {
        assert_eq!(pixel, expected, "{setting}, pixel {index}");
    }
}

#[test]
fn byte_compose_top_first_matches_literal_bytes() {
    assert_exact_bytes(
        &compose_and_read_back(false, RECORDS.len() as u32),
        &EXPECTED_TOP_FIRST,
        "top-first",
    );
}

#[test]
fn byte_compose_bottom_first_matches_literal_bytes() {
    assert_exact_bytes(
        &compose_and_read_back(true, RECORDS.len() as u32),
        &EXPECTED_BOTTOM_FIRST,
        "bottom-first",
    );
}

#[test]
fn byte_compose_zero_layers_is_opaque_black() {
    let expected = [[0u8, 0, 0, 255]; 6];
    assert_exact_bytes(&compose_and_read_back(false, 0), &expected, "zero layers");
}
