//! Spathi dialogue, ported from the original C script.

pub(crate) use super::encounter::EncounterApi;
pub(crate) use crate::comm::races::descriptor::CommDescriptor;
pub(crate) use uqm_engine::StoryKey;
mod greeting;
mod phrases;
mod pluto;
mod space;
use phrases::*;
pub(crate) const SPATHI_SHIP: u16 = 6;
pub(crate) const GOOD_GUY: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    SpathiOnPluto,
    SpathiMustGrovel,
    SpathiAllies,
    SpathiFriendly,
    SpathiBefriend,
    SpathiAntagonize,
    SpathiNeutral,
}
#[derive(Default)]
pub struct Session {
    refusals: u8,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
    pub session: &'a mut Session,
}
impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub fn handle(&mut self, handler: Handler, r: u16) {
        match handler {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::SpathiOnPluto => self.spathi_on_pluto(r),
            Handler::SpathiMustGrovel => self.spathi_must_grovel(r),
            Handler::SpathiAllies => self.spathi_allies(r),
            Handler::SpathiFriendly => self.spathi_friendly(r),
            Handler::SpathiBefriend => self.spathi_befriend(r),
            Handler::SpathiAntagonize => self.spathi_antagonize(r),
            Handler::SpathiNeutral => self.spathi_neutral(r),
        }
    }
    pub fn initialize(&mut self, desc: &mut CommDescriptor) {
        if self.api.get(StoryKey::FOUND_PLUTO_SPATHI) == 1 {
            desc.alien_alt_song_res = Some(c"comm.fwiffo.music");
            desc.alien_song_flags |= 1;
        } else {
            desc.alien_song_flags &= !1;
        }
        let peaceful = self.api.get(StoryKey::FOUND_PLUTO_SPATHI) == 1
            || self.api.get(StoryKey::SPATHI_MANNER) == 3
            || self.api.activity() as u8 == 5;
        self.api.segue(u32::from(!peaceful));
    }
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        self.api.segue(0);
        if r == BYE_ALLY_SPACE {
            self.api.npc(i32::from(GOODBYE_ALLY_SPACE));
        } else if r == BYE_FRIENDLY_SPACE {
            self.api.npc(i32::from(GOODBYE_FRIENDLY_SPACE));
        } else if r == PART_IN_PEACE {
            self.api.npc(i32::from(KEEP_IT_SECRET));
        } else if r == WE_SORRY_SPACE {
            self.api.npc(i32::from(APOLOGIZE_AT_HOMEWORLD));
        } else if r == GIVE_INFO_SPACE {
            self.api.npc(i32::from(HERES_SOME_INFO));
        } else if r == BYE_ANGRY_SPACE {
            self.api.npc(i32::from(GOODBYE_ANGRY_SPACE));
        } else if r == ATTACK_YOU_NOW {
            self.api.npc(i32::from(YIPES));
            self.api.segue(1);
        } else if r == WE_FIGHT_AGAIN_SPACE {
            self.api.npc(i32::from(OK_FIGHT_AGAIN_SPACE));
            self.api.segue(1);
        } else if (((((r == DIE_SLUGBOY) || (r == WE_FIGHT_1)) || (r == WE_FIGHT_2))
            || (r == PAY_FOR_CRIMES))
            || (r == TELL_ME_COORDINATES))
            || (r == CHANGED_MIND)
        {
            if r == TELL_ME_COORDINATES {
                self.api.npc(i32::from(FAKE_COORDINATES));
            }
            self.api.npc(i32::from(OK_WE_FIGHT_AT_PLUTO));
            self.api.segue(1);
        } else if r == JOIN_US {
            if self.api.escort_feasibility(SPATHI_SHIP) == 0 {
                self.api.npc(i32::from(TOO_SCARY));
            } else {
                self.api.npc(i32::from(WILL_JOIN));
                self.api.talk_segue(!0_u16);
                self.api.add_escorts(SPATHI_SHIP, 1);
                self.api.fwiffo_crew();
            }
        }
    }
    pub fn post_spathi_enc(&mut self) {
        if self.api.get(StoryKey::FOUND_PLUTO_SPATHI) == 1 {
            self.api.set(StoryKey::FOUND_PLUTO_SPATHI, 2);
        } else if self.api.get_segue() == 1 {
            let manner = self.api.get(StoryKey::SPATHI_MANNER);
            if manner != 2 {
                self.api.set(StoryKey::SPATHI_MANNER, 1);
                if manner != 1 {
                    self.api.set(StoryKey::SPATHI_VISITS, 0);
                    if self.api.get(StoryKey::SPATHI_HOME_VISITS) != 7 {
                        self.api.set(StoryKey::SPATHI_HOME_VISITS, 0);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
