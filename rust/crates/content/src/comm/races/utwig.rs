//! Utwig dialogue, ported from the original C script.

pub(crate) use super::alliance::AllianceApi;
pub(crate) use crate::comm::races::descriptor::CommDescriptor;
use crate::comm::races::script::{Name, TextFragment};
pub(crate) use uqm_engine::StoryKey;
mod bomb;
mod exit;
mod greeting;
mod homeworld;
mod neutral;
mod phrases;
pub(crate) use super::alliance::{SUPOX_SHIP, UTWIG_SHIP};
use phrases::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    AlliedHome,
    ExitConversation,
    BeforeKohrAh,
    AfterKohrAh,
    NeutralUtwig,
    BombWorld,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::AlliedHome => self.allied_home(r),
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::BeforeKohrAh => self.before_kohr_ah(r),
            Handler::AfterKohrAh => self.after_kohr_ah(r),
            Handler::NeutralUtwig => self.neutral_utwig(r),
            Handler::BombWorld => self.bomb_world(r),
        }
    }
    pub fn initialize(&mut self, desc: &mut CommDescriptor) {
        if self.api.get(StoryKey::UTWIG_HAVE_ULTRON) != 0 {
            desc.alien_alt_song_res = Some(c"comm.utwig.ultron.music");
            desc.alien_song_flags |= 1;
        } else {
            desc.alien_song_flags &= !1;
        }
        self.api.segue(u32::from(
            self.api.get(StoryKey::UTWIG_HAVE_ULTRON) == 0 && self.api.activity() as u8 != 5,
        ));
    }
    fn at_bomb_world(&self) -> bool {
        (self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 6)) != 0
    }
    fn at_homeworld(&self) -> bool {
        (self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 7)) != 0
    }
    fn answer_and_set(&mut self, line: u16, key: StoryKey, value: u8) {
        self.api.npc(i32::from(line));
        self.api.set(key, value);
    }
    fn turn_hostile(&mut self) {
        self.api.set(StoryKey::UTWIG_HOSTILE, 1_u8);
        self.api.set(StoryKey::UTWIG_INFO, 0_u8);
        self.api.set(StoryKey::UTWIG_HOME_VISITS, 0_u8);
        self.api.set(StoryKey::UTWIG_VISITS, 0_u8);
        self.api.set(StoryKey::BOMB_VISITS, 0_u8);
    }
    pub(crate) fn before_kohr_ah(&mut self, r: u16) {
        if r == WHATS_UP_BEFORE_SPACE {
            self.api.say_next(
                StoryKey::UTWIG_INFO,
                &[GENERAL_INFO_BEFORE_SPACE_1, GENERAL_INFO_BEFORE_SPACE_2],
            );
            self.api.disable(WHATS_UP_BEFORE_SPACE);
        } else if r == WHAT_NOW_BEFORE_SPACE {
            self.api.npc(i32::from(DO_THIS_BEFORE_SPACE));
            self.api.disable(WHAT_NOW_BEFORE_SPACE);
        }
        if self.api.enabled(WHATS_UP_BEFORE_SPACE) {
            self.api
                .response(WHATS_UP_BEFORE_SPACE, Handler::BeforeKohrAh, &[]);
        }
        if self.api.enabled(WHAT_NOW_BEFORE_SPACE) {
            self.api
                .response(WHAT_NOW_BEFORE_SPACE, Handler::BeforeKohrAh, &[]);
        }
        self.api
            .response(BYE_BEFORE_SPACE, Handler::ExitConversation, &[]);
    }
    pub(crate) fn after_kohr_ah(&mut self, r: u16) {
        if r == WHATS_UP_AFTER_SPACE {
            self.api.say_next(
                StoryKey::UTWIG_INFO,
                &[GENERAL_INFO_AFTER_SPACE_1, GENERAL_INFO_AFTER_SPACE_2],
            );
            self.api.disable(WHATS_UP_AFTER_SPACE);
        } else if r == WHAT_NOW_AFTER_SPACE {
            self.api.npc(i32::from(DO_THIS_AFTER_SPACE));
            self.api.disable(WHAT_NOW_AFTER_SPACE);
        }
        if self.api.enabled(WHATS_UP_AFTER_SPACE) {
            self.api
                .response(WHATS_UP_AFTER_SPACE, Handler::AfterKohrAh, &[]);
        }
        if self.api.enabled(WHAT_NOW_AFTER_SPACE) {
            self.api
                .response(WHAT_NOW_AFTER_SPACE, Handler::AfterKohrAh, &[]);
        }
        self.api
            .response(BYE_AFTER_SPACE, Handler::ExitConversation, &[]);
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
