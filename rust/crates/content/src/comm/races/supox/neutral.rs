//! Conversations with the Supox before they become allies.

use super::{phrases::*, AllianceApi, Dialogue, Handler, StoryKey, UTWIG_SHIP};
use crate::comm::races::script::{Name, TextFragment};

impl<A: AllianceApi<Handler>> Dialogue<'_, A> {
    pub(crate) fn neutral_supox(&mut self, r: u16) {
        let Some(last_topic) = self.answer_neutral_question(r) else {
            return;
        };
        let (mut topics, introduction) = self.introduction_topics();
        let ultron_condition = self.api.get(StoryKey::ULTRON_CONDITION);
        if ultron_condition == 0 {
            topics[2] = self.utwig_topic();
        }
        self.offer_neutral_topic(&topics, last_topic, &introduction);
        for topic in 0..topics.len() {
            if topic != last_topic {
                self.offer_neutral_topic(&topics, topic, &introduction);
            }
        }
        self.offer_ultron_progress(ultron_condition);
        self.api
            .response(BYE_NEUTRAL, Handler::ExitConversation, &[]);
    }

    /// Returns the topic to offer first, or `None` when the answer already
    /// offered its own replies.
    fn answer_neutral_question(&mut self, r: u16) -> Option<usize> {
        match r {
            I_AM0 | MY_SHIP0 | FROM_ALLIANCE0 | ARE_YOU_COPYING | WHY_COPY => {
                self.answer_introduction(r);
            }
            TELL_US_OF_YOUR_SPECIES => {
                self.api.npc(i32::from(OUR_SPECIES));
                self.api.set(StoryKey::SUPOX_STACK2, 1_u8);
                return Some(1);
            }
            PLANTS_ARENT_INTELLIGENT => {
                self.api.npc(i32::from(PROVES_WERE_SPECIAL));
                self.api.set(StoryKey::SUPOX_STACK2, 2_u8);
            }
            ANYONE_AROUND_HERE | WHAT_RELATION_TO_UTWIG | WHATS_WRONG_WITH_UTWIG => {
                self.discuss_utwig(r);
                return Some(2);
            }
            WHATS_ULTRON => {
                self.hand_over_ultron();
                return None;
            }
            GOT_FIXED_ULTRON => self.advise_on_ultron(GOOD_GIVE_TO_UTWIG),
            LOOK_I_REPAIRED_LOTS => self.advise_on_ultron(ALMOST_THERE),
            LOOK_I_SLIGHTLY_REPAIRED => self.advise_on_ultron(GREAT_DO_MORE),
            WHERE_GET_REPAIRS => self.advise_on_ultron(ANCIENT_RHYME),
            _ => {}
        }
        Some(0)
    }

    fn answer_introduction(&mut self, r: u16) {
        let (line, stage) = match r {
            I_AM0 => (WE_ARE_SUPOX, 1_u8),
            MY_SHIP0 => (OUR_SHIP, 2_u8),
            FROM_ALLIANCE0 => (FROM_SUPOX, 3_u8),
            ARE_YOU_COPYING => (YEAH_SORRY, 4_u8),
            _ => (SYMBIOTS, 5_u8),
        };
        self.api.npc(i32::from(line));
        self.api.set(StoryKey::SUPOX_STACK1, stage);
        if stage <= 3 {
            self.api.disable(r);
        }
    }

    fn discuss_utwig(&mut self, r: u16) {
        let (line, news) = match r {
            ANYONE_AROUND_HERE => (UTWIG_NEARBY, 1_u8),
            WHAT_RELATION_TO_UTWIG => (UTWIG_ALLIES, 1_u8),
            _ => (BROKE_ULTRON, 2_u8),
        };
        self.api.npc(i32::from(line));
        self.api.set(StoryKey::SUPOX_WAR_NEWS, news);
        if r == ANYONE_AROUND_HERE {
            self.api.track(UTWIG_SHIP);
        }
    }

    fn hand_over_ultron(&mut self) {
        self.api.npc(i32::from(TAKE_ULTRON));
        self.api.set(StoryKey::SUPOX_WAR_NEWS, 0_u8);
        self.api.set(StoryKey::ULTRON_CONDITION, 1_u8);
        self.api
            .response(WHAT_DO_I_DO_NOW, Handler::ExitConversation, &[]);
        self.api
            .response(THANKS_NOW_WE_EAT_YOU, Handler::ExitConversation, &[]);
    }

    fn advise_on_ultron(&mut self, line: u16) {
        self.api.npc(i32::from(line));
        self.api.set(StoryKey::SUPOX_ULTRON_HELP, 1_u8);
    }

    /// The introduction and species topics, with the text of the introduction.
    /// The species topic waits until the introductions are over.
    fn introduction_topics(&mut self) -> ([u16; 3], Vec<TextFragment>) {
        let species = match self.api.get(StoryKey::SUPOX_STACK2) {
            0 => TELL_US_OF_YOUR_SPECIES,
            1 => PLANTS_ARENT_INTELLIGENT,
            _ => 0,
        };
        match self.api.get(StoryKey::SUPOX_STACK1) {
            0 => (
                [I_AM0, 0, 0],
                vec![
                    TextFragment::phrase(I_AM0),
                    TextFragment::Name(Name::Commander),
                    TextFragment::phrase(I_AM1),
                ],
            ),
            1 => (
                [MY_SHIP0, 0, 0],
                vec![
                    TextFragment::phrase(MY_SHIP0),
                    TextFragment::Name(Name::Ship),
                    TextFragment::phrase(MY_SHIP1),
                ],
            ),
            2 => {
                let mut fragments = vec![TextFragment::phrase(FROM_ALLIANCE0)];
                fragments.extend(self.api.alliance_fragments(NAME_1));
                fragments.push(TextFragment::phrase(FROM_ALLIANCE1));
                ([FROM_ALLIANCE0, 0, 0], fragments)
            }
            3 => ([ARE_YOU_COPYING, 0, 0], Vec::new()),
            4 => ([WHY_COPY, 0, 0], Vec::new()),
            _ => ([0, species, 0], Vec::new()),
        }
    }

    fn utwig_topic(&self) -> u16 {
        match self.api.get(StoryKey::SUPOX_WAR_NEWS) {
            0 => {
                let knows_utwig = [
                    StoryKey::UTWIG_VISITS,
                    StoryKey::UTWIG_HOME_VISITS,
                    StoryKey::BOMB_VISITS,
                ]
                .into_iter()
                .any(|visits| self.api.get(visits) != 0);
                if knows_utwig {
                    WHAT_RELATION_TO_UTWIG
                } else {
                    ANYONE_AROUND_HERE
                }
            }
            1 => WHATS_WRONG_WITH_UTWIG,
            2 => WHATS_ULTRON,
            _ => 0,
        }
    }

    fn offer_neutral_topic(
        &mut self,
        topics: &[u16; 3],
        topic: usize,
        introduction: &[TextFragment],
    ) {
        let phrase = topics[topic];
        if phrase != 0 {
            let fragments = if topic == 0 { introduction } else { &[] };
            self.api.response(phrase, Handler::NeutralSupox, fragments);
        }
    }

    fn offer_ultron_progress(&mut self, ultron_condition: u8) {
        if self.api.get(StoryKey::SUPOX_ULTRON_HELP) != 0 {
            return;
        }
        let progress = match ultron_condition {
            1 => WHERE_GET_REPAIRS,
            2 => LOOK_I_SLIGHTLY_REPAIRED,
            3 => LOOK_I_REPAIRED_LOTS,
            4 => GOT_FIXED_ULTRON,
            _ => return,
        };
        self.api.response(progress, Handler::NeutralSupox, &[]);
    }
}
