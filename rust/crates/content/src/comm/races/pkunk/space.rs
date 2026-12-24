//! Conversations with Pkunk ships met in space.

use super::{phrases::*, Dialogue, Handler, PkunkApi, StoryKey};

impl<A: PkunkApi> Dialogue<'_, A> {
    pub(crate) fn pkunk_friendly_space(&mut self, r: u16) {
        if r == WHATS_UP_SPACE {
            if self.ships_ready() {
                self.api.npc(i32::from(SHIPS_AT_HOME));
            } else {
                self.api.say_next(
                    StoryKey::PKUNK_INFO,
                    &[
                        GENERAL_INFO_SPACE_1,
                        GENERAL_INFO_SPACE_2,
                        GENERAL_INFO_SPACE_3,
                        GENERAL_INFO_SPACE_4,
                        GENERAL_INFO_SPACE_5,
                        GENERAL_INFO_SPACE_6,
                        GENERAL_INFO_SPACE_7,
                        GENERAL_INFO_SPACE_8,
                    ],
                );
            }
            self.api.disable(WHATS_UP_SPACE);
        } else if r == HOW_GOES_WAR {
            self.tell_war_news();
            self.api.disable(HOW_GOES_WAR);
        } else if r == TELL_MY_FORTUNE {
            self.api.say_next(
                StoryKey::PKUNK_FORTUNE,
                &[
                    FORTUNE_IS_1,
                    FORTUNE_IS_2,
                    FORTUNE_IS_3,
                    FORTUNE_IS_4,
                    FORTUNE_IS_5,
                    FORTUNE_IS_6,
                    FORTUNE_IS_7,
                    FORTUNE_IS_8,
                ],
            );
            self.api.disable(TELL_MY_FORTUNE);
        }
        if self.api.enabled(WHATS_UP_SPACE) {
            self.api
                .response(WHATS_UP_SPACE, Handler::PkunkFriendlySpace, &[]);
        }
        if !(self.api.get(StoryKey::PKUNK_DONE_WAR) != 0) && self.api.enabled(HOW_GOES_WAR) {
            self.api
                .response(HOW_GOES_WAR, Handler::PkunkFriendlySpace, &[]);
        }
        if self.api.enabled(TELL_MY_FORTUNE) {
            self.api
                .response(TELL_MY_FORTUNE, Handler::PkunkFriendlySpace, &[]);
        }
        self.api
            .response(FRIENDLY_BYE_SPACE, Handler::ExitConversation, &[]);
    }
    fn tell_war_news(&mut self) {
        let visits = self.api.get(StoryKey::PKUNK_WAR);
        let next = self
            .api
            .say_numbered(visits, &[WAR_GOES_1, WAR_GOES_2, WAR_GOES_3, WAR_GOES_4]);
        if visits == 0 {
            self.api.set(StoryKey::KNOW_URQUAN_STORY, 1_u8);
            self.api.set(StoryKey::KNOW_KOHR_AH_STORY, 1_u8);
        } else if visits == 3 {
            self.api.set(StoryKey::PKUNK_DONE_WAR, 1_u8);
        }
        self.api.set(StoryKey::PKUNK_WAR, next);
    }
    pub(crate) fn pkunk_neutral_space(&mut self, r: u16) {
        if r == FORM_ALLIANCE {
            self.api.npc(i32::from(GO_TO_HOMEWORLD));
            self.api.disable(FORM_ALLIANCE);
        } else if r == CAN_YOU_HELP {
            self.api.npc(i32::from(GO_TO_HOMEWORLD_AGAIN));
            self.api.disable(CAN_YOU_HELP);
        } else if r == HOSTILE_GREETING {
            self.api.npc(i32::from(DONT_BE_HOSTILE));
            self.api.disable(HOSTILE_GREETING);
        } else if r == WHATS_UP_NEUTRAL {
            self.api.say_next(
                StoryKey::PKUNK_INFO,
                &[
                    GENERAL_INFO_SPACE_1,
                    GENERAL_INFO_SPACE_2,
                    GENERAL_INFO_SPACE_6,
                    GENERAL_INFO_SPACE_7,
                ],
            );
            self.api.disable(WHATS_UP_NEUTRAL);
        }
        if self.api.enabled(FORM_ALLIANCE) {
            self.api
                .response(FORM_ALLIANCE, Handler::PkunkNeutralSpace, &[]);
        } else if self.api.enabled(CAN_YOU_HELP) {
            self.api
                .response(CAN_YOU_HELP, Handler::PkunkNeutralSpace, &[]);
        }
        if self.api.enabled(HOSTILE_GREETING) {
            self.api
                .response(HOSTILE_GREETING, Handler::PkunkNeutralSpace, &[]);
        } else {
            self.api.response(OBEY, Handler::ExitConversation, &[]);
        }
        if self.api.enabled(WHATS_UP_NEUTRAL) {
            self.api
                .response(WHATS_UP_NEUTRAL, Handler::PkunkNeutralSpace, &[]);
        }
        self.api
            .response(NEUTRAL_BYE_SPACE, Handler::ExitConversation, &[]);
    }
    pub(crate) fn pkunk_migrate(&mut self, _r: u16) {
        let reason_mask: u8 = self.api.get(StoryKey::PKUNK_REASONS);
        if !((i32::from(reason_mask) & (1 << 0)) != 0) {
            self.api
                .response(GOOD_REASON_1, Handler::ExitConversation, &[]);
        }
        if !((i32::from(reason_mask) & (1 << 2)) != 0) {
            self.api
                .response(BAD_REASON_1, Handler::ExitConversation, &[]);
        }
        if !((i32::from(reason_mask) & (1 << 1)) != 0) {
            self.api
                .response(GOOD_REASON_2, Handler::ExitConversation, &[]);
        }
        if !((i32::from(reason_mask) & (1 << 3)) != 0) {
            self.api
                .response(BAD_REASON_2, Handler::ExitConversation, &[]);
        }
        self.api
            .response(SUIT_YOURSELF, Handler::ExitConversation, &[]);
    }
}
