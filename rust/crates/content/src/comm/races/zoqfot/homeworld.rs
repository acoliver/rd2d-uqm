//! Conversations at the Zoq-Fot-Pik homeworld.

use super::{phrases::*, Dialogue, Handler, StoryKey, ZoqApi, ZOQFOTPIK_SHIP};

const GENERAL_INFO_1: &[u16] = &[
    GENERAL_INFO_10,
    GENERAL_INFO_11,
    GENERAL_INFO_12,
    GENERAL_INFO_13,
];
const GENERAL_INFO_2: &[u16] = &[
    GENERAL_INFO_20,
    GENERAL_INFO_21,
    GENERAL_INFO_22,
    GENERAL_INFO_23,
    GENERAL_INFO_24,
    GENERAL_INFO_25,
    GENERAL_INFO_26,
    GENERAL_INFO_27,
];
const GENERAL_INFO_3: &[u16] = &[
    GENERAL_INFO_30,
    GENERAL_INFO_31,
    GENERAL_INFO_32,
    GENERAL_INFO_33,
    GENERAL_INFO_34,
    GENERAL_INFO_35,
];
const GENERAL_INFO_4: &[u16] = &[
    GENERAL_INFO_40,
    GENERAL_INFO_41,
    GENERAL_INFO_42,
    GENERAL_INFO_43,
    GENERAL_INFO_44,
    GENERAL_INFO_45,
    GENERAL_INFO_46,
    GENERAL_INFO_47,
    GENERAL_INFO_48,
    GENERAL_INFO_49,
    GENERAL_INFO_410,
    GENERAL_INFO_411,
];
const GOOD: &[u16] = &[
    GOOD0, GOOD1, GOOD2, GOOD3, GOOD4, GOOD5, GOOD6, GOOD7, GOOD8, GOOD9,
];

impl<A: ZoqApi> Dialogue<'_, A> {
    pub(crate) fn zoq_fot_home(&mut self, r: u16) {
        match r {
            WHATS_UP_HOMEWORLD => {
                let visits = self.api.get(StoryKey::ZOQFOT_INFO);
                let next = self.exchange_numbered(
                    visits,
                    &[
                        GENERAL_INFO_1,
                        GENERAL_INFO_2,
                        GENERAL_INFO_3,
                        GENERAL_INFO_4,
                    ],
                );
                self.api.set(StoryKey::ZOQFOT_INFO, next);
                self.api.disable(WHATS_UP_HOMEWORLD);
            }
            ANY_WAR_NEWS => self.tell_war_news(),
            I_WANT_ALLIANCE => {
                self.exchange(GOOD);
                self.join_alliance();
            }
            ENOUGH_INFO => self.exchange(&[OK_ENOUGH_INFO]),
            _ => {}
        }
        self.offer_enabled(&[WHATS_UP_HOMEWORLD, ANY_WAR_NEWS], Handler::ZoqFotHome);
        if self.api.alliance(ZOQFOTPIK_SHIP) != 1 {
            self.api.response(I_WANT_ALLIANCE, Handler::ZoqFotHome, &[]);
        } else if self.api.enabled(WANT_SPECIFIC_INFO) {
            self.api
                .response(WANT_SPECIFIC_INFO, Handler::ZoqFotInfo, &[]);
        }
        self.api
            .response(BYE_HOMEWORLD, Handler::ExitConversation, &[]);
    }
}
