//! Ordered non-blending stamps into a Canvas RGBx destination (`0xRRGGBBXX`).
//!
//! All buffer words are little-endian. Packed pixels and palette entries are `0xRRGGBBXX`.
//! Indexed pixels use one word per pixel; only its low byte is the index. All source rows
//! are top-first, and all source offsets and strides are in words, not bytes. The destination
//! is tightly packed from word zero. No RGBA, alpha modulation, blending or scaling.

use wgpu::util::DeviceExt;

const BYTE_SPRITE_RECORD_BYTES: usize = 36;
const TILE: u32 = 8;
const PALETTE_WORDS: u32 = 256;

/// Maximum number of supplied stamps, counting fully clipped stamps.
pub const MAX_BYTE_SPRITES: usize = 1024;
/// Maximum product of padded destination pixels and nonempty clipped stamps per pass.
pub const MAX_BYTE_SPRITE_WORK: u64 = 16 * 1024 * 1024;

/// The Canvas transfer rule for this source.
#[derive(Clone, Copy, Debug)]
pub enum ByteSpriteKind {
    /// Copy all 32 bits, including the low byte.
    OpaqueRgbx,
    /// Compare the full word against `key`; skip matches and clear X on other writes.
    KeyedRgbx { key: u32 },
    /// Skip the key index before looking up a color; clear X on writes.
    Indexed {
        /// First word of this stamp's 256-word palette snapshot in the source buffer.
        palette_offset: u32,
        key: Option<u8>,
    },
}

/// One non-scaled stamp. Clipping never changes the mapping from destination to source.
#[derive(Clone, Copy, Debug)]
pub struct ByteSprite {
    /// First source pixel word. A subrectangle can start within a wider, strided image.
    pub source_offset: u32,
    /// Number of words between adjacent source rows.
    pub source_stride: u32,
    /// Width and height of the source rectangle in pixels, both nonzero.
    pub source_extent: [u32; 2],
    /// Signed destination coordinates of the first source pixel, before clipping.
    pub origin: [i32; 2],
    /// Half-open destination rectangle `[left, top, right, bottom]`, before intersecting
    /// with the destination extent. Empty clips are allowed; inverted clips are not.
    pub clip: [i32; 4],
    pub kind: ByteSpriteKind,
}

/// One ordered stamping pass. Both buffers need `STORAGE` usage and must belong to the
/// device used for the pipeline and the encoder. The destination must not alias the source.
#[derive(Clone, Copy, Debug)]
pub struct ByteSpriteFrame<'a> {
    /// Painting order: the last write to a pixel wins, and a skipped sample never writes.
    pub stamps: &'a [ByteSprite],
    /// Shared source pixels and palette snapshots.
    pub source: &'a wgpu::Buffer,
    /// The first `width * height` words are pixels. Trailing storage is left untouched.
    pub destination: &'a wgpu::Buffer,
    pub extent: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ByteSpriteError {
    #[error("byte sprite source and destination alias")]
    AliasedBuffers,
    #[error("byte sprite source and destination need STORAGE usage")]
    BufferUsage,
    #[error("byte sprite destination extent is empty or exceeds shader indexing")]
    DestinationExtent,
    #[error("byte sprite destination rectangle exceeds the buffer or device binding limit")]
    DestinationRange,
    #[error("byte sprite stamp {0} has an empty source extent or a stride smaller than its width")]
    SourceExtent(usize),
    #[error("byte sprite stamp {0} has a source rectangle outside the bindable source range")]
    SourceRange(usize),
    #[error("byte sprite stamp {0} has a palette outside the bindable source range")]
    PaletteRange(usize),
    #[error("byte sprite stamp {0} has an inverted clip")]
    Clip(usize),
    #[error("byte sprite pass exceeds the stamp count limit")]
    TooManyStamps,
    #[error("byte sprite pass exceeds the pixel-stamp work budget")]
    WorkBudget,
    #[error("byte sprite dispatch exceeds the device workgroup limit")]
    DispatchLimit,
    #[error("byte sprite records exceed the device storage binding limit")]
    RecordBindingLimit,
}

/// Device-local pipeline for non-blending Canvas sprite transfers.
#[derive(Clone)]
pub struct ByteSprites {
    device: wgpu::Device,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    limits: wgpu::Limits,
}

