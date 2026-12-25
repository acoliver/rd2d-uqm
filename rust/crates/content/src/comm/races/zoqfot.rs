//! Zoqfot dialogue, ported from the original C script.

pub(crate) use super::alliance::AllianceApi;
pub(crate) use crate::comm::races::descriptor::{Color, CommDescriptor, Point};
pub(crate) use uqm_engine::StoryKey;
mod acquaintance;
mod greeting;
mod homeworld;
mod information;
mod phrases;
mod war_news;
use phrases::*;
pub mod api;
pub(crate) use super::alliance::ZOQFOTPIK_SHIP;
pub(crate) use api::{Speaker, ZoqApi};

const GOODBYE_HOME: &[u16] = &[GOODBYE_HOME0, GOODBYE_HOME1];
const PLEASE_HURRY: &[u16] = &[PLEASE_HURRY0, PLEASE_HURRY1];
const GOODBYE: &[u16] = &[GOODBYE0, GOODBYE1, GOODBYE2, GOODBYE3];
const EMMISSARIES: &[u16] = &[
    EMMISSARIES0,
    EMMISSARIES1,
    EMMISSARIES2,
    EMMISSARIES3,
    EMMISSARIES4,
    EMMISSARIES5,
    EMMISSARIES6,
    EMMISSARIES7,
];
const WE_ALLY: &[u16] = &[WE_ALLY0, WE_ALLY1, WE_ALLY2, WE_ALLY3, WE_ALLY4, WE_ALLY5];
const SEE_TOLD_YOU: &[u16] = &[SEE_TOLD_YOU0, SEE_TOLD_YOU1, SEE_TOLD_YOU2, SEE_TOLD_YOU3];
const WE_ENEMIES: &[u16] = &[WE_ENEMIES0, WE_ENEMIES1];
const ALLY_WITH_US: &[u16] = &[
    ALLY_WITH_US0,
    ALLY_WITH_US1,
    ALLY_WITH_US2,
    ALLY_WITH_US3,
    ALLY_WITH_US4,
    ALLY_WITH_US5,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    ZoqFotIntro,
    FormAlliance,
    AquaintZoqFot,
    ZoqFotInfo,
    ZoqFotHome,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: ZoqApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::ZoqFotIntro => self.zoq_fot_intro(r),
            Handler::FormAlliance => self.form_alliance(r),
            Handler::AquaintZoqFot => self.aquaint_zoq_fot(r),
            Handler::ZoqFotInfo => self.zoq_fot_info(r),
            Handler::ZoqFotHome => self.zoq_fot_home(r),
        }
    }
    pub fn initialize(&mut self, _desc: &mut CommDescriptor) {
        self.api.segue(u32::from(
            self.api.alliance(ZOQFOTPIK_SHIP) != 1 && self.api.activity() as u8 != 5,
        ));
    }
    /// Zoq and Pik take turns, and Zoq always starts.
    fn take_turns(&mut self, lines: &[u16]) {
        for (line, speaker) in lines
            .iter()
            .zip([Speaker::Zoq, Speaker::Pik].into_iter().cycle())
        {
            self.api.speak(*line, speaker);
        }
    }
    fn exchange(&mut self, lines: &[u16]) {
        self.take_turns(lines);
        self.api.begin_talk(!0u16);
    }
    /// Holds the exchange for this visit and returns the next count. The last
    /// exchange repeats.
    fn exchange_numbered(&mut self, visits: u8, exchanges: &[&[u16]]) -> u8 {
        let index = usize::from(visits);
        if let Some(lines) = exchanges.get(index) {
            self.exchange(lines);
            if index + 1 == exchanges.len() {
                return visits;
            }
        }
        visits.wrapping_add(1)
    }
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        self.api.segue(0);
        match r {
            BYE_HOMEWORLD => self.exchange(GOODBYE_HOME),
            DECIDE_LATER => self.exchange(PLEASE_HURRY),
            VALUABLE_INFO => self.exchange(GOODBYE),
            HOW_CAN_I_HELP => self.exchange(EMMISSARIES),
            SURE => {
                self.exchange(WE_ALLY);
                self.join_alliance();
                self.api.set(StoryKey::ZOQFOT_HOME_VISITS, 0_u8);
            }
            ALL_VERY_INTERESTING => {
                self.exchange(SEE_TOLD_YOU);
                self.api.set(StoryKey::ZOQFOT_HOSTILE, 1_u8);
                self.api.set(StoryKey::ZOQFOT_HOME_VISITS, 0_u8);
                self.api.segue(1);
            }
            NEVER => {
                self.exchange(WE_ENEMIES);
                self.api.set(StoryKey::ZOQFOT_HOME_VISITS, 0_u8);
                self.api.set(StoryKey::ZOQFOT_HOSTILE, 1_u8);
                self.api.segue(1);
            }
            _ => {}
        }
    }
    fn join_alliance(&mut self) {
        self.api.set_allied(ZOQFOTPIK_SHIP, true);
        self.api.event(1, 3, 0, 0, 6);
    }
    pub(crate) fn form_alliance(&mut self, _r: u16) {
        self.exchange(ALLY_WITH_US);
        self.api.response(SURE, Handler::ExitConversation, &[]);
        self.api.response(NEVER, Handler::ExitConversation, &[]);
        self.api
            .response(DECIDE_LATER, Handler::ExitConversation, &[]);
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
