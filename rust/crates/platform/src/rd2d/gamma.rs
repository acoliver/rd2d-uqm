//! The gamma the player selects, applied while the final pass draws the game
//! image. A gamma above 1 brightens the image; 1 uses the plain copy instead.

const SHADER: &str = r"
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> exponent: vec4<f32>;
struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@vertex fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return Vertex(vec4<f32>(x, y, 0.0, 1.0), vec2<f32>(x, -y) * 0.5 + 0.5);
}
@fragment fn fragment(in: Vertex) -> @location(0) vec4<f32> {
    let size = textureDimensions(source);
    var texel = min(vec2<u32>(in.uv * vec2<f32>(size)), size - vec2<u32>(1u));
    // The first stored row is the bottom of the image.
    texel.y = size.y - 1u - texel.y;
    let color = textureLoad(source, vec2<i32>(texel), 0);
    return vec4<f32>(pow(color.rgb, exponent.xxx), color.a);
}
";

/// A nearest copy of a bottom-first image that applies gamma.
pub(super) struct Gamma {
    pipeline: wgpu::RenderPipeline,
    exponent: wgpu::Buffer,
    group: wgpu::BindGroup,
    power: f32,
}

impl Gamma {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        image: &wgpu::Texture,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("uqm rd2d gamma"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("uqm rd2d gamma"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                targets: &[Some(format.into())],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let exponent = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uqm rd2d gamma"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = bind(device, &pipeline, &exponent, image);
        Self {
            pipeline,
            exponent,
            group,
            power: 1.0,
        }
    }

    /// Draw `image` from now on.
    pub(super) fn set_image(&mut self, device: &wgpu::Device, image: &wgpu::Texture) {
        self.group = bind(device, &self.pipeline, &self.exponent, image);
    }

    pub(super) fn set(&mut self, queue: &wgpu::Queue, gamma: f32) {
        self.power = gamma.recip();
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&self.power.to_le_bytes());
        queue.write_buffer(&self.exponent, 0, &bytes);
    }

    /// The power each color is raised to.
    pub(super) fn power(&self) -> f32 {
        self.power
    }

    /// Draw the image over the pass's current viewport.
    pub(super) fn record(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    exponent: &wgpu::Buffer,
    image: &wgpu::Texture,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("uqm rd2d gamma"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &image.create_view(&Default::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: exponent.as_entire_binding(),
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::LOGICAL;
    use crate::rd2d::{capture::read_final_pass, gpu::FinalImage};
    use worldrunner_render_gpu::submission::SubmissionAuthority;
    use worldrunner_render_post::{AttachmentView, CopyOutput, ResourceRef};

    #[test]
    fn offscreen_gamma_adjusts_the_upright_image() {
        let (device, queue) = super::super::test_gpu::offscreen_device();
        let [w, h] = LOGICAL;
        let frame = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // Stored bottom-first: the image's top half is the darker one.
        let half = (w * h / 2) as usize;
        let mut pixels = [255, 64, 0, 255].repeat(half);
        pixels.extend([64, 0, 255, 255].repeat(half));
        queue.write_texture(
            frame.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            frame.size(),
        );
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let attachment = AttachmentView::new(ResourceRef::new("two halves"), &frame).unwrap();
        let source = CopyOutput::bottom_first(&device, format)
            .source(&device, &attachment)
            .unwrap();
        let authority = SubmissionAuthority::new(queue.clone());
        let mut gamma = Gamma::new(&device, format, &frame);
        // What a stored 64 becomes: 255 * (64 / 255)^(1 / gamma).
        for (value, shown_64) in [(None, 64), (Some(2.0), 128), (Some(0.5), 16)] {
            if let Some(value) = value {
                gamma.set(&queue, value);
            }
            let image = FinalImage {
                source: &source,
                gamma: value.map(|_| &gamma),
                scanlines: None,
                keep_aspect: true,
            };
            let shown =
                read_final_pass(&device, &queue, &authority, image, [w, h], format).unwrap();
            for (index, pixel) in shown.as_chunks::<4>().0.iter().enumerate() {
                let expected = if index < half {
                    [shown_64, 0, 255, 255]
                } else {
                    [255, shown_64, 0, 255]
                };
                assert_eq!(*pixel, expected, "gamma {value:?} pixel {index}");
            }
        }
    }
}
