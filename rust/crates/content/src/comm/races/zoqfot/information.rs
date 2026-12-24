//! What the Zoq-Fot-Pik tell their allies about themselves.

use super::{phrases::*, Dialogue, Handler, ZoqApi};

const WHAT_SPECIFIC_INFO: &[u16] = &[WHAT_SPECIFIC_INFO0, WHAT_SPECIFIC_INFO1];
const ABOUT_OTHERS: &[u16] = &[
    ABOUT_OTHERS0,
    ABOUT_OTHERS1,
    ABOUT_OTHERS2,
    ABOUT_OTHERS3,
    ABOUT_OTHERS4,
    ABOUT_OTHERS5,
    ABOUT_OTHERS6,
    ABOUT_OTHERS7,
    ABOUT_OTHERS8,
    ABOUT_OTHERS9,
    ABOUT_OTHERS10,
    ABOUT_OTHERS11,
    ABOUT_OTHERS12,
    ABOUT_OTHERS13,
];
const ABOUT_ZEBRANKY: &[u16] = &[
    ABOUT_ZEBRANKY0,
    ABOUT_ZEBRANKY1,
    ABOUT_ZEBRANKY2,
    ABOUT_ZEBRANKY3,
    ABOUT_ZEBRANKY4,
    ABOUT_ZEBRANKY5,
    ABOUT_ZEBRANKY6,
    ABOUT_ZEBRANKY7,
];
const ABOUT_STINGER: &[u16] = &[
    ABOUT_STINGER0,
    ABOUT_STINGER1,
    ABOUT_STINGER2,
    ABOUT_STINGER3,
    ABOUT_STINGER4,
    ABOUT_STINGER5,
];
const ABOUT_GUY: &[u16] = &[ABOUT_GUY0, ABOUT_GUY1];
const ABOUT_PAST: &[u16] = &[
    ABOUT_PAST0,
    ABOUT_PAST1,
    ABOUT_PAST2,
    ABOUT_PAST3,
    ABOUT_PAST4,
    ABOUT_PAST5,
    ABOUT_PAST6,
    ABOUT_PAST7,
    ABOUT_PAST8,
    ABOUT_PAST9,
    ABOUT_PAST10,
    ABOUT_PAST11,
];

impl<A: ZoqApi> Dialogue<'_, A> {
    pub(crate) fn zoq_fot_info(&mut self, r: u16) {
        if r == WANT_SPECIFIC_INFO {
            self.exchange(WHAT_SPECIFIC_INFO);
        }
        let answer = match r {
            WHAT_ABOUT_OTHERS => Some(ABOUT_OTHERS),
            WHAT_ABOUT_ZEBRANKY => Some(ABOUT_ZEBRANKY),
            WHAT_ABOUT_STINGER => Some(ABOUT_STINGER),
            WHAT_ABOUT_GUY_IN_BACK => Some(ABOUT_GUY),
            WHAT_ABOUT_PAST => Some(ABOUT_PAST),
            _ => None,
        };
        self.answer_once(r, answer);
        let info_left = self.offer_enabled(
            &[
                WHAT_ABOUT_OTHERS,
                WHAT_ABOUT_ZEBRANKY,
                WHAT_ABOUT_STINGER,
                WHAT_ABOUT_GUY_IN_BACK,
                WHAT_ABOUT_PAST,
            ],
            Handler::ZoqFotInfo,
        );
        self.api.response(ENOUGH_INFO, Handler::ZoqFotHome, &[]);
        if !info_left {
            self.api.disable(WANT_SPECIFIC_INFO);
        }
    }

    /// Answers a question that can only be asked once.
    pub(super) fn answer_once(&mut self, question: u16, answer: Option<&[u16]>) {
        if let Some(lines) = answer {
            self.exchange(lines);
            self.api.disable(question);
        }
    }

    /// Offers the questions that are still open and returns whether any were.
    pub(super) fn offer_enabled(&mut self, questions: &[u16], handler: Handler) -> bool {
        let mut offered = false;
        for &question in questions {
            if self.api.enabled(question) {
                self.api.response(question, handler, &[]);
                offered = true;
            }
        }
        offered
    }
}
