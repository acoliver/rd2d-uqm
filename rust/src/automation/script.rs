//! Typed, versioned automation script contracts and full pre-runtime
//! validation.
//!
//! This module implements REQ-SCRIPT-001..006: strict UTF-8/JSON parsing with
//! a closed (deny-unknown-fields) versioned root, typed menu keys, closed
//! action enum, typed main-menu transition assertion, budget/count/activity
//! validation, the inclusive-limit static lower bound, and final-`finish`
//! semantics.
//!
//! It performs pure parsing/validation only — no file I/O, no scheduler, no
//! FFI, no capture, and no game-lifecycle side effects.
//!
//! @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
//! @requirement REQ-SCRIPT-001..006

mod resolved;
pub use resolved::{ResolvedScenario, RESOLVED_SCENARIO_SCHEMA};
mod assertions;
mod waits;
use assertions::validate_assertion_step;
use waits::validate_wait_step;

use crate::automation::campaign_state::StatePredicate;
use crate::automation::error::AutomationError;
use crate::automation::scenario::AutomationScene;
use crate::mainloop::restart_menu::types::RestartMenuItem;
use crate::time::counter_abi::ONE_SECOND;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use uqm_modes::planet_side::cargo::ElementCategory;

// ===========================================================================
fn serialize_scene<S: serde::Serializer>(
    scene: &AutomationScene,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(scene.name())
}

fn serialize_optional_scene<S: serde::Serializer>(
    scene: &Option<AutomationScene>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    scene.map(AutomationScene::name).serialize(serializer)
}

fn serialize_mode<S: serde::Serializer>(
    mode: &crate::automation::mode::GameMode,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(mode.name())
}

impl Serialize for MenuKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl Serialize for PlayerKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

//  Build capability contract (REQ-BUILD-001)
// ===========================================================================

/// The build-configuration flags that an active automation binary must
/// provide. Validation rejects activation when any is absent. P01 defines the
/// contract; P05 wires the actual check against linked build metadata.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-BUILD-001
pub const CAPABILITY_REQUIRED_FLAGS: &[&str] = &[
    "RUST_OWNS_MAIN",
    "USE_RUST_THREADS",
    "USE_RUST_GFX",
    "USE_RUST_COMM",
    "USE_RUST_RESTART",
];

mod menu_key;
pub use menu_key::MenuKey;

/// Gameplay controls read from `CurrentInputState.key[PlayerControls[0]]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PlayerKey {
    Thrust = 0,
    Down = 1,
    Left = 2,
    Right = 3,
    Weapon = 4,
    Special = 5,
    Escape = 6,
}

impl PlayerKey {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "thrust" => Some(Self::Thrust),
            "down" => Some(Self::Down),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "weapon" => Some(Self::Weapon),
            "special" => Some(Self::Special),
            "escape" => Some(Self::Escape),
            _ => None,
        }
    }

    /// The canonical lowercase name, the inverse of [`Self::from_name`].
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Thrust => "thrust",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::Weapon => "weapon",
            Self::Special => "special",
            Self::Escape => "escape",
        }
    }

    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }
}

impl<'de> Deserialize<'de> for PlayerKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let name = String::deserialize(deserializer)?;
        Self::from_name(&name).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown player key '{name}'; expected one of: thrust, down, left, right, weapon, special, escape"
            ))
        })
    }
}

// ===========================================================================
//  Typed main-menu transition (REQ-SCRIPT-006, REQ-SEM-001)
// ===========================================================================

/// A typed main-menu transition assertion using existing `RestartMenuItem`
/// names. Semantic assertion is accepted only as a typed from/to pair — raw
/// indices or stringly-typed values are rejected (REQ-SCRIPT-006).
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-006, REQ-SEM-002
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MainMenuTransition {
    /// The menu item the transition originates from.
    pub from: RestartMenuItem,
    /// The menu item the transition moves to.
    pub to: RestartMenuItem,
}

impl MainMenuTransition {
    /// Construct a typed transition, validating both endpoints.
    #[must_use]
    pub const fn new(from: RestartMenuItem, to: RestartMenuItem) -> Self {
        Self { from, to }
    }
}

// ===========================================================================
//  Label validation (REQ-SCRIPT-005, REQ-IO-002)
// ===========================================================================

/// Validate a label for safe use as an artifact path component.
///
/// Labels must be nonempty and must not contain path separators, `..`
/// traversal sequences, NUL, or ASCII control characters. This is a pure
/// contract check; it does not touch the filesystem (that is REQ-IO-002,
/// owned by a later phase).
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-005
#[must_use]
pub fn is_valid_label(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if label == ".." || label.contains('/') || label.contains('\\') {
        return false;
    }
    if label.contains('\0') {
        return false;
    }
    // Reject any ASCII control character and reject `..` as a substring
    // segment to prevent traversal like `a/../b`.
    if label.bytes().any(|b| b.is_ascii_control()) {
        return false;
    }
    if label.contains("..") {
        return false;
    }
    true
}

// ===========================================================================
//  DTOs — closed (deny_unknown_fields) typed JSON contract (REQ-SCRIPT-002/003)
// ===========================================================================

/// Positive budget triple. All three must be strictly positive.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-002, REQ-SCRIPT-004
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Budgets {
    /// Inclusive maximum number of admitted input callbacks. A maximum `M`
    /// admits at most `M-1` callbacks to scheduler action work.
    pub max_input_ticks: u64,
    /// Inclusive maximum number of admitted presentation callbacks.
    pub max_presentations: u64,
    /// Wall-clock timeout in seconds. The run is terminal when
    /// `elapsed >= timeout`.
    pub max_wallclock_seconds: u64,
    /// Seconds a run may take to reach readiness, if it declares one.
    ///
    /// Optional so existing scripts keep their exact bytes, and defaulted to
    /// the wall budget so an undeclared startup budget changes no behaviour.
    #[serde(default)]
    pub max_startup_seconds: Option<u64>,
    /// Seconds a ready run may go without progress, if it declares a limit.
    #[serde(default)]
    pub max_idle_seconds: Option<u64>,
}

impl Budgets {
    /// The startup budget, defaulting to the wall budget.
    #[must_use]
    pub fn startup_seconds(&self) -> u64 {
        self.max_startup_seconds
            .unwrap_or(self.max_wallclock_seconds)
    }

