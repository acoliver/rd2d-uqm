//! How a conversation with the Druuge ends.

use super::{phrases::*, Dialogue, DruugeApi, StoryKey};

impl<A: DruugeApi> Dialogue<'_, A> {
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        if r != BYE {
            self.api.segue(1);
            self.api.npc(i32::from(FIGHT_FOR_BOMB));
            return;
        }
        self.api.segue(0);
        let goodbye = if self.at_trade_world() {
            if self.session.slavery_count != 0 {
                self.record_crew_sold();
            }
            if self.api.get(StoryKey::DRUUGE_HOME_VISITS) == 1 {
                BYE_FROM_TRADE_WORLD_1
            } else {
                BYE_FROM_TRADE_WORLD_2
            }
        } else if self.at_bomb_planet() {
            GOODBYE_FROM_BOMB_PLANET
        } else {
            GOODBYE_FROM_SPACE
        };
        self.api.npc(i32::from(goodbye));
    }

    /// Crew cost more to hire once word spreads: 7 more after 100 have been
    /// sold, and 22 more after 250.
    fn record_crew_sold(&mut self) {
        let sold_before = u16::from_le_bytes([
            self.api.get(StoryKey::CREW_SOLD_TO_DRUUGE0),
            self.api.get(StoryKey::CREW_SOLD_TO_DRUUGE1),
        ]);
        let sold = self.session.slavery_count.wrapping_add(sold_before);
        self.session.slavery_count = sold;
        let increase = if sold > 250 && sold_before <= 250 {
            if sold_before > 100 {
                22 - 7
            } else {
                22
            }
        } else if sold > 100 && sold_before <= 100 {
            7
        } else {
            0
        };
        if increase != 0 {
            let cost = self.api.crew_cost().wrapping_add(increase);
            self.api.set_crew_cost(cost);
        }
        let [low, high] = sold.to_le_bytes();
        self.api.set(StoryKey::CREW_SOLD_TO_DRUUGE0, low);
        self.api.set(StoryKey::CREW_SOLD_TO_DRUUGE1, high);
    }
}
