//! Leaving an Utwig conversation and handing over the Ultron.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey, SUPOX_SHIP, UTWIG_SHIP};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        self.api.segue(0);
        if r == BYE_NEUTRAL {
            self.api.npc(i32::from(GOODBYE_NEUTRAL));
        } else if r == BYE_AFTER_SPACE {
            self.api.npc(i32::from(GOODBYE_AFTER_SPACE));
        } else if r == BYE_BEFORE_SPACE {
            self.api.npc(i32::from(GOODBYE_BEFORE_SPACE));
        } else if r == BYE_ALLIED_HOMEWORLD {
            self.api.npc(i32::from(GOODBYE_ALLIED_HOMEWORLD));
        } else if r == BYE_BOMB {
            self.api.npc(i32::from(GOODBYE_BOMB));
        } else if r == DEMAND_BOMB {
            self.api.npc(i32::from(GUARDS_FIGHT));
            self.api.segue(1);
        } else if r == GOT_ULTRON || r == HEY_WAIT_GOT_ULTRON {
            self.show_ultron(r == GOT_ULTRON);
        } else if r == CAN_YOU_HELP {
            self.ask_for_ships();
        }
    }

    /// `trusted` is false when the player shows the Ultron to hostile Utwig.
    fn show_ultron(&mut self, trusted: bool) {
        if self.at_bomb_world() {
            self.answer_and_set(NO_ULTRON_AT_BOMB, StoryKey::REFUSED_ULTRON_AT_BOMB, 1);
            return;
        }
        self.api.npc(i32::from(if trusted {
            DONT_WANT_TO_LOOK
        } else {
            TAUNT_US_BUT_WE_LOOK
        }));
        if self.api.get(StoryKey::ULTRON_CONDITION) < 4 {
            self.reject_broken_ultron(trusted);
        } else {
            self.accept_ultron();
        }
    }

    fn reject_broken_ultron(&mut self, trusted: bool) {
        let lines = match self.api.get(StoryKey::UTWIG_INFO) {
            0 => Some((SICK_TRICK_1, TRICKED_US_1)),
            1 => Some((SICK_TRICK_2, TRICKED_US_2)),
            _ => None,
        };
        if let Some((sick_trick, tricked_us)) = lines {
            if trusted {
                self.api.npc(i32::from(sick_trick));
            } else {
                self.api.npc(i32::from(tricked_us));
                self.api.segue(1);
            }
        }
        self.api.set(StoryKey::UTWIG_INFO, 1_u8);
    }

    fn accept_ultron(&mut self) {
        self.api.npc(i32::from(HAPPY_DAYS));
        if self.api.get(StoryKey::KOHR_AH_FRENZY) != 0 {
            self.api.npc(i32::from(TOO_LATE));
        } else {
            self.api.npc(i32::from(OK_ATTACK_KOHRAH));
            self.api.event(1, 0, 0, 0, 9);
        }
        self.api.set(StoryKey::UTWIG_HAVE_ULTRON, 1_u8);
        self.api.set(StoryKey::ULTRON_CONDITION, 5_u8);
        for key in [
            StoryKey::UTWIG_VISITS,
            StoryKey::SUPOX_VISITS,
            StoryKey::UTWIG_HOME_VISITS,
            StoryKey::SUPOX_HOME_VISITS,
            StoryKey::BOMB_VISITS,
            StoryKey::SUPOX_INFO,
            StoryKey::UTWIG_INFO,
            StoryKey::SUPOX_WAR_NEWS,
            StoryKey::UTWIG_WAR_NEWS,
            StoryKey::SUPOX_HOSTILE,
            StoryKey::UTWIG_HOSTILE,
        ] {
            self.api.set(key, 0_u8);
        }
        self.api.set_allied(UTWIG_SHIP, true);
        self.api.set_allied(SUPOX_SHIP, true);
    }

    fn ask_for_ships(&mut self) {
        self.api.npc(i32::from(HOW_HELP));
        if self.api.escort_feasibility(UTWIG_SHIP) == 0 {
            self.api.npc(i32::from(DONT_NEED));
        } else {
            self.api.npc(i32::from(HAVE_4_SHIPS));
            self.api.talk_segue(!0u16);
            self.api.add_escorts(UTWIG_SHIP, 4);
        }
    }
}
