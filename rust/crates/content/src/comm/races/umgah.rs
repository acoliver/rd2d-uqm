//! Umgah dialogue, ported from umgahc.c.

pub(crate) use uqm_engine::StoryKey;
mod greeting;
mod phrases;
mod zombies;
use phrases::*;
pub mod api;
pub(crate) use api::UmgahApi;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    CombatIsInevitable,
    Zombies,
    NormalUmgah,
    UmgahReward,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: UmgahApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: i32) {
        match h {
            Handler::CombatIsInevitable => self.combat_is_inevitable(r),
            Handler::Zombies => self.zombies(r),
            Handler::NormalUmgah => self.normal_umgah(r),
            Handler::UmgahReward => self.umgah_reward(r),
        }
    }
    pub(crate) fn combat_is_inevitable(&mut self, r: i32) {
        self.api.segue(1);
        if r == BYE_ZOMBIE {
            self.api.npc(GOODBYE_ZOMBIE);
            self.api.segue(0);
        } else if r == BYE_PRE_ZOMBIE {
            self.api.npc(GOODBYE_PRE_ZOMBIE);
        } else if r == CAN_WE_BE_FRIENDS {
            self.api.npc(SURE_FRIENDS);
            self.api.set(StoryKey::UMGAH_MENTIONED_TRICKS, 1_u8);
        } else if r == EVIL_BLOBBIES_GIVE_UP {
            self.api.npc(NOT_EVIL_BLOBBIES);
            self.api.set(StoryKey::UMGAH_EVIL_BLOBBIES, 1_u8);
        } else if r == EVIL_BLOBBIES_MUST_DIE {
            self.api.npc(OH_NO_WE_WONT);
        } else if r == THREAT {
            self.api.npc(NO_THREAT);
        } else if r == DONT_BELIEVE {
            self.api.npc(THEN_DIE);
            self.api.set(StoryKey::KNOW_UMGAH_ZOMBIES, 1_u8);
            self.api.set(StoryKey::UMGAH_VISITS, 0_u8);
        } else if r == BYE_UNKNOWN {
            self.api.npc(GOODBYE_UNKNOWN);
            self.api.segue(0);
        } else if r == BYE_POST_ZOMBIE {
            self.api.npc(FUNNY_IDEA);
            self.api.talk_segue((!0_u16 as i32) as u16);
            self.api
                .add_escorts((uqm_engine::species::ship::UMGAH_SHIP as i32) as u16, 4_i16);
            self.api.set(StoryKey::UMGAH_HOSTILE, 1_u8);
        }
    }
    pub(crate) fn normal_umgah(&mut self, r: i32) {
        if r == WHATS_UP_PRE_ZOMBIE {
            self.api.npc(GENERAL_INFO_PRE_ZOMBIE);
            self.api.disable((WHATS_UP_PRE_ZOMBIE) as u16);
        } else if r == WANT_TO_DEFEAT_URQUAN {
            self.api.npc(FINE_BY_US);
            self.api.disable((WANT_TO_DEFEAT_URQUAN) as u16);
        }
        if !(i32::from(self.api.get(StoryKey::UMGAH_EVIL_BLOBBIES)) != 0) {
            self.api.response(
                (EVIL_BLOBBIES_GIVE_UP) as u16,
                Handler::CombatIsInevitable,
                &[],
            );
        } else {
            self.api.response(
                (EVIL_BLOBBIES_MUST_DIE) as u16,
                Handler::CombatIsInevitable,
                &[],
            );
        }
        if self.api.enabled((WHATS_UP_PRE_ZOMBIE) as u16) {
            self.api
                .response((WHATS_UP_PRE_ZOMBIE) as u16, Handler::NormalUmgah, &[]);
        }
        if self.api.enabled((WANT_TO_DEFEAT_URQUAN) as u16) {
            self.api
                .response((WANT_TO_DEFEAT_URQUAN) as u16, Handler::NormalUmgah, &[]);
        }
        if i32::from(self.api.get(StoryKey::UMGAH_MENTIONED_TRICKS)) == 0 {
            self.api
                .response((CAN_WE_BE_FRIENDS) as u16, Handler::CombatIsInevitable, &[]);
        }
        self.api
            .response((BYE_PRE_ZOMBIE) as u16, Handler::CombatIsInevitable, &[]);
    }
    pub(crate) fn umgah_reward(&mut self, r: i32) {
        if r == WHAT_BEFORE_TPET {
            self.api.npc(TRKD_SPATHI_AND_ILWRATH);
            self.api.disable((WHAT_BEFORE_TPET) as u16);
        } else if r == WHERE_CASTER {
            self.api.npc(SPATHI_TOOK_THEM);
            self.api.disable((WHERE_CASTER) as u16);
        } else if r == OWE_ME_BIG_TIME {
            self.api.npc(THANKS);
            self.api.add_biomass(1000 / 2);
            self.api.disable((OWE_ME_BIG_TIME) as u16);
            self.api.disable((OUR_LARGESSE) as u16);
        } else if r == OUR_LARGESSE {
            self.api.npc(GIVE_LIFEDATA);
            self.api.add_biomass(1000 / 2);
            self.api.disable((OUR_LARGESSE) as u16);
            self.api.disable((OWE_ME_BIG_TIME) as u16);
        } else if r == WHAT_DO_WITH_TPET {
            self.api.npc(TRICK_URQUAN);
            self.api.disable((WHAT_DO_WITH_TPET) as u16);
        } else if r == ANY_JOKES {
            self.api.npc(SURE);
            self.api.disable((ANY_JOKES) as u16);
        } else if r == SO_WHAT_FOR_NOW {
            self.api.npc(DO_THIS_NOW);
            self.api.disable((SO_WHAT_FOR_NOW) as u16);
        }
        if !(i32::from(self.api.get(StoryKey::MET_NORMAL_UMGAH)) != 0) {
            if self.api.enabled((WHAT_BEFORE_TPET) as u16) {
                self.api
                    .response((WHAT_BEFORE_TPET) as u16, Handler::UmgahReward, &[]);
            } else if self.api.enabled((WHERE_CASTER) as u16) {
                self.api
                    .response((WHERE_CASTER) as u16, Handler::UmgahReward, &[]);
            }
        }
        if self.api.enabled((OWE_ME_BIG_TIME) as u16) {
            self.api
                .response((OWE_ME_BIG_TIME) as u16, Handler::UmgahReward, &[]);
            self.api
                .response((OUR_LARGESSE) as u16, Handler::UmgahReward, &[]);
        }
        if self.api.enabled((WHAT_DO_WITH_TPET) as u16) {
            self.api
                .response((WHAT_DO_WITH_TPET) as u16, Handler::UmgahReward, &[]);
        } else if self.api.enabled((ANY_JOKES) as u16)
            && (i32::from(self.api.get(StoryKey::UMGAH_MENTIONED_TRICKS)) < 2)
        {
            self.api
                .response((ANY_JOKES) as u16, Handler::UmgahReward, &[]);
        }
        if self.api.enabled((SO_WHAT_FOR_NOW) as u16) {
            self.api
                .response((SO_WHAT_FOR_NOW) as u16, Handler::UmgahReward, &[]);
        }
        self.api
            .response((BYE_POST_ZOMBIE) as u16, Handler::CombatIsInevitable, &[]);
    }
    pub fn post_umgah_enc(&mut self) {
        if !(i32::from(self.api.get(StoryKey::UMGAH_ZOMBIE_BLOBBIES)) != 0) {
            self.api.set(StoryKey::MET_NORMAL_UMGAH, 1_u8);
        }
    }
    pub fn initialize(&mut self) {
        if ((i32::from(self.api.get(StoryKey::TALKING_PET)) != 0)
            && !(i32::from(self.api.get(StoryKey::UMGAH_HOSTILE)) != 0))
            || ((i32::from(self.api.activity()) as u8 as i32) == 5)
        {
            self.api.segue(0);
        } else {
            self.api.segue(1);
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