    /// The idle budget, defaulting to the wall budget.
    #[must_use]
    pub fn idle_seconds(&self) -> u64 {
        self.max_idle_seconds.unwrap_or(self.max_wallclock_seconds)
    }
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

/// The local player a scripted player-key step writes.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(try_from = "u8", into = "u8")]
pub enum PlayerSlot {
    #[default]
    One,
    Two,
}

impl PlayerSlot {
    fn is_one(&self) -> bool {
        *self == Self::One
    }

    /// The zero-based player index used by `InputControls::set_player_key`
    /// and the player control templates.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
        }
    }
}

impl TryFrom<u8> for PlayerSlot {
    type Error = &'static str;

    fn try_from(player: u8) -> Result<Self, Self::Error> {
        match player {
            1 => Ok(Self::One),
            2 => Ok(Self::Two),
            _ => Err("player must be 1 or 2"),
        }
    }
}

impl From<PlayerSlot> for u8 {
    fn from(player: PlayerSlot) -> Self {
        match player {
            PlayerSlot::One => 1,
            PlayerSlot::Two => 2,
        }
    }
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

pub use crate::automation::melee_fixture::SetupMeleeMutualLossFixtureStep;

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

/// The closed set of automation actions (REQ-SCRIPT-003).
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-003
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "action")]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    WaitInputTicks(WaitInputTicksStep),
    WaitPresentations(WaitPresentationsStep),
    WaitForMainMenuReady(WaitForMainMenuReadyStep),
    SetMenuKey(SetMenuKeyStep),
    TapMenuKey(TapMenuKeyStep),
    SetPlayerKey(SetPlayerKeyStep),
    TapPlayerKey(TapPlayerKeyStep),
    NavigateToPlanet(NavigateToPlanetStep),
    NavigateToContact(NavigateToContactStep),
    NavigateToMoon(NavigateToMoonStep),
    NavigateToOrbit(NavigateToOrbitStep),
    NavigateToHyperspace(NavigateToHyperspaceStep),
    FlyToStar(crate::automation::star_flight::FlyToStarStep),
    UseDevice(crate::automation::story_actions::UseDeviceStep),
    CollectEnergyNode(crate::automation::story_actions::CollectEnergyNodeStep),
    TurnFlagship(TurnFlagshipStep),
    CollectPlanetMinerals(CollectPlanetMineralsStep),
    FightBattle(FightBattleStep),
    /// Finish an ordinary whole-fleet encounter using normal-speed Cyborg,
    /// confirming replacement escort choices through the real ship picker.
    FightEncounter(FightBattleStep),
    RetreatEncounter(FightBattleStep),
    FightSamatra(crate::automation::samatra::FightSamatraStep),
    WaitForPlanetSideStart(WaitForPlanetSideStartStep),
    WaitForPlanetSideEnd(WaitForPlanetSideEndStep),
    SelectPlanetMenu(SelectPlanetMenuStep),
    PickBattleShip(PickBattleShipStep),
    Capture(CaptureStep),
    AssertActivity(ActivityAssertion),
    AssertScene(SceneAssertion),
    AssertMode(ModeAssertion),
    AssertDispatch(DispatchAssertion),
    WaitForDispatch(WaitForDispatchStep),
    AssertGameOptions(GameOptionsAssertion),
    AssertCommunicationResponses(CommunicationResponsesAssertion),
    AssertBattleFrames(BattleFramesAssertion),
    RecordHyperspacePosition(RecordHyperspacePositionStep),
    AssertHyperspaceDisplacement(HyperspaceDisplacementAssertion),
    AssertHyperspaceStationary(HyperspaceStationaryAssertion),
    RecordSavedHyperspacePosition(RecordSavedHyperspacePositionStep),
    AssertHyperspacePositionRestored(HyperspacePositionRestoredAssertion),
    AssertShipResources(ShipResourcesAssertion),
    AssertState(StatePredicate),
    WaitForState(WaitForStateStep),
    AssertShipElement(ShipElementAssertion),
    WaitForBattleFrames(WaitForBattleFramesStep),
    WaitForBattleShipLoss(WaitForBattleShipLossStep),
    WaitForPkunkRebirth(super::pkunk_rebirth::WaitStep),
    AssertPlanetSideCollisions(PlanetSideCollisionAssertion),
    SelectCommunicationResponse(SelectCommunicationResponseStep),
    SelectResponse(SelectResponseStep),
    WaitForCommunicationResponses(WaitForCommunicationResponsesStep),
    WaitForCommunicationEnd(WaitForCommunicationEndStep),
    WaitForCommunicationReplay(WaitForCommunicationReplayStep),
    AssertMainMenuTransition(MainMenuTransitionDto),
    SetupPlanetSideCollisionFixture(SetupPlanetSideCollisionFixtureStep),
    SetupMeleeMutualLossFixture(SetupMeleeMutualLossFixtureStep),
    ConnectNetplay(crate::automation::netplay_fixture::Request),
    ConfigureParityMelee(crate::automation::melee_fixture::MeleeSetupRequest),
    RunParityFixture(crate::automation::melee_fixture::FixtureRequest),
    RunParityCorpus(crate::automation::melee_fixture::CorpusRequest),
    AssertParityFixture,

    SetupPlanetSideMineralGallery(SetupPlanetSideCollisionFixtureStep),
    ExpectQuit(ExpectQuitStep),
    Finish,
}

/// serde DTO for the main-menu transition assertion, using the canonical
/// `RestartMenuItem` names. Converted to a typed [`MainMenuTransition`] during
/// validation.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-006
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MainMenuTransitionDto {
    pub from: String,
    pub to: String,
}

/// A single script step wrapping an [`Action`].
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-002
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct ScriptStep {
    #[serde(flatten)]
    pub action: Action,
}

/// The closed, versioned root document DTO.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-002
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RootDocument {
    pub version: u64,
    pub name: String,
    #[serde(default)]
    #[serde(serialize_with = "serialize_optional_scene")]
    pub start_scene: Option<AutomationScene>,
    pub budgets: Budgets,
    pub steps: Vec<Action>,
    /// Deterministic identity, introduced at schema version 2.
    ///
    /// Absent in a version 1 document and supplied by migration, so existing
    /// scripts keep their exact bytes and their existing behaviour.
    #[serde(default)]
    pub seed: Option<u64>,
    /// Fixture isolation identity, introduced at schema version 2.
    #[serde(default)]
    pub fixture: Option<String>,
    /// A committed save game the harness places in the run's save directory
    /// before launch. Absent for a script that starts from a fresh profile.
    #[serde(default)]
    pub start_save: Option<StartSave>,
    /// A committed team file the harness places in the run's teams directory
    /// before launch, so the melee fleet browser can select it. Absent for a
    /// script that starts without one.
    #[serde(default)]
    pub start_team: Option<StartTeam>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_obligation: Option<NativeObligation>,
}

