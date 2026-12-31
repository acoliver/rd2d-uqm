//! Reading presented frames back: logical captures and the final pass output.

#[cfg(any(feature = "debug-process", test))]
use worldrunner_render_gpu::submission::SubmissionAuthority;
#[cfg(any(feature = "debug-process", test))]
use worldrunner_render_post::{FrameConfig, Readback};

use super::gpu::Gpu;
#[cfg(any(feature = "debug-process", test))]
use super::gpu::{record_final_pass, FinalImage};
use super::PresentOutcome;

impl Gpu<'static> {
    /// Re-run the last final pass into an offscreen texture of the last
    /// drawable's size and format and read it back as top-first RGBA.
    ///
    /// The frame texture is unchanged since that pass (no present happened
    /// in between), so the pixels are the ones the drawable received.
    #[cfg(feature = "debug-process")]
    pub(super) fn read_output(&mut self) -> Result<(u32, u32, Vec<u8>), String> {
        let [width, height] = self.last_drawable_size;
        if width == 0 || height == 0 {
            return Err("no final pass has been drawn".to_string());
        }
        if self.output_authority.is_none() {
            self.output_authority = Some(SubmissionAuthority::new(self.queue.clone()));
        }
        let authority = self
            .output_authority
            .as_ref()
            .ok_or("the output authority was just made")?;
        let rgba = read_final_pass(
            &self.device,
            &self.queue,
            authority,
            self.final_image()?,
            [width, height],
            self.output_format,
        )?;
        Ok((width, height, rgba))
    }

    pub(super) fn read_capture(&mut self) -> Result<Vec<u8>, String> {
        let texture = self
            .source_texture
            .as_ref()
            .ok_or_else(|| "GPU capture source texture is missing".to_string())?;
        let readback = self
            .capture_readback
            .as_mut()
            .ok_or_else(|| "GPU capture readback is not enabled".to_string())?;
        let authority = self
            .capture_authority
            .as_ref()
            .ok_or_else(|| "GPU capture submission authority is not enabled".to_string())?;
        readback
            .read(&self.device, authority, texture)
            .map_err(|error| error.to_string())
    }
}

pub(super) fn require_visible_proof(
    outcome: PresentOutcome,
    proof_window: bool,
    generation: Option<u64>,
) -> Result<(), String> {
    match (outcome, proof_window, generation) {
        (PresentOutcome::Occluded, true, Some(generation)) => Err(format!(
            "proof window was covered by another window or not visible for generation {generation}"
        )),
        _ => Ok(()),
    }
}

pub(super) fn require_submitted_capture(
    outcome: PresentOutcome,
    generation: u64,
) -> Result<(), String> {
    match outcome {
        PresentOutcome::Submitted => Ok(()),
        PresentOutcome::Skip => Err(format!(
            "GPU capture generation {generation} requested on a skipped surface present"
        )),
        PresentOutcome::Occluded => Err(format!(
            "GPU capture generation {generation} requested on an occluded surface present"
        )),
        PresentOutcome::Reconfigure => Err(format!(
            "GPU capture generation {generation} requested during surface reconfiguration"
        )),
    }
}

/// Run the final pass into a fresh `size` texture of the surface `format`
/// and read it back as top-first RGBA.
#[cfg(any(feature = "debug-process", test))]
pub(super) fn read_final_pass(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    authority: &SubmissionAuthority,
    image: FinalImage<'_>,
    size: [u32; 2],
    format: wgpu::TextureFormat,
) -> Result<Vec<u8>, String> {
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("uqm rd2d output readback"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("uqm rd2d output readback"),
    });
    record_final_pass(&mut encoder, image, &target);
    queue.submit(std::iter::once(encoder.finish()));
    // The staging buffer holds rows padded to the copy alignment.
    let staged_bytes = (u64::from(size[0]) * 4)
        .next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT))
        * u64::from(size[1]);
    let mut readback = Readback::new(device, FrameConfig::new(size, format, 1), staged_bytes)
        .map_err(|error| format!("output readback setup failed: {error}"))?;
    let native = readback
        .read(device, authority, &target)
        .map_err(|error| format!("output readback failed: {error}"))?;
    native_output_to_rgba(&native, format)
}

/// Native surface-format bytes of the final pass as RGBA in the same row
/// order. The surface is opaque, so alpha is exact 255 already; it is kept.
#[cfg(any(feature = "debug-process", test))]
fn native_output_to_rgba(bytes: &[u8], format: wgpu::TextureFormat) -> Result<Vec<u8>, String> {
    if !bytes.len().is_multiple_of(4) {
        return Err(format!(
            "output readback length {} is not whole pixels",
            bytes.len()
        ));
    }
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => Ok(bytes.to_vec()),
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|[b, g, r, a]| [*r, *g, *b, *a])
            .collect()),
        other => Err(format!(
            "output readback format {other:?} is not 8-bit RGBA"
        )),
    }
}

