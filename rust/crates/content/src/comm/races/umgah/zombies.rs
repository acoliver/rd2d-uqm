//! Conversations about the Umgah zombies.

use crate::comm::races::script::{Name, TextFragment};

use super::{phrases::*, Dialogue, Handler, StoryKey};

impl<A: super::UmgahApi> Dialogue<'_, A> {
    pub(crate) fn zombies(&mut self, r: i32) {
        if self.api.get(StoryKey::MET_NORMAL_UMGAH) != 0 {
            self.answer_known_zombies(r);
        } else {
            self.answer_unknown_zombies(r);
        }
    }

    fn answer_known_zombies(&mut self, r: i32) {
        if r == WHATS_UP_ZOMBIES {
            self.api.npc(GENERAL_INFO_ZOMBIE);
            self.api.disable(WHATS_UP_ZOMBIES as u16);
        } else if r == HOW_GOES_TPET {
            self.api.npc(WHAT_TPET);
            self.api.disable(HOW_GOES_TPET as u16);
        } else if r == YOU_TOLD_US {
            self.api.npc(SADLY_IT_DIED);
            self.api.disable(YOU_TOLD_US as u16);
        }
        if self.api.enabled(WHATS_UP_ZOMBIES as u16) && self.api.enabled(HOW_GOES_TPET as u16) {
            self.api
                .response(WHATS_UP_ZOMBIES as u16, Handler::Zombies, &[]);
        }
        if self.api.enabled(HOW_GOES_TPET as u16) {
            self.api
                .response(HOW_GOES_TPET as u16, Handler::Zombies, &[]);
        } else if self.api.enabled(YOU_TOLD_US as u16) {
            self.api.response(YOU_TOLD_US as u16, Handler::Zombies, &[]);
        } else {
            self.api
                .response(DONT_BELIEVE as u16, Handler::CombatIsInevitable, &[]);
        }
        if self.api.enabled(WHATS_UP_ZOMBIES as u16) && !self.api.enabled(HOW_GOES_TPET as u16) {
            self.api
                .response(WHATS_UP_ZOMBIES as u16, Handler::Zombies, &[]);
        }
        self.api
            .response(THREAT as u16, Handler::CombatIsInevitable, &[]);
        self.api
            .response(BYE_UNKNOWN as u16, Handler::CombatIsInevitable, &[]);
    }

    fn answer_unknown_zombies(&mut self, r: i32) {
        let last_stack = match r {
            EVIL_BLOBBIES => {
                self.api.npc(YES_VERY_EVIL);
                self.api.disable(EVIL_BLOBBIES as u16);
                0
            }
            WE_VINDICATOR0 => {
                self.api.npc(GOOD_FOR_YOU_1);
                self.api.disable(WE_VINDICATOR0 as u16);
                1
            }
            COME_IN_PEACE => {
                self.api.npc(GOOD_FOR_YOU_2);
                self.api.disable(COME_IN_PEACE as u16);
                1
            }
            KNOW_ANY_JOKES => {
                self.api.npc(JOKE_1);
                self.api.disable(KNOW_ANY_JOKES as u16);
                2
            }
            BETTER_JOKE => {
                self.api.npc(JOKE_2);
                self.api.disable(BETTER_JOKE as u16);
                2
            }
            NOT_VERY_FUNNY => {
                self.api.npc(YES_WE_ARE);
                self.api.disable(NOT_VERY_FUNNY as u16);
                2
            }
            WHAT_ABOUT_TPET => {
                self.api.npc(WHAT_TPET);
                self.api.disable(WHAT_ABOUT_TPET as u16);
                3
            }
            GIVE_UP_OR_DIE => {
                self.api.npc(NOT_GIVE_UP);
                self.api.segue(1);
                return;
            }
            ARILOU_TOLD_US => {
                self.api.npc(THEN_DIE);
                self.api.segue(1);
                self.api.set(StoryKey::KNOW_UMGAH_ZOMBIES, 1);
                self.api.set(StoryKey::UMGAH_VISITS, 0);
                return;
            }
            _ => 0,
        };
        let mut topics = [0; 4];
        self.set_unknown_topics(&mut topics);
        self.offer_unknown_topics(&topics, last_stack);
        self.api
            .response(BYE_ZOMBIE as u16, Handler::CombatIsInevitable, &[]);
    }

    fn set_unknown_topics(&self, topics: &mut [i32; 4]) {
        topics[0] = if self.api.enabled(EVIL_BLOBBIES as u16) {
            EVIL_BLOBBIES
        } else {
            GIVE_UP_OR_DIE
        };
        if self.api.enabled(WE_VINDICATOR0 as u16) {
            topics[1] = WE_VINDICATOR0;
        } else if self.api.enabled(COME_IN_PEACE as u16) {
            topics[1] = COME_IN_PEACE;
        }
        if self.api.enabled(KNOW_ANY_JOKES as u16) {
            topics[2] = KNOW_ANY_JOKES;
        } else if self.api.enabled(BETTER_JOKE as u16) {
            topics[2] = BETTER_JOKE;
        } else if self.api.enabled(NOT_VERY_FUNNY as u16) {
            topics[2] = NOT_VERY_FUNNY;
        }
        topics[3] = if self.api.enabled(WHAT_ABOUT_TPET as u16) {
            WHAT_ABOUT_TPET
        } else {
            ARILOU_TOLD_US
        };
    }

    fn offer_unknown_topics(&mut self, topics: &[i32; 4], last_stack: usize) {
        if topics[last_stack] != 0 {
            self.offer_unknown_topic(topics[last_stack]);
        }
        for (stack, &topic) in topics.iter().enumerate() {
            if stack != last_stack && topic != 0 {
                self.offer_unknown_topic(topic);
            }
        }
    }

    fn offer_unknown_topic(&mut self, topic: i32) {
        if topic == WE_VINDICATOR0 {
            self.api.response(
                topic as u16,
                Handler::Zombies,
                &[
                    TextFragment::phrase(WE_VINDICATOR0 as u16),
                    TextFragment::Name(Name::Commander),
                    TextFragment::phrase(WE_VINDICATOR1 as u16),
                    TextFragment::Name(Name::Ship),
                    TextFragment::phrase(WE_VINDICATOR2 as u16),
                ],
            );
        } else {
            self.api.response(topic as u16, Handler::Zombies, &[]);
        }
    }
}
