//! The presenter's GPU state: the device, the surface presenter and the frame
//! texture, and the passes that draw a frame into an acquired drawable.

use uqm_engine::host::{PresentFrame, TailSpriteBatch};
use uqm_engine::logging::diagnostic;
use worldrunner_render_gpu::submission::SubmissionAuthority;
use worldrunner_render_gpu::surface::Presenter;
use worldrunner_render_post::{CopyOutput, CopySource, Readback};

use super::gamma::Gamma;
use super::gpu_compose::GpuCompose;
use super::gpu_sprites::GpuSprites;
use super::scanlines::Scanlines;
use super::upscale::Upscaler;
use super::{open, WinitWindow};
use crate::compose::LOGICAL;

/// The game image's aspect ratio: width over height of the composed frame.
pub(super) const GAME_ASPECT: f64 = LOGICAL[0] as f64 / LOGICAL[1] as f64;

/// The steps of a present, in order, for the timing diagnostics.
pub(super) enum PresentStage {
    Configure,
    Compose,
    Upload,
    Acquire,
    Encode,
    Submit,
    Present,
}

/// The engine device, queue, surface presenter and frame texture binding.
pub(super) struct Gpu<'window> {
    _instance: wgpu::Instance,
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) presenter: Presenter<'window>,
    /// The final pass's nearest copy, kept to bind upscaled frames.
    pub(super) copy: CopyOutput,
    pub(super) source: Option<CopySource>,
    pub(super) source_texture: Option<wgpu::Texture>,
    /// The xBR upscale the graphics flags select; the final pass samples
    /// its output instead of the logical frame.
    pub(super) upscale: Option<Upscaler>,
    /// Draws the game image instead of the plain copy when gamma is not 1.
    gamma: Option<Gamma>,
    /// Drawn over the game image when the graphics flags select scanlines.
    pub(super) scanlines: Option<Scanlines>,
    /// Bars around the game image, rather than stretching it to the window.
    pub(super) keep_aspect: bool,
    pub(super) gpu_compose: Option<GpuCompose>,
    pub(super) capture_readback: Option<Readback>,
    pub(super) capture_authority: Option<SubmissionAuthority>,
    /// The surface format every final pass writes.
    pub(super) output_format: wgpu::TextureFormat,
    /// The physical size of the drawable the last final pass wrote.
    #[cfg(feature = "debug-process")]
    pub(super) last_drawable_size: [u32; 2],
    /// Submission authority for proof readbacks of the final pass, made on
    /// first use.
    #[cfg(feature = "debug-process")]
    pub(super) output_authority: Option<SubmissionAuthority>,
}

