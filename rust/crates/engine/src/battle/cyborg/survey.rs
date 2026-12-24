//! Picks what the ship should react to from everything in the battle.

use super::{
    ai_arctan, init_cyborg, is_crew_preprocess, weapons, wrapped_offset, CLOSE_RANGE_WEAPON,
    LONG_RANGE_WEAPON,
};
use crate::battle::ai_constants::*;
use crate::battle::flags::*;
use crate::battle::intercept::plot_intercept;
use crate::battle::{Concern, Cx, ElementId, Parent, ShipId, Subject};
use crate::math::battle_types::{HALF_CIRCLE, ONE_SHIFT, QUADRANT};
use crate::math::{facing_to_angle, normalize_angle, square_root};

const GRAVITY_MASS: usize = GRAVITY_MASS_INDEX as usize;
const ENEMY_SHIP: usize = ENEMY_SHIP_INDEX as usize;
const ENEMY_WEAPON: usize = ENEMY_WEAPON_INDEX as usize;
const CREW: usize = CREW_OBJECT_INDEX as usize;
const NEUTRAL: usize = FIRST_EMPTY_INDEX as usize;

fn collision_possible(element: &Subject, ship: &Subject) -> bool {
    element.flags & (NONSOLID | DISAPPEARING) as u16 == 0
        && (ship.flags & element.flags) & COLLISION as u16 == 0
        && ((ship.flags & element.flags) & IGNORE_SIMILAR as u16 == 0
            || ship.parent != element.parent)
        && (ship.mass != 0 || element.mass != 0)
}

/// An element that could collide with the ship, and where it lies.
struct Contact {
    id: ElementId,
    subject: Subject,
    offset: (i16, i16),
}

impl Contact {
    /// The distance to the contact in turns of travel.
    fn turns(&self) -> u16 {
        let (dx, dy) = (i64::from(self.offset.0), i64::from(self.offset.1));
        square_root((dx * dx + dy * dy) as u32) >> 6
    }

    /// The angle from the contact back to the ship.
    fn angle_to_ship(&self) -> u16 {
        ai_arctan(self.offset.0.wrapping_neg(), self.offset.1.wrapping_neg())
    }
}

pub(super) struct Survey {
    owner: ShipId,
    pub(super) ship: Subject,
    pub(super) concerns: [Concern; 10],
    /// The ship reaches full speed at once and turns well.
    ultra: bool,
    /// The ship can neither turn nor thrust this frame.
    moved: bool,
}

impl Survey {
    pub(super) fn new(cx: &Cx<'_>, owner: ShipId, ship: Subject) -> Self {
        let mut concerns = [Concern {
            object: None,
            facing: 0,
            which_turn: 0,
            movement: 0,
        }; 10];
        for concern in &mut concerns[..=NEUTRAL] {
            concern.movement = MOVEMENT_STATE_NO_MOVEMENT;
            concern.which_turn = u16::MAX;
        }
        let stats = cx.race_stats(owner);
        Self {
            owner,
            ultra: stats.characteristics.thrust_increment == stats.characteristics.max_thrust
                && stats.intelligence.maneuverability >= MEDIUM_SHIP as u16,
            moved: ship.turn != 0 && ship.thrust != 0,
            ship,
            concerns,
        }
    }

    pub(super) fn consider(&mut self, cx: &mut Cx<'_>, id: ElementId) {
        let subject = cx.weapon_origin(id);
        if !collision_possible(&subject, &self.ship) {
            return;
        }
        let (there, here) = (subject.next.location, self.ship.next.location);
        let offset = wrapped_offset(
            cx,
            there.x.wrapping_sub(here.x),
            there.y.wrapping_sub(here.y),
        );
        let contact = Contact {
            id,
            subject,
            offset,
        };
        let subject = &contact.subject;
        if u16::from(subject.mass) > (MAX_SHIP_MASS * 10) as u16 {
            self.consider_planet(cx, &contact);
        } else if subject.flags & PLAYER_SHIP as u16 != 0 {
            self.consider_ship(cx, &contact);
        } else if subject.parent == Parent::None {
            self.consider_neutral(&contact);
        } else if self.threatened_by(subject) {
            self.consider_weapon(cx, &contact);
        } else if self.can_collect(subject) {
            self.consider_crew(cx, &contact);
        }
    }

