//! How the Utwig open a conversation.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey, UTWIG_SHIP};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if (self.api.activity() as u8) == 5 {
            self.api.npc(i32::from(OUT_TAKES));
            self.api.segue(0);
            return;
        }
        if self.api.get(StoryKey::UTWIG_HOSTILE) != 0 {
            self.greet_hostile();
        } else if self.api.alliance(UTWIG_SHIP) == 1 {
            if self.at_homeworld() {
                self.greet_ally_at_homeworld();
            } else {
                self.greet_ally_in_space();
            }
        } else if self.at_bomb_world() {
            self.api.say_next(
                StoryKey::BOMB_VISITS,
                &[BOMB_WORLD_HELLO_1, BOMB_WORLD_HELLO_2],
            );
            self.bomb_world(0_u16);
        } else {
            self.greet_neutral();
        }
    }

    fn greet_hostile(&mut self) {
        if self.at_bomb_world() {
            self.api.say_next(
                StoryKey::BOMB_VISITS,
                &[HOSTILE_BOMB_HELLO_1, HOSTILE_BOMB_HELLO_2],
            );
        } else if self.at_homeworld() {
            self.api.say_next(
                StoryKey::UTWIG_HOME_VISITS,
                &[HOSTILE_HOMEWORLD_HELLO_1, HOSTILE_HOMEWORLD_HELLO_2],
            );
        } else {
            self.api.say_next(
                StoryKey::UTWIG_VISITS,
                &[HOSTILE_SPACE_HELLO_1, HOSTILE_SPACE_HELLO_2],
            );
        }
        if self.api.get(StoryKey::ULTRON_CONDITION) == 0 || self.at_bomb_world() {
            self.api.segue(1);
        } else {
            self.api
                .response(HEY_WAIT_GOT_ULTRON, Handler::ExitConversation, &[]);
        }
    }

    fn greet_ally_at_homeworld(&mut self) {
        self.api.say_next(
            StoryKey::UTWIG_HOME_VISITS,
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
        let mission = self.api.get(StoryKey::UTWIG_SUPOX_MISSION);
        if mission == 1 {
            self.api.say_next(
                StoryKey::UTWIG_VISITS,
                &[HELLO_BEFORE_KOHRAH_SPACE_1, HELLO_BEFORE_KOHRAH_SPACE_2],
            );
            self.before_kohr_ah(0_u16);
        } else if mission < 5 {
            self.api.say_next(
                StoryKey::UTWIG_VISITS,
                &[HELLO_DURING_KOHRAH_SPACE_1, HELLO_DURING_KOHRAH_SPACE_2],
            );
        } else {
            self.api.say_next(
                StoryKey::UTWIG_VISITS,
                &[HELLO_AFTER_KOHRAH_SPACE_1, HELLO_AFTER_KOHRAH_SPACE_2],
            );
            self.after_kohr_ah(0_u16);
        }
    }

    fn greet_neutral(&mut self) {
        if self.at_homeworld() {
            self.api.say_next(
                StoryKey::UTWIG_HOME_VISITS,
                &[
                    NEUTRAL_HOMEWORLD_HELLO_1,
                    NEUTRAL_HOMEWORLD_HELLO_2,
                    NEUTRAL_HOMEWORLD_HELLO_3,
                    NEUTRAL_HOMEWORLD_HELLO_4,
                ],
            );
        } else {
            self.api.say_next(
                StoryKey::UTWIG_VISITS,
                &[NEUTRAL_SPACE_HELLO_1, NEUTRAL_SPACE_HELLO_2],
            );
        }
        self.neutral_utwig(0_u16);
    }
}
