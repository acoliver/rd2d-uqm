//! Opt-in GPU composition for the RD2D display (`UQM_RD2D_GPU_COMPOSE=1`).
//!
//! With the opt-in set, the ordinary presentation composites the frame on the
//! GPU instead of on the CPU: the engine's `ByteCompose` compute pass writes
//! the same `Rgba8Unorm` copy-source texture the nearest-copy draw samples,
//! and the present path performs no CPU composition and no `write_texture`.
//! Automation capture uses the CPU reference by default. With
//! `UQM_RD2D_GPU_CAPTURE=1`, it reads the texture sampled by the successful
//! surface submission instead.
//!
//! The CPU-side work per frame is flattening the layers into the vendor's
//! packed inputs: every non-indexed Screen canvas copies its 32-bit words
//! top-first into one `u32` storage buffer (the words are `0xRRGGBBAA` in
//! host order, which is the little-endian order the shader reads), and each
//! layer becomes one 48-byte record with absolute clamped clip coordinates.
//! A `Layer::Color` fade becomes one kind-1 full-frame record whose
//! `packed_fade` word is `0xRRGGBBFF` and whose `opacity` is `rgba[3]`, the
//! fade weight the shader applies once against the forced-opaque source
//! alpha.
//!
//! The frame texture is created with `STORAGE_BINDING` only when this path is
//! enabled; without the opt-in the texture is identical minus that usage and
//! the CPU path composes it as before.
//!
//! Capacity and layout are hard errors: layer counts and packed pixel words
//! beyond the vendor's validated bounds fail the present with the offending
//! number, never a silent fallback to CPU composition.

use uqm_engine::graphics::canvas::Canvas;
use uqm_engine::graphics::geometry::Rect;
use uqm_engine::host::{Layer, PresentFrame};
use wgpu::util::DeviceExt;
use worldrunner_render_post::{
    ByteCompose, ByteComposeFrame, BYTE_LAYER_RECORD_BYTES, MAX_BYTE_LAYERS, MAX_BYTE_PIXELS_BYTES,
};

use super::LOGICAL;

/// One 48-byte layer record: the vendor's twelve plain `u32` fields.
///
/// Layout (`byte_compose.wgsl`):
/// `[kind, offset, width, height, x0, y0, x1, y1, opacity, has_alpha, packed_fade, unused]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Record {
    kind: u32,
    offset: u32,
    width: u32,
    height: u32,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    opacity: u32,
    has_alpha: u32,
    packed_fade: u32,
    unused: u32,
}

impl Record {
    /// The record as three little-endian `vec4<u32>` rows, the layout the
    /// vendor shader reads.
    fn rows(&self) -> [[u32; 4]; 3] {
        [
            [self.kind, self.offset, self.width, self.height],
            [self.x0, self.y0, self.x1, self.y1],
            [self.opacity, self.has_alpha, self.packed_fade, self.unused],
        ]
    }

    /// The little-endian bytes of the three rows.
    fn bytes(&self) -> [u8; BYTE_LAYER_RECORD_BYTES as usize] {
        let mut out = [0u8; BYTE_LAYER_RECORD_BYTES as usize];
        for (chunk, row) in out.as_chunks_mut::<16>().0.iter_mut().zip(self.rows()) {
            for (field, value) in chunk.as_chunks_mut::<4>().0.iter_mut().zip(row) {
                field.copy_from_slice(&value.to_le_bytes());
            }
        }
        out
    }
}

/// The packed GPU inputs of one frame, in the order the vendor shader
/// composites them.
#[derive(Debug)]
pub(super) struct PackedFrame {
    /// Packed `0xRRGGBBAA` words, top-first, concatenated in layer order.
    pub pixels: Vec<u32>,
    /// One record per compositing layer, in the same order.
    pub records: Vec<Record>,
}

