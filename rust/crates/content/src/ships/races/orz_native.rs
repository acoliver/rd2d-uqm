//! Orz callbacks and descriptor translated from `sc2/src/uqm/ships/orz/orz.c`.

mod marine;

pub mod engine {
    use super::marine::{count_marines, MARINE_PREPROCESS, MAX_MARINES};
    use crate::ships::native::{
        angle_to_facing, cosine, facing_to_angle, normalize_angle, normalize_facing, sine,
    };
    use uqm_engine::battle::ai_constants::{
        ENEMY_SHIP_INDEX, FIRES_AFT, FIRES_FORE, FIRES_LEFT, FIRES_RIGHT, IGNORE_SIMILAR, LEFT,
        MOVEMENT_STATE_ENTICE, POINT_DEFENSE, RIGHT, SEEKING_SPECIAL, SLOW_SHIP, SPECIAL, THRUST,
        WEAPON,
    };
    use uqm_engine::battle::flags::{
        APPEARING, CHANGING, CREW_OBJECT, FINITE_LIFE, NONSOLID, NORMAL_LIFE, POST_PROCESS,
        PRE_PROCESS, SHIP_AT_MAX_SPEED, SHIP_BEYOND_MAX_SPEED,
    };
    use uqm_engine::battle::hooks::animation_preprocess;
    use uqm_engine::battle::record::CharacteristicRecord;
    use uqm_engine::battle::views::Missile;
    use uqm_engine::battle::{
        CollisionHook, Concerns, Cx, ElementHook, ElementId, IntelligenceHook, Race, RaceTemplate,
        ShipHook, ShipId, WeaponHook, WeaponOrigin, WeaponSpawn, EMPTY_PRIMITIVE, STAMP_PRIMITIVE,
    };
    use uqm_engine::graphics::geometry::Point;
    use uqm_engine::math;
    use uqm_engine::math::battle_types::{FULL_CIRCLE, HALF_CIRCLE, OCTANT, ONE_SHIFT, QUADRANT};
    use uqm_engine::world::fleet::SPHERE_RADIUS_INCREMENT;

    pub use super::marine::{intruder_preprocess, marine_collision};
    pub(in crate::ships::races) use super::marine::{INTRUDER_PREPROCESS, MARINE_COLLISION};

    const MAX_CREW: u16 = 16;
    const MAX_ENERGY: u8 = 20;
    const MISSILE_SPEED: i16 = 30 << ONE_SHIFT;
    const MISSILE_LIFE: u16 = 12;
    const TURRET_OFFSET: i32 = 14;
    const TURRET_WAIT: u8 = 3;

    fn descriptor(_world: &mut uqm_engine::battle::World) -> uqm_engine::battle::RaceDesc {
        let mut d = RaceTemplate::default();
        d.info.ship_flags = (FIRES_FORE | SEEKING_SPECIAL) as u16;
        d.info.ship_cost = 23;
        d.info.crew_level = MAX_CREW;
        d.info.max_crew = MAX_CREW;
        d.info.energy_level = MAX_ENERGY;
        d.info.max_energy = MAX_ENERGY;
        d.resources.strings = Some(c"ship.orz.text");
        d.resources.icons = Some(c"ship.orz.icons");
        d.resources.melee_icon = Some(c"ship.orz.meleeicons");
        d.fleet_strength = (333 / SPHERE_RADIUS_INCREMENT * 2) as u16;
        d.fleet_location = Point { x: 3608, y: 2637 };
        d.characteristics = CharacteristicRecord {
            max_thrust: 35,
            thrust_increment: 5,
            energy_regeneration: 1,
            weapon_energy_cost: MAX_ENERGY / 3,
            special_energy_cost: 0,
            energy_wait: 6,
            turn_wait: 1,
            thrust_wait: 0,
            weapon_wait: 4,
            special_wait: 12,
            ship_mass: 4,
        };
        d.resources.ship = [
            Some(c"ship.orz.graphics.nemesis.large"),
            Some(c"ship.orz.graphics.nemesis.medium"),
            Some(c"ship.orz.graphics.nemesis.small"),
        ];
        d.resources.weapon = [
            Some(c"ship.orz.graphics.howitzer.large"),
            Some(c"ship.orz.graphics.howitzer.medium"),
            Some(c"ship.orz.graphics.howitzer.small"),
        ];
        d.resources.special = [
            Some(c"ship.orz.graphics.turret.large"),
            Some(c"ship.orz.graphics.turret.medium"),
            Some(c"ship.orz.graphics.turret.small"),
        ];
        d.resources.captain = Some(c"ship.orz.graphics.captain");
        d.resources.victory = Some(c"ship.orz.ditty");
        d.resources.sounds = Some(c"ship.orz.sounds");
        d.intelligence.weapon_range = (MISSILE_SPEED as i32 * MISSILE_LIFE as i32) as u16;
        d.descriptor(&ORZ)
    }

