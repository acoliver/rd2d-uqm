//! Conversations with allied Orz.

use super::{phrases::*, Dialogue, Handler, OrzApi, StoryKey};

impl<A: OrzApi> Dialogue<'_, A> {
    pub(crate) fn orz_allied(&mut self, r: u16) {
        if r == WHATS_UP_ALLY {
            self.say_allied_general_info();
            self.api.disable(WHATS_UP_ALLY);
        } else if r == MORE_ABOUT_YOU {
            self.say_allied_personal_info();
            self.api.disable(MORE_ABOUT_YOU);
        } else if r == ABOUT_ANDRO_1 {
            self.api.npc(i32::from(FORGET_ANDRO_1));
            self.api.set(StoryKey::ORZ_ANDRO_STATE, 1_u8);
        } else if r == ABOUT_ANDRO_2 {
            self.api.npc(i32::from(FORGET_ANDRO_2));
            self.api.set(StoryKey::ORZ_ANDRO_STATE, 2_u8);
        }
        self.offer_allied_responses();
    }

    fn say_allied_general_info(&mut self) {
        self.api.say_next(
            StoryKey::ORZ_GENERAL_INFO,
            &[
                GENERAL_INFO_ALLY_1,
                GENERAL_INFO_ALLY_2,
                GENERAL_INFO_ALLY_3,
                GENERAL_INFO_ALLY_4,
            ],
        );
    }

    fn say_allied_personal_info(&mut self) {
        self.api.say_next(
            StoryKey::ORZ_PERSONAL_INFO,
            &[ABOUT_US_1, ABOUT_US_2, ABOUT_US_3, ABOUT_US_4],
        );
    }

    fn offer_allied_responses(&mut self) {
        if i32::from(self.api.get(StoryKey::ORZ_ANDRO_STATE)) == 0 {
            self.api.response(ABOUT_ANDRO_1, Handler::OrzAllied, &[]);
        } else if i32::from(self.api.get(StoryKey::ORZ_ANDRO_STATE)) == 1 {
            self.api.response(ABOUT_ANDRO_2, Handler::OrzAllied, &[]);
        } else {
            self.api
                .response(ABOUT_ANDRO_3, Handler::ExitConversation, &[]);
        }
        self.offer_enabled_allied_questions();
        self.api.response(BYE_ALLY, Handler::ExitConversation, &[]);
    }

    fn offer_enabled_allied_questions(&mut self) {
        if self.api.enabled(WHATS_UP_ALLY) {
            self.api.response(WHATS_UP_ALLY, Handler::OrzAllied, &[]);
        }
        if self.api.enabled(MORE_ABOUT_YOU) {
            self.api.response(MORE_ABOUT_YOU, Handler::OrzAllied, &[]);
        }
    }
}
