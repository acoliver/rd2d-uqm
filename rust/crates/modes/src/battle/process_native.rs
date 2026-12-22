//! Live element, collision traversal, camera and display-list processing.
//! Integer narrowing follows `uqm/process.c` and its header macros.

use crate::battle::galaxy::move_galaxy;
use crate::starbase::ids::STATUS_WIDTH;
use uqm_engine::battle::ai_constants::IGNORE_SIMILAR;
use uqm_engine::battle::flags::{
    APPEARING, CHANGING, COLLISION, DEFY_PHYSICS, DISAPPEARING, FINITE_LIFE, IGNORE_VELOCITY,
    IN_LAST_BATTLE, MAX_TIME_VALUE, NONSOLID, NORMAL_LIFE, PLAYER_SHIP, POST_PROCESS, PRE_PROCESS,
    SHIP_AT_MAX_SPEED, SHIP_BEYOND_MAX_SPEED, STAMPFILL_PRIMITIVE,
};
use uqm_engine::battle::LINE_PRIMITIVE;
use uqm_engine::battle::{EMPTY_PRIMITIVE, STAMP_PRIMITIVE};
use uqm_engine::graphics::geometry::Line;
use uqm_engine::graphics::geometry::Point;
use uqm_engine::math::battle_types::{
    MAX_REDUCTION, MAX_VIS_REDUCTION, MAX_ZOOM_OUT, ONE_SHIFT, REDUCTION_SHIFT, ZOOM_SHIFT,
};
use uqm_engine::math::wrap_delta;
use uqm_engine::world::activity::activity_flags::{CHECK_ABORT, CHECK_LOAD};
use uqm_engine::world::activity::activity_kinds::{IN_ENCOUNTER, SUPER_MELEE};
use uqm_engine::world::IN_HYPERSPACE;
const GSCALE_IDENTITY: u32 = 256;
const VIEW_STATE_VIEW_CHANGE: u32 = 2;
const VIEW_STATE_VIEW_SCROLL: u32 = 1;
const VIEW_STATE_VIEW_STABLE: u32 = 0;

mod collision_motion;
pub mod dispatch;
pub mod invoke_collision;
pub mod invoke_element;
mod queue_view;

const SKIP_COLLISION: u16 = NONSOLID as u16 | DISAPPEARING as u16;
const COLLISION_BIT: u16 = COLLISION as u16;
const PRE_PROCESS_BIT: u16 = PRE_PROCESS as u16;
const POST_PROCESS_BIT: u16 = POST_PROCESS as u16;
const CHANGE_BITS: u16 = APPEARING as u16 | CHANGING as u16;
const SCALE_STEP: i32 = 0;
const SCALE_TRILINEAR: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum ViewState {
    Stable = VIEW_STATE_VIEW_STABLE,
    Scroll = VIEW_STATE_VIEW_SCROLL,
    Change = VIEW_STATE_VIEW_CHANGE,
}

use queue_view::draw_frame;

fn display_align(value: i32) -> i16 {
    (value as i16) & !((1 << ONE_SHIFT) - 1)
}

fn wrap_value(value: i32, extent: i32) -> i16 {
    (if value < 0 {
        value + extent
    } else if value >= extent {
        value - extent
    } else {
        value
    } as u16) as i16
}

fn calc_zoom_stuff(zoom: i16) -> (u16, u16) {
    let index = if i32::from(zoom) < 2 << ZOOM_SHIFT {
        0
    } else if i32::from(zoom) < 4 << ZOOM_SHIFT {
        1
    } else {
        2
    };
    (
        index,
        ((1 << (u32::from(index) + ZOOM_SHIFT + 8)) / i32::from(zoom)) as u16,
    )
}

