//! The player speaks to the Ilwrath as their gods.

use super::{phrases::*, Dialogue, EncounterApi, Handler, StoryKey};

impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn gods_speak(&mut self, r: u16) {
        match r {
            0 => self.greet_gods(),
            GO_KILL_THRADDASH => {
                self.api.npc(i32::from(OK_KILL_THRADDASH));
                self.api.set(StoryKey::ILWRATH_DECEIVED, 1_u8);
                self.api.advance_ilwrath();
            }
            WORSHIP_US => {
                self.api.say_next(
                    StoryKey::ILWRATH_WORSHIP,
                    &[WE_WORSHIP_1, WE_WORSHIP_2, WE_WORSHIP_3],
                );
                self.api.disable(WORSHIP_US);
            }
            ENOUGH_ORDERS => self.api.npc(i32::from(NEVER_ENOUGH)),
            _ => {}
        }
        if self.api.get(StoryKey::ILWRATH_DECEIVED) == 0 {
            self.api
                .response(GO_KILL_THRADDASH, Handler::GodsSpeak, &[]);
        }
        self.offer_enabled(&[WORSHIP_US], Handler::GodsSpeak);
        self.offer_enabled(&[OTHER_DIVINE_ORDERS], Handler::GodsOrder);
        self.offer_combat(&[BYE_GODS]);
    }

    fn greet_gods(&mut self) {
        match self.thraddash_war_line(GLORIOUS_WORSHIP, ON_WAY) {
            Some(line) => self.api.npc(i32::from(line)),
            None => self.api.say_next(
                StoryKey::ILWRATH_GODS_SPOKEN,
                &[ILWRATH_BELIEVE, GODS_RETURN_1, GODS_RETURN_2, GODS_RETURN_3],
            ),
        }
    }

    pub(crate) fn gods_order(&mut self, r: u16) {
        match r {
            OTHER_DIVINE_ORDERS => self.api.npc(i32::from(WHAT_ORDERS)),
            SAY_WARSHIP => self.answer_once(r, OK_WARSHIP),
            SAY_DWE => self.answer_once(r, OK_DWE),
            SAY_YOUBOO => self.answer_once(r, OK_YOUBOO),
            SAY_DILLRAT => self.answer_once(r, OK_DILRAT),
            _ => {}
        }
        let orders_left = self.offer_enabled(
            &[SAY_WARSHIP, SAY_DWE, SAY_YOUBOO, SAY_DILLRAT],
            Handler::GodsOrder,
        );
        self.api.response(ENOUGH_ORDERS, Handler::GodsSpeak, &[]);
        if !orders_left {
            self.api.disable(OTHER_DIVINE_ORDERS);
        }
    }
}
