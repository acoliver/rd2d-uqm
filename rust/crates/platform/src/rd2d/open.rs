//! The GPU startup steps of `Gpu::open_with_surface`, split out of
//! `mod.rs`: adapter and device, presenter, frame texture, compositor and
//! capture readback. The helpers run in the order the caller names them;
//! error texts, printed lines, usage flags and policy values are unchanged.

use uqm_engine::logging::diagnostic;
use worldrunner_render_gpu::submission::SubmissionAuthority;
use worldrunner_render_gpu::surface::{Presenter, SurfacePolicy};
use worldrunner_render_post::{
    AttachmentView, CopyOutput, CopySource, FrameConfig, Readback, ResourceRef,
};

use super::gpu_compose::GpuCompose;
use super::{presenter_limits, SOURCE_FORMAT};
use crate::compose::LOGICAL;

/// Request the adapter matched to `surface` and a device with the
/// presenter's limits. Reports the selected adapter.
pub(super) fn request_adapter_and_device(
    instance: &wgpu::Instance,
    surface: &wgpu::Surface<'_>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: Some(surface),
        apply_limit_buckets: false,
    }))
    .map_err(|e| format!("no wgpu adapter compatible with the window: {e}"))?;
    let info = adapter.get_info();
    // Report the real adapter selected for RD2D at startup.
    eprintln!(
        "RD2D_ADAPTER: {} backend={:?} driver={:?}",
        info.name, info.backend, info.driver
    );
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("uqm rd2d"),
        required_features: wgpu::Features::empty(),
        required_limits: presenter_limits(adapter.limits()),
        ..Default::default()
    }))
    .map_err(|e| format!("device request failed: {e}"))?;
    Ok((adapter, device, queue))
}

/// Choose the `Bgra8Unorm` surface format and create the presenter over
/// `surface`. Returns the presenter and the chosen format.
pub(super) fn create_presenter(
    surface: wgpu::Surface<'static>,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    size: [u32; 2],
) -> Result<(Presenter<'static>, wgpu::TextureFormat), String> {
    let format = surface
        .get_capabilities(adapter)
        .formats
        .into_iter()
        .find(|format| *format == wgpu::TextureFormat::Bgra8Unorm)
        .ok_or_else(|| "surface has no Bgra8Unorm format".to_string())?;
    let presenter = Presenter::new(
        surface,
        adapter,
        device,
        SurfacePolicy {
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            size: [size[0].max(1), size[1].max(1)],
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
        },
    )
    .map_err(|e| format!("surface configuration failed: {e}"))?;
    Ok((presenter, format))
}

/// Report the adapter and surface format once the presenter exists.
pub(super) fn report_init(adapter: &wgpu::Adapter, format: wgpu::TextureFormat) {
    let info = adapter.get_info();
    diagnostic(&format!(
        "RD2D_INIT: adapter={} backend={:?} driver={:?} surface_format={format:?}",
        info.name, info.backend, info.driver
    ));
}

/// Read the GPU compose opt-in once: only `"1"` enables it.
pub(super) fn gpu_compose_enabled() -> bool {
    std::env::var("UQM_RD2D_GPU_COMPOSE").as_deref() == Ok("1")
}

/// The persistent logical frame texture: written by the game thread,
/// sampled by the checked copy draw. Rows are stored bottom-first so
/// the engine's `CopyOutput::bottom_first` maps them upright. When GPU
/// compose is enabled the shader also writes it, so the descriptor
/// declares STORAGE_BINDING up front.
pub(super) fn frame_texture_usage(gpu_compose: bool, gpu_capture: bool) -> wgpu::TextureUsages {
    let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    if gpu_compose {
        usage |= wgpu::TextureUsages::STORAGE_BINDING;
    }
    if gpu_capture {
        usage |= wgpu::TextureUsages::COPY_SRC;
    }
    usage
}

/// Create the logical frame texture, its attachment view, and the checked
/// copy output and source binding. Returns the copy output, the source
/// binding and the texture.
pub(super) fn create_frame_texture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> Result<(CopyOutput, CopySource, wgpu::Texture), String> {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("uqm rd2d frame"),
        size: wgpu::Extent3d {
            width: LOGICAL[0],
            height: LOGICAL[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SOURCE_FORMAT,
        usage,
        view_formats: &[],
    });
    // The frame texture's contents are written by every present, so the
    // copy declares a prepared (in-frame written) source through a plain
    // attachment view.
    let attachment = AttachmentView::new(ResourceRef::new("uqm rd2d frame"), &texture)
        .map_err(|e| format!("frame attachment view failed: {e}"))?;
    let copy = CopyOutput::bottom_first(device, format);
    let source = copy
        .source(device, &attachment)
        .map_err(|e| format!("frame copy binding failed: {e}"))?;
    Ok((copy, source, texture))
}

/// Build the optional GPU compose pipeline once the texture exists.
pub(super) fn build_compositor(
    device: &wgpu::Device,
    texture: &wgpu::Texture,
    enabled: bool,
) -> Result<Option<GpuCompose>, String> {
    if enabled {
        let compose = GpuCompose::new(device, texture)?;
        eprintln!("RD2D_GPU_COMPOSE: enabled");
        Ok(Some(compose))
    } else {
        Ok(None)
    }
}

/// Build the optional capture readback and its submission authority.
pub(super) fn build_capture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    enabled: bool,
) -> Result<(Option<Readback>, Option<SubmissionAuthority>), String> {
    if enabled {
        eprintln!("RD2D_GPU_CAPTURE: enabled provenance=logical-texture format=Rgba8Unorm");
        Ok((
            Some(
                Readback::new(
                    device,
                    FrameConfig::new(LOGICAL, SOURCE_FORMAT, 1),
                    u64::from(LOGICAL[0]) * u64::from(LOGICAL[1]) * 4,
                )
                .map_err(|error| format!("GPU capture readback setup failed: {error}"))?,
            ),
            Some(SubmissionAuthority::new(queue.clone())),
        ))
    } else {
        Ok((None, None))
    }
}
