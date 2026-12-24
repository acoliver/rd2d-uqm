//! Conversations at the Ilwrath homeworld.

use super::{phrases::*, Dialogue, EncounterApi, Handler, StoryKey};

impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn ilwrath_home(&mut self, r: u16) {
        match r {
            0 => self.api.say_next(
                StoryKey::ILWRATH_HOME_VISITS,
                &[INIT_HOME_HELLO, SUBSEQUENT_HOME_HELLO],
            ),
            ENOUGH_GODS => self.api.npc(i32::from(OK_ENOUGH_GODS)),
            ENOUGH_ILWRATH => self.api.npc(i32::from(OK_ENOUGH_ILWRATH)),
            _ => {}
        }
        self.offer_enabled(&[WANT_INFO_ON_GODS], Handler::IlwrathGods);
        self.offer_enabled(&[WANT_INFO_ON_ILWRATH], Handler::IlwrathInfo);
        self.offer_combat(&[WANT_PEACE, WANT_ALLIANCE, BYE_HOMEWORLD]);
    }

    pub(crate) fn ilwrath_gods(&mut self, r: u16) {
        match r {
            WANT_INFO_ON_GODS => self.api.npc(i32::from(SO_MUCH_TO_KNOW)),
            WHEN_START_WORSHIP => self.answer_once(r, LONG_AGO),
            ANY_GOOD_GODS => self.answer_once(r, KILLED_GOOD_GODS),
            HOW_TALK_WITH_GODS => self.answer_once(r, CHANNEL_44),
            WHY_44 => self.answer_once(r, BECAUSE_44),
            _ => {}
        }
        let channel = if self.api.enabled(HOW_TALK_WITH_GODS) {
            HOW_TALK_WITH_GODS
        } else {
            WHY_44
        };
        let gods_left = self.offer_enabled(
            &[WHEN_START_WORSHIP, ANY_GOOD_GODS, channel],
            Handler::IlwrathGods,
        );
        self.api.response(ENOUGH_GODS, Handler::IlwrathHome, &[]);
        if !gods_left {
            self.api.disable(WANT_INFO_ON_GODS);
        }
    }

    pub(crate) fn ilwrath_info(&mut self, r: u16) {
        match r {
            WANT_INFO_ON_ILWRATH => self.api.npc(i32::from(WHAT_ABOUT_ILWRATH)),
            WHAT_ABOUT_PHYSIO => self.answer_once(r, ABOUT_PHYSIO),
            WHAT_ABOUT_HISTORY => self.answer_once(r, ABOUT_HISTORY),
            WHAT_ABOUT_CULTURE => self.answer_once(r, ABOUT_CULTURE),
            WHAT_ABOUT_URQUAN => self.answer_once(r, URQUAN_TOO_NICE),
            ARE_YOU_EVIL => self.answer_once(r, OF_COURSE_WERE_EVIL),
            _ => {}
        }
        self.offer_enabled(
            &[
                WHAT_ABOUT_PHYSIO,
                WHAT_ABOUT_HISTORY,
                WHAT_ABOUT_CULTURE,
                WHAT_ABOUT_URQUAN,
            ],
            Handler::IlwrathInfo,
        );
        if !self.offer_enabled(&[ARE_YOU_EVIL], Handler::IlwrathInfo) {
            self.offer_combat(&[BUT_EVIL_IS_DEFINED]);
        }
        self.api.response(ENOUGH_ILWRATH, Handler::IlwrathHome, &[]);
    }
}
