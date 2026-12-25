//! What the Druuge buy, and what they give for it.

use super::{api, phrases::*, Dialogue, DruugeApi, Handler, StoryKey};

const DRUUGE_SHIP: u16 = uqm_engine::species::ship::DRUUGE_SHIP as u16;

impl<A: DruugeApi> Dialogue<'_, A> {
    pub(crate) fn do_transaction(&mut self, r: u16) {
        self.hand_over(r);
        if self.api.get(StoryKey::ROSY_SPHERE) == 0
            && self.api.get(StoryKey::ROSY_SPHERE_ON_SHIP) != 0
        {
            self.api.set(StoryKey::ROSY_SPHERE, 1);
            return;
        }
        let ship_slots = self.api.escort_feasibility(DRUUGE_SHIP);
        let (thanks, ships, trade_gas) = match r {
            SELL_MAIDENS => (Some(BOUGHT_MAIDENS), 6, false),
            SELL_FRAGMENTS => (Some(BOUGHT_FRAGMENTS), 1, false),
            SELL_CASTER => (Some(BOUGHT_CASTER), 0, true),
            SELL_SPAWNER => (Some(BOUGHT_SPAWNER), 3, true),
            _ => (None, 0, false),
        };
        if let Some(line) = thanks {
            self.api.npc(i32::from(line));
        }
        self.api.npc(i32::from(YOU_GET));
        if ships != 0 {
            self.give_ships(ships, ship_slots);
            if trade_gas {
                self.api.npc(i32::from(YOU_ALSO_GET));
            }
        }
        if trade_gas {
            self.fill_tanks();
        }
    }

    fn hand_over(&mut self, r: u16) {
        match r {
            SELL_MAIDENS => self.api.set(StoryKey::MAIDENS_ON_SHIP, 0),
            SELL_FRAGMENTS => {
                let carried = api::EGG_CASES
                    .into_iter()
                    .find(|&key| self.api.get(key) != 0);
                if let Some(key) = carried {
                    self.api.set(key, 0);
                }
                let bought = self.api.get(StoryKey::FRAGMENTS_BOUGHT).wrapping_add(1);
                self.api.set(StoryKey::FRAGMENTS_BOUGHT, bought);
            }
            SELL_CASTER => self.api.set(StoryKey::BURV_BROADCASTERS_ON_SHIP, 0),
            SELL_SPAWNER => self.api.set(StoryKey::PORTAL_SPAWNER_ON_SHIP, 0),
            _ => {}
        }
    }

    fn give_ships(&mut self, ships: i16, ship_slots: u16) {
        self.api.add_escorts(DRUUGE_SHIP, ships);
        let deal = if ship_slots >= ships as u16 {
            DEAL_FOR_STATED_SHIPS
        } else if ship_slots == 0 {
            DEAL_FOR_NO_SHIPS
        } else {
            DEAL_FOR_LESS_SHIPS
        };
        self.api.npc(i32::from(deal));
    }

    fn fill_tanks(&mut self) {
        let ship = self.api.ship();
        let mut capacity = 1000u32;
        for module in ship.module_slots {
            capacity += match module {
                5 => 5000,
                6 => 10000,
                _ => 0,
            };
        }
        capacity = capacity.wrapping_sub(ship.fuel_on_board);
        let units = ((capacity + 50) / 100) as u16;
        while capacity > 0x3FFF {
            self.api.gauges(0, 0x3FFF, 0);
            capacity -= 0x3FFF;
        }
        self.api.gauges(0, capacity as i16, 0);
        self.api.npc(i32::from(FUEL0));
        self.api.number(i32::from(units));
        self.api.npc(i32::from(FUEL1));
        self.api.npc(i32::from(match units {
            250.. => HIDEOUS_DEAL,
            100.. => BAD_DEAL,
            50.. => FAIR_DEAL,
            10.. => GOOD_DEAL,
            _ => FINE_DEAL,
        }));
    }

    pub(crate) fn sell(&mut self, r: u16) {
        if r == WANT_TO_SELL {
            self.api.npc(i32::from(READY_TO_BUY));
        } else if (r == NO_WAY) || (r == WAY) {
            if r == NO_WAY {
                self.api.npc(i32::from(OK_REGULAR_DEAL));
            } else {
                self.api.npc(i32::from(OK_HERES_SPHERE));
                self.api.set(StoryKey::ROSY_SPHERE_ON_SHIP, 1_u8);
            }
            self.do_transaction(self.session.last_response);
        } else if (((r == SELL_MAIDENS) || (r == SELL_FRAGMENTS)) || (r == SELL_CASTER))
            || (r == SELL_SPAWNER)
        {
            self.do_transaction(r);
        }
        let resp_func: Handler = if !(self.api.get(StoryKey::ROSY_SPHERE) != 0) {
            Handler::Trade
        } else {
            Handler::Sell
        };
        if self.api.get(StoryKey::MAIDENS_ON_SHIP) != 0 {
            self.api.response(SELL_MAIDENS, resp_func, &[]);
        }
        if self.has_egg_case() && self.api.get(StoryKey::FRAGMENTS_BOUGHT) < 2 {
            self.api.response(SELL_FRAGMENTS, resp_func, &[]);
        }
        if self.api.get(StoryKey::BURV_BROADCASTERS_ON_SHIP) != 0 {
            self.api.response(SELL_CASTER, resp_func, &[]);
        }
        if self.api.get(StoryKey::PORTAL_SPAWNER_ON_SHIP) != 0 {
            self.api.response(SELL_SPAWNER, resp_func, &[]);
        }
        self.api.response(DONE_SELLING, Handler::TradeWorld, &[]);
    }
}
