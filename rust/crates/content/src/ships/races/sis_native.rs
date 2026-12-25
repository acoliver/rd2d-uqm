//! Live flagship callbacks translated from ships/sis_ship/sis_ship.c.
pub mod engine {
    use uqm_engine::battle::race::{FlagshipWeapon, SisState};
    use uqm_engine::battle::views::{Laser, Missile};
    use uqm_engine::battle::{
        Concerns, Cx, ElementHook, ElementId, IntelligenceHook, Race, RaceDesc, RaceState,
        RaceTemplate, ShipHook, ShipId, StoryKey, UninitHook, WeaponHook, WeaponOrigin,
        WeaponSpawn, World,
    };

    use crate::ships::native::{angle_to_facing, normalize_facing};
    use uqm_engine::battle::ai_constants::{
        ENEMY_SHIP_INDEX, ENEMY_WEAPON_INDEX, FIRES_AFT, FIRES_FORE, FIRES_LEFT, FIRES_RIGHT,
        IGNORE_SIMILAR, LEFT, MAX_CREW_SIZE, MAX_ENERGY_SIZE, MAX_SHIP_MASS, MEDIUM_SHIP,
        MOVEMENT_STATE_ENTICE, MOVEMENT_STATE_PURSUE, PLAYER_CAPTAIN, POINT_DEFENSE, RIGHT,
        SPECIAL, THRUST, WEAPON,
    };
    use uqm_engine::battle::flags::{
        APPEARING, CHANGING, CREW_OBJECT, DISAPPEARING, FINITE_LIFE, NONSOLID, PLAYER_SHIP,
        SHIP_AT_MAX_SPEED, STAMPFILL_PRIMITIVE,
    };
    use uqm_engine::battle::CollisionHook;
    use uqm_engine::battle::EMPTY_PRIMITIVE;
    use uqm_engine::graphics::geometry::Color;
    use uqm_engine::graphics::geometry::Point;
    use uqm_engine::math::battle_types::{HALF_CIRCLE, OCTANT, ONE_SHIFT, QUADRANT};
    use uqm_engine::math::square_root;
    use uqm_engine::math::velocity::VELOCITY_SHIFT;
    use uqm_engine::world::activity::activity_kinds::SUPER_MELEE;
    const ANTIMISSILE_DEFENSE: u32 = 13;
    const CANNON_WEAPON: u32 = 11;
    const CREW_POD: u32 = 3;
    const CREW_POD_CAPACITY: u32 = 50;
    const DYNAMO_UNIT: u32 = 7;
    const FUSION_THRUSTER: u32 = 1;
    const GUN_WEAPON: u32 = 9;
    const SHIVA_FURNACE: u32 = 8;
    const TRACKING_SYSTEM: u32 = 12;
    const TURNING_JETS: u32 = 2;

