//! Turning and thrusting toward, around or away from one concern.

use super::{
    ai_arctan, is_crew_preprocess, subject_owner, wrapped_offset, CLOSE_RANGE_WEAPON, FAST_SHIP,
    LONG_RANGE_WEAPON,
};
use crate::battle::ai_constants::*;
use crate::battle::flags::*;
use crate::battle::intercept::{next_velocity, plot_intercept};
use crate::battle::{Concern, Cx, ShipId, Subject};
use crate::math::battle_types::{HALF_CIRCLE, OCTANT, QUADRANT};
use crate::math::velocity::VelocityDesc;
use crate::math::{angle_to_facing, facing_to_angle, normalize_angle, normalize_facing};

#[inline]
fn break_opposite_facing_tie(delta: u16, random: impl FnOnce() -> u32) -> u16 {
    let jitter = angle_to_facing((OCTANT >> 1) as i32);
    normalize_facing(i32::from(delta) + if random() & 1 != 0 { jitter } else { -jitter })
}

fn turn_ship(cx: &mut Cx<'_>, ship: &mut Subject, angle: u16) {
    let starship = subject_owner(ship);
    let facing = cx.ship_state(starship).facing;
    let mut delta = normalize_facing(angle_to_facing(i32::from(angle)) - i32::from(facing));
    if delta == 0 {
        return;
    }
    if delta == angle_to_facing(HALF_CIRCLE as i32) as u16 {
        delta = break_opposite_facing_tie(delta, || cx.random());
    }
    let mut f = i32::from(facing);
    if delta < angle_to_facing(HALF_CIRCLE as i32) as u16 {
        cx.ship_state_mut(starship).input |= RIGHT as u8;
        f += 1;
        ship.next.image.frame = cx.advance_frame(ship.current.image.frame.view());
    } else {
        cx.ship_state_mut(starship).input |= LEFT as u8;
        f -= 1;
        ship.next.image.frame = cx.retreat_frame(ship.current.image.frame.view());
    }
    cx.ship_state_mut(starship).facing = normalize_facing(f);
}

/// Whether thrusting now moves the ship along `angle`.
fn thrust_helps(cx: &Cx<'_>, ship: &Subject, angle: u16) -> bool {
    let state = cx.ship_state(subject_owner(ship));
    if state.input & THRUST as u8 != 0 {
        return true;
    }
    let course = angle_to_facing(i32::from(angle));
    let travel = angle_to_facing(i32::from(ship.velocity.travel_angle));
    let at_cap = state.status & (SHIP_AT_MAX_SPEED | SHIP_BEYOND_MAX_SPEED) as u16 != 0;
    if normalize_facing(course - travel) == 0
        && at_cap
        && state.status & SHIP_IN_GRAVITY_WELL as u16 == 0
    {
        return false;
    }
    let ahead = angle_to_facing(QUADRANT as i32);
    let off = normalize_facing(course - i32::from(state.facing) + ahead);
    off == ahead as u16
        || (state.status & SHIP_BEYOND_MAX_SPEED as u16 != 0
            && off <= angle_to_facing(HALF_CIRCLE as i32) as u16)
}

fn thrust_ship(cx: &mut Cx<'_>, ship: &mut Subject, angle: u16) {
    if !thrust_helps(cx, ship, angle) {
        return;
    }
    let starship = subject_owner(ship);
    let characteristics = cx.race_stats(starship).characteristics;
    crate::battle::motion::thrust(
        &mut ship.velocity,
        cx.ship_state(starship).facing,
        cx.ship_state(starship).status,
        characteristics.thrust_increment,
        characteristics.max_thrust,
    );
    cx.ship_state_mut(starship).input |= THRUST as u8;
}

/// The controls the ship may use this frame.
struct Maneuver {
    turn: bool,
    thrust: bool,
}

impl Maneuver {
    fn steer(&self, cx: &mut Cx<'_>, ship: &mut Subject, angle: u16) {
        if self.turn {
            turn_ship(cx, ship, angle);
        }
        if self.thrust {
            thrust_ship(cx, ship, angle);
        }
    }
}

