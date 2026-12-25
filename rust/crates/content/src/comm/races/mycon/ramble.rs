//! The sermons the Mycon give in place of an answer.

use super::{phrases::*, Dialogue, MyconApi, StoryKey};

const RAMBLES: [i32; 32] = [
    RAMBLE_1, RAMBLE_2, RAMBLE_3, RAMBLE_4, RAMBLE_5, RAMBLE_6, RAMBLE_7, RAMBLE_8, RAMBLE_9,
    RAMBLE_10, RAMBLE_11, RAMBLE_12, RAMBLE_13, RAMBLE_14, RAMBLE_15, RAMBLE_16, RAMBLE_17,
    RAMBLE_18, RAMBLE_19, RAMBLE_20, RAMBLE_21, RAMBLE_22, RAMBLE_23, RAMBLE_24, RAMBLE_25,
    RAMBLE_26, RAMBLE_27, RAMBLE_28, RAMBLE_29, RAMBLE_30, RAMBLE_31, RAMBLE_32,
];
/// This sermon tells the captain about the shattered worlds.
const SHATTERED_RAMBLE: u8 = 24;

impl<A: MyconApi> Dialogue<'_, A> {
    pub(crate) fn do_ramble(&mut self, r: i32) {
        let ramble = self.api.get(StoryKey::MYCON_RAMBLE);
        if let Some(&line) = RAMBLES.get(usize::from(ramble)) {
            self.api.npc(line);
        }
        if ramble == SHATTERED_RAMBLE && self.api.get(StoryKey::KNOW_ABOUT_SHATTERED) < 2 {
            self.api.set(StoryKey::KNOW_ABOUT_SHATTERED, 2);
        }
        let next = if usize::from(ramble) + 1 == RAMBLES.len() {
            0
        } else {
            ramble.wrapping_add(1)
        };
        self.api.set(StoryKey::MYCON_RAMBLE, next);
        self.move_to_next_remark(r);
    }

    /// Only the numbered insults and questions advance their counter.
    fn move_to_next_remark(&mut self, r: i32) {
        let (numbered, counter, mask) = if self.at_homeworld() {
            (
                !matches!(r, LETS_BE_FRIENDS | CAME_TO_HOMEWORLD | SUBMIT_TO_US),
                StoryKey::MYCON_INFO,
                15,
            )
        } else {
            (
                !matches!(r, COME_IN_PEACE | GONNA_DIE),
                StoryKey::MYCON_INSULTS,
                7,
            )
        };
        if numbered {
            let next = self.api.get(counter).wrapping_add(1) & mask;
            self.api.set(counter, next);
            self.session.made_choice = 1;
        }
    }
}
