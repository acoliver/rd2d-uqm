//! The Orz marines: flying to a ship, boarding it and fighting its crew.

use crate::ships::native::{angle_to_facing, cosine, facing_to_angle, normalize_facing, sine};
use uqm_engine::battle::ai_constants::{IGNORE_SIMILAR, MAX_SHIP_MASS};
use uqm_engine::battle::flags::{
    APPEARING, CHANGING, COLLISION, CREW_OBJECT, DISAPPEARING, FINITE_LIFE, NEUTRAL_PLAYER_NUM,
    NONSOLID, NORMAL_LIFE, PLAYER_SHIP, POINT_PRIMITIVE, PRE_PROCESS, SHIP_AT_MAX_SPEED,
    SHIP_BEYOND_MAX_SPEED, SHIP_IN_GRAVITY_WELL,
};
use uqm_engine::battle::{
    CollisionHook, Cx, ElementHook, ElementId, ShipId, EMPTY_PRIMITIVE, STAMP_PRIMITIVE,
};
use uqm_engine::graphics::geometry::{Color, Point};
use uqm_engine::math;
use uqm_engine::math::battle_types::{HALF_CIRCLE, OCTANT, ONE_SHIFT, QUADRANT};

const MODIFY_SWAP: u8 = 1 << 1;
// The cast in element.h prevents bindgen from emitting this macro.
const GRAVITY_THRESHOLD: u16 = 255;
pub(super) const MAX_MARINES: u8 = 8;
pub(super) const MARINE_PREPROCESS: ElementHook = ElementHook::new(
    "ships::races::orz_native::marine_preprocess",
    marine_preprocess,
);
pub(in crate::ships::races) const INTRUDER_PREPROCESS: ElementHook = ElementHook::new(
    "ships::races::orz_native::intruder_preprocess",
    intruder_preprocess,
);
pub(in crate::ships::races) const MARINE_COLLISION: CollisionHook = CollisionHook::new(
    "ships::races::orz_native::marine_collision",
    marine_collision,
);
const MARINE_WAIT: u8 = 12;
const MARINE_MAX_THRUST: u16 = 32;
const MARINE_THRUST_INCREMENT: u16 = 8;
const ION_LIFE: u8 = 1;

const fn color(r: u8, g: u8, b: u8) -> Color {
    Color {
        r: (r << 3) | (r >> 2),
        g: (g << 3) | (g >> 2),
        b: (b << 3) | (b >> 2),
        a: 255,
    }
}

const ION_COLORS: [Color; 5] = [
    color(0x1f, 0x15, 0),
    color(0x1f, 0x0e, 0),
    color(0x1f, 0x03, 0),
    color(0x1b, 0, 0),
    color(0x13, 0, 0),
];

// SIZE assignments happen both before and after the C WRAP_DELTA macros.
fn wrapped_deltas(cx: &Cx<'_>, a: ElementId, b: ElementId) -> (i16, i16) {
    let dx = (i32::from(cx.element(a).current.location.x)
        - i32::from(cx.element(b).current.location.x)) as i16;
    let dy = (i32::from(cx.element(a).current.location.y)
        - i32::from(cx.element(b).current.location.y)) as i16;
    (
        math::wrap_delta(dx, ((cx.screen_dimensions().0 - 64) << ONE_SHIFT) << 3),
        math::wrap_delta(dy, (cx.screen_dimensions().1 << ONE_SHIFT) << 3),
    )
}

pub(super) fn count_marines(cx: &Cx<'_>, ss: ShipId, find_spot: bool) -> u8 {
    let mut id_use = [0u8; MAX_MARINES as usize];
    let mut count = 0u8;
    let mut h = cx.elements().tail();
    while let Some(entry) = h {
        let e = entry;
        let mut next = cx.elements().pred(e);
        if cx.element(e).current.image.frames == cx.ship_frame_set(ss, 2)
            && cx.element(e).life != 0
            && cx.element(e).flags & (FINITE_LIFE | DISAPPEARING) as u16 == 0
        {
            if cx.element(e).flags & NONSOLID as u16 != 0 {
                id_use[cx.element(e).turn as usize] = 1;
            }
            count = count.wrapping_add(1);
            if count == MAX_MARINES {
                next = None;
            }
        }
        h = next;
    }
    if find_spot {
        count = 0;
        while id_use[count as usize] != 0 {
            count = count.wrapping_add(1);
        }
    }
    count
}

