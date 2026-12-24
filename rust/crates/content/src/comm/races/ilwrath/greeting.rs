//! How the Ilwrath open a conversation, and talk in open space.

use super::{phrases::*, Dialogue, EncounterApi, Handler, StoryKey};

impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if self.api.get(StoryKey::PROBE_ILWRATH_ENCOUNTER) != 0 {
            self.api.npc(i32::from(SEND_MESSAGE));
            self.offer_combat(&[
                WHERE_YOU_COME_FROM,
                IT_WILL_BE_A_PLEASURE,
                SURRENDER,
                BE_REASONABLE,
            ]);
            return;
        }
        let place = self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA);
        if place & (1 << 7) != 0 {
            self.ilwrath_home(0);
        } else if place & (1 << 6) != 0 {
            self.api.say_next(
                StoryKey::ILWRATH_CHMMR_VISITS,
                &[INIT_CHMMR_HELLO, SUBSEQUENT_CHMMR_HELLO],
            );
            self.offer_combat(&[WHATS_UP, BYE]);
        } else if place & (1 << 5) != 0 {
            let line = self.thraddash_war_line(BIG_FUN, FAST_AS_CAN);
            self.api.npc(i32::from(line.unwrap_or(JUST_GRUNTS)));
            self.api.segue(0);
        } else if place & (1 << 4) != 0 {
            self.gods_speak(0);
        } else {
            self.api.segue(0);
            match self.thraddash_war_line(HAPPY_FIGHTING_THRADDASH, ON_WAY_TO_THRADDASH) {
                Some(line) => self.api.npc(i32::from(line)),
                None => self.ilwrath_space(0),
            }
        }
    }

    /// The line for the war the player tricked them into, if there is one.
    pub(super) fn thraddash_war_line(&self, fighting: u16, on_the_way: u16) -> Option<u16> {
        if self.api.get(StoryKey::ILWRATH_FIGHT_THRADDASH) != 0 {
            Some(fighting)
        } else if self.api.get(StoryKey::ILWRATH_DECEIVED) != 0 {
            Some(on_the_way)
        } else {
            None
        }
    }

    pub(crate) fn ilwrath_space(&mut self, r: u16) {
        if r == 0 {
            self.api.say_next(
                StoryKey::ILWRATH_VISITS,
                &[
                    INIT_HELLO_SPACE,
                    SUBSEQUENT_HELLO_SPACE_1,
                    SUBSEQUENT_HELLO_SPACE_2,
                    SUBSEQUENT_HELLO_SPACE_3,
                    SUBSEQUENT_HELLO_SPACE_4,
                ],
            );
        }
        let whats_up = [
            WHATS_UP_SPACE_1,
            WHATS_UP_SPACE_2,
            WHATS_UP_SPACE_3,
            WHATS_UP_SPACE_4,
            WHATS_UP_SPACE_5,
        ];
        let told = usize::from(self.api.get(StoryKey::ILWRATH_INFO));
        if let Some(&question) = whats_up.get(told) {
            self.offer_combat(&[question]);
        }
        self.offer_combat(&[YOU_ARE_WEAK, SLAY_BY_THOUSANDS, EASE_UP, BYE_SPACE]);
    }

    pub(super) fn offer_combat(&mut self, responses: &[u16]) {
        for &response in responses {
            self.api
                .response(response, Handler::CombatIsInevitable, &[]);
        }
    }
}
