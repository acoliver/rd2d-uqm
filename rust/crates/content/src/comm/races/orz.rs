//! Orz dialogue, ported from orzc.c.

pub(crate) use uqm_engine::StoryKey;
mod allied;
mod exit;
mod greeting;
mod neutral;
mod phrases;
mod taalo;
use phrases::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    TaaloWorld,
    OrzAllied,
    OfferAlliance,
    OrzNeutral,
    OrzAngry,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
pub mod api;
pub(crate) use api::OrzApi;
impl<A: OrzApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::TaaloWorld => self.taalo_world(r),
            Handler::OrzAllied => self.orz_allied(r),
            Handler::OfferAlliance => self.offer_alliance(r),
            Handler::OrzNeutral => self.orz_neutral(r),
            Handler::OrzAngry => self.orz_angry(r),
        }
    }

    pub(crate) fn where_androsyn(&mut self, _r: u16) {
        self.api.npc(i32::from(DISEMBLE_ABOUT_ANDROSYN));
        self.api.disable(WHERE_ANDROSYN);
        self.api
            .response(MUST_KNOW_ABOUT_ANDROSYN, Handler::ExitConversation, &[]);
        self.api
            .response(DONT_REALLY_CARE, Handler::OrzNeutral, &[]);
    }
    pub(crate) fn offer_alliance(&mut self, r: u16) {
        if r == SEEM_LIKE_NICE_GUYS {
            self.api.npc(i32::from(ARE_NICE_WANT_ALLY));
        } else if r == TALK_ABOUT_ALLIANCE {
            self.api.npc(i32::from(OK_TALK_ALLIANCE));
        } else if r == WHY_SO_TRUSTING {
            self.api.npc(i32::from(TRUSTING_BECAUSE));
            self.api.set(StoryKey::ORZ_STACK1, 1_u8);
        }
        self.api.response(NO_ALLIANCE, Handler::OrzNeutral, &[]);
        self.api.response(DECIDE_LATER, Handler::OrzNeutral, &[]);
        if i32::from(self.api.get(StoryKey::ORZ_STACK1)) == 0 {
            self.api
                .response(WHY_SO_TRUSTING, Handler::OfferAlliance, &[]);
        }
        self.api
            .response(YES_ALLIANCE, Handler::ExitConversation, &[]);
    }

    pub(crate) fn orz_angry(&mut self, r: u16) {
        if r == WHATS_UP_ANGRY {
            self.api.say_next(
                StoryKey::ORZ_GENERAL_INFO,
                &[GENERAL_INFO_ANGRY_1, GENERAL_INFO_ANGRY_2],
            );
            self.api.disable(WHATS_UP_ANGRY);
        }
        if self.api.enabled(WHATS_UP_ANGRY) {
            self.api.response(WHATS_UP_ANGRY, Handler::OrzAngry, &[]);
        }
        self.api
            .response(WERE_SORRY, Handler::ExitConversation, &[]);
        match self.api.get(StoryKey::ORZ_PERSONAL_INFO) {
            0 => {
                self.api.response(INSULT_1, Handler::ExitConversation, &[]);
            }
            1 => {
                self.api.response(INSULT_2, Handler::ExitConversation, &[]);
            }
            2 => {
                self.api.response(INSULT_3, Handler::ExitConversation, &[]);
            }
            3 => {
                self.api.response(INSULT_4, Handler::ExitConversation, &[]);
            }
            4 => {
                self.api.response(INSULT_5, Handler::ExitConversation, &[]);
            }
            5 => {
                self.api.response(INSULT_6, Handler::ExitConversation, &[]);
            }
            6 => {
                self.api.response(INSULT_7, Handler::ExitConversation, &[]);
            }
            7 => {
                self.api.response(INSULT_8, Handler::ExitConversation, &[]);
            }
            _ => {}
        }
        self.api.response(BYE_ANGRY, Handler::ExitConversation, &[]);
    }

    pub fn post_orz_enc(&mut self) {
        let manner: u8;
        if ((self.api.get_segue()) as i32 == 1)
            && (i32::from({
                manner = self.api.get(StoryKey::ORZ_MANNER);
                manner
            }) != 2)
        {
            self.api.set(StoryKey::ORZ_MANNER, 1_u8);
            if i32::from(manner) != 1 {
                self.api.set(StoryKey::ORZ_VISITS, 0_u8);
                self.api.set(StoryKey::ORZ_HOME_VISITS, 0_u8);
                self.api.set(StoryKey::TAALO_VISITS, 0_u8);
            }
        }
    }
    pub fn initialize(&mut self) {
        if (i32::from(self.api.get(StoryKey::ORZ_MANNER)) == 3)
            || (i32::from((self.api.activity()) as u8) == 5)
        {
            self.api.segue(0_u32);
        } else {
            self.api.segue(1_u32);
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
