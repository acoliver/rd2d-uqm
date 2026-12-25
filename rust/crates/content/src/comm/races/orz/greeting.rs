//! How the Orz open a conversation.

use super::{phrases::*, Dialogue, OrzApi, StoryKey};

impl<A: OrzApi> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if i32::from(self.api.activity() as u8) == 5 {
            self.api.npc(i32::from(OUT_TAKES));
            self.api.segue(0_u32);
            return;
        }
        if self.api.get(StoryKey::MET_ORZ_BEFORE) == 0 {
            self.api.npc(i32::from(INIT_HELLO));
        }
        let manner = self.api.get(StoryKey::ORZ_MANNER);
        if i32::from(manner) == 2 {
            self.greet_hostile();
        } else if i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 6) != 0 {
            self.greet_taalo(manner);
        } else if i32::from(manner) == 3
            && i32::from(
                self.api
                    .alliance(uqm_engine::species::ship::ORZ_SHIP as u16),
            ) == 1
        {
            self.greet_allied();
        } else if i32::from(manner) != 1 {
            self.greet_neutral();
        } else {
            self.greet_angry();
        }
        self.mark_first_meeting();
    }

    fn greet_hostile(&mut self) {
        self.api.palette(1);
        self.api
            .say_next(StoryKey::ORZ_VISITS, &[HOSTILE_HELLO_1, HOSTILE_HELLO_2]);
        self.api.segue(1_u32);
    }

    fn greet_taalo(&mut self, manner: u8) {
        let lines = if i32::from(manner) != 1 {
            [FRIENDLY_ALLIED_TAALO_HELLO_1, FRIENDLY_ALLIED_TAALO_HELLO_2]
        } else {
            [ANGRY_TAALO_HELLO_1, ANGRY_TAALO_HELLO_2]
        };
        self.api.say_next(StoryKey::TAALO_VISITS, &lines);
        self.taalo_world(0_u16);
    }

    fn greet_allied(&mut self) {
        if i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7) != 0 {
            self.api.say_next(
                StoryKey::ORZ_HOME_VISITS,
                &[
                    ALLIED_HOMEWORLD_HELLO_1,
                    ALLIED_HOMEWORLD_HELLO_2,
                    ALLIED_HOMEWORLD_HELLO_3,
                    ALLIED_HOMEWORLD_HELLO_4,
                ],
            );
        } else {
            self.api.say_next(
                StoryKey::ORZ_VISITS,
                &[
                    ALLIED_SPACE_HELLO_1,
                    ALLIED_SPACE_HELLO_2,
                    ALLIED_SPACE_HELLO_3,
                    ALLIED_SPACE_HELLO_4,
                ],
            );
        }
        self.orz_allied(0_u16);
    }

    fn greet_neutral(&mut self) {
        if i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7) != 0 {
            self.api.say_next(
                StoryKey::ORZ_HOME_VISITS,
                &[
                    NEUTRAL_HOMEWORLD_HELLO_1,
                    NEUTRAL_HOMEWORLD_HELLO_2,
                    NEUTRAL_HOMEWORLD_HELLO_3,
                    NEUTRAL_HOMEWORLD_HELLO_4,
                ],
            );
        } else {
            self.api.say_next(
                StoryKey::ORZ_VISITS,
                &[
                    NEUTRAL_SPACE_HELLO_1,
                    NEUTRAL_SPACE_HELLO_2,
                    NEUTRAL_SPACE_HELLO_3,
                    NEUTRAL_SPACE_HELLO_4,
                ],
            );
        }
        self.orz_neutral(0_u16);
    }

    fn greet_angry(&mut self) {
        if i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7) != 0 {
            self.api.say_next(
                StoryKey::ORZ_HOME_VISITS,
                &[ANGRY_HOMEWORLD_HELLO_1, ANGRY_HOMEWORLD_HELLO_2],
            );
        } else {
            self.api.say_next(
                StoryKey::ORZ_VISITS,
                &[ANGRY_SPACE_HELLO_1, ANGRY_SPACE_HELLO_2],
            );
        }
        self.orz_angry(0_u16);
    }

    fn mark_first_meeting(&mut self) {
        if self.api.get(StoryKey::MET_ORZ_BEFORE) == 0 {
            self.api.set(StoryKey::MET_ORZ_BEFORE, 1_u8);
            self.api.talking(false);
            self.api.talk_segue(1_u16);
            self.api.talking(true);
        }
    }
}