fn heading(cx: &Cx<'_>, ship: ShipId) -> u16 {
    facing_to_angle(i32::from(cx.ship_state(ship).facing)) as u16
}

/// Whether `a` lies within `spread` of `b` on either side.
fn within(a: u16, b: u16, spread: u16) -> bool {
    normalize_angle(i32::from(a) - i32::from(b) + i32::from(spread)) <= i32::from(spread << 1)
}

/// Where the ship and the object of its concern are heading.
struct Course {
    ship_velocity: VelocityDesc,
    other_velocity: VelocityDesc,
    ship_step: (i16, i16),
    other_step: (i16, i16),
    toward: u16,
    away: u16,
}

impl Course {
    /// Projects both `turns` ahead and leaves the ship's projection in
    /// `ship.next`.
    fn new(cx: &Cx<'_>, ship: &mut Subject, other: &Subject, turns: u16) -> Self {
        let mut ship_velocity = ship.velocity;
        let mut other_velocity = other.velocity;
        let ship_step = next_velocity(&mut ship_velocity, turns);
        ship.next.location.x = ship.current.location.x.wrapping_add(ship_step.0);
        ship.next.location.y = ship.current.location.y.wrapping_add(ship_step.1);
        let other_step = next_velocity(&mut other_velocity, turns);
        let at = other.current.location;
        let (dx, dy) = wrapped_offset(
            cx,
            at.x.wrapping_add(other_step.0)
                .wrapping_sub(ship.next.location.x),
            at.y.wrapping_add(other_step.1)
                .wrapping_sub(ship.next.location.y),
        );
        let toward = ai_arctan(dx, dy);
        Self {
            ship_velocity,
            other_velocity,
            ship_step,
            other_step,
            toward,
            away: normalize_angle(i32::from(toward) + HALF_CIRCLE as i32) as u16,
        }
    }

    fn other_moves(&self) -> bool {
        self.other_step != (0, 0)
    }

    /// Whether the ship sits in the arc of a weapon firing along `side`, on an
    /// enemy moving away from that side to within `spread`.
    fn in_line_of_fire(&self, side: u16, spread: u16) -> bool {
        let backward = self.other_velocity.travel_angle.wrapping_add(HALF_CIRCLE);
        within(self.away, side, OCTANT) && self.other_moves() && within(backward, side, spread)
    }
}

/// The angles along which an enemy facing `facing` can fire.
fn firing_angles(flags: u16, facing: u16) -> impl Iterator<Item = u16> {
    [FIRES_FORE, FIRES_RIGHT, FIRES_AFT, FIRES_LEFT]
        .into_iter()
        .zip(0u16..)
        .filter(move |(side, _)| flags & *side as u16 != 0)
        .map(move |(_, turns)| facing.wrapping_add(turns * QUADRANT))
}

fn concern_subject(cx: &Cx<'_>, eval: &Concern) -> Subject {
    let object = eval.object.unwrap_or_else(|| panic!("AI object missing"));
    cx.weapon_origin(object)
}

pub(super) fn pursue(cx: &mut Cx<'_>, ship: &mut Subject, eval: &Concern) {
    let other = concern_subject(cx, eval);
    let course = Course::new(cx, ship, &other, eval.which_turn);
    let maneuver = Maneuver {
        turn: ship.turn == 0,
        thrust: ship.thrust == 0
            && (other.flags & PLAYER_SHIP as u16 != 0
                || other.player == ship.player
                || is_crew_preprocess(&other)),
    };
    let enemy_ship = other.flags & PLAYER_SHIP as u16 != 0 && other.mass <= MAX_SHIP_MASS as u8;
    let angle = if enemy_ship && breaks_off(cx, subject_owner(ship), &other, eval, &course) {
        course.away
    } else {
        course.toward
    };
    maneuver.steer(cx, ship, angle);
}

