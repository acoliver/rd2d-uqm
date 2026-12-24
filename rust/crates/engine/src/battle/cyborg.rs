//! Native Rust port of the cyborg battle intelligence in `cyborg.c`.
//!
//! The arithmetic helpers are kept independent of engine state so their C
//! integer-width behavior can be tested without linking the game archive.

use super::ai_constants::*;
use super::flags::*;
use crate::battle::intercept::{next_velocity, plot_intercept};
use crate::battle::{Concern, Concerns, Cx, Parent, ShipId, Subject};
use crate::math::battle_types::{MAX_REDUCTION, ONE_SHIFT};

mod steering;
mod survey;

use steering::{entice, pursue};
use survey::Survey;

fn subject_owner(subject: &Subject) -> ShipId {
    match subject.parent {
        Parent::Ship(id) => id,
        other => panic!("AI subject has no ship owner: {other:?}"),
    }
}
fn is_crew_preprocess(subject: &Subject) -> bool {
    subject
        .pre
        .is_some_and(|f| f.id == "battle::world_elements::crew_preprocess")
}
fn ai_arctan(x: i16, y: i16) -> u16 {
    crate::math::arctan(x, y)
}
/// The offset between two points in space, taken the short way round.
fn wrapped_offset(cx: &Cx<'_>, dx: i16, dy: i16) -> (i16, i16) {
    let (width, height) = cx.screen_dimensions();
    let world = ONE_SHIFT + MAX_REDUCTION;
    (
        crate::math::wrap_delta(dx, (width - 64) << world),
        crate::math::wrap_delta(dy, height << world),
    )
}

const CLOSE_RANGE_WEAPON: u16 = (50 << ONE_SHIFT) as u16;
const LONG_RANGE_WEAPON: u16 = (1000 << ONE_SHIFT) as u16;
const FAST_SHIP: u16 = 150;

pub(crate) fn weapons(cx: &mut Cx<'_>, ship: &Subject, other: &Subject, mut margin: u16) -> u32 {
    if cx.subject_cloaked(other) {
        margin = margin.wrapping_add((40 << ONE_SHIFT) as u16);
    }
    let mut moved = ship.clone();
    let (dx, dy) = next_velocity(&mut moved.velocity, 1);
    moved.next.location.x = moved.current.location.x.wrapping_add(dx);
    moved.next.location.y = moved.current.location.y.wrapping_add(dy);
    moved.current.location = moved.next.location;
    let weapons = cx.spawn_weapons(subject_owner(&moved), moved);
    for (index, id) in weapons.iter().copied().enumerate() {
        let Some(id) = id else {
            continue;
        };
        if cx.element(id).flags & APPEARING as u16 != 0 {
            let current = cx.element(id).current;
            cx.copy_visual_to_next(id, current);
            cx.init_intersect(id);
            let frame = cx.equivalent_frame(
                cx.element_frame_set_first(id, true),
                cx.element(id).next.image.frame.view(),
            );
            cx.set_intersect_frame(id, frame);
        }
        let weapon = cx.weapon_origin(id);
        let hit = plot_intercept(cx, &weapon, other, weapon.life, margin) != 0;
        cx.dispose(id);
        if hit {
            for unused in weapons[index + 1..].iter().flatten() {
                cx.dispose(*unused);
            }
            return 1;
        }
    }
    0
}