    pub static ORZ: Race = Race {
        descriptor,
        preprocess: Some(ShipHook::new(
            "ships::races::orz_native::orz_preprocess",
            orz_preprocess,
        )),
        postprocess: None,
        init_weapon: Some(WeaponHook::new(
            "ships::races::orz_native::initialize_turret_missile",
            initialize_turret_missile,
        )),
        intelligence: Some(IntelligenceHook::new(
            "ships::races::orz_native::orz_intelligence",
            orz_intelligence,
        )),
        uninit: None,
    };

    pub fn howitzer_collision(
        cx: &mut Cx<'_>,
        a: ElementId,
        pa: &mut Point,
        b: ElementId,
        pb: &mut Point,
    ) {
        if cx.element(a).player != cx.element(b).player {
            cx.weapon_collision(a, pa, b, pb);
        }
    }

    pub fn initialize_turret_missile(
        cx: &mut Cx<'_>,
        ss: ShipId,
        origin: WeaponOrigin,
    ) -> WeaponSpawn {
        let ship = cx.ship_element(ss);
        let turret = cx
            .elements()
            .succ(ship)
            .unwrap_or_else(|| panic!("Orz turret successor"));
        if cx.element(turret).turn == 0
            && cx.ship_state(ss).status & SPECIAL as u16 != 0
            && cx.ship_state(ss).status & (LEFT | RIGHT) as u16 != 0
        {
            if cx.ship_state(ss).status & RIGHT as u16 != 0 {
                cx.element_mut(turret).thrust = cx.element(turret).thrust.wrapping_add(1);
            } else {
                cx.element_mut(turret).thrust = cx.element(turret).thrust.wrapping_sub(1);
            }
            cx.element_mut(turret).turn = TURRET_WAIT + 1;
        }
        let facing = normalize_facing(
            i32::from(cx.ship_state(ss).facing) + i32::from(cx.element(turret).thrust),
        );
        let mut block = Missile {
            cx: origin.next.location.x,
            cy: origin.next.location.y,
            frames: cx.ship_frame_set(ss, 1),
            face: facing,
            index: facing,
            sender: origin.player,
            flags: IGNORE_SIMILAR as u16,
            pixoffs: TURRET_OFFSET as i16,
            speed: MISSILE_SPEED,
            hit_points: 2,
            damage: 3,
            life: MISSILE_LIFE,
            preprocess: None,
            blast_offs: 1,
        };
        let out = cx.missile(&mut block);
        if let Some(out) = out {
            cx.element_mut(out).collide = Some(CollisionHook::new(
                "ships::races::orz_native::howitzer_collision",
                howitzer_collision,
            ));
        }
        vec![out]
    }

