//! How the probes are programmed, and the bug in that program.

use super::{phrases::*, Dialogue, Handler, SlyhomeApi, StoryKey};

impl<A: SlyhomeApi> Dialogue<'_, A> {
    pub(crate) fn function(&mut self, r: i32) {
        let asked = r as u32;
        self.answer_about_program(asked);
        let topics = [
            self.next_topic(
                StoryKey::SLYLANDRO_STACK9,
                &[
                    HOW_DOES_PROBE_DEFEND,
                    COMBAT_BEHAVIOR,
                    WHAT_MISSILE_BATTERIES,
                ],
            ),
            match self.api.get(StoryKey::SLYLANDRO_STACK8) {
                2 => Some(TELL_ME_ABOUT_REP_1),
                3 if self.api.enabled(WHAT_SET_PRIORITY as u16) => Some(WHAT_SET_PRIORITY),
                _ => None,
            },
        ];
        let current = match asked {
            TELL_ME_ABOUT_REP_1 => Some(1),
            HOW_DOES_PROBE_DEFEND | COMBAT_BEHAVIOR => Some(0),
            _ => None,
        };
        if let Some(topic) = current.and_then(|i| topics[i]) {
            self.offer(topic, Handler::Function);
        }
        self.offer_program_questions();
        for (i, topic) in topics.into_iter().enumerate() {
            if let Some(topic) = topic.filter(|_| Some(i) != current) {
                self.offer(topic, Handler::Function);
            }
        }
        self.offer(ENOUGH_PROBLEM, Handler::Probe);
    }

    fn answer_about_program(&mut self, question: u32) {
        let (line, progress) = match question {
            TALK_MORE_PROBE_ATTACK => (NO_PROBLEM_BUT_SURE, None),
            TELL_ME_ABOUT_BASICS => (BASIC_COMMANDS, Some((StoryKey::PLAYER_KNOWS_PROGRAM, 1))),
            TELL_BASICS_AGAIN => (OK_BASICS_AGAIN, None),
            WHAT_EFFECT => (AFFECTS_BEHAVIOR, Some((StoryKey::PLAYER_KNOWS_EFFECTS, 1))),
            TELL_ME_ABOUT_REP_1 => (ABOUT_REP, Some((StoryKey::SLYLANDRO_STACK8, 3))),
            WHAT_SET_PRIORITY => (MAXIMUM, Some((StoryKey::PLAYER_KNOWS_PRIORITY, 1))),
            HOW_DOES_PROBE_DEFEND => (ONLY_SELF_DEFENSE, Some((StoryKey::SLYLANDRO_STACK9, 1))),
            COMBAT_BEHAVIOR => (MISSILE_BATTERIES, Some((StoryKey::SLYLANDRO_STACK9, 2))),
            WHAT_MISSILE_BATTERIES => (
                LIGHTNING_ONLY_FOR_HARVESTING,
                Some((StoryKey::SLYLANDRO_STACK9, 3)),
            ),
            _ => return,
        };
        self.api.npc(line as i32);
        if let Some((topic, stage)) = progress {
            self.api.set(topic, stage);
        }
        match question {
            TELL_ME_ABOUT_BASICS | TELL_BASICS_AGAIN => {
                self.api.disable(TELL_BASICS_AGAIN as u16);
            }
            WHAT_EFFECT | WHAT_SET_PRIORITY => self.api.disable(question as u16),
            _ => {}
        }
    }

    fn offer_program_questions(&mut self) {
        if self.api.get(StoryKey::PLAYER_KNOWS_PROGRAM) == 0 {
            self.offer(TELL_ME_ABOUT_BASICS, Handler::Function);
            return;
        }
        if self.api.get(StoryKey::PLAYER_KNOWS_PRIORITY) != 0 {
            if self.api.get(StoryKey::PLAYER_KNOWS_EFFECTS) != 0 {
                self.offer(PROBE_HAS_BUG, Handler::Bug);
            }
            if self.api.enabled(WHAT_EFFECT as u16) {
                self.offer(WHAT_EFFECT, Handler::Function);
            }
        }
        if self.api.enabled(TELL_BASICS_AGAIN as u16) {
            self.offer(TELL_BASICS_AGAIN, Handler::Function);
        }
    }

    pub(crate) fn bug(&mut self, r: i32) {
        let line = match r as u32 {
            PROBE_HAS_BUG => NO_IT_DOESNT,
            TELL_ME_ABOUT_REP_2 => REP_NO_PROBLEM,
            WHAT_ABOUT_REP_PRIORITIES => MAXIMUM_SO_WHAT,
            TELL_ME_ABOUT_ATTACK => ATTACK_NO_PROBLEM,
            _ => 0,
        };
        if line != 0 {
            self.api.npc(line as i32);
            if r as u32 != PROBE_HAS_BUG {
                self.api.disable(r as u16);
            }
        }
        if self.api.enabled(TELL_ME_ABOUT_REP_2 as u16) {
            self.offer(TELL_ME_ABOUT_REP_2, Handler::Bug);
        } else if self.api.enabled(WHAT_ABOUT_REP_PRIORITIES as u16) {
            self.offer(WHAT_ABOUT_REP_PRIORITIES, Handler::Bug);
        } else {
            self.offer(THINK_ABOUT_REP_PRIORITIES, Handler::Fix);
        }
        if self.api.enabled(TELL_ME_ABOUT_ATTACK as u16) {
            self.offer(TELL_ME_ABOUT_ATTACK, Handler::Bug);
        }
    }

    pub(crate) fn fix(&mut self, r: i32) {
        let (line, p) = match r as u32 {
            THINK_ABOUT_REP_PRIORITIES => (UH_OH, 0),
            HUNT_THEM_DOWN => (GROW_TOO_FAST, HUNT_THEM_DOWN),
            SUE_MELNORME => (SIGNED_WAIVER, SUE_MELNORME),
            RECALL_SIGNAL => (NOT_THIS_MODEL, RECALL_SIGNAL),
            _ => (0, 0),
        };
        if line != 0 {
            self.api.npc(line as i32);
        }
        if p != 0 {
            self.api.disable(p as u16);
        }
        for p in [HUNT_THEM_DOWN, SUE_MELNORME, RECALL_SIGNAL] {
            if self.api.enabled(p as u16) {
                self.offer(p, Handler::Fix);
            }
        }
        self.offer(MEGA_SELF_DESTRUCT, Handler::Home);
    }
}
