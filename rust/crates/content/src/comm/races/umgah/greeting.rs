//! Umgah conversation openings.

use super::{phrases::*, Dialogue, StoryKey};

impl<A: super::UmgahApi> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if self.api.get(StoryKey::UMGAH_HOSTILE) != 0 {
            self.greet_hostile();
        } else if self.api.get(StoryKey::UMGAH_ZOMBIE_BLOBBIES) != 0 {
            self.greet_zombies();
        } else if self.api.get(StoryKey::TALKING_PET) == 0 {
            self.greet_pre_zombie();
        } else {
            self.greet_reward();
        }
    }

    fn greet_hostile(&mut self) {
        self.api.say_next(
            StoryKey::UMGAH_VISITS,
            &[
                HOSTILE_HELLO_1,
                HOSTILE_HELLO_2,
                HOSTILE_HELLO_3,
                HOSTILE_HELLO_4,
            ],
        );
        self.api.segue(1);
    }

    fn greet_zombies(&mut self) {
        let mut visits = self.api.get(StoryKey::UMGAH_VISITS);
        if self.api.get(StoryKey::TALKING_PET_VISITS) != 0 {
            visits = self.api.say_numbered(
                visits,
                &[
                    DESTROY_INTERFERER_1,
                    DESTROY_INTERFERER_2,
                    DESTROY_INTERFERER_3,
                    DESTROY_INTERFERER_4,
                ],
            );
            self.api.segue(1);
        } else if self.api.get(StoryKey::KNOW_UMGAH_ZOMBIES) != 0 {
            visits = self.api.say_numbered(
                visits,
                &[
                    REVEALED_ZOMBIE_HELLO_1,
                    REVEALED_ZOMBIE_HELLO_2,
                    REVEALED_ZOMBIE_HELLO_3,
                    REVEALED_ZOMBIE_HELLO_4,
                ],
            );
            self.api.segue(1);
        } else {
            visits = self.api.say_numbered(
                visits,
                &[
                    UNKNOWN_ZOMBIE_HELLO_1,
                    UNKNOWN_ZOMBIE_HELLO_2,
                    UNKNOWN_ZOMBIE_HELLO_3,
                    UNKNOWN_ZOMBIE_HELLO_4,
                ],
            );
            self.zombies(0);
        }
        self.api.set(StoryKey::UMGAH_VISITS, visits);
    }

    fn greet_pre_zombie(&mut self) {
        if self.at_homeworld() {
            self.api.say_next(
                StoryKey::UMGAH_HOME_VISITS,
                &[
                    HWLD_PRE_ZOMBIE_HELLO_1,
                    HWLD_PRE_ZOMBIE_HELLO_2,
                    HWLD_PRE_ZOMBIE_HELLO_3,
                    HWLD_PRE_ZOMBIE_HELLO_4,
                ],
            );
        } else {
            self.api.say_next(
                StoryKey::UMGAH_VISITS,
                &[
                    SPACE_PRE_ZOMBIE_HELLO_1,
                    SPACE_PRE_ZOMBIE_HELLO_2,
                    SPACE_PRE_ZOMBIE_HELLO_3,
                    SPACE_PRE_ZOMBIE_HELLO_4,
                ],
            );
        }
        self.normal_umgah(0);
    }

    fn greet_reward(&mut self) {
        if self.at_homeworld() {
            self.api.npc(POST_ZOMBIE_HWLD_HELLO);
            self.umgah_reward(0);
        } else {
            self.api.say_next(
                StoryKey::UMGAH_VISITS,
                &[REWARD_AT_HOMEWORLD_1, REWARD_AT_HOMEWORLD_2],
            );
            self.api.segue(0);
        }
    }

    fn at_homeworld(&self) -> bool {
        i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7) != 0
    }
}
