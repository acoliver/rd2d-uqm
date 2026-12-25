//! Hayes's answers about the Starbase, history and the player's mission.

use super::{phrases::*, Dialogue, Handler, Name, StarbaseApi, TextFragment};

impl<A: StarbaseApi> Dialogue<'_, A> {
    pub(crate) fn tell_star_base(&mut self, r: u16) {
        self.explain_starbase_function(r);
        if self.session.stacks[0] == 0 {
            self.api.response(
                TELL_ME_ABOUT_MODULES0,
                Handler::TellStarBase,
                &[
                    TextFragment::phrase(TELL_ME_ABOUT_MODULES0),
                    TextFragment::Name(Name::Ship),
                    TextFragment::phrase(TELL_ME_ABOUT_MODULES1),
                ],
            );
        }
        if self.session.stacks[1] == 0 {
            self.api.response(
                TELL_ME_ABOUT_FUEL0,
                Handler::TellStarBase,
                &[
                    TextFragment::phrase(TELL_ME_ABOUT_FUEL0),
                    TextFragment::Name(Name::Ship),
                    TextFragment::phrase(TELL_ME_ABOUT_FUEL1),
                ],
            );
        }
        match self.session.stacks[2] {
            0 => self
                .api
                .response(TELL_ME_ABOUT_SHIPS, Handler::TellStarBase, &[]),
            1 => self
                .api
                .response(TELL_ME_ABOUT_CREW, Handler::TellStarBase, &[]),
            _ => {}
        }
        match self.session.stacks[3] {
            0 => self
                .api
                .response(TELL_ME_ABOUT_RU, Handler::TellStarBase, &[]),
            1 => self
                .api
                .response(TELL_ME_ABOUT_MINERALS, Handler::TellStarBase, &[]),
            2 => self
                .api
                .response(TELL_ME_ABOUT_LIFE, Handler::TellStarBase, &[]),
            _ => {}
        }
        self.api.response(ENOUGH_STARBASE, Handler::NeedInfo, &[]);
    }
    fn explain_starbase_function(&mut self, r: u16) {
        match r {
            STARBASE_FUNCTIONS => {
                self.api.npc(i32::from(WHICH_FUNCTION));
                self.session.stacks = [0; 4];
            }
            TELL_ME_ABOUT_FUEL0 => {
                self.api.npc(i32::from(ABOUT_FUEL));
                self.session.stacks[1] = 1;
            }
            TELL_ME_ABOUT_CREW => {
                self.api.npc(i32::from(ABOUT_CREW0));
                if self.api.using_speech() {
                    self.api.npc(i32::from(YOUR_FLAGSHIP_3DO2));
                } else {
                    self.api.npc(i32::from(YOUR_FLAGSHIP_PC));
                    self.api.npc_name(Name::Ship);
                }
                self.api.npc(i32::from(ABOUT_CREW1));
                self.session.stacks[2] = 2;
            }
            TELL_ME_ABOUT_MODULES0 => {
                self.api.npc(i32::from(ABOUT_MODULES));
                self.session.stacks[0] = 1;
            }
            TELL_ME_ABOUT_SHIPS => {
                self.api.npc(i32::from(ABOUT_SHIPS));
                self.session.stacks[2] = 1;
            }
            TELL_ME_ABOUT_RU => {
                self.api.npc(i32::from(ABOUT_RU));
                self.session.stacks[3] = 1;
            }
            TELL_ME_ABOUT_MINERALS => {
                self.api.npc(i32::from(ABOUT_MINERALS));
                self.session.stacks[3] = 2;
            }
            TELL_ME_ABOUT_LIFE => {
                self.api.npc(i32::from(ABOUT_LIFE));
                self.session.stacks[3] = 3;
            }
            _ => {}
        }
    }
    pub(crate) fn alliance_info(&mut self, r: u16) {
        if r == WHAT_ABOUT_ALLIANCE {
            self.api.npc(i32::from(WHICH_ALLIANCE));
            self.session.alliance = 0;
        } else if r == SHOFIXTI {
            self.api.npc(i32::from(ABOUT_SHOFIXTI));
            self.session.alliance |= ALLIANCE_SHOFIXTI;
        } else if r == YEHAT {
            self.api.npc(i32::from(ABOUT_YEHAT));
            self.session.alliance |= ALLIANCE_YEHAT;
        } else if r == ARILOU {
            self.api.npc(i32::from(ABOUT_ARILOU));
            self.session.alliance |= ALLIANCE_ARILOU;
        } else if r == CHENJESU {
            self.api.npc(i32::from(ABOUT_CHENJESU));
            self.session.alliance |= ALLIANCE_CHENJESU;
        } else if r == MMRNMHRM {
            self.api.npc(i32::from(ABOUT_MMRNMHRM));
            self.session.alliance |= ALLIANCE_MMRNMHRM;
        } else if r == SYREEN {
            self.api.npc(i32::from(ABOUT_SYREEN));
            self.session.alliance |= ALLIANCE_SYREEN;
        }
        if !((self.session.alliance & ALLIANCE_SHOFIXTI) != 0) {
            self.api.response(SHOFIXTI, Handler::AllianceInfo, &[]);
        }
        if !((self.session.alliance & ALLIANCE_YEHAT) != 0) {
            self.api.response(YEHAT, Handler::AllianceInfo, &[]);
        }
        if !((self.session.alliance & ALLIANCE_ARILOU) != 0) {
            self.api.response(ARILOU, Handler::AllianceInfo, &[]);
        }
        if !((self.session.alliance & ALLIANCE_CHENJESU) != 0) {
            self.api.response(CHENJESU, Handler::AllianceInfo, &[]);
        }
        if !((self.session.alliance & ALLIANCE_MMRNMHRM) != 0) {
            self.api.response(MMRNMHRM, Handler::AllianceInfo, &[]);
        }
        if !((self.session.alliance & ALLIANCE_SYREEN) != 0) {
            self.api.response(SYREEN, Handler::AllianceInfo, &[]);
        }
        self.api.response(ENOUGH_ALLIANCE, Handler::AlienRaces, &[]);
    }
    pub(crate) fn hierarchy_info(&mut self, r: u16) {
        if r == WHAT_ABOUT_HIERARCHY {
            self.api.npc(i32::from(WHICH_HIERARCHY));
            self.session.hierarchy = 0;
        } else if r == URQUAN {
            self.api.npc(i32::from(ABOUT_URQUAN));
            self.session.hierarchy |= HIERARCHY_URQUAN;
        } else if r == MYCON {
            self.api.npc(i32::from(ABOUT_MYCON));
            self.session.hierarchy |= HIERARCHY_MYCON;
        } else if r == SPATHI {
            self.api.npc(i32::from(ABOUT_SPATHI));
            self.session.hierarchy |= HIERARCHY_SPATHI;
        } else if r == UMGAH {
            self.api.npc(i32::from(ABOUT_UMGAH));
            self.session.hierarchy |= HIERARCHY_UMGAH;
        } else if r == ANDROSYNTH {
            self.api.npc(i32::from(ABOUT_ANDROSYNTH));
            self.session.hierarchy |= HIERARCHY_ANDROSYNTH;
        } else if r == ILWRATH {
            self.api.npc(i32::from(ABOUT_ILWRATH));
            self.session.hierarchy |= HIERARCHY_ILWRATH;
        } else if r == VUX {
            self.api.npc(i32::from(ABOUT_VUX));
            self.session.hierarchy |= HIERARCHY_VUX;
        }
        if !((self.session.hierarchy & HIERARCHY_URQUAN) != 0) {
            self.api.response(URQUAN, Handler::HierarchyInfo, &[]);
        }
        if !((self.session.hierarchy & HIERARCHY_MYCON) != 0) {
            self.api.response(MYCON, Handler::HierarchyInfo, &[]);
        }
        if !((self.session.hierarchy & HIERARCHY_SPATHI) != 0) {
            self.api.response(SPATHI, Handler::HierarchyInfo, &[]);
        }
        if !((self.session.hierarchy & HIERARCHY_UMGAH) != 0) {
            self.api.response(UMGAH, Handler::HierarchyInfo, &[]);
        }
        if !((self.session.hierarchy & HIERARCHY_ANDROSYNTH) != 0) {
            self.api.response(ANDROSYNTH, Handler::HierarchyInfo, &[]);
        }
        if !((self.session.hierarchy & HIERARCHY_ILWRATH) != 0) {
            self.api.response(ILWRATH, Handler::HierarchyInfo, &[]);
        }
        if !((self.session.hierarchy & HIERARCHY_VUX) != 0) {
            self.api.response(VUX, Handler::HierarchyInfo, &[]);
        }
        self.api
            .response(ENOUGH_HIERARCHY, Handler::AlienRaces, &[]);
    }
    pub(crate) fn alien_races(&mut self, r: u16) {
        if r == ALIEN_RACES {
            self.api.npc(i32::from(WHICH_ALIEN));
            self.session.races = 0;
        } else if r == ENOUGH_ALLIANCE {
            self.api.npc(i32::from(OK_ENOUGH_ALLIANCE));
            self.session.races |= RACES_ALLIANCE;
        } else if r == ENOUGH_HIERARCHY {
            self.api.npc(i32::from(OK_ENOUGH_HIERARCHY));
            self.session.races |= RACES_HIERARCHY;
        } else if r == WHAT_ABOUT_OTHER {
            self.api.npc(i32::from(ABOUT_OTHER));
            self.session.races |= RACES_OTHER;
        }
        if !((self.session.races & RACES_ALLIANCE) != 0) {
            self.api
                .response(WHAT_ABOUT_ALLIANCE, Handler::AllianceInfo, &[]);
        }
        if !((self.session.races & RACES_HIERARCHY) != 0) {
            self.api
                .response(WHAT_ABOUT_HIERARCHY, Handler::HierarchyInfo, &[]);
        }
        if !((self.session.races & RACES_OTHER) != 0) {
            self.api
                .response(WHAT_ABOUT_OTHER, Handler::AlienRaces, &[]);
        }
        self.api.response(ENOUGH_ALIENS, Handler::TellHistory, &[]);
    }
    pub(crate) fn war_info(&mut self, r: u16) {
        if r == THE_WAR {
            self.api.npc(i32::from(WHICH_WAR));
            self.session.war = 0;
        } else if r == WHAT_STARTED_WAR {
            self.api.npc(i32::from(URQUAN_STARTED_WAR));
            self.session.war |= WAR_STARTED;
        } else if r == WHAT_WAS_WAR_LIKE {
            self.api.npc(i32::from(WAR_WAS_LIKE_SO));
            self.session.war |= WAR_WAS_LIKE;
        } else if r == WHY_LOSE_WAR {
            self.api.npc(i32::from(LOST_WAR_BECAUSE));
            self.session.war |= WAR_LOST;
        } else if r == WHAT_AFTER_WAR {
            self.api.npc(i32::from(AFTER_WAR));
            self.session.war |= WAR_AFTERMATH;
        }
        if !((self.session.war & WAR_STARTED) != 0) {
            self.api.response(WHAT_STARTED_WAR, Handler::WarInfo, &[]);
        }
        if !((self.session.war & WAR_WAS_LIKE) != 0) {
            self.api.response(WHAT_WAS_WAR_LIKE, Handler::WarInfo, &[]);
        }
        if !((self.session.war & WAR_LOST) != 0) {
            self.api.response(WHY_LOSE_WAR, Handler::WarInfo, &[]);
        }
        if !((self.session.war & WAR_AFTERMATH) != 0) {
            self.api.response(WHAT_AFTER_WAR, Handler::WarInfo, &[]);
        }
        self.api.response(ENOUGH_WAR, Handler::TellHistory, &[]);
    }
    pub(crate) fn ancient_history(&mut self, r: u16) {
        if r == ANCIENT_HISTORY {
            self.api.npc(i32::from(WHICH_ANCIENT));
            self.session.ancient = 0;
        } else if r == PRECURSORS {
            self.api.npc(i32::from(ABOUT_PRECURSORS));
            self.session.ancient |= ANCIENT_PRECURSORS;
        } else if r == OLD_RACES {
            self.api.npc(i32::from(ABOUT_OLD_RACES));
            self.session.ancient |= ANCIENT_RACES;
        } else if r == ALIENS_ON_EARTH {
            self.api.npc(i32::from(ABOUT_ALIENS_ON_EARTH));
            self.session.ancient |= ANCIENT_EARTH;
        }
        if !((self.session.ancient & ANCIENT_PRECURSORS) != 0) {
            self.api.response(PRECURSORS, Handler::AncientHistory, &[]);
        }
        if !((self.session.ancient & ANCIENT_RACES) != 0) {
            self.api.response(OLD_RACES, Handler::AncientHistory, &[]);
        }
        if !((self.session.ancient & ANCIENT_EARTH) != 0) {
            self.api
                .response(ALIENS_ON_EARTH, Handler::AncientHistory, &[]);
        }
        self.api.response(ENOUGH_ANCIENT, Handler::TellHistory, &[]);
    }
    pub(crate) fn tell_history(&mut self, r: u16) {
        let mut pstack: [u16; 3] = [0; 3];
        if r == HISTORY {
            self.api.npc(i32::from(WHICH_HISTORY));
            self.session.stacks[0] = 0;
            self.session.stacks[1] = 0;
            self.session.stacks[2] = 0;
        } else if r == ENOUGH_ALIENS {
            self.api.npc(i32::from(OK_ENOUGH_ALIENS));
            self.session.stacks[0] = 1;
        } else if r == ENOUGH_WAR {
            self.api.npc(i32::from(OK_ENOUGH_WAR));
            self.session.stacks[1] = 1;
        } else if r == ENOUGH_ANCIENT {
            self.api.npc(i32::from(OK_ENOUGH_ANCIENT));
            self.session.stacks[2] = 1;
        }
        match self.session.stacks[0] {
            0 => {
                pstack[0] = ALIEN_RACES;
            }
            _ => {
                pstack[0] = 0;
            }
        }
        match self.session.stacks[1] {
            0 => {
                pstack[1] = THE_WAR;
            }
            _ => {
                pstack[1] = 0;
            }
        }
        match self.session.stacks[2] {
            0 => {
                pstack[2] = ANCIENT_HISTORY;
            }
            _ => {
                pstack[2] = 0;
            }
        }
        if pstack[0] != 0 {
            self.api.response(pstack[0], Handler::AlienRaces, &[]);
        }
        if pstack[1] != 0 {
            self.api.response(pstack[1], Handler::WarInfo, &[]);
        }
        if pstack[2] != 0 {
            self.api.response(pstack[2], Handler::AncientHistory, &[]);
        }
        self.api.response(ENOUGH_HISTORY, Handler::NeedInfo, &[]);
    }
    pub(crate) fn defeat_urquan(&mut self, r: u16) {
        if r == HOW_DEFEAT {
            self.api.npc(i32::from(DEFEAT_LIKE_SO));
            self.session.defeat = 0;
        } else if r == HOW_FIND_URQUAN {
            self.api.npc(i32::from(FIND_URQUAN));
            self.session.defeat |= MASK_FIND_URQUAN;
        } else if r == HOW_FIGHT_URQUAN {
            self.api.npc(i32::from(FIGHT_URQUAN));
            self.session.defeat |= MASK_FIGHT_URQUAN;
        } else if r == HOW_ALLY {
            self.api.npc(i32::from(ALLY_LIKE_SO));
            self.session.defeat |= HOW_ALLY_AGAINST_URQUAN;
        } else if r == HOW_GET_STRONG {
            self.api.npc(i32::from(STRONG_LIKE_SO));
            self.session.defeat |= HOW_STRONG_AGAINST_URQUAN;
        }
        if !((self.session.defeat & MASK_FIND_URQUAN) != 0) {
            self.api
                .response(HOW_FIND_URQUAN, Handler::DefeatUrquan, &[]);
        }
        if !((self.session.defeat & MASK_FIGHT_URQUAN) != 0) {
            self.api
                .response(HOW_FIGHT_URQUAN, Handler::DefeatUrquan, &[]);
        }
        if !((self.session.defeat & HOW_ALLY_AGAINST_URQUAN) != 0) {
            self.api.response(HOW_ALLY, Handler::DefeatUrquan, &[]);
        }
        if !((self.session.defeat & HOW_STRONG_AGAINST_URQUAN) != 0) {
            self.api
                .response(HOW_GET_STRONG, Handler::DefeatUrquan, &[]);
        }
        self.api.response(ENOUGH_DEFEAT, Handler::TellMission, &[]);
    }
    pub(crate) fn tell_mission(&mut self, r: u16) {
        if r == OUR_MISSION {
            self.api.npc(i32::from(WHICH_MISSION));
            self.session.stacks = [0; 4];
        } else if r == WHERE_GET_MINERALS {
            self.api.npc(i32::from(GET_MINERALS));
            self.session.stacks[0] = 1;
        } else if r == WHAT_ABOUT_ALIENS {
            self.api.npc(i32::from(ABOUT_ALIENS));
            self.session.stacks[1] = 1;
        } else if r == WHAT_DO_NOW {
            self.analyze_condition();
            self.session.stacks[2] = 1;
        } else if r == WHAT_ABOUT_URQUAN {
            self.api.npc(i32::from(MUST_DEFEAT));
            self.session.stacks[3] = 1;
        } else if r == ENOUGH_DEFEAT {
            self.api.npc(i32::from(OK_ENOUGH_DEFEAT));
            self.session.stacks[3] = 2;
        }
        let questions = [WHERE_GET_MINERALS, WHAT_ABOUT_ALIENS, WHAT_DO_NOW];
        for (topic, question) in questions.into_iter().enumerate() {
            if self.session.stacks[topic] == 0 {
                self.api.response(question, Handler::TellMission, &[]);
            }
        }
        match self.session.stacks[3] {
            0 => self
                .api
                .response(WHAT_ABOUT_URQUAN, Handler::TellMission, &[]),
            1 => self.api.response(HOW_DEFEAT, Handler::DefeatUrquan, &[]),
            _ => {}
        }
        self.api.response(ENOUGH_MISSION, Handler::NeedInfo, &[]);
    }
    pub(crate) fn need_info(&mut self, r: u16) {
        if r == NEED_INFO {
            self.api.npc(i32::from(WHAT_KIND_OF_INFO));
        } else if r == ENOUGH_STARBASE {
            self.api.npc(i32::from(OK_ENOUGH_STARBASE));
        } else if r == ENOUGH_HISTORY {
            self.api.npc(i32::from(OK_ENOUGH_HISTORY));
        } else if r == ENOUGH_MISSION {
            self.api.npc(i32::from(OK_ENOUGH_MISSION));
        }
        self.api
            .response(STARBASE_FUNCTIONS, Handler::TellStarBase, &[]);
        self.api.response(HISTORY, Handler::TellHistory, &[]);
        self.api.response(OUR_MISSION, Handler::TellMission, &[]);
        self.api
            .response(NO_NEED_INFO, Handler::NormalStarbase, &[]);
    }
}