    fn template() -> RaceTemplate {
        let mut d = RaceTemplate::default();
        d.info.ship_cost = 16;
        d.info.crew_level = MAX_CREW_SIZE as u16;
        d.info.max_crew = MAX_CREW_SIZE as u16;
        d.info.energy_level = MAX_ENERGY_SIZE as u8;
        d.info.max_energy = MAX_ENERGY_SIZE as u8;
        d.resources.icons = Some(c"ship.flagship.icons");
        d.characteristics.max_thrust = 10;
        d.characteristics.thrust_increment = 4;
        d.characteristics.energy_regeneration = 1;
        d.characteristics.weapon_energy_cost = 1;
        d.characteristics.special_energy_cost = 0;
        d.characteristics.energy_wait = 10;
        d.characteristics.turn_wait = 17;
        d.characteristics.thrust_wait = 6;
        d.characteristics.weapon_wait = 6;
        d.characteristics.special_wait = 9;
        d.characteristics.ship_mass = MAX_SHIP_MASS as u8;
        d.resources.ship = [
            Some(c"ship.flagship.graphics.flagship.large"),
            Some(c"ship.flagship.graphics.flagship.medium"),
            Some(c"ship.flagship.graphics.flagship.small"),
        ];
        d.resources.weapon = [
            Some(c"ship.flagship.graphics.blaster.large"),
            Some(c"ship.flagship.graphics.blaster.medium"),
            Some(c"ship.flagship.graphics.blaster.small"),
        ];
        d.resources.captain = Some(c"ship.flagship.graphics.captain");
        d.resources.victory = Some(c"ship.flagship.ditty");
        d.resources.sounds = Some(c"ship.flagship.sounds");
        d.intelligence.weapon_range = (24 << ONE_SHIFT) * 12;
        d
    }
    fn universe_position(position: (i32, i32), dimensions: (i32, i32)) -> (i16, i16) {
        let (pixel_width, pixel_height) = dimensions;
        // units.h uses the original, resolution-dependent hyperspace factors.
        let log_units_x = (((pixel_width - 64) << (ONE_SHIFT + 3)) >> 4) * 195;
        let log_units_y = ((pixel_height << (ONE_SHIFT + 3)) >> 4) * 25;
        let ux = (position.0.wrapping_mul(6250).wrapping_add(log_units_x / 2) / log_units_x) as i16;
        let uy = (9999 - position.1.wrapping_mul(625).wrapping_add(log_units_y / 2) / log_units_y)
            as i16;
        (ux, uy)
    }
    pub fn sis_hyper_preprocess(cx: &mut Cx<'_>, ss: ShipId) {
        let config = cx.flagship_config();
        let e = cx.ship_element(ss);
        if cx.element(e).flags & APPEARING as u16 != 0 {
            cx.element_mut(e).velocity = cx.flagship_velocity();
        }
        cx.ship_state_mut(ss).weapon_counter = cx.ship_state(ss).weapon_counter.wrapping_add(1);
        let has_fuel = config.fuel != 0 || cx.story_state(StoryKey::ARILOU_SPACE_SIDE) > 1;
        let mut burn = autopilot_burn(cx, ss, e, config.position, has_fuel);
        if burn.is_none() {
            cx.set_autopilot(Point { x: -1, y: -1 });
            if cx.ship_state(ss).status & THRUST as u16 == 0 || !has_fuel {
                cx.ship_state_mut(ss).status &= !(THRUST as u16);
                burn = Some(Burn::Brake);
            }
        }
        if cx.element(e).thrust == 0 {
            if let Some(burn) = burn {
                change_speed(cx, ss, e, burn);
            }
        }
    }

    /// How the flagship changes speed in hyperspace.
    enum Burn {
        Accelerate { course: (i16, i16) },
        Brake,
    }

    /// Steers for the autopilot target. Returns `None` when the autopilot is off,
    /// overridden, arrived or past its target.
    fn autopilot_burn(
        cx: &mut Cx<'_>,
        ss: ShipId,
        e: ElementId,
        position: (i32, i32),
        has_fuel: bool,
    ) -> Option<Burn> {
        let target = cx.autopilot();
        let ship = cx.ship_state(ss);
        if target.x == -1 || target.y == -1 || ship.status & (LEFT | RIGHT | THRUST) as u16 != 0 {
            return None;
        }
        let (ux, uy) = universe_position(position, cx.screen_dimensions());
        let course = (
            target.x.wrapping_sub(ux),
            target.y.wrapping_sub(uy).wrapping_neg(),
        );
        if course.0.wrapping_abs() <= 1 && course.1.wrapping_abs() <= 1 {
            return None;
        }
        let facing = normalize_facing(angle_to_facing(
            uqm_engine::math::arctan(course.0, course.1) as i32,
        ));
        let on_course = if ship.status & SHIP_AT_MAX_SPEED as u16 != 0 {
            let quarter = angle_to_facing(QUADRANT as i32);
            if normalize_facing(i32::from(ship.facing) + quarter - i32::from(facing))
                > angle_to_facing(HALF_CIRCLE as i32) as u16
            {
                return None;
            }
            true
        } else {
            turn_towards(cx, ss, e, facing)
        };
        if on_course && has_fuel {
            cx.ship_state_mut(ss).status |= SHIP_AT_MAX_SPEED as u16;
            Some(Burn::Accelerate { course })
        } else {
            Some(Burn::Brake)
        }
    }

    /// Turns one step towards `facing`, stopping the ship as it lines up.
    /// Returns whether the ship is lined up.
    fn turn_towards(cx: &mut Cx<'_>, ss: ShipId, e: ElementId, facing: u16) -> bool {
        let current = cx.ship_state(ss).facing;
        if facing == current {
            return true;
        }
        if cx.element(e).turn != 0 {
            return false;
        }
        let (turn, step) = if normalize_facing(i32::from(current) - i32::from(facing))
            >= angle_to_facing(HALF_CIRCLE as i32) as u16
        {
            (RIGHT, -1)
        } else {
            (LEFT, 1)
        };
        cx.ship_state_mut(ss).status |= turn as u16;
        if normalize_facing(i32::from(facing) + step) != current {
            return false;
        }
        cx.element_mut(e).velocity = uqm_engine::battle::record::VelocityDesc::default();
        true
    }