/// Extra OS screenshot and battle floors required by the selected script.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NativeObligation {
    LinkedPlayable,
}

/// A committed, hash-pinned save file a scenario starts with.
///
/// `path` is relative to the directory holding the script and must name a
/// `.sav` file under `saves/`. `slot` is the game's own slot number, so the
/// harness installs the file as `uqmsave.NN` in the run's save directory.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StartSave {
    pub path: String,
    pub slot: u8,
}

/// Number of save slots the game offers (`MAX_SAVED_GAMES`).
pub const START_SAVE_SLOT_COUNT: u8 = 50;

impl StartSave {
    /// The file name the game reads this slot from.
    #[must_use]
    pub fn slot_file_name(&self) -> String {
        format!("uqmsave.{:02}", self.slot)
    }

    fn validate(&self, script_path: &str) -> Result<(), AutomationError> {
        let invalid = |reason: &str| AutomationError::InvalidValue {
            path: script_path.to_string(),
            field: "start_save",
            reason: reason.to_string(),
        };
        let relative = self
            .path
            .strip_prefix("saves/")
            .ok_or_else(|| invalid("path must be under saves/ next to the script"))?;
        if !std::path::Path::new(relative)
            .extension()
            .is_some_and(|extension| extension == "sav")
            || relative.contains('/')
            || relative.contains('\\')
            || relative.starts_with('.')
        {
            return Err(invalid("path must name one saves/<name>.sav file"));
        }
        if self.slot >= START_SAVE_SLOT_COUNT {
            return Err(invalid("slot must be below 50"));
        }
        Ok(())
    }
}

/// A committed team file a scenario starts with.
///
/// `path` is relative to the directory holding the script and must name a
/// `.mle` file under `teams/`. The harness installs the file unchanged in the
/// run's teams directory, where the melee fleet browser reads it.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StartTeam {
    pub path: String,
}

impl StartTeam {
    /// The file name the game reads the team from.
    #[must_use]
    pub fn file_name(&self) -> String {
        self.path
            .rsplit_once('/')
            .map_or(self.path.as_str(), |(_, name)| name)
            .to_string()
    }

    fn validate(&self, script_path: &str) -> Result<(), AutomationError> {
        let invalid = |reason: &str| AutomationError::InvalidValue {
            path: script_path.to_string(),
            field: "start_team",
            reason: reason.to_string(),
        };
        let relative = self
            .path
            .strip_prefix("teams/")
            .ok_or_else(|| invalid("path must be under teams/ next to the script"))?;
        if !std::path::Path::new(relative)
            .extension()
            .is_some_and(|extension| extension == "mle")
            || relative.contains('/')
            || relative.contains('\\')
            || relative.starts_with('.')
        {
            return Err(invalid("path must name one teams/<name>.mle file"));
        }
        Ok(())
    }
}

// ===========================================================================
//  Validated, closed contract (post-validation)
// ===========================================================================

/// A fully validated automation script.
///
/// Constructed only via [`validate_script`], which enforces every
/// REQ-SCRIPT-001..006 invariant. The contained [`RootDocument`] is the parsed
/// DTO; field access is intentionally read-only via this type.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-002..006
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedScript {
    pub(crate) name: String,
    pub(crate) start_scene: Option<AutomationScene>,
    pub(crate) budgets: Budgets,
    pub(crate) steps: Vec<Action>,
    pub(crate) transitions: Vec<MainMenuTransition>,
    pub(crate) seed: u32,
    pub(crate) fixture: String,
    pub(crate) start_save: Option<StartSave>,
    pub(crate) start_team: Option<StartTeam>,
    pub(crate) native_obligation: Option<NativeObligation>,
}

impl ValidatedScript {
    /// The committed save this scenario starts with, if it declares one.
    #[must_use]
    pub fn start_save(&self) -> Option<&StartSave> {
        self.start_save.as_ref()
    }

    /// The committed team file this scenario starts with, if it declares one.
    #[must_use]
    pub fn start_team(&self) -> Option<&StartTeam> {
        self.start_team.as_ref()
    }

    /// The u32 initialization argument supplied to each automation-owned RNG.
    /// The generator still applies its own seed normalization internally.
    #[must_use]
    pub fn seed(&self) -> u32 {
        // Zero means inactive automation to the transitional RNG callers. The
        // generator normally maps zero to one; resolve it here so those callers
        // actually apply the selected seed instead of keeping a wall-clock seed.
        self.seed.max(1)
    }

    /// The fixture identity isolating this run's profile and save slots.
    #[must_use]
    pub fn fixture(&self) -> &str {
        &self.fixture
    }

    /// The immutable resolved scenario, as recorded in a proof bundle.
    ///
    /// This is the post-migration shape actually executed, not the bytes on
    /// disk, so a bundle produced from a version 1 file records the identity
    /// the run really used rather than the absence the file declared.
    #[must_use]
    pub fn resolved(&self) -> ResolvedScenario {
        ResolvedScenario {
            schema: RESOLVED_SCENARIO_SCHEMA.to_string(),
            scenario_version: CURRENT_SCHEMA_VERSION,
            name: self.name.clone(),
            fixture: self.fixture.clone(),
            requested_seed: self.seed,
            seed: self.seed(),
            step_count: self.steps.len() as u64,
            steps: self.steps.clone(),
            start_scene: self.start_scene,
            max_startup_seconds: self.budgets.startup_seconds(),
            max_idle_seconds: self.budgets.idle_seconds(),
            max_input_ticks: self.budgets.max_input_ticks,
            max_presentations: self.budgets.max_presentations,
            max_wallclock_seconds: self.budgets.max_wallclock_seconds,
        }
    }

    /// The human-readable script name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Optional deterministic scene to activate after game initialization.
    #[must_use]
    pub const fn start_scene(&self) -> Option<AutomationScene> {
        self.start_scene
    }

