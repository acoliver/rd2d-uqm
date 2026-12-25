//! Conversations with friendly Arilou in space.

use super::{phrases::*, Dialogue, Handler, StoryKey};

impl<A: super::AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn friendly_space_arilou(&mut self, r: u16) {
        self.answer_space_question(r);
        self.offer_space_responses();
    }

    fn answer_space_question(&mut self, r: u16) {
        if r == CONFUSED_BY_HELLO {
            self.api.npc(i32::from(CONFUSED_RESPONSE));
        } else if r == HAPPY_BY_HELLO {
            self.api.npc(i32::from(HAPPY_RESPONSE));
        } else if r == MIFFED_BY_HELLO {
            self.api.npc(i32::from(MIFFED_RESPONSE));
        } else if (r == WHATS_UP_1) || (r == WHATS_UP_2) {
            self.api.say_next(
                StoryKey::ARILOU_INFO,
                &[
                    GENERAL_INFO_1,
                    GENERAL_INFO_2,
                    GENERAL_INFO_3,
                    GENERAL_INFO_4,
                ],
            );
            self.api.disable(WHATS_UP_2);
        } else if r == WHY_YOU_HERE {
            self.api.npc(i32::from(LEARN_THINGS));
            self.api.set(StoryKey::ARILOU_STACK_5, 1_u8);
        } else if r == WHAT_THINGS {
            self.api.npc(i32::from(THESE_THINGS));
            self.api.set(StoryKey::ARILOU_STACK_5, 2_u8);
        } else if r == WHY_DO_IT {
            self.api.npc(i32::from(DO_IT_BECAUSE));
            self.api.set(StoryKey::ARILOU_STACK_5, 3_u8);
        } else if (r == GIVE_ME_INFO_1) || (r == GIVE_ME_INFO_2) {
            self.answer_hints();
        }
    }

    fn answer_hints(&mut self) {
        let visits = self.api.get(StoryKey::ARILOU_HINTS);
        let next = self.api.say_numbered(
            visits,
            &[
                ARILOU_HINTS_1,
                ARILOU_HINTS_2,
                ARILOU_HINTS_3,
                ARILOU_HINTS_4,
            ],
        );
        if visits == 1 && i32::from(self.api.get(StoryKey::KNOW_ABOUT_SHATTERED)) < 2 {
            self.api.set(StoryKey::KNOW_ABOUT_SHATTERED, 2_u8);
        } else if visits == 2 {
            self.api.set(StoryKey::KNOW_URQUAN_STORY, 1_u8);
            self.api.set(StoryKey::KNOW_KOHR_AH_STORY, 1_u8);
        }
        self.api.set(StoryKey::ARILOU_HINTS, next);
        self.api.disable(GIVE_ME_INFO_2);
    }

    fn offer_space_responses(&mut self) {
        match self.api.get(StoryKey::ARILOU_STACK_5) {
            0 => {
                self.api
                    .response(WHY_YOU_HERE, Handler::FriendlySpaceArilou, &[]);
            }
            1 => {
                self.api
                    .response(WHAT_THINGS, Handler::FriendlySpaceArilou, &[]);
            }
            2 => {
                self.api
                    .response(WHY_DO_IT, Handler::FriendlySpaceArilou, &[]);
            }
            _ => {}
        }
        if self.api.enabled(WHATS_UP_2) {
            if i32::from(self.api.get(StoryKey::ARILOU_INFO)) == 0 {
                self.api
                    .response(WHATS_UP_1, Handler::FriendlySpaceArilou, &[]);
            } else {
                self.api
                    .response(WHATS_UP_2, Handler::FriendlySpaceArilou, &[]);
            }
        }
        if self.api.enabled(GIVE_ME_INFO_2) {
            if i32::from(self.api.get(StoryKey::ARILOU_HINTS)) == 0 {
                self.api
                    .response(GIVE_ME_INFO_1, Handler::FriendlySpaceArilou, &[]);
            } else {
                self.api
                    .response(GIVE_ME_INFO_2, Handler::FriendlySpaceArilou, &[]);
            }
        }
        self.api
            .response(BYE_FRIENDLY_SPACE, Handler::ExitConversation, &[]);
    }
}
