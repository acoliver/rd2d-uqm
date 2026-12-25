use super::phrases::{hostile_info, visit_phrase};
use super::*;
use crate::comm::races::encounter::EncounterApi;
use uqm_engine::world::activity::ActivityKind;
use uqm_engine::StoryKey;

mod menagerie;

pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}

impl<A: EncounterApi<Handler>> Dialogue<'_, A> {
    pub fn handle(&mut self, handler: Handler, response: i32) {
        match handler {
            Handler::Combat => self.combat(response),
            Handler::Menagerie => self.menagerie(response),
            Handler::Normal => self.normal(response),
        }
    }

    fn offer(&mut self, phrase: u32, handler: Handler) {
        self.api.response(phrase as u16, handler, &[]);
    }

    fn counter(&mut self, key: StoryKey, responses: &[u32], final_case: u8) {
        let (case, next) = visit_phrase(self.api.get(key), final_case);
        if let Some(case) = case {
            self.api.npc(responses[case as usize] as i32);
        }
        self.api.set(key, next);
    }

    pub(crate) fn combat(&mut self, response: i32) {
        self.api.segue(1);
        match response as u32 {
            OK_TAKE_BEAST => {
                self.api.npc(FOOL_AIEE0 as i32);
                self.api.npc(FOOL_AIEE1 as i32);
                self.api.talk_segue(1);
                self.api.fade_palette(1, 840 / 4);
                self.api.talk_segue(u16::MAX);
                self.api.set(StoryKey::VUX_BEAST_ON_SHIP, 0);
                self.api.set(StoryKey::ZEX_IS_DEAD, 1);
                self.api.segue(0);
            }
            TRY_ANY_WAY => {
                self.api.npc(NOPE as i32);
                self.api.set(StoryKey::VUX_STACK_1, 4);
            }
            KILL_YOU_SQUIDS_1..=KILL_YOU_SQUIDS_4 => {
                self.api.npc(WE_FIGHT as i32);
                let next = self.api.get(StoryKey::VUX_STACK_2).wrapping_add(1);
                if next <= 3 {
                    self.api.set(StoryKey::VUX_STACK_2, next);
                }
            }
            CANT_WE_BE_FRIENDS_1 | CANT_WE_BE_FRIENDS_2 | CANT_WE_BE_FRIENDS_3
            | CANT_WE_BE_FRIENDS_4 => self.counter(
                StoryKey::VUX_STACK_3,
                &[
                    NEVER_UGLY_HUMANS_1,
                    NEVER_UGLY_HUMANS_2,
                    NEVER_UGLY_HUMANS_3,
                    NEVER_UGLY_HUMANS_4,
                ],
                3,
            ),
            BYE_HOSTILE_SPACE => self.counter(
                StoryKey::VUX_STACK_4,
                &[
                    GOODBYE_AND_DIE_HOSTILE_SPACE_1,
                    GOODBYE_AND_DIE_HOSTILE_SPACE_2,
                    GOODBYE_AND_DIE_HOSTILE_SPACE_3,
                    GOODBYE_AND_DIE_HOSTILE_SPACE_4,
                ],
                3,
            ),
            BYE_ZEX => {
                self.api.npc(GOODBYE_ZEX as i32);
                self.api.segue(0);
            }
            _ => {
                let visits = self.api.get(StoryKey::VUX_STACK_1);
                let response = match visits {
                    4 => Some(NOT_ACCEPTED_1),
                    5 => Some(NOT_ACCEPTED_2),
                    6 => Some(NOT_ACCEPTED_3),
                    7 => Some(NOT_ACCEPTED_4),
                    8 => Some(NOT_ACCEPTED_5),
                    9 => Some(NOT_ACCEPTED_6),
                    10 => Some(NOT_ACCEPTED_7),
                    11 => Some(NOT_ACCEPTED_8),
                    12 => Some(NOT_ACCEPTED_9),
                    13 => Some(TRUTH),
                    _ => None,
                };
                if let Some(phrase) = response {
                    self.api.npc(phrase as i32);
                }
                self.api.set(StoryKey::VUX_STACK_1, visits.wrapping_add(1));
            }
        }
    }

    pub(crate) fn normal(&mut self, response: i32) {
        match response as u32 {
            WHY_SO_MEAN => {
                self.api.npc(URQUAN_SLAVES as i32);
                self.api.set(StoryKey::VUX_STACK_1, 1);
            }
            DEEPER_REASON => {
                self.api.npc(OLD_INSULT as i32);
                self.api.set(StoryKey::VUX_STACK_1, 2);
            }
            IF_WE_APOLOGIZE => {
                self.api.npc(PROBABLY_NOT as i32);
                self.api.set(StoryKey::VUX_STACK_1, 3);
            }
            WHATS_UP_HOSTILE => {
                let (phrase, next) = hostile_info(self.api.get(StoryKey::VUX_INFO));
                if let Some(phrase) = phrase {
                    self.api.npc(phrase as i32);
                }
                self.api.set(StoryKey::VUX_INFO, next);
                self.api.disable(WHATS_UP_HOSTILE as u16);
            }
            _ => {}
        }

        let topic = match self.api.get(StoryKey::VUX_STACK_1) {
            0 => Some(WHY_SO_MEAN),
            1 => Some(DEEPER_REASON),
            2 => Some(IF_WE_APOLOGIZE),
            3 => Some(TRY_ANY_WAY),
            stack @ 4..=13 => Some(
                [
                    APOLOGY_1, APOLOGY_2, APOLOGY_3, APOLOGY_4, APOLOGY_5, APOLOGY_6, APOLOGY_7,
                    APOLOGY_8, APOLOGY_9, APOLOGY_10,
                ][usize::from(stack - 4)],
            ),
            _ => None,
        };
        if let Some(topic) = topic {
            self.offer(
                topic,
                if topic == TRY_ANY_WAY || (APOLOGY_1..=APOLOGY_10).contains(&topic) {
                    Handler::Combat
                } else {
                    Handler::Normal
                },
            );
        }
        let threats = [
            KILL_YOU_SQUIDS_1,
            KILL_YOU_SQUIDS_2,
            KILL_YOU_SQUIDS_3,
            KILL_YOU_SQUIDS_4,
        ];
        if let Some(phrase) = threats.get(self.api.get(StoryKey::VUX_STACK_2) as usize) {
            self.offer(*phrase, Handler::Combat);
        }
        if self.api.enabled(WHATS_UP_HOSTILE as u16) {
            self.offer(WHATS_UP_HOSTILE, Handler::Normal);
        }
        if self.api.get(StoryKey::VUX_STACK_1) > 13 {
            let friends = [
                CANT_WE_BE_FRIENDS_1,
                CANT_WE_BE_FRIENDS_2,
                CANT_WE_BE_FRIENDS_3,
                CANT_WE_BE_FRIENDS_4,
            ];
            if let Some(phrase) = friends.get(self.api.get(StoryKey::VUX_STACK_3) as usize) {
                self.offer(*phrase, Handler::Combat);
            }
        }
        self.offer(BYE_HOSTILE_SPACE, Handler::Combat);
    }

    pub fn initialize(&mut self) {
        let peaceful = (self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 6)) != 0
            || self.api.activity() as u8 == ActivityKind::WonLastBattle as u8;
        self.api.segue(if peaceful { 0 } else { 1 });
    }

    pub fn intro(&mut self) {
        if self.api.activity() as u8 == ActivityKind::WonLastBattle as u8 {
            self.api.npc(OUT_TAKES as i32);
            self.api.segue(0);
            return;
        }
        if (self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 6)) != 0 {
            self.menagerie(NULL_PHRASE as i32);
            return;
        }
        if (self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 7)) != 0 {
            self.counter(
                StoryKey::VUX_HOME_VISITS,
                &[
                    HOMEWORLD_HELLO_1,
                    HOMEWORLD_HELLO_2,
                    HOMEWORLD_HELLO_3,
                    HOMEWORLD_HELLO_4,
                ],
                3,
            );
        } else {
            self.counter(
                StoryKey::VUX_VISITS,
                &[SPACE_HELLO_1, SPACE_HELLO_2, SPACE_HELLO_3, SPACE_HELLO_4],
                3,
            );
        }
        self.normal(NULL_PHRASE as i32);
    }
}
