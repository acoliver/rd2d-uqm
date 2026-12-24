//! Melnorme dialogue and trading, ported from melnorm.c.

pub(crate) use super::encounter::EncounterApi;
pub(crate) use uqm_engine::{world::SisState as CSisState, StoryKey};
mod anger;
pub mod api;
pub mod numbers;
mod phrases;
mod rescue;
mod trade;
pub(crate) use api::MelnormApi;
use {self::phrases::*, super::script::TextFragment};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    DoRescue,
    DoBuy,
    DoSell,
    NatureOfConversation,
    DoBluster,
    DoFirstMeeting,
    DoMelnormeMiffed,
    DoMelnormePissed,
}

pub(crate) const fn empty_ship() -> CSisState {
    CSisState {
        log_x: 0,
        log_y: 0,
        res_units: 0,
        fuel_on_board: 0,
        crew_enlisted: 0,
        total_element_mass: 0,
        total_bio_mass: 0,
        module_slots: [22; 16],
        drive_slots: [20; 11],
        jet_slots: [21; 8],
        num_landers: 0,
        element_amounts: [0; 8],
        ship_name: [0; 16],
        commander_name: [0; 16],
        planet_name: [0; 16],
    }
}
pub struct Session {
    local_stack0: u8,
    local_stack1: u8,
    asked_to_buy: bool,
    prev_msg_mode: i32,
    rescue_fuel: u16,
    sis_copy: CSisState,
}
impl Session {
    pub const fn new() -> Self {
        Self {
            local_stack0: 0,
            local_stack1: 0,
            asked_to_buy: false,
            prev_msg_mode: 0,
            rescue_fuel: 0,
            sis_copy: empty_ship(),
        }
    }
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
    pub session: &'a mut Session,
}