pub fn ion_preprocess(cx: &mut Cx<'_>, e: ElementId) {
    cx.element_mut(e).color_cycle = cx.element(e).color_cycle.wrapping_add(1);
    if usize::from(cx.element(e).color_cycle) != ION_COLORS.len() {
        cx.element_mut(e).life = u16::from(cx.element(e).thrust);
        cx.primitive_style_mut(e).color = ION_COLORS[usize::from(cx.element(e).color_cycle)];
        cx.element_mut(e).flags &= !(DISAPPEARING as u16);
        cx.element_mut(e).flags |= CHANGING as u16;
    }
}

fn silhouette(
    cx: &mut Cx<'_>,
    ship: ElementId,
    marine: ElementId,
    frame: uqm_engine::battle::views::FrameSelection,
    flags: u8,
) {
    let origin = Point {
        x: (16 + i32::from(cx.element(marine).turn & 3) * 9) as i16,
        y: (14 + i32::from(cx.element(marine).turn >> 2) * 11) as i16,
    };
    cx.silhouette_at(ship, origin, frame, flags);
}

fn owner_departed(cx: &Cx<'_>, owner: ElementId) -> bool {
    let owner = cx.element(owner);
    owner.hits == 0
        && owner.life == 1
        && owner.flags & (FINITE_LIFE | NONSOLID) as u16 == (FINITE_LIFE | NONSOLID) as u16
}

pub fn intruder_preprocess(cx: &mut Cx<'_>, e: ElementId) {
    let ss = cx.owner(e);
    let owner = cx.ship_element(ss);
    if owner_departed(cx, owner) {
        cx.element_mut(e).life = 0;
        cx.element_mut(e).flags |= DISAPPEARING as u16;
    }
    if cx.element(e).thrust != 0 {
        cx.element_mut(e).thrust -= 1;
    }
    let aboard = match enemy_ship(cx, e) {
        Some(ship) => fight_aboard(cx, e, ss, ship),
        None => false,
    };
    if !aboard && cx.element(e).life != 0 {
        cx.element_mut(e).flags &= !(NONSOLID as u16);
        cx.element_mut(e).flags |= (CHANGING | CREW_OBJECT) as u16;
        cx.primitive_style_mut(e).kind = STAMP_PRIMITIVE;
        let frame = cx.absolute_frame(cx.ship_frame(ss, 2), 21);
        cx.set_frame(e, false, frame.clone());
        cx.set_frame(e, true, frame);
        cx.element_mut(e).thrust = 0;
        cx.element_mut(e).turn = (normalize_facing(i32::from(cx.random() as u8)) << 4) as u8;
        cx.element_mut(e).pre = Some(MARINE_PREPROCESS);
    }
}

fn enemy_ship(cx: &Cx<'_>, e: ElementId) -> Option<ElementId> {
    let mut h = cx.elements().head();
    while let Some(ship) = h {
        if cx.element(ship).flags & PLAYER_SHIP as u16 != 0
            && cx.element(ship).player != cx.element(e).player
        {
            return Some(ship);
        }
        h = cx.elements().succ(ship);
    }
    None
}

/// Returns false when the marine was already dead or had no ship left to fight in.
fn fight_aboard(cx: &mut Cx<'_>, e: ElementId, ss: ShipId, ship: ElementId) -> bool {
    if cx.element(e).thrust == MARINE_WAIT {
        cx.element_mut(e).thrust -= 1;
        let frame = cx.element_frame_set_first(e, true);
        let frame = cx.absolute_frame(frame, cx.frame_count(frame).wrapping_sub(2));
        silhouette(cx, ship, e, frame, 0);
    }
    cx.element_mut(e).next.location = cx.element(ship).next.location;
    if cx.element(ship).hits == 0 || cx.element(e).life == 0 {
        silhouette(cx, ship, e, cx.element(e).next.image.frame, MODIFY_SWAP);
        return false;
    }
    if cx.element(e).thrust != 0 {
        return true;
    }
    cx.element_mut(e).thrust = MARINE_WAIT;
    let randval = cx.random() as u8;
    if u16::from(randval) < 0x100 / 16 {
        cx.element_mut(e).life = 0;
        cx.element_mut(e).flags |= DISAPPEARING as u16;
        cx.process_ship_sound(ss, 4, e);
        silhouette(cx, ship, e, cx.element(e).next.image.frame, MODIFY_SWAP);
    } else if u16::from(randval) < 0x100 / 2 + 0x100 / 16 {
        if !cx.delta_crew(ship, -1) {
            cx.element_mut(ship).life = 0;
        }
        cx.element_mut(e).thrust = cx.element(e).thrust.wrapping_add(1);
        let frame = cx.element_frame_set_first(e, true);
        let frame = cx.absolute_frame(frame, cx.frame_count(frame).wrapping_sub(1));
        silhouette(cx, ship, e, frame, 0);
        cx.process_ship_sound(ss, 3, e);
    }
    true
}