/// Whether chasing this enemy ship would run into its fire or never catch it.
fn breaks_off(cx: &Cx<'_>, us: ShipId, other: &Subject, eval: &Concern, course: &Course) -> bool {
    let enemy = subject_owner(other);
    let (ours, theirs) = (cx.race_stats(us), cx.race_stats(enemy));
    let distant = eval.which_turn >= 24;
    let outranges = ours.intelligence.maneuverability >= FAST_SHIP
        && ours.intelligence.weapon_range > CLOSE_RANGE_WEAPON;
    let outrun = u32::from(ours.characteristics.max_thrust) * 2 / 3
        < u32::from(theirs.characteristics.max_thrust)
        || cx.ship_state(enemy).status & SHIP_BEYOND_MAX_SPEED as u16 != 0;
    if !(outranges || distant && outrun) {
        return false;
    }
    let flags = theirs.ship_info.ship_flags;
    if ours.intelligence.maneuverability >= MEDIUM_SHIP as u16
        && firing_angles(flags, eval.facing)
            .any(|side| course.in_line_of_fire(side, OCTANT + (OCTANT >> 1)))
    {
        return true;
    }
    let escaping = course.other_velocity.travel_angle;
    if !(distant && course.other_moves() && within(course.toward, escaping, OCTANT)) {
        return false;
    }
    let status = cx.ship_state(us).status;
    let at_full_speed =
        status & SHIP_AT_MAX_SPEED as u16 != 0 && status & SHIP_BEYOND_MAX_SPEED as u16 == 0;
    let trailing = within(escaping, course.ship_velocity.travel_angle, OCTANT)
        && (at_full_speed || flags & DONT_CHASE as u16 != 0);
    trailing || within(course.away, heading(cx, us), OCTANT)
}

pub(super) fn entice(cx: &mut Cx<'_>, ship: &mut Subject, eval: &Concern) {
    let other = concern_subject(cx, eval);
    let course = Course::new(cx, ship, &other, eval.which_turn);
    let mut maneuver = Maneuver {
        turn: ship.turn == 0,
        thrust: ship.thrust == 0,
    };
    let angle = if eval.movement == MOVEMENT_STATE_AVOID {
        dodge(cx, subject_owner(ship), eval, &course)
    } else if u16::from(other.mass) > (MAX_SHIP_MASS * 10) as u16 {
        skirt_planet(cx, ship, &course, &mut maneuver)
    } else {
        keep_range(cx, ship, &other, eval, &course, &mut maneuver)
    };
    maneuver.steer(cx, ship, angle);
}

/// The angle that sidesteps something travelling along `eval.facing`.
fn dodge(cx: &mut Cx<'_>, ship: ShipId, eval: &Concern, course: &Course) -> u16 {
    let relative = |angle: u16| normalize_angle(i32::from(angle) - i32::from(eval.facing)) as u16;
    let side = relative(course.away);
    let right = if normalize_facing(angle_to_facing(i32::from(side))) != 0 {
        side <= HALF_CIRCLE
    } else {
        let side = relative(heading(cx, ship));
        if side & (HALF_CIRCLE - 1) == 0 {
            cx.random() & 1 != 0
        } else {
            side < HALF_CIRCLE
        }
    };
    let angle = if right {
        eval.facing.wrapping_add(QUADRANT).wrapping_sub(OCTANT / 2)
    } else {
        eval.facing.wrapping_sub(QUADRANT).wrapping_add(OCTANT / 2)
    };
    normalize_angle(i32::from(angle)) as u16
}

