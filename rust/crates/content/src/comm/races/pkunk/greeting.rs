//! How the Pkunk open a conversation.

use super::{phrases::*, Dialogue, PkunkApi, StoryKey};

impl<A: PkunkApi> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if i32::from((self.api.activity()) as u8) == 5 {
            self.api.npc(i32::from(OUT_TAKES));
            self.api.segue(0_u32);
            return;
        }
        let manner: u8 = self.api.get(StoryKey::PKUNK_MANNER);
        if i32::from(manner) == 2 {
            self.api.say_next(
                StoryKey::PKUNK_VISITS,
                &[
                    HATE_YOU_FOREVER_1,
                    HATE_YOU_FOREVER_2,
                    HATE_YOU_FOREVER_3,
                    HATE_YOU_FOREVER_4,
                ],
            );
            self.api.segue(1_u32);
        } else if i32::from(manner) == 1 {
            self.api.say_next(
                StoryKey::PKUNK_VISITS,
                &[
                    SPIRITUAL_PROBLEMS_1,
                    SPIRITUAL_PROBLEMS_2,
                    SPIRITUAL_PROBLEMS_3,
                    SPIRITUAL_PROBLEMS_4,
                ],
            );
            self.pkunk_angry(0_u16);
        } else if (i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7)) != 0 {
            self.greet_at_homeworld(manner);
        } else if (i32::from(self.api.get(StoryKey::PKUNK_MISSION)) & 1) == 0 {
            self.greet_in_space(manner);
        } else {
            self.api.say_next(
                StoryKey::PKUNK_MIGRATE_VISITS,
                &[
                    MIGRATING_SPACE_1,
                    MIGRATING_SPACE_2,
                    MIGRATING_SPACE_3,
                    MIGRATING_SPACE_4,
                    MIGRATING_SPACE_5,
                    MIGRATING_SPACE_6,
                    MIGRATING_SPACE_7,
                    MIGRATING_SPACE_8,
                ],
            );
            self.pkunk_migrate(0_u16);
        }
    }
    fn greet_at_homeworld(&mut self, manner: u8) {
        if !(self.api.get(StoryKey::CLEAR_SPINDLE) != 0) {
            self.api.npc(i32::from(GIVE_SPINDLE));
            self.api.set(StoryKey::CLEAR_SPINDLE, 1_u8);
            self.api.set(StoryKey::CLEAR_SPINDLE_ON_SHIP, 1_u8);
        } else if (!(self.api.get(StoryKey::PKUNK_SENSE_VICTOR) != 0)
            && (i32::from(self.api.date().0) > 2155))
            && !(self.api.get(StoryKey::KOHR_AH_FRENZY) != 0)
        {
            self.api.npc(i32::from(SENSE_KOHRAH_VICTORY));
            self.api.set(StoryKey::PKUNK_SENSE_VICTOR, 1_u8);
        }
        let mut visits = self.api.get(StoryKey::PKUNK_HOME_VISITS);
        if i32::from(manner) == 0 {
            visits = self.api.say_numbered(
                visits,
                &[
                    NEUTRAL_HOMEWORLD_HELLO_1,
                    NEUTRAL_HOMEWORLD_HELLO_2,
                    NEUTRAL_HOMEWORLD_HELLO_3,
                    NEUTRAL_HOMEWORLD_HELLO_4,
                ],
            );
        } else if (visits != 0) && self.ships_ready() {
            if i32::from(
                self.api
                    .escort_feasibility((uqm_engine::species::ship::PKUNK_SHIP) as u16),
            ) == 0
            {
                self.api.npc(i32::from(NO_ROOM));
            } else {
                self.api.npc(i32::from(SHIP_GIFT));
                self.prepare_ship();
            }
        } else {
            visits = self.api.say_numbered(
                visits,
                &[
                    FRIENDLY_HOMEWORLD_HELLO_1,
                    FRIENDLY_HOMEWORLD_HELLO_2,
                    FRIENDLY_HOMEWORLD_HELLO_3,
                    FRIENDLY_HOMEWORLD_HELLO_4,
                    FRIENDLY_HOMEWORLD_HELLO_5,
                    FRIENDLY_HOMEWORLD_HELLO_6,
                    FRIENDLY_HOMEWORLD_HELLO_7,
                    FRIENDLY_HOMEWORLD_HELLO_8,
                ],
            );
        }
        self.api.set(StoryKey::PKUNK_HOME_VISITS, visits);
        self.pkunk_home(0_u16);
    }
    fn greet_in_space(&mut self, manner: u8) {
        let mut visits = self.api.get(StoryKey::PKUNK_VISITS);
        if i32::from(manner) == 3 {
            visits = self.api.say_numbered(
                visits,
                &[
                    FRIENDLY_SPACE_HELLO_1,
                    FRIENDLY_SPACE_HELLO_2,
                    FRIENDLY_SPACE_HELLO_3,
                    FRIENDLY_SPACE_HELLO_4,
                    FRIENDLY_SPACE_HELLO_5,
                    FRIENDLY_SPACE_HELLO_6,
                    FRIENDLY_SPACE_HELLO_7,
                    FRIENDLY_SPACE_HELLO_8,
                ],
            );
            self.pkunk_friendly_space(0_u16);
        } else {
            visits = self.api.say_numbered(
                visits,
                &[
                    NEUTRAL_SPACE_HELLO_1,
                    NEUTRAL_SPACE_HELLO_2,
                    NEUTRAL_SPACE_HELLO_3,
                    NEUTRAL_SPACE_HELLO_4,
                ],
            );
            self.pkunk_neutral_space(0_u16);
        }
        self.api.set(StoryKey::PKUNK_VISITS, visits);
    }
}
