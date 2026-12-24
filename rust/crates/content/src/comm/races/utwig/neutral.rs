//! Conversations with the Utwig before they have the Ultron.

use super::{phrases::*, AllianceApi, Dialogue, Handler, Name, StoryKey, TextFragment, SUPOX_SHIP};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn neutral_utwig(&mut self, r: u16) {
        let Some(first) = self.answer_neutral(r) else {
            return;
        };
        let (topics, introduction) = self.neutral_topics();
        self.offer_neutral(topics[first], &introduction);
        for (slot, &topic) in topics.iter().enumerate() {
            if slot != first {
                self.offer_neutral(topic, &introduction);
            }
        }
        if self.api.get(StoryKey::ULTRON_CONDITION) != 0 {
            self.api
                .response(GOT_ULTRON, Handler::ExitConversation, &[]);
        }
        self.api
            .response(BYE_NEUTRAL, Handler::ExitConversation, &[]);
    }

    /// Answers `r` and returns the topic slot to offer first, or `None` when
    /// the answer ends the conversation.
    fn answer_neutral(&mut self, r: u16) -> Option<usize> {
        let mut first = 0;
        if r == WE_ARE_VINDICATOR0 {
            self.answer_and_set(WOULD_BE_HAPPY_BUT, StoryKey::UTWIG_STACK1, 1);
        } else if r == WHY_SAD {
            self.answer_and_set(ULTRON_BROKE, StoryKey::UTWIG_STACK1, 2);
        } else if r == WHAT_ULTRON {
            self.answer_and_set(GLORIOUS_ULTRON, StoryKey::UTWIG_STACK1, 3);
        } else if r == DONT_BE_BABIES {
            self.api.npc(i32::from(MOCK_OUR_PAIN));
            self.api.segue(1);
            self.api.set(StoryKey::UTWIG_STACK1, 4_u8);
            self.turn_hostile();
            return None;
        } else if r == REAL_SORRY_ABOUT_ULTRON {
            self.answer_and_set(APPRECIATE_SYMPATHY, StoryKey::UTWIG_STACK1, 4);
            return None;
        } else if r == WHAT_ABOUT_YOU_1 {
            self.answer_and_set(ABOUT_US_1, StoryKey::UTWIG_WAR_NEWS, 1);
            first = 2;
        } else if r == WHAT_ABOUT_YOU_2 {
            self.api.npc(i32::from(ABOUT_US_2));
            self.api.track(SUPOX_SHIP);
            self.api.set(StoryKey::UTWIG_WAR_NEWS, 2_u8);
            first = 2;
        } else if r == WHAT_ABOUT_YOU_3 {
            self.answer_and_set(ABOUT_US_3, StoryKey::UTWIG_WAR_NEWS, 3);
        } else if r == WHAT_ABOUT_URQUAN_1 {
            self.answer_and_set(ABOUT_URQUAN_1, StoryKey::UTWIG_STACK2, 1);
            first = 3;
        } else if r == WHAT_ABOUT_URQUAN_2 {
            self.answer_and_set(ABOUT_URQUAN_2, StoryKey::UTWIG_STACK2, 2);
        }
        Some(first)
    }

    /// The Ur-Quan topic shares slot 2 with the topic about the Utwig, so slot
    /// 3 stays empty.
    fn neutral_topics(&mut self) -> ([u16; 4], Vec<TextFragment>) {
        let mut topics = [0; 4];
        let mut introduction = Vec::new();
        match self.api.get(StoryKey::UTWIG_STACK1) {
            0 => {
                introduction = self.introduction();
                topics[0] = WE_ARE_VINDICATOR0;
            }
            1 => topics[0] = WHY_SAD,
            2 => topics[0] = WHAT_ULTRON,
            3 => {
                topics[0] = DONT_BE_BABIES;
                topics[1] = REAL_SORRY_ABOUT_ULTRON;
            }
            _ => {}
        }
        match self.api.get(StoryKey::UTWIG_WAR_NEWS) {
            0 => topics[2] = WHAT_ABOUT_YOU_1,
            1 => topics[2] = WHAT_ABOUT_YOU_2,
            2 => topics[2] = WHAT_ABOUT_YOU_3,
            _ => {}
        }
        match self.api.get(StoryKey::UTWIG_STACK2) {
            0 => topics[2] = WHAT_ABOUT_URQUAN_1,
            1 => topics[2] = WHAT_ABOUT_URQUAN_2,
            _ => {}
        }
        (topics, introduction)
    }

    fn introduction(&mut self) -> Vec<TextFragment> {
        let mut fragments = vec![
            TextFragment::phrase(WE_ARE_VINDICATOR0),
            TextFragment::Name(Name::Commander),
            TextFragment::phrase(WE_ARE_VINDICATOR1),
        ];
        fragments.extend(self.api.alliance_fragments(NAME_1));
        fragments.push(TextFragment::phrase(WE_ARE_VINDICATOR2));
        fragments
    }

    fn offer_neutral(&mut self, topic: u16, introduction: &[TextFragment]) {
        if topic == WE_ARE_VINDICATOR0 {
            self.api
                .response(topic, Handler::NeutralUtwig, introduction);
        } else if topic != 0 {
            self.api.response(topic, Handler::NeutralUtwig, &[]);
        }
    }
}
