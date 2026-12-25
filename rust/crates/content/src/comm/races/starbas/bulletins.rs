//! The news bulletins Hayes reads out when the player docks.

use super::{
    phrases::*, Dialogue, StarbaseApi, StoryKey, GOOD_GUY, SPATHI_SHIP, STARBASE_BULLETS,
    ZOQFOT_GRPOFFS,
};

enum Bulletin {
    NotYet,
    /// The news is out of date, so this bulletin is never read.
    Obsolete,
    Ready(u16),
}

fn ready_if(ready: bool, phrase: u16) -> Bulletin {
    if ready {
        Bulletin::Ready(phrase)
    } else {
        Bulletin::NotYet
    }
}

impl<A: StarbaseApi> Dialogue<'_, A> {
    pub(crate) fn check_bulletins(&mut self, repeat: bool) {
        let mut mask = if repeat {
            !self.session.bulletins
        } else {
            self.get32(STARBASE_BULLETS)
        };
        let mut introduced = false;
        for bit in 0..32 {
            if mask & (1 << bit) != 0 {
                continue;
            }
            match self.bulletin(bit, repeat) {
                Bulletin::NotYet => {}
                Bulletin::Obsolete => mask |= 1 << bit,
                Bulletin::Ready(phrase) => {
                    if introduced {
                        self.api.npc(i32::from(BETWEEN_BULLETINS));
                    } else if !repeat {
                        self.introduce_bulletins();
                    }
                    introduced = true;
                    self.api.npc(i32::from(phrase));
                    self.session.bulletins |= 1 << bit;
                }
            }
        }
        if !introduced && self.api.get(StoryKey::STARBASE_VISITED) != 0 {
            self.api.npc(i32::from(RETURN_HELLO));
        } else if !repeat {
            self.set32(STARBASE_BULLETS, mask);
        }
    }

    fn introduce_bulletins(&mut self) {
        let intro = match (self.api.random() as u8) % 7 {
            0 => BEFORE_WE_GO_ON_1,
            1 => BEFORE_WE_GO_ON_2,
            2 => BEFORE_WE_GO_ON_3,
            3 => BEFORE_WE_GO_ON_4,
            4 => BEFORE_WE_GO_ON_5,
            5 => BEFORE_WE_GO_ON_6,
            _ => BEFORE_WE_GO_ON_7,
        };
        self.api.npc(i32::from(intro));
    }

    /// The state of the bulletin saved as `bit` of `STARBASE_BULLETS`.
    fn bulletin(&mut self, bit: u8, repeat: bool) -> Bulletin {
        match bit {
            0 => self.alliance_bulletin(SPATHI_SHIP, STARBASE_BULLETIN_1),
            1 => self.alliance_bulletin(ZOQFOTPIK_SHIP, STARBASE_BULLETIN_2),
            2 => self.alliance_bulletin(SUPOX_SHIP, STARBASE_BULLETIN_3),
            3 => self.alliance_bulletin(UTWIG_SHIP, STARBASE_BULLETIN_4),
            4 => self.alliance_bulletin(ORZ_SHIP, STARBASE_BULLETIN_5),
            5 => self.arilou_bulletin(repeat),
            6 => self.state_bulletin(StoryKey::ZOQFOT_DISTRESS, 1, STARBASE_BULLETIN_7),
            7 => self.timed_bulletin(StoryKey::MET_MELNORME, (3, 0), STARBASE_BULLETIN_8),
            8 => self.timed_bulletin(StoryKey::MET_MELNORME, (6, 0), STARBASE_BULLETIN_9),
            9 => self.timed_bulletin(StoryKey::FOUND_PLUTO_SPATHI, (0, 7), STARBASE_BULLETIN_10),
            10 => self.event_bulletin(StoryKey::SPATHI_SHIELDED_SELVES, STARBASE_BULLETIN_11),
            11 if self.get32(ZOQFOT_GRPOFFS) != 0 => Bulletin::Obsolete,
            11 => self.timed_bulletin(StoryKey::ZOQFOT_HOME_VISITS, (0, 42), STARBASE_BULLETIN_12),
            12 => self.alliance_bulletin(CHMMR_SHIP, STARBASE_BULLETIN_13),
            13 => self.alliance_bulletin(SHOFIXTI_SHIP, STARBASE_BULLETIN_14),
            14 => self.event_bulletin(StoryKey::PKUNK_MISSION, STARBASE_BULLETIN_15),
            15 => self.timed_bulletin(
                StoryKey::DESTRUCT_CODE_ON_SHIP,
                (7, 0),
                STARBASE_BULLETIN_16,
            ),
            17 => self.event_bulletin(StoryKey::YEHAT_ABSORBED_PKUNK, STARBASE_BULLETIN_18),
            18 => self.state_bulletin(StoryKey::CHMMR_BOMB_STATE, 2, STARBASE_BULLETIN_19),
            21 => self.state_bulletin(StoryKey::ZOQFOT_DISTRESS, 2, STARBASE_BULLETIN_22),
            26..=29 => self.crew_bulletin(bit),
            _ => Bulletin::NotYet,
        }
    }

    fn alliance_bulletin(&self, race: u16, phrase: u16) -> Bulletin {
        ready_if(self.api.alliance(race) == GOOD_GUY, phrase)
    }

    fn event_bulletin(&self, event: StoryKey, phrase: u16) -> Bulletin {
        ready_if(self.api.get(event) != 0, phrase)
    }

    fn state_bulletin(&self, key: StoryKey, state: u8, phrase: u16) -> Bulletin {
        ready_if(self.api.get(key) == state, phrase)
    }

    /// News due some `(months, days)` after the Starbase opened, unless the player already knows.
    fn timed_bulletin(&mut self, known: StoryKey, due: (u16, u16), phrase: u16) -> Bulletin {
        if self.api.get(known) != 0 {
            return Bulletin::Obsolete;
        }
        ready_if(self.check_timing(due.0, due.1), phrase)
    }

    fn arilou_bulletin(&mut self, repeat: bool) -> Bulletin {
        if self.api.get(StoryKey::ARILOU_MANNER) == 2 {
            return Bulletin::Obsolete;
        }
        let ready = self.api.get(StoryKey::PORTAL_SPAWNER) != 0
            && (repeat || self.api.escort_feasibility(ARILOU_SHIP) != 0);
        if ready && !repeat {
            self.api.add_escorts(ARILOU_SHIP, NUM_GIFT_ARILOUS);
        }
        ready_if(ready, STARBASE_BULLETIN_6)
    }

    fn crew_bulletin(&self, bit: u8) -> Bulletin {
        let sold = u16::from_le_bytes([
            self.api.get(StoryKey::CREW_SOLD_TO_DRUUGE0),
            self.api.get(StoryKey::CREW_SOLD_TO_DRUUGE1),
        ]);
        let bought = u16::from_le_bytes([
            self.api.get(StoryKey::CREW_PURCHASED0),
            self.api.get(StoryKey::CREW_PURCHASED1),
        ]);
        match bit {
            26 if sold > 100 => Bulletin::Obsolete,
            26 => ready_if(sold != 0, STARBASE_BULLETIN_27),
            27 if sold > 250 => Bulletin::Obsolete,
            27 => ready_if(sold > 100, STARBASE_BULLETIN_28),
            28 => ready_if(bought >= CREW_EXPENSE_THRESHOLD, STARBASE_BULLETIN_29),
            _ => ready_if(sold > 250, STARBASE_BULLETIN_30),
        }
    }
}
