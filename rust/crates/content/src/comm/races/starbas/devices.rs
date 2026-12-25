//! Hayes's reports on the devices the flagship carries.

use super::{phrases::*, Dialogue, StarbaseApi, StoryKey};

struct Device {
    held: StoryKey,
    /// The exact value `held` must have, or `None` for any non-zero value.
    state: Option<u8>,
    discussed: StoryKey,
    report: u16,
}

const fn device(held: StoryKey, discussed: StoryKey, report: u16) -> Device {
    Device {
        held,
        state: None,
        discussed,
        report,
    }
}

const fn ultron(state: u8, report: u16) -> Device {
    Device {
        held: StoryKey::ULTRON_CONDITION,
        state: Some(state),
        discussed: StoryKey::DISCUSSED_ULTRON,
        report,
    }
}

/// One report covers all three egg casings.
const EGG_CASINGS_DISCUSSED: [StoryKey; 3] = [
    StoryKey::DISCUSSED_EGG_CASING0,
    StoryKey::DISCUSSED_EGG_CASING1,
    StoryKey::DISCUSSED_EGG_CASING2,
];

/// Devices in device-number order, which is the order Hayes reports them.
const DEVICES: [Device; 24] = [
    device(
        StoryKey::PORTAL_SPAWNER_ON_SHIP,
        StoryKey::DISCUSSED_PORTAL_SPAWNER,
        ABOUT_PORTAL,
    ),
    device(
        StoryKey::TALKING_PET_ON_SHIP,
        StoryKey::DISCUSSED_TALKING_PET,
        ABOUT_TALKPET,
    ),
    device(
        StoryKey::UTWIG_BOMB_ON_SHIP,
        StoryKey::DISCUSSED_UTWIG_BOMB,
        ABOUT_BOMB,
    ),
    device(
        StoryKey::SUN_DEVICE_ON_SHIP,
        StoryKey::DISCUSSED_SUN_EFFICIENCY,
        ABOUT_SUN,
    ),
    device(
        StoryKey::ROSY_SPHERE_ON_SHIP,
        StoryKey::DISCUSSED_ROSY_SPHERE,
        ABOUT_SPHERE,
    ),
    device(
        StoryKey::AQUA_HELIX_ON_SHIP,
        StoryKey::DISCUSSED_AQUA_HELIX,
        ABOUT_HELIX,
    ),
    device(
        StoryKey::CLEAR_SPINDLE_ON_SHIP,
        StoryKey::DISCUSSED_CLEAR_SPINDLE,
        ABOUT_SPINDLE,
    ),
    ultron(1, ABOUT_ULTRON_0),
    ultron(2, ABOUT_ULTRON_1),
    ultron(3, ABOUT_ULTRON_2),
    ultron(4, ABOUT_ULTRON_3),
    device(
        StoryKey::MAIDENS_ON_SHIP,
        StoryKey::DISCUSSED_MAIDENS,
        ABOUT_MAIDENS,
    ),
    device(
        StoryKey::UMGAH_BROADCASTERS_ON_SHIP,
        StoryKey::DISCUSSED_UMGAH_HYPERWAVE,
        ABOUT_UCASTER,
    ),
    device(
        StoryKey::BURV_BROADCASTERS_ON_SHIP,
        StoryKey::DISCUSSED_BURVIX_HYPERWAVE,
        ABOUT_BCASTER,
    ),
    device(
        StoryKey::TAALO_PROTECTOR_ON_SHIP,
        StoryKey::DISCUSSED_TAALO_PROTECTOR,
        ABOUT_SHIELD,
    ),
    device(
        StoryKey::EGG_CASE0_ON_SHIP,
        StoryKey::DISCUSSED_EGG_CASING0,
        ABOUT_EGGCASE_0,
    ),
    device(
        StoryKey::EGG_CASE1_ON_SHIP,
        StoryKey::DISCUSSED_EGG_CASING1,
        ABOUT_EGGCASE_0,
    ),
    device(
        StoryKey::EGG_CASE2_ON_SHIP,
        StoryKey::DISCUSSED_EGG_CASING2,
        ABOUT_EGGCASE_0,
    ),
    device(
        StoryKey::SYREEN_SHUTTLE_ON_SHIP,
        StoryKey::DISCUSSED_SYREEN_SHUTTLE,
        ABOUT_SHUTTLE,
    ),
    device(
        StoryKey::VUX_BEAST_ON_SHIP,
        StoryKey::DISCUSSED_VUX_BEAST,
        ABOUT_VUXBEAST0,
    ),
    device(
        StoryKey::DESTRUCT_CODE_ON_SHIP,
        StoryKey::DISCUSSED_DESTRUCT_CODE,
        ABOUT_DESTRUCT,
    ),
    device(
        StoryKey::PORTAL_KEY_ON_SHIP,
        StoryKey::DISCUSSED_URQUAN_WARP,
        ABOUT_WARPPOD,
    ),
    device(
        StoryKey::ARTIFACT_2_ON_SHIP,
        StoryKey::DISCUSSED_ARTIFACT_2,
        ABOUT_ARTIFACT_2,
    ),
    device(
        StoryKey::ARTIFACT_3_ON_SHIP,
        StoryKey::DISCUSSED_ARTIFACT_3,
        ABOUT_ARTIFACT_3,
    ),
];

impl<A: StarbaseApi> Dialogue<'_, A> {
    /// Reports whether there are devices to discuss, and discusses them if `talk_about` is set.
    pub(crate) fn discuss_devices(&mut self, talk_about: bool) -> bool {
        let mut vux_beast_index = 0;
        let mut phrase_index = 2;
        if talk_about {
            self.api.npc(i32::from(DEVICE_HEAD));
        }
        for device in &DEVICES {
            if !self.has_undiscussed(device) {
                continue;
            }
            self.mark_discussed(device, u8::from(talk_about));
            if talk_about {
                if phrase_index > 2 {
                    self.api.npc(i32::from(BETWEEN_DEVICES));
                }
                self.api.npc(i32::from(device.report));
                if device.report == ABOUT_VUXBEAST0 {
                    phrase_index += 1;
                    vux_beast_index = phrase_index;
                    self.api.npc(i32::from(ABOUT_VUXBEAST1));
                }
            }
            phrase_index += 2;
        }
        if talk_about {
            self.api.npc(i32::from(DEVICE_TAIL));
            if vux_beast_index != 0 {
                self.api.talk_segue(vux_beast_index - 1);
                self.api.talking_animation(false);
                self.api.talk_segue(vux_beast_index);
                self.api.talking_animation(true);
                self.api.talk_segue(!0_u16);
            }
        }
        phrase_index > 2
    }

    fn has_undiscussed(&self, device: &Device) -> bool {
        let held = self.api.get(device.held);
        device.state.map_or(held != 0, |state| held == state) && self.api.get(device.discussed) == 0
    }

    fn mark_discussed(&mut self, device: &Device, discussed: u8) {
        if EGG_CASINGS_DISCUSSED.contains(&device.discussed) {
            for key in EGG_CASINGS_DISCUSSED {
                self.api.set(key, discussed);
            }
        } else {
            self.api.set(device.discussed, discussed);
        }
    }
}
