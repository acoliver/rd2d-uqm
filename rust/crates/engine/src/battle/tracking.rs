//! Homing over the explicit ordered element pool.

use super::flags::*;
use super::{Cx, ElementId, Subject};
use crate::math::battle_types::HALF_CIRCLE;
use crate::math::battle_types::{MAX_REDUCTION, ONE_SHIFT};
use crate::math::wrap_delta;
use crate::math::{angle_to_facing, normalize_facing};

fn turn_toward(facing: u16, delta: i16, random: impl FnOnce() -> u32) -> u16 {
    if delta <= 0 {
        return facing;
    }
    let half = angle_to_facing(HALF_CIRCLE as i32) as i16;
    let step = if delta == half {
        (((random() as u8 & 1) as i32) << 1) - 1
    } else if delta < half {
        1
    } else {
        -1
    };
    normalize_facing(i32::from(facing) + step)
}

pub fn track_ship(cx: &mut Cx<'_>, id: ElementId, facing: &mut u16) -> i16 {
    let mut subject = cx.weapon_origin(id);
    let result = track_subject(cx, &mut subject, facing);
    cx.set_target(id, subject.target);
    result
}

pub fn track_subject(cx: &mut Cx<'_>, tracker: &mut Subject, facing: &mut u16) -> i16 {
    let mut best: Option<Bearing> = None;
    if let Some(target) = tracker.target.take() {
        best = bearing(cx, tracker, target, *facing);
    } else {
        let mut handle = cx.elements().head();
        while let Some(target) = handle {
            handle = cx.elements().succ(target);
            if !can_home_on(cx, tracker, target) {
                continue;
            }
            let Some(found) = bearing(cx, tracker, target, *facing) else {
                continue;
            };
            // A best distance of zero counts as unset, as in C.
            if best
                .as_ref()
                .is_none_or(|best| best.distance == 0 || found.distance < best.distance)
            {
                best = Some(found);
            }
        }
    }
    tracker.target = best.as_ref().map(|best| best.target);
    let delta = best.map_or(-1, |best| best.delta);
    *facing = turn_toward(*facing, delta, || cx.random());
    delta
}

/// Whether the tracker may pick this element as a target by itself.
fn can_home_on(cx: &mut Cx<'_>, tracker: &Subject, target: ElementId) -> bool {
    let launching = (PLAYER_SHIP | APPEARING) as u16;
    let state = cx.element(target);
    state.flags & PLAYER_SHIP as u16 != 0
        && state.player != tracker.player
        && (!cx.object_cloaked(target) || tracker.flags & launching == launching)
}

/// A living target, its distance and the facings to turn to point at it.
struct Bearing {
    target: ElementId,
    distance: i16,
    delta: i16,
}

fn bearing(cx: &Cx<'_>, tracker: &Subject, target: ElementId, facing: u16) -> Option<Bearing> {
    let ship = cx.owner(target);
    let state = cx.element(target);
    if state.life == 0 || cx.race_stats(ship).ship_info.crew_level == 0 {
        return None;
    }
    let (there, here) = if tracker.flags & PRE_PROCESS as u16 != 0 {
        (state.next.location, tracker.next.location)
    } else {
        (state.current.location, tracker.current.location)
    };
    let (width, height) = cx.screen_dimensions();
    let world = ONE_SHIFT + MAX_REDUCTION;
    let dx = wrap_delta(there.x.wrapping_sub(here.x), (width - 64) << world);
    let dy = wrap_delta(there.y.wrapping_sub(here.y), height << world);
    let course = angle_to_facing(i32::from(crate::math::arctan(dx, dy)));
    Some(Bearing {
        target,
        distance: dx.wrapping_abs().wrapping_add(dy.wrapping_abs()),
        delta: normalize_facing(course - i32::from(facing)) as i16,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn homing_randomness_is_only_consumed_for_opposite_heading() {
        assert_eq!(turn_toward(15, 1, || panic!()), 0);
        assert_eq!(turn_toward(0, 15, || panic!()), 15);
        assert_eq!(turn_toward(3, 0, || panic!()), 3);
        assert_eq!(turn_toward(3, -1, || panic!()), 3);
        assert_eq!(turn_toward(0, 8, || 0), 15);
        assert_eq!(turn_toward(0, 8, || 1), 1);
    }
}
