//! The first talk, where the Zoq-Fot-Pik explain who they are.

use super::{phrases::*, Dialogue, Handler, StoryKey, ZoqApi};
use crate::comm::races::script::{Name, TextFragment};

const HE_IS: &[u16] = &[
    HE_IS0, HE_IS1, HE_IS2, HE_IS3, HE_IS4, HE_IS5, HE_IS6, HE_IS7,
];
const TOLD_YOU: &[u16] = &[
    TOLD_YOU0, TOLD_YOU1, TOLD_YOU2, TOLD_YOU3, TOLD_YOU4, TOLD_YOU5, TOLD_YOU6, TOLD_YOU7,
];
const WE_GLAD: &[u16] = &[WE_GLAD0, WE_GLAD1, WE_GLAD2, WE_GLAD3, WE_GLAD4, WE_GLAD5];
const YEARS_AGO: &[u16] = &[
    YEARS_AGO0,
    YEARS_AGO1,
    YEARS_AGO2,
    YEARS_AGO3,
    YEARS_AGO4,
    YEARS_AGO5,
    YEARS_AGO6,
    YEARS_AGO7,
    YEARS_AGO8,
    YEARS_AGO9,
    YEARS_AGO10,
    YEARS_AGO11,
    YEARS_AGO12,
    YEARS_AGO13,
];
const TRAVELED_FAR: &[u16] = &[
    TRAVELED_FAR0,
    TRAVELED_FAR1,
    TRAVELED_FAR2,
    TRAVELED_FAR3,
    TRAVELED_FAR4,
    TRAVELED_FAR5,
];
const UNDER_ATTACK: &[u16] = &[
    UNDER_ATTACK0,
    UNDER_ATTACK1,
    UNDER_ATTACK2,
    UNDER_ATTACK3,
    UNDER_ATTACK4,
    UNDER_ATTACK5,
    UNDER_ATTACK6,
    UNDER_ATTACK7,
    UNDER_ATTACK8,
    UNDER_ATTACK9,
    UNDER_ATTACK10,
    UNDER_ATTACK11,
];
const NOT_HELPFUL: &[u16] = &[
    NOT_HELPFUL0,
    NOT_HELPFUL1,
    NOT_HELPFUL2,
    NOT_HELPFUL3,
    NOT_HELPFUL4,
    NOT_HELPFUL5,
];
const LOOK_LIKE: &[u16] = &[LOOK_LIKE0, LOOK_LIKE1, LOOK_LIKE2, LOOK_LIKE3];

impl<A: ZoqApi> Dialogue<'_, A> {
    pub(crate) fn aquaint_zoq_fot(&mut self, r: u16) {
        let answer = match r {
            WHICH_FOT => Some(HE_IS),
            QUIET_TOADIES => Some(TOLD_YOU),
            _ => None,
        };
        self.answer_once(r, answer);
        if self.api.enabled(WHICH_FOT) {
            self.api.response(WHICH_FOT, Handler::AquaintZoqFot, &[]);
        }
        if self.api.enabled(WE_ARE_VINDICATOR0) {
            let mut fragments = vec![TextFragment::phrase(WE_ARE_VINDICATOR0)];
            fragments.extend(self.api.alliance_fragments(NAME_1));
            fragments.push(TextFragment::phrase(WE_ARE_VINDICATOR1));
            fragments.push(TextFragment::Name(Name::Ship));
            fragments.push(TextFragment::phrase(WE_ARE_VINDICATOR2));
            self.api
                .response(WE_ARE_VINDICATOR0, Handler::ZoqFotIntro, &fragments);
        }
        if self.api.enabled(QUIET_TOADIES) {
            self.api
                .response(QUIET_TOADIES, Handler::AquaintZoqFot, &[]);
        }
        self.api
            .response(ALL_VERY_INTERESTING, Handler::ExitConversation, &[]);
        self.api
            .response(VALUABLE_INFO, Handler::ExitConversation, &[]);
    }

    pub(crate) fn zoq_fot_intro(&mut self, r: u16) {
        let answer = match r {
            WE_ARE_VINDICATOR0 => Some(WE_GLAD),
            YOUR_RACE => Some(YEARS_AGO),
            WHERE_FROM => Some(TRAVELED_FAR),
            WHAT_EMERGENCY => Some(UNDER_ATTACK),
            TOUGH_LUCK => Some(NOT_HELPFUL),
            WHAT_LOOK_LIKE => Some(LOOK_LIKE),
            _ => None,
        };
        self.answer_once(r, answer);
        if !self.offer_enabled(
            &[YOUR_RACE, WHERE_FROM, WHAT_EMERGENCY],
            Handler::ZoqFotIntro,
        ) {
            self.offer_decision();
        }
    }

    fn offer_decision(&mut self) {
        self.offer_enabled(&[TOUGH_LUCK, WHAT_LOOK_LIKE], Handler::ZoqFotIntro);
        self.api
            .response(ALL_VERY_INTERESTING, Handler::ExitConversation, &[]);
        let at_homeworld = (self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 7)) != 0;
        let help = if at_homeworld {
            Handler::FormAlliance
        } else {
            Handler::ExitConversation
        };
        self.api.response(HOW_CAN_I_HELP, help, &[]);
        self.api
            .response(VALUABLE_INFO, Handler::ExitConversation, &[]);
    }
}
