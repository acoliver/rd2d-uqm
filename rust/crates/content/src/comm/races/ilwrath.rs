//! Ilwrath dialogue, ported from the original C script.

pub(crate) use super::encounter::EncounterApi;
pub(crate) use crate::comm::races::descriptor::CommDescriptor;
pub(crate) use uqm_engine::StoryKey;
mod greeting;
mod homeworld;
mod phrases;
mod worship;
use phrases::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    CombatIsInevitable,
    IlwrathGods,
    IlwrathInfo,
    IlwrathHome,
    GodsOrder,
    GodsSpeak,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub fn handle(&mut self, handler: Handler, r: u16) {
        match handler {
            Handler::CombatIsInevitable => self.combat_is_inevitable(r),
            Handler::IlwrathGods => self.ilwrath_gods(r),
            Handler::IlwrathInfo => self.ilwrath_info(r),
            Handler::IlwrathHome => self.ilwrath_home(r),
            Handler::GodsOrder => self.gods_order(r),
            Handler::GodsSpeak => self.gods_speak(r),
        }
    }
    pub fn initialize(&mut self, _desc: &mut CommDescriptor) {
        let peaceful = self.api.get(StoryKey::PROBE_ILWRATH_ENCOUNTER) != 0
            || self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & ((1 << 4) | (1 << 5)) != 0
            || self.api.activity() as u8 == 5;
        self.api.segue(u32::from(!peaceful));
    }
    pub(crate) fn combat_is_inevitable(&mut self, r: u16) {
        self.api.segue(1);
        match r {
            WHATS_UP => {
                self.api.npc(i32::from(GENERAL_INFO));
                self.api.response(BYE, Handler::CombatIsInevitable, &[]);
            }
            WHATS_UP_SPACE_1 | WHATS_UP_SPACE_2 | WHATS_UP_SPACE_3 | WHATS_UP_SPACE_4
            | WHATS_UP_SPACE_5 => self.api.say_next(
                StoryKey::ILWRATH_INFO,
                &[
                    GENERAL_INFO_SPACE_1,
                    GENERAL_INFO_SPACE_2,
                    GENERAL_INFO_SPACE_3,
                    GENERAL_INFO_SPACE_4,
                    GENERAL_INFO_SPACE_5,
                ],
            ),
            BYE_GODS => {
                self.api.npc(i32::from(GOODBYE_GODS));
                self.api.segue(0);
            }
            _ => self.answer_before_combat(r),
        }
    }
    fn answer_before_combat(&mut self, r: u16) {
        let answer = match r {
            YOU_ARE_WEAK => STRENGTH_NOT_ALL,
            SLAY_BY_THOUSANDS => NO_SLAY_BY_THOUSANDS,
            EASE_UP => NO_EASE_UP,
            BYE_SPACE => GOODBYE_AND_DIE_SPACE,
            BYE_HOMEWORLD => GOODBYE_AND_DIE_HOMEWORLD,
            WANT_PEACE => NO_PEACE,
            WANT_ALLIANCE => NO_ALLIANCE,
            BUT_EVIL_IS_DEFINED => DONT_CONFUSE_US,
            BYE => GOODBYE_AND_DIE,
            WHERE_YOU_COME_FROM => CAME_FROM,
            IT_WILL_BE_A_PLEASURE => WHO_BLASTS_WHO,
            SURRENDER => NO_SURRENDER,
            BE_REASONABLE => NOT_REASONABLE,
            _ => return,
        };
        self.api.npc(i32::from(answer));
    }
    /// Answers a question that can only be asked once.
    fn answer_once(&mut self, question: u16, answer: u16) {
        self.api.npc(i32::from(answer));
        self.api.disable(question);
    }
    /// Offers the questions that are still open and returns whether any were.
    fn offer_enabled(&mut self, questions: &[u16], handler: Handler) -> bool {
        let mut offered = false;
        for &question in questions {
            if self.api.enabled(question) {
                self.api.response(question, handler, &[]);
                offered = true;
            }
        }
        offered
    }
    pub fn post_ilwrath_enc(&mut self) {}
}

#[cfg(test)]
mod tests;

pub mod descriptor;
