//! Conversations at the Druuge trade world, at the bomb planet and in space.

use super::{phrases::*, Dialogue, DruugeApi, Handler, StoryKey};

impl<A: DruugeApi> Dialogue<'_, A> {
    pub(crate) fn trade(&mut self, r: u16) {
        if !(r == WHATS_THE_SPHERE_AGAIN) {
            self.api.npc(i32::from(TRADE_FOR_SPHERE));
            self.session.last_response = r;
        } else {
            self.api.npc(i32::from(SPHERE_IS));
            self.api.disable(WHATS_THE_SPHERE_AGAIN);
        }
        self.api.response(NO_WAY, Handler::Sell, &[]);
        self.api.response(WAY, Handler::Sell, &[]);
        if self.api.enabled(WHATS_THE_SPHERE_AGAIN) {
            self.api
                .response(WHATS_THE_SPHERE_AGAIN, Handler::Trade, &[]);
        }
    }

    pub(crate) fn explain_slave_trade(&mut self, r: u16) {
        if r == WANT_TO_BUY {
            self.api.npc(i32::from(WE_SELL_FOR_CREW));
        } else if r == ISNT_THIS_SLAVE_TRADING {
            self.api.npc(i32::from(NO_SLAVE_TRADE));
            self.api.set(StoryKey::KNOW_DRUUGE_SLAVERS, 1_u8);
        } else if r == WHAT_DO_WITH_CREW {
            self.api.npc(i32::from(HAVE_FUN));
            self.api.set(StoryKey::KNOW_DRUUGE_SLAVERS, 2_u8);
        }
        match self.api.get(StoryKey::KNOW_DRUUGE_SLAVERS) {
            0 => {
                self.api
                    .response(ISNT_THIS_SLAVE_TRADING, Handler::ExplainSlaveTrade, &[]);
            }
            1 => {
                self.api
                    .response(WHAT_DO_WITH_CREW, Handler::ExplainSlaveTrade, &[]);
            }
            _ => {}
        }
        self.api
            .response(I_WILL_NEVER_TRADE_CREW, Handler::TradeWorld, &[]);
        self.api.response(IM_READY_TO_BUY, Handler::Buy, &[]);
    }

    pub(crate) fn trade_world(&mut self, r: u16) {
        match r {
            WHATS_UP_AT_TRADE_WORLD => self.tell_trade_world_news(),
            DONE_SELLING => self.api.npc(i32::from(OK_DONE_SELLING)),
            DONE_BUYING => self.api.npc(i32::from(OK_DONE_BUYING)),
            I_WILL_NEVER_TRADE_CREW => self.api.npc(i32::from(YOUR_LOSS)),
            _ => {}
        }
        if self.api.enabled(WHATS_UP_AT_TRADE_WORLD) {
            self.api
                .response(WHATS_UP_AT_TRADE_WORLD, Handler::TradeWorld, &[]);
        }
        self.api.response(WANT_TO_SELL, Handler::Sell, &[]);
        let buy = if self.api.get(StoryKey::KNOW_DRUUGE_SLAVERS) == 3 {
            Handler::Buy
        } else {
            Handler::ExplainSlaveTrade
        };
        self.api.response(WANT_TO_BUY, buy, &[]);
        self.api.response(BYE, Handler::ExitConversation, &[]);
    }

    fn tell_trade_world_news(&mut self) {
        let visits = self.api.get(StoryKey::DRUUGE_HOME_INFO);
        let next = self.api.say_numbered(
            visits,
            &[
                GEN_INFO_AT_TRADE_WORLD_1,
                GEN_INFO_AT_TRADE_WORLD_2,
                GEN_INFO_AT_TRADE_WORLD_3,
                GEN_INFO_AT_TRADE_WORLD_4,
            ],
        );
        if visits == 2 && self.api.get(StoryKey::KNOW_ABOUT_SHATTERED) < 2 {
            self.api.set(StoryKey::KNOW_ABOUT_SHATTERED, 2);
        }
        self.api.set(StoryKey::DRUUGE_HOME_INFO, next);
        self.api.disable(WHATS_UP_AT_TRADE_WORLD);
    }

    pub(crate) fn bomb_ambush(&mut self, r: u16) {
        if r == WHATS_UP_AT_BOMB_PLANET {
            self.api.npc(i32::from(GEN_INFO_AT_BOMB_PLANET));
            self.api.set(StoryKey::BOMB_VISITS, 2_u8);
        } else if r == WE_GET_BOMB {
            self.api.npc(i32::from(NOT_GET_BOMB));
            self.api.set(StoryKey::BOMB_VISITS, 3_u8);
        }
        match self.api.get(StoryKey::BOMB_VISITS) {
            1 => {
                self.api
                    .response(WHATS_UP_AT_BOMB_PLANET, Handler::BombAmbush, &[]);
            }
            2 => {
                self.api.response(WE_GET_BOMB, Handler::BombAmbush, &[]);
            }
            _ => {
                self.api
                    .response(THEN_WE_TAKE_BOMB, Handler::ExitConversation, &[]);
            }
        }
        self.api.response(BYE, Handler::ExitConversation, &[]);
    }

    pub(crate) fn space(&mut self, r: u16) {
        if r == WHATS_UP_IN_SPACE {
            self.api.say_next(
                StoryKey::DRUUGE_SPACE_INFO,
                &[
                    GENERAL_INFO_IN_SPACE_1,
                    GENERAL_INFO_IN_SPACE_2,
                    GENERAL_INFO_IN_SPACE_3,
                    GENERAL_INFO_IN_SPACE_4,
                ],
            );
            self.api.disable(WHATS_UP_IN_SPACE);
        }
        if self.api.enabled(WHATS_UP_IN_SPACE) {
            self.api.response(WHATS_UP_IN_SPACE, Handler::Space, &[]);
        }
        self.api.response(BYE, Handler::ExitConversation, &[]);
    }
}
