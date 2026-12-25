//! The captain's reward.

use super::{phrases::*, Dialogue, Handler, StoryKey, SyreenApi};

impl<A: SyreenApi> Dialogue<'_, A> {
    pub(crate) fn foreplay(&mut self, r: i32) {
        if (r == WHATS_MY_REWARD) || (r == WHAT_ABOUT_US) {
            if r == WHATS_MY_REWARD {
                self.api.npc(HERES_REWARD);
            } else {
                self.api.npc(ABOUT_US);
            }
            self.api.npc(MORE_COMFORTABLE);
            self.api.talk_segue(1_u16);
            self.api.fade_palette(1_u16, 840_i16);
            self.api.talk_segue((!0_u16 as i32) as u16);
            self.api.set(StoryKey::PLAYER_HAVING_SEX, 1_u8);
        } else if r == WHY_LIGHTS_OFF {
            self.api.npc(LIGHTS_OFF_BECAUSE);
            self.api.disable((WHY_LIGHTS_OFF) as u16);
        } else if r == EVIL_MONSTER {
            self.api.npc(NOT_EVIL_MONSTER);
            self.api.disable((EVIL_MONSTER) as u16);
        }
        if self.api.enabled((WHY_LIGHTS_OFF) as u16) {
            self.api
                .response((WHY_LIGHTS_OFF) as u16, Handler::Foreplay, &[]);
        } else if self.api.enabled((EVIL_MONSTER) as u16) {
            self.api
                .response((EVIL_MONSTER) as u16, Handler::Foreplay, &[]);
        } else {
            self.api.response((DISEASE) as u16, Handler::Sex, &[]);
        }
        self.api.response((IN_THE_SPIRIT) as u16, Handler::Sex, &[]);
        self.api.response((WHAT_IN_MIND) as u16, Handler::Sex, &[]);
        self.api
            .response((HANDS_OFF) as u16, Handler::FriendlyExit, &[]);
    }

    pub(crate) fn sex(&mut self, r: i32) {
        if r == IN_THE_SPIRIT {
            self.api.npc(OK_SPIRIT);
        } else if r == WHAT_IN_MIND {
            self.api.npc(SOMETHING_LIKE_THIS);
        } else if r == DISEASE {
            self.api.npc(JUST_RELAX);
        } else if r == WHAT_HAPPENS_IF_I_TOUCH_THIS {
            self.api.npc(THIS_HAPPENS);
            self.api.disable((WHAT_HAPPENS_IF_I_TOUCH_THIS) as u16);
        } else if r == ARE_YOU_SURE_THIS_IS_OK {
            self.api.npc(YES_SURE);
            self.api.disable((ARE_YOU_SURE_THIS_IS_OK) as u16);
        } else if r == BOY_THEY_NEVER_TAUGHT {
            self.api.npc(THEN_LET_ME_TEACH);
            self.api.disable((BOY_THEY_NEVER_TAUGHT) as u16);
        }
        if (!(self.api.enabled((WHAT_HAPPENS_IF_I_TOUCH_THIS) as u16))
            && !(self.api.enabled((ARE_YOU_SURE_THIS_IS_OK) as u16)))
            && !(self.api.enabled((BOY_THEY_NEVER_TAUGHT) as u16))
        {
            self.api
                .response((NOT_MUCH_MORE_TO_SAY) as u16, Handler::FriendlyExit, &[]);
        } else {
            if self.api.enabled((WHAT_HAPPENS_IF_I_TOUCH_THIS) as u16) {
                self.api
                    .response((WHAT_HAPPENS_IF_I_TOUCH_THIS) as u16, Handler::Sex, &[]);
            }
            if self.api.enabled((ARE_YOU_SURE_THIS_IS_OK) as u16) {
                self.api
                    .response((ARE_YOU_SURE_THIS_IS_OK) as u16, Handler::Sex, &[]);
            }
            if self.api.enabled((BOY_THEY_NEVER_TAUGHT) as u16) {
                self.api
                    .response((BOY_THEY_NEVER_TAUGHT) as u16, Handler::Sex, &[]);
            }
        }
    }
}
