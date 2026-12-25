//! What the captain can say to the Mycon in space and at their homeworld.

use super::{phrases::*, Dialogue, Handler, MyconApi, StoryKey};

const INSULTS: [i32; 8] = [
    INSULT_1, INSULT_2, INSULT_3, INSULT_4, INSULT_5, INSULT_6, INSULT_7, INSULT_8,
];
const QUESTIONS: [i32; 16] = [
    QUESTION_1,
    QUESTION_2,
    QUESTION_3,
    QUESTION_4,
    QUESTION_5,
    QUESTION_6,
    QUESTION_7,
    QUESTION_8,
    QUESTION_9,
    QUESTION_10,
    QUESTION_11,
    QUESTION_12,
    QUESTION_13,
    QUESTION_14,
    QUESTION_15,
    QUESTION_16,
];

impl<A: MyconApi> Dialogue<'_, A> {
    pub(crate) fn normal_mycon(&mut self, r: i32) {
        if r == WHAT_ABOUT_SHATTERED {
            self.api.npc(ABOUT_SHATTERED);
            self.api.set(StoryKey::KNOW_ABOUT_SHATTERED, 2);
        } else if r != 0 {
            self.do_ramble(r);
            self.api.npc(RAMBLE_TAIL);
            self.api.disable(r as u16);
        }
        let handler = if i32::from(self.api.random() as u8) < (256 * 30) / 100 {
            Handler::CombatIsInevitable
        } else {
            Handler::NormalMycon
        };
        if self.at_homeworld() {
            self.offer_homeworld_remarks(handler);
        } else {
            self.offer_space_remarks(handler);
        }
    }

    fn offer_space_remarks(&mut self, handler: Handler) {
        self.offer_enabled(&[COME_IN_PEACE, GONNA_DIE], handler);
        self.offer_numbered(StoryKey::MYCON_INSULTS, &INSULTS, handler);
        self.api
            .response(BYE_SPACE as u16, Handler::CombatIsInevitable, &[]);
    }

    fn offer_homeworld_remarks(&mut self, handler: Handler) {
        self.offer_numbered(StoryKey::MYCON_INFO, &QUESTIONS, handler);
        self.offer_enabled(&[LETS_BE_FRIENDS, CAME_TO_HOMEWORLD, SUBMIT_TO_US], handler);
        if self.api.get(StoryKey::MYCON_FELL_FOR_AMBUSH) == 0 {
            if self.api.get(StoryKey::KNOW_ABOUT_SHATTERED) == 1 {
                self.api
                    .response(WHAT_ABOUT_SHATTERED as u16, Handler::NormalMycon, &[]);
            }
            if self.api.get(StoryKey::MYCON_AMBUSH) != 0 {
                self.api
                    .response(I_HAVE_A_CUNNING_PLAN as u16, Handler::TrickMycon, &[]);
            }
        }
        self.api
            .response(BYE_HOMEWORLD as u16, Handler::CombatIsInevitable, &[]);
    }

    fn offer_enabled(&mut self, remarks: &[i32], handler: Handler) {
        for &remark in remarks {
            if self.api.enabled(remark as u16) {
                self.api.response(remark as u16, handler, &[]);
            }
        }
    }

    /// The captain gets one numbered remark in each conversation.
    fn offer_numbered(&mut self, counter: StoryKey, remarks: &[i32], handler: Handler) {
        if self.session.made_choice == 0 {
            if let Some(&remark) = remarks.get(usize::from(self.api.get(counter))) {
                self.api.response(remark as u16, handler, &[]);
            }
        }
    }
}
