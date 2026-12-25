//! Talking to the Orz who guard the Taalo homeworld.

use super::{phrases::*, Dialogue, Handler, OrzApi, StoryKey};

impl<A: OrzApi> Dialogue<'_, A> {
    pub(crate) fn taalo_world(&mut self, r: u16) {
        let manner = self.api.get(StoryKey::ORZ_MANNER);
        self.answer_taalo_question(r, manner);
        self.offer_taalo_questions(manner);
        self.api.response(BYE_TAALO, Handler::ExitConversation, &[]);
    }

    fn answer_taalo_question(&mut self, r: u16, manner: u8) {
        if r == DEMAND_TO_LAND {
            self.api.npc(i32::from(ASK_NICELY));
            self.api.disable(DEMAND_TO_LAND);
        } else if r == WHY_YOU_HERE {
            if i32::from(manner) != 1 {
                self.api.npc(i32::from(FRIENDLY_EXPLANATION));
            } else {
                self.api.npc(i32::from(ANGRY_EXPLANATION));
            }
            self.api.disable(WHY_YOU_HERE);
        } else if r == WHAT_IS_THIS_PLACE {
            if i32::from(manner) != 1 {
                self.api.npc(i32::from(FRIENDLY_PLACE));
            } else {
                self.api.npc(i32::from(ANGRY_PLACE));
            }
            self.api.disable(WHAT_IS_THIS_PLACE);
        } else if r == MAY_WE_LAND {
            self.api.npc(i32::from(ALLIES_CAN_VISIT));
            self.api.disable(MAY_WE_LAND);
        } else if r == MAKE_ALLIANCE {
            self.api.npc(i32::from(CANT_ALLY_HERE));
            self.api.disable(MAKE_ALLIANCE);
        } else if r == WHY_BUSY {
            self.api.npc(i32::from(BUSY_BECAUSE));
            self.api.disable(WHY_BUSY);
        }
    }

    fn offer_taalo_questions(&mut self, manner: u8) {
        if self.api.enabled(MAY_WE_LAND) {
            if i32::from(manner) == 3
                && i32::from(
                    self.api
                        .alliance(uqm_engine::species::ship::ORZ_SHIP as u16),
                ) == 1
            {
                self.api
                    .response(MAY_WE_LAND, Handler::ExitConversation, &[]);
            } else {
                self.api.response(MAY_WE_LAND, Handler::TaaloWorld, &[]);
            }
        } else if self.api.enabled(MAKE_ALLIANCE) {
            self.api.response(MAKE_ALLIANCE, Handler::TaaloWorld, &[]);
        } else if self.api.enabled(WHY_BUSY) {
            self.api.response(WHY_BUSY, Handler::TaaloWorld, &[]);
        }
        self.offer_taalo_landing_and_location(manner);
    }

    fn offer_taalo_landing_and_location(&mut self, manner: u8) {
        if self.api.enabled(DEMAND_TO_LAND) {
            if i32::from(manner) == 1 {
                self.api
                    .response(DEMAND_TO_LAND, Handler::ExitConversation, &[]);
            } else {
                self.api.response(DEMAND_TO_LAND, Handler::TaaloWorld, &[]);
            }
        }
        if self.api.enabled(WHY_YOU_HERE) {
            self.api.response(WHY_YOU_HERE, Handler::TaaloWorld, &[]);
        }
        if self.api.enabled(WHAT_IS_THIS_PLACE) {
            self.api
                .response(WHAT_IS_THIS_PLACE, Handler::TaaloWorld, &[]);
        }
    }
}
