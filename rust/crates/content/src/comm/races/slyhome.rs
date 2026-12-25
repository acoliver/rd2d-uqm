//! Slyhome dialogue state machine — ported from C.
//!
//! @plan PLAN-20260724-MAINLOOP-AND-COMM.P13-15

use crate::comm::races::script::{Name, TextFragment};

pub(crate) use uqm_engine::StoryKey;

mod home;
mod phrases;
mod probe;
mod program;
use phrases::*;

pub(crate) mod api;
pub(crate) use api::SlyhomeApi;

pub(crate) const HOME_TOPICS: [u32; 7] = [
    WE_ARE_US0,
    WHAT_OTHER_VISITORS,
    ANY_OTHER_VISITORS,
    WHAT_ABOUT_SENTIENT_MILIEU,
    WHO_ELSE,
    PRECURSORS_YOW,
    MUST_KNOW_MORE,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    Exit,
    Home,
    Human,
    Alien,
    Probe,
    Function,
    Bug,
    Fix,
}
pub struct Dialogue<'a, A> {
    pub api: &'a mut A,
}

impl<A: SlyhomeApi> Dialogue<'_, A> {
    pub fn initialize(&mut self) {
        self.api.segue(0);
    }
    pub fn handle(&mut self, h: Handler, r: i32) {
        match h {
            Handler::Exit => self.exit(r),
            Handler::Home => self.home(r),
            Handler::Human => self.human(r),
            Handler::Alien => self.alien(r),
            Handler::Probe => self.probe(r),
            Handler::Function => self.function(r),
            Handler::Bug => self.bug(r),
            Handler::Fix => self.fix(r),
        }
    }
    pub(crate) fn offer(&mut self, p: u32, h: Handler) {
        let introduction = [
            TextFragment::phrase(WE_ARE_US0 as u16),
            TextFragment::Name(Name::Commander),
            TextFragment::phrase(WE_ARE_US1 as u16),
            TextFragment::Name(Name::Ship),
            TextFragment::phrase(WE_ARE_US2 as u16),
        ];
        let fragments: &[TextFragment] = if p == WE_ARE_US0 { &introduction } else { &[] };
        self.api.response(p as u16, h, fragments);
    }
    /// Offers the current topic first and the others in order. Returns whether
    /// any topic was left to offer.
    fn offer_topics(&mut self, topics: [Option<u32>; 3], current: usize, h: Handler) -> bool {
        for i in std::iter::once(current).chain((0..3).filter(|&i| i != current)) {
            if let Some(topic) = topics[i] {
                self.offer(topic, h);
            }
        }
        topics.iter().any(Option::is_some)
    }
    fn next_topic(&self, stage: StoryKey, topics: &[u32]) -> Option<u32> {
        topics.get(usize::from(self.api.get(stage))).copied()
    }
    pub(crate) fn human(&mut self, r: i32) {
        let (line, key, value) = match r as u32 {
            HAPPY_TO_TELL_MORE => (TELL_MORE, Some(StoryKey::SLYLANDRO_STACK4), 1),
            WOULD_YOU_LIKE_TO_KNOW_MORE => (YES_TELL_MORE, None, 0),
            WE_COME_FROM_EARTH => (OK_EARTH, Some(StoryKey::SLYLANDRO_KNOW_EARTH), 1),
            WE_EXPLORE => (OK_EXPLORE, Some(StoryKey::SLYLANDRO_KNOW_EXPLORE), 1),
            WE_FIGHT_URQUAN => (URQUAN_NICE_GUYS, Some(StoryKey::SLYLANDRO_KNOW_URQUAN), 1),
            NOT_SAME_URQUAN => (PERSONALITY_CHANGE, Some(StoryKey::SLYLANDRO_KNOW_URQUAN), 2),
            WE_GATHER => (MAYBE_INTERESTED, Some(StoryKey::SLYLANDRO_KNOW_GATHER), 1),
            _ => (0, None, 0),
        };
        if line != 0 {
            self.api.npc(line as i32);
        }
        if let Some(key) = key {
            self.api.set(key, value);
        }
        if self.api.get(StoryKey::SLYLANDRO_KNOW_URQUAN) == 1 {
            self.offer(NOT_SAME_URQUAN, Handler::Human);
        }
        let mut information_left = self.api.get(StoryKey::SLYLANDRO_KNOW_URQUAN) == 1;
        for (key, p) in [
            (StoryKey::SLYLANDRO_KNOW_EARTH, WE_COME_FROM_EARTH),
            (StoryKey::SLYLANDRO_KNOW_EXPLORE, WE_EXPLORE),
            (StoryKey::SLYLANDRO_KNOW_URQUAN, WE_FIGHT_URQUAN),
            (StoryKey::SLYLANDRO_KNOW_GATHER, WE_GATHER),
        ] {
            if self.api.get(key) == 0 {
                self.offer(p, Handler::Human);
                information_left = true;
            }
        }
        self.offer(ENOUGH_ABOUT_ME, Handler::Home);
        if !information_left {
            self.api.set(StoryKey::SLYLANDRO_STACK4, 2);
        }
    }
    pub(crate) fn alien(&mut self, r: i32) {
        let (line, disable) = match r as u32 {
            LIKE_MORE_ABOUT_YOU => (SURE_KNOW_WHAT, false),
            WHAT_ABOUT_HOME => (ABOUT_HOME, true),
            WHAT_ABOUT_CULTURE => (ABOUT_CULTURE, true),
            WHAT_ABOUT_HISTORY => (ABOUT_HISTORY, true),
            WHAT_ABOUT_BIOLOGY => (ABOUT_BIOLOGY, true),
            _ => (0, false),
        };
        if line != 0 {
            self.api.npc(line as i32);
        }
        if disable {
            self.api.disable(r as u16);
        }
        let mut information_left = false;
        for p in [
            WHAT_ABOUT_HOME,
            WHAT_ABOUT_CULTURE,
            WHAT_ABOUT_HISTORY,
            WHAT_ABOUT_BIOLOGY,
        ] {
            if self.api.enabled(p as u16) {
                information_left = true;
                self.offer(p, Handler::Alien);
            }
        }
        self.offer(ENOUGH_INFO, Handler::Home);
        if !information_left {
            self.api.disable(LIKE_MORE_ABOUT_YOU as u16);
        }
    }
    pub(crate) fn exit(&mut self, _r: i32) {
        self.api.segue(0);
        self.api
            .npc(if self.api.get(StoryKey::SLYLANDRO_HOME_VISITS) == 1 {
                GOODBYE_1 as i32
            } else {
                GOODBYE_2 as i32
            });
    }
    pub fn intro(&mut self) {
        if self.api.get(StoryKey::SLYLANDRO_KNOW_BROKEN) != 0
            && self.api.get(StoryKey::RECALL_VISITS) == 0
        {
            self.api.npc(RECALL_PROGRAM_1 as i32);
            self.api.set(StoryKey::RECALL_VISITS, 1);
        } else {
            let n = self.api.get(StoryKey::SLYLANDRO_HOME_VISITS);
            if let Some(&p) = [HELLO_1, HELLO_2, HELLO_3, HELLO_4].get(n as usize) {
                self.api.npc(p as i32);
            }
            self.api.set(
                StoryKey::SLYLANDRO_HOME_VISITS,
                if n == 3 { n } else { n.wrapping_add(1) },
            );
        }
        self.home(0);
    }
}