impl ByteSprites {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post byte sprites"),
            source: wgpu::ShaderSource::Wgsl(include_str!("byte_sprites.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("post byte sprites"),
            layout: None,
            module: &module,
            entry_point: Some("stamp"),
            compilation_options: Default::default(),
            cache: None,
        });
        let layout = pipeline.get_bind_group_layout(0);
        Self {
            device: device.clone(),
            pipeline,
            layout,
            limits: device.limits(),
        }
    }

    /// Validate the entire frame before recording any GPU work. Empty stamp lists and fully
    /// clipped frames encode no pass. This method does not submit the encoder.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: ByteSpriteFrame<'_>,
    ) -> Result<(), ByteSpriteError> {
        use ByteSpriteError as Error;

        if frame.stamps.len() > MAX_BYTE_SPRITES {
            return Err(Error::TooManyStamps);
        }
        if frame.source == frame.destination {
            return Err(Error::AliasedBuffers);
        }
        if [frame.source, frame.destination]
            .iter()
            .any(|buffer| !buffer.usage().contains(wgpu::BufferUsages::STORAGE))
        {
            return Err(Error::BufferUsage);
        }
        let [width, height] = frame.extent;
        let pixels = width
            .checked_mul(height)
            .filter(|&area| area != 0)
            .ok_or(Error::DestinationExtent)?;
        let destination_bytes = u64::from(pixels) * 4;
        let storage_limit = self.limits.max_storage_buffer_binding_size;
        if destination_bytes > frame.destination.size().min(storage_limit) {
            return Err(Error::DestinationRange);
        }
        let source_limit = (frame.source.size().min(storage_limit) / 4).min(u64::from(u32::MAX));
        let mut records = Vec::with_capacity(frame.stamps.len() * BYTE_SPRITE_RECORD_BYTES);
        let mut source_end = 0;
        for (i, sprite) in frame.stamps.iter().enumerate() {
            let ([w, h], stride) = (sprite.source_extent, sprite.source_stride);
            if w == 0 || h == 0 || stride < w {
                return Err(Error::SourceExtent(i));
            }
            // Check the full source rectangle, including texels that won't survive clipping.
            let pixel_end = u64::from(sprite.source_offset)
                + u64::from(h - 1) * u64::from(stride)
                + u64::from(w);
            if pixel_end > source_limit {
                return Err(Error::SourceRange(i));
            }
            let (kind, key, palette_offset, end) = match sprite.kind {
                ByteSpriteKind::OpaqueRgbx => (0, 0, 0, pixel_end),
                ByteSpriteKind::KeyedRgbx { key } => (1, key, 0, pixel_end),
                ByteSpriteKind::Indexed {
                    palette_offset,
                    key,
                } => {
                    let palette_end = u64::from(palette_offset) + u64::from(PALETTE_WORDS);
                    if palette_end > source_limit {
                        return Err(Error::PaletteRange(i));
                    }
                    (
                        2,
                        key.map_or(PALETTE_WORDS, u32::from),
                        palette_offset,
                        pixel_end.max(palette_end),
                    )
                }
            };
            let [left, top, right, bottom] = sprite.clip.map(i64::from);
            if left > right || top > bottom {
                return Err(Error::Clip(i));
            }
            let [x, y] = sprite.origin.map(i64::from);
            let x0 = x.max(left).max(0);
            let y0 = y.max(top).max(0);
            let x1 = (x + i64::from(w)).min(right).min(i64::from(width));
            let y1 = (y + i64::from(h)).min(bottom).min(i64::from(height));
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            // The intersection proves these coordinates are in range. Advance the source
            // start by the clipped rows/columns; the full-span check bounds shader arithmetic.
            let coord = |n| u32::try_from(n).expect("clipped coordinate fits u32");
            let start = sprite.source_offset + coord(y0 - y) * stride + coord(x0 - x);
            for word in [
                start,
                stride,
                coord(x0),
                coord(y0),
                coord(x1),
                coord(y1),
                kind,
                key,
                palette_offset,
            ] {
                records.extend_from_slice(&word.to_le_bytes());
            }
            source_end = source_end.max(end);
        }
        if records.is_empty() {
            return Ok(());
        }
        let count =
            u32::try_from(records.len() / BYTE_SPRITE_RECORD_BYTES).expect("bounded stamp count");
        let [x, y] = [width.div_ceil(TILE), height.div_ceil(TILE)];
        let dispatch_limit = self.limits.max_compute_workgroups_per_dimension;
        if x > dispatch_limit || y > dispatch_limit {
            return Err(Error::DispatchLimit);
        }
        if u64::from(x) * u64::from(y) * u64::from(TILE * TILE) * u64::from(count)
            > MAX_BYTE_SPRITE_WORK
        {
            return Err(Error::WorkBudget);
        }
        if records.len() as u64 > storage_limit {
            return Err(Error::RecordBindingLimit);
        }

        let records = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("post byte sprite records"),
                contents: &records,
                usage: wgpu::BufferUsages::STORAGE,
            });
        let uniform = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("post byte sprite params"),
                contents: &[width, height, count, 0].map(u32::to_le_bytes).concat(),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post byte sprites"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                prefix_binding(1, frame.destination, destination_bytes),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: records.as_entire_binding(),
                },
                prefix_binding(3, frame.source, source_end * 4),
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("post byte sprites"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(x, y, 1);
        Ok(())
    }
}

fn prefix_binding(binding: u32, buffer: &wgpu::Buffer, size: u64) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer,
            offset: 0,
            size: Some(wgpu::BufferSize::new(size).expect("nonempty validated binding")),
        }),
    }
}

#[cfg(test)]
#[path = "byte_sprites_gpu_tests.rs"]
mod gpu_tests;
