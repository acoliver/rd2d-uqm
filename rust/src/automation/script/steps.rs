//! The payload of each automation step.

use super::{MenuKey, PlayerKey, PlayerSlot};
use crate::automation::campaign_state::StatePredicate;
use crate::automation::scenario::AutomationScene;
use serde::{Deserialize, Serialize};
use uqm_modes::planet_side::cargo::ElementCategory;

fn serialize_scene<S: serde::Serializer>(
    scene: &AutomationScene,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(scene.name())
}

fn serialize_mode<S: serde::Serializer>(
    mode: &crate::automation::mode::GameMode,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(mode.name())
}

/// A `wait_input_ticks` step: consume exactly `count` admitted input
/// callbacks before advancing.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-003, REQ-SCRIPT-004
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitInputTicksStep {
    pub count: u64,
}

/// A `set_menu_key` step: write `value` (0/1) to the owned `key` slot.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-003
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SetMenuKeyStep {
    pub key: MenuKey,
    pub value: u8,
}

/// A `tap_menu_key` step: hold `value` for `hold` admitted input updates,
/// release, then settle for `settle` admitted input callbacks.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-003, REQ-SCRIPT-004
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TapMenuKeyStep {
    pub key: MenuKey,
    pub value: u8,
    pub hold: u64,
    pub settle: u64,
}
/// A `set_player_key` step writes a gameplay control for one local player.
///
/// `player` is 1 or 2 and defaults to 1, the player the flagship is flown
/// by, so scripts that omit it are unchanged.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SetPlayerKeyStep {
    pub key: PlayerKey,
    pub value: u8,
    #[serde(default, skip_serializing_if = "PlayerSlot::is_one")]
    pub player: PlayerSlot,
}

/// A `tap_player_key` step sustains a gameplay control, releases it, and settles.
///
/// `player` is 1 or 2 and defaults to 1; see [`SetPlayerKeyStep::player`].
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TapPlayerKeyStep {
    pub key: PlayerKey,
    pub value: u8,
    pub hold: u64,
    pub settle: u64,
    #[serde(default, skip_serializing_if = "PlayerSlot::is_one")]
    pub player: PlayerSlot,
}

/// A `capture` step: capture the logical surface and publish under `label`.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-003, REQ-SCRIPT-006
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CaptureStep {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<CaptureWhen>,
    /// Require this capture to differ from the previous one.
    ///
    /// Set it wherever the script has just driven a visible transition. A frozen
    /// screen still completes a capture and still records presentations, so
    /// without this a proof can pass while the player sees the previous frame.
    /// It is off by default because a legitimately static screen, such as an
    /// idle menu sampled twice, produces identical pixels.
    #[serde(default)]
    pub expect_change: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CaptureWhen {
    ShipSpinPlaying,
    /// The spin ended naturally or the player left it while it was playing.
    ShipSpinCompleted,
    ShipSpinPickerRestored,
}

/// An `assert_activity` step: assert the live activity word satisfies
/// `(activity & mask) == equals`. Equivalently the asserted bits are set
/// exactly as specified by `equals` within `mask`.
///
/// Per REQ-SCRIPT-004, the relationship `equals & !mask == 0` must hold: no
/// asserted bit may lie outside the mask.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-003, REQ-SCRIPT-004
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityAssertion {
    pub mask: u16,
    pub equals: u16,
}

/// Policy for an incidental fleet encountered while approaching a body.
#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PatrolPolicy {
    #[default]
    Stop,
    Retreat,
    Fight,
}

/// A `navigate_to_planet` step drives the real flagship via player controls.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NavigateToPlanetStep {
    pub planet: u8,
    pub max_ticks: u64,
    /// Hail an interrupting patrol and leave using this offered phrase.
    pub encounter_response: Option<String>,
    #[serde(default)]
    pub patrol_policy: PatrolPolicy,
}

/// Pursue a live interplanetary group using ordinary flight controls.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NavigateToContactStep {
    pub race: u8,
    pub max_ticks: u64,
}

/// A `navigate_to_moon` step targets a generated moon in a planet's inner system.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NavigateToMoonStep {
    pub planet: u8,
    pub moon: u8,
    pub max_ticks: u64,
    /// Hail an interrupting patrol and leave using this offered phrase.
    pub encounter_response: Option<String>,
}

/// A `navigate_to_orbit` step targets the planet itself from its inner system.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NavigateToOrbitStep {
    pub planet: u8,
    pub max_ticks: u64,
    /// Stop at a real Hail/Attack preview during approach, without claiming orbit.
    #[serde(default)]
    pub stop_at_encounter: bool,
    /// Hail an interrupting patrol and leave using this offered phrase.
    pub encounter_response: Option<String>,
    #[serde(default)]
    pub patrol_policy: PatrolPolicy,
}

