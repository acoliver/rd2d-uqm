//! Hayes's advice on what the player should do next.

use super::{phrases::*, Dialogue, Ship, StarbaseApi, StoryKey, GOOD_GUY};

/// What the flagship is fitted with, as Hayes counts it.
#[derive(Default)]
struct Fittings {
    thrusters: u8,
    jets: u8,
    guns: u8,
    bays: u8,
    batteries: u8,
    defenses: u8,
}

impl Fittings {
    fn count(ship: &Ship) -> Self {
        let fitted = |slots: &[u8]| slots.iter().filter(|&&piece| piece < EMPTY_SLOT).count() as u8;
        let mut fittings = Self {
            thrusters: fitted(&ship.drives),
            jets: fitted(&ship.jets),
            ..Self::default()
        };
        let mut trackers = 0;
        for piece in ship.modules {
            match piece {
                STORAGE_BAY => fittings.bays += 1,
                DYNAMO_UNIT | SHIVA_FURNACE => fittings.batteries += 1 + (piece - DYNAMO_UNIT),
                GUN_WEAPON | BLASTER_WEAPON | CANNON_WEAPON => {
                    fittings.guns += 1 + (piece - GUN_WEAPON);
                }
                TRACKING_SYSTEM => trackers += 1,
                ANTIMISSILE_DEFENSE => fittings.defenses += 1,
                _ => {}
            }
        }
        if trackers != 0 && fittings.guns != 0 {
            fittings.guns += 2;
        }
        fittings
    }

    fn is_adequate(&self, ship: &Ship) -> bool {
        self.thrusters >= 7
            && self.jets >= 5
            && ship.crew >= CREW_POD_CAPACITY
            && ship.fuel >= FUEL_TANK_CAPACITY
            && self.bays >= 1
            && ship.landers != 0
            && self.batteries >= 1
            && self.guns >= 2
    }

    fn is_awesome(&self, ship: &Ship) -> bool {
        self.thrusters == NUM_DRIVE_SLOTS
            && self.jets == NUM_JET_SLOTS
            && ship.crew >= CREW_POD_CAPACITY * 3
            && ship.fuel >= FUEL_TANK_CAPACITY * 3
            && ship.landers >= 3
            && self.batteries >= 4
            && self.guns >= 7
            && self.defenses >= 2
    }
}

impl<A: StarbaseApi> Dialogue<'_, A> {
    pub(crate) fn analyze_condition(&mut self) {
        let ship = self.api.ship();
        let fittings = Fittings::count(&ship);
        let has_bomb = self.api.get(StoryKey::CHMMR_BOMB_STATE) >= 2;
        self.api.npc(i32::from(LETS_SEE));
        if !fittings.is_adequate(&ship) && !has_bomb {
            self.list_basic_needs(&ship, &fittings);
            return;
        }
        let awesome = fittings.is_awesome(&ship);
        self.api.npc(i32::from(if awesome || has_bomb {
            GOT_AWESOME_FLAGSHIP
        } else {
            GOT_OK_FLAGSHIP
        }));
        if has_bomb {
            self.advise_on_final_attack();
        } else if self.count_allies() < 2 {
            self.api.npc(i32::from(GO_ALLY_WITH_ALIENS));
        } else {
            self.api.npc(i32::from(MADE_SOME_ALLIES));
            self.advise_on_fleet(&ship, &fittings, awesome);
        }
    }

    fn say_if(&mut self, condition: bool, phrase: u16) {
        if condition {
            self.api.npc(i32::from(phrase));
        }
    }

    fn list_basic_needs(&mut self, ship: &Ship, fittings: &Fittings) {
        self.api.npc(i32::from(IMPROVE_1));
        self.say_if(fittings.thrusters < 7, NEED_THRUSTERS_1);
        self.say_if(fittings.jets < 5, NEED_TURN_1);
        self.say_if(fittings.guns < 2, NEED_GUNS_1);
        self.say_if(ship.crew < CREW_POD_CAPACITY, NEED_CREW_1);
        self.say_if(ship.fuel < FUEL_TANK_CAPACITY, NEED_FUEL_1);
        self.say_if(fittings.bays < 1, NEED_STORAGE_1);
        self.say_if(ship.landers == 0, NEED_LANDERS_2);
        self.say_if(fittings.batteries < 1, NEED_DYNAMOS_1);
        self.api.npc(i32::from(if ship.units >= 3000 {
            IMPROVE_FLAGSHIP_WITH_RU
        } else {
            GO_GET_MINERALS
        }));
    }

    fn list_final_needs(&mut self, ship: &Ship, fittings: &Fittings) {
        self.api.npc(i32::from(IMPROVE_2));
        self.say_if(fittings.thrusters < NUM_DRIVE_SLOTS, NEED_THRUSTERS_2);
        self.say_if(fittings.jets < NUM_JET_SLOTS, NEED_TURN_2);
        self.say_if(fittings.guns < 7, NEED_GUNS_2);
        self.say_if(ship.crew < CREW_POD_CAPACITY * 3, NEED_CREW_2);
        self.say_if(ship.fuel < FUEL_TANK_CAPACITY * 3, NEED_FUEL_2);
        self.say_if(ship.landers < 3, NEED_LANDERS_1);
        self.say_if(fittings.batteries < 4, NEED_DYNAMOS_2);
        self.say_if(fittings.defenses < 2, NEED_POINT);
    }

    fn count_allies(&self) -> usize {
        (0..NUM_AVAILABLE_RACES)
            .filter(|&race| race != HUMAN_SHIP && self.api.alliance(u16::from(race)) == GOOD_GUY)
            .count()
    }

    fn advise_on_final_attack(&mut self) {
        self.api.npc(i32::from(CHMMR_IMPROVED_BOMB));
        if self.api.escorts_worth() < 20000 {
            self.api.npc(i32::from(MUST_ACQUIRE_AWESOME_FLEET));
            return;
        }
        self.api.npc(i32::from(GOT_AWESOME_FLEET));
        let has_pet = self.api.get(StoryKey::TALKING_PET_ON_SHIP) != 0;
        self.api.npc(i32::from(if has_pet {
            GO_DESTROY_SAMATRA
        } else {
            MUST_ELIMINATE_URQUAN_GUARDS
        }));
    }

    fn advise_on_fleet(&mut self, ship: &Ship, fittings: &Fittings, awesome: bool) {
        if self.api.escorts_worth() < 6000 {
            self.api.npc(i32::from(if ship.units >= 3000 {
                BUY_COMBAT_SHIPS
            } else {
                GET_SHIPS_BY_MINING_OR_ALLIANCE
            }));
            return;
        }
        self.api.npc(i32::from(GOT_OK_FLEET));
        if !awesome {
            self.list_final_needs(ship, fittings);
        } else if self.api.get(StoryKey::AWARE_OF_SAMATRA) == 0 {
            self.api.npc(i32::from(GO_LEARN_ABOUT_URQUAN));
        } else {
            self.api.npc(i32::from(KNOW_ABOUT_SAMATRA));
            if self.api.get(StoryKey::UTWIG_BOMB) == 0 {
                self.api.npc(i32::from(FIND_WAY_TO_DESTROY_SAMATRA));
            } else if self.api.get(StoryKey::UTWIG_BOMB_ON_SHIP) != 0 {
                self.api.npc(i32::from(MUST_INCREASE_BOMB_STRENGTH));
            }
        }
    }
}
