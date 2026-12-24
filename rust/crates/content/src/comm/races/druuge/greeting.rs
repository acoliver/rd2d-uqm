//! How the Druuge open a conversation.

use super::{phrases::*, Dialogue, DruugeApi, StoryKey};

impl<A: DruugeApi> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if self.api.activity() as u8 == 5 {
            self.api.npc(i32::from(OUT_TAKES));
            self.api.segue(0);
        } else if self.api.get(StoryKey::DRUUGE_MANNER) != 0 {
            if self.at_trade_world() {
                self.api.say_next(
                    StoryKey::DRUUGE_HOME_VISITS,
                    &[HSTL_TRADE_WORLD_HELLO_1, HSTL_TRADE_WORLD_HELLO_2],
                );
                self.api.segue(1);
            } else {
                self.threaten_in_space();
            }
        } else if self.at_trade_world() {
            self.welcome_to_trade_world();
            self.trade_world(0);
        } else if self.at_bomb_planet() {
            self.greet_at_bomb_planet();
            self.bomb_ambush(0);
        } else if self.api.get(StoryKey::ATTACKED_DRUUGE) != 0 {
            self.threaten_in_space();
        } else if self.is_defenseless() {
            self.api.say_next(
                StoryKey::DRUUGE_SALVAGE,
                &[SALVAGE_YOUR_SHIP_1, SALVAGE_YOUR_SHIP_2],
            );
            self.api.segue(1);
            self.session.attempted_salvage = true;
        } else {
            self.api.say_next(
                StoryKey::DRUUGE_VISITS,
                &[INIT_SPACE_HELLO, SUBSEQUENT_SPACE_HELLO],
            );
            self.space(0);
        }
    }

    fn threaten_in_space(&mut self) {
        self.api.say_next(
            StoryKey::DRUUGE_VISITS,
            &[HOSTILE_SPACE_HELLO_1, HOSTILE_SPACE_HELLO_2],
        );
        self.api.segue(1);
    }

    /// No escorts, and no gun, blaster or cannon in any module slot.
    fn is_defenseless(&self) -> bool {
        !self.api.has_escorts()
            && !self
                .api
                .ship()
                .module_slots
                .iter()
                .any(|module| (9..=11).contains(module))
    }

    fn greet_at_bomb_planet(&mut self) {
        if self.api.get(StoryKey::BOMB_VISITS) != 0 {
            self.api.npc(i32::from(SUBSEQ_BOMB_WORLD_HELLO));
        } else {
            self.api.npc(i32::from(INIT_BOMB_WORLD_HELLO));
            self.api.set(StoryKey::BOMB_VISITS, 1);
        }
    }

    fn welcome_to_trade_world(&mut self) {
        self.api.say_next(
            StoryKey::DRUUGE_HOME_VISITS,
            &[
                INITIAL_TRADE_WORLD_HELLO,
                SSQ_TRADE_WORLD_HELLO_1,
                SSQ_TRADE_WORLD_HELLO_2,
                SSQ_TRADE_WORLD_HELLO_3,
                SSQ_TRADE_WORLD_HELLO_4,
            ],
        );
        if self.api.get(StoryKey::ATTACKED_DRUUGE) != 0
            && self.api.get(StoryKey::DRUUGE_DISCLAIMER) == 0
        {
            self.api.set(StoryKey::DRUUGE_DISCLAIMER, 1);
        }
        self.scan_cargo();
    }

    fn scan_cargo(&mut self) {
        let has_maidens = self.api.get(StoryKey::MAIDENS_ON_SHIP) != 0;
        self.remark_once(has_maidens, StoryKey::SCANNED_MAIDENS, SCAN_MAIDENS);
        let fragments = if self.api.get(StoryKey::FRAGMENTS_BOUGHT) < 2 {
            SCAN_FRAGMENTS
        } else {
            ENOUGH_FRAGMENTS
        };
        let has_fragments = self.has_egg_case();
        self.remark_once(has_fragments, StoryKey::SCANNED_FRAGMENTS, fragments);
        let has_caster = self.api.get(StoryKey::BURV_BROADCASTERS_ON_SHIP) != 0;
        self.remark_once(has_caster, StoryKey::SCANNED_CASTER, SCAN_DRUUGE_CASTER);
        let has_spawner = self.api.get(StoryKey::PORTAL_SPAWNER_ON_SHIP) != 0;
        self.remark_once(has_spawner, StoryKey::SCANNED_SPAWNER, SCAN_ARILOU_SPAWNER);
    }

    fn remark_once(&mut self, aboard: bool, scanned: StoryKey, remark: u16) {
        if aboard && self.api.get(scanned) == 0 {
            self.api.npc(i32::from(remark));
            self.api.set(scanned, 1);
        }
    }
}
