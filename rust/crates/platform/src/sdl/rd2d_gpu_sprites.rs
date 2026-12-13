//! Synchronous RD2D sprite qualification using the vendor ByteSprites compute pass.
//!
//! This path reads every completed batch back into the CPU Canvas before the
//! DCQ drain continues. It qualifies byte parity and ordering; it is not a
//! performance solution.

use std::sync::mpsc;

use uqm_engine::graphics::canvas::{Canvas, PixelFormat};
use uqm_engine::host::SpriteStamp;
use wgpu::util::DeviceExt;
use worldrunner_render_post::{ByteSprite, ByteSpriteFrame, ByteSpriteKind, ByteSprites};

pub(super) struct GpuSprites {
    rasterizer: ByteSprites,
    enabled: bool,
    logged_first_batch: bool,
}

impl GpuSprites {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        Self {
            rasterizer: ByteSprites::new(device),
            enabled: true,
            logged_first_batch: false,
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn disable(&mut self) {
        self.enabled = false;
    }

    pub(super) fn logged_first_batch(&self) -> bool {
        self.logged_first_batch
    }

    pub(super) fn mark_first_batch_logged(&mut self) {
        self.logged_first_batch = true;
    }

    /// Encodes stamps over `base` into the returned GPU destination buffer.
    /// Does not submit the encoder or read back the result.
    pub(super) fn encode_stamps(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        base: &Canvas,
        stamps: &[SpriteStamp],
    ) -> Result<wgpu::Buffer, String> {
        if base.format() != PixelFormat::Rgbx {
            return Err(format!(
                "destination format is {:?}, expected RGBx",
                base.format()
            ));
        }
        let width = u32::try_from(base.width()).map_err(|_| "negative destination width")?;
        let height = u32::try_from(base.height()).map_err(|_| "negative destination height")?;
        let destination_bytes = words_as_bytes(base.words());
        let destination = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("uqm rd2d sprite destination"),
            contents: &destination_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });

        let mut source_words = Vec::new();
        let mut sprites = Vec::with_capacity(stamps.len());
        let clip = base.clip_rect();
        let clip_right = i64::from(clip.x) + i64::from(clip.w);
        let clip_bottom = i64::from(clip.y) + i64::from(clip.h);
        let clip = [
            clip.x,
            clip.y,
            i32::try_from(clip_right).unwrap_or(if clip_right < 0 { i32::MIN } else { i32::MAX }),
            i32::try_from(clip_bottom).unwrap_or(if clip_bottom < 0 { i32::MIN } else { i32::MAX }),
        ];

        for stamp in stamps {
            let source = &stamp.source;
            let source_width =
                u32::try_from(source.width()).map_err(|_| "negative sprite source width")?;
            let source_height =
                u32::try_from(source.height()).map_err(|_| "negative sprite source height")?;
            let source_offset = u32::try_from(source_words.len())
                .map_err(|_| "sprite source buffer exceeds u32 word offsets")?;
            let kind = match source.format() {
                PixelFormat::Rgbx => {
                    source_words.extend_from_slice(source.words());
                    match source.color_key() {
                        Some(key) => ByteSpriteKind::KeyedRgbx { key },
                        None => ByteSpriteKind::OpaqueRgbx,
                    }
                }
                PixelFormat::Indexed => {
                    source_words.extend(source.indexes().iter().map(|&index| u32::from(index)));
                    let palette_offset = u32::try_from(source_words.len())
                        .map_err(|_| "sprite palette offset exceeds u32 word offsets")?;
                    for color in source.palette().expect("indexed canvases have a palette") {
                        source_words.push(
                            (u32::from(color.r) << 24)
                                | (u32::from(color.g) << 16)
                                | (u32::from(color.b) << 8),
                        );
                    }
                    ByteSpriteKind::Indexed {
                        palette_offset,
                        key: source.color_key().and_then(|key| u8::try_from(key).ok()),
                    }
                }
                PixelFormat::Rgba => {
                    return Err("RGBA sprite is outside the replacement-stamp contract".into())
                }
            };
            sprites.push(ByteSprite {
                source_offset,
                source_stride: source_width,
                source_extent: [source_width, source_height],
                origin: stamp.origin,
                clip,
                kind,
            });
        }