    /// Moves the speed one thrust increment up or down.
    fn change_speed(cx: &mut Cx<'_>, ss: ShipId, e: ElementId, burn: Burn) {
        let c = cx.race_stats(ss).characteristics;
        let increment = (i32::from(c.thrust_increment) << VELOCITY_SHIFT) as i16;
        let (x, y) = cx.element(e).velocity.get_current_components();
        let (dx, dy) = (x as i16, y as i16);
        let speed =
            square_root((i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy)) as u32)
                as i16;
        let steps = i32::from(speed) / i32::from(increment);
        let ((udx, udy), speed) = match burn {
            Burn::Accelerate { course } => {
                let max_velocity = (i32::from(c.max_thrust) << VELOCITY_SHIFT) as i16;
                let mut faster = ((steps + 1) * i32::from(increment)) as i16;
                if i32::from(faster) < i32::from(speed) + i32::from(increment) {
                    faster = speed.wrapping_add(increment);
                }
                if faster > max_velocity {
                    faster = max_velocity;
                    cx.ship_state_mut(ss).status |= SHIP_AT_MAX_SPEED as u16;
                }
                (course, faster)
            }
            Burn::Brake => {
                let mut slower = ((steps - 1) * i32::from(increment)) as i16;
                if i32::from(slower) < i32::from(speed) - i32::from(increment) {
                    slower = speed.wrapping_sub(increment);
                }
                cx.ship_state_mut(ss).status &= !(SHIP_AT_MAX_SPEED as u16);
                ((dx.wrapping_shl(4), dy.wrapping_shl(4)), slower.max(0))
            }
        };
        let dist =
            square_root((i64::from(udx) * i64::from(udx) + i64::from(udy) * i64::from(udy)) as u32)
                .max(1);
        let dx = (i64::from(udx) * i64::from(speed) / i64::from(dist)) as i16;
        let dy = (i64::from(udy) * i64::from(speed) / i64::from(dist)) as i16;
        cx.element_mut(e)
            .velocity
            .set_components(i32::from(dx), i32::from(dy));
        cx.element_mut(e).thrust = c.thrust_wait;
    }

    pub fn sis_hyper_postprocess(cx: &mut Cx<'_>, ss: ShipId) {
        let e = cx.ship_element(ss);
        cx.set_flagship_velocity(cx.element(e).velocity);
        if (cx.ship_state(ss).status & WEAPON as u16 != 0 || cx.hyperspace_cancel_pressed())
            && cx.ship_state(ss).special_counter == 0
        {
            cx.hyperspace_menu();
            cx.ship_state_mut(ss).status &= !(SHIP_AT_MAX_SPEED as u16);
            cx.ship_state_mut(ss).special_counter = 10;
        }
    }

    pub fn spawn_point_defense(cx: &mut Cx<'_>, e: ElementId) {
        let ss = cx.owner(e);
        if cx.element(e).flags & PLAYER_SHIP as u16 != 0 {
            if let Some(d) = cx.alloc_element() {
                cx.element_mut(d).player = cx.element(e).player;
                cx.element_mut(d).flags = (APPEARING | NONSOLID | FINITE_LIFE) as u16;
                cx.element_mut(d).death = Some(ElementHook::new(
                    "ships::races::sis_native::spawn_point_defense",
                    spawn_point_defense,
                ));
                cx.set_parent(d, Some(ss));
                cx.put(d);
            }
        } else {
            fire_point_defense(cx, ss, e);
        }
    }

    /// Fires a laser at every enemy object in range, paying for the first.
    fn fire_point_defense(cx: &mut Cx<'_>, ss: ShipId, e: ElementId) {
        let ship = cx.ship_element(ss);
        let cost = cx.race_stats(ss).characteristics.special_energy_cost;
        let mut paid = false;
        let mut h = cx.elements().tail();
        while let Some(o) = h {
            h = cx.elements().pred(o);
            if o == ship
                || cx.element(o).flags & (NONSOLID | DISAPPEARING) as u16 != 0
                || object_cloaked(cx, o)
                || !in_defense_range(cx, ship, o)
            {
                continue;
            }
            if !paid {
                if !cx.delta_energy(ship, -(i16::from(cost) << 2)) {
                    break;
                }
                cx.process_ship_sound(ss, 1, e);
                cx.ship_state_mut(ss).special_counter =
                    cx.race_stats(ss).characteristics.special_wait;
                paid = true;
            }
            fire_defense_laser(cx, ss, o, cost);
        }
    }

    fn in_defense_range(cx: &Cx<'_>, ship: ElementId, object: ElementId) -> bool {
        let location = cx.element(object).next.location;
        let origin = cx.element(ship).next.location;
        let dx = location.x.wrapping_sub(origin.x).wrapping_abs() >> ONE_SHIFT;
        let dy = location.y.wrapping_sub(origin.y).wrapping_abs() >> ONE_SHIFT;
        dx as u16 <= 100
            && dy as u16 <= 100
            && u32::from(dx as u16) * u32::from(dx as u16)
                + u32::from(dy as u16) * u32::from(dy as u16)
                <= 10000
    }

    fn fire_defense_laser(cx: &mut Cx<'_>, ss: ShipId, object: ElementId, cost: u8) {
        let colors = [3, 7, 10, 14, 17, 21, 24, 28];
        // Eight modules cost 8, one past the last colour.
        let g = colors[usize::from(cost).min(colors.len() - 1)];
        let ship = cx.ship_element(ss);
        let origin = cx.element(ship).next.location;
        let target = cx.element(object).next.location;
        let laser = Laser {
            origin,
            face: 0,
            end: Point {
                x: target.x.wrapping_sub(origin.x),
                y: target.y.wrapping_sub(origin.y),
            },
            sender: cx.element(ship).player,
            flags: IGNORE_SIMILAR as u16,
            pixoffs: 0,
            color: Color {
                r: 255,
                g: (g << 3) | (g >> 2),
                b: 0,
                a: 255,
            },
        };
        if let Some(p) = cx.spawn_laser(laser) {
            cx.element_mut(p).mass = cost;
            cx.set_parent(p, Some(ss));
            cx.set_target(p, None);
            cx.put(p);
        }
    }

    pub fn sis_battle_preprocess(cx: &mut Cx<'_>, ss: ShipId) {
        if cx.race_stats(ss).characteristics.special_energy_cost == 0 {
            cx.ship_state_mut(ss).status &= !(SPECIAL as u16);
            cx.ship_state_mut(ss).special_counter = 2;
        }
        if cx.race_stats(ss).ship_info.ship_flags
            & (FIRES_FORE | FIRES_RIGHT | FIRES_AFT | FIRES_LEFT) as u16
            == 0
        {
            cx.ship_state_mut(ss).status &= !(WEAPON as u16);
            cx.ship_state_mut(ss).weapon_counter = 2;
        }
    }
    pub fn sis_battle_postprocess(cx: &mut Cx<'_>, ss: ShipId) {
        let e = cx.ship_element(ss);
        if cx.ship_state(ss).status & SPECIAL as u16 != 0
            && cx.ship_state(ss).special_counter == 0
            && cx.race_stats(ss).characteristics.special_energy_cost != 0
        {
            spawn_point_defense(cx, e);
        }
    }
    pub fn blaster_collision(
        cx: &mut Cx<'_>,
        e: ElementId,
        p: &mut Point,
        o: ElementId,
        q: &mut Point,
    ) {
        let h = cx.weapon_collision(e, p, o, q);
        if let Some(b) = h {
            match cx.element(e).mass {
                2 => {
                    cx.element_mut(b).life = 2;
                    cx.set_frame(
                        b,
                        false,
                        cx.absolute_frame(cx.element(e).current.image.frame.view(), 0),
                    );
                    cx.element_mut(b).pre = None;
                }
                4 => {
                    cx.element_mut(b).life = 6;
                    cx.set_frame(
                        b,
                        false,
                        cx.advance_frame(cx.element(e).current.image.frame.view()),
                    );
                }
                6 => {
                    cx.element_mut(b).life = 7;
                    cx.set_frame(
                        b,
                        false,
                        cx.absolute_frame(cx.element(e).current.image.frame.view(), 20),
                    );
                }
                _ => {}
            }
        }
    }
    pub fn blaster_preprocess(cx: &mut Cx<'_>, e: ElementId) {
        let frame = cx.frame_number(cx.element(e).current.image.frame.view());
        match cx.element(e).mass {
            2 if frame < 8 => {
                cx.set_frame(
                    e,
                    true,
                    cx.advance_frame(cx.element(e).current.image.frame.view()),
                );
                cx.element_mut(e).flags |= CHANGING as u16;
            }
            6 => {
                cx.set_frame(
                    e,
                    true,
                    if frame < 19 {
                        cx.advance_frame(cx.element(e).current.image.frame.view())
                    } else {
                        cx.absolute_frame(cx.element(e).current.image.frame.view(), 16)
                    },
                );
                cx.element_mut(e).flags |= CHANGING as u16;
            }
            _ => {}
        }
        if cx.element(e).turn & 15 != 0 {
            cx.element_mut(e).turn -= 1;
        } else {
            let wait = cx.element(e).turn >> 4;
            if wait != 0 {
                let mut face =
                    normalize_facing(angle_to_facing(cx.element(e).velocity.travel_angle as i32));
                if cx.track_ship(e, &mut face) > 0 {
                    cx.element_mut(e).velocity.set_vector(24 << ONE_SHIFT, face);
                }
                cx.element_mut(e).turn = (wait << 4) | wait;
            }
        }
    }
    pub fn initialize_blasters(cx: &mut Cx<'_>, ss: ShipId, origin: WeaponOrigin) -> WeaponSpawn {
        let RaceState::Sis(data) = cx.race_stats(ss).state else {
            panic!("SIS weapon state");
        };
        let nt = (4 - data.trackers) as u8 & 3;
        let mut out = Vec::with_capacity(usize::from(data.blasters));
        for weapon in &data.missiles[..usize::from(data.blasters)] {
            let weapon = weapon.unwrap_or_else(|| panic!("configured SIS blaster"));
            let mut b = Missile {
                cx: origin.next.location.x,
                cy: origin.next.location.y,
                frames: cx.ship_frame_set(ss, 1),
                sender: origin.player,
                face: normalize_facing(
                    i32::from(cx.ship_state(ss).facing) + i32::from(weapon.facing),
                ),
                flags: weapon.flags,
                pixoffs: weapon.pixel_offset,
                speed: weapon.speed,
                hit_points: weapon.hit_points,
                damage: weapon.damage,
                life: weapon.life,
                index: weapon.index,
                preprocess: weapon.preprocess,
                blast_offs: weapon.blast_offset,
            };
            let missile = cx.missile(&mut b);
            out.push(missile);
            if let Some(m) = missile {
                cx.element_mut(m).collide = Some(CollisionHook::new(
                    "ships::races::sis_native::blaster_collision",
                    blaster_collision,
                ));
                cx.element_mut(m).turn = (nt << 4) | nt;
            }
        }
        out
    }
    pub fn sis_intelligence(cx: &mut Cx<'_>, ss: ShipId, concerns: &mut Concerns) {
        let RaceState::Sis(data) = cx.race_stats(ss).state else {
            panic!("SIS AI state");
        };
        let w = ENEMY_WEAPON_INDEX as usize;
        let enemy = ENEMY_SHIP_INDEX as usize;
        if let Some(threat) = concerns.objects[w].object {
            if cx.race_stats(ss).characteristics.special_energy_cost != 0 {
                if cx.ship_state(ss).special_counter == 0
                    && (concerns.objects[w].which_turn <= 2
                        || (concerns.objects[enemy].object.is_some()
                            && concerns.objects[enemy].which_turn <= 4))
                {
                    cx.ship_state_mut(ss).input |= SPECIAL as u8;
                } else {
                    cx.ship_state_mut(ss).input &= !(SPECIAL as u8);
                }
                concerns.objects[w].object = None;
            } else if cx.race_stats(ss).intelligence.maneuverability < MEDIUM_SHIP as u16
                && concerns.objects[w].movement == MOVEMENT_STATE_ENTICE
                && (cx.element(threat).flags & CREW_OBJECT as u16 == 0
                    || concerns.objects[w].which_turn <= 8)
                && (cx.element(threat).flags & FINITE_LIFE as u16 == 0
                    || (cx.element(threat).mass >= 4
                        && concerns.objects[w].which_turn == 2
                        && concerns.objects[enemy].which_turn > 16))
            {
                concerns.objects[w].movement = MOVEMENT_STATE_PURSUE;
            }
        }
        cx.ship_intelligence(ss, concerns);
        if data.trackers != 0
            && cx.ship_state(ss).weapon_counter == 0
            && cx.ship_state(ss).input & WEAPON as u8 == 0
            && concerns.objects[enemy].which_turn <= 16
        {
            let Some(target) = concerns.objects[enemy].object else {
                return;
            };
            let dx = cx
                .element(target)
                .current
                .location
                .x
                .wrapping_sub(concerns.subject.current.location.x);
            let dy = cx
                .element(target)
                .current
                .location
                .y
                .wrapping_sub(concerns.subject.current.location.y);
            let direction =
                normalize_facing(angle_to_facing(uqm_engine::math::arctan(dx, dy) as i32));
            let mut flags = FIRES_FORE as u16;
            let mut facing = cx.ship_state(ss).facing;
            while flags <= FIRES_LEFT as u16 {
                if cx.race_stats(ss).ship_info.ship_flags & flags != 0
                    && normalize_facing(
                        i32::from(direction) - i32::from(facing) + angle_to_facing(OCTANT as i32),
                    ) <= angle_to_facing(QUADRANT as i32) as u16
                {
                    cx.ship_state_mut(ss).input |= WEAPON as u8;
                    break;
                }
                flags <<= 1;
                facing = facing.wrapping_add(QUADRANT);
            }
        }
    }

    fn init_weapon_slots(d: &mut RaceTemplate, data: &mut SisState, slots: &[u8; 16]) {
        data.blasters = 0;
        for i in [0, 1, 2, 15] {
            let gun = slots[15 - i];
            if !(GUN_WEAPON as u8..=CANNON_WEAPON as u8).contains(&gun) {
                continue;
            }
            let gun = gun - (GUN_WEAPON as u8 - 1);
            d.characteristics.weapon_energy_cost =
                d.characteristics.weapon_energy_cost.wrapping_add(gun * 2);
            let mut b = FlagshipWeapon {
                flags: IGNORE_SIMILAR as u16,
                blast_offset: 8,
                speed: 24 << ONE_SHIFT,
                preprocess: Some(ElementHook::new(
                    "ships::races::sis_native::blaster_preprocess",
                    blaster_preprocess,
                )),
                hit_points: i16::from(2 * gun),
                damage: i16::from(2 * gun),
                life: 12 + 3 * (u16::from(gun) - 1),
                index: match gun {
                    1 => 0,
                    2 => 9,
                    _ => 16,
                },
                ..FlagshipWeapon::default()
            };
            match i {
                0 => {
                    d.info.ship_flags |= FIRES_FORE as u16;
                    b.pixel_offset = 28;
                    b.facing = 0;
                }
                1 => {
                    d.info.ship_flags |= FIRES_FORE as u16;
                    b.pixel_offset = 28;
                    b.facing = 1;
                }
                2 => {
                    d.info.ship_flags |= (FIRES_LEFT | FIRES_RIGHT) as u16;
                    b.pixel_offset = 20;
                    b.facing = angle_to_facing(QUADRANT as i32) as u16;
                }
                _ => {
                    d.info.ship_flags |= FIRES_AFT as u16;
                    b.pixel_offset = 28;
                    b.facing = angle_to_facing(HALF_CIRCLE as i32) as u16;
                }
            }
            data.missiles[usize::from(data.blasters)] = Some(b);
            data.blasters += 1;
            if i == 1 || i == 2 {
                b.facing = normalize_facing(-i32::from(b.facing));
                data.missiles[usize::from(data.blasters)] = Some(b);
                data.blasters += 1;
            }
        }
    }
    fn init_module_slots(d: &mut RaceTemplate, data: &mut SisState, slots: &[u8; 16]) {
        d.info.max_crew = 0;
        let mut trackers: u16 = 0;
        for &m in slots.iter().rev() {
            match u32::from(m) {
                CREW_POD => d.info.max_crew += CREW_POD_CAPACITY as u16,
                TRACKING_SYSTEM => trackers += 1,
                ANTIMISSILE_DEFENSE => d.characteristics.special_energy_cost += 1,
                SHIVA_FURNACE => d.characteristics.energy_regeneration += 1,
                DYNAMO_UNIT => {
                    d.characteristics.energy_wait = (d.characteristics.energy_wait - 2).max(4)
                }
                _ => {}
            }
        }
        trackers = trackers.min(3);
        d.characteristics.weapon_energy_cost += (trackers * 3) as u8;
        data.trackers = trackers;
        if d.characteristics.special_energy_cost != 0 {
            d.info.ship_flags |= POINT_DEFENSE as u16;
            d.characteristics.special_energy_cost = d.characteristics.special_energy_cost.min(8);
        }
    }

    pub static SIS: Race = Race {
        descriptor,
        preprocess: Some(ShipHook::new(
            "ships::races::sis_native::sis_battle_preprocess",
            sis_battle_preprocess,
        )),
        postprocess: Some(ShipHook::new(
            "ships::races::sis_native::sis_battle_postprocess",
            sis_battle_postprocess,
        )),
        init_weapon: Some(WeaponHook::new(
            "ships::races::sis_native::initialize_blasters",
            initialize_blasters,
        )),
        intelligence: Some(IntelligenceHook::new(
            "ships::races::sis_native::sis_intelligence",
            sis_intelligence,
        )),
        uninit: Some(UninitHook::new(
            "ships::races::sis_native::uninit_sis",
            uninit_sis,
        )),
    };
    static SIS_HYPER: Race = Race {
        descriptor,
        preprocess: Some(ShipHook::new(
            "ships::races::sis_native::sis_hyper_preprocess",
            sis_hyper_preprocess,
        )),
        postprocess: Some(ShipHook::new(
            "ships::races::sis_native::sis_hyper_postprocess",
            sis_hyper_postprocess,
        )),
        init_weapon: None,
        intelligence: None,
        uninit: Some(UninitHook::new(
            "ships::races::sis_native::uninit_sis",
            uninit_sis,
        )),
    };
    fn descriptor(world: &mut World) -> RaceDesc {
        let config = world.flagship_config();
        let mut d = template();
        let race = if config.hyperspace {
            d.resources = uqm_engine::battle::RaceResources::default();
            d.resources.ship[0] = Some(c"ship.flagship.graphics.hyperspace");
            d.characteristics.max_thrust -= 4;
            &SIS_HYPER
        } else {
            if world.story_state(StoryKey::CHMMR_BOMB_STATE) == 3 {
                world.set_story_state(StoryKey::BOMB_CARRIER, 1);
            }
            &SIS
        };
        let mut data = SisState::default();
        init_module_slots(&mut d, &mut data, &config.modules);
        init_weapon_slots(&mut d, &mut data, &config.modules);
        d.state = RaceState::Sis(data);
        d.characteristics.thrust_wait = 0;
        for drive in config.drives {
            if u32::from(drive) == FUSION_THRUSTER {
                d.characteristics.max_thrust += 2;
                d.characteristics.thrust_wait += 1;
            }
        }
        d.characteristics.thrust_wait = 6 - (d.characteristics.thrust_wait >> 1);
        d.characteristics.max_thrust =
            (d.characteristics.max_thrust / d.characteristics.thrust_increment + 1)
                * d.characteristics.thrust_increment;
        for jet in config.jets {
            if u32::from(jet) == TURNING_JETS {
                d.characteristics.turn_wait -= 2;
            }
        }
        if world.activity() & 255 == SUPER_MELEE {
            d.info.crew_level = d.info.max_crew;
        } else {
            d.info.max_crew += 1;
            d.info.crew_level = config.crew + 1;
            d.info.ship_flags |= PLAYER_CAPTAIN as u16;
        }
        d.info.energy_level = d.info.max_energy;
        d.descriptor(race)
    }
    pub fn uninit_sis(world: &mut World, d: &mut uqm_engine::battle::views::RaceStats) {
        if !world.flagship_config().hyperspace {
            let crew = if d.ship_info.ship_flags & PLAYER_CAPTAIN as u16 != 0 {
                d.ship_info.crew_level.wrapping_sub(1)
            } else {
                d.ship_info.crew_level
            };
            world.set_flagship_crew(crew);
        }
        d.state = RaceState::None;
    }
    fn object_cloaked(cx: &Cx<'_>, e: ElementId) -> bool {
        let p = cx.primitive_style(e);
        p.kind >= EMPTY_PRIMITIVE
            || (p.kind == STAMPFILL_PRIMITIVE
                && p.color.r == 0
                && p.color.g == 0
                && p.color.b == 0
                && p.color.a == 255)
    }
}
