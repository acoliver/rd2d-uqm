//! What the Druuge sell, paid for in crew.

use super::{phrases::*, Dialogue, DruugeApi, Handler, StoryKey};

const DRUUGE_SHIP: u16 = uqm_engine::species::ship::DRUUGE_SHIP as u16;

impl<A: DruugeApi> Dialogue<'_, A> {
    pub(crate) fn buy(&mut self, r: u16) {
        match r {
            WANT_TO_BUY | IM_READY_TO_BUY => self.list_goods(),
            BUY_DRUUGE_SHIP => self.buy_ship(),
            BUY_ROSY_SPHERE => self.buy_artifact(
                &[StoryKey::ROSY_SPHERE_ON_SHIP, StoryKey::ROSY_SPHERE],
                BOUGHT_SPHERE,
            ),
            BUY_ART_1 => self.buy_artifact(&[StoryKey::ARTIFACT_2_ON_SHIP], BOUGHT_ART_1),
            BUY_ART_2 => self.buy_artifact(&[StoryKey::ARTIFACT_3_ON_SHIP], BOUGHT_ART_2),
            BUY_FUEL => self.buy_fuel(),
            _ => {}
        }
        self.api.response(BUY_DRUUGE_SHIP, Handler::Buy, &[]);
        for (sold, offer) in [
            (StoryKey::ROSY_SPHERE, BUY_ROSY_SPHERE),
            (StoryKey::ARTIFACT_2_ON_SHIP, BUY_ART_1),
            (StoryKey::ARTIFACT_3_ON_SHIP, BUY_ART_2),
        ] {
            if self.api.get(sold) == 0 {
                self.api.response(offer, Handler::Buy, &[]);
            }
        }
        self.api.response(BUY_FUEL, Handler::Buy, &[]);
        self.api.response(DONE_BUYING, Handler::TradeWorld, &[]);
    }

    fn list_goods(&mut self) {
        self.api.npc(i32::from(READY_TO_SELL));
        for (sold, line) in [
            (StoryKey::ROSY_SPHERE, HAVE_SPHERE),
            (StoryKey::ARTIFACT_2_ON_SHIP, HAVE_ART_1),
            (StoryKey::ARTIFACT_3_ON_SHIP, HAVE_ART_2),
        ] {
            if self.api.get(sold) == 0 {
                self.api.npc(i32::from(line));
            }
        }
        self.api.npc(i32::from(SHIPS_AND_FUEL));
        self.api.set(StoryKey::KNOW_DRUUGE_SLAVERS, 3);
    }

    fn buy_ship(&mut self) {
        if !self.has_crew_for(100) {
            return;
        }
        if self.api.escort_feasibility(DRUUGE_SHIP) == 0 {
            self.api.npc(i32::from(NOT_ENOUGH_ROOM));
            return;
        }
        self.pay_with_crew(100, 0);
        self.api.add_escorts(DRUUGE_SHIP, 1);
        self.api.npc(i32::from(BOUGHT_SHIP));
    }

    fn buy_fuel(&mut self) {
        if self.has_crew_for(10) {
            self.pay_with_crew(10, 10 * 100);
            self.api.npc(i32::from(BOUGHT_FUEL));
        }
    }

    fn buy_artifact(&mut self, flags: &[StoryKey], thanks: u16) {
        if self.has_crew_for(100) {
            self.pay_with_crew(100, 0);
            for &flag in flags {
                self.api.set(flag, 1);
            }
            self.api.npc(i32::from(thanks));
        }
    }

    fn has_crew_for(&mut self, price: u8) -> bool {
        let enough = i32::from(self.api.ship().crew_enlisted) >= i32::from(price);
        if !enough {
            self.api.npc(i32::from(NOT_ENOUGH_CREW));
        }
        enough
    }

    fn pay_with_crew(&mut self, price: u8, fuel: i16) {
        self.api.gauges(-i16::from(price), fuel, 0);
        self.session.slavery_count = self.session.slavery_count.wrapping_add(u16::from(price));
    }
}