fn calc_reduction(
    mut dx: i16,
    mut dy: i16,
    zoom: i16,
    step: bool,
    activity: u8,
    width: i32,
    height: i32,
) -> u16 {
    if activity > IN_ENCOUNTER as u8 {
        return if step { 0 } else { 1 << ZOOM_SHIFT };
    }
    if step {
        let (sdx, sdy) = (dx, dy);
        let mut reduction = MAX_VIS_REDUCTION as u16;
        // Each compound assignment narrows to SIZE before the comparison.
        while {
            dx = (i32::from(dx) << REDUCTION_SHIFT) as i16;
            i32::from(dx) <= width >> (MAX_REDUCTION - MAX_VIS_REDUCTION)
        } && {
            dy = (i32::from(dy) << REDUCTION_SHIFT) as i16;
            i32::from(dy) <= height >> (MAX_REDUCTION - MAX_VIS_REDUCTION)
        } && reduction > 0
        {
            reduction = reduction.wrapping_sub(REDUCTION_SHIFT as u16);
        }
        if i32::from(reduction) < i32::from(zoom) && i32::from(zoom) <= MAX_VIS_REDUCTION as i32 {
            let shift = MAX_VIS_REDUCTION - u32::from(reduction);
            if ((i32::from(sdx) + (24 << ONE_SHIFT)) << shift)
                > width >> (MAX_REDUCTION - MAX_VIS_REDUCTION)
                || ((i32::from(sdy) + (20 << ONE_SHIFT)) << shift)
                    > height >> (MAX_REDUCTION - MAX_VIS_REDUCTION)
            {
                reduction = reduction.wrapping_add(REDUCTION_SHIFT as u16);
            }
        }
        if reduction == 0 && activity == IN_LAST_BATTLE as u8 {
            reduction = reduction.wrapping_add(REDUCTION_SHIFT as u16);
        }
        reduction
    } else {
        dx = (i32::from(dx) * MAX_ZOOM_OUT as i32 / (width >> 2)) as i16;
        dx = dx.clamp(1 << ZOOM_SHIFT, MAX_ZOOM_OUT as i16);
        dy = (i32::from(dy) * MAX_ZOOM_OUT as i32 / (height >> 2)) as i16;
        dy = dy.clamp(1 << ZOOM_SHIFT, MAX_ZOOM_OUT as i16);
        let mut reduction = dx.max(dy) as u16;
        if reduction < 2 << ZOOM_SHIFT && activity == IN_LAST_BATTLE as u8 {
            reduction = 2 << ZOOM_SHIFT;
        }
        reduction
    }
}

fn view_scroll(origin: Point, ships_alive: u16, width: i32, height: i32) -> (i16, i16) {
    let mut dx = wrap_delta(
        i32::from((width >> 1) as i16).wrapping_sub(i32::from(origin.x)) as i16,
        width,
    );
    let mut dy = wrap_delta(
        i32::from((height >> 1) as i16).wrapping_sub(i32::from(origin.y)) as i16,
        height,
    );
    if ships_alive == 1 {
        let jump_x = display_align(width / 75);
        let jump_y = display_align(height / 75);
        dx = dx.clamp(-jump_x, jump_x);
        dy = dy.clamp(-jump_y, jump_y);
    }
    (dx, dy)
}

fn view_origin(
    zoom: i16,
    mut reduction: i16,
    ships_alive: u16,
    step: bool,
    width: i32,
    height: i32,
) -> (Point, i16) {
    let (x, y) = if step {
        (
            i32::from((width >> 1) as i16)
                - (width >> (MAX_REDUCTION as i32 + 1 - i32::from(reduction))),
            i32::from((height >> 1) as i16)
                - (height >> (MAX_REDUCTION as i32 + 1 - i32::from(reduction))),
        )
    } else {
        let jump = (1 << ZOOM_SHIFT) >> 3;
        if ships_alive == 1
            && zoom > reduction
            && i32::from(zoom) <= MAX_ZOOM_OUT as i32
            && i32::from(zoom) - i32::from(reduction) > jump
        {
            reduction = (i32::from(zoom) - jump) as i16;
        }
        (
            i32::from(display_align(
                (width >> 1) - width * i32::from(reduction) / ((MAX_ZOOM_OUT as i32) << 2),
            )),
            i32::from(display_align(
                (height >> 1) - height * i32::from(reduction) / ((MAX_ZOOM_OUT as i32) << 2),
            )),
        )
    };
    (
        Point {
            x: x as i16,
            y: y as i16,
        },
        reduction,
    )
}