// ---------------------------------------------------------------------------
// Resource keys (from resinst.h)
// ---------------------------------------------------------------------------

pub(crate) const RACE_PMAP_ANIM: &std::ffi::CStr = c"comm.slylandro.graphics";
pub(crate) const RACE_FONT: &std::ffi::CStr = c"comm.slylandro.font";
pub(crate) const RACE_COLOR_MAP: &std::ffi::CStr = c"comm.slylandro.colortable";
pub(crate) const RACE_MUSIC: &std::ffi::CStr = c"comm.slylandro.music";
pub(crate) const RACE_CONVERSATION_PHRASES: &std::ffi::CStr = c"comm.slylandro.dialogue";

#[cfg(test)]
#[path = "slyhome/tests.rs"]
mod branch_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resource_keys_are_null_terminated() {
        assert_eq!(RACE_PMAP_ANIM.to_bytes_with_nul().last(), Some(&0));
        assert_eq!(RACE_FONT.to_bytes_with_nul().last(), Some(&0));
        assert_eq!(RACE_COLOR_MAP.to_bytes_with_nul().last(), Some(&0));
        assert_eq!(RACE_MUSIC.to_bytes_with_nul().last(), Some(&0));
    }

    #[test]
    fn test_game_state_keys_exist() {
        assert!(
            uqm_engine::StoryKey::from_name("DESTRUCT_CODE_ON_SHIP").is_some(),
            "missing game state key: DESTRUCT_CODE_ON_SHIP"
        );
        assert!(
            uqm_engine::StoryKey::from_name("PLAYER_KNOWS_EFFECTS").is_some(),
            "missing game state key: PLAYER_KNOWS_EFFECTS"
        );
        assert!(
            uqm_engine::StoryKey::from_name("PLAYER_KNOWS_PRIORITY").is_some(),
            "missing game state key: PLAYER_KNOWS_PRIORITY"
        );
        assert!(
            uqm_engine::StoryKey::from_name("PLAYER_KNOWS_PROBE").is_some(),
            "missing game state key: PLAYER_KNOWS_PROBE"
        );
        assert!(
            uqm_engine::StoryKey::from_name("PLAYER_KNOWS_PROGRAM").is_some(),
            "missing game state key: PLAYER_KNOWS_PROGRAM"
        );
    }
}

pub mod descriptor;