#[derive(Clone, Copy)]
pub(crate) enum Tech {
    Module(usize, u8),
    Shield(u8),
    State(StoryKey),
}
pub(crate) const TECHS: [Tech; 13] = [
    Tech::Module(10, 80),
    Tech::State(StoryKey::IMPROVED_LANDER_SPEED),
    Tech::Module(13, 80),
    Tech::Shield(0),
    Tech::State(StoryKey::IMPROVED_LANDER_CARGO),
    Tech::Module(6, 20),
    Tech::State(StoryKey::IMPROVED_LANDER_SHOT),
    Tech::Shield(1),
    Tech::Module(12, 100),
    Tech::Shield(2),
    Tech::Shield(3),
    Tech::Module(11, 120),
    Tech::Module(8, 80),
];
impl<A: MelnormApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::DoRescue => self.do_rescue(r),
            Handler::DoBuy => self.do_buy(r),
            Handler::DoSell => self.do_sell(r),
            Handler::NatureOfConversation => self.nature_of_conversation(r),
            Handler::DoBluster => self.do_bluster(r),
            Handler::DoFirstMeeting => self.do_first_meeting(r),
            Handler::DoMelnormeMiffed => self.do_melnorme_miffed(r),
            Handler::DoMelnormePissed => self.do_melnorme_pissed(r),
        }
    }
    pub fn initialize(&mut self) {
        self.session.local_stack0 = 0;
        self.session.local_stack1 = 0;
        self.session.prev_msg_mode = 0;
        self.api.segue(0);
        self.session.asked_to_buy = false;
    }
    pub(crate) fn has_tech(&self, i: usize) -> bool {
        match TECHS[i] {
            Tech::Module(id, _) => self.api.module_cost(id) != 0,
            Tech::Shield(bit) => self.api.get(StoryKey::LANDER_SHIELDS) & (1 << bit) != 0,
            Tech::State(key) => self.api.get(key) != 0,
        }
    }
    pub(crate) fn grant_tech(&mut self, i: usize) {
        match TECHS[i] {
            Tech::Module(id, cost) => self.api.set_module_cost(id, cost),
            Tech::Shield(bit) => self.api.set(
                StoryKey::LANDER_SHIELDS,
                self.api.get(StoryKey::LANDER_SHIELDS) | (1 << bit),
            ),
            Tech::State(key) => self.api.set(key, 1),
        }
    }
    pub(crate) fn next_tech(&self) -> Option<usize> {
        (0..TECHS.len()).find(|&i| !self.has_tech(i))
    }
    pub(crate) fn credits(&self) -> u16 {
        u16::from_le_bytes([
            self.api.get(StoryKey::MELNORME_CREDIT0),
            self.api.get(StoryKey::MELNORME_CREDIT1),
        ])
    }
    pub(crate) fn set_credits(&mut self, credits: u16) {
        let [lo, hi] = credits.to_le_bytes();
        self.api.set(StoryKey::MELNORME_CREDIT0, lo);
        self.api.set(StoryKey::MELNORME_CREDIT1, hi);
    }
    pub(crate) fn delta_credit(&mut self, delta: i16) -> bool {
        let credit = self.credits();
        if delta >= 0 || -i32::from(delta) <= i32::from(credit) {
            self.set_credits(credit.wrapping_add(delta as u16));
            self.api.draw_status();
            true
        } else {
            self.api.npc(i32::from(NEED_MORE_CREDIT0));
            self.api.number(-i32::from(delta) - i32::from(credit));
            self.api.npc(i32::from(NEED_MORE_CREDIT1));
            false
        }
    }
    pub(crate) fn any_info(&self) -> bool {
        self.api.get(StoryKey::MELNORME_EVENTS_INFO_STACK) < 8
            || self.api.get(StoryKey::MELNORME_ALIEN_INFO_STACK) < 16
            || self.api.get(StoryKey::MELNORME_HISTORY_INFO_STACK) < 9
    }
    pub(crate) fn info(&mut self, r: u16) {
        let (key, first, count) = match r {
            BUY_CURRENT_EVENTS => (StoryKey::MELNORME_EVENTS_INFO_STACK, OK_BUY_EVENT_1, 8),
            BUY_ALIEN_RACES => (StoryKey::MELNORME_ALIEN_INFO_STACK, OK_BUY_ALIEN_RACE_1, 16),
            BUY_HISTORY => (StoryKey::MELNORME_HISTORY_INFO_STACK, OK_BUY_HISTORY_1, 9),
            _ => unreachable!(),
        };
        let stack = self.api.get(key);
        let phrase = first + u16::from(stack.min(count - 1));
        if r == BUY_ALIEN_RACES {
            if phrase == OK_BUY_ALIEN_RACE_14 && self.api.get(StoryKey::FOUND_PLUTO_SPATHI) == 0 {
                self.api.set(StoryKey::KNOW_SPATHI_PASSWORD, 1);
                self.api.set(StoryKey::SPATHI_HOME_VISITS, 7);
            }
            if phrase == OK_BUY_ALIEN_RACE_15 {
                if self.api.get(StoryKey::KNOW_ABOUT_SHATTERED) < 2 {
                    self.api.set(StoryKey::KNOW_ABOUT_SHATTERED, 2);
                }
                self.api.set(StoryKey::KNOW_SYREEN_WORLD_SHATTERED, 1);
            }
        }
        self.api.npc(i32::from(phrase));
        self.api.set(key, stack.wrapping_add(1));
    }
    pub(crate) fn capacity(&self) -> u32 {
        1000 + self
            .api
            .ship()
            .module_slots
            .iter()
            .map(|&m| match m {
                5 => 5000,
                6 => 10000,
                _ => 0,
            })
            .sum::<u32>()
    }
    pub(crate) fn yack0_respond(&mut self) {
        match self.api.get(StoryKey::MELNORME_YACK_STACK0) {
            0 => {
                let mut fragments = vec![TextFragment::phrase(WE_ARE_FROM_ALLIANCE0)];
                fragments.extend(self.api.alliance_fragments(NAME_1));
                self.api
                    .response(WE_ARE_FROM_ALLIANCE0, Handler::DoFirstMeeting, &fragments);
            }
            1 => self.api.response(HOW_KNOW, Handler::DoFirstMeeting, &[]),
            _ => {}
        }
    }
    pub(crate) fn do_first_meeting(&mut self, r: u16) {
        let mut last_stack = 0;
        if r == 0 {
            let mut n = self.api.get(StoryKey::MELNORME_BUSINESS_COUNT);
            match n {
                0..=1 => {
                    self.api.npc(1 + i32::from(n));
                    n += 1;
                }
                2 => self.api.npc(3),
                _ => {
                    n = n.wrapping_add(1);
                }
            }
            self.api.set(StoryKey::MELNORME_BUSINESS_COUNT, n);
        } else if r == WE_ARE_FROM_ALLIANCE0 {
            self.api.set(StoryKey::MELNORME_YACK_STACK0, 1);
            self.api.npc(i32::from(KNOW_OF_YOU));
        } else if r == HOW_KNOW {
            self.api.set(StoryKey::MELNORME_YACK_STACK0, 2);
            self.api.npc(i32::from(KNOW_BECAUSE));
        } else if r == WHAT_ABOUT_YOURSELVES {
            last_stack = 1;
            self.api.set(StoryKey::MELNORME_YACK_STACK1, 1);
            self.api.npc(i32::from(NO_TALK_ABOUT_OURSELVES));
        } else if r == WHAT_FACTORS {
            last_stack = 1;
            self.api.set(StoryKey::MELNORME_YACK_STACK1, 2);
            self.api.npc(i32::from(FACTORS_ARE));
        } else if r == WHAT_ABOUT_UNIVERSE {
            last_stack = 2;
            self.api.set(StoryKey::MELNORME_YACK_STACK2, 1);
            self.api.npc(i32::from(NO_FREE_LUNCH));
        } else if r == GIVING_IS_GOOD_1 {
            last_stack = 2;
            self.api.set(StoryKey::MELNORME_YACK_STACK2, 2);
            self.api.npc(i32::from(GIVING_IS_BAD_1));
        } else if r == GIVING_IS_GOOD_2 {
            last_stack = 2;
            self.api.set(StoryKey::MELNORME_YACK_STACK2, 3);
            self.api.npc(i32::from(GIVING_IS_BAD_2));
        } else if r == YES_REALLY_TESTING {
            self.api.fade_palette(0, 420);
            self.api.npc(i32::from(TEST_RESULTS));
        } else if r == WE_APOLOGIZE {
            self.api.set(StoryKey::MELNORME_ANGER, 0);
            self.api.fade_palette(0, 420);
            self.api.npc(i32::from(APOLOGY_ACCEPTED));
        }
        let mut stacks = [0, 1, 2];
        stacks.swap(0, last_stack);
        for stack in stacks {
            match stack {
                0 => self.yack0_respond(),
                1 => self.yack1_respond(),
                _ => self.yack2_respond(),
            }
        }
        self.api
            .response(NO_TRADE_NOW, Handler::ExitConversation, &[]);
    }
    pub fn post_melnorme_enc(&mut self) {
        if self.session.prev_msg_mode != 0 {
            self.api.status_mode(self.session.prev_msg_mode);
        }
        self.api.draw_status();
    }
}

