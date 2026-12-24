//! The presenter's pixel-art upscale.
//!
//! When the graphics flags select a scaler, Real Disunity's xBR service
//! (`XbrUpscale`) scales the composed logical frame into a texture `factor`
//! times larger, and the final nearest copy draws that texture instead of the
//! logical frame. The logical frame itself is untouched, so parity captures
//! and GPU capture still see the 320x240 composition.

use crate::compose::LOGICAL;
use worldrunner_render_post::{
    AttachmentView, CopyOutput, CopySource, ResourceRef, XbrFrame, XbrUpscale, XBR_UNIFORM_BYTES,
};

/// `TFB_GFXFLAGS_SCALE_*` bits as `--scaler` and the setup menu set them
/// (`rust/src/mainloop/options.rs`). The names are the saved-config
/// keywords; every one of them now selects xBR at the given factor.
const GFXFLAGS_SCALE_HQ: i32 = 1 << 7;
const GFXFLAGS_SCALE_XBRZ3: i32 = 1 << 8;
const GFXFLAGS_SCALE_XBRZ4: i32 = 1 << 9;

/// The xBR factor `flags` select; `None` presents the logical frame directly.
/// The largest selected factor wins.
pub(super) fn xbr_factor(flags: i32) -> Option<u32> {
    [
        (GFXFLAGS_SCALE_XBRZ4, 4),
        (GFXFLAGS_SCALE_XBRZ3, 3),
        (GFXFLAGS_SCALE_HQ, 2),
    ]
    .into_iter()
    .find(|(bit, _)| flags & bit != 0)
    .map(|(_, factor)| factor)
}

/// One bound upscale: the service, its destination texture and the copy
/// binding the final pass samples.
pub(super) struct Upscaler {
    service: XbrUpscale,
    frame: XbrFrame,
    bind_group: wgpu::BindGroup,
    source: CopySource,
    _uniform: wgpu::Buffer,
    _target: wgpu::Texture,
}

impl Upscaler {
    /// Bind `factor` upscaling of the bottom-first logical `frame_texture`.
    pub(super) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        copy: &CopyOutput,
        frame_texture: &wgpu::Texture,
        factor: u32,
    ) -> Result<Self, String> {
        let frame = XbrFrame {
            extent: LOGICAL,
            factor,
            bottom_first: true,
        };
        XbrUpscale::dispatch(&frame).map_err(|error| format!("xBR {factor}x: {error}"))?;
        let [width, height] = frame.output_extent();
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("uqm rd2d upscaled frame"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uqm rd2d upscale params"),
            size: XBR_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform, 0, &XbrUpscale::uniform_bytes(&frame));
        let service = XbrUpscale::new(device);
        let bind_group = service
            .bind_group(
                device,
                &frame_texture.create_view(&Default::default()),
                &uniform,
                &target.create_view(&Default::default()),
            )
            .map_err(|error| format!("xBR binding failed: {error}"))?;
        let attachment = AttachmentView::new(ResourceRef::new("uqm rd2d upscaled frame"), &target)
            .map_err(|error| format!("upscaled frame view failed: {error}"))?;
        let source = copy
            .source(device, &attachment)
            .map_err(|error| format!("upscaled frame copy binding failed: {error}"))?;
        Ok(Self {
            service,
            frame,
            bind_group,
            source,
            _uniform: uniform,
            _target: target,
        })
    }

    pub(super) fn factor(&self) -> u32 {
        self.frame.factor
    }

    /// Record the upscale of the current logical frame.
    pub(super) fn record(&self, encoder: &mut wgpu::CommandEncoder) -> Result<(), String> {
        self.service
            .record(encoder, &self.bind_group, &self.frame)
            .map_err(|error| format!("xBR dispatch failed: {error}"))
    }

    /// The copy binding of the upscaled frame.
    pub(super) fn source(&self) -> &CopySource {
        &self.source
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldrunner_render_gpu::submission::SubmissionAuthority;
    use worldrunner_render_post::xbr_scale;

    #[test]
    fn scaler_flags_select_xbr_factors() {
        assert_eq!(xbr_factor(0), None);
        assert_eq!(xbr_factor(1 << 3), None);
        assert_eq!(xbr_factor(GFXFLAGS_SCALE_HQ), Some(2));
        assert_eq!(xbr_factor(GFXFLAGS_SCALE_XBRZ3), Some(3));
        assert_eq!(xbr_factor(GFXFLAGS_SCALE_XBRZ4 | 1), Some(4));
        assert_eq!(
            xbr_factor(GFXFLAGS_SCALE_HQ | GFXFLAGS_SCALE_XBRZ3 | GFXFLAGS_SCALE_XBRZ4),
            Some(4)
        );
    }

    /// Opaque pixel art with diagonals, so xBR blends and nearest would not.
    fn pixel_art() -> Vec<u8> {
        let [w, h] = LOGICAL.map(|side| side as usize);
        let palette = [
            [12u8, 20, 60, 255],
            [230, 200, 40, 255],
            [200, 40, 30, 255],
            [40, 160, 90, 255],
        ];
        (0..h)
            .flat_map(|y| {
                (0..w).map(move |x| {
                    let index = if (x + y) % 17 < 3 {
                        1
                    } else if (2 * x + y) % 23 < 4 {
                        2
                    } else if (x / 9 + y / 7) % 5 == 0 {
                        3
                    } else {
                        0
                    };
                    palette[index]
                })
            })
            .flatten()
            .collect()
    }

    /// The presenter path (bottom-first logical frame, `Upscaler`, the
    /// final nearest pass) shows exactly RD's CPU `xbr_scale` of the frame
    /// when the drawable is the upscaled size.
    #[test]
    fn presenter_shows_the_xbr_upscale_of_the_logical_frame() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("offscreen Metal adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .expect("offscreen Metal device");
        let [w, h] = LOGICAL;
        let rgba = pixel_art();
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
        let bottom_first: Vec<u8> = rgba
            .chunks_exact(w as usize * 4)
            .rev()
            .flatten()
            .copied()
            .collect();
        queue.write_texture(
            frame.as_image_copy(),
            &bottom_first,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            frame.size(),
        );
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let copy = CopyOutput::bottom_first(&device, format);
        let authority = SubmissionAuthority::new(queue.clone());
        for factor in [2, 3] {
            let upscaler = Upscaler::new(&device, &queue, &copy, &frame, factor).unwrap();
            let mut encoder = device.create_command_encoder(&Default::default());
            upscaler.record(&mut encoder).unwrap();
            queue.submit([encoder.finish()]);
            let size = [w * factor, h * factor];
            let shown = super::super::capture::read_final_pass(
                &device,
                &queue,
                &authority,
                upscaler.source(),
                size,
                format,
            )
            .unwrap();
            let expected = xbr_scale(&rgba, w as usize, h as usize, factor);
            let first = expected
                .as_chunks::<4>()
                .0
                .iter()
                .zip(shown.as_chunks::<4>().0)
                .position(|(a, b)| a != b);
            assert!(first.is_none(), "{factor}x first difference at {first:?}");
            let nearest_differs = (0..(h * factor) as usize).any(|y| {
                (0..(w * factor) as usize).any(|x| {
                    let source = ((y / factor as usize) * w as usize + x / factor as usize) * 4;
                    let out = (y * (w * factor) as usize + x) * 4;
                    expected[out..out + 3] != rgba[source..source + 3]
                })
            });
            assert!(nearest_differs, "{factor}x should differ from nearest");
        }
    }
}
