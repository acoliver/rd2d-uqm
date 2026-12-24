//! Conversations with the Utwig guarding the Precursor bomb.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn bomb_world(&mut self, r: u16) {
        let Some(first) = self.answer_bomb_guard(r) else {
            return;
        };
        let topics = self.bomb_topics();
        for topic in [topics[first], topics[first ^ 1]] {
            if topic != 0 {
                self.api.response(topic, Handler::BombWorld, &[]);
            }
        }
        if self.api.enabled(WHATS_UP_BOMB) && (self.api.get(StoryKey::BOMB_STACK1) > 1) {
            self.api.response(WHATS_UP_BOMB, Handler::BombWorld, &[]);
        }
        if self.api.get(StoryKey::ULTRON_CONDITION) != 0
            && self.api.get(StoryKey::REFUSED_ULTRON_AT_BOMB) == 0
        {
            self.api
                .response(GOT_ULTRON, Handler::ExitConversation, &[]);
        }
        let goodbye = if self.api.get(StoryKey::BOMB_INFO) != 0 {
            BYE_BOMB
        } else {
            BYE_NEUTRAL
        };
        self.api.response(goodbye, Handler::ExitConversation, &[]);
    }

    /// Answers `r` and returns the topic slot to offer first, or `None` when
    /// the guards attack.
    fn answer_bomb_guard(&mut self, r: u16) -> Option<usize> {
        let mut first = 0;
        if r == WHY_YOU_HERE {
            self.answer_and_set(WE_GUARD_BOMB, StoryKey::BOMB_STACK1, 1);
        } else if r == WHAT_ABOUT_BOMB {
            self.answer_and_set(ABOUT_BOMB, StoryKey::BOMB_STACK1, 2);
        } else if r == GIVE_US_BOMB_OR_DIE {
            self.answer_and_set(GUARDS_WARN, StoryKey::BOMB_STACK1, 3);
        } else if r == DEMAND_BOMB {
            self.api.npc(i32::from(GUARDS_FIGHT));
            self.api.segue(1);
            self.turn_hostile();
            return None;
        } else if r == MAY_WE_HAVE_BOMB {
            self.answer_and_set(NO_BOMB, StoryKey::BOMB_STACK2, 1);
            first = 1;
        } else if r == PLEASE {
            self.answer_and_set(SORRY_NO_BOMB, StoryKey::BOMB_STACK2, 2);
        } else if r == WHATS_UP_BOMB {
            if self.api.get(StoryKey::BOMB_INFO) != 0 {
                self.api.npc(i32::from(GENERAL_INFO_BOMB_2));
            } else {
                self.answer_and_set(GENERAL_INFO_BOMB_1, StoryKey::BOMB_INFO, 1);
            }
            self.api.disable(WHATS_UP_BOMB);
        }
        Some(first)
    }

    /// The player can only ask for the bomb after hearing what it is.
    fn bomb_topics(&self) -> [u16; 2] {
        let request = match self.api.get(StoryKey::BOMB_STACK2) {
            0 => MAY_WE_HAVE_BOMB,
            1 => PLEASE,
            _ => 0,
        };
        match self.api.get(StoryKey::BOMB_STACK1) {
            0 => [WHY_YOU_HERE, 0],
            1 => [WHAT_ABOUT_BOMB, 0],
            2 => [GIVE_US_BOMB_OR_DIE, request],
            3 => [DEMAND_BOMB, request],
            _ => [0, request],
        }
    }
}
