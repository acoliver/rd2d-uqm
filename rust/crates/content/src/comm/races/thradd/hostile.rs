//! Thraddash hostile conversations.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn thradd_hostile(&mut self, r: u16) {
        self.answer_hostile_topic(r);
        self.offer_hostile_news();
        self.offer_thraddash_history();
        self.offer_submission();
        self.offer_friendship();
        self.offer_urquan_topics();
        self.offer_hostile_departure();
    }

    fn answer_hostile_topic(&mut self, r: u16) {
        self.answer_hostile_news(r);
        self.answer_thraddash_history(r);
        self.answer_relationship(r);
    }

    fn answer_hostile_news(&mut self, r: u16) {
        if r == WHATS_UP_HOSTILE_1 {
            self.api.npc(i32::from(GENERAL_INFO_HOSTILE_1));
            self.api.set(StoryKey::THRADD_INFO, 1_u8);
            self.api.disable(WHATS_UP_HOSTILE_2);
        } else if r == WHATS_UP_HOSTILE_2 {
            let visits = self.api.get(StoryKey::THRADD_INFO);
            let mut next = visits.wrapping_add(1);
            match visits {
                1 => self.api.npc(i32::from(GENERAL_INFO_HOSTILE_2)),
                2 => self.api.npc(i32::from(GENERAL_INFO_HOSTILE_3)),
                3 => {
                    self.api.npc(i32::from(GENERAL_INFO_HOSTILE_4));
                    next = visits;
                }
                _ => {}
            }
            self.api.set(StoryKey::THRADD_INFO, next);
            self.api.disable(WHATS_UP_HOSTILE_2);
        }
    }

    fn answer_thraddash_history(&mut self, r: u16) {
        let response = if r == WHAT_ABOUT_YOU_1 {
            Some((ABOUT_US_1, 1))
        } else if r == WHAT_ABOUT_YOU_2 {
            Some((ABOUT_US_2, 2))
        } else if r == WHAT_ABOUT_URQUAN_1 {
            Some((ABOUT_URQUAN_1, 3))
        } else if r == WHAT_ABOUT_URQUAN_2 {
            Some((ABOUT_URQUAN_2, 4))
        } else {
            None
        };
        if let Some((phrase, stage)) = response {
            self.answer_and_set(phrase, StoryKey::THRADD_STACK_1, stage);
        }
    }

    fn answer_relationship(&mut self, r: u16) {
        let response = if r == BE_FRIENDS_1 {
            Some((NO_FRIENDS_1, StoryKey::THRADD_HOSTILE_STACK_3, 1))
        } else if r == BE_FRIENDS_2 {
            self.api.npc(i32::from(NO_FRIENDS_2));
            self.api.disable(BE_FRIENDS_2);
            return;
        } else if r == HOW_IMPRESSED_URQUAN_1 {
            Some((IMPRESSED_LIKE_SO_1, StoryKey::THRADD_HOSTILE_STACK_4, 1))
        } else if r == HOW_IMPRESSED_URQUAN_2 {
            Some((IMPRESSED_LIKE_SO_2, StoryKey::THRADD_MISSION, 5))
        } else {
            None
        };
        if let Some((phrase, key, value)) = response {
            self.answer_and_set(phrase, key, value);
        }
    }

    fn answer_and_set(&mut self, phrase: u16, key: StoryKey, value: u8) {
        self.api.npc(i32::from(phrase));
        self.api.set(key, value);
    }

    fn offer_hostile_news(&mut self) {
        if self.api.get(StoryKey::THRADD_INFO) == 0 {
            self.api
                .response(WHATS_UP_HOSTILE_1, Handler::ThraddHostile, &[]);
        } else if self.api.enabled(WHATS_UP_HOSTILE_2) {
            self.api
                .response(WHATS_UP_HOSTILE_2, Handler::ThraddHostile, &[]);
        }
    }

    fn offer_thraddash_history(&mut self) {
        match self.api.get(StoryKey::THRADD_STACK_1) {
            0 => self
                .api
                .response(WHAT_ABOUT_YOU_1, Handler::ThraddHostile, &[]),
            1 => self
                .api
                .response(WHAT_ABOUT_YOU_2, Handler::ThraddHostile, &[]),
            2 => self
                .api
                .response(WHAT_ABOUT_URQUAN_1, Handler::ThraddHostile, &[]),
            3 => self
                .api
                .response(WHAT_ABOUT_URQUAN_2, Handler::ThraddHostile, &[]),
            4 if self.api.get(StoryKey::KOHR_AH_FRENZY) == 0 => {
                self.api.response(GOT_IDEA, Handler::ExitConversation, &[])
            }
            4 => self.api.set(StoryKey::THRADD_STACK_1, 5_u8),
            _ => {}
        }
    }

    fn offer_submission(&mut self) {
        let response = if self.api.get(StoryKey::THRADD_HOSTILE_STACK_2) == 0 {
            SUBMIT_1
        } else {
            SUBMIT_2
        };
        self.api.response(response, Handler::ExitConversation, &[]);
    }

    fn offer_friendship(&mut self) {
        if self.api.get(StoryKey::THRADD_HOSTILE_STACK_3) == 0 {
            self.api.response(BE_FRIENDS_1, Handler::ThraddHostile, &[]);
        } else if self.api.enabled(BE_FRIENDS_2) {
            self.api.response(BE_FRIENDS_2, Handler::ThraddHostile, &[]);
        }
    }

    fn offer_urquan_topics(&mut self) {
        if self.api.get(StoryKey::THRADD_MISSION) == 4 {
            let response = if self.api.get(StoryKey::THRADD_HOSTILE_STACK_4) == 0 {
                HOW_IMPRESSED_URQUAN_1
            } else {
                HOW_IMPRESSED_URQUAN_2
            };
            self.api.response(response, Handler::ThraddHostile, &[]);
        }
    }

    fn offer_hostile_departure(&mut self) {
        let response = if self.api.get(StoryKey::THRADD_HOSTILE_STACK_5) == 0 {
            BYE_HOSTILE_1
        } else {
            BYE_HOSTILE_2
        };
        self.api.response(response, Handler::ExitConversation, &[]);
    }
}
