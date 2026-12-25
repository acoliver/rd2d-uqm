//! Conversations at the Utwig homeworld once they are allies.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey, UTWIG_SHIP};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn allied_home(&mut self, r: u16) {
        let news = self.api.get(StoryKey::UTWIG_WAR_NEWS);
        let mission = self.api.get(StoryKey::UTWIG_SUPOX_MISSION);
        let news = self.answer_ally(r, mission, news);
        self.api.set(StoryKey::UTWIG_WAR_NEWS, news);
        self.offer_war_news(mission, news);
        for topic in [LEARN_NEW_INFO, WHAT_NOW_HOMEWORLD, HOW_IS_ULTRON] {
            if self.api.enabled(topic) {
                self.api.response(topic, Handler::AlliedHome, &[]);
            }
        }
        if (mission == 0) && (self.api.escort_feasibility(UTWIG_SHIP) != 0) {
            self.api
                .response(CAN_YOU_HELP, Handler::ExitConversation, &[]);
        }
        self.api
            .response(BYE_ALLIED_HOMEWORLD, Handler::ExitConversation, &[]);
    }

    /// Answers `r` and returns the war news the player has now heard.
    fn answer_ally(&mut self, r: u16, mission: u8, news: u8) -> u8 {
        let mut heard = news;
        if r == HOW_WENT_WAR {
            self.api.npc(i32::from(ABOUT_BATTLE));
            heard |= 1 << 0;
        } else if r == HOW_GOES_WAR {
            heard = self.report_war(mission, news);
            self.api.disable(HOW_GOES_WAR);
        } else if r == LEARN_NEW_INFO {
            if mission < 5 {
                self.api.npc(i32::from(NO_NEW_INFO));
            } else {
                self.api.npc(i32::from(SAMATRA));
                heard |= 1 << 1;
            }
            self.api.disable(LEARN_NEW_INFO);
        } else if r == WHAT_NOW_HOMEWORLD {
            self.api.npc(i32::from(if mission < 5 {
                UP_TO_YOU
            } else {
                HOPE_KILL_EACH_OTHER
            }));
            self.api.disable(WHAT_NOW_HOMEWORLD);
        } else if r == HOW_IS_ULTRON {
            self.api.npc(i32::from(ULTRON_IS_GREAT));
            self.api.disable(HOW_IS_ULTRON);
        }
        heard
    }

    fn report_war(&mut self, mission: u8, news: u8) -> u8 {
        if mission == 1 {
            self.answer_and_set(FLEET_ON_WAY, StoryKey::UTWIG_WAR_NEWS, 1);
            return news;
        }
        match self.api.get(StoryKey::UTWIG_WAR_NEWS) {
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

    fn offer_war_news(&mut self, mission: u8, news: u8) {
        if mission >= 5 {
            if (news & (1 << 0)) == 0 {
                self.api.response(HOW_WENT_WAR, Handler::AlliedHome, &[]);
            }
        } else if self.api.enabled(HOW_GOES_WAR) && mission != 0 && news < 2 {
            self.api.response(HOW_GOES_WAR, Handler::AlliedHome, &[]);
        }
    }
}
