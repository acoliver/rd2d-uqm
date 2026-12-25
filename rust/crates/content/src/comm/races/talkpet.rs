//! Talkpet dialogue, ported from talkpet.c.

pub(crate) use uqm_engine::StoryKey;
mod compel;
mod deal;
mod intro;
mod onboard;
mod phrases;
use phrases::*;
pub mod api;
pub(crate) use api::TalkpetApi;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    MindFuckUrquan,
    MindControl,
    PetInfo,
    PetDevice,
    CompelPlayer,
    KillPet,
    PetDeal,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: TalkpetApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: i32) {
        match h {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::MindFuckUrquan => self.mind_fuck_urquan(r),
            Handler::MindControl => self.mind_control(r),
            Handler::PetInfo => self.pet_info(r),
            Handler::PetDevice => self.pet_device(r),
            Handler::CompelPlayer => self.compel_player(r),
            Handler::KillPet => self.kill_pet(r),
            Handler::PetDeal => self.pet_deal(r),
        }
    }
    pub(crate) fn exit_conversation(&mut self, r: i32) {
        self.api.segue(0);
        self.api.set(StoryKey::SHIP_TO_COMPEL, 0_u8);
        if r == COMPEL_URQUAN {
            self.api.npc(HERE_WE_GO);
            self.api.set(StoryKey::URQUAN_MESSED_UP, 1_u8);
        } else if r == WISH_TO_GO_NOW {
            self.api.npc(EXCELLENT_IDEA);
        } else if r == BYE_ONBOARD {
            self.api.npc(GOODBYE_ONBOARD);
        } else if r == COMPEL_THAT_SHIP {
            self.api.npc(SAVING_MY_POWER);
        } else if (((r == OK_LETS_DO_IT) || (r == WANT_KILL_1)) || (r == WANT_KILL_2))
            || (r == WANT_KILL_3)
        {
            if r == OK_LETS_DO_IT {
                self.api.npc(COMING_ABOARD);
            } else {
                self.api.npc(GLAD_YOU_WONT_KILL);
            }
            self.api.set(StoryKey::TALKING_PET, 1_u8);
            self.api.set(StoryKey::TALKING_PET_ON_SHIP, 1_u8);
            self.api.set(StoryKey::UMGAH_ZOMBIE_BLOBBIES, 0_u8);
            self.api.set(StoryKey::UMGAH_VISITS, 0_u8);
            self.api.set(StoryKey::UMGAH_HOME_VISITS, 0_u8);
            self.api.set(StoryKey::ARILOU_STACK_2, 0_u8);
        }
    }
    pub(crate) fn mind_fuck_urquan(&mut self, r: i32) {
        if r == WHAT_NOW {
            self.api.npc(DO_THIS);
            self.api.disable((WHAT_NOW) as u16);
        } else if r == IM_SCARED {
            self.api.npc(STUPID_FOP);
            self.api.disable((IM_SCARED) as u16);
        }
        if self.api.enabled((WHAT_NOW) as u16) {
            self.api
                .response((WHAT_NOW) as u16, Handler::MindFuckUrquan, &[]);
        }
        if self.api.enabled((IM_SCARED) as u16) {
            self.api
                .response((IM_SCARED) as u16, Handler::MindFuckUrquan, &[]);
        }
        self.api
            .response((COMPEL_URQUAN) as u16, Handler::ExitConversation, &[]);
    }
    pub(crate) fn mind_control_strobe(&mut self) {
        self.api.strobe();
    }
    pub(crate) fn mind_control(&mut self, mut r: i32) {
        let resp_func: Handler;
        if r == WHAT_ABOUT_POWERS {
            self.api.npc(NOT_POWERS_BUT_FLOWERS);
            resp_func = Handler::MindControl;
            r = YES_FLOWERS;
        } else {
            self.api.npc(GOOD_HUMAN);
            resp_func = Handler::ExitConversation;
            r = WISH_TO_GO_NOW;
        }
        self.api.talk_segue((!0_u16 as i32) as u16);
        self.mind_control_strobe();
        self.api.response((r) as u16, resp_func, &[]);
    }
    pub(crate) fn pet_info(&mut self, r: i32) {
        if r == ABOUT_YOUR_RACE {
            self.api.npc(WHAT_ABOUT_RACE);
        } else if r == WHAT_ABOUT_PHYSIOLOGY {
            self.api.npc(NO_TALK_ABOUT_SELF);
            self.api.disable((WHAT_ABOUT_PHYSIOLOGY) as u16);
        } else if r == WHAT_ABOUT_YOUR_HISTORY {
            self.api.npc(ABOUT_HISTORY);
            self.api.disable((WHAT_ABOUT_YOUR_HISTORY) as u16);
        } else if r == SENTIENT_MILIEU {
            self.api.npc(ABOUT_SENTIENT_MILIEU);
            self.api.disable((SENTIENT_MILIEU) as u16);
        } else if r == WHAT_ABOUT_WAR {
            self.api.npc(ABOUT_WAR);
            self.api.disable((WHAT_ABOUT_WAR) as u16);
        }
        if self.api.enabled((WHAT_ABOUT_PHYSIOLOGY) as u16) {
            self.api
                .response((WHAT_ABOUT_PHYSIOLOGY) as u16, Handler::PetInfo, &[]);
        } else {
            self.api
                .response((WHAT_ABOUT_POWERS) as u16, Handler::MindControl, &[]);
        }
        if self.api.enabled((WHAT_ABOUT_YOUR_HISTORY) as u16) {
            self.api
                .response((WHAT_ABOUT_YOUR_HISTORY) as u16, Handler::PetInfo, &[]);
        } else if self.api.enabled((SENTIENT_MILIEU) as u16) {
            self.api
                .response((SENTIENT_MILIEU) as u16, Handler::PetInfo, &[]);
        } else if self.api.enabled((WHAT_ABOUT_WAR) as u16) {
            self.api
                .response((WHAT_ABOUT_WAR) as u16, Handler::PetInfo, &[]);
        }
        self.api
            .response((ENOUGH_INFO) as u16, Handler::PetDevice, &[]);
    }
    pub(crate) fn kill_pet(&mut self, r: i32) {
        if r == MUST_KILL {
            self.api.npc(DONT_KILL);
            self.api.talk_segue((!0_u16 as i32) as u16);
            self.mind_control_strobe();
        }
        self.api
            .response((WANT_KILL_1) as u16, Handler::ExitConversation, &[]);
        self.api
            .response((WANT_KILL_2) as u16, Handler::ExitConversation, &[]);
        self.api
            .response((WANT_KILL_3) as u16, Handler::ExitConversation, &[]);
    }
    pub fn post_talkpet_enc(&mut self) {}
    pub fn initialize(&mut self) {
        if (i32::from(self.api.activity()) as u8 as i32) != 1 {
            self.api.segue(0);
        } else {
            self.api.segue(1);
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