    /// The validated budget triple.
    #[must_use]
    pub fn budgets(&self) -> Budgets {
        self.budgets
    }

    /// The validated, ordered action list.
    #[must_use]
    pub fn steps(&self) -> &[Action] {
        &self.steps
    }

    /// The typed main-menu transition assertions, in step order.
    #[must_use]
    pub fn transitions(&self) -> &[MainMenuTransition] {
        &self.transitions
    }
}

// ===========================================================================
//  Parsing and validation
// ===========================================================================

/// Parse UTF-8 bytes as JSON into the closed root DTO.
///
/// Performs strict UTF-8 decoding and strict JSON deserialization with
/// `deny_unknown_fields` at every level. Does not run budget/ordering
/// validation — use [`validate_script`] for the complete contract.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-001, REQ-SCRIPT-002
pub fn parse_script(bytes: &[u8], path: impl AsRef<Path>) -> Result<RootDocument, AutomationError> {
    let path_str = path.as_ref().to_string_lossy().into_owned();
    let text = std::str::from_utf8(bytes).map_err(|e| AutomationError::NotUtf8 {
        path: path_str.clone(),
        reason: e.to_string(),
    })?;
    parse_text(text, &path_str)
}

fn parse_text(text: &str, path: &str) -> Result<RootDocument, AutomationError> {
    // First deserialize into a serde_json::Value to detect duplicate keys
    // (serde_json preserves last-wins by default in typed deserialization, but
    // reports duplicates only in Value mode via the `preserve_order` off path
    // is last-wins; we additionally enforce explicit duplicate detection
    // below). serde_json by default does NOT error on duplicate keys in typed
    // deserialization, so we detect duplicates structurally.
    let value: Value = serde_json::from_str(text).map_err(|e| AutomationError::InvalidJson {
        path: path.to_string(),
        reason: e.to_string(),
    })?;

    // Reject duplicate keys by re-checking the raw text against the value
    // structure. serde_json with default features uses BTreeMap (last-wins),
    // so we detect duplicates by counting key occurrences in object scopes.
    detect_duplicate_keys(text, path)?;

    // Now deserialize the validated value tree into the typed DTO. Because the
    // JSON was already parsed, this is infallible for shape but still enforces
    // deny_unknown_fields and type constraints.
    serde_json::from_value::<RootDocument>(value).map_err(|e| {
        // Classify the serde error into a precise AutomationError variant.
        classify_serde_error(&e.to_string(), path)
    })
}

/// Map a serde_json error string into the most precise [`AutomationError`]
/// variant, preserving the path.
fn classify_serde_error(msg: &str, path: &str) -> AutomationError {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("unknown field") {
        // Extract the field name if quoted.
        let field = extract_quoted(msg).unwrap_or_else(|| msg.to_string());
        AutomationError::UnknownField {
            path: path.to_string(),
            field,
        }
    } else if lower.contains("missing field") {
        let field = extract_quoted(msg).unwrap_or_default();
        let field_static = match field.as_str() {
            "version" => "version",
            "name" => "name",
            "budgets" => "budgets",
            "steps" => "steps",
            "max_input_ticks" => "max_input_ticks",
            "max_presentations" => "max_presentations",
            "max_wallclock_seconds" => "max_wallclock_seconds",
            "count" => "count",
            "key" => "key",
            "value" => "value",
            "hold" => "hold",
            "settle" => "settle",
            "label" => "label",
            "mask" => "mask",
            "equals" => "equals",
            "from" => "from",
            "to" => "to",
            "action" => "action",
            _ => "field",
        };
        AutomationError::MissingField {
            path: path.to_string(),
            field: field_static,
        }
    } else {
        AutomationError::InvalidJson {
            path: path.to_string(),
            reason: msg.to_string(),
        }
    }
}

/// Extract the first single- or double-quoted substring from `msg`.
fn extract_quoted(msg: &str) -> Option<String> {
    let mut chars = msg.char_indices();
    while let Some((_, c)) = chars.next() {
        if c == '\'' || c == '"' {
            let quote = c;
            let start = chars.clone().next().map(|(i, _)| i)?;
            let mut end = start;
            for (i, cc) in chars.by_ref() {
                if cc == quote {
                    return Some(msg[start..end].to_string());
                }
                end = i + cc.len_utf8();
            }
        }
    }
    None
}

