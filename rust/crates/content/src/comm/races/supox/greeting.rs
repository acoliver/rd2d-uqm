//! How the Supox open a conversation.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey, SUPOX_SHIP};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if (self.api.activity() as u8) == 5 {
            self.api.npc(i32::from(OUT_TAKES));
            self.api.segue(0);
        } else if self.api.get(StoryKey::SUPOX_HOSTILE) != 0 {
            self.api.say_next(
                StoryKey::SUPOX_VISITS,
                &[HOSTILE_SPACE_HELLO_1, HOSTILE_SPACE_HELLO_2],
            );
            self.api.segue(0);
        } else if self.api.alliance(SUPOX_SHIP) == 1 {
            if self.at_homeworld() {
                self.greet_ally_at_homeworld();
            } else {
                self.greet_ally_in_space();
            }
        } else {
            self.greet_neutral();
        }
    }

    fn at_homeworld(&self) -> bool {
        (self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 7)) != 0
    }

    fn greet_ally_at_homeworld(&mut self) {
        self.api.say_next(
            StoryKey::SUPOX_HOME_VISITS,
            &[
                ALLIED_HOMEWORLD_HELLO_1,
                ALLIED_HOMEWORLD_HELLO_2,
                ALLIED_HOMEWORLD_HELLO_3,
                ALLIED_HOMEWORLD_HELLO_4,
            ],
        );
        self.allied_home(0_u16);
    }

    fn greet_ally_in_space(&mut self) {
        match self.api.get(StoryKey::UTWIG_SUPOX_MISSION) {
            1 => {
                self.api.say_next(
                    StoryKey::SUPOX_VISITS,
                    &[HELLO_BEFORE_KOHRAH_SPACE_1, HELLO_BEFORE_KOHRAH_SPACE_2],
                );
                self.before_kohr_ah(0_u16);
            }
            0 | 2..=4 => self.api.say_next(
                StoryKey::SUPOX_VISITS,
                &[HELLO_DURING_KOHRAH_SPACE_1, HELLO_DURING_KOHRAH_SPACE_2],
            ),
            _ => {
                self.api.say_next(
                    StoryKey::SUPOX_VISITS,
                    &[HELLO_AFTER_KOHRAH_SPACE_1, HELLO_AFTER_KOHRAH_SPACE_2],
                );
                self.after_kohr_ah(0_u16);
            }
        }
    }

    fn greet_neutral(&mut self) {
        if self.at_homeworld() {
            self.api.say_next(
                StoryKey::SUPOX_HOME_VISITS,
                &[NEUTRAL_HOMEWORLD_HELLO_1, NEUTRAL_HOMEWORLD_HELLO_2],
            );
        } else {
            self.api.say_next(
                StoryKey::SUPOX_VISITS,
                &[NEUTRAL_SPACE_HELLO_1, NEUTRAL_SPACE_HELLO_2],
            );
        }
        self.neutral_supox(0_u16);
    }
}
