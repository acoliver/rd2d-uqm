//! Where the Slylandro probes come from and what they do.

use super::{phrases::*, Dialogue, Handler, SlyhomeApi, StoryKey};

impl<A: SlyhomeApi> Dialogue<'_, A> {
    pub(crate) fn probe(&mut self, r: i32) {
        let asked = r as u32;
        if asked == TALK_MORE_PROBE_ATTACK {
            self.function(r);
            return;
        }
        self.answer_about_probes(asked);
        let topics = [
            self.attack_topic(),
            self.next_topic(
                StoryKey::SLYLANDRO_STACK7,
                &[WHERE_PROBES_FROM, WHY_SELL, HOW_LONG_AGO],
            ),
            self.next_topic(
                StoryKey::SLYLANDRO_STACK8,
                &[WHATS_PROBES_MISSION, IF_ONLY_ONE],
            ),
        ];
        // HOW_LONG_AGO and IF_ONLY_ONE leave C's LastStack at zero.
        let current = match asked {
            WHERE_PROBES_FROM | WHY_SELL => 1,
            WHATS_PROBES_MISSION => 2,
            _ => 0,
        };
        let information_left = self.offer_topics(topics, current, Handler::Probe);
        self.offer(ENOUGH_PROBE, Handler::Home);
        if !information_left {
            self.api.disable(KNOW_MORE_PROBE as u16);
        }
    }

    fn answer_about_probes(&mut self, question: u32) {
        let (line, progress) = match question {
            WHAT_ARE_PROBES => (PROBES_ARE, Some((StoryKey::SLYLANDRO_STACK5, 1))),
            KNOW_MORE_PROBE => (OK_WHAT_MORE_PROBE, None),
            WHY_PROBE_ALWAYS_ATTACK => (ONLY_DEFEND, Some((StoryKey::SLYLANDRO_STACK6, 1))),
            WHERE_PROBES_FROM => (PROBES_FROM_MELNORME, Some((StoryKey::SLYLANDRO_STACK7, 1))),
            WHY_SELL => (SELL_FOR_INFO, Some((StoryKey::SLYLANDRO_STACK7, 2))),
            HOW_LONG_AGO => (
                FIFTY_THOUSAND_ROTATIONS,
                Some((StoryKey::SLYLANDRO_STACK7, 3)),
            ),
            WHATS_PROBES_MISSION => (SEEK_OUT_NEW_LIFE, Some((StoryKey::SLYLANDRO_STACK8, 1))),
            IF_ONLY_ONE => (THEY_REPLICATE, Some((StoryKey::SLYLANDRO_STACK8, 2))),
            ENOUGH_PROBLEM => (OK_ENOUGH_PROBLEM, None),
            _ => return,
        };
        self.api.npc(line as i32);
        if let Some((topic, stage)) = progress {
            self.api.set(topic, stage);
        }
    }

    fn attack_topic(&self) -> Option<u32> {
        if self.api.get(StoryKey::SLYLANDRO_KNOW_BROKEN) != 0
            || self.api.get(StoryKey::PROBE_EXHIBITED_BUG) == 0
        {
            return None;
        }
        self.next_topic(
            StoryKey::SLYLANDRO_STACK6,
            &[WHY_PROBE_ALWAYS_ATTACK, TALK_MORE_PROBE_ATTACK],
        )
    }
}