/// Detect object-level duplicate keys in raw JSON text by tokenizing the
/// JSON structure. This is necessary because serde_json's default
/// deserializer uses last-wins semantics and does not reject duplicates.
///
/// The tokenizer walks the JSON token stream, distinguishing object keys
/// (strings appearing in key position) from string values, and flags any key
/// that repeats within the same object.
fn detect_duplicate_keys(text: &str, path: &str) -> Result<(), AutomationError> {
    let tokens = match json_tokenize(text) {
        Ok(t) => t,
        // If our tokenizer can't parse it, defer to serde_json's real error.
        Err(()) => return Ok(()),
    };

    // State machine over the token stream: track object scopes and their keys.
    let mut object_scopes: Vec<Vec<String>> = Vec::new();
    // Within an object, keys and values alternate. `expecting_key` is true
    // when the next token must be a key (or `}`).
    let mut expecting_key = false;

    for tok in &tokens {
        match tok {
            JsonToken::ObjectStart => {
                object_scopes.push(Vec::new());
                expecting_key = true;
            }
            JsonToken::ObjectEnd => {
                object_scopes.pop();
                expecting_key = false;
            }
            JsonToken::ArrayStart | JsonToken::ArrayEnd => {
                expecting_key = false;
            }
            JsonToken::Colon => {
                // The token after a key is its value; after the value we expect
                // either a comma (then another key) or `}`.
                expecting_key = false;
            }
            JsonToken::Comma => {
                // Inside an object, a comma is followed by the next key.
                if !object_scopes.is_empty() {
                    expecting_key = true;
                }
            }
            JsonToken::String(s) => {
                if expecting_key {
                    if let Some(scope) = object_scopes.last_mut() {
                        if scope.contains(s) {
                            return Err(AutomationError::UnknownField {
                                path: path.to_string(),
                                field: s.clone(),
                            });
                        }
                        scope.push(s.clone());
                    }
                    // After a key, expect ':' then value.
                    expecting_key = false;
                }
                // String values don't change expecting_key (it stays false
                // until a comma inside an object).
            }
            JsonToken::Other => {
                // Numbers, booleans, null — treated as values.
                if expecting_key {
                    // A non-string key is invalid JSON; defer to serde.
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
enum JsonToken {
    ObjectStart,
    ObjectEnd,
    ArrayStart,
    ArrayEnd,
    Colon,
    Comma,
    String(String),
    Other,
}

/// A minimal JSON tokenizer that recognizes structural punctuation and string
/// literals (with escape handling). Non-string scalars are collapsed into
/// `Other`. Returns `Err(())` if the input is not structurally JSON-like.
fn json_tokenize(text: &str) -> Result<Vec<JsonToken>, ()> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                i += 1;
            }
            b'{' => {
                tokens.push(JsonToken::ObjectStart);
                i += 1;
            }
            b'}' => {
                tokens.push(JsonToken::ObjectEnd);
                i += 1;
            }
            b'[' => {
                tokens.push(JsonToken::ArrayStart);
                i += 1;
            }
            b']' => {
                tokens.push(JsonToken::ArrayEnd);
                i += 1;
            }
            b':' => {
                tokens.push(JsonToken::Colon);
                i += 1;
            }
            b',' => {
                tokens.push(JsonToken::Comma);
                i += 1;
            }
            b'"' => {
                // String literal with escape handling.
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < bytes.len() {
                    let b = bytes[i];
                    if b == b'\\' {
                        i += 1;
                        if i >= bytes.len() {
                            return Err(());
                        }
                        match bytes[i] {
                            b'"' => s.push('"'),
                            b'\\' => s.push('\\'),
                            b'/' => s.push('/'),
                            b'n' => s.push('\n'),
                            b't' => s.push('\t'),
                            b'r' => s.push('\r'),
                            b'b' => s.push('\u{0008}'),
                            b'f' => s.push('\u{000C}'),
                            b'u' => {
                                // \uXXXX
                                if i + 4 >= bytes.len() {
                                    return Err(());
                                }
                                let hex = &text[i + 1..i + 5];
                                let _ = u32::from_str_radix(hex, 16).map_err(|_| ())?;
                                s.push_str(hex);
                                i += 4;
                            }
                            _ => return Err(()),
                        }
                        i += 1;
                    } else if b == b'"' {
                        closed = true;
                        i += 1;
                        break;
                    } else {
                        s.push(b as char);
                        i += 1;
                    }
                }
                if !closed {
                    return Err(());
                }
                tokens.push(JsonToken::String(s));
            }
            _ => {
                // Scalar value (number, true, false, null).
                let start = i;
                while i < bytes.len()
                    && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b',' | b'}' | b']')
                {
                    i += 1;
                }
                if i == start {
                    return Err(());
                }
                tokens.push(JsonToken::Other);
            }
        }
    }
    Ok(tokens)
}

/// Validate a parsed [`RootDocument`] against every REQ-SCRIPT-002..006
/// invariant and return a [`ValidatedScript`].
///
/// Checks performed (all pure, no side effects):
/// - version == 1
/// - all three budgets strictly positive
/// - steps nonempty
/// - exactly one `finish`, and it is last
/// - counts nonnegative/representable, tap hold positive
/// - activity values fit `u16`, `equals & !mask == 0`
/// - labels nonempty and traversal-free
/// - typed main-menu transitions from existing `RestartMenuItem` names
/// - inclusive-limit static lower bound: the sum of statically required
///   admitted input callbacks and presentations fits within the declared
///   budgets (each maximum must be at least `required + 1`)
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-002..006
pub fn validate_script(
    doc: RootDocument,
    path: impl AsRef<Path>,
) -> Result<ValidatedScript, AutomationError> {
    let path_str = path.as_ref().to_string_lossy().into_owned();
    validate_document(doc, &path_str)
}

/// The schema version this build writes and validates against.
pub const CURRENT_SCHEMA_VERSION: u64 = 2;

/// The oldest schema version this build can still read.
pub const MINIMUM_SCHEMA_VERSION: u64 = 1;

/// Migrate a parsed document forward to [`CURRENT_SCHEMA_VERSION`].
///
/// A version 1 document declared no deterministic identity, so migration
/// supplies the existing automation RNG seed and
/// the fixture named by the scenario itself. That keeps every existing script
/// byte-identical on disk and behaviourally unchanged, while giving the
/// resolved scenario a complete identity to record.
///
/// Rejecting a future version is deliberate: a newer document may contain
/// steps this build cannot execute, and silently ignoring them would let a
/// run claim to have proved something it never attempted.
fn migrate_document(mut doc: RootDocument, path: &str) -> Result<RootDocument, AutomationError> {
    if doc.version < MINIMUM_SCHEMA_VERSION || doc.version > CURRENT_SCHEMA_VERSION {
        return Err(AutomationError::UnsupportedVersion {
            path: path.to_string(),
            found: doc.version.to_string(),
        });
    }
    if doc.version == 1 {
        if doc.seed.is_none() {
            doc.seed = Some(u64::from(crate::automation::coordinator::AUTOMATION_SEED));
        }
        if doc.fixture.is_none() {
            doc.fixture = Some(doc.name.clone());
        }
        doc.version = CURRENT_SCHEMA_VERSION;
    }
    // A version 2 document must state its own identity; defaulting it here
    // would make an omission indistinguishable from a deliberate zero.
    if doc.seed.is_none() {
        return Err(missing_field(path, "seed"));
    }
    if doc.fixture.as_ref().is_none_or(|f| f.trim().is_empty()) {
        return Err(missing_field(path, "fixture"));
    }
    Ok(doc)
}

fn missing_field(path: &str, field: &'static str) -> AutomationError {
    AutomationError::MissingField {
        path: path.into(),
        field,
    }
}

