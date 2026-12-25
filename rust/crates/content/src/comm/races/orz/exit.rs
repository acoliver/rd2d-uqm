//! Answers that end an Orz conversation.

use super::{phrases::*, Dialogue, OrzApi, StoryKey};

impl<A: OrzApi> Dialogue<'_, A> {
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        self.api.segue(0_u32);
        match r {
            BYE_ALLY => self.api.npc(i32::from(GOODBYE_ALLY)),
            BYE_NEUTRAL => self.api.npc(i32::from(GOODBYE_NEUTRAL)),
            BYE_ANGRY => self.api.npc(i32::from(GOODBYE_ANGRY)),
            BYE_TAALO => self.say_taalo_goodbye(),
            HOSTILE_2 => self.say_hostility_warning(),
            MAY_WE_LAND => self.approve_taalo_landing(),
            YES_ALLIANCE | WERE_SORRY => self.accept_orz_alliance(r),
            DEMAND_TO_LAND => self.reject_landing_demand(),
            ABOUT_ANDRO_3 | MUST_KNOW_ABOUT_ANDROSYN => self.end_androsyn_discussion(r),
            _ => self.answer_personal_insult(),
        }
    }

    fn say_taalo_goodbye(&mut self) {
        if i32::from(self.api.get(StoryKey::ORZ_MANNER)) == 1 {
            self.api.npc(i32::from(ANGRY_TAALO_GOODBYE));
        } else {
            self.api.npc(i32::from(FRIENDLY_TAALO_GOODBYE));
        }
    }

    fn say_hostility_warning(&mut self) {
        self.api.npc(i32::from(HOSTILITY_IS_BAD_2));
        self.api.segue(1_u32);
    }

    fn approve_taalo_landing(&mut self) {
        self.api.npc(i32::from(SURE_LAND));
        self.api.set(StoryKey::TAALO_UNPROTECTED, 1_u8);
    }

    fn accept_orz_alliance(&mut self, r: u16) {
        if r == YES_ALLIANCE {
            self.api.npc(i32::from(GREAT));
        } else {
            self.api.npc(i32::from(APOLOGY_ACCEPTED));
        }
        self.api.set(StoryKey::ORZ_ANDRO_STATE, 0_u8);
        self.api.set(StoryKey::ORZ_GENERAL_INFO, 0_u8);
        self.api.set(StoryKey::ORZ_PERSONAL_INFO, 0_u8);
        self.api.set(StoryKey::ORZ_MANNER, 3_u8);
        self.api
            .set_allied(uqm_engine::species::ship::ORZ_SHIP as u16, true);
    }

    fn reject_landing_demand(&mut self) {
        self.api.npc(i32::from(NO_DEMAND));
        self.api.segue(1_u32);
    }

    fn end_androsyn_discussion(&mut self, r: u16) {
        if r == ABOUT_ANDRO_3 {
            self.api.npc(i32::from(BLEW_IT));
        } else {
            self.api.npc(i32::from(KNOW_TOO_MUCH));
        }
        self.api.set(StoryKey::ORZ_VISITS, 0_u8);
        self.api.set(StoryKey::ORZ_MANNER, 2_u8);
        self.api.segue(1_u32);
        if r == ABOUT_ANDRO_3 {
            self.api
                .set_allied(uqm_engine::species::ship::ORZ_SHIP as u16, false);
            self.api
                .remove_escorts(uqm_engine::species::ship::ORZ_SHIP as u16);
        }
        self.api.fade_palette(1, 420);
    }

    fn answer_personal_insult(&mut self) {
        let visits = self.api.get(StoryKey::ORZ_PERSONAL_INFO);
        match visits {
            0 => self.api.npc(i32::from(INSULTED_1)),
            1 => self.api.npc(i32::from(INSULTED_2)),
            2 => {
                self.api.npc(i32::from(INSULTED_3));
                self.api.segue(1_u32);
            }
            _ => {
                self.api.npc(i32::from(INSULTED_4));
                self.api.segue(1_u32);
            }
        }
        // There are eight insults, so the count stays on the last one.
        let next = if visits == 7 {
            visits
        } else {
            visits.wrapping_add(1)
        };
        self.api.set(StoryKey::ORZ_PERSONAL_INFO, next);
    }
}
