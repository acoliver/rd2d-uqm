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

mod assertions;
mod document;
mod keys;
mod menu_key;
mod parse;
mod resolved;
mod steps;
mod validate;
mod validate_keys;
mod validate_navigation;
mod waits;

pub use crate::automation::melee_fixture::SetupMeleeMutualLossFixtureStep;
pub use document::{
    Action, Budgets, MainMenuTransition, MainMenuTransitionDto, NativeObligation, RootDocument,
    ScriptStep, StartSave, StartTeam, ValidatedScript, START_SAVE_SLOT_COUNT,
};
pub use keys::{PlayerKey, PlayerSlot};
pub use menu_key::MenuKey;
pub use parse::parse_script;
pub use resolved::{ResolvedScenario, RESOLVED_SCENARIO_SCHEMA};
pub use steps::{
    ActivityAssertion, BattleFramesAssertion, CaptureStep, CaptureWhen, CollectPlanetMineralsStep,
    CommunicationResponsesAssertion, DispatchAssertion, ExpectQuitStep, FightBattleStep,
    GameOptionsAssertion, HyperspaceDisplacementAssertion, HyperspacePositionRestoredAssertion,
    HyperspaceStationaryAssertion, ModeAssertion, NavigateToContactStep, NavigateToHyperspaceStep,
    NavigateToMoonStep, NavigateToOrbitStep, NavigateToPlanetStep, PatrolPolicy,
    PickBattleShipStep, PlanetMenuPhaseName, PlanetSideCollisionAssertion, PlanetSideOutcomeName,
    RecordHyperspacePositionStep, RecordSavedHyperspacePositionStep, SceneAssertion,
    SelectCommunicationResponseStep, SelectPlanetMenuStep, SelectResponseStep, SetMenuKeyStep,
    SetPlayerKeyStep, SetupPlanetSideCollisionFixtureStep, ShipElementAssertion,
    ShipResourcesAssertion, TapMenuKeyStep, TapPlayerKeyStep, TurnDirection, TurnFlagshipStep,
    WaitForBattleFramesStep, WaitForBattleShipLossStep, WaitForCommunicationEndStep,
    WaitForCommunicationReplayStep, WaitForCommunicationResponsesStep, WaitForDispatchStep,
    WaitForMainMenuReadyStep, WaitForPlanetSideEndStep, WaitForPlanetSideStartStep,
    WaitForStateStep, WaitInputTicksStep, WaitPresentationsStep,
};
pub use validate::{
    validate_script, CURRENT_SCHEMA_VERSION, MAIN_MENU_READY_MAX_INPUT_CALLBACKS,
    MINIMUM_SCHEMA_VERSION,
};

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

#[cfg(test)]
mod tests {
    use super::validate::{SPLASH_POLL_TICKS, SPLASH_SERVICED_CALLBACKS, SPLASH_WAIT_TICKS};
    use crate::automation::error::AutomationError;
    use crate::automation::scenario::AutomationScene;
    use crate::mainloop::restart_menu::types::RestartMenuItem;
    use std::path::Path;
    use uqm_modes::planet_side::cargo::ElementCategory;
    include!("script/tests/topic_1.rs");
    include!("script/tests/topic_2.rs");
    include!("script/tests/topic_3.rs");
    include!("script/tests/topic_4.rs");
}
