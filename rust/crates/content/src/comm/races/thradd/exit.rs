//! Thraddash conversation departures.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        self.api.segue(1_u32);
        if self.exit_hostile_conversation(r) || self.exit_landing_conversation(r) {
            return;
        }
        if r == BYE_ALLY {
            self.api.say_next(
                StoryKey::THRADD_STACK_1,
                &[
                    GOODBYE_ALLY_1,
                    GOODBYE_ALLY_2,
                    GOODBYE_ALLY_3,
                    GOODBYE_ALLY_4,
                ],
            );
            self.api.segue(0_u32);
            return;
        }
        self.exit_demeanor_conversation(r);
    }

    fn exit_hostile_conversation(&mut self, r: u16) -> bool {
        let (phrase, key) = if r == BYE_HOSTILE_2 {
            (GOODBYE_HOSTILE_2, None)
        } else if r == BYE_HOSTILE_1 {
            (GOODBYE_HOSTILE_1, Some(StoryKey::THRADD_HOSTILE_STACK_5))
        } else if r == SUBMIT_1 {
            (NO_SUBMIT_1, Some(StoryKey::THRADD_HOSTILE_STACK_2))
        } else if r == SUBMIT_2 {
            (NO_SUBMIT_2, None)
        } else if r == GOT_IDEA {
            self.api.npc(i32::from(GOOD_IDEA));
            self.api.segue(0_u32);
            self.api.event(1, 0_u16, 0_u16, 0_u16, 5_u8);
            self.api.set(StoryKey::THRADD_STACK_1, 5_u8);
            return true;
        } else if r == BYE_HOSTILE_HELIX {
            (GOODBYE_HOSTILE_HELIX, None)
        } else {
            return false;
        };
        self.api.npc(i32::from(phrase));
        if let Some(key) = key {
            self.api.set(key, 1_u8);
        }
        true
    }

    fn exit_landing_conversation(&mut self, r: u16) -> bool {
        if r == MAY_I_LAND {
            self.api.npc(i32::from(SURE_LAND));
            self.api.set(StoryKey::HELIX_UNPROTECTED, 1_u8);
            self.api.segue(0_u32);
            true
        } else if r == DEMAND_TO_LAND {
            self.api.npc(i32::from(NO_DEMAND));
            true
        } else if r == I_NEED_TO_LAND_LIE {
            self.api.npc(i32::from(CAUGHT_LIE));
            true
        } else {
            false
        }
    }

    fn exit_demeanor_conversation(&mut self, r: u16) {
        let choice = if r == CONTEMPLATIVE {
            Some((OK_CONTEMPLATIVE, 0))
        } else if r == FRIENDLY {
            Some((OK_FRIENDLY, 1))
        } else if r == WACKY {
            Some((OK_WACKY, 2))
        } else if r == JUST_LIKE_US {
            Some((OK_JUST_LIKE_YOU, 3))
        } else {
            None
        };
        if let Some((phrase, manner)) = choice {
            self.api.npc(i32::from(phrase));
            self.api.set(StoryKey::THRADD_DEMEANOR, manner);
        }
        self.api.npc(i32::from(WORK_TO_DO));
        self.api.segue(0_u32);
    }
}
