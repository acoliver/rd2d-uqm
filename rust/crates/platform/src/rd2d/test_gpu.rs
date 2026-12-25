//! The offscreen GPU device shared by the pixel tests.

/// Opens a device on the backends the game itself uses, so the pixel tests
/// cover Metal on macOS and Vulkan on Linux.
pub(super) fn offscreen_device() -> (wgpu::Device, wgpu::Queue) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("offscreen test adapter");
    #[cfg(target_os = "macos")]
    assert_eq!(adapter.get_info().backend, wgpu::Backend::Metal);
    pollster::block_on(adapter.request_device(&Default::default())).expect("offscreen test device")
}
