use super::*;
use wgpu::util::DeviceExt;

fn word_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

#[test]
fn byte_sprites_shader_validates_with_naga() {
    let module = naga::front::wgsl::parse_str(include_str!("byte_sprites.wgsl")).unwrap();
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap();
}

#[test]
fn byte_sprites_matches_literal_canvas_rgbx_on_gpu() {
    let gpu = worldrunner_render_gpu::test_support::TestGpu::shared(&Default::default()).unwrap();
    #[cfg(target_os = "macos")]
    assert_eq!(gpu.adapter.get_info().backend, wgpu::Backend::Metal);
    let (device, queue) = (gpu.device, gpu.queue);
    let sprites = ByteSprites::new(&device);

    let mut words = vec![0u32; 516];
    words[7] = 0x9b23_45a0;
    words[255] = 0x9b23_45b1; // Same RGB as index 7, but not the key.
    words[9] = 0xd1e2_f3aa;
    words[256 + 7] = 0xfafb_fcfa;
    words[256 + 255] = 0xa2b3_c4f1;
    words[256 + 9] = 0xe4d5_c6f2;
    // Both indexed stamps use this same map. The fifth word is row padding.
    words[512..].copy_from_slice(&[7, 255, 9, 255]);
    words.extend([77, 255, 9, 255, 7]);
    // Three keyed samples, one clipped sample (also copied by the opaque stamp), then zero.
    words.extend([0x9132_54a6, 0x9132_54a7, 0xc3ab_76fe, 0x9132_54a6, 0]);
    let source = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("byte sprites fixture source"),
        contents: &word_bytes(&words),
        usage: wgpu::BufferUsages::STORAGE,
    });

    let stamps = [
        ByteSprite {
            source_offset: 512,
            source_stride: 5,
            source_extent: [4, 2],
            origin: [0, 0],
            clip: [0, 0, 5, 4],
            kind: ByteSpriteKind::Indexed {
                palette_offset: 0,
                key: Some(7),
            },
        },
        ByteSprite {
            source_offset: 512,
            source_stride: 5,
            source_extent: [4, 2],
            origin: [-1, 1],
            clip: [1, 1, 4, 3], // (1,1) samples source (2,0), not (0,0) or (1,0).
            kind: ByteSpriteKind::Indexed {
                palette_offset: 256,
                key: Some(7),
            },
        },
        ByteSprite {
            source_offset: 512,
            source_stride: 1,
            source_extent: [1, 1],
            origin: [4, 2],
            clip: [0, 0, 5, 4],
            kind: ByteSpriteKind::Indexed {
                palette_offset: 0,
                key: None,
            },
        },
        ByteSprite {
            source_offset: 521,
            source_stride: 4,
            source_extent: [4, 1],
            origin: [0, 3],
            clip: [0, 3, 3, 4],
            kind: ByteSpriteKind::KeyedRgbx { key: 0x9132_54a6 },
        },
        ByteSprite {
            source_offset: 524,
            source_stride: 2,
            source_extent: [2, 1],
            origin: [3, 3],
            clip: [0, 0, 5, 4],
            kind: ByteSpriteKind::OpaqueRgbx,
        },
    ];

    // The second stamp overwrites (1,1) and (2,1) with the new snapshot. Its clip
    // leaves (0,1) on the old snapshot, although the second stamp covers that pixel.
    // The keyed packed stamp skips (0,3) but writes (1,3), whose source differs only in X.
    let expected = [
        [
            0xd251_c87b,
            0x9b23_4500,
            0xd1e2_f300,
            0x9b23_4500,
            0xd251_c87b,
        ],
        [
            0x9b23_4500,
            0xe4d5_c600,
            0xa2b3_c400,
            0xd251_c87b,
            0xd251_c87b,
        ],
        [
            0xd251_c87b,
            0xa2b3_c400,
            0xd251_c87b,
            0xd251_c87b,
            0x9b23_4500,
        ],
        [
            0xd251_c87b,
            0x9132_5400,
            0xc3ab_7600,
            0x9132_54a6,
            0x0000_0000,
        ],
    ];
    let trailing = [0xde, 0xad, 0xbe, 0xef, 0xca, 0xfe, 0x12, 0x34];
    let mut initial = word_bytes(&[0xd251_c87b; 20]);
    initial.extend(trailing);
    let destination = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("byte sprites fixture destination"),
        contents: &initial,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    });
    let staging = buffer(
        &device,
        destination.size(),
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    );
    let mut encoder = device.create_command_encoder(&Default::default());
    sprites
        .encode(
            &mut encoder,
            ByteSpriteFrame {
                stamps: &stamps,
                source: &source,
                destination: &destination,
                extent: [5, 4],
            },
        )
        .unwrap();
    encoder.copy_buffer_to_buffer(&destination, 0, &staging, 0, destination.size());
    let submission = queue.submit([encoder.finish()]);
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, |result| result.unwrap());
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(30)),
        })
        .unwrap();
    let actual = staging.slice(..).get_mapped_range().unwrap();
    for (i, (actual, expected)) in actual[..80]
        .chunks_exact(4)
        .zip(expected.into_iter().flatten())
        .enumerate()
    {
        assert_eq!(
            u32::from_le_bytes(actual.try_into().unwrap()),
            expected,
            "pixel {i}"
        );
    }
    assert_eq!(&actual[80..], &trailing);
}

fn buffer(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage,
        mapped_at_creation: false,
    })
}