    fn threatened_by(&self, subject: &Subject) -> bool {
        subject.player != self.ship.player
            && !is_crew_preprocess(subject)
            && self.concerns[ENEMY_WEAPON].which_turn > 1
            && subject.life > 0
    }

    fn can_collect(&self, subject: &Subject) -> bool {
        let ours = subject.flags & IGNORE_SIMILAR as u16 == 0 && subject.player == self.ship.player;
        subject.flags & CREW_OBJECT as u16 != 0
            && (ours || is_crew_preprocess(subject))
            && self.concerns[CREW].which_turn > 1
    }

    fn consider_planet(&mut self, cx: &mut Cx<'_>, contact: &Contact) {
        if self.moved {
            return;
        }
        let planet = &contact.subject;
        let turns = if self.ultra {
            16
        } else if cx.race_stats(self.owner).intelligence.maneuverability <= MEDIUM_SHIP as u16 {
            48
        } else {
            32
        };
        let frame = cx.absolute_frame(cx.subject_intersect_frame(&self.ship), 0);
        let size = cx.frame_rect(frame.view()).extent;
        let size = i32::from((i32::from(size.width) + i32::from(size.height)) as u16);
        let margin = |pixels: i32| (pixels << ONE_SHIFT) as u16;

        let which_turn = plot_intercept(cx, planet, &self.ship, turns, margin(30 + size * 3));
        if which_turn == 0 {
            return;
        }
        if which_turn > 1
            || plot_intercept(cx, planet, &self.ship, 1, margin(35 + size)) != 0
            || plot_intercept(cx, planet, &self.ship, turns << 1, margin(40 + size)) > 1
        {
            self.concerns[GRAVITY_MASS] = Concern {
                object: Some(contact.id),
                which_turn,
                facing: contact.angle_to_ship(),
                movement: if self.ultra {
                    MOVEMENT_STATE_AVOID
                } else {
                    MOVEMENT_STATE_ENTICE
                },
            };
        } else if !self.ultra && !self.ship.velocity.is_zero() {
            self.ship.thrust = self.ship.thrust.wrapping_add(1);
            if self.ship.turn != 0 {
                self.moved = true;
            }
        }
    }

    fn consider_ship(&mut self, cx: &mut Cx<'_>, contact: &Contact) {
        let enemy = cx.owner(contact.id);
        if cx.race_stats(enemy).intelligence.maneuverability == 0 {
            init_cyborg(cx, enemy);
        }
        let turns = contact.turns();
        if turns > self.concerns[ENEMY_SHIP].which_turn {
            return;
        }
        let pursue = self.moved
            || contact.subject.mass > MAX_SHIP_MASS as u8
            || self.should_close_in(cx, enemy);
        let concern = Concern {
            object: Some(contact.id),
            which_turn: turns.max(1),
            facing: facing_to_angle(i32::from(cx.ship_state(enemy).facing)) as u16,
            movement: if pursue {
                MOVEMENT_STATE_PURSUE
            } else {
                MOVEMENT_STATE_ENTICE
            },
        };
        self.concerns[ENEMY_SHIP] = concern;
        if cx.race_stats(enemy).ship_info.ship_flags & IMMEDIATE_WEAPON as u16 != 0
            && weapons(cx, &contact.subject, &self.ship, 0) != 0
        {
            self.concerns[ENEMY_WEAPON] = Concern {
                which_turn: 1,
                movement: MOVEMENT_STATE_AVOID,
                ..concern
            };
        }
    }

