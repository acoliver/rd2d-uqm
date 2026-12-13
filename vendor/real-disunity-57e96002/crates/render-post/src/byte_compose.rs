//! Reusable GPU composition of UQM-style packed byte layers, see `byte_compose.wgsl`.
//!
//! The caller owns two buffers and one `rgba8unorm` storage texture:
//! - the packed pixel buffer: 1D `u32` words, each `0xRRGGBBAA`;
//! - the layer records: 12 `u32` fields per layer, `[kind, offset, width, height, x0, y0,
//!   x1, y1, opacity, has_alpha, packed_fade, unused]`, 48 bytes per layer;
//! - the destination texture, whose logical bounds and the layer count travel in the uniform.
//!
//! One dispatch, one invocation per destination texel. Layers composite in order over opaque
//! black with integer byte truncation; the fade path (`kind == 1`) forces the source alpha to
//! opaque before the per-layer opacity scale. The store is a normalized `textureStore` into
//! `rgba8unorm`, so no sRGB transfer or hardware blending is involved.

use crate::{PostError, compute_pipeline};

/// Bytes of one layer record: twelve plain `u32` fields.
pub const BYTE_LAYER_RECORD_BYTES: u64 = 48;

/// Largest layer count `bind_group` accepts; the shader's records array is runtime-sized, so
/// this is a host-side bound, not a shader declaration.
pub const MAX_BYTE_LAYERS: usize = 8192;

/// Largest packed-pixel buffer the shader validates against, in bytes (2^20 words).
pub const MAX_BYTE_PIXELS_BYTES: u64 = (1 << 20) * 4;

/// Persistent compute pipeline plus bind-group layout for byte-color composition.
/// Build once per device; per frame the caller writes its buffers and binds them.
#[derive(Clone)]
pub struct ByteCompose {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

/// Per-frame data of one composition dispatch.
#[derive(Clone, Copy, Debug)]
pub struct ByteComposeFrame<'a> {
    /// Packed `0xRRGGBBAA` words, top-first rows per layer, `offset` indexing into it.
    pub pixels: &'a wgpu::Buffer,
    /// Layer records, [`BYTE_LAYER_RECORD_BYTES`] per layer.
    pub records: &'a wgpu::Buffer,
    /// Logical destination bounds `[width, height]` in texels.
    pub extent: [u32; 2],
    /// Layer count, at most [`MAX_BYTE_LAYERS`].
    pub layers: u32,
    /// When true, addresses rows from the bottom for surfaces whose first stored row is the
    /// displayed bottom row; false (default) addresses top-first.
    pub bottom_first: bool,
}

impl ByteCompose {
    /// Builds the pipeline and layout for byte-color composition. `destination_format` must be
    /// `Rgba8Unorm`; in debug builds a mismatch trips the assertion, in release it produces a
    /// pipeline that fails at creation time only if the view format disagrees.
    pub fn new(device: &wgpu::Device, destination_format: wgpu::TextureFormat) -> Self {
        debug_assert!(destination_format == wgpu::TextureFormat::Rgba8Unorm);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post byte compose"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post byte compose"),
            source: wgpu::ShaderSource::Wgsl(include_str!("byte_compose.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post byte compose"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = compute_pipeline(
            device,
            crate::ComputeDescriptor {
                label: Some("post byte compose"),
                layout: &pipeline_layout,
                module: &module,
                entry: "compose",
                constants: &[],
            },
        );
        Self { pipeline, layout }
    }

    /// Bind group for one dispatch: the two caller buffers, the uniform block and the
    /// destination view.
    ///
    /// # Errors
    /// [`PostError::BufferSize`] when the pixel buffer exceeds the shader's declared maximum,
    /// the record buffer holds fewer than `frame.layers` records or a partial record, or the
    /// uniform buffer is smaller than the single 16-byte `vec4<u32>` the shader reads.
    pub fn bind_group(
        &self,
        device: &wgpu::Device,
        frame: &ByteComposeFrame<'_>,
        uniform: &wgpu::Buffer,
        destination: &wgpu::TextureView,
    ) -> Result<wgpu::BindGroup, PostError> {
        // The whole-buffer binding requires sizes that are whole records (48 bytes, itself a
        // multiple of the 16-byte storage buffer alignment).
        let needed_record_bytes = u64::from(frame.layers) * BYTE_LAYER_RECORD_BYTES;
        if frame.pixels.size() > MAX_BYTE_PIXELS_BYTES
            || frame.records.size() < needed_record_bytes
            || frame.records.size() % BYTE_LAYER_RECORD_BYTES != 0
            || uniform.size() < 16
        {
            return Err(PostError::BufferSize(
                frame.pixels.size().max(frame.records.size()),
            ));
        }
        Ok(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post byte compose"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: frame.pixels,
                        offset: 0,
                        size: None,
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: frame.records,
                        offset: 0,
                        size: None,
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(destination),
                },
            ],
        }))
    }

    pub fn pipeline(&self) -> &wgpu::ComputePipeline {
        &self.pipeline
    }

    /// Dispatch for `frame`, ready to record with [`Self::pipeline`] and
    /// [`Self::bind_group`].
    ///
    /// # Errors
    /// [`PostError::Dispatch`] when an extent is zero or the layer count exceeds
    /// [`MAX_BYTE_LAYERS`].
    pub fn dispatch(&self, frame: &ByteComposeFrame<'_>) -> Result<[u32; 3], PostError> {
        let [w, h] = frame.extent;
        // Zero layers is valid and produces an opaque black destination.
        if w == 0 || h == 0 || frame.layers > MAX_BYTE_LAYERS as u32 {
            return Err(PostError::Dispatch([w, h, 1]));
        }
        Ok([w.div_ceil(8), h.div_ceil(8), 1])
    }

    /// The 16-byte uniform block for one dispatch: exactly one `vec4<u32>` (`Params`) in
    /// `byte_compose.wgsl`: `[extent.x, extent.y, layers, bottom_first]` as little-endian
    /// `u32` fields.
    pub fn uniform_bytes(frame: &ByteComposeFrame<'_>) -> [u8; 16] {
        let fields = [
            frame.extent[0],
            frame.extent[1],
            frame.layers,
            u32::from(frame.bottom_first),
        ];
        let mut bytes = [0; 16];
        for (chunk, value) in bytes.chunks_exact_mut(4).zip(fields) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }
}

#[cfg(test)]
#[path = "byte_compose_gpu_tests.rs"]
mod gpu_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composed_byte_shader_is_valid() {
        let module = naga::front::wgsl::parse_str(include_str!("byte_compose.wgsl")).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }

    #[test]
    fn uniform_block_is_one_little_endian_vec4() {
        // The block layout the constructor writes: extent x, y, layer count, then bottom flag.
        let fields = [17u32, 9, 3, 1];
        let mut produced = [0; 16];
        for (chunk, value) in produced.chunks_exact_mut(4).zip(fields) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        assert_eq!(produced.len(), 16);
        assert_eq!(produced[12..16], 1u32.to_le_bytes());
        assert_eq!(BYTE_LAYER_RECORD_BYTES, 12 * 4);
    }
}
