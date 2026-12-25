//! Conversations at the Arilou homeworld.

use super::{phrases::*, Dialogue, Handler, StoryKey};

impl<A: super::AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn arilou_home(&mut self, r: u16) {
        let last_stack = self.answer_home_response(r);
        let p_str = self.home_choices();
        self.offer_home_choices(&p_str, last_stack);
        self.offer_home_portal();
        self.offer_home_farewell();
    }

    /// Answers the player and returns the topic to offer first.
    fn answer_home_response(&mut self, r: u16) -> u8 {
        match r {
            CONFUSED_BY_HELLO => self.api.npc(i32::from(CONFUSED_RESPONSE)),
            HAPPY_BY_HELLO => self.api.npc(i32::from(HAPPY_RESPONSE)),
            MIFFED_BY_HELLO => self.api.npc(i32::from(MIFFED_RESPONSE)),
            OK_LETS_BE_FRIENDS => self.api.npc(i32::from(NO_ALLY_BUT_MUCH_GIVE)),
            WHAT_ABOUT_WAR => {
                self.api.npc(i32::from(ABOUT_WAR));
                self.api.set(StoryKey::ARILOU_STACK_1, 1_u8);
            }
            WHAT_ABOUT_URQUAN => {
                self.api.npc(i32::from(ABOUT_URQUAN));
                self.api.set(StoryKey::ARILOU_STACK_1, 2_u8);
            }
            TELL_ARILOU_ABOUT_TPET | WHAT_DO_ABOUT_TPET => {
                self.discuss_talking_pet(r);
                return 1;
            }
            LEARNED_ABOUT_UMGAH | UMGAH_ACTING_WEIRD | WHAT_DO_NOW => {
                return self.discuss_umgah(r);
            }
            WHAT_DID_ON_EARTH | WHY_DID_THIS | TELL_MORE => {
                self.discuss_earth(r);
                return 2;
            }
            WHAT_GIVE_ME => {
                self.api.npc(i32::from(ABOUT_PORTAL));
                self.api.set(StoryKey::KNOW_ARILOU_WANT_WRECK, 1_u8);
                self.api.disable(WHAT_GIVE_ME);
                return 3;
            }
            WHAT_ABOUT_TPET => {
                self.api.npc(i32::from(ABOUT_TPET));
                self.api.set(StoryKey::ARILOU_STACK_4, 1_u8);
            }
            ABOUT_PORTAL_AGAIN => {
                self.api.npc(i32::from(PORTAL_AGAIN));
                self.api.disable(ABOUT_PORTAL_AGAIN);
            }
            GOT_IT => self.give_portal_spawner(),
            _ => {}
        }
        0
    }

    fn discuss_talking_pet(&mut self, r: u16) {
        let (line, stage) = if r == TELL_ARILOU_ABOUT_TPET {
            (BAD_NEWS_ABOUT_TPET, 1_u8)
        } else {
            (DANGEROUS_BUT_USEFUL, 2_u8)
        };
        self.api.npc(i32::from(line));
        self.api.set(StoryKey::ARILOU_STACK_2, stage);
    }

    /// Returns the topic to offer first: the Umgah again once there is news.
    fn discuss_umgah(&mut self, r: u16) -> u8 {
        if r == UMGAH_ACTING_WEIRD {
            self.api.npc(i32::from(WELL_GO_CHECK));
            self.api.set(StoryKey::ARILOU_CHECKED_UMGAH, 1_u8);
            self.api.event(1, 0_u16, 10_u16, 0_u16, 14_u8);
            self.api.disable(UMGAH_ACTING_WEIRD);
            return 0;
        }
        if r == WHAT_DO_NOW {
            self.api.npc(i32::from(GO_FIND_OUT));
            self.api.set(StoryKey::ARILOU_CHECKED_UMGAH, 3_u8);
            return 0;
        }
        let has_news = self.api.get(StoryKey::ARILOU_CHECKED_UMGAH) == 2;
        let line = if has_news {
            UMGAH_UNDER_COMPULSION
        } else {
            NO_NEWS_YET
        };
        self.api.npc(i32::from(line));
        self.api.disable(LEARNED_ABOUT_UMGAH);
        u8::from(has_news)
    }

    fn discuss_earth(&mut self, r: u16) {
        let (line, stage) = match r {
            WHAT_DID_ON_EARTH => (DID_THIS, 1_u8),
            WHY_DID_THIS => (IDF_PARASITES, 2_u8),
            _ => (NOT_NOW, 3_u8),
        };
        self.api.npc(i32::from(line));
        self.api.set(StoryKey::ARILOU_STACK_3, stage);
    }

    fn give_portal_spawner(&mut self) {
        if i32::from(self.api.get(StoryKey::ARILOU_HOME_VISITS)) == 1 {
            self.api.npc(i32::from(CLEVER_HUMAN));
        }
        self.api.npc(i32::from(GIVE_PORTAL));
        self.api.set(StoryKey::PORTAL_KEY_ON_SHIP, 0_u8);
        self.api.set(StoryKey::PORTAL_SPAWNER, 1_u8);
        self.api.set(StoryKey::PORTAL_SPAWNER_ON_SHIP, 1_u8);
    }

    fn home_choices(&self) -> [u16; 4] {
        let mut p_str = [0; 4];
        match self.api.get(StoryKey::ARILOU_STACK_1) {
            0 => p_str[0_usize] = WHAT_ABOUT_WAR,
            1 => p_str[0_usize] = WHAT_ABOUT_URQUAN,
            _ => {}
        }
        if self.api.get(StoryKey::TALKING_PET) == 0 {
            p_str[1_usize] = self.umgah_choice();
        }
        match self.api.get(StoryKey::ARILOU_STACK_3) {
            0 => p_str[2_usize] = WHAT_DID_ON_EARTH,
            1 => p_str[2_usize] = WHY_DID_THIS,
            2 => p_str[2_usize] = TELL_MORE,
            _ => {}
        }
        if !(self.api.get(StoryKey::KNOW_ARILOU_WANT_WRECK) != 0) {
            p_str[3_usize] = WHAT_GIVE_ME;
        } else if !(self.api.get(StoryKey::ARILOU_STACK_4) != 0) {
            p_str[3_usize] = WHAT_ABOUT_TPET;
        }
        p_str
    }

    /// The Talking Pet topic, or the Umgah topic before the pet is known.
    fn umgah_choice(&self) -> u16 {
        if self.api.get(StoryKey::TALKING_PET_VISITS) != 0 {
            return match self.api.get(StoryKey::ARILOU_STACK_2) {
                0 => TELL_ARILOU_ABOUT_TPET,
                1 => WHAT_DO_ABOUT_TPET,
                _ => 0,
            };
        }
        if self.api.get(StoryKey::KNOW_UMGAH_ZOMBIES) == 0 {
            return 0;
        }
        let checked = self.api.get(StoryKey::ARILOU_CHECKED_UMGAH);
        if checked == 0 {
            UMGAH_ACTING_WEIRD
        } else if self.api.enabled(LEARNED_ABOUT_UMGAH) && self.api.enabled(UMGAH_ACTING_WEIRD) {
            LEARNED_ABOUT_UMGAH
        } else if checked == 2 {
            WHAT_DO_NOW
        } else {
            0
        }
    }

    fn offer_home_choices(&mut self, p_str: &[u16; 4], last_stack: u8) {
        if p_str[(last_stack) as usize] != 0 {
            self.api
                .response(p_str[(last_stack) as usize], Handler::ArilouHome, &[]);
        }
        for i in 0..4 {
            if (i != i32::from(last_stack)) && (p_str[(i) as usize] != 0) {
                self.api
                    .response(p_str[(i) as usize], Handler::ArilouHome, &[]);
            }
        }
    }

    fn offer_home_portal(&mut self) {
        if self.api.get(StoryKey::KNOW_ARILOU_WANT_WRECK) != 0 {
            if self.api.get(StoryKey::PORTAL_KEY_ON_SHIP) != 0 {
                self.api.response(GOT_IT, Handler::ArilouHome, &[]);
            } else if self.api.enabled(ABOUT_PORTAL_AGAIN)
                && !(self.api.get(StoryKey::PORTAL_SPAWNER) != 0)
            {
                self.api
                    .response(ABOUT_PORTAL_AGAIN, Handler::ArilouHome, &[]);
            }
        }
    }

    fn offer_home_farewell(&mut self) {
        if i32::from(self.api.get(StoryKey::ARILOU_MANNER)) != 3 {
            self.api
                .response(BEST_IF_I_KILLED_YOU, Handler::ExitConversation, &[]);
        }
        self.api
            .response(BYE_FRIENDLY_HOMEWORLD, Handler::ExitConversation, &[]);
    }
}