fn validate_document(doc: RootDocument, path: &str) -> Result<ValidatedScript, AutomationError> {
    // REQ-SCRIPT-002: closed versioned root. Every supported version is
    // migrated forward to CURRENT_SCHEMA_VERSION before validation, so the
    // rest of this function only ever sees the current shape.
    let doc = migrate_document(doc, path)?;

    // REQ-SCRIPT-002: name present (deny_unknown_fields + missing field
    // handles absence at deserialization; here we reject empty names).
    if doc.name.trim().is_empty() {
        return Err(AutomationError::InvalidValue {
            path: path.to_string(),
            field: "name",
            reason: "name must be nonempty".to_string(),
        });
    }

    // REQ-SCRIPT-004: budgets strictly positive.
    if doc.budgets.max_input_ticks == 0 {
        return Err(AutomationError::InvalidValue {
            path: path.to_string(),
            field: "max_input_ticks",
            reason: "budget must be positive".to_string(),
        });
    }
    if doc.budgets.max_presentations == 0 {
        return Err(AutomationError::InvalidValue {
            path: path.to_string(),
            field: "max_presentations",
            reason: "budget must be positive".to_string(),
        });
    }
    if doc.budgets.max_wallclock_seconds == 0 {
        return Err(AutomationError::InvalidValue {
            path: path.to_string(),
            field: "max_wallclock_seconds",
            reason: "budget must be positive".to_string(),
        });
    }
    for (field, declared) in [
        ("max_startup_seconds", doc.budgets.max_startup_seconds),
        ("max_idle_seconds", doc.budgets.max_idle_seconds),
    ] {
        if let Some(seconds) = declared {
            if seconds == 0 {
                return Err(AutomationError::InvalidValue {
                    path: path.to_string(),
                    field,
                    reason: "budget must be positive".to_string(),
                });
            }
            if seconds > doc.budgets.max_wallclock_seconds {
                return Err(AutomationError::InvalidValue {
                    path: path.to_string(),
                    field,
                    reason: "budget cannot outlast the wall-clock budget".to_string(),
                });
            }
        }
    }

    // REQ-SCRIPT-002: steps nonempty.
    if doc.steps.is_empty() {
        return Err(AutomationError::EmptySteps {
            path: path.to_string(),
        });
    }

    let steps: Vec<Action> = doc.steps;

    // Final finish semantics (REQ-SCRIPT-004).
    validate_finish_semantics(&steps, path)?;
    validate_expect_quit_placement(&steps, path)?;

    // Per-step validation.
    let mut requirements = StepRequirements::default();
    for (index, step) in steps.iter().enumerate() {
        validate_step(step, index, path, &mut requirements)?;
    }
    let StepRequirements {
        transitions,
        input_callbacks: required_input_callbacks,
        presentations: required_presentations,
    } = requirements;

    // Inclusive-limit static lower bound (REQ-SCRIPT-004, REQ-WATCH-001).
    // A maximum M admits at most M-1 callbacks; requiring N admitted callbacks
    // needs max >= N+1.
    check_static_lower_bound(
        "max_input_ticks",
        required_input_callbacks,
        doc.budgets.max_input_ticks,
        path,
    )?;
    check_static_lower_bound(
        "max_presentations",
        required_presentations,
        doc.budgets.max_presentations,
        path,
    )?;

    let seed = doc.seed.ok_or_else(|| missing_field(path, "seed"))?;
    let seed = u32::try_from(seed).map_err(|_| AutomationError::InvalidValue {
        path: path.into(),
        field: "seed",
        reason: "RNG seed must fit u32".into(),
    })?;
    let fixture = doc.fixture.ok_or_else(|| missing_field(path, "fixture"))?;
    if let Some(start_save) = &doc.start_save {
        start_save.validate(path)?;
    }
    if let Some(start_team) = &doc.start_team {
        start_team.validate(path)?;
    }
    Ok(ValidatedScript {
        name: doc.name,
        start_scene: doc.start_scene,
        budgets: doc.budgets,
        steps,
        transitions,
        seed,
        fixture,
        start_save: doc.start_save,
        start_team: doc.start_team,
        native_obligation: doc.native_obligation,
    })
}

/// Seconds the title splash waits for a key when none is pressed:
/// `WaitForAnyButton (FALSE, ONE_SECOND * 3, TRUE)` (`fmv.c:100`).
const SPLASH_WAIT_SECONDS: u64 = 3;

/// Game time units the splash waits: `ONE_SECOND * 3` (`fmv.c:100`).
const SPLASH_WAIT_TICKS: u64 = SPLASH_WAIT_SECONDS * ONE_SECOND as u64;

/// Game time units slept per poll of the splash wait: `SleepThread
/// (ONE_SECOND / 40)` (`util.c:241`). `ONE_SECOND` is 840, so this is 21.
const SPLASH_POLL_TICKS: u64 = ONE_SECOND as u64 / 40;

/// Automation service points the splash wait can reach, with no key pressed.
///
/// `WaitForAnyButtonUntil` (`util.c:222-249`) calls
/// `input_ffi::nested_input` once per loop pass,
/// which is one admitted input callback, and `AnyButtonPress` before the loop
/// services nothing. The loop runs while `get_time_counter () < timeOut`, and
/// pass `k` starts no earlier than `k * SPLASH_POLL_TICKS` after `timeOut` was
/// computed because each pass sleeps at least that long (`SleepThread` sleeps
/// 25 ms, which `SDLWrapper_get_time_counter` converts to exactly 21 units). Pass
/// `k` therefore runs only if `k * 21 < 2520`, which allows passes 0 to 119.
const SPLASH_SERVICED_CALLBACKS: u64 = SPLASH_WAIT_TICKS.div_ceil(SPLASH_POLL_TICKS);

/// The restart menu's own first `DoInput` pass: `DoInput` services automation
/// (`gameinp.c:448`) before `DoRestart` runs its first-frame initialization,
/// which reports readiness (`do_restart.rs`, `process_main_menu_ready`).
const RESTART_MENU_FIRST_FRAME_CALLBACKS: u64 = 1;

/// Most admitted input callbacks between run start and restart-menu readiness
/// when no key is pressed, charged to `wait_for_main_menu_ready`.
///
/// Derived from source, not measured. The other startup steps before the
/// splash wait (`LoadKernel`, `FadeScreen` with `SleepThreadUntil`, and
/// `BackgroundInitKernel`, which only calls `UpdateInputState` and
/// `TaskSwitch`) never call an automation service point, and the first-frame
/// fade-in also uses `SleepThreadUntil`. So the total is the splash wait plus
/// the menu's first pass: 120 + 1 = 121. Cross-checks: readiness was observed
/// at input tick 112 locally and 93 hosted, and at 12 when a key skipped the
/// splash.
pub const MAIN_MENU_READY_MAX_INPUT_CALLBACKS: u64 =
    SPLASH_SERVICED_CALLBACKS + RESTART_MENU_FIRST_FRAME_CALLBACKS;

