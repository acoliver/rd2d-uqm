//! Mycon dialogue, ported from myconc.c.
pub(crate) use uqm_engine::StoryKey;
mod conversation;
mod greeting;
mod phrases;
mod ramble;
use phrases::*;
pub mod api;
pub(crate) use api::MyconApi;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    CombatIsInevitable,
    SunDevice,
    TrickMycon,
    NormalMycon,
}
#[derive(Default)]
pub struct Session {
    made_choice: i32,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
    pub session: &'a mut Session,
}
impl<A: MyconApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: i32) {
        match h {
            Handler::CombatIsInevitable => self.combat_is_inevitable(r),
            Handler::SunDevice => self.sun_device(r),
            Handler::TrickMycon => self.trick_mycon(r),
            Handler::NormalMycon => self.normal_mycon(r),
        }
    }
    pub(crate) fn combat_is_inevitable(&mut self, r: i32) {
        self.api.segue(1);
        if r == BYE_SPACE {
            self.api.npc(BYE_AND_DIE_SPACE);
        } else if r == BYE_HOMEWORLD {
            self.api.npc(BYE_AND_DIE_HOMEWORLD);
        } else if r == LIKE_TO_LAND {
            self.api.npc(NEVER_LET_LAND);
        } else if r == BYE_SUN_DEVICE {
            self.api.npc(GOODBYE_SUN_DEVICE);
            self.api.segue(0);
        } else {
            self.do_ramble(r);
            if !((i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7)) != 0) {
                self.api.npc(BYE_AND_DIE_SPACE);
            } else {
                self.api.npc(BYE_AND_DIE_HOMEWORLD);
            }
        }
        self.session.made_choice = 0;
    }
    pub(crate) fn sun_device(&mut self, r: i32) {
        if r == WHATS_UP_SUN_DEVICE {
            self.api.npc(GENERAL_INFO_SUN_DEVICE);
            self.api.disable((WHATS_UP_SUN_DEVICE) as u16);
        } else if r == HOW_GOES_IMPLANTING {
            self.api.npc(UNFORSEEN_DELAYS);
            self.api.disable((HOW_GOES_IMPLANTING) as u16);
        } else if r == I_HAVE_A_CUNNING_PLAN {
            self.api.npc(WONT_FALL_FOR_TRICK);
            self.api.set(StoryKey::NO_TRICK_AT_SUN, 1_u8);
        }
        if self.api.enabled((WHATS_UP_SUN_DEVICE) as u16) {
            self.api
                .response((WHATS_UP_SUN_DEVICE) as u16, Handler::SunDevice, &[]);
        }
        if i32::from(self.api.get(StoryKey::MYCON_FELL_FOR_AMBUSH)) != 0 {
            if self.api.enabled((HOW_GOES_IMPLANTING) as u16)
                && (i32::from(self.api.get(StoryKey::MYCON_FELL_FOR_AMBUSH)) != 0)
            {
                self.api
                    .response((HOW_GOES_IMPLANTING) as u16, Handler::SunDevice, &[]);
            }
            self.api
                .response((LIKE_TO_LAND) as u16, Handler::CombatIsInevitable, &[]);
        } else if (i32::from(self.api.get(StoryKey::MYCON_AMBUSH)) != 0)
            && !(i32::from(self.api.get(StoryKey::NO_TRICK_AT_SUN)) != 0)
        {
            self.api
                .response((I_HAVE_A_CUNNING_PLAN) as u16, Handler::SunDevice, &[]);
        }
        self.api
            .response((BYE_SUN_DEVICE) as u16, Handler::CombatIsInevitable, &[]);
    }
    pub(crate) fn trick_mycon(&mut self, r: i32) {
        if r == I_HAVE_A_CUNNING_PLAN {
            self.api.npc(TELL_US_ABOUT_WORLD);
            self.api.disable((I_HAVE_A_CUNNING_PLAN) as u16);
        } else if r == CLUE_1 {
            self.api.npc(RESPONSE_1);
            self.api.disable((CLUE_1) as u16);
        } else if r == CLUE_2 {
            self.api.npc(RESPONSE_2);
            self.api.disable((CLUE_2) as u16);
        } else if r == CLUE_3 {
            self.api.npc(RESPONSE_3);
            self.api.disable((CLUE_3) as u16);
        }
        if (!self.api.enabled((CLUE_1) as u16) && !self.api.enabled((CLUE_2) as u16))
            && !self.api.enabled((CLUE_3) as u16)
        {
            self.api.npc(WE_GO_TO_IMPLANT);
            self.api.segue(0);
            self.api.set(StoryKey::MYCON_FELL_FOR_AMBUSH, 1_u8);
            self.api.event(1, 0, 0, 0, 13);
        } else {
            self.api.npc(AMBUSH_TAIL);
        }
        if self.api.enabled((CLUE_1) as u16) {
            self.api.response((CLUE_1) as u16, Handler::TrickMycon, &[]);
        }
        if self.api.enabled((CLUE_2) as u16) {
            self.api.response((CLUE_2) as u16, Handler::TrickMycon, &[]);
        }
        if self.api.enabled((CLUE_3) as u16) {
            self.api.response((CLUE_3) as u16, Handler::TrickMycon, &[]);
        }
    }
    fn at_homeworld(&self) -> bool {
        self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 7) != 0
    }
    pub fn post_mycon_enc(&mut self) {}
    pub fn initialize(&mut self) {
        self.session.made_choice = 0;
        if (i32::from(self.api.activity()) as u8 as i32) != 5 {
            self.api.segue(1);
        } else {
            self.api.segue(0);
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
