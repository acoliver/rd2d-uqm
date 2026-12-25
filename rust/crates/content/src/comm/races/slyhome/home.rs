//! The main conversation with the Slylandro.

use super::{phrases::*, Dialogue, Handler, SlyhomeApi, StoryKey, HOME_TOPICS};

impl<A: SlyhomeApi> Dialogue<'_, A> {
    pub(crate) fn home(&mut self, r: i32) {
        match r as u32 {
            LIKE_MORE_ABOUT_YOU => return self.alien(r),
            MEGA_SELF_DESTRUCT => self.reveal_self_destruct(),
            question => self.answer_at_home(question),
        }
        self.offer_home_topics(r as u32);
        self.offer_talk_about_humans();
        self.offer_talk_about_probes();
        self.offer(BYE, Handler::Exit);
    }

    fn reveal_self_destruct(&mut self) {
        self.api.npc(WHY_YES_THERE_IS as i32);
        self.api.set(StoryKey::SLYLANDRO_KNOW_BROKEN, 1);
        self.api.set(StoryKey::DESTRUCT_CODE_ON_SHIP, 1);
        let n = self.api.get(StoryKey::SLYLANDRO_MULTIPLIER).wrapping_add(1);
        self.api.set(StoryKey::SLYLANDRO_MULTIPLIER, n);
        self.api.event(1, 0, 0, 0, 17);
    }

    fn answer_at_home(&mut self, question: u32) {
        let (line, progress) = match question {
            WE_ARE_US0 => (TERRIBLY_EXCITING, Some((StoryKey::SLYLANDRO_STACK1, 1))),
            WHAT_OTHER_VISITORS => (VISITORS, Some((StoryKey::SLYLANDRO_STACK1, 2))),
            ANY_OTHER_VISITORS => (LONG_AGO, Some((StoryKey::SLYLANDRO_STACK1, 3))),
            WHAT_ABOUT_SENTIENT_MILIEU => (
                MET_TAALO_THEY_ARE_FROM,
                Some((StoryKey::SLYLANDRO_STACK1, 4)),
            ),
            WHO_ELSE => (PRECURSORS, Some((StoryKey::SLYLANDRO_STACK1, 5))),
            PRECURSORS_YOW => (ABOUT_PRECURSORS, Some((StoryKey::SLYLANDRO_STACK1, 6))),
            MUST_KNOW_MORE => (ALL_WE_KNOW, Some((StoryKey::SLYLANDRO_STACK1, 7))),
            WHO_ARE_YOU => (WE_ARE_SLY, Some((StoryKey::SLYLANDRO_STACK2, 1))),
            WHERE_ARE_YOU => (DOWN_HERE, Some((StoryKey::SLYLANDRO_STACK3, 1))),
            THATS_IMPOSSIBLE_1 => (NO_ITS_NOT_1, Some((StoryKey::SLYLANDRO_STACK3, 2))),
            THATS_IMPOSSIBLE_2 => (NO_ITS_NOT_2, Some((StoryKey::SLYLANDRO_STACK3, 3))),
            ENOUGH_ABOUT_ME => (OK_ENOUGH_YOU, None),
            ENOUGH_INFO => (OK_ENOUGH_INFO, None),
            ENOUGH_PROBE => (OK_ENOUGH_PROBE, None),
            _ => return,
        };
        self.api.npc(line as i32);
        if question == WHAT_OTHER_VISITORS {
            self.api.set(StoryKey::PLAYER_KNOWS_PROBE, 1);
        }
        if let Some((topic, stage)) = progress {
            self.api.set(topic, stage);
        }
        if question == WE_ARE_US0 {
            self.api.disable(WE_ARE_US0 as u16);
        }
    }

    fn offer_home_topics(&mut self, asked: u32) {
        let about_them = match self.api.get(StoryKey::SLYLANDRO_STACK2) {
            0 => Some(WHO_ARE_YOU),
            1 if self.api.enabled(LIKE_MORE_ABOUT_YOU as u16) => Some(LIKE_MORE_ABOUT_YOU),
            _ => None,
        };
        let topics = [
            self.next_topic(StoryKey::SLYLANDRO_STACK1, &HOME_TOPICS),
            about_them,
            self.next_topic(
                StoryKey::SLYLANDRO_STACK3,
                &[WHERE_ARE_YOU, THATS_IMPOSSIBLE_1, THATS_IMPOSSIBLE_2],
            ),
        ];
        let current = match asked {
            WHO_ARE_YOU => 1,
            WHERE_ARE_YOU | THATS_IMPOSSIBLE_1 | THATS_IMPOSSIBLE_2 => 2,
            _ => 0,
        };
        self.offer_topics(topics, current, Handler::Home);
    }

    fn offer_talk_about_humans(&mut self) {
        if self.api.get(StoryKey::SLYLANDRO_STACK1) == 0 {
            return;
        }
        let topics = [HAPPY_TO_TELL_MORE, WOULD_YOU_LIKE_TO_KNOW_MORE];
        if let Some(topic) = self.next_topic(StoryKey::SLYLANDRO_STACK4, &topics) {
            self.offer(topic, Handler::Human);
        }
    }

    fn offer_talk_about_probes(&mut self) {
        if self.api.get(StoryKey::PLAYER_KNOWS_PROBE) == 0
            || self.api.get(StoryKey::SLYLANDRO_KNOW_BROKEN) != 0
        {
            return;
        }
        match self.api.get(StoryKey::SLYLANDRO_STACK5) {
            0 => self.offer(WHAT_ARE_PROBES, Handler::Probe),
            1 if self.api.enabled(KNOW_MORE_PROBE as u16) => {
                self.offer(KNOW_MORE_PROBE, Handler::Probe);
            }
            _ => {}
        }
    }
}
