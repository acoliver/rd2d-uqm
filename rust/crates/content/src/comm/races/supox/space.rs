//! Conversations with allied Supox ships before and after the Kohr-Ah war.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn before_kohr_ah(&mut self, r: u16) {
        if r == WHATS_UP_BEFORE_SPACE {
            self.api.say_next(
                StoryKey::SUPOX_INFO,
                &[GENERAL_INFO_BEFORE_SPACE_1, GENERAL_INFO_BEFORE_SPACE_2],
            );
            self.api.disable(WHATS_UP_BEFORE_SPACE);
        } else if r == WHAT_NOW_BEFORE_SPACE {
            self.api.npc(i32::from(DO_THIS_BEFORE_SPACE));
            self.api.disable(WHAT_NOW_BEFORE_SPACE);
        }
        for question in [WHATS_UP_BEFORE_SPACE, WHAT_NOW_BEFORE_SPACE] {
            if self.api.enabled(question) {
                self.api.response(question, Handler::BeforeKohrAh, &[]);
            }
        }
        self.api
            .response(BYE_BEFORE_SPACE, Handler::ExitConversation, &[]);
    }

    pub(crate) fn after_kohr_ah(&mut self, r: u16) {
        if r == WHATS_UP_AFTER_SPACE {
            self.api.say_next(
                StoryKey::SUPOX_INFO,
                &[GENERAL_INFO_AFTER_SPACE_1, GENERAL_INFO_AFTER_SPACE_2],
            );
            self.api.disable(WHATS_UP_AFTER_SPACE);
        } else if r == WHAT_NOW_AFTER_SPACE {
            self.api.npc(i32::from(DO_THIS_AFTER_SPACE));
            self.api.disable(WHAT_NOW_AFTER_SPACE);
        }
        for question in [WHATS_UP_AFTER_SPACE, WHAT_NOW_AFTER_SPACE] {
            if self.api.enabled(question) {
                self.api.response(question, Handler::AfterKohrAh, &[]);
            }
        }
        self.api
            .response(BYE_AFTER_SPACE, Handler::ExitConversation, &[]);
    }
}
