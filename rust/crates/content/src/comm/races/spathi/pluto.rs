//! Conversations with Fwiffo, the lone Spathi on Pluto.

use super::{phrases::*, Dialogue, EncounterApi, Handler};

impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn spathi_on_pluto(&mut self, r: u16) {
        self.answer_on_pluto(r);
        self.offer_pluto_questions();
        let join = if self.api.enabled(FULL_OF_MONSTERS) {
            Handler::SpathiOnPluto
        } else {
            Handler::ExitConversation
        };
        self.api.response(JOIN_US, join, &[]);
        self.api
            .response(CHANGED_MIND, Handler::ExitConversation, &[]);
    }

    fn answer_on_pluto(&mut self, r: u16) {
        let answer = match r {
            HI_THERE => ARE_YOU_SURE,
            DONT_KILL => OK_WONT,
            YOURE_FORGIVEN => THANKS_FOR_FORGIVENESS,
            YOU_WONT_DIE_YET => ETERNAL_GRATITUDE,
            YOU_MAY_LIVE => GEE_THANKS,
            YOUVE_GOT_ME_ALL_WRONG => SORRY_NO_COORDS,
            JOIN_US => self.refuse_to_join(),
            _ => return self.answer_pluto_question(r),
        };
        self.api.npc(i32::from(answer));
    }

    /// Each of these questions can only be asked once.
    fn answer_pluto_question(&mut self, r: u16) {
        let answer = match r {
            WHAT_DOING_ON_PLUTO_1 => ABOUT_20_YEARS_AGO,
            WHAT_DOING_ON_PLUTO_2 => WHEN_URQUAN_ARRIVED,
            WHAT_DOING_ON_PLUTO_3 => STATIONED_ON_EARTH_MOON,
            WHAT_ABOUT_ILWRATH => ABOUT_ILWRATH,
            WHEN_ILWRATH => THEN_ILWRATH,
            WHAT_ABOUT_MOONBASE => SET_UP_BASE,
            WHAT_ABOUT_OTHER_SPATHI => SPATHI_ARE,
            HOW_MANY_CREW => THOUSANDS,
            REALLY_THOUSANDS => JUST_ME,
            FULL_OF_MONSTERS => HOW_TRUE,
            WHAT_ENEMY => ENEMY_IS,
            WHY_YOU_HERE => DREW_SHORT_STRAW,
            WHERE_ARE_URQUAN => URQUAN_LEFT,
            WHAT_ABOUT_OTHER_RACES => ABOUT_OTHER_RACES,
            WHAT_BLAZE_OF_GLORY => BLAZE_IS,
            WHAT_ABOUT_YOURSELF => ABOUT_MYSELF,
            _ => return,
        };
        self.api.npc(i32::from(answer));
        self.api.disable(r);
    }

    fn refuse_to_join(&mut self) -> u16 {
        let refusal = match self.session.refusals {
            0 => WONT_JOIN_1,
            1 => WONT_JOIN_2,
            _ => return WONT_JOIN_3,
        };
        self.session.refusals += 1;
        refusal
    }

    fn offer_pluto_questions(&mut self) {
        let asks_about_pluto = self.offer_first_enabled(&[
            WHAT_DOING_ON_PLUTO_1,
            WHAT_DOING_ON_PLUTO_2,
            WHAT_DOING_ON_PLUTO_3,
        ]);
        if !asks_about_pluto {
            self.offer_first_enabled(&[WHAT_ABOUT_ILWRATH, WHEN_ILWRATH]);
            if !self.offer_first_enabled(&[WHAT_ABOUT_MOONBASE, WHAT_ABOUT_OTHER_SPATHI]) {
                self.offer_first_enabled(&[HOW_MANY_CREW, REALLY_THOUSANDS, FULL_OF_MONSTERS]);
                self.offer_first_enabled(&[WHAT_ENEMY, WHY_YOU_HERE]);
            }
        }
        self.offer_first_enabled(&[
            WHERE_ARE_URQUAN,
            WHAT_ABOUT_OTHER_RACES,
            WHAT_BLAZE_OF_GLORY,
            WHAT_ABOUT_YOURSELF,
        ]);
    }

    /// Offers the first question that is still open and returns whether there
    /// was one.
    fn offer_first_enabled(&mut self, questions: &[u16]) -> bool {
        for &question in questions {
            if self.api.enabled(question) {
                self.api.response(question, Handler::SpathiOnPluto, &[]);
                return true;
            }
        }
        false
    }

    pub(crate) fn spathi_must_grovel(&mut self, r: u16) {
        if r == IDENTIFY {
            self.api.npc(i32::from(I_FWIFFO));
            self.api
                .response(DO_CULTURAL, Handler::SpathiMustGrovel, &[]);
            self.api
                .response(YOURE_FORGIVEN, Handler::SpathiOnPluto, &[]);
            self.api
                .response(DIE_SLUGBOY, Handler::ExitConversation, &[]);
        } else if r == DO_CULTURAL {
            self.api.npc(i32::from(WEZZY_WEZZAH));
            self.api
                .response(BEGIN_RITUAL, Handler::SpathiMustGrovel, &[]);
            self.api
                .response(YOU_WONT_DIE_YET, Handler::SpathiOnPluto, &[]);
            self.api
                .response(WE_FIGHT_2, Handler::ExitConversation, &[]);
        } else if r == BEGIN_RITUAL {
            self.api.npc(i32::from(MUST_DO_RITUAL_AT_HOME));
            self.api.response(YOU_MAY_LIVE, Handler::SpathiOnPluto, &[]);
            self.api
                .response(PAY_FOR_CRIMES, Handler::ExitConversation, &[]);
            self.api
                .response(WHAT_ARE_COORDINATES, Handler::SpathiMustGrovel, &[]);
        } else {
            self.api.npc(i32::from(COORDINATES_ARE));
            self.api
                .response(YOUVE_GOT_ME_ALL_WRONG, Handler::SpathiOnPluto, &[]);
            self.api
                .response(TELL_ME_COORDINATES, Handler::ExitConversation, &[]);
        }
    }
}