/// The angle that takes the ship past a planet, using its pull when it can.
fn skirt_planet(cx: &Cx<'_>, ship: &Subject, course: &Course, maneuver: &mut Maneuver) -> u16 {
    let owner = subject_owner(ship);
    let travel = ai_arctan(
        course.ship_step.0.wrapping_sub(course.other_step.0),
        course.ship_step.1.wrapping_sub(course.other_step.1),
    );
    let facings = |angle: u16| angle_to_facing(i32::from(angle)) as u16;
    let planet_facing = normalize_facing(angle_to_facing(i32::from(course.toward)));
    let cone = normalize_facing(
        i32::from(planet_facing) - i32::from(cx.ship_state(owner).facing)
            + angle_to_facing(QUADRANT as i32),
    );
    if gains_speed_slowly(cx, owner) {
        maneuver.thrust = false;
    }
    if cone > facings(HALF_CIRCLE) {
        return course.toward;
    }
    if cone == facings(QUADRANT)
        && normalize_facing(angle_to_facing(i32::from(travel))) != planet_facing
    {
        return travel;
    }
    let near_edge = cone < facings(OCTANT) || cone > facings(HALF_CIRCLE - OCTANT);
    if cone != 0 && cone != facings(HALF_CIRCLE) && (maneuver.thrust || !near_edge) {
        return course.away;
    }
    if ship.thrust == 0 {
        maneuver.thrust = true;
    }
    let heading = heading(cx, owner);
    if within(heading, travel, QUADRANT) {
        heading
    } else {
        travel
    }
}

fn gains_speed_slowly(cx: &Cx<'_>, ship: ShipId) -> bool {
    let characteristics = cx.race_stats(ship).characteristics;
    characteristics.thrust_increment != characteristics.max_thrust
}

/// The angle that keeps an enemy within our range and us out of its fire.
fn keep_range(
    cx: &mut Cx<'_>,
    ship: &mut Subject,
    other: &Subject,
    eval: &Concern,
    course: &Course,
    maneuver: &mut Maneuver,
) -> u16 {
    let owner = subject_owner(ship);
    let stats = cx.race_stats(owner);
    let range = stats.intelligence.weapon_range;
    let mut side = eval.facing;
    if other.flags & PLAYER_SHIP as u16 != 0 {
        let theirs = cx.race_stats(subject_owner(other));
        let mut exposed = false;
        for armed in firing_angles(theirs.ship_info.ship_flags, eval.facing) {
            side = armed;
            exposed = course.in_line_of_fire(side, OCTANT);
            if exposed {
                break;
            }
        }
        if exposed && range < LONG_RANGE_WEAPON && eval.which_turn <= 32 {
            return course.away;
        }
        if eval.which_turn <= 8
            && stats.characteristics.max_thrust <= theirs.characteristics.max_thrust
        {
            return course.toward;
        }
    }
    let at_speed =
        cx.ship_state(owner).status & (SHIP_AT_MAX_SPEED | SHIP_BEYOND_MAX_SPEED) as u16 != 0;
    if !at_speed && plot_intercept(cx, ship, other, 40, CLOSE_RANGE_WEAPON << 1) != 0 {
        let heading = heading(cx, owner);
        return if within(course.toward, heading, OCTANT) || !within(course.away, side, OCTANT) {
            course.away
        } else {
            heading
        };
    }
    let contact = plot_intercept(cx, ship, other, 10, range.wrapping_sub(range >> 2));
    if contact == 0 {
        return course.toward;
    }
    let slow = gains_speed_slowly(cx, owner);
    let drift = ai_arctan(course.ship_step.0, course.ship_step.1);
    if slow
        && at_speed
        && (within(course.away, drift, OCTANT + 2)
            || plot_intercept(cx, ship, other, 30, CLOSE_RANGE_WEAPON << 1) == 0)
    {
        maneuver.thrust = false;
        return course.toward;
    }
    if contact != 1 && !slow {
        return course.toward;
    }
    if maneuver.turn {
        turn_ship(cx, ship, course.away);
        maneuver.turn = false;
    }
    if within(course.toward, drift, OCTANT + 2) {
        heading(cx, owner)
    } else {
        course.away
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposite_heading_tie_uses_c_jitter_and_consumes_one_random_value() {
        let opposite = angle_to_facing(HALF_CIRCLE as i32) as u16;
        let mut calls = 0;
        assert_eq!(
            break_opposite_facing_tie(opposite, || {
                calls += 1;
                0
            }),
            7
        );
        assert_eq!(calls, 1);
        assert_eq!(break_opposite_facing_tie(opposite, || 1), 9);
    }
}