    pub fn orz_intelligence(cx: &mut Cx<'_>, ss: ShipId, concerns: &mut Concerns) {
        let ship = cx.ship_element(ss);
        let turret = cx
            .elements()
            .succ(ship)
            .unwrap_or_else(|| panic!("Orz turret successor"));
        cx.element_mut(turret).turn = cx.element(turret).turn.wrapping_add(1);
        cx.ship_intelligence(ss, concerns);
        cx.element_mut(turret).turn = cx.element(turret).turn.wrapping_sub(1);
        let enemy = concerns.objects[ENEMY_SHIP_INDEX as usize];
        if enemy.object.is_none() {
            cx.ship_state_mut(ss).input &= !(SPECIAL as u8);
        } else if cx.ship_state(ss).special_counter != 1 {
            let target = enemy.object.unwrap_or_else(|| panic!("enemy ship"));
            if cx.element(ship).turn == 0
                && enemy.movement == MOVEMENT_STATE_ENTICE
                && enemy.which_turn < 24
                && cx.ship_state(ss).status & (SHIP_AT_MAX_SPEED | SHIP_BEYOND_MAX_SPEED) as u16
                    != 0
                && cx.ship_state(ss).input & THRUST as u8 == 0
                && normalize_angle(
                    i32::from(cx.element(ship).velocity.travel_angle)
                        - i32::from(math::arctan(
                            (i32::from(cx.element(target).next.location.x)
                                - i32::from(cx.element(ship).next.location.x))
                                as i16,
                            (i32::from(cx.element(target).next.location.y)
                                - i32::from(cx.element(ship).next.location.y))
                                as i16,
                        ))
                        + (QUADRANT as i32 - (OCTANT as i32 >> 1)),
                ) >= ((QUADRANT as i32 - (OCTANT as i32 >> 1)) << 1)
            {
                cx.ship_state_mut(ss).input &= !((LEFT | RIGHT) as u8);
            }
            cx.ship_state_mut(ss).input &= !(SPECIAL as u8);
            if cx.element(ship).turn == 0
                && cx.ship_state(ss).input & (LEFT | RIGHT | WEAPON) as u8 == 0
                && cx.element(turret).turn == 0
            {
                let mut facing = normalize_facing(
                    i32::from(cx.ship_state(ss).facing) + i32::from(cx.element(turret).thrust),
                );
                let mut delta = cx.track_ship(turret, &mut facing);
                if delta > 0 {
                    cx.ship_state_mut(ss).input |= SPECIAL as u8;
                    if i32::from(delta) == angle_to_facing(HALF_CIRCLE as i32) {
                        delta =
                            (i32::from(delta) + (((cx.random() as u8 & 1) as i32) << 1) - 1) as i16;
                    }
                    if i32::from(delta) < angle_to_facing(HALF_CIRCLE as i32) {
                        cx.ship_state_mut(ss).input |= RIGHT as u8;
                    } else {
                        cx.ship_state_mut(ss).input |= LEFT as u8;
                    }
                }
            }
            let enemy_ss = cx.owner(target);
            if cx.ship_state(ss).special_counter == 0
                && cx.ship_state(ss).input & WEAPON as u8 == 0
                && cx.race_stats(ss).ship_info.crew_level
                    > (cx.race_stats(ss).ship_info.max_crew >> 2) as u8 as u16
                && cx.race_stats(enemy_ss).ship_info.ship_flags & POINT_DEFENSE as u16 == 0
                && (u32::from(cx.race_stats(enemy_ss).intelligence.maneuverability) < SLOW_SHIP
                    || enemy.which_turn <= 12
                    || count_marines(cx, ss, false) < 2)
            {
                cx.ship_state_mut(ss).input |= (WEAPON | SPECIAL) as u8;
            }
        }
    }

    fn turret_muzzle_flash(
        cx: &mut Cx<'_>,
        e: ElementId,
        turret: ElementId,
        ss: ShipId,
        facing: u16,
    ) {
        let effect = cx
            .elements()
            .tail()
            .unwrap_or_else(|| panic!("Orz queue tail"));
        if effect != e
            && cx.element(effect).player == cx.element(e).player
            && cx.element(effect).flags & APPEARING as u16 != 0
            && cx.primitive_style(effect).kind == STAMP_PRIMITIVE
        {
            if let Some(effect) = cx.alloc_element() {
                cx.element_mut(turret).current.location.x =
                    (i32::from(cx.element(turret).current.location.x)
                        - i32::from(cosine(i32::from(facing), 2 << ONE_SHIFT)))
                        as i16;
                cx.element_mut(turret).current.location.y =
                    (i32::from(cx.element(turret).current.location.y)
                        - i32::from(sine(i32::from(facing), 2 << ONE_SHIFT)))
                        as i16;
                cx.element_mut(effect).player = cx.element(e).player;
                cx.element_mut(effect).flags =
                    (FINITE_LIFE | NONSOLID | IGNORE_SIMILAR | APPEARING) as u16;
                cx.element_mut(effect).life = 4;
                cx.element_mut(effect).current.location.x =
                    (i32::from(cx.element(turret).current.location.x)
                        + i32::from(cosine(i32::from(facing), TURRET_OFFSET << ONE_SHIFT)))
                        as i16;
                cx.element_mut(effect).current.location.y =
                    (i32::from(cx.element(turret).current.location.y)
                        + i32::from(sine(i32::from(facing), TURRET_OFFSET << ONE_SHIFT)))
                        as i16;
                cx.set_frames(effect, false, cx.ship_frame_set(ss, 2));
                cx.set_frame(
                    effect,
                    false,
                    cx.absolute_frame(
                        cx.ship_frame(ss, 2),
                        angle_to_facing(FULL_CIRCLE as i32) as u16,
                    ),
                );
                cx.element_mut(effect).pre = Some(ElementHook::new(
                    "battle::ship_native::animation_preprocess",
                    animation_preprocess,
                ));
                cx.set_parent(effect, Some(ss));
                cx.primitive_style_mut(effect).kind = STAMP_PRIMITIVE;
                cx.put(effect);
            }
        }
    }