fn spawn_marine_ion_trail(cx: &mut Cx<'_>, e: ElementId, ss: ShipId, facing: u16) {
    if let Some(ion) = cx.alloc_element() {
        let angle = (facing_to_angle(i32::from(facing)) + HALF_CIRCLE as i32) as u16;
        cx.insert_before(ion, cx.elements().head());
        cx.element_mut(ion).player = NEUTRAL_PLAYER_NUM as i16;
        cx.element_mut(ion).flags = (APPEARING | FINITE_LIFE | NONSOLID) as u16;
        cx.element_mut(ion).thrust = ION_LIFE;
        cx.element_mut(ion).life = u16::from(ION_LIFE);
        cx.primitive_style_mut(ion).kind = POINT_PRIMITIVE;
        cx.primitive_style_mut(ion).color = ION_COLORS[0];
        cx.element_mut(ion).color_cycle = 0;
        cx.element_mut(ion).current.location = cx.element(e).current.location;
        cx.element_mut(ion).current.location.x = (i32::from(cx.element(ion).current.location.x)
            + i32::from(cosine(i32::from(angle), 2 << ONE_SHIFT)))
            as i16;
        cx.element_mut(ion).current.location.y = (i32::from(cx.element(ion).current.location.y)
            + i32::from(sine(i32::from(angle), 2 << ONE_SHIFT)))
            as i16;
        cx.element_mut(ion).death = Some(ElementHook::new(
            "ships::races::orz_native::ion_preprocess",
            ion_preprocess,
        ));
        cx.set_parent(ion, Some(ss));
        cx.copy_current_to_next(ion);
        cx.element_mut(ion).life -= 1;
        cx.element_mut(ion).flags |= PRE_PROCESS as u16;
    }
}

pub fn marine_preprocess(cx: &mut Cx<'_>, e: ElementId) {
    let ss = cx.owner(e);
    let ship = cx.ship_element(ss);
    if owner_departed(cx, ship) {
        cx.element_mut(e).life = 0;
        cx.element_mut(e).flags |= (DISAPPEARING | NONSOLID) as u16;
        cx.element_mut(e).turn = 1;
    }
    if cx.element(e).turn & 0xf != 0 {
        cx.element_mut(e).turn -= 1;
        return;
    }
    cx.element_mut(e).thrust &= !((SHIP_IN_GRAVITY_WELL >> 6) as u8);
    let (target, planet_facing) = marine_target(cx, e);
    let facing = u16::from(cx.element(e).turn >> 4);
    let (facing, delta) = match target {
        None => (facing, -1),
        Some(planet) if u32::from(cx.element(planet).mass) > MAX_SHIP_MASS * 10 => {
            turn_from_planet(cx, planet_facing, facing)
        }
        Some(ship) => turn_to_ship(cx, e, ss, ship, facing),
    };
    cx.element_mut(e).turn = (normalize_facing(i32::from(facing)) << 4) as u8;
    if delta == 0
        || (cx.element(e).thrust & (SHIP_BEYOND_MAX_SPEED >> 6) as u8 != 0
            && cx.element(e).thrust & (SHIP_IN_GRAVITY_WELL >> 6) as u8 == 0)
    {
        thrust_marine(cx, e, ss, facing, delta);
    }
}

