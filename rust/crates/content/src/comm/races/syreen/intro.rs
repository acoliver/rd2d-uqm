//! How the Syreen open a conversation.

use super::{phrases::*, Dialogue, Handler, StoryKey, SyreenApi};
use crate::comm::races::script::{Name, TextFragment};

impl<A: SyreenApi> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if self.api.activity() as u8 == 5 {
            self.api.npc(OUT_TAKES);
            self.api.segue(0);
            return;
        }
        let visits = self.api.get(StoryKey::SYREEN_HOME_VISITS);
        let next = if self.api.get(StoryKey::MYCON_KNOW_AMBUSH) != 0 {
            self.greet_after_ambush(visits)
        } else if self.api.get(StoryKey::MYCON_AMBUSH) != 0 {
            let next = self.api.say_numbered(visits, &[READY_FOR_AMBUSH]);
            self.ambush_ready(0);
            next
        } else if self.api.get(StoryKey::SYREEN_KNOW_ABOUT_MYCON) == 0 {
            self.greet_before_ambush(visits)
        } else if self.api.get(StoryKey::SHIP_VAULT_UNLOCKED) != 0 {
            self.plan_ambush(0);
            0
        } else {
            let next = self
                .api
                .say_numbered(visits, &[FOUND_VAULT_YET_1, FOUND_VAULT_YET_2]);
            self.syreen_vault(0);
            next
        };
        self.api.set(StoryKey::SYREEN_HOME_VISITS, next);
    }

    fn greet_after_ambush(&mut self, visits: u8) -> u8 {
        let next = self.api.say_numbered(
            visits,
            &[
                HELLO_AFTER_AMBUSH_1,
                HELLO_AFTER_AMBUSH_2,
                HELLO_AFTER_AMBUSH_3,
                HELLO_AFTER_AMBUSH_3,
            ],
        );
        if visits == 0 {
            self.api
                .set_allied((uqm_engine::species::ship::SYREEN_SHIP as i32) as u16, true);
        }
        self.after_ambush(0);
        next
    }

    fn greet_before_ambush(&mut self, visits: u8) -> u8 {
        let next = self.api.say_numbered(
            visits,
            &[
                HELLO_BEFORE_AMBUSH_1,
                HELLO_BEFORE_AMBUSH_2,
                HELLO_BEFORE_AMBUSH_3,
                HELLO_BEFORE_AMBUSH_4,
            ],
        );
        if next > 1 {
            self.normal_syreen(0);
        } else {
            self.offer_introductions();
        }
        next
    }

    fn offer_introductions(&mut self) {
        let vindicator = [
            TextFragment::phrase(WE_ARE_VINDICATOR0 as u16),
            TextFragment::Name(Name::Commander),
            TextFragment::phrase(WE_ARE_VINDICATOR1 as u16),
            TextFragment::Name(Name::Ship),
            TextFragment::phrase(WE_ARE_VINDICATOR2 as u16),
        ];
        let introductions: [(i32, &[TextFragment]); 4] = [
            (WE_ARE_VICE_SQUAD, &[]),
            (WE_ARE_THE_ONE_FOR_YOU_BABY, &[]),
            (WE_ARE_VINDICATOR0, &vindicator),
            (WE_ARE_IMPRESSED, &[]),
        ];
        for (introduction, fragments) in introductions {
            self.api
                .response(introduction as u16, Handler::InitialSyreen, fragments);
        }
    }
}
