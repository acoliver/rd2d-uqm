//! Admiral ZEX and his menagerie.

use super::*;

impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn menagerie(&mut self, response: i32) {
        match response as u32 {
            I_HAVE_BEAST => {
                self.api.npc(GIVE_BEAST as i32);
                self.offer_beast();
            }
            WHY_TRUST_1 => self.explain_trust(WHY_TRUST_1, TRUST_1),
            WHY_TRUST_2 => self.explain_trust(WHY_TRUST_2, TRUST_2),
            WHY_TRUST_3 => self.explain_trust(WHY_TRUST_3, TRUST_3),
            KILL_YOU => {
                self.api.npc(FIGHT_AGAIN as i32);
                self.api.segue(1);
            }
            REGARDLESS => {
                self.api.npc(THEN_FIGHT as i32);
                self.api.segue(1);
                self.api.set(StoryKey::ZEX_STACK_3, 2);
                self.api.set(StoryKey::ZEX_VISITS, 0);
            }
            question => {
                let current = self.answer_zex_question(question);
                self.offer_zex_topics(current);
            }
        }
    }

    fn explain_trust(&mut self, question: u32, answer: u32) {
        self.api.npc(answer as i32);
        self.api.disable(question as u16);
        self.offer_beast();
    }

    fn offer_beast(&mut self) {
        let doubt = [WHY_TRUST_1, WHY_TRUST_2, WHY_TRUST_3]
            .into_iter()
            .find(|&doubt| self.api.enabled(doubt as u16));
        if let Some(doubt) = doubt {
            self.offer(doubt, Handler::Menagerie);
        }
        self.offer(OK_TAKE_BEAST, Handler::Combat);
    }

    fn zex_greeting(&mut self) {
        if self.api.get(StoryKey::ZEX_STACK_3) >= 2 {
            self.counter(
                StoryKey::ZEX_VISITS,
                &[FIGHT_OR_TRADE_1, FIGHT_OR_TRADE_2],
                1,
            );
        } else {
            self.counter(
                StoryKey::ZEX_VISITS,
                &[ZEX_HELLO_1, ZEX_HELLO_2, ZEX_HELLO_3, ZEX_HELLO_4],
                3,
            );
        }
    }

    fn answer_zex_question(&mut self, question: u32) -> usize {
        let (line, stack, stage, current) = match question {
            NULL_PHRASE => {
                self.zex_greeting();
                return 0;
            }
            WHAT_ABOUT_CREATURE => {
                self.api.npc(ABOUT_CREATURE as i32);
                self.api.set(StoryKey::KNOW_ZEX_WANTS_MONSTER, 1);
                self.api.set(StoryKey::ZEX_STACK_1, 3);
                self.api.disable(WHAT_ABOUT_CREATURE as u16);
                return 0;
            }
            ABOUT_CREATURE_AGAIN => {
                self.api.npc(CREATURE_AGAIN as i32);
                self.api.disable(ABOUT_CREATURE_AGAIN as u16);
                return 0;
            }
            WHAT_YOU_DO_HERE => (MY_MENAGERIE, StoryKey::ZEX_STACK_1, 1, 0),
            WHAT_ABOUT_MENAGERIE => (NEED_NEW_CREATURE, StoryKey::ZEX_STACK_1, 2, 0),
            WHY_DONT_YOU_ATTACK => (LIKE_YOU, StoryKey::ZEX_STACK_2, 1, 1),
            WHY_LIKE_ME => (LIKE_BECAUSE, StoryKey::ZEX_STACK_2, 2, 1),
            ARE_YOU_A_PERVERT => (CALL_ME_WHAT_YOU_WISH, StoryKey::ZEX_STACK_2, 3, 0),
            TAKE_BY_FORCE => (PRECURSOR_DEVICE, StoryKey::ZEX_STACK_3, 1, 2),
            YOU_LIED => (YUP_LIED, StoryKey::ZEX_STACK_3, 3, 2),
            _ => return 0,
        };
        self.api.npc(line as i32);
        self.api.set(stack, stage);
        current
    }

    fn offer_zex_topics(&mut self, current: usize) {
        let topics = [
            self.creature_topic(),
            self.next_topic(
                StoryKey::ZEX_STACK_2,
                &[WHY_DONT_YOU_ATTACK, WHY_LIKE_ME, ARE_YOU_A_PERVERT],
            ),
            self.next_topic(
                StoryKey::ZEX_STACK_3,
                &[TAKE_BY_FORCE, REGARDLESS, YOU_LIED, KILL_YOU],
            ),
        ];
        for i in std::iter::once(current).chain((0..3).filter(|&i| i != current)) {
            if let Some(topic) = topics[i] {
                self.offer(topic, Handler::Menagerie);
            }
        }
        self.offer(BYE_ZEX, Handler::Combat);
    }

    fn creature_topic(&self) -> Option<u32> {
        if self.api.get(StoryKey::KNOW_ZEX_WANTS_MONSTER) != 0
            && self.api.get(StoryKey::VUX_BEAST_ON_SHIP) != 0
        {
            return Some(I_HAVE_BEAST);
        }
        match self.api.get(StoryKey::ZEX_STACK_1) {
            0 => Some(WHAT_YOU_DO_HERE),
            1 => Some(WHAT_ABOUT_MENAGERIE),
            2 => Some(WHAT_ABOUT_CREATURE),
            3 if self.api.enabled(ABOUT_CREATURE_AGAIN as u16) => Some(ABOUT_CREATURE_AGAIN),
            _ => None,
        }
    }

    fn next_topic(&self, stack: StoryKey, topics: &[u32]) -> Option<u32> {
        topics.get(usize::from(self.api.get(stack))).copied()
    }
}
