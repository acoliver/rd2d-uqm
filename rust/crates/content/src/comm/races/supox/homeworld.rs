//! Conversations with allied Supox at their homeworld.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn allied_home(&mut self, r: u16) {
        let news = self.api.get(StoryKey::SUPOX_WAR_NEWS);
        let mission = self.api.get(StoryKey::UTWIG_SUPOX_MISSION);
        let news = self.answer_allied_question(r, mission, news);
        self.api.set(StoryKey::SUPOX_WAR_NEWS, news);
        self.offer_war_question(mission, news);
        for question in [LEARN_NEW_INFO, WHAT_NOW_HOMEWORLD, HOW_IS_ULTRON] {
            if self.api.enabled(question) {
                self.api.response(question, Handler::AlliedHome, &[]);
            }
        }
        if mission == 0 {
            self.api
                .response(CAN_YOU_HELP, Handler::ExitConversation, &[]);
        }
        self.api
            .response(BYE_ALLIED_HOMEWORLD, Handler::ExitConversation, &[]);
    }

    /// Returns the war news the player has heard after the answer.
    fn answer_allied_question(&mut self, r: u16, mission: u8, news: u8) -> u8 {
        let war_is_over = mission >= 5;
        match r {
            HOW_WENT_WAR => {
                self.api.npc(i32::from(ABOUT_BATTLE));
                return news | (1 << 0);
            }
            HOW_GOES_WAR => {
                let news = self.report_war_progress(mission, news);
                self.api.disable(HOW_GOES_WAR);
                return news;
            }
            LEARN_NEW_INFO => {
                self.api
                    .npc(i32::from(if war_is_over { SAMATRA } else { NO_NEW_INFO }));
                self.api.disable(LEARN_NEW_INFO);
                if war_is_over {
                    return news | (1 << 1);
                }
            }
            WHAT_NOW_HOMEWORLD => {
                self.api.npc(i32::from(if war_is_over {
                    HOPE_KILL_EACH_OTHER
                } else {
                    UP_TO_YOU
                }));
                self.api.disable(WHAT_NOW_HOMEWORLD);
            }
            HOW_IS_ULTRON => {
                self.api.npc(i32::from(ULTRON_IS_GREAT));
                self.api.disable(HOW_IS_ULTRON);
            }
            _ => {}
        }
        news
    }

    fn report_war_progress(&mut self, mission: u8, news: u8) -> u8 {
        if mission == 1 {
            self.api.npc(i32::from(FLEET_ON_WAY));
            self.api.set(StoryKey::SUPOX_WAR_NEWS, 1_u8);
            return news;
        }
        match news {
            0 => {
                self.api.npc(i32::from(BATTLE_HAPPENS_1));
                1
            }
            1 => {
                self.api.npc(i32::from(BATTLE_HAPPENS_2));
                2
            }
            _ => news,
        }
    }

    fn offer_war_question(&mut self, mission: u8, news: u8) {
        if mission >= 5 {
            if news & (1 << 0) == 0 {
                self.api.response(HOW_WENT_WAR, Handler::AlliedHome, &[]);
            }
        } else if mission != 0 && news < 2 && self.api.enabled(HOW_GOES_WAR) {
            self.api.response(HOW_GOES_WAR, Handler::AlliedHome, &[]);
        }
    }
}