/// Picks what the marine steers by, with the facing towards the last planet in range.
fn marine_target(cx: &mut Cx<'_>, e: ElementId) -> (Option<ElementId>, u16) {
    let mut pfacing: u16 = 0;
    let mut target = None;
    let mut h = cx.elements().head();
    while let Some(entry) = h {
        let object = entry;
        let mut next = cx.elements().succ(object);
        if u32::from(cx.element(object).mass) > MAX_SHIP_MASS * 10 {
            let (dx, dy) = wrapped_deltas(cx, object, e);
            if i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy)
                <= i64::from((GRAVITY_THRESHOLD as i32) << ONE_SHIFT).pow(2)
            {
                pfacing = angle_to_facing(i32::from(math::arctan(dx, dy))) as u16;
                let delta = normalize_facing(
                    i32::from(pfacing)
                        - angle_to_facing(i32::from(cx.element(e).velocity.travel_angle))
                        + angle_to_facing(OCTANT as i32),
                ) as i16;
                if i32::from(delta) <= angle_to_facing(QUADRANT as i32) {
                    target = Some(entry);
                    next = None;
                }
                cx.element_mut(e).thrust |= (SHIP_IN_GRAVITY_WELL >> 6) as u8;
            }
        } else if cx.element(object).flags & PLAYER_SHIP as u16 != 0
            && cx.element(object).hits != 0
            && !cx.object_cloaked(object)
        {
            if cx.element(object).player != cx.element(e).player {
                if cx.element(e).flags & IGNORE_SIMILAR as u16 != 0 {
                    target = Some(entry);
                }
            } else if target.is_none() {
                target = Some(entry);
            }
        }
        h = next;
    }
    (target, pfacing)
}

fn turn_from_planet(cx: &mut Cx<'_>, pfacing: u16, mut facing: u16) -> (u16, i16) {
    let mut delta =
        normalize_facing(i32::from(pfacing) - i32::from(facing) + angle_to_facing(OCTANT as i32))
            as i16;
    if i32::from(delta) > angle_to_facing(QUADRANT as i32) {
        delta = 0;
    } else if i32::from(delta) == angle_to_facing(OCTANT as i32) {
        facing = (i32::from(facing) + (((cx.random() as i16 & 1) as i32) << 1) - 1) as u16;
    } else if i32::from(delta) < angle_to_facing(OCTANT as i32) {
        facing = facing.wrapping_add(1);
    } else {
        facing = facing.wrapping_sub(1);
    }
    (facing, delta)
}

fn turn_to_ship(
    cx: &mut Cx<'_>,
    e: ElementId,
    ss: ShipId,
    object: ElementId,
    mut facing: u16,
) -> (u16, i16) {
    let (dx, dy) = wrapped_deltas(cx, object, e);
    if cx.element(object).player == cx.element(e).player
        && cx.element(e).flags & IGNORE_SIMILAR as u16 != 0
    {
        cx.set_frame(e, true, cx.absolute_frame(cx.ship_frame(ss, 2), 21));
        cx.element_mut(e).flags &= !(IGNORE_SIMILAR as u16);
        cx.element_mut(e).flags |= CHANGING as u16;
    }
    let mut frames =
        (math::square_root((i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy)) as u32)
            >> 6) as u16;
    if frames == 0 {
        frames = 1;
    }
    let mut velocity = cx.element(object).velocity;
    let (vx, vy) = velocity.get_next_components(frames);
    let dx = (i32::from(cx.element(object).current.location.x) + i32::from(vx as i16)
        - i32::from(cx.element(e).current.location.x)) as i16;
    let dy = (i32::from(cx.element(object).current.location.y) + i32::from(vy as i16)
        - i32::from(cx.element(e).current.location.y)) as i16;
    let delta =
        normalize_facing(angle_to_facing(i32::from(math::arctan(dx, dy))) - i32::from(facing))
            as i16;
    if delta > 0 {
        if i32::from(delta) == angle_to_facing(HALF_CIRCLE as i32) {
            facing = (i32::from(facing) + (((cx.random() as u8 & 1) as i32) << 1) - 1) as u16;
        } else if i32::from(delta) < angle_to_facing(HALF_CIRCLE as i32) {
            facing = facing.wrapping_add(1);
        } else {
            facing = facing.wrapping_sub(1);
        }
    }
    (facing, delta)
}