/// A `navigate_to_hyperspace` step flies the real flagship out of the current
/// solar system with player controls until production enters hyperspace.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NavigateToHyperspaceStep {
    pub max_ticks: u64,
    #[serde(default)]
    pub retreat_encounters: bool,
    /// Hail an interrupting patrol and leave using this offered phrase.
    pub encounter_response: Option<String>,
}

/// Which way the flagship turns.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TurnDirection {
    Right,
    Left,
}

impl TurnDirection {
    /// The name used in scripts and trace labels.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Left => "left",
        }
    }
}

/// A `turn_flagship` step holds a turn key until the live hyperspace flagship
/// has turned exactly `facings` of the sixteen facings, and fails when it has
/// not after `max_ticks` input ticks.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TurnFlagshipStep {
    pub direction: TurnDirection,
    pub facings: u8,
    pub max_ticks: u64,
}

/// A `collect_planet_minerals` step drives the planet-side lander with
/// player input until its hold carries `minimum_units` units of `category`,
/// and fails when it does not within `max_ticks` input ticks.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CollectPlanetMineralsStep {
    pub category: ElementCategory,
    pub minimum_units: u16,
    pub max_ticks: u64,
}

/// A `fight_battle` step fights the running full-game battle with player
/// input: it aims the flagship at the opposing ship and fires until the
/// opposing side loses a ship and the player's side has not, and fails when
/// that does not happen within `max_ticks` input ticks.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FightBattleStep {
    pub max_ticks: u64,
}

/// An `assert_ship_element` step requires the flagship to hold at least
/// `minimum` units of an element category, as `GLOBAL_SIS` records it after
/// the lander returned.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShipElementAssertion {
    pub category: ElementCategory,
    pub minimum: u16,
}

/// Wait until a Rust PlanetSide session has started.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForPlanetSideStartStep {
    pub max_ticks: u64,
}

/// How a PlanetSide session ended, mirroring `SessionOutcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanetSideOutcomeName {
    Returned,
    Destroyed,
    Aborted,
}

impl PlanetSideOutcomeName {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "returned" => Some(Self::Returned),
            "destroyed" => Some(Self::Destroyed),
            "aborted" => Some(Self::Aborted),
            _ => None,
        }
    }

    /// Terminal code recorded by `planet_side::telemetry::finish`.
    #[must_use]
    pub const fn terminal_code(self) -> u32 {
        use uqm_engine::observe_port::planet_side::terminal;
        match self {
            Self::Returned => terminal::RETURNED,
            Self::Destroyed => terminal::DESTROYED,
            Self::Aborted => terminal::ABORTED,
        }
    }
}

impl<'de> Deserialize<'de> for PlanetSideOutcomeName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::from_name(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown planet-side outcome '{raw}', expected returned, destroyed or aborted"
            ))
        })
    }
}

/// Wait until the active Rust PlanetSide session settles with `outcome`.
///
/// This is the oracle for behaviour that must complete without further input,
/// such as a pickup callback that requests takeoff.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForPlanetSideEndStep {
    pub outcome: PlanetSideOutcomeName,
    pub max_ticks: u64,
}

/// Select once when the requested production planet-menu phase is active.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelectPlanetMenuStep {
    pub phase: PlanetMenuPhaseName,
    pub max_ticks: u64,
}

/// Confirm the flagship once the production battle ship picker is active.
///
/// The full game shows the picker only when the player has escorts, so this
/// step fails when no picker appears within `max_ticks`.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PickBattleShipStep {
    pub max_ticks: u64,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanetMenuPhaseName {
    Orbit,
    AutoScan,
    Dispatch,
    LandingSite,
}

/// An `assert_mode` step verifies the live gameplay mode.
///
/// The mode is derived from the game's own observations, so this asserts what
/// the game is doing rather than what the screen looks like. An observation
/// that names no mode, or more than one, fails the run.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModeAssertion {
    #[serde(serialize_with = "serialize_mode")]
    pub mode: crate::automation::mode::GameMode,
}

/// An `assert_scene` step verifies the expected deterministic scene dispatch chain.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SceneAssertion {
    #[serde(serialize_with = "serialize_scene")]
    pub scene: AutomationScene,
}

/// An `assert_dispatch` step validates observed encounter/dialogue IDs.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DispatchAssertion {
    pub encounter: u32,
    pub dialogue: u32,
}

/// Wait for a production communication dispatch to report the requested IDs.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForDispatchStep {
    pub encounter: u32,
    pub dialogue: u32,
    pub max_ticks: u64,
}

/// Assert that the nested production Game Options input loop is active.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GameOptionsAssertion {}

/// Wait until the campaign state satisfies `predicate`, for at most
/// `max_ticks` input callbacks.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForStateStep {
    pub predicate: StatePredicate,
    pub max_ticks: u64,
}