impl Gpu<'static> {
    /// Create the instance, the platform's native surface, the device, the
    /// presenter and the checked copy binding of a persistent frame texture,
    /// from the event loop's owned display handle and the winit window.
    pub(super) fn open(
        display_handle: winit::event_loop::OwnedDisplayHandle,
        window: std::sync::Arc<WinitWindow>,
        gpu_capture_enabled: bool,
    ) -> Result<Gpu<'static>, String> {
        let mut descriptor =
            wgpu::InstanceDescriptor::new_with_display_handle(Box::new(display_handle));
        descriptor.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(descriptor);
        let size = {
            let s = window.inner_size();
            [s.width.max(1), s.height.max(1)]
        };
        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("surface creation failed: {e}"))?;
        Self::open_with_surface(instance, surface, size, gpu_capture_enabled)
    }

    /// The shared tail of the platform `open`s: adapter, device, presenter,
    /// frame texture and the checked copy binding. The caller built the
    /// instance and the platform surface; the adapter is matched to that
    /// surface, so on Linux only Vulkan adapters are candidates.
    fn open_with_surface(
        instance: wgpu::Instance,
        surface: wgpu::Surface<'static>,
        size: [u32; 2],
        gpu_capture_enabled: bool,
    ) -> Result<Gpu<'static>, String> {
        let (adapter, device, queue) = open::request_adapter_and_device(&instance, &surface)?;
        let (presenter, format) = open::create_presenter(surface, &adapter, &device, size)?;
        open::report_init(&adapter, format);
        // Exact opt-in check, resolved once before the frame texture exists.
        let gpu_compose_enabled = open::gpu_compose_enabled();
        let (copy, source, texture) = open::create_frame_texture(
            &device,
            format,
            open::frame_texture_usage(gpu_compose_enabled, gpu_capture_enabled),
        )?;
        let gpu_compose = open::build_compositor(&device, &texture, gpu_compose_enabled)?;
        let (capture_readback, capture_authority) =
            open::build_capture(&device, &queue, gpu_capture_enabled)?;
        Ok(Self {
            _instance: instance,
            device,
            queue,
            presenter,
            copy,
            source: Some(source),
            source_texture: Some(texture),
            upscale: None,
            gamma: None,
            scanlines: None,
            keep_aspect: true,
            gpu_compose,
            capture_readback,
            capture_authority,
            output_format: format,
            #[cfg(feature = "debug-process")]
            last_drawable_size: [0, 0],
            #[cfg(feature = "debug-process")]
            output_authority: None,
        })
    }

    /// The copy binding the final pass samples: the upscaled frame when an
    /// upscale is selected, the logical frame otherwise.
    pub(super) fn source(&self) -> Result<&CopySource, String> {
        if let Some(upscale) = &self.upscale {
            return Ok(upscale.source());
        }
        self.source
            .as_ref()
            .ok_or_else(|| "RD2D frame binding is missing".to_string())
    }

    /// Select the xBR factor, or none; rebinding only when it changes.
    pub(super) fn set_upscale(&mut self, factor: Option<u32>) -> Result<(), String> {
        if self.upscale.as_ref().map(Upscaler::factor) == factor {
            return Ok(());
        }
        self.upscale = match factor {
            Some(factor) => {
                let texture = self
                    .source_texture
                    .as_ref()
                    .ok_or("the frame texture outlives every present")?;
                let upscaler =
                    Upscaler::new(&self.device, &self.queue, &self.copy, texture, factor)?;
                eprintln!("RD2D_UPSCALE: xBR {factor}x");
                Some(upscaler)
            }
            None => None,
        };
        let image = self.image_texture()?.clone();
        if let Some(gamma) = &mut self.gamma {
            gamma.set_image(&self.device, &image);
        }
        Ok(())
    }

    /// The texture the final pass shows: the upscaled frame when an upscale
    /// is selected, the logical frame otherwise.
    fn image_texture(&self) -> Result<&wgpu::Texture, String> {
        if let Some(upscale) = &self.upscale {
            return Ok(upscale.texture());
        }
        self.source_texture
            .as_ref()
            .ok_or_else(|| "the frame texture outlives every present".to_string())
    }

    /// Apply `gamma`, a positive finite value, from the next present on.
    pub(super) fn set_gamma(&mut self, gamma: f32) -> Result<(), String> {
        if gamma == 1.0 {
            self.gamma = None;
            return Ok(());
        }
        let image = self.image_texture()?.clone();
        self.gamma
            .get_or_insert_with(|| Gamma::new(&self.device, self.output_format, &image))
            .set(&self.queue, gamma);
        Ok(())
    }

    /// Everything the final pass draws, as currently selected.
    pub(super) fn final_image(&self) -> Result<FinalImage<'_>, String> {
        Ok(FinalImage {
            source: self.source()?,
            gamma: self.gamma.as_ref(),
            scanlines: self.scanlines.as_ref(),
            keep_aspect: self.keep_aspect,
        })
    }

    /// Turn the scanlines on or off, building their pipeline when needed.
    pub(super) fn set_scanlines(&mut self, on: bool) {
        if !on {
            self.scanlines = None;
        } else if self.scanlines.is_none() {
            self.scanlines = Some(Scanlines::new(&self.device, self.output_format));
        }
    }

    /// Upload one composed logical frame, flipping it bottom-first for the
    /// copy shader's row mapping.
    pub(super) fn upload(&self, logical: &[u8]) -> Result<(), String> {
        let texture = self
            .source_texture
            .as_ref()
            .ok_or("the frame texture outlives every present")?;
        let stride = LOGICAL[0] as usize * 4;
        let mut flipped = Vec::with_capacity(logical.len());
        for row in (0..LOGICAL[1] as usize).rev() {
            flipped.extend_from_slice(&logical[row * stride..(row + 1) * stride]);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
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
        Ok(())
    }

    /// One checked nearest-copy draw of the frame texture into the acquired
    /// surface frame, then present it. (Now takes &mut self)
    ///
    /// `tail` carries the host's sprite batch for a tail-first present. When
    /// given, the stamps are encoded directly into this encoder and the
    /// sprite destination is composed onto the frame texture in the same
    /// submission; no separate submit, readback or finished CPU upload
    /// happens. The return value reports whether a direct tail was submitted.
    pub(super) fn draw(
        &mut self,
        drawable: wgpu::SurfaceTexture,
        tail: Option<(&TailSpriteBatch, &mut GpuSprites, &PresentFrame<'_>)>,
        mut mark: impl FnMut(PresentStage),
    ) -> Result<bool, String> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("uqm rd2d present"),
            });
        let mut tail_submitted = false;
        // When GPU compose is enabled, record the compute pass before render.
        if let Some(ref mut compositor) = self.gpu_compose {
            let view = self
                .source_texture
                .as_ref()
                .ok_or("frame texture missing")?
                .create_view(&Default::default());
            match tail {
                Some((batch, sprites, frame)) => {
                    match sprites.encode_stamps(
                        &self.device,
                        &mut encoder,
                        &batch.base,
                        &batch.stamps,
                    ) {
                        Ok(pixels) => {
                            compositor.record_sprite_compute(
                                &self.device,
                                &mut encoder,
                                &view,
                                &pixels,
                            )?;
                            tail_submitted = true;
                        }
                        Err(error) => {
                            diagnostic(&format!(
                                "RD2D_GPU_SPRITES: tail rejected; disabling opt-in: {error}"
                            ));
                            sprites.disable();
                            compositor.stage(&self.queue, frame)?;
                            compositor.record_compute(
                                &self.device,
                                &self.queue,
                                &mut encoder,
                                &view,
                            )?;
                        }
                    }
                }
                None => {
                    compositor.record_compute(&self.device, &self.queue, &mut encoder, &view)?;
                }
            }
        }
        if let Some(upscale) = &self.upscale {
            upscale.record(&mut encoder)?;
        }
        record_final_pass(&mut encoder, self.final_image()?, &drawable.texture);
        #[cfg(feature = "debug-process")]
        {
            let size = drawable.texture.size();
            self.last_drawable_size = [size.width, size.height];
        }
        let commands = encoder.finish();
        mark(PresentStage::Encode);
        self.queue.submit(std::iter::once(commands));
        mark(PresentStage::Submit);
        self.queue.present(drawable);
        mark(PresentStage::Present);
        Ok(tail_submitted)
    }
}

