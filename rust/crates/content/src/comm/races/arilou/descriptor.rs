use crate::comm::races::descriptor::{Color, CommDescriptor, Point};
use crate::comm::races::script::animation;

pub fn descriptor() -> CommDescriptor {
    let mut descriptor = base_descriptor();
    set_ambient_animations(&mut descriptor);
    descriptor.alien_transition_desc = animation(0, 0, 0, (0, 0), (0, 0));
    descriptor.alien_talk_desc = animation(1, 3, 0, (56, 0), (70, 0));
    descriptor
}

fn base_descriptor() -> CommDescriptor {
    CommDescriptor {
        alien_frame_res: Some(c"comm.arilou.graphics"),
        alien_font_res: Some(c"comm.arilou.font"),
        alien_colormap_res: Some(c"comm.arilou.colortable"),
        alien_song_res: Some(c"comm.arilou.music"),
        conversation_phrases_res: Some(c"comm.arilou.dialogue"),
        alien_text_fcolor: Color {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        },
        alien_text_bcolor: Color {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        },
        alien_text_baseline: Point { x: 121, y: 0 },
        alien_text_width: 224,
        alien_text_align: 1,
        alien_text_valign: 0,
        num_animations: 20,
        ..CommDescriptor::default()
    }
}

fn set_ambient_animations(descriptor: &mut CommDescriptor) {
    let animations = [
        (4, 9, 2, (28, 0), (840, 2520), Some(65538)),
        (13, 9, 2, (28, 0), (840, 2520), Some(65537)),
        (22, 9, 2, (28, 0), (840, 2520), Some(65536)),
        (31, 9, 2, (28, 0), (840, 2520), Some(16)),
        (40, 10, 2, (28, 0), (840, 2520), Some(8)),
        (50, 9, 2, (28, 0), (840, 2520), Some(128)),
        (59, 8, 2, (28, 0), (840, 2520), None),
        (67, 9, 2, (28, 0), (840, 2520), Some(32)),
        (76, 9, 2, (28, 0), (840, 2520), Some(512)),
        (85, 9, 2, (28, 0), (840, 2520), Some(256)),
        (94, 9, 2, (28, 0), (840, 2520), None),
        (103, 9, 2, (28, 0), (840, 2520), Some(8192)),
        (112, 9, 2, (28, 0), (840, 2520), None),
        (121, 8, 2, (28, 0), (840, 2520), Some(2048)),
        (129, 9, 2, (28, 0), (840, 2520), Some(32768)),
        (138, 8, 2, (28, 0), (840, 2520), Some(16384)),
        (146, 9, 2, (28, 0), (840, 2520), Some(7)),
        (155, 2, 10, (56, 0), (840, 2520), Some(524288)),
        (157, 2, 10, (56, 0), (840, 2520), Some(524288)),
        (159, 4, 2, (70, 0), (840, 2520), Some(393216)),
    ];
    for (index, (start, frames, flags, frame_rate, restart_rate, mask)) in
        animations.into_iter().enumerate()
    {
        let mut ambient = animation(start, frames, flags, frame_rate, restart_rate);
        if let Some(mask) = mask {
            ambient.block_mask = mask;
        }
        descriptor.alien_ambient_array[index] = ambient;
    }
}