pub(crate) fn intelligence(
    cx: &mut Cx<'_>,
    ship: &mut Subject,
    concerns: &mut [Concern],
    count: u16,
) {
    let owner = subject_owner(ship);
    let mut ship_moved = ship.turn != 0 && ship.thrust != 0;
    let mut ship_fired = true;
    if cx.ship_state(owner).weapon_counter == 0 {
        cx.ship_state_mut(owner).input &= !(WEAPON as u8);
        if cx.race_stats(owner).ship_info.ship_flags & SEEKING_WEAPON as u16 == 0 {
            ship_fired = false;
        }
    }
    let margin = if cx.pick_ship(owner).control & AWESOME_RATING != 0 {
        0
    } else if cx.pick_ship(owner).control & GOOD_RATING != 0 {
        (20 << ONE_SHIFT) as u16
    } else {
        (40 << ONE_SHIFT) as u16
    };
    let mut i = count;

    while i != 0 {
        i -= 1;
        let item = &mut concerns[i as usize];
        let Some(object) = item.object else {
            continue;
        };
        if !ship_moved
            && (i != ENEMY_WEAPON_INDEX as u16
                || item.movement == MOVEMENT_STATE_PURSUE
                || cx.element(object).flags & CREW_OBJECT as u16 != 0
                || cx.race_stats(owner).intelligence.maneuverability >= MEDIUM_SHIP as u16)
        {
            if item.which_turn == 0 {
                item.which_turn = 1;
            }
            match item.movement {
                MOVEMENT_STATE_PURSUE => pursue(cx, ship, item),
                MOVEMENT_STATE_AVOID | MOVEMENT_STATE_ENTICE => entice(cx, ship, item),
                _ => {}
            }
            ship_moved = true;
        }
        if !ship_fired
            && (i == ENEMY_SHIP_INDEX as u16
                || (i == ENEMY_WEAPON_INDEX as u16 && item.movement != MOVEMENT_STATE_AVOID))
        {
            ship_fired = weapons(cx, ship, &cx.weapon_origin(object), margin) != 0;
            if ship_fired {
                cx.ship_state_mut(owner).input |= WEAPON as u8;
            }
        }
    }
}

fn init_cyborg(cx: &mut Cx<'_>, ship: ShipId) {
    let race = ship;
    let characteristics = cx.race_stats(race).characteristics;
    let product = (u32::from(characteristics.max_thrust)
        * u32::from(characteristics.thrust_increment)) as u16;
    let divisor =
        (u32::from(characteristics.turn_wait) + u32::from(characteristics.thrust_wait)) as u16;
    cx.race_stats_mut(race).intelligence.maneuverability =
        product.checked_div(divisor).unwrap_or(product >> 1);
}

pub fn tactical(cx: &mut Cx<'_>, owner: ShipId) -> u8 {
    if cx.race_stats(owner).intelligence.maneuverability == 0 {
        init_cyborg(cx, owner);
    }
    let ship = cx.weapon_origin(cx.ship_element(owner));
    if cx.race_stats(owner).ship_info.crew_level == 0 || cx.subject_style(&ship).kind == 7 {
        return 0;
    }
    if cx.pick_ship(owner).control & STANDARD_RATING != 0 {
        cx.ship_state_mut(owner).special_counter =
            cx.ship_state(owner).special_counter.wrapping_add(1);
    }
    let original_facing = cx.ship_state(owner).facing;
    if ship.turn == 0 {
        cx.ship_state_mut(owner).input &= !((LEFT | RIGHT) as u8);
    }
    if ship.thrust == 0 {
        cx.ship_state_mut(owner).input &= !(THRUST as u8);
    }

    let mut survey = Survey::new(cx, owner, ship);
    let mut element = cx.elements().head();
    while let Some(id) = element {
        // Looking at an element can spawn and remove trial weapons.
        element = cx.elements().succ(id);
        survey.consider(cx, id);
    }

    let mut evaluation = Concerns {
        objects: survey.concerns,
        subject: survey.ship,
        count: FIRST_EMPTY_INDEX as u16,
    };
    cx.race_intelligence(owner, &mut evaluation);
    cx.ship_state_mut(owner).facing = original_facing;
    battle_input(cx.ship_state(owner).input)
}

fn battle_input(state: u8) -> u8 {
    let mut input = 0;
    if state & LEFT as u8 != 0 {
        input |= BATTLE_LEFT;
    } else if state & RIGHT as u8 != 0 {
        input |= BATTLE_RIGHT;
    }
    if state & THRUST as u8 != 0 {
        input |= BATTLE_THRUST;
    }
    if state & WEAPON as u8 != 0 {
        input |= BATTLE_WEAPON;
    }
    if state & SPECIAL as u8 != 0 {
        input |= BATTLE_SPECIAL;
    }
    input
}

#[cfg(test)]
mod input_tests {
    use super::*;
    #[test]
    fn intelligence_input_preserves_left_priority_and_independent_action_bits() {
        assert_eq!(battle_input((LEFT | RIGHT) as u8), BATTLE_LEFT);
        assert_eq!(battle_input(RIGHT as u8), BATTLE_RIGHT);
        assert_eq!(
            battle_input((LEFT | RIGHT | THRUST | WEAPON | SPECIAL) as u8),
            BATTLE_LEFT | BATTLE_THRUST | BATTLE_WEAPON | BATTLE_SPECIAL
        );
        assert_eq!(battle_input(0), 0);
    }
}