fn collision_eligible(af: u16, bf: u16, same_parent: bool, a_mass: u8, b_mass: u8) -> bool {
    af & SKIP_COLLISION == 0
        && (bf & af) & COLLISION_BIT == 0
        && ((bf & af) & IGNORE_SIMILAR as u16 == 0 || !same_parent)
        && (b_mass != 0 || a_mass != 0)
}

fn calc_display_coord(c: i16, origin: i16, reduction: i16, step: bool) -> i16 {
    let delta = i32::from(c) - i32::from(origin);
    (if step {
        delta >> reduction
    } else {
        (delta << ZOOM_SHIFT) / i32::from(reduction)
    }) as i16
}

use helpers::*;
mod helpers {
    use super::*;
    pub(super) fn width(pixels: i32) -> i32 {
        (pixels - STATUS_WIDTH) << (ONE_SHIFT + MAX_REDUCTION)
    }
    pub(super) fn height(pixels: i32) -> i32 {
        pixels << (ONE_SHIFT + MAX_REDUCTION)
    }

    pub(super) fn colliding(flags: u16) -> bool {
        flags & SKIP_COLLISION == 0
    }
}

pub mod engine;

pub use engine::{init_display_list, process_collisions, Contact};

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::battle::display::DisplayPool;

    #[test]
    fn frame_skip_preserves_byte_counter_cycles_and_suppression() {
        for value in 0..=u8::MAX {
            let mut unthrottled = u16::from(value);
            assert!(draw_frame(&mut unthrottled));
            assert_eq!(unthrottled, u16::from(value));
            let mut suppressed = 0xff00 | u16::from(value);
            assert!(!draw_frame(&mut suppressed));
            assert_eq!(suppressed, 0xff00 | u16::from(value));
        }
        let mut counter = 0x0303;
        for _ in 0..3 {
            assert!(!draw_frame(&mut counter));
            assert_eq!(counter, 0x0302);
            assert!(!draw_frame(&mut counter));
            assert_eq!(counter, 0x0301);
            assert!(draw_frame(&mut counter));
            assert_eq!(counter, 0x0303);
        }
        let mut borrow = 0x0100;
        assert!(!draw_frame(&mut borrow));
        assert_eq!(borrow, 0x00ff);
    }

    #[test]
    fn live_helper_dimensions_and_collision_flags() {
        assert_eq!(helpers::width(320), 8192);
        assert_eq!(helpers::height(240), 7680);
        assert!(helpers::colliding(0));
        assert!(!helpers::colliding(NONSOLID as u16));
    }

    #[test]
    fn zoom_mip_thresholds_and_integer_scale() {
        for (zoom, expected) in [
            (256, (0, 256)),
            (257, (0, 255)),
            (511, (0, 128)),
            (512, (1, 256)),
            (513, (1, 255)),
            (1023, (1, 128)),
            (1024, (2, 256)),
        ] {
            assert_eq!(calc_zoom_stuff(zoom), expected);
            assert_eq!(queue_view::render_scale(SCALE_STEP, zoom), 0);
            assert_eq!(
                queue_view::render_scale(SCALE_TRILINEAR, zoom),
                i32::from(expected.1)
            );
        }
    }

    #[test]
    fn stepped_reduction_thresholds_hysteresis_and_activity() {
        let reduction =
            |dx, dy, zoom, activity| calc_reduction(dx, dy, zoom, true, activity, 8192, 7680);
        assert_eq!(reduction(0, 0, 3, IN_ENCOUNTER as u8), 0);
        assert_eq!(reduction(1024, 960, 3, IN_ENCOUNTER as u8), 0);
        assert_eq!(reduction(1025, 0, 3, IN_ENCOUNTER as u8), 1);
        assert_eq!(reduction(2048, 1920, 3, IN_ENCOUNTER as u8), 1);
        assert_eq!(reduction(2049, 0, 3, IN_ENCOUNTER as u8), 2);
        assert_eq!(reduction(1024, 0, 1, IN_ENCOUNTER as u8), 1);
        assert_eq!(reduction(928, 880, 1, IN_ENCOUNTER as u8), 0);
        assert_eq!(reduction(929, 0, 1, IN_ENCOUNTER as u8), 1);
        assert_eq!(reduction(0, 881, 1, IN_ENCOUNTER as u8), 1);
        assert_eq!(reduction(0, 0, 3, IN_LAST_BATTLE as u8), 1);
        assert_eq!(reduction(2049, 2000, 2, IN_ENCOUNTER as u8 + 1), 0);
    }

    #[test]
    fn reduction_narrows_size_assignments_before_clamp_or_compare() {
        // The continuous quotient 65536 is narrowed to SIZE before clamping.
        assert_eq!(
            calc_reduction(32704, 0, 256, false, IN_ENCOUNTER as u8, 2044, 7680),
            256
        );
        // dx <<= 1 produces -25536, not 40000, for the first stepped comparison.
        assert_eq!(
            calc_reduction(20000, 0, 3, true, IN_ENCOUNTER as u8, 8192, 7680),
            1
        );
    }

    #[test]
    fn continuous_reduction_uses_both_axes_and_last_battle_floor() {
        let reduction = |dx, dy, activity| calc_reduction(dx, dy, 256, false, activity, 8192, 7680);
        assert_eq!(reduction(0, 0, IN_ENCOUNTER as u8), 256);
        assert_eq!(reduction(1024, 0, IN_ENCOUNTER as u8), 512);
        assert_eq!(reduction(0, 960, IN_ENCOUNTER as u8), 512);
        assert_eq!(reduction(4096, 0, IN_ENCOUNTER as u8), 1024);
        assert_eq!(reduction(0, 0, IN_LAST_BATTLE as u8), 512);
        assert_eq!(reduction(4096, 4096, IN_ENCOUNTER as u8 + 1), 256);
    }

    #[test]
    fn coordinate_wrapping_is_single_step_and_keeps_half_extent_ties() {
        assert_eq!(wrap_value(-1, 100), 99);
        assert_eq!(wrap_value(100, 100), 0);
        assert_eq!(wrap_value(201, 100), 101);
        assert_eq!(wrap_value(-201, 100), -101);
        assert_eq!(wrap_value(65535, 100), -101);
        assert_eq!(wrap_delta(-60, 100), 40);
        assert_eq!(wrap_delta(-50, 100), -50);
        assert_eq!(wrap_delta(50, 100), 50);
        assert_eq!(wrap_delta(60, 100), -40);
        assert_eq!(wrap_delta(i16::MIN, 8192), -24576);
    }

    #[test]
    fn alignment_narrows_to_coord_before_masking() {
        assert_eq!(display_align(7), 4);
        assert_eq!(display_align(-1), -4);
        assert_eq!(display_align(32769), -32768);
        assert_eq!(display_align(65539), 0);
    }

    #[test]
    fn display_coordinate_promotes_subtraction_and_narrows_only_result() {
        assert_eq!(calc_display_coord(120, 100, 2, true), 5);
        assert_eq!(calc_display_coord(120, 100, 1024, false), 5);
        assert_eq!(calc_display_coord(99, 100, 2, true), -1);
        assert_eq!(calc_display_coord(99, 100, 1024, false), 0);
        assert_eq!(calc_display_coord(32767, -32768, 2, true), 16383);
        let narrowed_endpoint = 32760i16.wrapping_add(20);
        assert_eq!(calc_display_coord(narrowed_endpoint, 0, 2, true), -8189);
    }

    #[test]
    fn camera_scroll_clamps_only_one_surviving_ship() {
        let origin = Point { x: 0, y: 0 };
        assert_eq!(view_scroll(origin, 1, 8192, 7680), (108, 100));
        assert_eq!(view_scroll(origin, 2, 8192, 7680), (4096, 3840));
        let origin = Point { x: 8191, y: 7679 };
        assert_eq!(view_scroll(origin, 1, 8192, 7680), (-108, -100));
        assert_eq!(
            view_scroll(Point { x: 4096, y: 3840 }, 0, 8192, 7680),
            (0, 0)
        );
    }

    #[test]
    fn camera_zoom_updates_stepped_zoom_and_smooths_only_one_ship_zoom_in() {
        for (reduction, x, y) in [(0, 3584, 3360), (1, 3072, 2880), (2, 2048, 1920)] {
            let (origin, zoom) = view_origin(3, reduction, 2, true, 8192, 7680);
            assert_eq!((origin.x, origin.y, zoom), (x, y, reduction));
        }
        let (origin, zoom) = view_origin(1024, 256, 1, false, 8192, 7680);
        assert_eq!((origin.x, origin.y, zoom), (2112, 1980, 992));
        let (origin, zoom) = view_origin(1024, 256, 2, false, 8192, 7680);
        assert_eq!((origin.x, origin.y, zoom), (3584, 3360, 256));
        assert_eq!(view_origin(1280, 256, 1, false, 8192, 7680).1, 256);
        assert_eq!(view_origin(512, 480, 1, false, 8192, 7680).1, 480);
        assert_eq!(view_origin(256, 1024, 1, false, 8192, 7680).1, 1024);
    }

    #[test]
    fn collision_eligibility_matches_the_asymmetric_macro() {
        let collision = COLLISION as u16;
        let similar = IGNORE_SIMILAR as u16;
        assert!(collision_eligible(0, NONSOLID as u16, false, 1, 0));
        assert!(!collision_eligible(NONSOLID as u16, 0, false, 1, 0));
        assert!(!collision_eligible(DISAPPEARING as u16, 0, false, 1, 0));
        assert!(collision_eligible(collision, 0, false, 1, 0));
        assert!(!collision_eligible(collision, collision, false, 1, 0));
        assert!(collision_eligible(similar, 0, true, 0, 1));
        assert!(!collision_eligible(similar, similar, true, 0, 1));
        assert!(collision_eligible(similar, similar, false, 0, 1));
        assert!(!collision_eligible(0, 0, false, 0, 0));
        assert!(collision_eligible(0, 0, true, 0, 1));
        assert!(collision_eligible(
            PRE_PROCESS_BIT | POST_PROCESS_BIT | CHANGE_BITS,
            0,
            true,
            1,
            0
        ));
    }

    #[test]
    fn primitive_insertion_preserves_head_tail_and_neighbor_order() {
        let mut display = DisplayPool::new();
        for _ in 0..5 {
            display.alloc().unwrap();
        }
        display.insert_before(0, None);
        display.insert_before(1, None);
        display.insert_before(2, Some(0));
        display.insert_before(3, Some(1));
        assert_eq!(display.order(), vec![2, 0, 3, 1]);
    }

    #[test]
    fn primitive_pool_allocates_in_order_and_reuses_frees_lifo() {
        let mut display = DisplayPool::new();
        for index in 0..330 {
            assert_eq!(display.alloc(), Some(index));
            display.get_mut(index).kind = STAMP_PRIMITIVE;
        }
        display.free(0);
        display.free(1);
        assert_eq!(display.alloc(), Some(1));
        assert_eq!(display.alloc(), Some(0));
        assert!(display.alloc().is_none());
        assert!((0..330).all(|index| display.get(index).kind == STAMP_PRIMITIVE));
    }

    #[test]
    fn scaler_and_view_discriminants_match_header_values() {
        assert_eq!(SCALE_STEP, 0);
        assert_eq!(SCALE_TRILINEAR, 3);
        assert_eq!(ViewState::Stable as u32, 0);
        assert_eq!(ViewState::Scroll as u32, 1);
        assert_eq!(ViewState::Change as u32, 2);
    }
}