        let source_bytes = words_as_bytes(&source_words);
        if source_bytes.is_empty() {
            return Err("sprite batch has no source words".into());
        }
        let source_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("uqm rd2d sprite sources and palette snapshots"),
            contents: &source_bytes,
            usage: wgpu::BufferUsages::STORAGE,
        });
        self.rasterizer
            .encode(
                encoder,
                ByteSpriteFrame {
                    stamps: &sprites,
                    source: &source_buffer,
                    destination: &destination,
                    extent: [width, height],
                },
            )
            .map_err(|error| format!("ByteSprites rejected sprite batch: {error}"))?;
        Ok(destination)
    }

    pub(super) fn rasterize(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        stamps: &[SpriteStamp],
        target: &mut Canvas,
    ) -> Result<(), String> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("uqm rd2d synchronous sprite qualification"),
        });
        let destination = self.encode_stamps(device, &mut encoder, target, stamps)?;
        let readback_size = std::mem::size_of_val(target.words());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uqm rd2d sprite CPU canvas readback"),
            size: readback_size as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&destination, 0, &readback, 0, readback_size as u64);
        queue.submit([encoder.finish()]);

        let (send, receive) = mpsc::channel();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = send.send(result.map_err(|error| error.to_string()));
            });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("sprite GPU poll failed: {error}"))?;
        receive
            .recv()
            .map_err(|error| format!("sprite readback callback failed: {error}"))??;
        let mapped = readback
            .slice(..)
            .get_mapped_range()
            .map_err(|error| format!("sprite readback mapping failed: {error}"))?;
        if mapped.len() != readback_size {
            return Err(format!(
                "sprite readback returned {} bytes, expected {}",
                mapped.len(),
                readback_size
            ));
        }
        let mut completed = Vec::with_capacity(target.words().len());
        for chunk in mapped.chunks_exact(4) {
            completed.push(u32::from_le_bytes(
                chunk.try_into().expect("four-byte word"),
            ));
        }
        drop(mapped);
        readback.unmap();
        target.words_mut().copy_from_slice(&completed);
        Ok(())
    }
}

fn words_as_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::graphics::canvas::{PixelFormat as CanvasFormat, PixelRect};
    use uqm_engine::graphics::geometry::Color;

    #[test]
    fn offscreen_metal_sprite_batch_matches_literal_canvas_bytes() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("offscreen Metal adapter");
        assert_eq!(adapter.get_info().backend, wgpu::Backend::Metal);
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .expect("offscreen Metal device");

        let mut target = Canvas::new(CanvasFormat::Rgbx, 4, 3);
        target.words_mut().copy_from_slice(&[
            0x1000_0000,
            0x1000_0001,
            0x1000_0002,
            0x1000_0003,
            0x1000_0004,
            0x1000_0005,
            0x1000_0006,
            0x1000_0007,
            0x1000_0008,
            0x1000_0009,
            0x1000_000a,
            0x1000_000b,
        ]);
        target.set_clip_rect(Some(PixelRect::new(1, 1, 2, 2)));

        let mut rgbx = Canvas::new(CanvasFormat::Rgbx, 2, 2);
        rgbx.words_mut()
            .copy_from_slice(&[0x0102_0304, 0x0506_0708, 0x090a_0b0c, 0x1111_11aa]);
        let mut keyed = Canvas::new(CanvasFormat::Rgbx, 2, 2);
        keyed
            .words_mut()
            .copy_from_slice(&[0xdead_beef, 0x2233_4499, 0x5566_7799, 0x8899_aabb]);
        keyed.set_color_key(Some(0xdead_beef));
        let mut indexed = Canvas::new(CanvasFormat::Indexed, 2, 1);
        indexed.indexes_mut().copy_from_slice(&[1, 0]);
        indexed.set_palette_colors(1, &[Color::rgba(0xab, 0xcd, 0xef, 0x37)]);
        indexed.set_transparent_index(0);
        let stamps = [
            SpriteStamp {
                source: rgbx,
                origin: [0, 0],
            },
            SpriteStamp {
                source: keyed,
                origin: [1, 1],
            },
            SpriteStamp {
                source: indexed,
                origin: [1, 2],
            },
        ];

        let gpu_sprites = GpuSprites::new(&device);
        gpu_sprites
            .rasterize(&device, &queue, &stamps, &mut target)
            .expect("synchronous GPU batch and CPU canvas readback");
        assert_eq!(
            target.words(),
            &[
                0x1000_0000,
                0x1000_0001,
                0x1000_0002,
                0x1000_0003,
                0x1000_0004,
                0x1111_11aa,
                0x2233_4400,
                0x1000_0007,
                0x1000_0008,
                0xabcd_ef00,
                0x8899_aa00,
                0x1000_000b,
            ]
        );

        // Palette index zero is drawn unless the Canvas explicitly keys it out.
        for key in [None, Some(256)] {
            let mut source = Canvas::new(CanvasFormat::Indexed, 1, 1);
            source.indexes_mut()[0] = 0;
            source.set_palette_colors(0, &[Color::rgb(0x12, 0x34, 0x56)]);
            source.set_color_key(key);
            let mut actual = target.clone();
            let mut expected = target.words().to_vec();
            expected[10] = 0x1234_5600;
            gpu_sprites
                .rasterize(
                    &device,
                    &queue,
                    &[SpriteStamp {
                        source,
                        origin: [2, 2],
                    }],
                    &mut actual,
                )
                .expect("index-zero sprite readback");
            assert_eq!(actual.words(), expected, "key={key:?}");
        }
    }
}
