//! Negotiation and trust dialogue with the Dnyarri.

use super::{phrases::*, Dialogue, Handler, StoryKey, TalkpetApi};

impl<A: TalkpetApi> Dialogue<'_, A> {
    pub(crate) fn pet_deal(&mut self, r: i32) {
        self.answer_deal(r);
        self.offer_deal_topics();
        self.offer_truth_topics();
        self.offer_threat_topics();
    }

    fn answer_deal(&mut self, r: i32) {
        if r == WHAT_KIND_OF_DEAL {
            self.api.npc(HELP_DEFEAT_URQUAN);
            self.api.disable(WHAT_KIND_OF_DEAL as u16);
        } else if r == HOW_TRUST {
            self.api.npc(TRUST);
            self.api.disable(HOW_TRUST as u16);
        } else if r == BONELESS_DWEEB {
            self.api.npc(YOUR_BONELESS_DWEEB);
            self.api.disable(BONELESS_DWEEB as u16);
        } else if r == WHAT_ARE_YOU_REALLY {
            self.api.npc(POOR_DNYARRI);
            self.api.disable(WHAT_ARE_YOU_REALLY as u16);
        } else if r == HARD_TO_BELIEVE {
            self.api.npc(ITS_TRUE);
            self.api.set(StoryKey::DNYARRI_LIED, 1);
            self.api.disable(HARD_TO_BELIEVE as u16);
        } else if r == BULLSHIT {
            self.api.npc(WORTH_A_TRY);
            self.api.disable(BULLSHIT as u16);
        } else if r == KILL_YOU {
            self.api.npc(PLEASE_DONT);
            self.api.disable(KILL_YOU as u16);
        }
    }

    fn offer_deal_topics(&mut self) {
        if self.api.enabled(WHAT_KIND_OF_DEAL as u16) {
            self.api
                .response(WHAT_KIND_OF_DEAL as u16, Handler::PetDeal, &[]);
        } else {
            if self.api.enabled(HOW_TRUST as u16) {
                self.api.response(HOW_TRUST as u16, Handler::PetDeal, &[]);
            } else if self.api.enabled(BONELESS_DWEEB as u16) {
                self.api
                    .response(BONELESS_DWEEB as u16, Handler::PetDeal, &[]);
            }
            self.api
                .response(OK_LETS_DO_IT as u16, Handler::ExitConversation, &[]);
        }
    }

    fn offer_truth_topics(&mut self) {
        if self.api.enabled(WHAT_ARE_YOU_REALLY as u16) {
            self.api
                .response(WHAT_ARE_YOU_REALLY as u16, Handler::PetDeal, &[]);
        } else if self.api.enabled(HARD_TO_BELIEVE as u16)
            && self.api.get(StoryKey::LEARNED_TALKING_PET) == 0
        {
            self.api
                .response(HARD_TO_BELIEVE as u16, Handler::PetDeal, &[]);
        } else if self.api.enabled(BULLSHIT as u16)
            && self.api.get(StoryKey::LEARNED_TALKING_PET) != 0
        {
            self.api.response(BULLSHIT as u16, Handler::PetDeal, &[]);
        }
    }

    fn offer_threat_topics(&mut self) {
        if self.api.enabled(KILL_YOU as u16) {
            self.api.response(KILL_YOU as u16, Handler::PetDeal, &[]);
        } else if self.api.enabled(MUST_KILL as u16) {
            self.api.response(MUST_KILL as u16, Handler::KillPet, &[]);
        }
    }
}
