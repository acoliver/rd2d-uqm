//! The script document as written on disk, and its validated form.

use super::*;
use crate::automation::campaign_state::StatePredicate;
use crate::automation::error::AutomationError;
use crate::automation::scenario::AutomationScene;
use crate::mainloop::restart_menu::types::RestartMenuItem;
use serde::{Deserialize, Serialize};

pub(super) fn serialize_optional_scene<S: serde::Serializer>(
    scene: &Option<AutomationScene>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    scene.map(AutomationScene::name).serialize(serializer)
}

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
    WaitForPkunkRebirth(crate::automation::pkunk_rebirth::WaitStep),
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

    pub(super) fn validate(&self, script_path: &str) -> Result<(), AutomationError> {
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

    pub(super) fn validate(&self, script_path: &str) -> Result<(), AutomationError> {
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
