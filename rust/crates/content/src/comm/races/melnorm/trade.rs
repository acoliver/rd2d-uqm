//! Buying from and selling to the Melnorme.

use super::{phrases::*, Dialogue, Handler, MelnormApi, StoryKey};

impl<A: MelnormApi> Dialogue<'_, A> {
    pub(crate) fn buy_menu(&mut self, capacity: u32) {
        if self.api.ship().fuel_on_board < capacity {
            self.api.response(BUY_FUEL, Handler::DoBuy, &[]);
        }
        if self.next_tech().is_some() {
            self.api.response(BUY_TECHNOLOGY, Handler::DoBuy, &[]);
        }
        if self.any_info() {
            self.api.response(BUY_INFO, Handler::DoBuy, &[]);
        }
        self.api
            .response(DONE_BUYING, Handler::NatureOfConversation, &[]);
        self.api
            .response(BE_LEAVING_NOW, Handler::ExitConversation, &[]);
    }
    pub(crate) fn do_buy(&mut self, r: u16) {
        let credit = self.credits();
        let capacity = self.capacity();
        if credit == 0 {
            self.session.asked_to_buy = true;
            self.api.npc(i32::from(NEED_CREDIT));
            self.nature_of_conversation(r);
        } else if [
            BUY_FUEL,
            BUY_1_FUEL,
            BUY_5_FUEL,
            BUY_10_FUEL,
            BUY_25_FUEL,
            FILL_ME_UP,
        ]
        .contains(&r)
        {
            self.buy_fuel(r, credit, capacity);
        } else if r == BUY_TECHNOLOGY || r == BUY_NEW_TECH {
            self.buy_technology(r, capacity);
        } else if [BUY_INFO, BUY_CURRENT_EVENTS, BUY_ALIEN_RACES, BUY_HISTORY].contains(&r) {
            self.buy_information(r, capacity);
        } else {
            self.api.npc(i32::from(match r {
                DONE_BUYING_FUEL => OK_DONE_BUYING_FUEL,
                NO_BUY_NEW_TECH => OK_NO_BUY_NEW_TECH,
                DONE_BUYING_INFO => OK_DONE_BUYING_INFO,
                _ => WHAT_TO_BUY,
            }));
            self.buy_menu(capacity);
        }
    }
    fn buy_fuel(&mut self, r: u16, credit: u16, capacity: u32) {
        let needed = match r {
            BUY_1_FUEL => 1,
            BUY_5_FUEL => 5,
            BUY_10_FUEL => 10,
            BUY_25_FUEL => 25,
            FILL_ME_UP => (capacity - self.api.ship().fuel_on_board).div_ceil(100) as i16,
            _ => 0,
        };
        let mut no_room = false;
        if needed == 0 {
            if self.api.get(StoryKey::MELNORME_FUEL_PROCEDURE) == 0 {
                self.api.npc(i32::from(BUY_FUEL_INTRO));
                self.api.set(StoryKey::MELNORME_FUEL_PROCEDURE, 1);
            }
        } else if self.api.ship().fuel_on_board / 100 + needed as u32 > capacity / 100 {
            self.api.npc(i32::from(NO_ROOM_FOR_FUEL));
            no_room = true;
        } else if i32::from(needed) <= i32::from(credit) {
            self.api.npc(i32::from(GOT_FUEL));
            let mut fuel = needed as u32 * 100;
            while fuel > 0x3fff {
                self.api.gauges(0, 0x3fff, 0);
                fuel -= 0x3fff;
            }
            self.api.gauges(0, fuel as i16, 0);
        }
        if !no_room && needed != 0 {
            self.delta_credit(-needed);
            if self.api.ship().fuel_on_board >= capacity {
                self.buy_menu(capacity);
                return;
            }
        }
        self.api.npc(i32::from(HOW_MUCH_FUEL));
        for p in [
            BUY_1_FUEL,
            BUY_5_FUEL,
            BUY_10_FUEL,
            BUY_25_FUEL,
            FILL_ME_UP,
            DONE_BUYING_FUEL,
        ] {
            self.api.response(p, Handler::DoBuy, &[]);
        }
    }
    fn buy_technology(&mut self, r: u16, capacity: u32) {
        if self.api.get(StoryKey::MELNORME_TECH_PROCEDURE) == 0 {
            self.api.npc(i32::from(BUY_NEW_TECH_INTRO));
            self.api.set(StoryKey::MELNORME_TECH_PROCEDURE, 1);
        }
        if r == BUY_NEW_TECH {
            let Some(i) = self.next_tech() else {
                self.buy_menu(capacity);
                return;
            };
            if !self.delta_credit(-150) {
                self.buy_menu(capacity);
                return;
            }
            self.grant_tech(i);
            self.api.npc(i32::from(OK_BUY_NEW_TECH_1) + i as i32);
        }
        let Some(i) = self.next_tech() else {
            self.api.npc(i32::from(NEW_TECH_ALL_GONE));
            self.buy_menu(capacity);
            return;
        };
        self.api.npc(i32::from(NEW_TECH_1) + i as i32);
        self.api.response(BUY_NEW_TECH, Handler::DoBuy, &[]);
        self.api.response(NO_BUY_NEW_TECH, Handler::DoBuy, &[]);
    }
    fn buy_information(&mut self, r: u16, capacity: u32) {
        if self.api.get(StoryKey::MELNORME_INFO_PROCEDURE) == 0 {
            self.api.npc(i32::from(BUY_INFO_INTRO));
            self.api.set(StoryKey::MELNORME_INFO_PROCEDURE, 1);
        } else if r == BUY_INFO {
            self.api.npc(i32::from(OK_BUY_INFO));
        } else {
            if !self.delta_credit(-75) {
                self.buy_menu(capacity);
                return;
            }
            self.info(r);
        }
        if !self.any_info() {
            self.api.npc(i32::from(INFO_ALL_GONE));
            self.buy_menu(capacity);
            return;
        }
        for (key, n, p) in [
            (StoryKey::MELNORME_EVENTS_INFO_STACK, 8, BUY_CURRENT_EVENTS),
            (StoryKey::MELNORME_ALIEN_INFO_STACK, 16, BUY_ALIEN_RACES),
            (StoryKey::MELNORME_HISTORY_INFO_STACK, 9, BUY_HISTORY),
        ] {
            if self.api.get(key) < n {
                self.api.response(p, Handler::DoBuy, &[]);
            }
        }
        self.api.response(DONE_BUYING_INFO, Handler::DoBuy, &[]);
    }
    pub(crate) fn new_rainbows(&self) -> u8 {
        let mask = u16::from_le_bytes([
            self.api.get(StoryKey::RAINBOW_WORLD0),
            self.api.get(StoryKey::RAINBOW_WORLD1),
        ]);
        (mask.count_ones() as u8).wrapping_sub(self.api.get(StoryKey::MELNORME_RAINBOW_COUNT))
    }
    pub(crate) fn do_sell(&mut self, r: u16) {
        let mut rainbows = self.new_rainbows();
        let mut queued = false;
        if r != SELL {
            if r == SELL_LIFE_DATA {
                let bio = self.api.ship().total_bio_mass;
                let added = bio.wrapping_mul(2) as i16;
                self.api.npc(i32::from(SOLD_LIFE_DATA1));
                self.api.number(i32::from(bio));
                self.api.npc(i32::from(SOLD_LIFE_DATA2));
                self.api.number(i32::from(added));
                self.api.npc(i32::from(SOLD_LIFE_DATA3));
                if rainbows != 0 {
                    self.api.npc(i32::from(WHAT_TO_SELL));
                    queued = true;
                }
                self.api.talk_segue(1);
                self.api.draw_cargo(255, 255);
                self.api.sleep(420);
                self.api.now();
                self.api.draw_cargo(8, 8);
                loop {
                    self.api.now();
                    let mut ship = self.api.ship();
                    if self.api.skip_sale() {
                        self.delta_credit(ship.total_bio_mass.wrapping_mul(2) as i16);
                        ship.total_bio_mass = 0;
                    } else {
                        ship.total_bio_mass = ship.total_bio_mass.wrapping_sub(1);
                        self.api.set_ship(ship);
                        self.delta_credit(2);
                    }
                    self.api.set_ship(ship);
                    self.api.draw_cargo(8, 8);
                    if ship.total_bio_mass == 0 {
                        break;
                    }
                }
                self.api.sleep(420);
                self.api.clear_display();
            } else {
                let added = i16::from(rainbows) * 500;
                self.api.npc(i32::from(SOLD_RAINBOW_LOCATIONS1));
                self.api.number(i32::from(rainbows));
                self.api.npc(i32::from(SOLD_RAINBOW_LOCATIONS2));
                self.api.number(i32::from(added));
                self.api.npc(i32::from(SOLD_RAINBOW_LOCATIONS3));
                self.api.set(
                    StoryKey::MELNORME_RAINBOW_COUNT,
                    rainbows.wrapping_add(self.api.get(StoryKey::MELNORME_RAINBOW_COUNT)),
                );
                rainbows = 0;
                self.delta_credit(added);
            }
            self.session.asked_to_buy = false;
        }
        if self.api.ship().total_bio_mass != 0 || rainbows != 0 {
            if !queued {
                self.api.npc(i32::from(WHAT_TO_SELL));
            }
            if self.api.ship().total_bio_mass != 0 {
                self.api.response(SELL_LIFE_DATA, Handler::DoSell, &[]);
            }
            if rainbows != 0 {
                self.api
                    .response(SELL_RAINBOW_LOCATIONS, Handler::DoSell, &[]);
            }
            self.api
                .response(DONE_SELLING, Handler::NatureOfConversation, &[]);
        } else {
            if r == SELL {
                self.api.npc(i32::from(NOTHING_TO_SELL));
            }
            self.api.disable(SELL);
            self.nature_of_conversation(r);
        }
    }
    pub(crate) fn nature_of_conversation(&mut self, mut r: u16) {
        if r == GET_ON_WITH_BUSINESS {
            self.api.set(StoryKey::MELNORME_YACK_STACK2, 5);
            r = 0;
        }
        self.delta_credit(0);
        let credit = self.credits();
        if r == 0 {
            let stack = self.api.get(StoryKey::MELNORME_YACK_STACK2).wrapping_sub(5);
            self.api.npc(i32::from(
                HELLO_AND_DOWN_TO_BUSINESS_1 + u16::from(stack.min(9)),
            ));
            self.api.set(
                StoryKey::MELNORME_YACK_STACK2,
                if stack < 9 {
                    stack + 6
                } else {
                    stack.wrapping_add(5)
                },
            );
        }
        if self.api.ship().fuel_on_board > 0
            || self.api.ship().total_bio_mass != 0
            || credit != 0
            || self.new_rainbows() != 0
        {
            if self.api.get(StoryKey::TRADED_WITH_MELNORME) == 0 {
                self.api.set(StoryKey::TRADED_WITH_MELNORME, 1);
                self.api.npc(i32::from(TRADING_INFO));
            }
            if r == 0 {
                self.api.npc(i32::from(BUY_OR_SELL));
                self.api.talk_segue(1);
                self.api.fade_palette(1, 420);
                self.api.talk_segue(u16::MAX);
            } else if r == WHY_TURNED_PURPLE {
                self.api.set(StoryKey::WHY_MELNORME_PURPLE, 1);
                self.api.npc(i32::from(TURNED_PURPLE_BECAUSE));
            } else if r == DONE_SELLING {
                self.api.npc(i32::from(OK_DONE_SELLING));
            } else if r == DONE_BUYING {
                self.api.npc(i32::from(OK_DONE_BUYING));
            }
            if self.api.get(StoryKey::WHY_MELNORME_PURPLE) == 0 {
                self.api
                    .response(WHY_TURNED_PURPLE, Handler::NatureOfConversation, &[]);
            }
            if !self.session.asked_to_buy {
                self.api.response(BUY, Handler::DoBuy, &[]);
            }
            if self.api.enabled(SELL) {
                self.api.response(SELL, Handler::DoSell, &[]);
            }
            self.api.response(GOODBYE, Handler::ExitConversation, &[]);
        } else if self.api.get(StoryKey::MELNORME_RESCUE_REFUSED) != 0 {
            self.api.npc(i32::from(CHANGED_MIND));
            self.api.response(YES_CHANGED_MIND, Handler::DoRescue, &[]);
            self.api
                .response(NO_CHANGED_MIND, Handler::ExitConversation, &[]);
        } else {
            self.offer_rescue();
        }
    }
    fn offer_rescue(&mut self) {
        let n = self.api.get(StoryKey::MELNORME_RESCUE_COUNT);
        self.api
            .npc(i32::from(RESCUE_EXPLANATION + u16::from(n.min(5))));
        if n < 5 {
            self.api.set(StoryKey::MELNORME_RESCUE_COUNT, n + 1);
        }
        self.api.npc(i32::from(SHOULD_WE_HELP_YOU));
        self.api.response(YES_HELP, Handler::DoRescue, &[]);
        self.api.response(NO_HELP, Handler::ExitConversation, &[]);
    }
}
