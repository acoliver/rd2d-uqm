//! Thradd dialogue, ported from thraddc.c.

pub(crate) use super::alliance::AllianceApi;
use crate::comm::races::script::{Name, TextFragment};
pub(crate) use uqm_engine::StoryKey;
mod allies;
mod exit;
mod greeting;
mod hostile;
mod phrases;
use phrases::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    ThraddAllies,
    ThraddDemeanor,
    ThraddCulture,
    HelixWorld,
    ThraddHostile,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::ThraddAllies => self.thradd_allies(r),
            Handler::ThraddDemeanor => self.thradd_demeanor(r),
            Handler::ThraddCulture => self.thradd_culture(r),
            Handler::HelixWorld => self.helix_world(r),
            Handler::ThraddHostile => self.thradd_hostile(r),
        }
    }
    pub(crate) fn get_culture_name(&self) -> i32 {
        match self.api.get(StoryKey::THRADD_CULTURE) {
            1 => i32::from(CULTURE),
            2 => i32::from(FAT_JERKS),
            3 => i32::from(SLAVE_EMPIRE),
            _ => panic!("unknown Thraddash culture"),
        }
    }
    pub(crate) fn polite_phrase(&mut self, which_phrase: u8) {
        match which_phrase {
            0 => {
                self.api.npc(i32::from(HELLO_POLITE_1));
            }
            1 => {
                self.api.npc(i32::from(HELLO_POLITE_2));
            }
            2 => {
                self.api.npc(i32::from(HELLO_POLITE_3));
            }
            3 => {
                self.api.npc(i32::from(HELLO_POLITE_4));
            }
            _ => {}
        }
    }
    pub(crate) fn rhyme_phrase(&mut self, which_phrase: u8) {
        match which_phrase {
            0 => {
                self.api.npc(i32::from(HELLO_RHYME_1));
            }
            1 => {
                self.api.npc(i32::from(HELLO_RHYME_2));
            }
            2 => {
                self.api.npc(i32::from(HELLO_RHYME_3));
            }
            3 => {
                self.api.npc(i32::from(HELLO_RHYME_4));
            }
            _ => {}
        }
    }
    pub(crate) fn pig_latin_phrase(&mut self, which_phrase: u8) {
        match which_phrase {
            0 => {
                self.api.npc(i32::from(HELLO_PIG_LATIN_1));
            }
            1 => {
                self.api.npc(i32::from(HELLO_PIG_LATIN_2));
            }
            2 => {
                self.api.npc(i32::from(HELLO_PIG_LATIN_3));
            }
            3 => {
                self.api.npc(i32::from(HELLO_PIG_LATIN_4));
            }
            _ => {}
        }
    }
    pub(crate) fn like_you_phrase(&mut self, which_phrase: u8) {
        match which_phrase {
            0 => {
                self.api.npc(i32::from(HELLO_LIKE_YOU_1));
            }
            1 => {
                self.api.npc(i32::from(HELLO_LIKE_YOU_2));
            }
            2 => {
                self.api.npc(i32::from(HELLO_LIKE_YOU_3));
            }
            3 => {
                self.api.npc(i32::from(HELLO_LIKE_YOU_4));
            }
            _ => {}
        }
    }

    pub(crate) fn thradd_demeanor(&mut self, r: u16) {
        if r == YOU_DECIDE {
            self.api.npc(i32::from(OK_CULTURE_20));
            self.api.set(StoryKey::THRADD_CULTURE, 1_u8);
        } else if r == FAT {
            self.api.npc(i32::from(OK_FAT));
            self.api.set(StoryKey::THRADD_CULTURE, 2_u8);
        } else if r == THE_SLAVE_EMPIRE0 {
            self.api.set(StoryKey::THRADD_CULTURE, 3_u8);
            self.api.npc(i32::from(OK_SLAVE));
        }
        self.api.npc(i32::from(HOW_SHOULD_WE_ACT));
        self.api
            .response(CONTEMPLATIVE, Handler::ExitConversation, &[]);
        self.api.response(FRIENDLY, Handler::ExitConversation, &[]);
        self.api.response(WACKY, Handler::ExitConversation, &[]);
        self.api
            .response(JUST_LIKE_US, Handler::ExitConversation, &[]);
    }
    pub(crate) fn thradd_culture(&mut self, r: u16) {
        if r == BE_POLITE {
            self.api.npc(i32::from(OK_POLITE));
            self.api.set(StoryKey::THRADD_INTRO, 0_u8);
        } else if r == USE_RHYMES {
            self.api.npc(i32::from(OK_RHYMES));
            self.api.set(StoryKey::THRADD_INTRO, 1_u8);
        } else if r == SPEAK_PIG_LATIN {
            self.api.npc(i32::from(OK_PIG_LATIN));
            self.api.set(StoryKey::THRADD_INTRO, 2_u8);
        } else if r == JUST_THE_WAY_WE_DO {
            self.api.npc(i32::from(OK_WAY_YOU_DO));
            self.api.set(StoryKey::THRADD_INTRO, 3_u8);
        }
        self.api.npc(i32::from(WHAT_NAME_FOR_CULTURE));
        let fragments: Vec<TextFragment> = vec![
            TextFragment::phrase(THE_SLAVE_EMPIRE0),
            TextFragment::Name(Name::Commander),
            TextFragment::phrase(THE_SLAVE_EMPIRE1),
        ];
        self.api.response(YOU_DECIDE, Handler::ThraddDemeanor, &[]);
        self.api.response(FAT, Handler::ThraddDemeanor, &[]);
        self.api
            .response(THE_SLAVE_EMPIRE0, Handler::ThraddDemeanor, &fragments);
    }
    pub(crate) fn thradd_worship(&mut self, _r: u16) {
        self.api.set(StoryKey::THRADD_VISITS, 0_u8);
        self.api.set(StoryKey::THRADD_MANNER, 1_u8);
        self.api.set(StoryKey::THRADD_STACK_1, 0_u8);
        self.api
            .set_allied((uqm_engine::species::ship::THRADDASH_SHIP) as u16, true);
        self.api.response(BE_POLITE, Handler::ThraddCulture, &[]);
        self.api
            .response(SPEAK_PIG_LATIN, Handler::ThraddCulture, &[]);
        self.api.response(USE_RHYMES, Handler::ThraddCulture, &[]);
        self.api
            .response(JUST_THE_WAY_WE_DO, Handler::ThraddCulture, &[]);
    }
    pub(crate) fn helix_world(&mut self, r: u16) {
        if r == WHY_YOU_HERE_HOSTILE {
            self.api.npc(i32::from(NONE_OF_YOUR_CONCERN));
            self.api.set(StoryKey::THRADD_CULTURE, 1_u8);
        } else if r == WHAT_ABOUT_THIS_WORLD {
            self.api.npc(i32::from(BLUE_HELIX));
            self.api.set(StoryKey::THRADD_INTRO, 1_u8);
        } else if r == WHATS_HELIX_HOSTILE {
            self.api.npc(i32::from(HELIX_IS_HOSTILE));
            self.api.set(StoryKey::THRADD_INTRO, 2_u8);
        } else if r == I_NEED_TO_LAND_LIE {
            self.api.npc(i32::from(CAUGHT_LIE));
            self.api.set(StoryKey::THRADD_DEMEANOR, 1_u8);
        }
        if !(self.api.get(StoryKey::THRADD_CULTURE) != 0) {
            self.api
                .response(WHY_YOU_HERE_HOSTILE, Handler::HelixWorld, &[]);
        } else {
            self.api
                .response(DEMAND_TO_LAND, Handler::ExitConversation, &[]);
        }
        match self.api.get(StoryKey::THRADD_INTRO) {
            0 => {
                self.api
                    .response(WHAT_ABOUT_THIS_WORLD, Handler::HelixWorld, &[]);
            }
            1 => {
                self.api
                    .response(WHATS_HELIX_HOSTILE, Handler::HelixWorld, &[]);
            }
            _ => {}
        }
        if !(self.api.get(StoryKey::THRADD_DEMEANOR) != 0) {
            self.api
                .response(I_NEED_TO_LAND_LIE, Handler::ExitConversation, &[]);
        }
        self.api
            .response(BYE_HOSTILE_HELIX, Handler::ExitConversation, &[]);
    }

    pub fn post_thradd_enc(&mut self) {}
    pub fn initialize(&mut self) {
        if (self.api.get(StoryKey::THRADD_MANNER) != 0) || ((self.api.activity() as u8) == 5) {
            self.api.segue(0_u32);
        } else {
            self.api.segue(1_u32);
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
