//! Starbase and Hayes dialogue, ported from the original C script.

use crate::comm::races::script::{Name, TextFragment};

pub(crate) use super::encounter::EncounterApi;
pub(crate) use uqm_engine::StoryKey;
mod briefing;
mod bulletins;
mod condition;
mod devices;
mod phrases;
use phrases::*;
pub mod api;
pub(crate) use api::*;
pub(crate) const SPATHI_SHIP: u16 = 6;
pub(crate) const GOOD_GUY: u16 = 1;

/// Resource units awarded when Hayes brings the Starbase online.
pub const STARBASE_READY_REWARD: u16 = 2500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ByeBye,
    AllianceInfo,
    HierarchyInfo,
    AlienRaces,
    WarInfo,
    AncientHistory,
    TellHistory,
    DefeatUrquan,
    TellMission,
    TellStarBase,
    NeedInfo,
    NormalStarbase,
    SellMinerals,
}
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum Response {
    Complete,
    SellMinerals,
}

#[derive(Default)]
pub struct Session {
    bulletins: u32,
    stacks: [u8; 4],
    alliance: u8,
    hierarchy: u8,
    races: u8,
    war: u8,
    ancient: u8,
    defeat: u8,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
    pub session: &'a mut Session,
}
impl<A: StarbaseApi> Dialogue<'_, A> {
    pub fn handle(&mut self, handler: Handler, r: u16) -> Response {
        match handler {
            Handler::ByeBye => self.bye_bye(r),
            Handler::AllianceInfo => self.alliance_info(r),
            Handler::HierarchyInfo => self.hierarchy_info(r),
            Handler::AlienRaces => self.alien_races(r),
            Handler::WarInfo => self.war_info(r),
            Handler::AncientHistory => self.ancient_history(r),
            Handler::TellHistory => self.tell_history(r),
            Handler::DefeatUrquan => self.defeat_urquan(r),
            Handler::TellMission => self.tell_mission(r),
            Handler::TellStarBase => self.tell_star_base(r),
            Handler::NeedInfo => self.need_info(r),
            Handler::NormalStarbase => self.normal_starbase(r),
            Handler::SellMinerals => return Response::SellMinerals,
        }
        Response::Complete
    }
    pub(crate) fn get32(&self, keys: [StoryKey; 4]) -> u32 {
        u32::from_le_bytes(keys.map(|key| self.api.get(key)))
    }

    pub(crate) fn set32(&mut self, keys: [StoryKey; 4], value: u32) {
        for (key, byte) in keys.into_iter().zip(value.to_le_bytes()) {
            self.api.set(key, byte);
        }
    }

    pub(crate) fn check_timing(&mut self, mut month_index: u16, mut day_index: u16) -> bool {
        let days_in_month = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        let mut mi = u16::from(self.api.get(StoryKey::STARBASE_MONTH));
        let mut year_index = 2155;
        day_index += u16::from(self.api.get(StoryKey::STARBASE_DAY));
        while day_index > days_in_month[usize::from(mi - 1)] {
            day_index -= days_in_month[usize::from(mi - 1)];
            mi += 1;
            if mi > 12 {
                mi = 1;
                year_index += 1;
            }
        }
        month_index += mi;
        year_index += (month_index - 1) / 12;
        month_index = ((month_index - 1) % 12) + 1;
        let now = self.api.date();
        (year_index, month_index, day_index) < (now.year, u16::from(now.month), u16::from(now.day))
    }

    pub fn finish_mineral_sale(&mut self, r: u16, total: u16) {
        let (key, pairs) = if total < 1000 {
            (
                StoryKey::LIGHT_MINERAL_LOAD,
                [
                    (LIGHT_LOAD_A0, LIGHT_LOAD_A1),
                    (LIGHT_LOAD_B0, LIGHT_LOAD_B1),
                    (LIGHT_LOAD_C0, LIGHT_LOAD_C1),
                    (LIGHT_LOAD_D0, LIGHT_LOAD_D1),
                    (LIGHT_LOAD_E0, LIGHT_LOAD_E1),
                    (LIGHT_LOAD_F0, LIGHT_LOAD_F1),
                    (LIGHT_LOAD_G0, LIGHT_LOAD_G1),
                ],
            )
        } else if total < 2500 {
            (
                StoryKey::MEDIUM_MINERAL_LOAD,
                [
                    (MEDIUM_LOAD_A0, MEDIUM_LOAD_A1),
                    (MEDIUM_LOAD_B0, MEDIUM_LOAD_B1),
                    (MEDIUM_LOAD_C0, MEDIUM_LOAD_C1),
                    (MEDIUM_LOAD_D0, MEDIUM_LOAD_D1),
                    (MEDIUM_LOAD_E0, MEDIUM_LOAD_E1),
                    (MEDIUM_LOAD_F0, MEDIUM_LOAD_F1),
                    (MEDIUM_LOAD_G0, MEDIUM_LOAD_G1),
                ],
            )
        } else {
            (
                StoryKey::HEAVY_MINERAL_LOAD,
                [
                    (HEAVY_LOAD_A0, HEAVY_LOAD_A1),
                    (HEAVY_LOAD_B0, HEAVY_LOAD_B1),
                    (HEAVY_LOAD_C0, HEAVY_LOAD_C1),
                    (HEAVY_LOAD_D0, HEAVY_LOAD_D1),
                    (HEAVY_LOAD_E0, HEAVY_LOAD_E1),
                    (HEAVY_LOAD_F0, HEAVY_LOAD_F1),
                    (HEAVY_LOAD_G0, HEAVY_LOAD_G1),
                ],
            )
        };
        let visit = self.api.get(key);
        let (p1, p2) = pairs.get(usize::from(visit)).copied().unwrap_or((0, 0));
        self.api
            .set(key, if visit == 6 { 6 } else { visit.wrapping_add(1) });
        self.api.npc(i32::from(p1));
        if !self.api.using_speech() {
            self.api.npc(i32::from(SPACE));
            self.api.npc_name(Name::Commander);
        }
        self.api.npc(i32::from(p2));
        self.normal_starbase(r);
    }

    pub fn initialize(&mut self) {
        self.session.bulletins = 0;
        self.api.segue(0);
    }
    pub(crate) fn bye_bye(&mut self, _r: u16) {
        self.session.bulletins |= self.get32(STARBASE_BULLETS);
        self.set32(STARBASE_BULLETS, self.session.bulletins);
        if self.api.get(StoryKey::CHMMR_BOMB_STATE) >= 2 {
            self.api.npc(i32::from(GOOD_LUCK_AGAIN));
        } else {
            let mut p_str0: u16 = 0;
            let mut p_str1: u16 = 0;
            match (self.api.random() as u8) & 7 {
                0 => {
                    p_str0 = NORMAL_GOODBYE_A0;
                    p_str1 = NORMAL_GOODBYE_A1;
                }
                1 => {
                    p_str0 = NORMAL_GOODBYE_B0;
                    p_str1 = NORMAL_GOODBYE_B1;
                }
                2 => {
                    p_str0 = NORMAL_GOODBYE_C0;
                    p_str1 = NORMAL_GOODBYE_C1;
                }
                3 => {
                    p_str0 = NORMAL_GOODBYE_D0;
                    p_str1 = NORMAL_GOODBYE_D1;
                }
                4 => {
                    p_str0 = NORMAL_GOODBYE_E0;
                    p_str1 = NORMAL_GOODBYE_E1;
                }
                5 => {
                    p_str0 = NORMAL_GOODBYE_F0;
                    p_str1 = NORMAL_GOODBYE_F1;
                }
                6 => {
                    p_str0 = NORMAL_GOODBYE_G0;
                    p_str1 = NORMAL_GOODBYE_G1;
                }
                7 => {
                    p_str0 = NORMAL_GOODBYE_H0;
                    p_str1 = NORMAL_GOODBYE_H1;
                }
                _ => {}
            }
            self.api.npc(i32::from(p_str0));
            if !(self.api.using_speech()) {
                self.api.npc(i32::from(SPACE));
                self.api.npc_name(Name::Commander);
            }
            self.api.npc(i32::from(p_str1));
        }
    }
    pub(crate) fn normal_starbase(&mut self, r: u16) {
        if r == NO_NEED_INFO {
            self.api.npc(i32::from(OK_NO_NEED_INFO));
        } else if r == NEW_DEVICES {
            self.discuss_devices(true);
        } else if r == REPEAT_BULLETINS {
            self.check_bulletins(true);
        } else if r == 0 {
            if self.api.get(StoryKey::MOONBASE_ON_SHIP) != 0 {
                self.welcome_moonbase();
            } else if self.api.get(StoryKey::STARBASE_VISITED) != 0 {
                self.check_bulletins(false);
            } else {
                self.greet_commander();
                self.check_bulletins(false);
            }
            self.api.set(StoryKey::STARBASE_VISITED, 1_u8);
        }
        if self.api.ship().mineral_mass != 0 {
            self.api.response(HAVE_MINERALS, Handler::SellMinerals, &[]);
        }
        if self.discuss_devices(false) {
            self.api.response(NEW_DEVICES, Handler::NormalStarbase, &[]);
        }
        if self.session.bulletins != 0 {
            self.api
                .response(REPEAT_BULLETINS, Handler::NormalStarbase, &[]);
        }
        self.api.response(NEED_INFO, Handler::NeedInfo, &[]);
        self.api.response(GOODBYE_COMMANDER, Handler::ByeBye, &[]);
    }
    fn welcome_moonbase(&mut self) {
        self.api.npc(i32::from(STARBASE_IS_READY_A));
        if self.api.using_speech() {
            self.api.npc(i32::from(YOUR_FLAGSHIP_3DO1));
        } else {
            self.api.npc(i32::from(YOUR_FLAGSHIP_PC));
            self.api.npc_name(Name::Ship);
        }
        self.api.npc(i32::from(STARBASE_IS_READY_B));
        if self.api.using_speech() {
            self.api.npc(i32::from(YOUR_FLAGSHIP_3DO0));
        } else {
            self.api.npc_name(Name::Ship);
        }
        self.api.npc(i32::from(STARBASE_IS_READY_C));
        self.api.gauges(0, 0, i32::from(STARBASE_READY_REWARD));
        self.api
            .set(StoryKey::STARBASE_MONTH, self.api.date().month);
        self.api.set(StoryKey::STARBASE_DAY, self.api.date().day);
    }
    fn greet_commander(&mut self) {
        let (mut p_str0, mut p_str1) = (0_u16, 0_u16);
        match (self.api.random() as u8) & 7 {
            0 => {
                p_str0 = NORMAL_HELLO_A0;
                p_str1 = NORMAL_HELLO_A1;
            }
            1 => {
                p_str0 = NORMAL_HELLO_B0;
                p_str1 = NORMAL_HELLO_B1;
            }
            2 => {
                p_str0 = NORMAL_HELLO_C0;
                p_str1 = NORMAL_HELLO_C1;
            }
            3 => {
                p_str0 = NORMAL_HELLO_D0;
                p_str1 = NORMAL_HELLO_D1;
            }
            4 => {
                p_str0 = NORMAL_HELLO_E0;
                p_str1 = NORMAL_HELLO_E1;
            }
            5 => {
                p_str0 = NORMAL_HELLO_F0;
                p_str1 = NORMAL_HELLO_F1;
            }
            6 => {
                p_str0 = NORMAL_HELLO_G0;
                p_str1 = NORMAL_HELLO_G1;
            }
            7 => {
                p_str0 = NORMAL_HELLO_H0;
                p_str1 = NORMAL_HELLO_H1;
            }
            _ => {}
        }
        self.api.npc(i32::from(p_str0));
        if !(self.api.using_speech()) {
            self.api.npc(i32::from(SPACE));
            self.api.npc_name(Name::Commander);
        }
        self.api.npc(i32::from(p_str1));
    }
    pub fn intro(&mut self) {
        self.normal_starbase(0);
    }
    pub fn post_starbase_enc(&mut self) {
        self.api.set(StoryKey::MOONBASE_ON_SHIP, 0_u8);
        if self.api.get(StoryKey::CHMMR_BOMB_STATE) == 2 {
            self.api.set(StoryKey::CHMMR_BOMB_STATE, 3_u8);
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
