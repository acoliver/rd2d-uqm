//! Supox dialogue, ported from the original C script.

pub(crate) use super::alliance::AllianceApi;
pub(crate) use crate::comm::races::descriptor::CommDescriptor;
pub(crate) use uqm_engine::StoryKey;
mod greeting;
mod homeworld;
mod neutral;
mod phrases;
mod space;
pub(crate) use super::alliance::{SUPOX_SHIP, UTWIG_SHIP};
use phrases::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    AlliedHome,
    ExitConversation,
    BeforeKohrAh,
    AfterKohrAh,
    NeutralSupox,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::AlliedHome => self.allied_home(r),
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::BeforeKohrAh => self.before_kohr_ah(r),
            Handler::AfterKohrAh => self.after_kohr_ah(r),
            Handler::NeutralSupox => self.neutral_supox(r),
        }
    }
    pub fn initialize(&mut self, _desc: &mut CommDescriptor) {
        self.api.segue(u32::from(
            self.api.get(StoryKey::SUPOX_HOSTILE) != 0 && self.api.activity() as u8 != 5,
        ));
    }
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        self.api.segue(0);
        if r == BYE_NEUTRAL {
            self.api.npc(i32::from(GOODBYE_NEUTRAL));
        } else if r == WHAT_DO_I_DO_NOW {
            self.api.npc(i32::from(FIX_IT));
        } else if r == THANKS_NOW_WE_EAT_YOU {
            self.api.npc(i32::from(HIDEOUS_MONSTERS));
            self.api.set(StoryKey::SUPOX_HOSTILE, 1_u8);
            self.api.set(StoryKey::SUPOX_HOME_VISITS, 0_u8);
            self.api.set(StoryKey::SUPOX_VISITS, 0_u8);
        } else if r == BYE_AFTER_SPACE {
            self.api.npc(i32::from(GOODBYE_AFTER_SPACE));
        } else if r == BYE_BEFORE_SPACE {
            self.api.npc(i32::from(GOODBYE_BEFORE_SPACE));
        } else if r == BYE_ALLIED_HOMEWORLD {
            self.api.npc(i32::from(GOODBYE_ALLIED_HOMEWORLD));
        } else if r == CAN_YOU_HELP {
            self.api.npc(i32::from(HOW_HELP));
            if self.api.escort_feasibility(SUPOX_SHIP) == 0 {
                self.api.npc(i32::from(DONT_NEED));
            } else {
                self.api.npc(i32::from(HAVE_4_SHIPS));
                self.api.talk_segue(!0u16);
                self.api.add_escorts(SUPOX_SHIP, 4);
            }
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