/// The absolute, clamped clip of a Screen layer: the same absolute
/// destination coordinates the CPU reference composition uses, further
/// clamped to the canvas (rows and columns past its edge contribute nothing
/// there, matching the reference loop's breaks). `None` when the layer
/// contributes nothing.
fn screen_clip(canvas: &Canvas, rect: Option<Rect>) -> Option<(usize, usize, usize, usize)> {
    let width = canvas.width().max(0) as usize;
    let height = canvas.height().max(0) as usize;
    if width == 0 || height == 0 {
        return None;
    }
    let (clip_x0, clip_y0, clip_x1, clip_y1) = match rect {
        Some(rect) => {
            let x0 = rect.corner.x.max(0) as usize;
            let y0 = rect.corner.y.max(0) as usize;
            let x1 = (i32::from(rect.corner.x) + i32::from(rect.extent.width)).max(0) as usize;
            let y1 = (i32::from(rect.corner.y) + i32::from(rect.extent.height)).max(0) as usize;
            (
                x0,
                y0,
                x1.min(LOGICAL[0] as usize),
                y1.min(LOGICAL[1] as usize),
            )
        }
        None => (0, 0, LOGICAL[0] as usize, LOGICAL[1] as usize),
    };
    let clip_x1 = clip_x1.min(width);
    let clip_y1 = clip_y1.min(height);
    if clip_x0 >= clip_x1 || clip_y0 >= clip_y1 {
        return None;
    }
    Some((clip_x0, clip_y0, clip_x1, clip_y1))
}

/// Flatten one presentation into the vendor's packed inputs.
///
/// The rules match the CPU reference composition exactly:
/// - indexed Screen canvases are skipped, as the reference path skips them,
///   and contribute no record;
/// - Screen clips are absolute, clamped to the logical frame and the canvas,
///   and the source word is addressed at the absolute coordinate (SDL
///   parity: the source rect equals the destination rect);
/// - `has_alpha` is exactly `canvas.format().has_alpha()`, so an Rgbx canvas
///   stores `0xRRGGBB00` and the shader's kind-0 path forces the source
///   alpha opaque for `has_alpha == 0`, exactly as the reference's
///   `if has_alpha { word as u8 } else { 0xff }` does;
/// - a `Layer::Color` fade is one kind-1 full-frame record: `packed_fade` is
///   `0xRRGGBBFF` and `opacity` is `rgba[3]`. A zero-weight fade still gets
///   a record (the shader skips `opacity == 0`), keeping layer order intact.
///
/// # Errors
/// Returns an explicit error, never a CPU fallback, when the frame exceeds a
/// vendor-validated bound: more than [`MAX_BYTE_LAYERS`] layers, or packed
/// pixel words beyond [`MAX_BYTE_PIXELS_BYTES`].
pub(super) fn pack_frame(frame: &PresentFrame<'_>) -> Result<PackedFrame, String> {
    if LOGICAL[0] == 0 || LOGICAL[1] == 0 {
        return Err(format!(
            "RD2D GPU compose: invalid logical frame {}x{}",
            LOGICAL[0], LOGICAL[1]
        ));
    }
    if frame.layers.len() > MAX_BYTE_LAYERS {
        return Err(format!(
            "RD2D GPU compose: {} layers exceeds the maximum of {MAX_BYTE_LAYERS}",
            frame.layers.len()
        ));
    }
    let max_pixel_words = MAX_BYTE_PIXELS_BYTES as usize / 4;
    let frame_width = LOGICAL[0] as usize;
    let frame_height = LOGICAL[1] as usize;
    let mut packed = PackedFrame {
        pixels: Vec::new(),
        records: Vec::new(),
    };
    packed.records.reserve(frame.layers.len());
    for layer in &frame.layers {
        match layer {
            Layer::Screen {
                screen,
                canvas,
                alpha,
                rect,
            } => {
                if canvas.is_indexed() {
                    // The reference composition skips indexed canvases; no
                    // record keeps both paths identical.
                    continue;
                }
                let Some((clip_x0, clip_y0, clip_x1, clip_y1)) = screen_clip(canvas, *rect) else {
                    continue;
                };
                let width = canvas.width().max(0) as usize;
                let height = canvas.height().max(0) as usize;
                if packed.pixels.len() + width * height > max_pixel_words {
                    return Err(format!(
                        "RD2D GPU compose: screen {screen} needs {} packed pixel words, beyond the maximum of {max_pixel_words}",
                        packed.pixels.len() + width * height
                    ));
                }
                let offset = packed.pixels.len() as u32;
                // Whole canvas rows, top-first: the shader addresses one
                // source word per clip cell as `offset + row * width + p.x`,
                // so the buffer must hold every row, not only the clipped
                // columns. `to_le` is a no-op on little-endian hosts and
                // makes the byte order explicit where it is not.
                for y in 0..height {
                    let row = &canvas.words()[y * width..y * width + width];
                    for word in row {
                        packed.pixels.push(word.to_le());
                    }
                }
                packed.records.push(Record {
                    kind: 0,
                    offset,
                    width: width as u32,
                    height: height as u32,
                    x0: clip_x0 as u32,
                    y0: clip_y0 as u32,
                    x1: clip_x1 as u32,
                    y1: clip_y1 as u32,
                    opacity: u32::from(*alpha),
                    has_alpha: u32::from(canvas.format().has_alpha()),
                    packed_fade: 0,
                    unused: 0,
                });
            }
            Layer::Color { rgba } => packed.records.push(Record {
                kind: 1,
                offset: 0,
                width: 0,
                height: 0,
                // Absolute full-frame clip.
                x0: 0,
                y0: 0,
                x1: frame_width as u32,
                y1: frame_height as u32,
                opacity: u32::from(rgba[3]),
                has_alpha: 0,
                packed_fade: (u32::from(rgba[0]) << 24)
                    | (u32::from(rgba[1]) << 16)
                    | (u32::from(rgba[2]) << 8)
                    | 0xff,
                unused: 0,
            }),
        }
    }
    if packed.pixels.len() as u64 * 4 > MAX_BYTE_PIXELS_BYTES {
        return Err(format!(
            "RD2D GPU compose: {} packed pixel bytes exceeds the shader maximum of {MAX_BYTE_PIXELS_BYTES}",
            packed.pixels.len() as u64 * 4
        ));
    }
    Ok(packed)
}

