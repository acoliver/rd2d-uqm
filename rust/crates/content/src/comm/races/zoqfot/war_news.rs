//! News of the war between the Ur-Quan and the Kohr-Ah.

use super::{phrases::*, Dialogue, StoryKey, ZoqApi};

const KOHRAH_FRENZY: &[u16] = &[
    KOHRAH_FRENZY0,
    KOHRAH_FRENZY1,
    KOHRAH_FRENZY2,
    KOHRAH_FRENZY3,
    KOHRAH_FRENZY4,
    KOHRAH_FRENZY5,
    KOHRAH_FRENZY6,
    KOHRAH_FRENZY7,
    KOHRAH_FRENZY8,
    KOHRAH_FRENZY9,
    KOHRAH_FRENZY10,
    KOHRAH_FRENZY11,
];
const UTWIG_DELAY: &[u16] = &[
    UTWIG_DELAY0,
    UTWIG_DELAY1,
    UTWIG_DELAY2,
    UTWIG_DELAY3,
    UTWIG_DELAY4,
    UTWIG_DELAY5,
    UTWIG_DELAY6,
    UTWIG_DELAY7,
    UTWIG_DELAY8,
    UTWIG_DELAY9,
    UTWIG_DELAY10,
    UTWIG_DELAY11,
    UTWIG_DELAY12,
    UTWIG_DELAY13,
];
const URQUAN_NEARLY_GONE: &[u16] = &[
    URQUAN_NEARLY_GONE0,
    URQUAN_NEARLY_GONE1,
    URQUAN_NEARLY_GONE2,
    URQUAN_NEARLY_GONE3,
    URQUAN_NEARLY_GONE4,
    URQUAN_NEARLY_GONE5,
];
const KOHRAH_WINNING: &[u16] = &[
    KOHRAH_WINNING0,
    KOHRAH_WINNING1,
    KOHRAH_WINNING2,
    KOHRAH_WINNING3,
    KOHRAH_WINNING4,
    KOHRAH_WINNING5,
    KOHRAH_WINNING6,
    KOHRAH_WINNING7,
    KOHRAH_WINNING8,
    KOHRAH_WINNING9,
];
const NO_WAR_NEWS: &[u16] = &[NO_WAR_NEWS0, NO_WAR_NEWS1];

/// Bits of `ZOQFOT_KNOW_MASK`, one for each piece of news already told.
const TOLD_UTWIG_DELAY: u8 = 1;
const TOLD_KOHRAH_WINNING: u8 = 2;
const TOLD_URQUAN_NEARLY_GONE: u8 = 4;
const TOLD_KOHRAH_FRENZY: u8 = 8;

impl<A: ZoqApi> Dialogue<'_, A> {
    pub(super) fn tell_war_news(&mut self) {
        let mission = self.api.get(StoryKey::UTWIG_SUPOX_MISSION);
        let told = self.api.get(StoryKey::ZOQFOT_KNOW_MASK);
        let (lines, news) = self.latest_war_news(mission, told);
        self.exchange(lines);
        self.api.set(StoryKey::ZOQFOT_KNOW_MASK, told | news);
        self.api.disable(ANY_WAR_NEWS);
    }

    /// The lines to say, and the news they tell.
    fn latest_war_news(&self, mission: u8, told: u8) -> (&'static [u16], u8) {
        if told & TOLD_KOHRAH_FRENZY == 0 && self.api.get(StoryKey::KOHR_AH_FRENZY) != 0 {
            let everything = TOLD_UTWIG_DELAY
                | TOLD_KOHRAH_WINNING
                | TOLD_URQUAN_NEARLY_GONE
                | TOLD_KOHRAH_FRENZY;
            return (KOHRAH_FRENZY, everything);
        }
        if told & TOLD_UTWIG_DELAY == 0 && (1..5).contains(&mission) {
            return (UTWIG_DELAY, TOLD_UTWIG_DELAY);
        }
        let years_left = self.years_until_urquan_defeat(mission);
        if told & TOLD_URQUAN_NEARLY_GONE == 0 && years_left <= 0 {
            (
                URQUAN_NEARLY_GONE,
                TOLD_KOHRAH_WINNING | TOLD_URQUAN_NEARLY_GONE,
            )
        } else if told & TOLD_KOHRAH_WINNING == 0 && years_left == 1 {
            (KOHRAH_WINNING, TOLD_KOHRAH_WINNING)
        } else {
            (NO_WAR_NEWS, 0)
        }
    }

    /// The Utwig and Supox attack delays the defeat by a year. From March, the
    /// last year counts as over.
    fn years_until_urquan_defeat(&self, mission: u8) -> i16 {
        let defeat = 2159 + i16::from(mission != 0);
        let years_left = defeat - self.api.date().0;
        if years_left == 1 && self.api.date().1 > 2 {
            0
        } else {
            years_left
        }
    }
}