    pub fn turret_postprocess(cx: &mut Cx<'_>, e: ElementId) {
        if cx.element(e).life != 0 {
            return;
        }
        cx.primitive_style_mut(e).kind = EMPTY_PRIMITIVE;
        let ss = cx.owner(e);
        if cx.optional_ship_element(ss).is_none() {
            return;
        }
        let ship = cx.ship_element(ss);
        // C leaves facing uninitialized on allocation failure. Define that
        // path as zero while retaining TrackShip's call order and RNG effects.
        let mut facing = spawn_turret(cx, e, ss, ship).unwrap_or(0);
        if cx.ship_state(ss).special_counter == 0
            && cx.ship_state(ss).status & SPECIAL as u16 != 0
            && cx.ship_state(ss).status & WEAPON as u16 != 0
            && cx.element(ship).hits > 1
            && count_marines(cx, ss, false) < MAX_MARINES
            && cx.track_ship(ship, &mut facing) >= 0
        {
            launch_marine(cx, e, ss, ship);
        }
    }

    /// Returns the angle the turret points at.
    fn spawn_turret(cx: &mut Cx<'_>, e: ElementId, ss: ShipId, ship: ElementId) -> Option<u16> {
        let turret = cx.alloc_element()?;
        cx.element_mut(turret).player = cx.element(e).player;
        cx.element_mut(turret).flags =
            (FINITE_LIFE | NONSOLID | IGNORE_SIMILAR | CHANGING | PRE_PROCESS | POST_PROCESS)
                as u16;
        cx.element_mut(turret).life = 1;
        cx.copy_image_to_current(turret, cx.element(e).current.image);
        cx.element_mut(turret).current.location = cx.element(ship).next.location;
        cx.element_mut(turret).turn = cx.element(e).turn;
        cx.element_mut(turret).thrust = cx.element(e).thrust;
        if cx.element(turret).turn != 0 {
            cx.element_mut(turret).turn -= 1;
        } else if cx.ship_state(ss).status & SPECIAL as u16 != 0
            && cx.ship_state(ss).status & (LEFT | RIGHT) as u16 != 0
        {
            if cx.ship_state(ss).status & RIGHT as u16 != 0 {
                cx.element_mut(turret).thrust = cx.element(turret).thrust.wrapping_add(1);
            } else {
                cx.element_mut(turret).thrust = cx.element(turret).thrust.wrapping_sub(1);
            }
            cx.element_mut(turret).turn = TURRET_WAIT;
        }
        let facing = normalize_facing(
            i32::from(cx.ship_state(ss).facing) + i32::from(cx.element(turret).thrust),
        );
        cx.race_stats_mut(ss).ship_info.ship_flags &=
            !((FIRES_FORE | FIRES_RIGHT | FIRES_AFT | FIRES_LEFT) as u16);
        cx.race_stats_mut(ss).ship_info.ship_flags |= (FIRES_FORE
            << (i32::from(normalize_facing(
                i32::from(facing) + angle_to_facing(OCTANT as i32),
            )) / angle_to_facing(QUADRANT as i32)))
            as u16;
        cx.set_frame(
            turret,
            false,
            cx.absolute_frame(cx.element(turret).current.image.frame.view(), facing),
        );
        let facing = facing_to_angle(i32::from(facing)) as u16;
        if cx.ship_state(ss).status & WEAPON as u16 != 0 {
            turret_muzzle_flash(cx, e, turret, ss, facing);
        }
        cx.copy_current_to_next(turret);
        cx.primitive_style_mut(turret).kind = cx.primitive_style(ship).kind;
        cx.primitive_style_mut(turret).color = cx.primitive_style(ship).color;
        cx.element_mut(turret).post = cx.element(e).post;
        cx.set_parent(turret, Some(ss));
        cx.insert_before(turret, cx.elements().succ(e));
        Some(facing)
    }