    /// Whether the enemy's weapons or speed make keeping our distance useless.
    fn should_close_in(&self, cx: &Cx<'_>, enemy: ShipId) -> bool {
        let (ours, theirs) = (cx.race_stats(self.owner), cx.race_stats(enemy));
        let range = ours.intelligence.weapon_range;
        let enemy_range = theirs.intelligence.weapon_range;
        let seeks_from_afar = enemy_range >= LONG_RANGE_WEAPON
            && theirs.ship_info.ship_flags & SEEKING_WEAPON as u16 != 0;
        let outclassed = ours.characteristics.max_thrust < theirs.characteristics.max_thrust
            && range < enemy_range;
        range < LONG_RANGE_WEAPON && (range <= CLOSE_RANGE_WEAPON || seeks_from_afar || outclassed)
    }

    fn consider_neutral(&mut self, contact: &Contact) {
        if contact.subject.flags & FINITE_LIFE as u16 != 0 {
            return;
        }
        let which_turn = contact.turns();
        if which_turn < self.concerns[NEUTRAL].which_turn {
            self.concerns[NEUTRAL] = Concern {
                object: Some(contact.id),
                which_turn,
                movement: MOVEMENT_STATE_PURSUE,
                facing: contact.subject.velocity.travel_angle,
            };
        }
    }

    fn consider_weapon(&mut self, cx: &mut Cx<'_>, contact: &Contact) {
        let weapon = &contact.subject;
        let (which_turn, movement) = if seeks(cx, contact) {
            (self.seeker_turns(cx, contact), MOVEMENT_STATE_ENTICE)
        } else if cx.pick_ship(self.owner).control & AWESOME_RATING != 0 {
            let margin = (40 << ONE_SHIFT) as u16;
            (
                plot_intercept(cx, weapon, &self.ship, weapon.life, margin),
                MOVEMENT_STATE_AVOID,
            )
        } else {
            return;
        };
        let current = self.concerns[ENEMY_WEAPON].which_turn;
        if which_turn > 0
            && (which_turn < current || (which_turn == current && movement == MOVEMENT_STATE_AVOID))
        {
            self.concerns[ENEMY_WEAPON] = Concern {
                object: Some(contact.id),
                which_turn,
                movement,
                facing: weapon.velocity.travel_angle,
            };
        }
    }

    /// The turns until a seeking weapon arrives, or 0 when it is no threat.
    fn seeker_turns(&self, cx: &Cx<'_>, contact: &Contact) -> u16 {
        let weapon = &contact.subject;
        let stats = cx.race_stats(self.owner);
        let outrun = weapon.flags & (FINITE_LIFE | CREW_OBJECT) as u16 == 0
            && stats.characteristics.max_thrust > (8 << ONE_SHIFT) as u16;
        let off_course = normalize_angle(
            i32::from(weapon.velocity.travel_angle) - i32::from(contact.angle_to_ship())
                + i32::from(QUADRANT),
        ) > i32::from(HALF_CIRCLE);
        if outrun || off_course {
            return 0;
        }
        let agile = stats.intelligence.maneuverability > MEDIUM_SHIP as u16;
        let limit = if agile && !self.ultra { 8 } else { 16 };
        let turns = contact.turns().max(1);
        if turns > limit {
            0
        } else {
            turns
        }
    }

    fn consider_crew(&mut self, cx: &Cx<'_>, contact: &Contact) {
        let which_turn = contact.turns().max(1);
        let enemy_turns = self.concerns[ENEMY_SHIP].which_turn;
        if which_turn < self.concerns[CREW].which_turn
            && (enemy_turns > 32
                || (enemy_turns > 8 && Some(cx.ship_element(self.owner)) == contact.subject.target))
        {
            self.concerns[CREW] = Concern {
                object: Some(contact.id),
                which_turn,
                movement: MOVEMENT_STATE_PURSUE,
                facing: 0,
            };
        }
    }
}

/// Whether an enemy's weapon or special homes in on its target.
fn seeks(cx: &Cx<'_>, contact: &Contact) -> bool {
    let enemy = cx.owner(contact.id);
    let flags = cx.race_stats(enemy).ship_info.ship_flags;
    let special = contact.subject.next.image.frames == cx.ship_frame_set(enemy, 2);
    let homing = if special {
        SEEKING_SPECIAL
    } else {
        SEEKING_WEAPON
    };
    flags & homing as u16 != 0
}
