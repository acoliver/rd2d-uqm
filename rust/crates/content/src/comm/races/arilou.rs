//! Arilou dialogue, ported from arilouc.c.
pub(crate) use super::alliance::AllianceApi;
pub(crate) use uqm_engine::StoryKey;
mod greeting;
mod homeworld;
mod phrases;
mod space;
use phrases::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    ArilouHome,
    AngryHomeArilou,
    AngrySpaceArilou,
    FriendlySpaceArilou,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::ArilouHome => self.arilou_home(r),
            Handler::AngryHomeArilou => self.angry_home_arilou(r),
            Handler::AngrySpaceArilou => self.angry_space_arilou(r),
            Handler::FriendlySpaceArilou => self.friendly_space_arilou(r),
        }
    }
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        self.api.segue(0_u32);
        if r == BYE_ANGRY_SPACE {
            self.api.npc(i32::from(GOODBYE_ANGRY_SPACE));
        } else if r == BYE_FRIENDLY_SPACE {
            self.api.npc(i32::from(GOODBYE_FRIENDLY_SPACE));
        } else if r == BYE_FRIENDLY_HOMEWORLD {
            self.api.npc(i32::from(GOODBYE_FRDLY_HOMEWORLD));
        } else if r == LETS_FIGHT {
            self.api.npc(i32::from(NO_FIGHT));
        } else if r == BUG_EYED_FRUITCAKES {
            self.api.npc(i32::from(WE_NEVER_FRIENDS));
            self.api.set(StoryKey::ARILOU_MANNER, 2_u8);
        } else if r == BEST_IF_I_KILLED_YOU {
            self.api.npc(i32::from(WICKED_HUMAN));
            self.api.set(StoryKey::ARILOU_MANNER, 2_u8);
        }
    }
    pub(crate) fn angry_home_arilou(&mut self, r: u16) {
        if r == INVADERS_FROM_MARS {
            self.api.npc(i32::from(HAD_OUR_REASONS));
            self.api.disable(INVADERS_FROM_MARS);
        } else if r == WHY_SHOULD_I_TRUST {
            self.api.npc(i32::from(TRUST_BECAUSE));
            self.api.disable(WHY_SHOULD_I_TRUST);
        } else if r == WHAT_ABOUT_INTERFERENCE {
            self.api.npc(i32::from(INTERFERENCE_NECESSARY));
            self.api.disable(WHAT_ABOUT_INTERFERENCE);
        } else if r == I_JUST_LIKE_TO_LEAVE {
            self.api.npc(i32::from(SORRY_NO_LEAVE));
            self.api.disable(I_JUST_LIKE_TO_LEAVE);
        }
        if self.api.enabled(INVADERS_FROM_MARS) {
            self.api
                .response(INVADERS_FROM_MARS, Handler::AngryHomeArilou, &[]);
        } else {
            self.api
                .response(BUG_EYED_FRUITCAKES, Handler::ExitConversation, &[]);
        }
        if self.api.enabled(WHY_SHOULD_I_TRUST) {
            self.api
                .response(WHY_SHOULD_I_TRUST, Handler::AngryHomeArilou, &[]);
        } else if self.api.enabled(WHAT_ABOUT_INTERFERENCE) {
            self.api
                .response(WHAT_ABOUT_INTERFERENCE, Handler::AngryHomeArilou, &[]);
        }
        self.api
            .response(OK_LETS_BE_FRIENDS, Handler::ArilouHome, &[]);
        self.api
            .response(I_JUST_LIKE_TO_LEAVE, Handler::AngryHomeArilou, &[]);
    }
    pub(crate) fn angry_space_arilou(&mut self, r: u16) {
        if r == IM_SORRY {
            self.api.npc(i32::from(APOLOGIZE_AT_HOMEWORLD));
            self.api.disable(IM_SORRY);
        }
        self.api
            .response(LETS_FIGHT, Handler::ExitConversation, &[]);
        if self.api.enabled(IM_SORRY) {
            self.api.response(IM_SORRY, Handler::AngrySpaceArilou, &[]);
        }
        self.api
            .response(BYE_ANGRY_SPACE, Handler::ExitConversation, &[]);
    }
    pub fn post_arilou_enc(&mut self) {
        let manner: u8;
        if ((self.api.get_segue()) as i32 == 1)
            && (i32::from({
                manner = self.api.get(StoryKey::ARILOU_MANNER);
                manner
            }) != 2)
        {
            self.api.set(StoryKey::ARILOU_MANNER, 1_u8);
            if i32::from(manner) != 1 {
                self.api.set(StoryKey::ARILOU_VISITS, 0_u8);
                self.api.set(StoryKey::ARILOU_HOME_VISITS, 0_u8);
            }
        }
        if (i32::from(self.api.get(StoryKey::ARILOU_SPACE_SIDE)) > 1)
            && (i32::from(self.api.get(StoryKey::ARILOU_HOME_VISITS)) <= 1)
        {
            self.api.set(StoryKey::UMGAH_ZOMBIE_BLOBBIES, 1_u8);
            self.api.set(StoryKey::UMGAH_VISITS, 0_u8);
            self.api.set(StoryKey::UMGAH_HOME_VISITS, 0_u8);
            if i32::from(self.api.get(StoryKey::ARILOU_MANNER)) < 2 {
                self.api.set(StoryKey::ARILOU_MANNER, 3_u8);
            }
        }
    }
    pub fn initialize(&mut self) {
        if ((i32::from(self.api.get(StoryKey::ARILOU_SPACE_SIDE)) > 1)
            || (i32::from(self.api.get(StoryKey::ARILOU_MANNER)) == 3))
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
