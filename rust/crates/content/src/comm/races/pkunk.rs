//! Pkunk dialogue, ported from pkunkc.c.

pub(crate) use super::script::{Name, StoryKey, TextFragment};
mod greeting;
mod homeworld;
mod phrases;
mod space;
use phrases::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    ExitConversation,
    PkunkAngry,
    DiscussConquer,
    OfferAlliance,
    AboutPkunk,
    AboutIlwrath,
    PkunkHome,
    PkunkFriendlySpace,
    PkunkNeutralSpace,
    PkunkMigrate,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}
pub mod api;
pub(crate) use api::PkunkApi;
impl<A: PkunkApi> Dialogue<'_, A> {
    pub fn handle(&mut self, h: Handler, r: u16) {
        match h {
            Handler::ExitConversation => self.exit_conversation(r),
            Handler::PkunkAngry => self.pkunk_angry(r),
            Handler::DiscussConquer => self.discuss_conquer(r),
            Handler::OfferAlliance => self.offer_alliance(r),
            Handler::AboutPkunk => self.about_pkunk(r),
            Handler::AboutIlwrath => self.about_ilwrath(r),
            Handler::PkunkHome => self.pkunk_home(r),
            Handler::PkunkFriendlySpace => self.pkunk_friendly_space(r),
            Handler::PkunkNeutralSpace => self.pkunk_neutral_space(r),
            Handler::PkunkMigrate => self.pkunk_migrate(r),
        }
    }
    pub(crate) fn ships_ready(&mut self) -> bool {
        let (year, month, day) = self.api.date();
        self.api.get(StoryKey::PKUNK_MANNER) == 3
            && (i32::from(year) - 2155, month, day)
                >= (
                    i32::from(self.api.get(StoryKey::PKUNK_SHIP_YEAR)),
                    u16::from(self.api.get(StoryKey::PKUNK_SHIP_MONTH)),
                    u16::from(self.api.get(StoryKey::PKUNK_SHIP_DAY)),
                )
    }
    pub(crate) fn prepare_ship(&mut self) {
        if self.api.gift_ships() != 0 {
            let (year, month, day) = self.api.date();
            self.api.set(StoryKey::PKUNK_SHIP_MONTH, month as u8);
            self.api.set(StoryKey::PKUNK_SHIP_DAY, day.min(28) as u8);
            self.api.set(
                StoryKey::PKUNK_SHIP_YEAR,
                (year.wrapping_sub(2155) as u8).wrapping_add(1),
            );
        }
    }
    /// Say the line for this visit and return the next count. The last line
    /// repeats, and a count past it says nothing.
    fn say_numbered(&mut self, visits: u8, lines: &[u16]) -> u8 {
        let Some(&line) = lines.get(usize::from(visits)) else {
            return visits.wrapping_add(1);
        };
        self.api.npc(i32::from(line));
        if usize::from(visits) + 1 == lines.len() {
            visits
        } else {
            visits + 1
        }
    }
    fn say_next(&mut self, counter: StoryKey, lines: &[u16]) {
        let visits = self.api.get(counter);
        let next = self.say_numbered(visits, lines);
        self.api.set(counter, next);
    }
    pub(crate) fn exit_conversation(&mut self, r: u16) {
        self.api.segue(0_u32);
        if r == FRIENDLY_BYE_SPACE {
            self.api.npc(i32::from(FRIENDLY_GOODBYE_SPACE));
        } else if r == NEUTRAL_BYE_SPACE {
            self.api.npc(i32::from(NEUTRAL_GOODBYE_SPACE));
        } else if r == BYE_ANGRY {
            self.api.npc(i32::from(GOODBYE_ANGRY));
        } else if r == BYE_FRIENDLY {
            self.api.npc(i32::from(GOODBYE_FRIENDLY));
        } else if (r == WE_HERE_TO_HELP) || (r == WE_NEED_HELP) {
            self.accept_alliance(r);
        } else if r == TRY_TO_BE_NICER {
            self.api.npc(i32::from(CANT_ASK_FOR_MORE));
            self.api.npc(i32::from(VISIT_OUR_HOMEWORLD));
            self.api.set(StoryKey::PKUNK_MANNER, 3_u8);
            self.api.set(StoryKey::PKUNK_VISITS, 0_u8);
            self.api.set(StoryKey::PKUNK_HOME_VISITS, 0_u8);
            self.api.set(StoryKey::PKUNK_INFO, 0_u8);
        } else if (r == MUST_CONQUER) || (r == OBEY) {
            if r == OBEY {
                self.api.npc(i32::from(NO_OBEY));
            } else {
                self.api.npc(i32::from(BAD_IDEA));
                self.api.set(StoryKey::PKUNK_MANNER, 2_u8);
            }
            self.api.segue(1_u32);
        } else if r == DIE_IDIOT_FOOLS {
            self.api.npc(i32::from(VERY_WELL));
            self.api.segue(1_u32);
        } else if r == SUIT_YOURSELF {
            self.api.npc(i32::from(GOODBYE_MIGRATION));
        } else {
            self.judge_migration_reason(r);
        }
    }
    fn accept_alliance(&mut self, r: u16) {
        if r == WE_HERE_TO_HELP {
            self.api.npc(i32::from(NEED_HELP));
        } else {
            self.api.npc(i32::from(GIVE_HELP));
        }
        self.api.npc(i32::from(ALMOST_ALLIANCE));
        self.api.set(StoryKey::PKUNK_MANNER, 3_u8);
        self.api.set(StoryKey::PKUNK_VISITS, 0_u8);
        self.api.set(StoryKey::PKUNK_HOME_VISITS, 0_u8);
        self.api.set(StoryKey::PKUNK_INFO, 0_u8);
        self.api.event(1, 6_u16, 0_u16, 0_u16, 4_u8);
        if i32::from(
            self.api
                .escort_feasibility((uqm_engine::species::ship::PKUNK_SHIP) as u16),
        ) == 0
        {
            self.api.npc(i32::from(INIT_NO_ROOM));
        } else {
            self.api.npc(i32::from(INIT_SHIP_GIFT));
            self.api.talk_segue(!0_u16);
            self.prepare_ship();
        }
    }
    fn judge_migration_reason(&mut self, r: u16) {
        let mut reason_mask: u8;
        reason_mask = self.api.get(StoryKey::PKUNK_REASONS);
        if r == GOOD_REASON_1 {
            self.api.npc(i32::from(WE_GO_HOME_1));
            reason_mask |= (1 << 0) as u8;
            self.api.event(1, 0_u16, 0_u16, 0_u16, 4_u8);
        } else if r == GOOD_REASON_2 {
            self.api.npc(i32::from(WE_GO_HOME_2));
            reason_mask |= (1 << 1) as u8;
            self.api.event(1, 0_u16, 0_u16, 0_u16, 4_u8);
        } else if r == BAD_REASON_1 {
            self.api.npc(i32::from(NO_GO_HOME_1));
            reason_mask |= (1 << 2) as u8;
        } else if r == BAD_REASON_2 {
            self.api.npc(i32::from(NO_GO_HOME_2));
            reason_mask |= (1 << 3) as u8;
        }
        self.api.set(StoryKey::PKUNK_REASONS, reason_mask);
    }
    pub(crate) fn pkunk_angry(&mut self, r: u16) {
        if r == WHY_INSULTS {
            self.api.npc(i32::from(RELEASE_TENSION));
            self.api.disable(WHY_INSULTS);
        } else if r == WHAT_ABOUT_YOU {
            self.api.npc(i32::from(ABOUT_US));
            self.api.disable(WHAT_ABOUT_YOU);
        } else if r == SHOULD_BE_FRIENDS {
            self.api.npc(i32::from(YES_FRIENDS));
            self.api.disable(SHOULD_BE_FRIENDS);
        }
        if self.api.enabled(SHOULD_BE_FRIENDS) {
            self.api
                .response(SHOULD_BE_FRIENDS, Handler::PkunkAngry, &[]);
        } else {
            if (i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7)) != 0 {
                self.api.response(TRY_TO_BE_NICER, Handler::PkunkHome, &[]);
            } else {
                self.api
                    .response(TRY_TO_BE_NICER, Handler::ExitConversation, &[]);
            }
        }
        self.api
            .response(DIE_IDIOT_FOOLS, Handler::ExitConversation, &[]);
        if self.api.enabled(WHY_INSULTS) {
            self.api.response(WHY_INSULTS, Handler::PkunkAngry, &[]);
        }
        if self.api.enabled(WHAT_ABOUT_YOU) {
            self.api.response(WHAT_ABOUT_YOU, Handler::PkunkAngry, &[]);
        }
        self.api.response(BYE_ANGRY, Handler::ExitConversation, &[]);
    }
    pub fn post_pkunk_enc(&mut self) {
        let manner: u8;
        if ((self.api.get_segue()) as i32 == 1)
            && (i32::from({
                manner = self.api.get(StoryKey::PKUNK_MANNER);
                manner
            }) != 2)
        {
            self.api.set(StoryKey::PKUNK_MANNER, 1_u8);
            if i32::from(manner) != 1 {
                self.api.set(StoryKey::PKUNK_VISITS, 0_u8);
                self.api.set(StoryKey::PKUNK_HOME_VISITS, 0_u8);
            }
        }
    }
    pub fn initialize(&mut self) {
        if (i32::from(self.api.get(StoryKey::PKUNK_MANNER)) == 3)
            || (i32::from((self.api.activity()) as u8) == 5)
        {
            self.api.segue(0_u32);
        } else {
            self.api.segue(1_u32);
        }
    }
}

#[cfg(test)]
mod tests;

pub mod descriptor;