fn thrust_marine(cx: &mut Cx<'_>, e: ElementId, ss: ShipId, facing: u16, delta: i16) {
    let old_facing = cx.ship_state(ss).facing;
    let old_status = cx.ship_state(ss).status;
    let old_increment = cx.race_stats(ss).characteristics.thrust_increment;
    let old_thrust = cx.race_stats(ss).characteristics.max_thrust;
    cx.ship_state_mut(ss).facing = facing;
    cx.ship_state_mut(ss).status = u16::from(cx.element(e).thrust) << 6;
    cx.race_stats_mut(ss).characteristics.thrust_increment = MARINE_THRUST_INCREMENT;
    cx.race_stats_mut(ss).characteristics.max_thrust = MARINE_MAX_THRUST;
    let thrust_status = cx.apply_inertial_thrust(e);
    cx.race_stats_mut(ss).characteristics.max_thrust = old_thrust;
    cx.race_stats_mut(ss).characteristics.thrust_increment = old_increment;
    cx.ship_state_mut(ss).status = old_status;
    cx.ship_state_mut(ss).facing = old_facing;
    if cx.element(e).thrust & (SHIP_IN_GRAVITY_WELL >> 6) as u8 != 0
        || delta != 0
        || thrust_status & (SHIP_AT_MAX_SPEED | SHIP_BEYOND_MAX_SPEED) as u16 == 0
    {
        spawn_marine_ion_trail(cx, e, ss, facing);
    }
    cx.element_mut(e).thrust = (thrust_status >> 6) as u8;
}

pub fn marine_collision(
    cx: &mut Cx<'_>,
    a: ElementId,
    _pa: &mut Point,
    b: ElementId,
    _pb: &mut Point,
) {
    if cx.element(a).life == 0
        || cx.element(a).flags & (NONSOLID | COLLISION) as u16 != 0
        || cx.element(b).flags & FINITE_LIFE as u16 != 0
    {
        return;
    }
    if cx.element(a).player != cx.element(b).player {
        cx.element_mut(a).turn = 5 | (cx.element(a).turn & 0xf0);
        cx.element_mut(a).thrust &= !(((SHIP_AT_MAX_SPEED | SHIP_BEYOND_MAX_SPEED) >> 6) as u8);
        cx.element_mut(a).flags |= COLLISION as u16;
    }
    if u32::from(cx.element(b).mass) > MAX_SHIP_MASS * 10 {
        cx.element_mut(a).flags |= (NONSOLID | FINITE_LIFE) as u16;
        cx.element_mut(a).hits = 0;
        cx.element_mut(a).life = 0;
    } else if cx.element(b).flags & PLAYER_SHIP as u16 != 0
        && (cx.element(b).flags & FINITE_LIFE as u16 != 0
            || u32::from(cx.element(b).life) == NORMAL_LIFE)
    {
        cx.element_mut(b).flags &= !(COLLISION as u16);
        if cx.element(a).flags & COLLISION as u16 == 0 {
            cx.delta_crew(b, 1);
            cx.element_mut(a).flags |= (DISAPPEARING | NONSOLID | FINITE_LIFE) as u16;
            cx.element_mut(a).hits = 0;
            cx.element_mut(a).life = 0;
        } else if cx.element(a).flags & IGNORE_SIMILAR as u16 != 0 && cx.element(b).hits != 0 {
            let ss = cx.owner(a);
            if !cx.delta_crew(b, -1) {
                cx.element_mut(b).life = 0;
            } else {
                cx.element_mut(a).turn = count_marines(cx, ss, true);
                cx.element_mut(a).thrust = MARINE_WAIT;
                cx.set_frame(
                    a,
                    true,
                    cx.absolute_frame(
                        cx.element_frame_set_first(a, true),
                        22 + u16::from(cx.element(a).turn),
                    ),
                );
                cx.element_mut(a).flags |= NONSOLID as u16;
                cx.element_mut(a).flags &= !(CREW_OBJECT as u16);
                cx.primitive_style_mut(a).kind = EMPTY_PRIMITIVE;
                cx.element_mut(a).pre = Some(INTRUDER_PREPROCESS);
                silhouette(cx, b, a, cx.element(a).next.image.frame, 0);
            }
            cx.process_ship_sound(ss, 2, b);
        }
        cx.element_mut(a).flags &= !(COLLISION as u16);
    }
}