/// Persistent buffers and the pipeline for the opt-in GPU compose path.
///
/// The pixel buffer is allocated once at the shader's whole-buffer maximum
/// and the record buffer at the whole-record maximum, so a frame never
/// reallocates or fails at bind time for size: the vendor's whole-buffer
/// bindings only require sizes that are whole records (48 bytes, itself a
/// multiple of the 16-byte storage alignment), which the fixed sizes satisfy.
/// The bind group is rebuilt only when the packed shape changes; the uniform
/// block is rewritten whenever the layer count changes.
pub struct GpuCompose {
    compose: ByteCompose,
    pixels: wgpu::Buffer,
    records: wgpu::Buffer,
    uniform: wgpu::Buffer,
    group: Option<wgpu::BindGroup>,
    /// The record count the current `group` was built for.
    bound_layers: u32,
    /// The record count the current `group` was built for, for comparison.
    group_layers: u32,
    /// The uniform block the queue holds for the current dispatch.
    last_uniform: [u8; 16],
    /// The pixel-buffer byte count the current `group` was built for.
    bound_pixel_bytes: u64,
    last_pixels: Vec<u32>,
    last_records: Vec<Record>,
}

impl GpuCompose {
    /// Allocate the pipeline and the persistent buffers. The destination is
    /// the same texture the nearest-copy draw samples.
    ///
    /// # Errors
    /// An explicit string when the frame texture view cannot be made.
    pub fn new(device: &wgpu::Device, source: &wgpu::Texture) -> Result<Self, String> {
        let _ = source;
        let compose = ByteCompose::new(device, super::SOURCE_FORMAT);
        let pixels = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uqm rd2d gpu compose pixels"),
            size: MAX_BYTE_PIXELS_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let records = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uqm rd2d gpu compose records"),
            size: (MAX_BYTE_LAYERS as u64) * BYTE_LAYER_RECORD_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uqm rd2d gpu compose uniform"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            compose,
            pixels,
            records,
            uniform,
            group: None,
            bound_layers: u32::MAX,
            group_layers: u32::MAX,
            bound_pixel_bytes: u64::MAX,
            last_uniform: [0u8; 16],
            last_pixels: Vec::new(),
            last_records: Vec::new(),
        })
    }

    /// Flatten `frame` and queue the buffer writes. Call before building the
    /// command encoder, so the writes stage on the same queue the compute
    /// pass submits on.
    pub fn stage(&mut self, queue: &wgpu::Queue, frame: &PresentFrame<'_>) -> Result<(), String> {
        let packed = pack_frame(frame)?;
        let pixel_bytes = packed.pixels.len() as u64 * 4;
        // Rewrite only what changed: the bind group covers whole buffers, so
        // an identical frame needs no queue write at all.
        if packed.pixels != self.last_pixels || pixel_bytes != self.bound_pixel_bytes {
            let mut bytes = vec![0u8; pixel_bytes as usize];
            for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(&packed.pixels) {
                chunk.copy_from_slice(&word.to_le_bytes());
            }
            queue.write_buffer(&self.pixels, 0, &bytes);
        }
        if packed.records != self.last_records || pixel_bytes != self.bound_pixel_bytes {
            let mut bytes = vec![0u8; packed.records.len() * BYTE_LAYER_RECORD_BYTES as usize];
            for (chunk, record) in bytes
                .as_chunks_mut::<{ BYTE_LAYER_RECORD_BYTES as usize }>()
                .0
                .iter_mut()
                .zip(&packed.records)
            {
                chunk.copy_from_slice(&record.bytes());
            }
            queue.write_buffer(&self.records, 0, &bytes);
        }
        self.bound_pixel_bytes = pixel_bytes;
        self.bound_layers = packed.records.len() as u32;
        self.last_pixels = packed.pixels;
        self.last_records = packed.records;
        Ok(())
    }

    /// Record the compute dispatch on `encoder`, writing the destination
    /// texture. The bind group is rebuilt only when the packed shape changed
    /// since the last dispatch.
    ///
    /// # Errors
    /// An explicit string when the vendor refuses the bind group or the
    /// dispatch (extent or layer count outside its validated bounds).
    pub fn record_compute(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        destination: &wgpu::TextureView,
    ) -> Result<(), String> {
        let frame = ByteComposeFrame {
            pixels: &self.pixels,
            records: &self.records,
            extent: LOGICAL,
            layers: self.bound_layers,
            // The source texture holds bottom-first rows for the copy draw;
            // the compose shader now flips source row when reading bottom-first.
            bottom_first: true,
        };
        // The bind group covers whole buffers, so it only needs rebuilding
        // when the packed shape (layer count or pixel bytes) changed.
        if self.group.is_none() || self.bound_layers != self.group_layers {
            let group = self
                .compose
                .bind_group(device, &frame, &self.uniform, destination)
                .map_err(|error| format!("RD2D GPU compose bind group failed: {error}"))?;
            self.group = Some(group);
            self.group_layers = self.bound_layers;
        }
        // The uniform is one 16-byte block, rewritten with the layer count
        // and staged on the same queue before the dispatch is recorded.
        let uniform = ByteCompose::uniform_bytes(&frame);
        if uniform != self.last_uniform {
            queue.write_buffer(&self.uniform, 0, &uniform);
            self.last_uniform = uniform;
        }
        let group = self
            .group
            .as_ref()
            .ok_or_else(|| "RD2D GPU compose bind group is missing".to_string())?;
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("uqm rd2d gpu compose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(self.compose.pipeline());
        pass.set_bind_group(0, group, &[]);
        let [x, y, z] = self
            .compose
            .dispatch(&frame)
            .map_err(|error| format!("RD2D GPU compose dispatch failed: {error}"))?;
        pass.dispatch_workgroups(x, y, z);
        Ok(())
    }

    /// Compose a full opaque RGBx Main layer directly from the sprite output.
    /// `pixels` must be a storage buffer of top-first words for the logical
    /// frame. Record this after sprite rasterization on the same encoder.
    ///
    /// # Errors
    /// Returns an error if the buffer size is not exactly one logical frame
    /// or if the vendor rejects the bind group or dispatch.
    pub fn record_sprite_compute(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        destination: &wgpu::TextureView,
        pixels: &wgpu::Buffer,
    ) -> Result<(), String> {
        let [width, height] = LOGICAL;
        let expected = u64::from(width) * u64::from(height) * 4;
        if pixels.size() != expected {
            return Err(format!(
                "RD2D GPU sprite compose: pixel buffer has {} bytes, expected {expected}",
                pixels.size()
            ));
        }

        let record = Record {
            kind: 0,
            offset: 0,
            width,
            height,
            x0: 0,
            y0: 0,
            x1: width,
            y1: height,
            opacity: 255,
            has_alpha: 0,
            packed_fade: 0,
            unused: 0,
        };
        // Keep the per-dispatch metadata separate from the normal frame cache.
        let records = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("uqm rd2d sprite compose record"),
            contents: &record.bytes(),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let frame = ByteComposeFrame {
            pixels,
            records: &records,
            extent: LOGICAL,
            layers: 1,
            bottom_first: true,
        };
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("uqm rd2d sprite compose uniform"),
            contents: &ByteCompose::uniform_bytes(&frame),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = self
            .compose
            .bind_group(device, &frame, &uniform, destination)
            .map_err(|error| format!("RD2D GPU sprite compose bind group failed: {error}"))?;
        let [x, y, z] = self
            .compose
            .dispatch(&frame)
            .map_err(|error| format!("RD2D GPU sprite compose dispatch failed: {error}"))?;
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("uqm rd2d sprite compose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(self.compose.pipeline());
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(x, y, z);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::graphics::canvas::Canvas;
    use uqm_engine::graphics::canvas::PixelFormat as CanvasFormat;
    use uqm_engine::host::{Layer, PresentFrame};

    fn canvas(format: CanvasFormat, width: i32, height: i32, words: &[u32]) -> Canvas {
        let mut canvas = Canvas::new(format, width, height);
        canvas.words_mut().copy_from_slice(words);
        canvas
    }

    #[test]
    fn offscreen_metal_composes_sprite_destination_between_normal_frames() {
        use super::super::{gpu_sprites::GpuSprites, SOURCE_FORMAT};
        use uqm_engine::host::SpriteStamp;
        use worldrunner_render_gpu::submission::SubmissionAuthority;
        use worldrunner_render_post::{FrameConfig, Readback};

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("offscreen Metal adapter");
        assert_eq!(adapter.get_info().backend, wgpu::Backend::Metal);
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .expect("offscreen Metal device");
        let [width, height] = LOGICAL;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen RD2D sprite composition"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SOURCE_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let mut compose = GpuCompose::new(&device, &texture).expect("compositor");
        let authority = SubmissionAuthority::new(queue.clone());
        let stride = width as usize * 4;
        let size = stride * height as usize;
        let top = size - stride;
        let mut readback = Readback::new(
            &device,
            FrameConfig::new(LOGICAL, SOURCE_FORMAT, 1),
            size as u64,
        )
        .expect("RGBA staging buffer");
        let mut submit_and_read = |encoder: wgpu::CommandEncoder| {
            queue.submit([encoder.finish()]);
            readback
                .read(&device, &authority, &texture)
                .expect("RGBA readback")
        };
        // Both normal frames use the same record, and only the pixel words change.
        let record_normal = |compose: &mut GpuCompose, first_word| {
            let main = canvas(CanvasFormat::Rgbx, 2, 1, &[first_word, 0xabcdef00]);
            let frame = PresentFrame {
                force_redraw: 0,
                transition: 255,
                fade: 255,
                layers: vec![Layer::Screen {
                    screen: 0,
                    canvas: &main,
                    alpha: 255,
                    rect: Some(Rect::new(0, 0, 1, 1)),
                }],
            };
            compose.stage(&queue, &frame).expect("stage normal frame");
            let mut encoder = device.create_command_encoder(&Default::default());
            compose
                .record_compute(&device, &queue, &mut encoder, &view)
                .expect("record normal frame");
            encoder
        };

        let before = submit_and_read(record_normal(&mut compose, 0x12345600));
        assert_eq!(&before[..4], &[0, 0, 0, 255]);
        assert_eq!(
            &before[top..top + 8],
            &[0x12, 0x34, 0x56, 255, 0, 0, 0, 255]
        );

        let mut main = Canvas::new(CanvasFormat::Rgbx, width as i32, height as i32);
        main.words_mut().fill(0x10203000);
        let stamps = [SpriteStamp {
            source: canvas(CanvasFormat::Rgbx, 1, 2, &[0x34567800, 0x56789a00]),
            origin: [0, 0],
        }];
        let mut encoder = device.create_command_encoder(&Default::default());
        let sprite_destination = GpuSprites::new(&device)
            .encode_stamps(&device, &mut encoder, &main, &stamps)
            .expect("encode sprite stamp");
        compose
            .record_sprite_compute(&device, &mut encoder, &view, &sprite_destination)
            .expect("bind sprite destination directly");
        let sprite = submit_and_read(encoder);
        assert_eq!(&sprite[..4], &[0x10, 0x20, 0x30, 255]);
        assert_eq!(
            &sprite[top - stride..top - stride + 4],
            &[0x56, 0x78, 0x9a, 255]
        );
        assert_eq!(
            &sprite[top..top + 8],
            &[0x34, 0x56, 0x78, 255, 0x10, 0x20, 0x30, 255]
        );

        let after = submit_and_read(record_normal(&mut compose, 0x9abcde00));
        assert_eq!(&after[..4], &[0, 0, 0, 255]);
        assert_eq!(&after[top..top + 8], &[0x9a, 0xbc, 0xde, 255, 0, 0, 0, 255]);

        let mut encoder = device.create_command_encoder(&Default::default());
        for invalid_size in [size as u64 - 4, size as u64 + 4] {
            let invalid = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: invalid_size,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            compose
                .record_sprite_compute(&device, &mut encoder, &view, &invalid)
                .expect_err("sprite buffer must have exactly one RGBx word per logical pixel");
        }
    }

    #[test]
    fn kind0_records_carry_absolute_clipped_coordinates() {
        // A clipped patch at (1,1) of a 2x2 Rgbx canvas: the record holds the
        // absolute clip and the pixel buffer holds whole canvas rows, so the
        // shader's `offset + row * width + p.x` addressing works.
        let patch = canvas(
            CanvasFormat::Rgbx,
            2,
            2,
            &[0x00000000, 0x00000000, 0x00000000, 0x12345600],
        );
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers: vec![Layer::Screen {
                screen: 0,
                canvas: &patch,
                alpha: 255,
                rect: Some(Rect::new(1, 1, 1, 1)),
            }],
        };
        let packed = pack_frame(&frame).expect("packing succeeds");
        // Whole canvas rows, top-first, not only the clipped cell.
        assert_eq!(packed.pixels, vec![0, 0, 0, 0x12345600]);
        let record = packed.records[0];
        assert_eq!(record.kind, 0);
        assert_eq!(record.offset, 0);
        assert_eq!((record.width, record.height), (2, 2));
        assert_eq!((record.x0, record.y0, record.x1, record.y1), (1, 1, 2, 2));
        assert_eq!(record.opacity, 255);
        // Rgbx has no alpha: has_alpha is exactly canvas.format().has_alpha().
        assert_eq!(record.has_alpha, 0);
    }

    #[test]
    fn kind1_fade_records_are_full_frame_with_packed_colour_and_opacity() {
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers: vec![Layer::Color {
                rgba: [0x10, 0x20, 0x30, 64],
            }],
        };
        let packed = pack_frame(&frame).expect("packing succeeds");
        assert!(packed.pixels.is_empty());
        let record = packed.records[0];
        assert_eq!(record.kind, 1);
        assert_eq!(record.opacity, 64);
        assert_eq!(record.packed_fade, 0x102030ff);
        assert_eq!(
            (record.x0, record.y0, record.x1, record.y1),
            (0, 0, LOGICAL[0], LOGICAL[1])
        );
    }

    #[test]
    fn layer_order_and_alpha_formats_are_preserved() {
        // An Rgba canvas keeps its word alpha (has_alpha 1) and an Rgbx one
        // does not (has_alpha 0); the record order matches the layer order.
        let opaque = canvas(CanvasFormat::Rgbx, 1, 1, &[0xa1b2c300]);
        let transparent = canvas(CanvasFormat::Rgba, 1, 1, &[0xa1b2c380]);
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers: vec![
                Layer::Screen {
                    screen: 0,
                    canvas: &opaque,
                    alpha: 255,
                    rect: None,
                },
                Layer::Screen {
                    screen: 1,
                    canvas: &transparent,
                    alpha: 128,
                    rect: None,
                },
            ],
        };
        let packed = pack_frame(&frame).expect("packing succeeds");
        assert_eq!(packed.pixels.len(), 2);
        assert_eq!(packed.records[0].has_alpha, 0);
        assert_eq!(packed.records[1].has_alpha, 1);
        assert_eq!(packed.records[1].opacity, 128);
    }

    #[test]
    fn indexed_and_empty_canvases_are_skipped_without_records() {
        let indexed = Canvas::new(CanvasFormat::Indexed, 2, 2);
        let empty = canvas(CanvasFormat::Rgbx, 0, 0, &[]);
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers: vec![
                Layer::Screen {
                    screen: 0,
                    canvas: &indexed,
                    alpha: 255,
                    rect: None,
                },
                Layer::Screen {
                    screen: 1,
                    canvas: &empty,
                    alpha: 255,
                    rect: None,
                },
            ],
        };
        let packed = pack_frame(&frame).expect("packing succeeds");
        assert!(packed.pixels.is_empty());
        assert!(packed.records.is_empty());
    }

    #[test]
    fn clips_outside_the_frame_are_skipped() {
        let patch = canvas(CanvasFormat::Rgbx, 2, 2, &[1, 2, 3, 4]);
        let outside = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers: vec![Layer::Screen {
                screen: 0,
                canvas: &patch,
                alpha: 255,
                rect: Some(Rect::new(LOGICAL[0] as i16 + 1, 0, 1, 1)),
            }],
        };
        let packed = pack_frame(&outside).expect("packing succeeds");
        assert!(packed.records.is_empty());
    }

    #[test]
    fn record_rows_are_little_endian_and_whole() {
        let record = Record {
            kind: 0,
            offset: 1,
            width: 2,
            height: 3,
            x0: 4,
            y0: 5,
            x1: 6,
            y1: 7,
            opacity: 255,
            has_alpha: 1,
            packed_fade: 0,
            unused: 0,
        };
        let bytes = record.bytes();
        assert_eq!(bytes.len(), BYTE_LAYER_RECORD_BYTES as usize);
        for (chunk, value) in bytes
            .as_chunks::<4>()
            .0
            .iter()
            .zip([0u32, 1, 2, 3, 4, 5, 6, 7, 255, 1, 0, 0])
        {
            assert_eq!(u32::from_le_bytes(*chunk), value);
        }
    }

    #[test]
    fn too_many_layers_is_an_explicit_error() {
        // A frame with more layers than the vendor bound; packing must
        // refuse with the number, not fall back.
        let base = canvas(CanvasFormat::Rgbx, 1, 1, &[0]);
        let mut layers = Vec::new();
        for index in 0..=MAX_BYTE_LAYERS {
            layers.push(Layer::Screen {
                screen: index as i32,
                canvas: &base,
                alpha: 255,
                rect: None,
            });
        }
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers,
        };
        let error = pack_frame(&frame).expect_err("over-bound layer count is refused");
        assert!(error.contains(&MAX_BYTE_LAYERS.to_string()));
    }
}
