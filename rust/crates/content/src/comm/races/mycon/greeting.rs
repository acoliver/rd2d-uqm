//! How the Mycon open a conversation.

use super::{phrases::*, Dialogue, MyconApi, StoryKey};

const HOMEWORLD_HELLOS: [i32; 8] = [
    HELLO_HOMEWORLD_1,
    HELLO_HOMEWORLD_2,
    HELLO_HOMEWORLD_3,
    HELLO_HOMEWORLD_4,
    HELLO_HOMEWORLD_5,
    HELLO_HOMEWORLD_6,
    HELLO_HOMEWORLD_7,
    HELLO_HOMEWORLD_8,
];
const SPACE_HELLOS: [i32; 8] = [
    HELLO_SPACE_1,
    HELLO_SPACE_2,
    HELLO_SPACE_3,
    HELLO_SPACE_4,
    HELLO_SPACE_5,
    HELLO_SPACE_6,
    HELLO_SPACE_7,
    HELLO_SPACE_8,
];

impl<A: MyconApi> Dialogue<'_, A> {
    pub fn intro(&mut self) {
        if self.api.get(StoryKey::SUN_DEVICE) != 0 {
            self.api
                .say_next(StoryKey::MYCON_VISITS, &[DIE_THIEF, DIE_THIEF_AGAIN]);
            self.api.segue(1);
        } else if self.api.get(StoryKey::MYCON_KNOW_AMBUSH) != 0 {
            self.api.npc(DIE_LIAR);
            self.api.segue(1);
        } else if self.api.get(StoryKey::GLOBAL_FLAGS_AND_DATA) & (1 << 6) != 0 {
            self.api.say_next(
                StoryKey::MYCON_SUN_VISITS,
                &[HELLO_SUN_DEVICE_WORLD_1, HELLO_SUN_DEVICE_WORLD_2],
            );
            self.sun_device(0);
        } else if self.at_homeworld() {
            self.api
                .say_next(StoryKey::MYCON_HOME_VISITS, &HOMEWORLD_HELLOS);
            self.normal_mycon(0);
        } else {
            self.api.say_next(StoryKey::MYCON_VISITS, &SPACE_HELLOS);
            self.normal_mycon(0);
        }
    }
}