/// Assert that a communication response list has at least `minimum` choices.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CommunicationResponsesAssertion {
    pub minimum: usize,
}

/// Assert that the current battle has completed at least `minimum` real frames.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BattleFramesAssertion {
    pub minimum: u64,
}

/// The no-payload step that snapshots the hyperspace ship's logical position.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecordHyperspacePositionStep {}

/// Assert the hyperspace ship moved at least `minimum_logical_units` since
/// the last `record_hyperspace_position`, measured on `GLOBAL_SIS(log_x/log_y)`.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HyperspaceDisplacementAssertion {
    pub minimum_logical_units: u32,
}

/// Assert the hyperspace ship moved at most `maximum_logical_units` since the
/// last `record_hyperspace_position`, measured on `GLOBAL_SIS(log_x/log_y)`.
/// Zero requires the ship not to have moved at all.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HyperspaceStationaryAssertion {
    pub maximum_logical_units: u32,
}

/// The no-payload step that keeps the hyperspace ship's position for a later
/// `assert_hyperspace_position_restored`. It is separate from
/// `record_hyperspace_position` so a displacement leg between a save and its
/// load does not consume it.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecordSavedHyperspacePositionStep {}

/// Assert the hyperspace ship is exactly (no tolerance, both axes) where
/// `record_saved_hyperspace_position` found it, measured on
/// `GLOBAL_SIS(log_x/log_y)`. After a load this can only hold when the game
/// really restored the saved coordinates.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HyperspacePositionRestoredAssertion {}

/// Assert the flagship's live `FuelOnBoard` and `ResUnits` equal the stated
/// values. A field left out is not checked; at least one must be stated.
///
/// Both are read from `GLOBAL_SIS`, the state `DeltaSISGauges` changes, so
/// the assertion proves a reward or purchase the game really applied. It can
/// only read: nothing here grants fuel or resource units.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShipResourcesAssertion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel_on_board: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub res_units: Option<u32>,
}

/// Wait for the current battle to complete at least `minimum` real frames.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForBattleFramesStep {
    pub minimum: u64,
    pub max_ticks: u64,
}

/// Wait until the running battle has destroyed at least `minimum_ships` ships,
/// counted on `battle_counter` (ships left per side) since the first sample of
/// the battle. Fails when `max_ticks` pass first or the wait did not begin in a
/// battle.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForBattleShipLossStep {
    pub minimum_ships: u32,
    pub max_ticks: u64,
}

/// Wait for exactly `count` committed presentation callbacks.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitPresentationsStep {
    pub count: u64,
}

/// Assert the live PlanetSide collision verdicts on presented frames.
///
/// Each counter is a floor: the lander must have collected at least
/// `mineral_pickups` mineral deposits, landed at least `creature_hits`
/// stun-bolt impacts on live creatures, and connected at least `seam_hits`
/// collisions that only resolved across the wrapped horizontal seam. All three
/// defaults to zero, so a script asserts exactly the semantics it runs.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanetSideCollisionAssertion {
    #[serde(default)]
    pub mineral_pickups: u64,
    #[serde(default)]
    pub creature_hits: u64,
    #[serde(default)]
    pub seam_hits: u64,
}

/// Wait for a fresh communication response list before selecting its first entry.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelectCommunicationResponseStep {
    pub index: usize,
    pub max_ticks: u64,
}

/// Select an offered response by the name in the current conversation string table.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelectResponseStep {
    pub phrase: String,
    pub max_ticks: u64,
}

/// Wait until the current conversation has registered at least `minimum`
/// response choices. The production NPC callback registers them after the
/// dispatch is observed, while speech is still playing; this wait observes
/// that registration and neither selects nor skips anything.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForCommunicationResponsesStep {
    pub minimum: usize,
    pub max_ticks: u64,
}

/// Wait for at least `minimum_completions` communication loops to return naturally.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForCommunicationEndStep {
    pub minimum_completions: u64,
    pub max_ticks: u64,
}

/// Wait for replay of the most recent alien phrase to become active.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForCommunicationReplayStep {
    pub max_ticks: u64,
}

/// The no-payload step for the explicit PlanetSide collision fixture action.
///
/// Kept as an empty struct with `deny_unknown_fields` so an extra JSON field
/// on the action is rejected, not silently ignored.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SetupPlanetSideCollisionFixtureStep {}

/// The no-payload step that waits for the production restart menu to finish
/// initialization and accept navigation input.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WaitForMainMenuReadyStep {}

/// The no-payload terminal step declaring that the script ends with the game
/// quitting. It must directly follow the `select` tap on the restart menu's
/// Quit entry and directly precede `finish`: the game exits before any later
/// input callback, so the step is proven by the quit the game itself reports
/// at finalization rather than by a scheduled assertion.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExpectQuitStep {}
