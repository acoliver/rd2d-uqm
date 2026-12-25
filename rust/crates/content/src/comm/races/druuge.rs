//! Druuge dialogue, ported from druugec.c.
pub(crate) use uqm_engine::StoryKey;
mod buying;
mod exit;
mod greeting;
mod phrases;
mod selling;
mod trade_world;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    Buy,
    Trade,
    Sell,
    ExplainSlaveTrade,
    TradeWorld,
    BombAmbush,
    Space,
}
#[derive(Default)]
pub struct Session {
    slavery_count: u16,
    attempted_salvage: bool,
    last_response: u16,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
    pub session: &'a mut Session,
}
pub mod api;
pub(crate) use api::DruugeApi;
impl<A: DruugeApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::Buy => self.buy(r),
            Handler::Trade => self.trade(r),
            Handler::Sell => self.sell(r),
            Handler::ExplainSlaveTrade => self.explain_slave_trade(r),
            Handler::TradeWorld => self.trade_world(r),
            Handler::BombAmbush => self.bomb_ambush(r),
            Handler::Space => self.space(r),
        }
    }

    fn at_trade_world(&self) -> bool {
        self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 7) != 0
    }
    fn at_bomb_planet(&self) -> bool {
        self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 6) != 0
    }
    fn has_egg_case(&self) -> bool {
        api::EGG_CASES.iter().any(|&key| self.api.get(key) != 0)
    }
    pub fn post_druuge_enc(&mut self) {
        if (((self.api.get_segue()) as i32 == 1) && !self.session.attempted_salvage)
            && !(self.api.get(StoryKey::DRUUGE_MANNER) != 0)
            && !(self.api.get(StoryKey::ATTACKED_DRUUGE) != 0)
        {
            self.api.set(StoryKey::ATTACKED_DRUUGE, 1_u8);
            self.api.set(StoryKey::DRUUGE_VISITS, 0_u8);
        }
    }
    pub fn initialize(&mut self) {
        self.session.slavery_count = 0;
        self.session.attempted_salvage = false;
        if ((i32::from(self.api.get(StoryKey::DRUUGE_MANNER)) == 0)
            && ((i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7)) != 0))
            || (i32::from((self.api.activity()) as u8) == 5)
        {
            self.api.segue(0_u32);
        } else {
            self.api.segue(1_u32);
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
