//! Thraddash conversation greetings.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if (self.api.activity() as u8) == 5 {
            self.api.npc(i32::from(OUT_TAKES));
            self.api.segue(0_u32);
            return;
        }
        if self.api.get(StoryKey::AQUA_HELIX) != 0 {
            self.greet_aqua_helix();
        } else if self.api.get(StoryKey::ILWRATH_FIGHT_THRADDASH) != 0 {
            self.greet_during_ilwrath_fight();
        } else if self.api.get(StoryKey::THRADD_MANNER) != 0 {
            self.greet_as_ally();
        } else if (i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 6)) != 0 {
            self.greet_hostile_helix();
        } else if i32::from(self.api.get(StoryKey::THRADDASH_BODY_COUNT)) >= 25 {
            self.api.npc(i32::from(AMAZING_PERFORMANCE));
            self.thradd_worship(0_u16);
        } else {
            self.greet_hostile_thraddash();
        }
    }

    fn greet_aqua_helix(&mut self) {
        self.api
            .say_next(StoryKey::HELIX_VISITS, &[DIE_THIEF_1, DIE_THIEF_2]);
        self.api.segue(1_u32);
    }

    fn greet_during_ilwrath_fight(&mut self) {
        let visits = self.api.get(StoryKey::THRADD_VISITS);
        let lines = if self.api.get(StoryKey::THRADD_MANNER) != 0 {
            [HAVING_FUN_WITH_ILWRATH_1, HAVING_FUN_WITH_ILWRATH_2]
        } else {
            [GO_AWAY_FIGHTING_ILWRATH_1, GO_AWAY_FIGHTING_ILWRATH_2]
        };
        let next = self.api.say_numbered(visits, &lines);
        self.api.set(StoryKey::THRADD_VISITS, next);
        self.api.segue(0_u32);
    }

    fn greet_as_ally(&mut self) {
        let visits = self.api.get(StoryKey::THRADD_VISITS);
        match self.api.get(StoryKey::THRADD_INTRO) {
            0 => self.polite_phrase(visits),
            1 => self.rhyme_phrase(visits),
            2 => self.pig_latin_phrase(visits),
            3 => self.like_you_phrase(visits),
            _ => {}
        }
        let next = visits.wrapping_add(1);
        if next < 4 {
            self.api.set(StoryKey::THRADD_VISITS, next);
        }
        self.welcome_ally();
        self.thradd_allies(0_u16);
    }

    fn welcome_ally(&mut self) {
        let (first, last) =
            if (i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 6)) != 0 {
                (WELCOME_HELIX0, WELCOME_HELIX1)
            } else if (i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7)) != 0 {
                (WELCOME_HOMEWORLD0, WELCOME_HOMEWORLD1)
            } else {
                (WELCOME_SPACE0, WELCOME_SPACE1)
            };
        self.api.npc(i32::from(first));
        let culture = self.get_culture_name();
        self.api.npc(culture);
        self.api.npc(i32::from(last));
    }

    fn greet_hostile_helix(&mut self) {
        self.api.say_next(
            StoryKey::HELIX_VISITS,
            &[HOSTILE_HELIX_HELLO_1, HOSTILE_HELIX_HELLO_2],
        );
        self.helix_world(0_u16);
    }

    fn greet_hostile_thraddash(&mut self) {
        let bodies = self.api.get(StoryKey::THRADDASH_BODY_COUNT);
        self.acknowledge_body_count(bodies);
        if (i32::from(self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA)) & (1 << 7)) != 0 {
            self.greet_hostile_homeworld();
        } else {
            self.greet_hostile_space();
        }
        self.thradd_hostile(0_u16);
    }

    fn acknowledge_body_count(&mut self, bodies: u8) {
        if (i32::from(bodies) >= 16) && (i32::from(self.api.get(StoryKey::THRADD_BODY_LEVEL)) == 1)
        {
            self.api.set(StoryKey::THRADD_BODY_LEVEL, 2_u8);
            self.api.npc(i32::from(IMPRESSIVE_PERFORMANCE));
        } else if (i32::from(bodies) >= 8) && (self.api.get(StoryKey::THRADD_BODY_LEVEL) == 0) {
            self.api.set(StoryKey::THRADD_BODY_LEVEL, 1_u8);
            self.api.npc(i32::from(ADEQUATE_PERFORMANCE));
        }
    }

    fn greet_hostile_homeworld(&mut self) {
        self.api.say_next(
            StoryKey::THRADD_HOME_VISITS,
            &[
                HOSTILE_HOMEWORLD_HELLO_1,
                HOSTILE_HOMEWORLD_HELLO_2,
                HOSTILE_HOMEWORLD_HELLO_3,
                HOSTILE_HOMEWORLD_HELLO_4,
            ],
        );
    }

    fn greet_hostile_space(&mut self) {
        let mission = self.api.get(StoryKey::THRADD_MISSION);
        if (i32::from(mission) == 0) || (i32::from(mission) > 3) {
            self.api.say_next(
                StoryKey::THRADD_VISITS,
                &[
                    HOSTILE_SPACE_HELLO_1,
                    HOSTILE_SPACE_HELLO_2,
                    HOSTILE_SPACE_HELLO_3,
                    HOSTILE_SPACE_HELLO_4,
                ],
            );
        } else {
            self.report_mission_progress(mission);
            self.api.set(StoryKey::THRADD_MISSION_VISITS, 1_u8);
        }
    }

    fn report_mission_progress(&mut self, mission: u8) {
        let first_visit = self.api.get(StoryKey::THRADD_MISSION_VISITS) == 0;
        let phrase = match mission {
            1 if first_visit => WE_GO_TO_IMPRESS_URQUAN_1,
            1 => WE_GO_TO_IMPRESS_URQUAN_2,
            2 if first_visit => WE_IMPRESSING_URQUAN_1,
            2 => WE_IMPRESSING_URQUAN_2,
            3 if first_visit => WE_IMPRESSED_URQUAN_1,
            3 => WE_IMPRESSED_URQUAN_2,
            _ => return,
        };
        self.api.npc(i32::from(phrase));
    }
}