/// Admitted-callback and transition tallies accumulated across script steps.
#[derive(Default)]
struct StepRequirements {
    transitions: Vec<MainMenuTransition>,
    input_callbacks: u64,
    presentations: u64,
}

impl StepRequirements {
    fn add_input_callbacks(
        &mut self,
        amount: u64,
        index: usize,
        path: &str,
        detail: &str,
    ) -> Result<(), AutomationError> {
        self.input_callbacks = self.input_callbacks.checked_add(amount).ok_or_else(|| {
            AutomationError::ArithmeticOverflow {
                path: path.to_string(),
                reason: format!("required input ticks overflow at step {index}{detail}"),
            }
        })?;
        Ok(())
    }

    fn add_presentations(
        &mut self,
        amount: u64,
        index: usize,
        path: &str,
        detail: &str,
    ) -> Result<(), AutomationError> {
        self.presentations = self.presentations.checked_add(amount).ok_or_else(|| {
            AutomationError::ArithmeticOverflow {
                path: path.to_string(),
                reason: format!("required presentations overflow at step {index}{detail}"),
            }
        })?;
        Ok(())
    }

    /// Charge a bounded wait: its final tick is the base callback already
    /// charged for the step, so only the remainder is added here.
    fn add_bounded_wait(
        &mut self,
        max_ticks: u64,
        index: usize,
        path: &str,
    ) -> Result<(), AutomationError> {
        self.add_input_callbacks(
            max_ticks.saturating_sub(1),
            index,
            path,
            &format!(": max_ticks={max_ticks}"),
        )
    }
}

/// Validate one script step and charge its admitted-callback requirements.
fn validate_step(
    step: &Action,
    index: usize,
    path: &str,
    requirements: &mut StepRequirements,
) -> Result<(), AutomationError> {
    if matches!(step, Action::WaitForMainMenuReady(_)) {
        // Readiness is a runtime observation, not a scripted callback, but the
        // splash it waits through services automation on the way.
        return requirements.add_input_callbacks(
            MAIN_MENU_READY_MAX_INPUT_CALLBACKS,
            index,
            path,
            ": wait_for_main_menu_ready",
        );
    }
    // Every other action consumes at least one admitted input callback,
    // including immediate assertions, capture arming, and the final Finish action.
    requirements.add_input_callbacks(1, index, path, "")?;
    if let Some(result) = validate_key_step(step, index, path, requirements) {
        return result;
    }
    if let Some(result) = validate_wait_step(step, index, path, requirements) {
        return result;
    }
    if let Some(result) = validate_navigation_step(step, index, path, requirements) {
        return result;
    }
    validate_assertion_step(step, index, path, requirements)
}

/// Validate tick, presentation, and key actions. Returns `None` for other steps.
fn validate_key_step(
    step: &Action,
    index: usize,
    path: &str,
    requirements: &mut StepRequirements,
) -> Option<Result<(), AutomationError>> {
    let outcome = match step {
        Action::WaitInputTicks(wait) => {
            // The base callback already accounts for the first wait callback.
            requirements.add_input_callbacks(
                wait.count.saturating_sub(1),
                index,
                path,
                &format!(": count={}", wait.count),
            )
        }
        Action::WaitPresentations(wait) => {
            if wait.count == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "wait_presentations count must be positive",
                )));
            }
            requirements.add_presentations(
                wait.count,
                index,
                path,
                &format!(": count={}", wait.count),
            )
        }
        Action::SetMenuKey(set) => {
            if set.value > 1 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    format!("set_menu_key value must be 0 or 1, got {}", set.value),
                )));
            }
            Ok(())
        }
        Action::SetPlayerKey(set) => {
            if set.value > 1 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    format!("set_player_key value must be 0 or 1, got {}", set.value),
                )));
            }
            Ok(())
        }
        Action::TapMenuKey(tap) => {
            if tap.hold == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "tap_menu_key hold must be positive",
                )));
            }
            if tap.value > 1 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    format!("tap_menu_key value must be 0 or 1, got {}", tap.value),
                )));
            }
            // A tap consumes `hold` admitted input callbacks while held
            // and `settle` admitted input callbacks while settling.
            requirements
                .add_input_callbacks(tap.hold, index, path, &format!(": hold={}", tap.hold))
                .and_then(|()| {
                    requirements.add_input_callbacks(
                        tap.settle,
                        index,
                        path,
                        &format!(": settle={}", tap.settle),
                    )
                })
        }
        Action::TapPlayerKey(tap) => {
            if tap.hold == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "tap_player_key hold must be positive",
                )));
            }
            if tap.value > 1 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    format!("tap_player_key value must be 0 or 1, got {}", tap.value),
                )));
            }
            requirements.add_input_callbacks(
                tap.hold.saturating_add(tap.settle),
                index,
                path,
                &format!(": hold={}, settle={}", tap.hold, tap.settle),
            )
        }
        _ => return None,
    };
    Some(outcome)
}

