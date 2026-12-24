//! Conversations with neutral Orz.

use super::{phrases::*, Dialogue, Handler, OrzApi, StoryKey};
use crate::comm::races::script::{Name, TextFragment};

impl<A: OrzApi> Dialogue<'_, A> {
    pub(crate) fn orz_neutral(&mut self, r: u16) {
        let Some(last_stack) = self.answer_neutral_response(r) else {
            return;
        };
        let mut phrases = [0; 3];
        let fragments = self.neutral_questions(&mut phrases);
        phrases[2] = if self.api.enabled(HOSTILE_1) {
            HOSTILE_1
        } else {
            HOSTILE_2
        };
        self.offer_neutral_stack(last_stack, phrases, &fragments);
        self.api
            .response(BYE_NEUTRAL, Handler::ExitConversation, &[]);
    }

    fn answer_neutral_response(&mut self, r: u16) -> Option<u8> {
        match r {
            HOSTILE_1 => {
                self.api.npc(i32::from(HOSTILITY_IS_BAD_1));
                self.api.disable(HOSTILE_1);
                Some(2)
            }
            WE_ARE_VINDICATOR0 => {
                self.api.npc(i32::from(NICE_TO_MEET_YOU));
                self.api.set(StoryKey::ORZ_STACK0, 1_u8);
                Some(1)
            }
            WHO_YOU => {
                self.api.npc(i32::from(WE_ARE_ORZ));
                self.api.set(StoryKey::ORZ_ANDRO_STATE, 1_u8);
                Some(0)
            }
            WHY_HERE => {
                self.api.npc(i32::from(HERE_BECAUSE));
                self.api.set(StoryKey::ORZ_ANDRO_STATE, 2_u8);
                Some(0)
            }
            NO_ALLIANCE => {
                self.refuse_neutral_alliance(MAYBE_LATER);
                Some(0)
            }
            DECIDE_LATER => {
                self.refuse_neutral_alliance(OK_LATER);
                Some(0)
            }
            DONT_REALLY_CARE => {
                self.api.npc(i32::from(YOU_ARE_OUR_FRIENDS));
                Some(0)
            }
            WHERE_ANDROSYN => {
                self.where_androsyn(r);
                None
            }
            TALK_ABOUT_ALLIANCE | SEEM_LIKE_NICE_GUYS => {
                self.offer_alliance(r);
                None
            }
            HOSTILE_2 => {
                self.exit_conversation(r);
                None
            }
            _ => Some(0),
        }
    }

    fn refuse_neutral_alliance(&mut self, phrase: u16) {
        self.api.npc(i32::from(phrase));
        self.api.disable(TALK_ABOUT_ALLIANCE);
        self.api.set(StoryKey::REFUSED_ORZ_ALLIANCE, 1_u8);
    }

    fn neutral_questions(&mut self, phrases: &mut [u16; 3]) -> Vec<TextFragment> {
        if i32::from(self.api.get(StoryKey::ORZ_ANDRO_STATE)) == 0 {
            phrases[0] = WHO_YOU;
        } else if i32::from(self.api.get(StoryKey::ORZ_ANDRO_STATE)) == 1 {
            phrases[0] = WHY_HERE;
        } else if self.api.enabled(WHERE_ANDROSYN)
            && i32::from(self.api.get(StoryKey::ORZ_ANDRO_STATE)) == 2
        {
            phrases[0] = WHERE_ANDROSYN;
        }
        if self.api.get(StoryKey::REFUSED_ORZ_ALLIANCE) != 0 {
            if self.api.enabled(TALK_ABOUT_ALLIANCE) {
                phrases[1] = TALK_ABOUT_ALLIANCE;
            }
            Vec::new()
        } else if i32::from(self.api.get(StoryKey::ORZ_STACK0)) == 0 {
            phrases[1] = WE_ARE_VINDICATOR0;
            vec![
                TextFragment::phrase(WE_ARE_VINDICATOR0),
                TextFragment::Name(Name::Commander),
                TextFragment::phrase(WE_ARE_VINDICATOR1),
                TextFragment::Name(Name::Ship),
                TextFragment::phrase(WE_ARE_VINDICATOR2),
            ]
        } else {
            phrases[1] = SEEM_LIKE_NICE_GUYS;
            Vec::new()
        }
    }

    fn offer_neutral_stack(
        &mut self,
        last_stack: u8,
        phrases: [u16; 3],
        fragments: &[TextFragment],
    ) {
        let first = phrases[usize::from(last_stack)];
        if first != 0 {
            self.offer_neutral_phrase(first, fragments);
        }
        for index in 0..3 {
            if index != i32::from(last_stack) && phrases[index as usize] != 0 {
                self.offer_neutral_phrase(phrases[index as usize], fragments);
            }
        }
    }

    fn offer_neutral_phrase(&mut self, phrase: u16, fragments: &[TextFragment]) {
        if phrase == WE_ARE_VINDICATOR0 {
            self.api.response(phrase, Handler::OrzNeutral, fragments);
        } else {
            self.api.response(phrase, Handler::OrzNeutral, &[]);
        }
    }
}
