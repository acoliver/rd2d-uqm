//! Questions about the Syreen, their history and the Mycon.

use super::{phrases::*, Dialogue, Handler, StoryKey, SyreenApi};

/// Positions in the list of topics on offer.
const PROOF: usize = 0;
const NEW_WORLD: usize = 1;
const HISTORY: usize = 2;
const COMPANY: usize = 3;

impl<A: SyreenApi> Dialogue<'_, A> {
    pub(crate) fn normal_syreen(&mut self, r: i32) {
        if r == LOOK_AT_EGG_SACKS {
            self.api.npc(HORRIBLE_TRUTH);
            self.api.segue(0);
            self.api.set(StoryKey::SYREEN_HOME_VISITS, 0);
            self.api.set(StoryKey::SYREEN_KNOW_ABOUT_MYCON, 1);
            self.syreen_shuttle(0);
            return;
        }
        let current = self.answer_question(r);
        let topics = [
            self.proof_topic(),
            self.next_topic(
                StoryKey::SYREEN_STACK0,
                &[WHAT_DOING_HERE, WHAT_ABOUT_WAR, HELP_US],
            ),
            self.next_topic(
                StoryKey::SYREEN_STACK1,
                &[WHAT_ABOUT_HISTORY, WHAT_ABOUT_HOMEWORLD, WHAT_HAPPENED],
            ),
            self.next_topic(
                StoryKey::SYREEN_STACK2,
                &[WHAT_ABOUT_OUTFIT, WHERE_MATES, GET_LONELY],
            ),
        ];
        self.offer_topics(topics, current);
        self.api.response(BYE as u16, Handler::FriendlyExit, &[]);
    }

    /// The topic under discussion comes first.
    fn offer_topics(&mut self, topics: [Option<i32>; 4], current: usize) {
        let others = (0..topics.len()).filter(|&index| index != current);
        for index in std::iter::once(current).chain(others) {
            if let Some(topic) = topics[index] {
                self.api.response(topic as u16, Handler::NormalSyreen, &[]);
            }
        }
    }

    /// Answers and returns the topic to offer first.
    fn answer_question(&mut self, r: i32) -> usize {
        match r {
            WE_HERE_TO_HELP => self.api.npc(NO_NEED_HELP),
            WE_NEED_HELP => self.api.npc(CANT_GIVE_HELP),
            KNOW_ABOUT_DEEP_CHILDREN => {
                self.api.npc(WHAT_ABOUT_DEEP_CHILDREN);
                self.api.disable(KNOW_ABOUT_DEEP_CHILDREN as u16);
            }
            MYCONS_INVOLVED => {
                self.api.npc(WHAT_PROOF);
                self.api.set(StoryKey::KNOW_ABOUT_SHATTERED, 3);
            }
            HAVE_NO_PROOF => {
                self.api.npc(NEED_PROOF);
                self.api.set(StoryKey::SYREEN_WANT_PROOF, 1);
            }
            HAVE_PROOF => {
                self.api.npc(SEE_PROOF);
                self.api.disable(HAVE_PROOF as u16);
            }
            _ => return self.answer_about_syreen(r),
        }
        PROOF
    }

    fn answer_about_syreen(&mut self, r: i32) -> usize {
        let (answer, stack, asked, topic) = match r {
            WHAT_DOING_HERE => (OUR_NEW_WORLD, StoryKey::SYREEN_STACK0, 1, NEW_WORLD),
            WHAT_ABOUT_WAR => (ABOUT_WAR, StoryKey::SYREEN_STACK0, 2, NEW_WORLD),
            HELP_US => (WONT_HELP, StoryKey::SYREEN_STACK0, 3, PROOF),
            WHAT_ABOUT_HISTORY => (BEFORE_WAR, StoryKey::SYREEN_STACK1, 1, HISTORY),
            WHAT_ABOUT_HOMEWORLD => (ABOUT_HOMEWORLD, StoryKey::SYREEN_STACK1, 2, HISTORY),
            WHAT_HAPPENED => (DONT_KNOW_HOW, StoryKey::SYREEN_STACK1, 3, PROOF),
            WHAT_ABOUT_OUTFIT => (HOPE_YOU_LIKE_IT, StoryKey::SYREEN_STACK2, 1, COMPANY),
            WHERE_MATES => (MATES_KILLED, StoryKey::SYREEN_STACK2, 2, COMPANY),
            GET_LONELY => (MAKE_OUT_ALL_RIGHT, StoryKey::SYREEN_STACK2, 3, PROOF),
            _ => return PROOF,
        };
        self.api.npc(answer);
        if r == WHAT_HAPPENED {
            self.api.set(StoryKey::KNOW_SYREEN_WORLD_SHATTERED, 1);
        }
        self.api.set(stack, asked);
        topic
    }

    fn proof_topic(&self) -> Option<i32> {
        let shattered = self.api.get(StoryKey::KNOW_ABOUT_SHATTERED);
        if shattered < 3 {
            let suspects_mycon =
                shattered == 2 && self.api.get(StoryKey::KNOW_SYREEN_WORLD_SHATTERED) != 0;
            return suspects_mycon
                .then(|| self.first_unless_told(KNOW_ABOUT_DEEP_CHILDREN, MYCONS_INVOLVED));
        }
        let has_egg_case = [
            StoryKey::EGG_CASE0_ON_SHIP,
            StoryKey::EGG_CASE1_ON_SHIP,
            StoryKey::EGG_CASE2_ON_SHIP,
        ]
        .into_iter()
        .any(|key| self.api.get(key) != 0);
        if has_egg_case {
            Some(self.first_unless_told(HAVE_PROOF, LOOK_AT_EGG_SACKS))
        } else {
            (self.api.get(StoryKey::SYREEN_WANT_PROOF) == 0).then_some(HAVE_NO_PROOF)
        }
    }

    fn first_unless_told(&self, first: i32, then: i32) -> i32 {
        if self.api.enabled(first as u16) {
            first
        } else {
            then
        }
    }

    fn next_topic(&self, stack: StoryKey, topics: &[i32]) -> Option<i32> {
        topics.get(usize::from(self.api.get(stack))).copied()
    }
}
