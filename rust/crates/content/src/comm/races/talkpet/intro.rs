//! Opening lines and visit routing for the talking pet.

use super::{phrases::*, Dialogue, StoryKey, TalkpetApi};

impl<A: TalkpetApi> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if (i32::from(self.api.activity()) as u8 as i32) == 5 {
            self.api.npc(OUT_TAKES);
            self.api.segue(0);
            return;
        }
        if (i32::from(self.api.activity()) as u8 as i32) == 1 {
            self.greet_departing_human();
        } else if self.api.get(StoryKey::READY_TO_CONFUSE_URQUAN) != 0 {
            self.greet_urquan();
        } else if self.api.get(StoryKey::TALKING_PET_ON_SHIP) != 0 {
            self.greet_on_ship();
        } else if self.api.npc_ships() {
            self.greet_at_umgah();
        } else {
            self.greet_without_umgah_ships();
        }
    }

    fn greet_departing_human(&mut self) {
        self.api.set(StoryKey::SHIP_TO_COMPEL, 0);
        self.api.segue(1);
        if (i32::from(self.api.flags()) & 32) == 0 {
            self.api.npc(HUMAN_PEP_TALK);
        } else {
            self.api.npc(CYBORG_PEP_TALK);
        }
    }

    fn greet_urquan(&mut self) {
        self.api.set(StoryKey::SHIP_TO_COMPEL, 0);
        self.api.set(StoryKey::READY_TO_CONFUSE_URQUAN, 0);
        self.api.set(StoryKey::AWARE_OF_SAMATRA, 1);
        if i32::from(self.api.get(StoryKey::CHMMR_BOMB_STATE)) != 3 {
            self.api.npc(HAVENT_GOT_EVERYTHING);
            if self.api.get(StoryKey::UTWIG_BOMB_ON_SHIP) == 0 {
                self.api.npc(NEED_BOMB);
            } else {
                self.api.npc(SOUP_UP_BOMB);
            }
            self.api.segue(0);
        } else if self.api.get(StoryKey::URQUAN_MESSED_UP) != 0 {
            self.api.npc(HELLO_AFTER_COMPEL_URQUAN);
            self.api.segue(0);
        } else {
            self.api.npc(I_SENSE_MY_SLAVES);
            self.mind_fuck_urquan(0_u16 as i32);
        }
    }

    fn greet_on_ship(&mut self) {
        let mut visits = i32::from(self.api.get(StoryKey::TALKING_PET_VISITS));
        if self.api.get(StoryKey::TAALO_PROTECTOR_ON_SHIP) == 0 && visits == 0 {
            visits = (visits + 1) as u8 as i32;
        }
        let next = self.api.say_numbered(
            visits as u8,
            &[
                HELLO_AS_DEVICE_1,
                HELLO_AS_DEVICE_2,
                HELLO_AS_DEVICE_3,
                HELLO_AS_DEVICE_4,
                HELLO_AS_DEVICE_5,
                HELLO_AS_DEVICE_6,
                HELLO_AS_DEVICE_7,
                HELLO_AS_DEVICE_8,
            ],
        );
        self.api.set(StoryKey::TALKING_PET_VISITS, next);
        self.pet_device(0_u16 as i32);
    }

    fn greet_at_umgah(&mut self) {
        let mut visits = i32::from(self.api.get(StoryKey::TALKING_PET_HOME_VISITS));
        let response = visits;
        visits = (visits + 1) as u8 as i32;
        match response {
            0 => {
                self.api.set(StoryKey::UMGAH_VISITS, 0);
                self.api.npc(HELLO_AT_UMGAH);
            }
            1 => self.api.npc(HYPNOTIZE_AGAIN_1),
            2 => self.api.npc(HYPNOTIZE_AGAIN_2),
            3 => self.api.npc(HYPNOTIZE_AGAIN_3),
            4 => {
                self.api.npc(HYPNOTIZE_AGAIN_4);
                visits = (visits - 1) as u8 as i32;
            }
            _ => {}
        }
        self.api
            .set(StoryKey::TALKING_PET_HOME_VISITS, visits as u8);
        if visits == 1 {
            self.compel_player(0_u16 as i32);
        } else if self.api.get(StoryKey::TAALO_PROTECTOR_ON_SHIP) == 0 {
            self.api.set(StoryKey::PLAYER_HYPNOTIZED, 1);
            self.api.segue(0);
        } else {
            self.api.npc(CANT_COMPEL);
            self.api.segue(1);
        }
    }

    fn greet_without_umgah_ships(&mut self) {
        if self.api.umgah_alive() {
            self.api.npc(LETS_MAKE_A_DEAL);
        } else {
            self.api.npc(UMGAH_ALL_GONE);
            if self.api.get(StoryKey::TALKING_PET_HOME_VISITS) == 0
                || self.api.get(StoryKey::TAALO_PROTECTOR_ON_SHIP) == 0
            {
                self.api.disable(HOW_TRUST as u16);
            }
        }
        self.pet_deal(0_u16 as i32);
    }
}
