//! Conversations with Spathi ships in space.

use super::{phrases::*, Dialogue, EncounterApi, Handler, StoryKey};

impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn spathi_allies(&mut self, r: u16) {
        if r == 0 {
            self.api.say_next(
                StoryKey::SPATHI_VISITS,
                &[INIT_ALLIED_HELLO_SPACE, SUBSEQUENT_ALLIED_HELLO_SPACE],
            );
        } else if r == WHATS_UP_SPACE_2 {
            self.api.npc(i32::from(GENERAL_INFO_SPACE_2));
            self.api.disable(WHATS_UP_SPACE_2);
        } else if r == GIVE_US_INFO_FROM_SPACE {
            self.api.npc(i32::from(GET_INFO_FROM_SPATHIWA));
            self.api.disable(GIVE_US_INFO_FROM_SPACE);
        } else if r == GIVE_US_RESOURCES_SPACE {
            self.api.npc(i32::from(GET_RESOURCES_FROM_SPATHIWA));
            self.api.disable(GIVE_US_RESOURCES_SPACE);
        } else if r == WHAT_DO_FOR_FUN {
            self.api.npc(i32::from(DO_THIS_FOR_FUN));
            self.api.disable(WHAT_DO_FOR_FUN);
        }
        if self.api.enabled(WHATS_UP_SPACE_2) {
            self.api
                .response(WHATS_UP_SPACE_2, Handler::SpathiAllies, &[]);
        }
        if self.api.enabled(GIVE_US_INFO_FROM_SPACE) {
            self.api
                .response(GIVE_US_INFO_FROM_SPACE, Handler::SpathiAllies, &[]);
        }
        if self.api.enabled(GIVE_US_RESOURCES_SPACE) {
            self.api
                .response(GIVE_US_RESOURCES_SPACE, Handler::SpathiAllies, &[]);
        }
        if self.api.enabled(WHAT_DO_FOR_FUN) {
            self.api
                .response(WHAT_DO_FOR_FUN, Handler::SpathiAllies, &[]);
        }
        self.api
            .response(BYE_ALLY_SPACE, Handler::ExitConversation, &[]);
    }

    pub(crate) fn spathi_friendly(&mut self, r: u16) {
        if r == 0 {
            self.api.say_next(
                StoryKey::SPATHI_VISITS,
                &[INIT_FRIENDLY_HELLO_SPACE, SUBSEQUENT_FRIENDLY_HELLO_SPACE],
            );
        } else if r == SINCE_FRIENDLY_GIVE_STUFF {
            self.api.npc(i32::from(GIVE_ADVICE));
            self.api.disable(SINCE_FRIENDLY_GIVE_STUFF);
        } else if r == WHATS_UP_SPACE_1 {
            self.api.npc(i32::from(GENERAL_INFO_SPACE_1));
            self.api.disable(WHATS_UP_SPACE_1);
        }
        if self.api.enabled(WHATS_UP_SPACE_1) {
            self.api
                .response(WHATS_UP_SPACE_1, Handler::SpathiFriendly, &[]);
        }
        if self.api.enabled(SINCE_FRIENDLY_GIVE_STUFF) {
            self.api
                .response(SINCE_FRIENDLY_GIVE_STUFF, Handler::SpathiFriendly, &[]);
        }
        self.api
            .response(BYE_FRIENDLY_SPACE, Handler::ExitConversation, &[]);
    }

    pub(crate) fn spathi_befriend(&mut self, r: u16) {
        let mut info_left: bool;
        let mut last_stack: u8;
        let mut p_str: [u16; 2] = [0; 2];
        info_left = false;
        last_stack = 0;
        p_str[1] = 0;
        p_str[0] = p_str[1];
        if r == COME_IN_PEACE {
            self.api.npc(i32::from(AGAINST_NATURE));
        } else if r == LOOKING_FOR_A_FEW_GOOD_SQUIDS {
            self.api.npc(i32::from(URQUAN_SLAVES));
            self.api.disable(LOOKING_FOR_A_FEW_GOOD_SQUIDS);
        } else if r == WHY_SLAVES {
            self.api.npc(i32::from(UMGAH_TRICK));
            self.api.disable(WHY_SLAVES);
        } else if r == TELL_US_ABOUT_YOU {
            self.api.npc(i32::from(ABOUT_US));
            self.api.disable(TELL_US_ABOUT_YOU);
            last_stack = 1;
        } else if r == WHAT_YOU_REALLY_WANT {
            self.api.npc(i32::from(WANT_THIS));
            self.api.disable(WHAT_YOU_REALLY_WANT);
        } else if r == HOW_ABOUT_ALLIANCE {
            self.api.npc(i32::from(SURE));
            self.api.disable(HOW_ABOUT_ALLIANCE);
        }
        if self.api.enabled(LOOKING_FOR_A_FEW_GOOD_SQUIDS) {
            p_str[0] = LOOKING_FOR_A_FEW_GOOD_SQUIDS;
        } else if self.api.enabled(WHY_SLAVES) {
            p_str[0] = WHY_SLAVES;
        }
        if self.api.enabled(TELL_US_ABOUT_YOU) {
            p_str[1] = TELL_US_ABOUT_YOU;
        } else if self.api.enabled(WHAT_YOU_REALLY_WANT) {
            p_str[1] = WHAT_YOU_REALLY_WANT;
        }
        if p_str[last_stack as usize] != 0 {
            info_left = true;
            self.api
                .response(p_str[last_stack as usize], Handler::SpathiBefriend, &[]);
        }
        last_stack ^= 1;
        if p_str[last_stack as usize] != 0 {
            info_left = true;
            self.api
                .response(p_str[last_stack as usize], Handler::SpathiBefriend, &[]);
        }
        if self.api.enabled(HOW_ABOUT_ALLIANCE) {
            info_left = true;
            self.api
                .response(HOW_ABOUT_ALLIANCE, Handler::SpathiBefriend, &[]);
        }
        if !(info_left) {
            self.api.set(StoryKey::SPATHI_STACK1, 1_u8);
            self.spathi_neutral(r);
        }
    }

    pub(crate) fn spathi_antagonize(&mut self, r: u16) {
        if r == PREPARE_TO_DIE {
            self.api.npc(i32::from(ALWAYS_PREPARED));
            self.api.set(StoryKey::SPATHI_STACK2, 1_u8);
        } else if r == HEARD_YOURE_COWARDS {
            self.api.npc(i32::from(DARN_TOOTIN));
            self.api.disable(HEARD_YOURE_COWARDS);
        } else if r == WANNA_FIGHT {
            self.api.npc(i32::from(YES_WE_DO));
            self.api.disable(WANNA_FIGHT);
        } else if r == SO_LETS_FIGHT {
            self.api.npc(i32::from(OK_LETS_FIGHT));
            self.api.disable(SO_LETS_FIGHT);
        } else if r == SO_LETS_FIGHT_ALREADY {
            self.api.npc(i32::from(DONT_REALLY_WANT_TO_FIGHT));
            self.api.disable(SO_LETS_FIGHT_ALREADY);
        }
        if self.api.enabled(WANNA_FIGHT) {
            self.api
                .response(WANNA_FIGHT, Handler::SpathiAntagonize, &[]);
        } else if self.api.enabled(SO_LETS_FIGHT) {
            self.api
                .response(SO_LETS_FIGHT, Handler::SpathiAntagonize, &[]);
        } else if self.api.enabled(SO_LETS_FIGHT_ALREADY) {
            self.api
                .response(SO_LETS_FIGHT_ALREADY, Handler::SpathiAntagonize, &[]);
        }
        if self.api.enabled(HEARD_YOURE_COWARDS) {
            self.api
                .response(HEARD_YOURE_COWARDS, Handler::SpathiAntagonize, &[]);
        }
        self.api
            .response(ATTACK_YOU_NOW, Handler::ExitConversation, &[]);
    }

    pub(crate) fn spathi_neutral(&mut self, r: u16) {
        if r == 0 {
            self.api.say_next(
                StoryKey::SPATHI_VISITS,
                &[INIT_NEUTRAL_HELLO_SPACE, SUBSEQUENT_NEUTRAL_HELLO_SPACE],
            );
        } else if r == LOOK_WEIRD {
            self.api.npc(i32::from(YOU_LOOK_WEIRD));
            self.api.set(StoryKey::SPATHI_STACK0, 1_u8);
        } else if r == NO_LOOK_REALLY_WEIRD {
            self.api.npc(i32::from(NO_YOU_LOOK_REALLY_WEIRD));
            self.api.set(StoryKey::SPATHI_STACK0, 2_u8);
        }
        match self.api.get(StoryKey::SPATHI_STACK0) {
            0 => {
                self.api.response(LOOK_WEIRD, Handler::SpathiNeutral, &[]);
            }
            1 => {
                self.api
                    .response(NO_LOOK_REALLY_WEIRD, Handler::SpathiNeutral, &[]);
            }
            _ => {}
        }
        if self.api.get(StoryKey::SPATHI_STACK1) == 0 {
            self.api
                .response(COME_IN_PEACE, Handler::SpathiBefriend, &[]);
        }
        if self.api.get(StoryKey::SPATHI_STACK2) == 0 {
            self.api
                .response(PREPARE_TO_DIE, Handler::SpathiAntagonize, &[]);
        } else {
            self.api
                .response(ATTACK_YOU_NOW, Handler::ExitConversation, &[]);
        }
        self.api
            .response(PART_IN_PEACE, Handler::ExitConversation, &[]);
    }
}
