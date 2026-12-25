//! Onboard explanations and questions about the talking pet.

use super::{phrases::*, Dialogue, Handler, StoryKey, TalkpetApi};

impl<A: TalkpetApi> Dialogue<'_, A> {
    pub(crate) fn pet_device(&mut self, r: i32) {
        if r == WHATS_UP_ONBOARD {
            self.api.say_next(
                StoryKey::TALKING_PET_INFO,
                &[
                    GENERAL_INFO_ONBOARD_1,
                    GENERAL_INFO_ONBOARD_2,
                    GENERAL_INFO_ONBOARD_3,
                    GENERAL_INFO_ONBOARD_4,
                    GENERAL_INFO_ONBOARD_5,
                    GENERAL_INFO_ONBOARD_6,
                    GENERAL_INFO_ONBOARD_7,
                    GENERAL_INFO_ONBOARD_8,
                ],
            );
            self.api.disable(WHATS_UP_ONBOARD as u16);
        } else if r == ANY_SUGGESTIONS {
            self.api.say_next(
                StoryKey::TALKING_PET_SUGGESTIONS,
                &[
                    SUGGESTION_1,
                    SUGGESTION_2,
                    SUGGESTION_3,
                    SUGGESTION_4,
                    SUGGESTION_5,
                    SUGGESTION_6,
                    SUGGESTION_7,
                    SUGGESTION_8,
                ],
            );
            self.api.disable(ANY_SUGGESTIONS as u16);
        } else if r == ENOUGH_INFO {
            self.api.npc(OK_ENOUGH_INFO);
        } else if r == YOU_LIED {
            self.api.npc(SO_WHAT);
            self.api.set(StoryKey::DNYARRI_LIED, 0);
        }
        self.offer_device_topics();
    }

    fn offer_device_topics(&mut self) {
        if self.api.get(StoryKey::SHIP_TO_COMPEL) != 0 {
            self.api
                .response(COMPEL_THAT_SHIP as u16, Handler::ExitConversation, &[]);
        }
        if self.api.enabled(WHATS_UP_ONBOARD as u16) {
            self.api
                .response(WHATS_UP_ONBOARD as u16, Handler::PetDevice, &[]);
        }
        if self.api.enabled(ANY_SUGGESTIONS as u16) {
            self.api
                .response(ANY_SUGGESTIONS as u16, Handler::PetDevice, &[]);
        }
        self.api
            .response(ABOUT_YOUR_RACE as u16, Handler::PetInfo, &[]);
        if self.api.get(StoryKey::DNYARRI_LIED) != 0
            && self.api.get(StoryKey::LEARNED_TALKING_PET) != 0
        {
            self.api.response(YOU_LIED as u16, Handler::PetDevice, &[]);
        }
        self.api
            .response(BYE_ONBOARD as u16, Handler::ExitConversation, &[]);
    }
}