const STAMP: ByteSprite = ByteSprite {
    source_offset: 0,
    source_stride: 1,
    source_extent: [1, 1],
    origin: [0, 0],
    clip: [0, 0, 1, 1],
    kind: ByteSpriteKind::OpaqueRgbx,
};

struct Validation {
    device: wgpu::Device,
    sprites: ByteSprites,
    source: wgpu::Buffer,
    destination: wgpu::Buffer,
}

impl Validation {
    fn new() -> Self {
        let (device, _) = crate::gpu_tests::gpu();
        Self {
            sprites: ByteSprites::new(&device),
            source: buffer(&device, 260 * 4, wgpu::BufferUsages::STORAGE),
            destination: buffer(&device, 4, wgpu::BufferUsages::STORAGE),
            device,
        }
    }

    fn frame<'a>(&'a self, stamps: &'a [ByteSprite]) -> ByteSpriteFrame<'a> {
        ByteSpriteFrame {
            stamps,
            source: &self.source,
            destination: &self.destination,
            extent: [1, 1],
        }
    }

    fn encode(&self, frame: ByteSpriteFrame<'_>) -> Result<(), ByteSpriteError> {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.sprites.encode(&mut encoder, frame)
    }
}

#[test]
fn byte_sprites_rejects_alias_and_missing_storage_usage() {
    let rig = Validation::new();
    let alias = rig.destination.clone();
    assert_eq!(
        rig.encode(ByteSpriteFrame {
            source: &alias,
            ..rig.frame(&[STAMP])
        }),
        Err(ByteSpriteError::AliasedBuffers)
    );
    let wrong_usage = buffer(&rig.device, 4, wgpu::BufferUsages::COPY_DST);
    assert_eq!(
        rig.encode(ByteSpriteFrame {
            destination: &wrong_usage,
            ..rig.frame(&[STAMP])
        }),
        Err(ByteSpriteError::BufferUsage)
    );
}

#[test]
fn byte_sprites_rejects_invalid_and_underallocated_destination_extents() {
    let rig = Validation::new();
    for extent in [[0, 1], [u32::MAX, u32::MAX]] {
        assert_eq!(
            rig.encode(ByteSpriteFrame {
                extent,
                ..rig.frame(&[STAMP])
            }),
            Err(ByteSpriteError::DestinationExtent)
        );
    }
    assert_eq!(
        rig.encode(ByteSpriteFrame {
            extent: [2, 1],
            ..rig.frame(&[STAMP])
        }),
        Err(ByteSpriteError::DestinationRange)
    );
}

#[test]
fn byte_sprites_rejects_bad_source_stride_extent_and_range_even_if_clipped() {
    let rig = Validation::new();
    for stamp in [
        ByteSprite {
            source_extent: [2, 1],
            ..STAMP
        },
        ByteSprite {
            source_extent: [1, 0],
            ..STAMP
        },
    ] {
        assert_eq!(
            rig.encode(rig.frame(&[stamp])),
            Err(ByteSpriteError::SourceExtent(0))
        );
    }
    for stamp in [
        ByteSprite {
            source_offset: 259,
            source_stride: 2,
            source_extent: [1, 2],
            origin: [i32::MIN, i32::MAX],
            ..STAMP
        },
        ByteSprite {
            source_offset: u32::MAX,
            source_stride: u32::MAX,
            source_extent: [u32::MAX, u32::MAX],
            ..STAMP
        },
    ] {
        assert_eq!(
            rig.encode(rig.frame(&[STAMP, stamp])),
            Err(ByteSpriteError::SourceRange(1))
        );
    }
}

#[test]
fn byte_sprites_requires_a_full_256_word_palette_at_each_stamp_offset() {
    let rig = Validation::new();
    let stamp = |palette_offset| ByteSprite {
        kind: ByteSpriteKind::Indexed {
            palette_offset,
            key: Some(255),
        },
        ..STAMP
    };
    assert_eq!(rig.encode(rig.frame(&[stamp(4)])), Ok(()));
    for offset in [5, u32::MAX] {
        assert_eq!(
            rig.encode(rig.frame(&[stamp(offset)])),
            Err(ByteSpriteError::PaletteRange(0))
        );
    }
}

#[test]
fn byte_sprites_rejects_inverted_clip_and_accepts_extreme_offscreen_origin() {
    let rig = Validation::new();
    assert_eq!(
        rig.encode(rig.frame(&[ByteSprite {
            clip: [1, 0, 0, 1],
            ..STAMP
        }])),
        Err(ByteSpriteError::Clip(0))
    );
    assert_eq!(
        rig.encode(rig.frame(&[ByteSprite {
            origin: [i32::MIN, i32::MAX],
            ..STAMP
        }])),
        Ok(())
    );
}

#[test]
fn byte_sprites_caps_stamp_count_and_pixel_stamp_work() {
    let rig = Validation::new();
    assert_eq!(
        rig.encode(rig.frame(&vec![STAMP; MAX_BYTE_SPRITES + 1])),
        Err(ByteSpriteError::TooManyStamps)
    );
    let extent = [512, 512];
    let destination = buffer(&rig.device, 512 * 512 * 4, wgpu::BufferUsages::STORAGE);
    let stamps = [STAMP; 65];
    assert_eq!(
        rig.encode(ByteSpriteFrame {
            extent,
            destination: &destination,
            ..rig.frame(&stamps)
        }),
        Err(ByteSpriteError::WorkBudget)
    );
}
