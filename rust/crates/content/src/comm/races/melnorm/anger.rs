//! Conversations with Melnorme the player has offended.

use super::{phrases::*, Dialogue, Handler, MelnormApi, StoryKey};

impl<A: MelnormApi> Dialogue<'_, A> {
    pub(crate) fn do_bluster(&mut self, r: u16) {
        if r == TRADE_IS_FOR_THE_WEAK {
            self.api.fade_palette(2, 420);
            self.api.set(StoryKey::MELNORME_YACK_STACK2, 4_u8);
            self.api.npc(i32::from(WERE_NOT_AFRAID));
        } else if r == WHY_BLUE_LIGHT {
            self.api.set(StoryKey::WHY_MELNORME_BLUE, 1_u8);
            self.api.npc(i32::from(BLUE_IS_MAD));
        } else if r == WE_STRONG_1 {
            self.session.local_stack0 = 1;
            self.api.npc(i32::from(YOU_NOT_STRONG_1));
        } else if r == WE_STRONG_2 {
            self.session.local_stack0 = 2;
            self.api.npc(i32::from(YOU_NOT_STRONG_2));
        } else if r == WE_STRONG_3 {
            self.session.local_stack0 = 3;
            self.api.npc(i32::from(YOU_NOT_STRONG_3));
        } else if r == JUST_TESTING {
            self.session.local_stack1 = 1;
            self.api.npc(i32::from(REALLY_TESTING));
        }
        if !(self.api.get(StoryKey::WHY_MELNORME_BLUE) != 0) {
            self.api.response(WHY_BLUE_LIGHT, Handler::DoBluster, &[]);
        }
        match self.session.local_stack0 {
            0 => {
                self.api.response(WE_STRONG_1, Handler::DoBluster, &[]);
            }
            1 => {
                self.api.response(WE_STRONG_2, Handler::DoBluster, &[]);
            }
            2 => {
                self.api.response(WE_STRONG_3, Handler::DoBluster, &[]);
            }
            _ => {}
        }
        match self.session.local_stack1 {
            0 => {
                self.api.response(JUST_TESTING, Handler::DoBluster, &[]);
            }
            1 => {
                self.api
                    .response(YES_REALLY_TESTING, Handler::DoFirstMeeting, &[]);
            }
            _ => {}
        }
        self.api.response(YOURE_ON, Handler::ExitConversation, &[]);
    }
    pub(crate) fn do_melnorme_miffed(&mut self, r: u16) {
        if r == 0 {
            let mut miffed_count: u8;
            miffed_count = self.api.get(StoryKey::MELNORME_MIFFED_COUNT);
            let res = {
                let old = miffed_count;
                miffed_count += 1;
                old
            };
            match res {
                0 => {
                    self.api.npc(i32::from(HELLO_SLIGHTLY_ANGRY_1));
                }
                1 => {
                    self.api.npc(i32::from(HELLO_SLIGHTLY_ANGRY_2));
                }
                _ => {
                    miffed_count -= 1;
                    self.api.npc(i32::from(HELLO_SLIGHTLY_ANGRY_3));
                }
            }
            self.api.set(StoryKey::MELNORME_MIFFED_COUNT, miffed_count);
            self.api.fade_palette(2, 420);
        } else if r == EXPLORE_RELATIONSHIP {
            self.api.set(StoryKey::MELNORME_YACK_STACK3, 1_u8);
            self.api.npc(i32::from(EXAMPLE_OF_RELATIONSHIP));
        } else if r == EXCUSE_1 {
            self.api.set(StoryKey::MELNORME_YACK_STACK3, 2_u8);
            self.api.npc(i32::from(NO_EXCUSE_1));
        } else if r == EXCUSE_2 {
            self.api.set(StoryKey::MELNORME_YACK_STACK3, 3_u8);
            self.api.npc(i32::from(NO_EXCUSE_2));
        } else if r == EXCUSE_3 {
            self.api.set(StoryKey::MELNORME_YACK_STACK3, 4_u8);
            self.api.npc(i32::from(NO_EXCUSE_3));
        }
        match self.api.get(StoryKey::MELNORME_YACK_STACK3) {
            0 => {
                self.api
                    .response(EXPLORE_RELATIONSHIP, Handler::DoMelnormeMiffed, &[]);
            }
            1 => {
                self.api.response(EXCUSE_1, Handler::DoMelnormeMiffed, &[]);
            }
            2 => {
                self.api.response(EXCUSE_2, Handler::DoMelnormeMiffed, &[]);
            }
            3 => {
                self.api.response(EXCUSE_3, Handler::DoMelnormeMiffed, &[]);
            }
            _ => {}
        }
        self.api
            .response(WE_APOLOGIZE, Handler::DoFirstMeeting, &[]);
        self.api
            .response(SO_WE_CAN_ATTACK, Handler::ExitConversation, &[]);
        self.api
            .response(BYE_MELNORME_SLIGHTLY_ANGRY, Handler::ExitConversation, &[]);
    }
    pub(crate) fn do_melnorme_pissed(&mut self, r: u16) {
        if r == 0 {
            let mut pissed_count: u8;
            pissed_count = self.api.get(StoryKey::MELNORME_PISSED_COUNT);
            let res = {
                let old = pissed_count;
                pissed_count += 1;
                old
            };
            match res {
                0 => {
                    self.api.npc(i32::from(HELLO_PISSED_OFF_1));
                }
                1 => {
                    self.api.npc(i32::from(HELLO_PISSED_OFF_2));
                }
                _ => {
                    pissed_count -= 1;
                    self.api.npc(i32::from(HELLO_PISSED_OFF_3));
                }
            }
            self.api.set(StoryKey::MELNORME_PISSED_COUNT, pissed_count);
            self.api.fade_palette(2, 420);
        } else if r == BEG_FORGIVENESS {
            self.api.set(StoryKey::MELNORME_YACK_STACK4, 1_u8);
            self.api.npc(i32::from(LOTS_TO_MAKE_UP_FOR));
        } else if r == YOU_ARE_SO_RIGHT {
            self.api.set(StoryKey::MELNORME_YACK_STACK4, 2_u8);
            self.api.npc(i32::from(ONE_LAST_CHANCE));
        }
        match self.api.get(StoryKey::MELNORME_YACK_STACK4) {
            0 => {
                self.api
                    .response(BEG_FORGIVENESS, Handler::DoMelnormePissed, &[]);
            }
            1 => {
                self.api
                    .response(YOU_ARE_SO_RIGHT, Handler::DoMelnormePissed, &[]);
            }
            2 => {
                self.api
                    .response(OK_STRIP_ME, Handler::ExitConversation, &[]);
            }
            _ => {}
        }
        self.api
            .response(FIGHT_SOME_MORE, Handler::ExitConversation, &[]);
        self.api
            .response(BYE_MELNORME_PISSED_OFF, Handler::ExitConversation, &[]);
    }
    pub(crate) fn do_melnorme_hate(&mut self, r: u16) {
        let mut hate_count: u8;
        let _ = r;
        hate_count = self.api.get(StoryKey::MELNORME_HATE_COUNT);
        let res = {
            let old = hate_count;
            hate_count += 1;
            old
        };
        match res {
            0 => {
                self.api.npc(i32::from(HELLO_HATE_YOU_1));
            }
            1 => {
                self.api.npc(i32::from(HELLO_HATE_YOU_2));
            }
            _ => {
                hate_count -= 1;
                self.api.npc(i32::from(HELLO_HATE_YOU_3));
            }
        }
        self.api.set(StoryKey::MELNORME_HATE_COUNT, hate_count);
        self.api.fade_palette(2, 420);
        self.api.response(
            WELL_IF_THATS_THE_WAY_YOU_FEEL,
            Handler::ExitConversation,
            &[],
        );
        self.api
            .response(YOU_HATE_US_SO_WE_GO_AWAY, Handler::ExitConversation, &[]);
    }
}
