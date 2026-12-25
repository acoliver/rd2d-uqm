//! How the Zoq-Fot-Pik open a conversation.

use super::{phrases::*, Dialogue, StoryKey, ZoqApi, ZOQFOTPIK_SHIP};

const OUT_TAKES: &[u16] = &[
    OUT_TAKES0,
    OUT_TAKES1,
    OUT_TAKES2,
    OUT_TAKES3,
    OUT_TAKES4,
    OUT_TAKES5,
    OUT_TAKES6,
    OUT_TAKES7,
    OUT_TAKES8,
    OUT_TAKES9,
    OUT_TAKES10,
    OUT_TAKES11,
    OUT_TAKES12,
    OUT_TAKES13,
];
const WE_ARE: &[u16] = &[
    WE_ARE0, WE_ARE1, WE_ARE2, WE_ARE3, WE_ARE4, WE_ARE5, WE_ARE6, WE_ARE7,
];
const INIT_HOME_HELLO: &[u16] = &[
    INIT_HOME_HELLO0,
    INIT_HOME_HELLO1,
    INIT_HOME_HELLO2,
    INIT_HOME_HELLO3,
];
const SCOUT_HELLO: &[u16] = &[SCOUT_HELLO0, SCOUT_HELLO1, SCOUT_HELLO2, SCOUT_HELLO3];
const THANKS_FOR_RESCUE: &[u16] = &[
    THANKS_FOR_RESCUE0,
    THANKS_FOR_RESCUE1,
    THANKS_FOR_RESCUE2,
    THANKS_FOR_RESCUE3,
    THANKS_FOR_RESCUE4,
    THANKS_FOR_RESCUE5,
    THANKS_FOR_RESCUE6,
    THANKS_FOR_RESCUE7,
    THANKS_FOR_RESCUE8,
    THANKS_FOR_RESCUE9,
    THANKS_FOR_RESCUE10,
    THANKS_FOR_RESCUE11,
];
const HOSTILE_HELLO_1: &[u16] = &[HOSTILE_HELLO_10, HOSTILE_HELLO_11];
const HOSTILE_HELLO_2: &[u16] = &[
    HOSTILE_HELLO_20,
    HOSTILE_HELLO_21,
    HOSTILE_HELLO_22,
    HOSTILE_HELLO_23,
    HOSTILE_HELLO_24,
    HOSTILE_HELLO_25,
];
const HOSTILE_HELLO_3: &[u16] = &[HOSTILE_HELLO_30, HOSTILE_HELLO_31];
const HOSTILE_HELLO_4: &[u16] = &[HOSTILE_HELLO_40, HOSTILE_HELLO_41];
const NEUTRAL_HOME_HELLO_1: &[u16] = &[
    NEUTRAL_HOME_HELLO_10,
    NEUTRAL_HOME_HELLO_11,
    NEUTRAL_HOME_HELLO_12,
    NEUTRAL_HOME_HELLO_13,
];
const NEUTRAL_HOME_HELLO_2: &[u16] = &[
    NEUTRAL_HOME_HELLO_20,
    NEUTRAL_HOME_HELLO_21,
    NEUTRAL_HOME_HELLO_22,
    NEUTRAL_HOME_HELLO_23,
];
const ALLIED_HOME_HELLO_1: &[u16] = &[
    ALLIED_HOME_HELLO_10,
    ALLIED_HOME_HELLO_11,
    ALLIED_HOME_HELLO_12,
    ALLIED_HOME_HELLO_13,
];
const ALLIED_HOME_HELLO_2: &[u16] = &[
    ALLIED_HOME_HELLO_20,
    ALLIED_HOME_HELLO_21,
    ALLIED_HOME_HELLO_22,
    ALLIED_HOME_HELLO_23,
    ALLIED_HOME_HELLO_24,
    ALLIED_HOME_HELLO_25,
    ALLIED_HOME_HELLO_26,
    ALLIED_HOME_HELLO_27,
];
const ALLIED_HOME_HELLO_3: &[u16] = &[ALLIED_HOME_HELLO_30, ALLIED_HOME_HELLO_31];
const ALLIED_HOME_HELLO_4: &[u16] = &[ALLIED_HOME_HELLO_40, ALLIED_HOME_HELLO_41];

impl<A: ZoqApi> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if (self.api.activity() as u8) == 5 {
            self.exchange(OUT_TAKES);
            self.api.segue(0);
        } else if self.api.get(StoryKey::ZOQFOT_HOSTILE) != 0 {
            let visits = self.api.get(StoryKey::ZOQFOT_HOME_VISITS);
            let next = self.exchange_numbered(
                visits,
                &[
                    HOSTILE_HELLO_1,
                    HOSTILE_HELLO_2,
                    HOSTILE_HELLO_3,
                    HOSTILE_HELLO_4,
                ],
            );
            self.api.set(StoryKey::ZOQFOT_HOME_VISITS, next);
            self.api.segue(1);
        } else if self.api.get(StoryKey::MET_ZOQFOT) == 0 {
            self.introduce_themselves();
            self.aquaint_zoq_fot(0);
        } else {
            if self.api.get(StoryKey::ZOQFOT_DISTRESS) != 0 {
                self.thank_for_rescue();
            } else {
                self.greet_at_homeworld();
            }
            self.zoq_fot_home(0);
        }
    }

    fn introduce_themselves(&mut self) {
        self.api.set(StoryKey::MET_ZOQFOT, 1_u8);
        self.take_turns(WE_ARE);
        if (self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 7)) != 0 {
            self.exchange(INIT_HOME_HELLO);
        } else {
            self.exchange(SCOUT_HELLO);
        }
    }

    fn thank_for_rescue(&mut self) {
        self.exchange(THANKS_FOR_RESCUE);
        self.api.set(StoryKey::ZOQFOT_DISTRESS, 0_u8);
        self.api.add_escorts(ZOQFOTPIK_SHIP, 4);
    }

    fn greet_at_homeworld(&mut self) {
        let visits = self.api.get(StoryKey::ZOQFOT_HOME_VISITS);
        let next = if self.api.alliance(ZOQFOTPIK_SHIP) == 1 {
            self.exchange_numbered(
                visits,
                &[
                    ALLIED_HOME_HELLO_1,
                    ALLIED_HOME_HELLO_2,
                    ALLIED_HOME_HELLO_3,
                    ALLIED_HOME_HELLO_4,
                ],
            )
        } else {
            self.greet_neutral_visitor(visits)
        };
        self.api.set(StoryKey::ZOQFOT_HOME_VISITS, next);
    }

    /// The talk starts even when no line is left for this visit.
    fn greet_neutral_visitor(&mut self, visits: u8) -> u8 {
        let (lines, next): (&[u16], u8) = match visits {
            0 => (NEUTRAL_HOME_HELLO_1, 1),
            1 => (NEUTRAL_HOME_HELLO_2, 1),
            _ => (&[], visits.wrapping_add(1)),
        };
        self.exchange(lines);
        next
    }
}