pub(super) fn normalize_bottom_first_rgba(bytes: &[u8], size: [u32; 2]) -> Result<Vec<u8>, String> {
    let row_bytes = usize::try_from(size[0])
        .ok()
        .and_then(|width| width.checked_mul(4))
        .ok_or_else(|| "logical capture row size overflow".to_string())?;
    let expected = row_bytes
        .checked_mul(size[1] as usize)
        .ok_or_else(|| "logical capture size overflow".to_string())?;
    if bytes.len() != expected {
        return Err(format!(
            "logical capture has {} bytes, expected {expected}",
            bytes.len()
        ));
    }
    let mut normalized = Vec::with_capacity(expected);
    for row in (0..size[1] as usize).rev() {
        normalized.extend_from_slice(&bytes[row * row_bytes..(row + 1) * row_bytes]);
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::LOGICAL;
    use crate::rd2d::gpu::{aspect_viewport, GAME_ASPECT};
    use crate::rd2d::gpu_compose::GpuCompose;
    use crate::rd2d::SOURCE_FORMAT;
    use uqm_engine::graphics::canvas::{Canvas, PixelFormat as CanvasFormat};
    use uqm_engine::host::{Layer, PresentFrame};
    use worldrunner_render_post::{AttachmentView, CopyOutput, ResourceRef};

    fn canvas(format: CanvasFormat, width: i32, height: i32, words: &[u32]) -> Canvas {
        let mut canvas = Canvas::new(format, width, height);
        canvas.words_mut().copy_from_slice(words);
        canvas
    }

    #[test]
    fn gpu_capture_normalizes_bottom_first_rows_once() {
        let bottom_first = [
            0x10, 0x11, 0x12, 0xff, 0x20, 0x21, 0x22, 0xff, 0x30, 0x31, 0x32, 0xff, 0x40, 0x41,
            0x42, 0xff,
        ];
        let normalized = normalize_bottom_first_rgba(&bottom_first, [2, 2])
            .expect("valid logical texture bytes");
        assert_eq!(
            normalized,
            [
                0x30, 0x31, 0x32, 0xff, 0x40, 0x41, 0x42, 0xff, 0x10, 0x11, 0x12, 0xff, 0x20, 0x21,
                0x22, 0xff,
            ]
        );
    }

    #[test]
    fn gpu_capture_reads_the_compositor_output() {
        let (device, queue) = super::super::test_gpu::offscreen_device();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen RD2D logical frame"),
            size: wgpu::Extent3d {
                width: LOGICAL[0],
                height: LOGICAL[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SOURCE_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let main = canvas(
            CanvasFormat::Rgbx,
            2,
            2,
            &[0x123456AA, 0x789ABCBB, 0xFEDCBACC, 0x654321DD],
        );
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 255,
            fade: 255,
            layers: vec![Layer::Screen {
                screen: 0,
                canvas: &main,
                alpha: 255,
                rect: None,
            }],
        };
        let mut compose = GpuCompose::new(&device, &texture).expect("compositor");
        compose.stage(&queue, &frame).expect("staged frame");
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        compose
            .record_compute(&device, &queue, &mut encoder, &view)
            .expect("encoded compositor dispatch");
        queue.submit([encoder.finish()]);

        let stride = LOGICAL[0] as usize * 4;
        let size = stride * LOGICAL[1] as usize;
        let mut readback = Readback::new(
            &device,
            FrameConfig::new(LOGICAL, SOURCE_FORMAT, 1),
            size as u64,
        )
        .expect("readback staging");
        let authority = SubmissionAuthority::new(queue);
        let raw = readback
            .read(&device, &authority, &texture)
            .expect("compositor readback");
        assert_eq!(&raw[..4], &[0, 0, 0, 255]);
        assert_eq!(
            &raw[size - stride..size - stride + 4],
            &[0x12, 0x34, 0x56, 255]
        );
        let top_first = normalize_bottom_first_rgba(&raw, LOGICAL).expect("logical RGBA");
        assert_eq!(
            &top_first[..8],
            &[0x12, 0x34, 0x56, 255, 0x78, 0x9A, 0xBC, 255]
        );
        assert_eq!(
            &top_first[stride..stride + 8],
            &[0xFE, 0xDC, 0xBA, 255, 0x65, 0x43, 0x21, 255]
        );
    }

    #[test]
    fn output_bytes_convert_from_bgra_and_reject_partial_pixels() {
        let bgra = [1, 2, 3, 255, 4, 5, 6, 255];
        assert_eq!(
            native_output_to_rgba(&bgra, wgpu::TextureFormat::Bgra8Unorm).unwrap(),
            [3, 2, 1, 255, 6, 5, 4, 255]
        );
        assert_eq!(
            native_output_to_rgba(&bgra, wgpu::TextureFormat::Rgba8Unorm).unwrap(),
            bgra
        );
        assert!(native_output_to_rgba(&bgra[..7], wgpu::TextureFormat::Bgra8Unorm).is_err());
        assert!(native_output_to_rgba(&bgra, wgpu::TextureFormat::Rgba16Float).is_err());
    }

    /// The proof readback runs the presenter's own final pass: a 4:3 frame
    /// fills the height of a wider output at the integer-free scale of a
    /// fullscreen Retina drawable, pillarboxed in exact black, nearest
    /// sampled and upright.
    #[test]
    fn output_readback_is_the_final_pass_at_drawable_size() {
        let (device, queue) = super::super::test_gpu::offscreen_device();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen RD2D logical frame"),
            size: wgpu::Extent3d {
                width: LOGICAL[0],
                height: LOGICAL[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SOURCE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // Logical top-left red, top-right green, bottom-left blue, rest gray;
        // stored bottom-first as the presenter's upload does.
        // Composed frames are always opaque.
        let mut logical = [0x40u8, 0x40, 0x40, 255].repeat((LOGICAL[0] * LOGICAL[1]) as usize);
        let stride = LOGICAL[0] as usize * 4;
        let last_row = (LOGICAL[1] as usize - 1) * stride;
        logical[..4].copy_from_slice(&[255, 0, 0, 255]);
        logical[stride - 4..stride].copy_from_slice(&[0, 255, 0, 255]);
        logical[last_row..last_row + 4].copy_from_slice(&[0, 0, 255, 255]);
        let flipped: Vec<u8> = logical
            .chunks_exact(stride)
            .rev()
            .flatten()
            .copied()
            .collect();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &flipped,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride as u32),
                rows_per_image: Some(LOGICAL[1]),
            },
            wgpu::Extent3d {
                width: LOGICAL[0],
                height: LOGICAL[1],
                depth_or_array_layers: 1,
            },
        );
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let attachment =
            AttachmentView::new(ResourceRef::new("test frame"), &texture).expect("attachment view");
        let source = CopyOutput::bottom_first(&device, format)
            .source(&device, &attachment)
            .expect("copy binding");
        let authority = SubmissionAuthority::new(queue.clone());
        let size = [3600, 2156];
        let rgba = read_final_pass(
            &device,
            &queue,
            &authority,
            FinalImage {
                source: &source,
                gamma: None,
                scanlines: None,
                keep_aspect: true,
            },
            size,
            format,
        )
        .expect("output readback");
        assert_eq!(rgba.len(), 3600 * 2156 * 4);
        let (vx, vy, vw, vh) = aspect_viewport((size[0], size[1]), GAME_ASPECT);
        assert_eq!((vx, vy, vw, vh), (363, 0, 2875, 2156));
        let at = |x: u32, y: u32| {
            let i = ((y * size[0] + x) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };
        for (x, y) in [
            (0, 0),
            (vx - 1, 1000),
            (vx + vw, 1000),
            (size[0] - 1, size[1] - 1),
        ] {
            assert_eq!(at(x, y), [0, 0, 0, 255], "bar at ({x},{y})");
        }
        assert_eq!(at(vx, 0), [255, 0, 0, 255]);
        assert_eq!(at(vx + vw - 1, 0), [0, 255, 0, 255]);
        assert_eq!(at(vx, vh - 1), [0, 0, 255, 255]);
        assert_eq!(at(vx + vw / 2, vh / 2), [0x40, 0x40, 0x40, 255]);
        // Every output pixel inside the viewport is one logical pixel.
        let logical_at = |x: u32, y: u32| {
            let i = ((y * LOGICAL[0] + x) * 4) as usize;
            [logical[i], logical[i + 1], logical[i + 2], 255]
        };
        for y in 0..vh {
            for x in 0..vw {
                let lx = (u64::from(x) * u64::from(LOGICAL[0]) / u64::from(vw)) as u32;
                let ly = (u64::from(y) * u64::from(LOGICAL[1]) / u64::from(vh)) as u32;
                let expected = logical_at(lx, ly);
                // Nearest sampling at a fractional scale may land on either
                // neighbour at a texel edge; the frame here is uniform away
                // from the three marked corners, so only those can differ.
                if lx > 1 && ly > 1 && lx + 2 < LOGICAL[0] && ly + 2 < LOGICAL[1] {
                    assert_eq!(at(vx + x, vy + y), expected, "pixel ({x},{y})");
                }
            }
        }
    }

    #[test]
    fn covered_proof_generation_is_refused_but_skip_and_normal_window_are_not() {
        let error = require_visible_proof(PresentOutcome::Occluded, true, Some(42))
            .expect_err("covered proof window must fail");
        assert!(error.contains("covered by another window or not visible"));
        assert!(error.contains("generation 42"));
        assert_eq!(
            require_visible_proof(PresentOutcome::Skip, true, Some(42)),
            Ok(())
        );
        assert_eq!(
            require_visible_proof(PresentOutcome::Occluded, false, Some(42)),
            Ok(())
        );
        assert_eq!(
            require_visible_proof(PresentOutcome::Occluded, true, None),
            Ok(())
        );
    }

    #[test]
    fn gpu_capture_refuses_skip_and_reconfigure_requests_including_generation_zero() {
        for outcome in [
            PresentOutcome::Skip,
            PresentOutcome::Occluded,
            PresentOutcome::Reconfigure,
        ] {
            let error = require_submitted_capture(outcome, 0)
                .expect_err("capture must not use stale texture data");
            assert!(error.contains("generation 0"));
        }
        assert_eq!(
            require_submitted_capture(PresentOutcome::Submitted, 0),
            Ok(())
        );
    }
}