/// Validate solar-system navigation steps. Returns `None` for other steps.
fn validate_navigation_step(
    step: &Action,
    index: usize,
    path: &str,
    requirements: &mut StepRequirements,
) -> Option<Result<(), AutomationError>> {
    let max_ticks = match step {
        Action::NavigateToMoon(navigation) => {
            if navigation.planet > 8 || navigation.moon > 3 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    format!(
                        "navigate_to_moon target must be planet 0..=8 and moon 0..=3, got planet={} moon={}",
                        navigation.planet, navigation.moon
                    ),
                )));
            }
            if navigation.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "navigate_to_moon max_ticks must be positive",
                )));
            }
            navigation.max_ticks
        }
        Action::NavigateToContact(step) => {
            if step.race >= 25 || step.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "navigate_to_contact requires race 0..24 and positive max_ticks",
                )));
            }
            step.max_ticks
        }
        Action::NavigateToOrbit(navigation) => {
            if navigation.planet > 8 || navigation.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "navigate_to_orbit requires planet 0..=8 and positive max_ticks",
                )));
            }
            if navigation.patrol_policy != PatrolPolicy::Stop
                && navigation.encounter_response.is_some()
            {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "navigate_to_orbit must choose patrol_policy or encounter_response",
                )));
            }
            navigation.max_ticks
        }
        Action::UseDevice(step) => {
            if step.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "use_device requires positive max_ticks",
                )));
            }
            step.max_ticks
        }
        Action::CollectEnergyNode(step) => {
            if step.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "collect_energy_node requires positive max_ticks",
                )));
            }
            step.max_ticks
        }
        Action::FlyToStar(flight) => {
            if flight.retreat_encounters && flight.encounter_response.is_some() {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "flight retreat and encounter_response are mutually exclusive",
                )));
            }
            if flight.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "fly_to_star max_ticks must be positive",
                )));
            }
            flight.max_ticks
        }
        Action::NavigateToHyperspace(navigation) => {
            if navigation.retreat_encounters && navigation.encounter_response.is_some() {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "departure retreat and encounter_response are mutually exclusive",
                )));
            }
            if navigation.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "navigate_to_hyperspace max_ticks must be positive",
                )));
            }
            navigation.max_ticks
        }
        Action::TurnFlagship(turn) => {
            if !(1..=15).contains(&turn.facings) || turn.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "turn_flagship requires facings 1..=15 and positive max_ticks",
                )));
            }
            turn.max_ticks
        }
        Action::CollectPlanetMinerals(collect) => {
            if collect.minimum_units == 0 || collect.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "collect_planet_minerals requires positive minimum_units and max_ticks",
                )));
            }
            collect.max_ticks
        }
        Action::FightSamatra(fight) => {
            if fight.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "fight_samatra requires positive max_ticks",
                )));
            }
            fight.max_ticks
        }
        Action::FightBattle(fight)
        | Action::FightEncounter(fight)
        | Action::RetreatEncounter(fight) => {
            if fight.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "fight actions require positive max_ticks",
                )));
            }
            fight.max_ticks
        }
        Action::NavigateToPlanet(navigation) => {
            if navigation.planet > 8 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    format!(
                        "navigate_to_planet planet must be 0..=8, got {}",
                        navigation.planet
                    ),
                )));
            }
            if navigation.max_ticks == 0 {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "navigate_to_planet max_ticks must be positive",
                )));
            }
            if navigation.patrol_policy != PatrolPolicy::Stop
                && navigation.encounter_response.is_some()
            {
                return Some(Err(AutomationError::step(
                    path,
                    index,
                    "navigate_to_planet must choose patrol_policy or encounter_response",
                )));
            }
            navigation.max_ticks
        }
        _ => return None,
    };
    Some(requirements.add_bounded_wait(max_ticks, index, path))
}

/// Enforce `max >= required + 1` using checked arithmetic.
fn check_static_lower_bound(
    budget_name: &str,
    required: u64,
    max: u64,
    path: &str,
) -> Result<(), AutomationError> {
    let needed = required
        .checked_add(1)
        .ok_or_else(|| AutomationError::ArithmeticOverflow {
            path: path.to_string(),
            reason: format!("required {budget_name} + 1 overflow"),
        })?;
    if max < needed {
        // Find the offending step index for a precise message by reporting
        // the aggregate; the per-step contributions are already validated.
        return Err(AutomationError::InsufficientBudget {
            path: path.to_string(),
            step: 0,
            reason: format!(
                "{budget_name}={max} admits at most {} callbacks but the script statically requires {required} admitted (need at least {needed})",
                max.saturating_sub(1)
            ),
        });
    }
    Ok(())
}

/// Validate final-`finish` semantics: exactly one finish, and it is last.
fn validate_finish_semantics(steps: &[Action], path: &str) -> Result<(), AutomationError> {
    let finish_count = steps.iter().filter(|a| matches!(a, Action::Finish)).count();
    if finish_count == 0 {
        return Err(AutomationError::FinishSemantics {
            path: path.to_string(),
            reason: "script must contain exactly one final 'finish' step, found none".to_string(),
        });
    }
    if finish_count > 1 {
        return Err(AutomationError::FinishSemantics {
            path: path.to_string(),
            reason: format!("script must contain exactly one 'finish' step, found {finish_count}"),
        });
    }
    // Exactly one: it must be last. `steps` is guaranteed nonempty because
    // empty steps were rejected above, but guard defensively rather than
    // panicking.
    let is_last_finish = steps
        .last()
        .map(|last| matches!(last, Action::Finish))
        .unwrap_or(false);
    if !is_last_finish {
        return Err(AutomationError::FinishSemantics {
            path: path.to_string(),
            reason: "'finish' must be the last step".to_string(),
        });
    }
    Ok(())
}

/// `expect_quit` is only meaningful as the quit selection's outcome: it follows
/// a `select` tap and is followed directly by `finish`.
fn validate_expect_quit_placement(steps: &[Action], path: &str) -> Result<(), AutomationError> {
    for (index, step) in steps.iter().enumerate() {
        if !matches!(step, Action::ExpectQuit(_)) {
            continue;
        }
        let after_select = index
            .checked_sub(1)
            .and_then(|previous| steps.get(previous))
            .is_some_and(|previous| {
                matches!(
                    previous,
                    Action::TapMenuKey(TapMenuKeyStep {
                        key: MenuKey::Select,
                        ..
                    })
                )
            });
        let before_finish = matches!(steps.get(index + 1), Some(Action::Finish));
        if !after_select || !before_finish {
            return Err(AutomationError::step(
                path,
                index,
                "expect_quit must directly follow a tap_menu_key select and directly precede finish",
            ));
        }
    }
    Ok(())
}

/// Parse a `RestartMenuItem` from its canonical name, rejecting unknown
/// stringly-typed values and raw indices.
fn parse_menu_item(
    name: &str,
    step: usize,
    path: &str,
) -> Result<RestartMenuItem, AutomationError> {
    match name {
        "NewGame" => Ok(RestartMenuItem::NewGame),
        "LoadGame" => Ok(RestartMenuItem::LoadGame),
        "SuperMelee" => Ok(RestartMenuItem::SuperMelee),
        "Setup" => Ok(RestartMenuItem::Setup),
        "Quit" => Ok(RestartMenuItem::Quit),
        other => Err(AutomationError::step(
            path,
            step,
            format!(
                "assert_main_menu_transition: unknown menu item '{other}'; expected one of: NewGame, LoadGame, SuperMelee, Setup, Quit"
            ),
        )),
    }
}

// ===========================================================================
//  Unit tests (TDD — written before/with implementation)
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    include!("script/tests/topic_1.rs");
    include!("script/tests/topic_2.rs");
    include!("script/tests/topic_3.rs");
    include!("script/tests/topic_4.rs");
}
