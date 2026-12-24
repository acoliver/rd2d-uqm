//! Syreen dialogue, ported from syreenc.c.

use crate::comm::races::script::Name;
pub(crate) use uqm_engine::StoryKey;
mod ambush;
mod intro;
mod normal;
mod phrases;
mod romance;
use phrases::*;
pub mod api;
pub(crate) use api::SyreenApi;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    FriendlyExit,
    Sex,
    Foreplay,
    AfterAmbush,
    AmbushReady,
    SyreenShuttle,
    NormalSyreen,
    InitialSyreen,
    SyreenVault,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: SyreenApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: i32) {
        match h {
            Handler::FriendlyExit => self.friendly_exit(r),
            Handler::Sex => self.sex(r),
            Handler::Foreplay => self.foreplay(r),
            Handler::AfterAmbush => self.after_ambush(r),
            Handler::AmbushReady => self.ambush_ready(r),
            Handler::SyreenShuttle => self.syreen_shuttle(r),
            Handler::NormalSyreen => self.normal_syreen(r),
            Handler::InitialSyreen => self.initial_syreen(r),
            Handler::SyreenVault => self.syreen_vault(r),
        }
    }
    pub(crate) fn friendly_exit(&mut self, r: i32) {
        self.api.segue(0);
        if r == BYE {
            self.api.npc(GOODBYE);
        } else if ((r == IM_ON_MY_WAY) || (r == DOING_THIS_FOR_YOU)) || (r == IF_I_DIE) {
            self.api.npc(GOOD_LUCK);
        } else if r == BYE_BEFORE_VAULT {
            self.api.npc(GOODBYE_BEFORE_VAULT);
        } else if r == BYE_AFTER_VAULT {
            self.api.npc(GOODBYE_AFTER_VAULT);
        } else if r == BYE_BEFORE_AMBUSH {
            self.api.npc(GOODBYE_BEFORE_AMBUSH);
        } else if r == BYE_AFTER_AMBUSH {
            self.api.npc(GOODBYE_AFTER_AMBUSH);
        } else {
            if r == HANDS_OFF {
                self.api.npc(OK_WONT_USE_HANDS);
            } else if r == NOT_MUCH_MORE_TO_SAY {
                self.api.npc(THEN_STOP_TALKING);
            }
            self.api.npc(LATER);
            self.api.npc(SEX_GOODBYE);
            self.api.talk_segue(2_u16);
            self.api.fade_palette(0_u16, (840 / 2) as i16);
            self.api.talk_segue((!0_u16 as i32) as u16);
            self.api.set(StoryKey::PLAYER_HAD_SEX, 1_u8);
            self.api.set(StoryKey::PLAYER_HAVING_SEX, 0_u8);
        }
    }
    pub(crate) fn syreen_shuttle(&mut self, r: i32) {
        if r == WHATS_NEXT_STEP {
            self.api.npc(OPEN_VAULT);
            self.api.disable((WHATS_NEXT_STEP) as u16);
        } else if r == WHAT_DO_I_GET_FOR_THIS {
            self.api.npc(GRATITUDE);
            self.api.disable((WHAT_DO_I_GET_FOR_THIS) as u16);
        } else if r == NOT_SURE {
            self.api.npc(PLEASE);
            self.api.disable((NOT_SURE) as u16);
        } else if r == WHERE_IS_IT {
            self.api.npc(DONT_KNOW_WHERE);
            self.api.npc(GIVE_SHUTTLE);
            self.api.set(StoryKey::SYREEN_SHUTTLE, 1_u8);
            self.api.set(StoryKey::SYREEN_SHUTTLE_ON_SHIP, 1_u8);
            self.api.disable((WHERE_IS_IT) as u16);
        } else if r == BEEN_THERE {
            self.api.npc(GREAT);
            self.api.npc(GIVE_SHUTTLE);
            self.api.set(StoryKey::SYREEN_SHUTTLE, 1_u8);
            self.api.set(StoryKey::SYREEN_SHUTTLE_ON_SHIP, 1_u8);
            self.api.disable((BEEN_THERE) as u16);
        }
        if self.api.enabled((WHATS_NEXT_STEP) as u16) {
            self.api
                .response((WHATS_NEXT_STEP) as u16, Handler::SyreenShuttle, &[]);
        } else {
            if !(i32::from(self.api.get(StoryKey::KNOW_SYREEN_VAULT)) != 0) {
                if self.api.enabled((WHERE_IS_IT) as u16) {
                    self.api
                        .response((WHERE_IS_IT) as u16, Handler::SyreenShuttle, &[]);
                }
            } else {
                if self.api.enabled((BEEN_THERE) as u16) {
                    self.api
                        .response((BEEN_THERE) as u16, Handler::SyreenShuttle, &[]);
                }
            }
            if !(self.api.enabled((WHERE_IS_IT) as u16)) || !(self.api.enabled((BEEN_THERE) as u16))
            {
                self.api
                    .response((IM_ON_MY_WAY) as u16, Handler::FriendlyExit, &[]);
                self.api
                    .response((DOING_THIS_FOR_YOU) as u16, Handler::FriendlyExit, &[]);
                self.api
                    .response((IF_I_DIE) as u16, Handler::FriendlyExit, &[]);
            }
        }
        if self.api.enabled((WHAT_DO_I_GET_FOR_THIS) as u16) {
            self.api
                .response((WHAT_DO_I_GET_FOR_THIS) as u16, Handler::SyreenShuttle, &[]);
        }
        if self.api.enabled((NOT_SURE) as u16) {
            self.api
                .response((NOT_SURE) as u16, Handler::SyreenShuttle, &[]);
        }
    }

    pub(crate) fn initial_syreen(&mut self, r: i32) {
        if r == WE_ARE_VICE_SQUAD {
            self.api.npc(OK_VICE);
            self.api.npc(HOW_CAN_YOU_BE_HERE);
        } else if r == WE_ARE_THE_ONE_FOR_YOU_BABY {
            self.api.npc(MAYBE_CAPTAIN);
            self.api.npc(HOW_CAN_YOU_BE_HERE);
        } else if r == WE_ARE_VINDICATOR0 {
            self.api.npc(WELCOME_VINDICATOR0);
            if !(self.api.using_speech()) {
                self.api.npc_name(Name::Commander);
                self.api.npc(WELCOME_VINDICATOR1);
                self.api.npc_name(Name::Ship);
                self.api.npc(WELCOME_VINDICATOR2);
            }
            self.api.npc(HOW_CAN_YOU_BE_HERE);
        } else if r == WE_ARE_IMPRESSED {
            self.api.npc(SO_AM_I_CAPTAIN);
            self.api.npc(HOW_CAN_YOU_BE_HERE);
        } else if r == I_NEED_YOU {
            self.api.npc(OK_NEED);
            self.api.disable((I_NEED_YOU) as u16);
            self.api.disable((I_NEED_TOUCH_O_VISION) as u16);
        } else if r == I_NEED_TOUCH_O_VISION {
            self.api.npc(TOUCH_O_VISION);
            self.api.disable((I_NEED_YOU) as u16);
            self.api.disable((I_NEED_TOUCH_O_VISION) as u16);
        }
        self.api
            .response((WE_HERE_TO_HELP) as u16, Handler::NormalSyreen, &[]);
        self.api
            .response((WE_NEED_HELP) as u16, Handler::NormalSyreen, &[]);
        if self.api.enabled((I_NEED_YOU) as u16) {
            self.api
                .response((I_NEED_YOU) as u16, Handler::InitialSyreen, &[]);
        }
        if self.api.enabled((I_NEED_TOUCH_O_VISION) as u16) {
            self.api
                .response((I_NEED_TOUCH_O_VISION) as u16, Handler::InitialSyreen, &[]);
        }
    }
    pub(crate) fn plan_ambush(&mut self, _r: i32) {
        self.api.npc(OK_FOUND_VAULT);
        self.api.set(StoryKey::MYCON_AMBUSH, 1_u8);
        self.api.set(StoryKey::SYREEN_HOME_VISITS, 0_u8);
        self.api
            .response((WHATS_MY_REWARD) as u16, Handler::Foreplay, &[]);
        self.api
            .response((BYE_AFTER_VAULT) as u16, Handler::FriendlyExit, &[]);
    }
    pub(crate) fn syreen_vault(&mut self, r: i32) {
        if r == VAULT_HINT {
            self.api.npc(OK_HINT);
            self.api.disable((VAULT_HINT) as u16);
        }
        if self.api.enabled((VAULT_HINT) as u16) {
            self.api
                .response((VAULT_HINT) as u16, Handler::SyreenVault, &[]);
        }
        self.api
            .response((BYE_BEFORE_VAULT) as u16, Handler::FriendlyExit, &[]);
    }

    pub fn post_syreen_enc(&mut self) {}
    pub fn initialize(&mut self) {
        self.api.segue(0);
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
