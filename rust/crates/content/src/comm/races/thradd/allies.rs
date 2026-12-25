//! Thraddash allied conversations.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn thradd_allies(&mut self, r: u16) {
        if r == WHY_YOU_HERE_ALLY {
            self.api.npc(i32::from(GUARDING_HELIX_ALLY));
            self.api.disable(WHY_YOU_HERE_ALLY);
        } else if r == WHATS_HELIX_ALLY {
            self.api.npc(i32::from(HELIX_IS_ALLY));
            self.api.disable(WHATS_HELIX_ALLY);
        } else if r == WHATS_UP_ALLY {
            self.api.say_next(
                StoryKey::THRADD_INFO,
                &[
                    GENERAL_INFO_ALLY_1,
                    GENERAL_INFO_ALLY_2,
                    GENERAL_INFO_ALLY_3,
                    GENERAL_INFO_ALLY_4,
                ],
            );
            self.api.disable(WHATS_UP_ALLY);
        } else if r == HOW_GOES_CULTURE {
            self.explain_thraddash_culture();
        }
        self.offer_allied_topics();
    }

    fn explain_thraddash_culture(&mut self) {
        let manner = self.api.get(StoryKey::THRADD_DEMEANOR);
        let line = match (manner & 3, manner & !3) {
            (0, 0) => CONTEMP_GOES_1,
            (0, _) => CONTEMP_GOES_2,
            (1, 0) => FRIENDLY_GOES_1,
            (1, _) => FRIENDLY_GOES_2,
            (2, 0) => WACKY_GOES_1,
            (2, _) => WACKY_GOES_2,
            (3, 0) => LIKE_YOU_GOES_1,
            (3, _) => LIKE_YOU_GOES_2,
            _ => return,
        };
        self.api.npc(i32::from(line));
        self.api.set(StoryKey::THRADD_DEMEANOR, manner | 4);
        self.api.disable(HOW_GOES_CULTURE);
    }

    fn offer_allied_topics(&mut self) {
        if (i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 6)) != 0 {
            self.offer_helix_topics();
        }
        if self.api.enabled(WHATS_UP_ALLY) {
            self.api.response(WHATS_UP_ALLY, Handler::ThraddAllies, &[]);
        }
        if self.api.enabled(HOW_GOES_CULTURE) {
            self.api
                .response(HOW_GOES_CULTURE, Handler::ThraddAllies, &[]);
        }
        self.api.response(BYE_ALLY, Handler::ExitConversation, &[]);
    }

    fn offer_helix_topics(&mut self) {
        if self.api.enabled(WHY_YOU_HERE_ALLY) {
            self.api
                .response(WHY_YOU_HERE_ALLY, Handler::ThraddAllies, &[]);
        } else {
            if self.api.enabled(WHATS_HELIX_ALLY) {
                self.api
                    .response(WHATS_HELIX_ALLY, Handler::ThraddAllies, &[]);
            }
            self.api
                .response(MAY_I_LAND, Handler::ExitConversation, &[]);
        }
    }
}
