//! Conversations before and after the Syreen ambush the Mycon.

use super::{phrases::*, Dialogue, Handler, StoryKey, SyreenApi};

impl<A: SyreenApi> Dialogue<'_, A> {
    pub(crate) fn ambush_ready(&mut self, r: i32) {
        if r == REPEAT_PLAN {
            self.api.npc(OK_REPEAT_PLAN);
            self.api.disable((REPEAT_PLAN) as u16);
        }
        if self.api.enabled((REPEAT_PLAN) as u16) {
            self.api
                .response((REPEAT_PLAN) as u16, Handler::AmbushReady, &[]);
        }
        self.api
            .response((BYE_BEFORE_AMBUSH) as u16, Handler::FriendlyExit, &[]);
    }

    pub(crate) fn after_ambush(&mut self, r: i32) {
        if r == WHAT_NOW_AFTER_AMBUSH {
            self.api.npc(DO_THIS_AFTER_AMBUSH);
            self.api.disable((WHAT_NOW_AFTER_AMBUSH) as u16);
        } else if r == WHAT_ABOUT_YOU {
            self.api.npc(ABOUT_ME);
            self.api.disable((WHAT_ABOUT_YOU) as u16);
        } else if r == WHATS_UP_AFTER_AMBUSH {
            self.api.say_next(
                StoryKey::SYREEN_INFO,
                &[
                    GENERAL_INFO_AFTER_AMBUSH_1,
                    GENERAL_INFO_AFTER_AMBUSH_2,
                    GENERAL_INFO_AFTER_AMBUSH_3,
                    GENERAL_INFO_AFTER_AMBUSH_4,
                ],
            );
            self.api.disable((WHATS_UP_AFTER_AMBUSH) as u16);
        }
        if self.api.enabled((WHAT_ABOUT_YOU) as u16) {
            self.api
                .response((WHAT_ABOUT_YOU) as u16, Handler::AfterAmbush, &[]);
        } else if !(i32::from(self.api.get(StoryKey::PLAYER_HAD_SEX)) != 0) {
            self.api
                .response((WHAT_ABOUT_US) as u16, Handler::Foreplay, &[]);
        }
        if self.api.enabled((WHAT_NOW_AFTER_AMBUSH) as u16) {
            self.api
                .response((WHAT_NOW_AFTER_AMBUSH) as u16, Handler::AfterAmbush, &[]);
        }
        if self.api.enabled((WHATS_UP_AFTER_AMBUSH) as u16) {
            self.api
                .response((WHATS_UP_AFTER_AMBUSH) as u16, Handler::AfterAmbush, &[]);
        }
        self.api
            .response((BYE_AFTER_AMBUSH) as u16, Handler::FriendlyExit, &[]);
    }
}
