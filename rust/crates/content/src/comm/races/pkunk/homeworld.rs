//! Conversations at the Pkunk homeworld.

use super::{phrases::*, Dialogue, Handler, Name, PkunkApi, StoryKey, TextFragment};

impl<A: PkunkApi> Dialogue<'_, A> {
    pub(crate) fn discuss_conquer(&mut self, r: u16) {
        if r == WE_CONQUER {
            self.api.npc(i32::from(WHY_CONQUER));
            self.api.disable(WE_CONQUER);
        } else if r == CONQUER_BECAUSE_1 {
            self.api.npc(i32::from(NOT_CONQUER_1));
            self.api.disable(CONQUER_BECAUSE_1);
        } else if r == CONQUER_BECAUSE_2 {
            self.api.npc(i32::from(NOT_CONQUER_2));
            self.api.disable(CONQUER_BECAUSE_2);
        }
        if self.api.enabled(CONQUER_BECAUSE_1) {
            self.api
                .response(CONQUER_BECAUSE_1, Handler::DiscussConquer, &[]);
        }
        if self.api.enabled(CONQUER_BECAUSE_2) {
            self.api
                .response(CONQUER_BECAUSE_2, Handler::DiscussConquer, &[]);
        }
        self.api
            .response(MUST_CONQUER, Handler::ExitConversation, &[]);
        self.api.response(NO_CONQUEST, Handler::PkunkHome, &[]);
    }
    pub(crate) fn offer_alliance(&mut self, r: u16) {
        if r == WE_ARE_VINDICATOR0 {
            self.api.npc(i32::from(WHY_YOU_HERE));
        } else if r == EXPLORING_UNIVERSE {
            self.api.npc(i32::from(SENSE_DEEPER_CONFLICT));
            self.api.disable(EXPLORING_UNIVERSE);
        } else if r == FUN_CRUISE {
            self.api.npc(i32::from(REPRESS));
            self.api.disable(FUN_CRUISE);
        }
        self.api
            .response(WE_HERE_TO_HELP, Handler::ExitConversation, &[]);
        self.api
            .response(WE_NEED_HELP, Handler::ExitConversation, &[]);
        if self.api.enabled(EXPLORING_UNIVERSE) {
            self.api
                .response(EXPLORING_UNIVERSE, Handler::OfferAlliance, &[]);
        }
        if self.api.enabled(FUN_CRUISE) {
            self.api.response(FUN_CRUISE, Handler::OfferAlliance, &[]);
        }
    }
    pub(crate) fn about_pkunk(&mut self, r: u16) {
        let mut info_left: u8;
        info_left = u8::from(false);
        if r == WHAT_ABOUT_YOU {
            self.api.npc(i32::from(ABOUT_US));
        } else if r == WHAT_ABOUT_HISTORY {
            self.api.npc(i32::from(ABOUT_HISTORY));
            self.api.disable(WHAT_ABOUT_HISTORY);
        } else if r == WHAT_ABOUT_YEHAT {
            self.api.npc(i32::from(ABOUT_YEHAT));
            self.api.disable(WHAT_ABOUT_YEHAT);
        } else if r == WHAT_ABOUT_CULTURE {
            self.api.npc(i32::from(ABOUT_CULTURE));
            self.api.disable(WHAT_ABOUT_CULTURE);
        } else if r == ELABORATE_CULTURE {
            self.api.npc(i32::from(OK_ELABORATE_CULTURE));
            self.api.disable(ELABORATE_CULTURE);
        } else if r == WHAT_ABOUT_FUTURE {
            self.api.npc(i32::from(ABOUT_FUTURE));
            self.api.disable(WHAT_ABOUT_FUTURE);
        }
        if self.api.enabled(WHAT_ABOUT_HISTORY) {
            self.api
                .response(WHAT_ABOUT_HISTORY, Handler::AboutPkunk, &[]);
            info_left = u8::from(true);
        } else if self.api.enabled(WHAT_ABOUT_YEHAT) {
            self.api
                .response(WHAT_ABOUT_YEHAT, Handler::AboutPkunk, &[]);
            info_left = u8::from(true);
        }
        if self.api.enabled(WHAT_ABOUT_CULTURE) {
            self.api
                .response(WHAT_ABOUT_CULTURE, Handler::AboutPkunk, &[]);
            info_left = u8::from(true);
        } else if self.api.enabled(ELABORATE_CULTURE) {
            self.api
                .response(ELABORATE_CULTURE, Handler::AboutPkunk, &[]);
            info_left = u8::from(true);
        }
        if self.api.enabled(WHAT_ABOUT_FUTURE) {
            self.api
                .response(WHAT_ABOUT_FUTURE, Handler::AboutPkunk, &[]);
            info_left = u8::from(true);
        }
        self.api.response(ENOUGH_ABOUT_YOU, Handler::PkunkHome, &[]);
        if !(info_left != 0) {
            self.api.disable(WHAT_ABOUT_YOU);
        }
    }
    pub(crate) fn about_ilwrath(&mut self, r: u16) {
        let mut info_left: u8;
        info_left = u8::from(false);
        if r == WHAT_ABOUT_ILWRATH {
            self.api.npc(i32::from(ABOUT_ILWRATH));
        } else if r == WHY_ILWRATH_FIGHT {
            self.api.npc(i32::from(ILWRATH_FIGHT_BECAUSE));
            self.api.disable(WHY_ILWRATH_FIGHT);
        } else if r == WHEN_FIGHT_START {
            self.api.npc(i32::from(FIGHT_START_WHEN));
            self.api.disable(WHEN_FIGHT_START);
        } else if r == HOW_GOES_FIGHT {
            self.api.npc(i32::from(FIGHT_GOES));
            self.api.disable(HOW_GOES_FIGHT);
        } else if r == HOW_STOP_FIGHT {
            self.api.npc(i32::from(STOP_FIGHT_LIKE_SO));
            self.api.disable(HOW_STOP_FIGHT);
        }
        if self.api.enabled(WHY_ILWRATH_FIGHT) {
            self.api
                .response(WHY_ILWRATH_FIGHT, Handler::AboutIlwrath, &[]);
            info_left = u8::from(true);
        }
        if self.api.enabled(WHEN_FIGHT_START) {
            self.api
                .response(WHEN_FIGHT_START, Handler::AboutIlwrath, &[]);
            info_left = u8::from(true);
        }
        if self.api.enabled(HOW_GOES_FIGHT) {
            self.api
                .response(HOW_GOES_FIGHT, Handler::AboutIlwrath, &[]);
            info_left = u8::from(true);
        }
        if self.api.enabled(HOW_STOP_FIGHT) {
            self.api
                .response(HOW_STOP_FIGHT, Handler::AboutIlwrath, &[]);
            info_left = u8::from(true);
        }
        self.api.response(ENOUGH_ILWRATH, Handler::PkunkHome, &[]);
        if !(info_left != 0) {
            self.api.disable(WHAT_ABOUT_ILWRATH);
        }
    }
    pub(crate) fn pkunk_home(&mut self, r: u16) {
        let fragments: Vec<TextFragment>;
        if r == NO_CONQUEST {
            self.api.npc(i32::from(GOOD_IDEA));
        } else if r == ENOUGH_ILWRATH {
            self.api.npc(i32::from(OK_ENOUGH_ILWRATH));
        } else if r == ENOUGH_ABOUT_YOU {
            self.api.npc(i32::from(OK_ENOUGH_ABOUT_US));
        } else if ((r == WHERE_FLEET_1) || (r == WHERE_FLEET_2)) || (r == WHERE_FLEET_3) {
            self.tell_fleet_plans();
        } else if ((r == AM_WORRIED_1) || (r == AM_WORRIED_2)) || (r == AM_WORRIED_3) {
            self.api.say_next(
                StoryKey::PKUNK_WORRY,
                &[DONT_WORRY_1, DONT_WORRY_2, DONT_WORRY_3],
            );
            self.api.disable(AM_WORRIED_1);
        } else if r == TRY_TO_BE_NICER {
            self.api.npc(i32::from(CANT_ASK_FOR_MORE));
            if !(self.api.get(StoryKey::CLEAR_SPINDLE) != 0) {
                self.api.npc(i32::from(GIVE_SPINDLE));
                self.api.set(StoryKey::CLEAR_SPINDLE, 1_u8);
                self.api.set(StoryKey::CLEAR_SPINDLE_ON_SHIP, 1_u8);
            }
            self.api.npc(i32::from(CAN_BE_FRIENDS));
            self.api.set(StoryKey::PKUNK_MANNER, 3_u8);
            self.api.set(StoryKey::PKUNK_VISITS, 0_u8);
            self.api.set(StoryKey::PKUNK_HOME_VISITS, 0_u8);
        } else if r == WHAT_ABOUT_ILWRATH {
            self.api.npc(i32::from(ABOUT_ILWRATH));
            self.api.disable(WHAT_ABOUT_ILWRATH);
        }
        if self.api.enabled(WE_CONQUER) && (i32::from(self.api.get(StoryKey::PKUNK_MANNER)) == 0) {
            self.api.response(WE_CONQUER, Handler::DiscussConquer, &[]);
        }
        if self.api.get(StoryKey::PKUNK_ON_THE_MOVE) != 0 {
            self.offer_fleet_questions();
        }
        if !(self.api.get(StoryKey::PKUNK_SHIP_MONTH) != 0) {
            fragments = vec![
                TextFragment::phrase(WE_ARE_VINDICATOR0),
                TextFragment::Name(Name::Commander),
                TextFragment::phrase(WE_ARE_VINDICATOR1),
                TextFragment::Name(Name::Ship),
                TextFragment::phrase(WE_ARE_VINDICATOR2),
            ];
            self.api
                .response(WE_ARE_VINDICATOR0, Handler::OfferAlliance, &fragments);
        }
        if self.api.enabled(WHAT_ABOUT_YOU) {
            self.api.response(WHAT_ABOUT_YOU, Handler::AboutPkunk, &[]);
        }
        if self.api.enabled(WHAT_ABOUT_ILWRATH) {
            if !(self.api.get(StoryKey::ILWRATH_DECEIVED) != 0) {
                self.api
                    .response(WHAT_ABOUT_ILWRATH, Handler::AboutIlwrath, &[]);
            } else {
                self.api
                    .response(WHAT_ABOUT_ILWRATH, Handler::PkunkHome, &[]);
            }
        }
        self.api
            .response(BYE_FRIENDLY, Handler::ExitConversation, &[]);
    }
    fn tell_fleet_plans(&mut self) {
        self.api.set(StoryKey::PKUNK_SWITCH, 1_u8);
        if !((i32::from(self.api.get(StoryKey::PKUNK_MISSION)) & 1) != 0) {
            self.api.say_next(
                StoryKey::PKUNK_RETURN,
                &[RETURNING_FROM_YEHAT_1, RETURNING_FROM_YEHAT_2],
            );
        } else {
            self.api.say_next(
                StoryKey::PKUNK_MIGRATE,
                &[
                    MIGRATING_HOMEWORLD_1,
                    MIGRATING_HOMEWORLD_2,
                    MIGRATING_HOMEWORLD_3,
                ],
            );
        }
        let fleet_visits = (i32::from(self.api.get(StoryKey::PKUNK_FLEET)) + 1) as u8;
        self.api.set(StoryKey::PKUNK_FLEET, fleet_visits);
        self.api.disable(WHERE_FLEET_1);
    }
    fn offer_fleet_questions(&mut self) {
        if self.api.enabled(WHERE_FLEET_1) && !(self.api.get(StoryKey::PKUNK_SWITCH) != 0) {
            match self.api.get(StoryKey::PKUNK_FLEET) {
                0 => {
                    self.api.response(WHERE_FLEET_1, Handler::PkunkHome, &[]);
                }
                1 => {
                    self.api.response(WHERE_FLEET_2, Handler::PkunkHome, &[]);
                }
                2 => {
                    self.api.response(WHERE_FLEET_3, Handler::PkunkHome, &[]);
                }
                _ => {}
            }
        } else if (!self.api.enabled(WHERE_FLEET_1) && self.api.enabled(AM_WORRIED_1))
            && ((i32::from(self.api.get(StoryKey::PKUNK_MISSION)) & 1) != 0)
        {
            match self.api.get(StoryKey::PKUNK_WORRY) {
                0 => {
                    self.api.response(AM_WORRIED_1, Handler::PkunkHome, &[]);
                }
                1 => {
                    self.api.response(AM_WORRIED_2, Handler::PkunkHome, &[]);
                }
                2 => {
                    self.api.response(AM_WORRIED_3, Handler::PkunkHome, &[]);
                }
                _ => {}
            }
        }
    }
}
