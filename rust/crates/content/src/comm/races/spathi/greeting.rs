//! How the Spathi open a conversation.

use super::{phrases::*, Dialogue, EncounterApi, Handler, StoryKey, GOOD_GUY, SPATHI_SHIP};

impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        let manner: u8 = self.api.get(StoryKey::SPATHI_MANNER);
        if self.api.get(StoryKey::FOUND_PLUTO_SPATHI) == 1 {
            self.session.refusals = 0;
            self.api.npc(i32::from(SORRY_ABOUT_THAT));
            if self.api.get(StoryKey::SPATHI_HOME_VISITS) == 7 {
                self.api.set(StoryKey::KNOW_SPATHI_PASSWORD, 0_u8);
                self.api.set(StoryKey::SPATHI_HOME_VISITS, 0_u8);
            }
            self.api.response(IDENTIFY, Handler::SpathiMustGrovel, &[]);
            self.api.response(HI_THERE, Handler::SpathiOnPluto, &[]);
            self.api.response(DONT_KILL, Handler::SpathiOnPluto, &[]);
            self.api
                .response(WE_FIGHT_1, Handler::ExitConversation, &[]);
        } else if manner == 2 {
            self.api.npc(i32::from(HATE_YOU_FOREVER_SPACE));
            self.api.segue(1);
        } else if manner == 1 {
            self.api.say_next(
                StoryKey::SPATHI_VISITS,
                &[INIT_ANGRY_HELLO_SPACE, SUBSEQUENT_ANGRY_HELLO_SPACE],
            );
            self.api
                .response(GIVE_INFO_SPACE, Handler::ExitConversation, &[]);
            self.api
                .response(WE_SORRY_SPACE, Handler::ExitConversation, &[]);
            self.api
                .response(WE_FIGHT_AGAIN_SPACE, Handler::ExitConversation, &[]);
            self.api
                .response(BYE_ANGRY_SPACE, Handler::ExitConversation, &[]);
        } else if self.api.alliance(SPATHI_SHIP) == GOOD_GUY {
            self.spathi_allies(0_u16);
        } else if self.api.get(StoryKey::SPATHI_QUEST) != 0 {
            self.spathi_friendly(0_u16);
        } else {
            self.spathi_neutral(0_u16);
        }
    }
}