    fn launch_marine(cx: &mut Cx<'_>, e: ElementId, ss: ShipId, ship: ElementId) {
        let Some(marine) = cx.alloc_element() else {
            return;
        };
        cx.element_mut(marine).player = cx.element(e).player;
        cx.element_mut(marine).flags = (IGNORE_SIMILAR | APPEARING | CREW_OBJECT) as u16;
        cx.element_mut(marine).life = NORMAL_LIFE as u16;
        cx.element_mut(marine).hits = 3;
        cx.element_mut(marine).mass = 1;
        let facing = facing_to_angle(i32::from(cx.ship_state(ss).facing)) as u16;
        cx.element_mut(marine).current.location.x = (i32::from(cx.element(ship).current.location.x)
            - i32::from(cosine(i32::from(facing), TURRET_OFFSET << ONE_SHIFT)))
            as i16;
        cx.element_mut(marine).current.location.y = (i32::from(cx.element(ship).current.location.y)
            - i32::from(sine(i32::from(facing), TURRET_OFFSET << ONE_SHIFT)))
            as i16;
        cx.set_frames(marine, false, cx.ship_frame_set(ss, 2));
        cx.set_frame(marine, false, cx.absolute_frame(cx.ship_frame(ss, 2), 20));
        cx.element_mut(marine).turn =
            (normalize_facing(angle_to_facing(i32::from(facing) + HALF_CIRCLE as i32)) << 4) as u8;
        cx.element_mut(marine).pre = Some(MARINE_PREPROCESS);
        cx.element_mut(marine).collide = Some(MARINE_COLLISION);
        cx.set_parent(marine, Some(ss));
        cx.primitive_style_mut(marine).kind = STAMP_PRIMITIVE;
        cx.put(marine);
        cx.delta_crew(ship, -1);
        cx.process_ship_sound(ss, 1, marine);
        cx.ship_state_mut(ss).special_counter = cx.race_stats(ss).characteristics.special_wait;
    }

    pub fn orz_preprocess(cx: &mut Cx<'_>, ss: ShipId) {
        let e = cx.ship_element(ss);
        if cx.element(e).flags & APPEARING as u16 == 0 {
            if (cx.ship_state(ss).status | cx.ship_state(ss).old_status) & SPECIAL as u16 != 0
                && cx.ship_state(ss).status & (LEFT | RIGHT) as u16 != 0
                && cx.element(e).turn == 0
            {
                cx.element_mut(e).turn += 1;
            }
            if cx.ship_state(ss).status & SPECIAL as u16 != 0
                && cx.ship_state(ss).status & WEAPON as u16 != 0
                && cx.ship_state(ss).weapon_counter == 0
            {
                cx.ship_state_mut(ss).weapon_counter += 1;
            }
        } else {
            if let Some(turret) = cx.alloc_element() {
                cx.element_mut(turret).player = cx.element(e).player;
                cx.element_mut(turret).flags = (FINITE_LIFE | NONSOLID | IGNORE_SIMILAR) as u16;
                cx.element_mut(turret).life = 1;
                cx.set_frames(turret, false, cx.ship_frame_set(ss, 2));
                cx.set_frame(
                    turret,
                    false,
                    cx.absolute_frame(cx.ship_frame(ss, 2), cx.ship_state(ss).facing),
                );
                cx.element_mut(turret).post = Some(ElementHook::new(
                    "ships::races::orz_native::turret_postprocess",
                    turret_postprocess,
                ));
                cx.set_parent(turret, Some(ss));
                cx.insert_before(turret, cx.elements().succ(e));
            }
        }
    }
}
