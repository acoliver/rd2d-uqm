//! Responses to the Dnyarri's compulsion topics.

use super::{phrases::*, Dialogue, Handler, StoryKey, TalkpetApi};
use crate::comm::races::script::{Name, TextFragment};

impl<A: TalkpetApi> Dialogue<'_, A> {
    pub(crate) fn compel_player(&mut self, r: i32) {
        let mut last_stack = 0;
        let mut topics = [0; 3];
        if r == WHAT_ARE_YOU {
            self.api.npc(JUST_TALKING_PET);
            self.api.disable(WHAT_ARE_YOU as u16);
        } else if r == WHAT_DO_TO_UMGAH {
            self.api.npc(DID_NOTHING);
            self.api.disable(WHAT_DO_TO_UMGAH as u16);
            last_stack = 1;
        } else if r == WE_ARE_VINDICATOR0 {
            self.api.npc(GOOD_FOR_YOU);
            self.api.disable(WE_ARE_VINDICATOR0 as u16);
            last_stack = 2;
        } else if r != 0 {
            self.answer_compulsion(r);
            return;
        }

        topics[0] = if self.api.enabled(WHAT_ARE_YOU as u16) {
            WHAT_ARE_YOU
        } else {
            TALKING_PETS_DUMB
        };
        if self.api.get(StoryKey::KNOW_UMGAH_ZOMBIES) != 0 {
            topics[1] = if self.api.enabled(WHAT_DO_TO_UMGAH as u16) {
                WHAT_DO_TO_UMGAH
            } else {
                UMGAH_ZOMBIES
            };
        }
        topics[2] = if self.api.enabled(WE_ARE_VINDICATOR0 as u16) {
            WE_ARE_VINDICATOR0
        } else {
            MUST_EXPLAIN_PRESENCE
        };
        if topics[last_stack] != 0 {
            self.offer_compulsion(topics[last_stack]);
        }
        for (index, topic) in topics.into_iter().enumerate() {
            if index != last_stack && topic != 0 {
                self.offer_compulsion(topic);
            }
        }
        self.api
            .response(BYE_AT_UMGAH as u16, Handler::CompelPlayer, &[]);
    }

    fn answer_compulsion(&mut self, r: i32) {
        if r == BYE_AT_UMGAH {
            self.api.npc(GOODBYE_AT_UMGAH);
        } else if r == MUST_EXPLAIN_PRESENCE {
            self.api.npc(EXPLAIN_NOTHING_MONKEY_BOY);
        } else if r == UMGAH_ZOMBIES {
            self.api.npc(WORKS_LIKE_THIS);
        } else if r == TALKING_PETS_DUMB {
            self.api.npc(OH_NO_YOU_DONT);
        }
        self.api.set(StoryKey::KNOW_UMGAH_ZOMBIES, 1);
        if self.api.get(StoryKey::TAALO_PROTECTOR_ON_SHIP) == 0 {
            self.api.set(StoryKey::PLAYER_HYPNOTIZED, 1);
        } else {
            self.api.npc(CANT_COMPEL);
            self.api.segue(1);
        }
    }

    fn offer_compulsion(&mut self, topic: i32) {
        if topic == WE_ARE_VINDICATOR0 {
            self.api.response(
                topic as u16,
                Handler::CompelPlayer,
                &[
                    TextFragment::phrase(WE_ARE_VINDICATOR0 as u16),
                    TextFragment::Name(Name::Ship),
                    TextFragment::phrase(WE_ARE_VINDICATOR1 as u16),
                ],
            );
        } else {
            self.api.response(topic as u16, Handler::CompelPlayer, &[]);
        }
    }
}
