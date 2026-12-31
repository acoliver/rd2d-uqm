//! The optional scanlines the graphics flags select, drawn over the final
//! pass's image.
//!
//! The game image is divided into twice its logical height in lines, and
//! every even line, counted from the top, is darkened by 64/255. As in SDL2, a
//! pixel belongs to the line its center is in.
//! Gamma applies after that. Raising a product to a power raises each factor,
//! so darkening the adjusted image by the adjusted shade gives the same result,
//! apart from rounding to 8 bits in between.

const SHADER: &str = r"
override LINES: u32;
struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) down: f32,
    @location(1) @interpolate(flat) rows: u32,
}
// The instance index carries the height of the image in pixels.
@vertex fn vertex(@builtin(vertex_index) i: u32, @builtin(instance_index) rows: u32) -> Vertex {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return Vertex(vec4<f32>(x, y, 0.0, 1.0), (1.0 - y) * 0.5, rows);
}
@fragment fn fragment(in: Vertex) -> @location(0) vec4<f32> {
    // Whole numbers, so that centers and edges falling exactly on a line
    // stay exact.
    let row = u32(in.down * f32(in.rows));
    var dark = ((2u * row + 1u) * LINES / (2u * in.rows)) % 2u == 0u;
    if in.rows < LINES {
        // Lines are thinner than pixels: sampling the center would leave
        // wide dark and bright bands, so look for an even line starting here.
        let top = row * LINES;
        let pair = 2u * in.rows;
        dark = (top + pair - 1u) / pair * pair < top + LINES;
    }
    if !dark {
        discard;
    }
    // The blend multiplies the image by the shade and ignores this color.
    return vec4<f32>(0.0);
}
";

/// What is left of the image on a darkened line.
const SHADE: f32 = 191.0 / 255.0;

/// The scanline draw for one output format.
pub(super) struct Scanlines {
    pipeline: wgpu::RenderPipeline,
}

impl Scanlines {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("uqm rd2d scanlines"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let lines = f64::from(crate::compose::LOGICAL[1] * 2);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("uqm rd2d scanlines"),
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
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::Constant,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("LINES", lines)],
                    ..Default::default()
                },
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline }
    }

    /// Draw over the pass's current viewport, which must be the game image
    /// `rows` pixels high and already raised to `power`.
    pub(super) fn record(&self, pass: &mut wgpu::RenderPass<'_>, rows: u32, power: f32) {
        let shade = f64::from(SHADE.powf(power));
        pass.set_pipeline(&self.pipeline);
        pass.set_blend_constant(wgpu::Color {
            r: shade,
            g: shade,
            b: shade,
            a: 1.0,
        });
        pass.draw(0..3, rows..rows + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::LOGICAL;
    use crate::rd2d::{capture::read_final_pass, gamma::Gamma, gpu::FinalImage};
    use worldrunner_render_gpu::submission::SubmissionAuthority;
    use worldrunner_render_post::{AttachmentView, CopyOutput, ResourceRef};

    #[test]
    fn offscreen_scanlines_darken_even_lines_of_the_game_image() {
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
        queue.write_texture(
            frame.as_image_copy(),
            &vec![255; (w * h * 4) as usize],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            frame.size(),
        );
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let attachment = AttachmentView::new(ResourceRef::new("white frame"), &frame).unwrap();
        let source = CopyOutput::bottom_first(&device, format)
            .source(&device, &attachment)
            .unwrap();
        let authority = SubmissionAuthority::new(queue.clone());
        let scanlines = Scanlines::new(&device, format);
        let mut gamma = Gamma::new(&device, format, &frame);
        // Drawable size, keep aspect, first image row and image rows. 640x502
        // starts the image on an odd row; 481 and 479 rows put pixel edges
        // very close to line edges; 600 and 720 rows put pixel centers on them.
        for (size, keep_aspect, top, rows) in [
            ([640, 480], true, 0, 480),
            ([1280, 960], true, 0, 960),
            ([640, 502], true, 11, 480),
            ([800, 600], true, 0, 600),
            ([960, 720], true, 0, 720),
            ([640, 481], false, 0, 481),
            ([640, 479], false, 0, 479),
            ([400, 300], true, 0, 300),
            ([320, 240], true, 0, 240),
            ([320, 239], false, 0, 239),
        ] {
            // An even line covers the row's center or, when lines are thinner
            // than rows, starts inside the row.
            let darkened = |y: u32| {
                (0..480).step_by(2).any(|line| {
                    if rows >= 480 {
                        (2 * line * rows..2 * (line + 1) * rows).contains(&((2 * y + 1) * 480))
                    } else {
                        (y * 480..(y + 1) * 480).contains(&(line * rows))
                    }
                })
            };
            // Gamma applies to the darkened lines too: 255 * (191 / 255)^(1 / gamma).
            for (overlay, value, dark) in [
                (None, None, 255),
                (Some(&scanlines), None, 191),
                (Some(&scanlines), Some(2.0), 221),
                (Some(&scanlines), Some(0.5), 143),
            ] {
                if let Some(value) = value {
                    gamma.set(&queue, value);
                }
                let shown = read_final_pass(
                    &device,
                    &queue,
                    &authority,
                    FinalImage {
                        source: &source,
                        gamma: value.map(|_| &gamma),
                        scanlines: overlay,
                        keep_aspect,
                    },
                    size,
                    format,
                )
                .unwrap();
                for (y, row) in shown.chunks_exact(size[0] as usize * 4).enumerate() {
                    let expected = match (y as u32).checked_sub(top).filter(|y| *y < rows) {
                        None => 0,
                        Some(y) if darkened(y) => dark,
                        Some(_) => 255,
                    };
                    let pixel = [expected, expected, expected, 255];
                    assert!(
                        row.as_chunks::<4>().0.iter().all(|shown| *shown == pixel),
                        "{size:?} gamma {value:?} row {y}: {:?}, expected {pixel:?}",
                        &row[..4]
                    );
                }
            }
        }
    }
}
