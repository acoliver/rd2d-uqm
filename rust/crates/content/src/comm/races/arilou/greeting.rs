//! How the Arilou open a conversation.

use super::{phrases::*, Dialogue, Handler, StoryKey};

impl<A: super::AllianceApi<Handler>> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if i32::from((self.api.activity()) as u8) == 5 {
            self.api.npc(i32::from(OUT_TAKES));
            self.api.segue(0_u32);
            return;
        }
        if !(self.api.get(StoryKey::MET_ARILOU) != 0) {
            self.first_contact();
            return;
        }
        let manner = self.api.get(StoryKey::ARILOU_MANNER);
        if i32::from(manner) == 2 {
            self.hostile_greeting();
        } else if i32::from(manner) == 1 {
            self.angry_greeting();
        } else {
            self.friendly_greeting();
        }
    }

    fn first_contact(&mut self) {
        let (phrase, handler) = if i32::from(self.api.get(StoryKey::ARILOU_SPACE_SIDE)) <= 1 {
            (INIT_HELLO, Handler::FriendlySpaceArilou)
        } else {
            (FRDLY_HOMEWORLD_HELLO_1, Handler::ArilouHome)
        };
        self.api.npc(i32::from(phrase));
        if handler == Handler::ArilouHome {
            self.api.set(StoryKey::ARILOU_HOME_VISITS, 1_u8);
        }
        self.api.response(CONFUSED_BY_HELLO, handler, &[]);
        self.api.response(HAPPY_BY_HELLO, handler, &[]);
        self.api.response(MIFFED_BY_HELLO, handler, &[]);
        self.api.set(StoryKey::MET_ARILOU, 1_u8);
    }

    fn hostile_greeting(&mut self) {
        self.api.say_next(
            StoryKey::ARILOU_VISITS,
            &[
                HOSTILE_GOODBYE_1,
                HOSTILE_GOODBYE_2,
                HOSTILE_GOODBYE_3,
                HOSTILE_GOODBYE_4,
            ],
        );
        self.api.segue(0_u32);
    }

    fn angry_greeting(&mut self) {
        if i32::from(self.api.get(StoryKey::ARILOU_SPACE_SIDE)) > 1 {
            self.angry_home_greeting();
        } else {
            self.api.say_next(
                StoryKey::ARILOU_VISITS,
                &[ANGRY_SPACE_HELLO_1, ANGRY_SPACE_HELLO_2],
            );
            self.angry_space_arilou(0_u16);
        }
    }

    fn angry_home_greeting(&mut self) {
        self.api.npc(i32::from(INIT_ANGRY_HWLD_HELLO));
        self.api.set(StoryKey::ARILOU_HOME_VISITS, 1_u8);
        self.angry_home_arilou(0_u16);
    }

    fn friendly_greeting(&mut self) {
        if i32::from(self.api.get(StoryKey::ARILOU_SPACE_SIDE)) <= 1 {
            self.api.say_next(
                StoryKey::ARILOU_VISITS,
                &[
                    FRIENDLY_SPACE_HELLO_1,
                    FRIENDLY_SPACE_HELLO_2,
                    FRIENDLY_SPACE_HELLO_3,
                    FRIENDLY_SPACE_HELLO_4,
                ],
            );
            self.friendly_space_arilou(0_u16);
        } else {
            self.friendly_home_greeting();
            self.arilou_home(0_u16);
        }
    }

    fn friendly_home_greeting(&mut self) {
        if !(self.api.get(StoryKey::PORTAL_SPAWNER) != 0)
            && (self.api.get(StoryKey::KNOW_ARILOU_WANT_WRECK) != 0)
        {
            self.api.say_next(
                StoryKey::NO_PORTAL_VISITS,
                &[GOT_PART_YET_1, GOT_PART_YET_1],
            );
        } else {
            self.api.say_next(
                StoryKey::ARILOU_HOME_VISITS,
                &[
                    FRDLY_HOMEWORLD_HELLO_1,
                    FRDLY_HOMEWORLD_HELLO_2,
                    FRDLY_HOMEWORLD_HELLO_3,
                    FRDLY_HOMEWORLD_HELLO_4,
                ],
            );
        }
    }
}