impl<A: MelnormApi> Dialogue<'_, A> {
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        if r == NO_TRADE_NOW {
            self.api.npc(i32::from(OK_NO_TRADE_NOW_BYE));
        } else if r == YOURE_ON {
            self.api.npc(i32::from(YOU_GIVE_US_NO_CHOICE));
            self.api.set(StoryKey::MELNORME_ANGER, 1_u8);
            self.api.segue(1);
        } else if r == SO_WE_CAN_ATTACK {
            self.api.npc(i32::from(DECEITFUL_HUMAN));
            self.api.set(StoryKey::MELNORME_ANGER, 2_u8);
            self.api.segue(1);
        } else if r == BYE_MELNORME_SLIGHTLY_ANGRY {
            self.api.npc(i32::from(MELNORME_SLIGHTLY_ANGRY_GOODBYE));
        } else if r == OK_STRIP_ME {
            self.accept_stripping();
        } else if r == FIGHT_SOME_MORE {
            self.api.npc(i32::from(OK_FIGHT_SOME_MORE));
            self.api.set(StoryKey::MELNORME_ANGER, 3_u8);
            self.api.segue(1);
        } else if r == BYE_MELNORME_PISSED_OFF {
            self.api.npc(i32::from(MELNORME_PISSED_OFF_GOODBYE));
        } else if r == WELL_IF_THATS_THE_WAY_YOU_FEEL {
            self.api.npc(i32::from(WE_FIGHT_AGAIN));
            self.api.segue(1);
        } else if r == YOU_HATE_US_SO_WE_GO_AWAY {
            self.api.npc(i32::from(HATE_YOU_GOODBYE));
        } else if r == TAKE_IT {
            self.strip_ship(0);
            self.api.npc(i32::from(HAPPY_TO_HAVE_RESCUED));
        } else if r == LEAVE_IT {
            self.api.set(StoryKey::MELNORME_RESCUE_REFUSED, 1_u8);
            self.api.npc(i32::from(MAYBE_SEE_YOU_LATER));
        } else if r == NO_HELP {
            self.api.set(StoryKey::MELNORME_RESCUE_REFUSED, 1_u8);
            self.api.npc(i32::from(GOODBYE_AND_GOODLUCK));
        } else if r == NO_CHANGED_MIND {
            self.api.npc(i32::from(GOODBYE_AND_GOODLUCK_AGAIN));
        } else if r == BE_LEAVING_NOW || r == GOODBYE {
            self.api.npc(i32::from(FRIENDLY_GOODBYE));
        }
    }
    fn accept_stripping(&mut self) {
        if self.ship_worth() < 80 {
            self.api.npc(i32::from(NOT_WORTH_STRIPPING));
        } else {
            self.api.set(StoryKey::MELNORME_ANGER, 0_u8);
            self.strip_ship(65535);
            self.api.npc(i32::from(FAIR_JUSTICE));
        }
    }
    pub(crate) fn yack1_respond(&mut self) {
        match self.api.get(StoryKey::MELNORME_YACK_STACK1) {
            0 => {
                self.api
                    .response(WHAT_ABOUT_YOURSELVES, Handler::DoFirstMeeting, &[]);
            }
            1 => {
                self.api
                    .response(WHAT_FACTORS, Handler::DoFirstMeeting, &[]);
                self.api
                    .response(GET_ON_WITH_BUSINESS, Handler::NatureOfConversation, &[]);
            }
            2 => {
                self.api
                    .response(GET_ON_WITH_BUSINESS, Handler::NatureOfConversation, &[]);
            }
            _ => {}
        }
    }
    pub(crate) fn yack2_respond(&mut self) {
        match self.api.get(StoryKey::MELNORME_YACK_STACK2) {
            0 => {
                self.api
                    .response(WHAT_ABOUT_UNIVERSE, Handler::DoFirstMeeting, &[]);
            }
            1 => {
                self.api
                    .response(GIVING_IS_GOOD_1, Handler::DoFirstMeeting, &[]);
            }
            2 => {
                self.api
                    .response(GIVING_IS_GOOD_2, Handler::DoFirstMeeting, &[]);
            }
            3 => {
                self.api
                    .response(TRADE_IS_FOR_THE_WEAK, Handler::DoBluster, &[]);
            }
            _ => {}
        }
    }
    pub fn intro(&mut self) {
        self.session.prev_msg_mode = self.api.status_mode(3);
        if self.api.get(StoryKey::MET_MELNORME) == 0 {
            self.api.set(StoryKey::MET_MELNORME, 1_u8);
            self.do_first_meeting(0);
        } else {
            match self.api.get(StoryKey::MELNORME_ANGER) {
                0 => {
                    if self.api.get(StoryKey::MELNORME_YACK_STACK2) <= 5 {
                        self.do_first_meeting(0);
                    } else {
                        self.nature_of_conversation(0);
                    }
                }
                1 => {
                    self.do_melnorme_miffed(0);
                }
                2 => {
                    self.do_melnorme_pissed(0);
                }
                _ => {
                    self.do_melnorme_hate(0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