/// The destination viewport rectangle inside the acquired drawable that
/// preserves the game's aspect ratio: the game image fills one dimension and
/// is letterboxed or pillarboxed in the other, nearest-sampled by the copy
/// draw. Returns `(x, y, width, height)` in physical pixels of the drawable.
///
/// The drawable's coordinate origin is bottom-left (wgpu convention); the
/// game frame is centered inside it.
pub(crate) fn aspect_viewport(drawable: (u32, u32), game_aspect: f64) -> (u32, u32, u32, u32) {
    let (dw, dh) = (drawable.0.max(1) as f64, drawable.1.max(1) as f64);
    let drawable_aspect = dw / dh;
    let (vw, vh) = if drawable_aspect > game_aspect {
        // Drawable is wider than the game: pillarbox (bars left and right).
        let vh = dh;
        let vw = vh * game_aspect;
        (vw, vh)
    } else {
        // Drawable is taller than the game: letterbox (bars top and bottom).
        let vw = dw;
        let vh = vw / game_aspect;
        (vw, vh)
    };
    let vx = ((dw - vw) / 2.0).round() as u32;
    let vy = ((dh - vh) / 2.0).round() as u32;
    (vx, vy, vw.round() as u32, vh.round() as u32)
}

/// Where the game image goes in the drawable: centered in its own shape, or
/// over all of it.
pub(super) fn game_viewport(drawable: (u32, u32), keep_aspect: bool) -> (u32, u32, u32, u32) {
    if keep_aspect {
        aspect_viewport(drawable, GAME_ASPECT)
    } else {
        (0, 0, drawable.0, drawable.1)
    }
}

/// What the final pass draws into the game's viewport.
#[derive(Clone, Copy)]
pub(super) struct FinalImage<'a> {
    pub(super) source: &'a CopySource,
    /// Replaces the plain copy of `source` when set.
    pub(super) gamma: Option<&'a Gamma>,
    pub(super) scanlines: Option<&'a Scanlines>,
    pub(super) keep_aspect: bool,
}

/// Record the final pass into `target`: clear to black, then the
/// nearest copy of the frame texture into the game viewport, with gamma and
/// scanlines if selected. The drawable and the proof readback both go through here, so the
/// readback is the same pass.
pub(super) fn record_final_pass(
    encoder: &mut wgpu::CommandEncoder,
    image: FinalImage<'_>,
    target: &wgpu::Texture,
) {
    let size = target.size();
    let (vx, vy, vw, vh) = game_viewport((size.width, size.height), image.keep_aspect);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("uqm rd2d copy"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_viewport(vx as f32, vy as f32, vw as f32, vh as f32, 0.0, 1.0);
    // The scissor must name the viewport itself, not the origin
    // corner: a rect at (0, 0) clips away the whole offset viewport.
    pass.set_scissor_rect(vx, vy, vw, vh);
    match image.gamma {
        Some(gamma) => gamma.record(&mut pass),
        None => image.source.record(&mut pass),
    }
    if let Some(scanlines) = image.scanlines {
        scanlines.record(&mut pass, vh, image.gamma.map_or(1.0, Gamma::power));
    }
}
