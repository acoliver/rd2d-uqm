//! Runtime automation coordinator — wires the scheduler, watchdog, and
//! runtime model to the live game loop.
//!
//! This module is the bridge between the pure model types (scheduler reducer,
//! watchdog reducer, runtime model) and the real C game loop. When
//! automation is active, the FFI hooks in `input_ffi.rs` call into this
//! coordinator to:
//!
//! 1. Feed admitted input callbacks to the scheduler reducer
//! 2. Apply planned effects (write/release menu keys, arm capture)
//! 3. Check terminal/watchdog conditions
//! 4. Write trace records to the ordered commit
//! 5. Signal stop when the script finishes or a terminal condition fires
//!
//! @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
//! @requirement REQ-FFI-001..005, REQ-SCHED-001, REQ-WATCH-001

mod assertions;
mod collecting;
mod communication;
mod current_action;
mod device;
mod effects;
mod fights;
mod finalization;
mod fixtures;
mod initialization;
mod input;
mod lander;
mod menu;
mod presentation;
use input::discard_held_repeat;
mod native_battle;
mod native_graphics;
mod restore_receipt;
#[cfg(test)]
mod restore_receipt_tests;
mod ship_spin_capture;
#[cfg(all(test, feature = "debug-process"))]
mod ship_spin_trace_tests;
pub(super) use native_graphics::MAIN_MENU_COMMITTED_OBSERVATION;
mod navigation;
mod parity;
mod save_capture;
mod scene;
mod semantic_waits;
mod star_flight;
mod step_navigation;
mod terminal;
mod tracing;

use crate::automation::{
    battle_fight::{BattleSnapshot, FightControl, FightProgress},
    battle_outcome, campaign_state,
    flagship_turn::TurnProgress,
    flight_position::FlightPositionTracker,
    input_ffi, mode,
    outcome::TerminalClass,
    planet_minerals::{self, CollectProgress},
    runtime::Run,
    scenario::{self, PendingStartScene, SceneActivationBoundary},
    scheduler::{
        scheduler_reduce, ActionPhase, CaptureGeneration, EffectPlan, SchedulerConfig,
        SchedulerEvent, SchedulerState, TerminalOutcome,
    },
    script::{Action, ActivityAssertion, PlayerSlot, ValidatedScript},
    trace::{ActivityEvidence, ReadinessEvidence, SeedApplication, SeedDomain, TraceRecord},
    trace_event::{Event, Semantic},
    watchdog::{
        watchdog_reduce, CallbackKind, ClockSample, WatchdogEntry, WatchdogLimits, WatchdogOutcome,
    },
};

#[cfg(test)]
use crate::automation::trace::RecordKind;
use parking_lot::Mutex;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use uqm_engine::battle::observation::samatra::{
    Events as SamatraEvents, Snapshot as SamatraSnapshot,
};
use uqm_engine::observe::Presented;
use uqm_engine::{battle::Cx, graphics::presented_frame::PresentedFrame, StoryKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingPlayerInput {
    /// The zero-based local player the write targeted.
    player: usize,
    index: i32,
    value: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayerInputObservation {
    Matched { current: i32, pulsed: i32 },
    Missing,
    Contradictory { current: i32, pulsed: i32 },
}

fn observe_player_input_with(
    pending: PendingPlayerInput,
    observer: impl FnOnce(i32) -> Option<(i32, i32)>,
) -> PlayerInputObservation {
    let Some((current, pulsed)) = observer(pending.index) else {
        return PlayerInputObservation::Missing;
    };
    let matches_write = match pending.value {
        0 => current == 0 && pulsed == 0,
        1 => current == 1 && matches!(pulsed, 0 | 1),
        _ => false,
    };
    if matches_write {
        PlayerInputObservation::Matched { current, pulsed }
    } else {
        PlayerInputObservation::Contradictory { current, pulsed }
    }
}

/// Outcome of servicing a planet-side wait for one input callback.
#[derive(Debug, Default, PartialEq, Eq)]
struct PlanetSideWaitResult {
    /// Whether the wait's condition is now satisfied.
    reached: bool,
    /// Trace labels to record for this callback.
    labels: Vec<String>,
}

impl PlanetSideWaitResult {
    fn pending() -> Self {
        Self::default()
    }

    fn reached(label: String) -> Self {
        Self {
            reached: true,
            labels: vec![label],
        }
    }
}

/// A scripted player input awaiting production-state observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingAcceptedPlayerInput {
    key: crate::automation::script::PlayerKey,
    injection: PendingPlayerInput,
}

/// Whether a settled trip satisfies a wait bound to `awaited`.
///
/// The wait must be bound to a started trip, that exact trip must be the one
/// being observed, it must have settled, and its terminal code must match.
fn planet_side_wait_satisfied(
    awaited: Option<u64>,
    observation: &uqm_engine::observe_port::planet_side::PlanetSideObservation,
    outcome: crate::automation::script::PlanetSideOutcomeName,
) -> bool {
    awaited == Some(observation.generation)
        && !observation.active
        && observation.terminal == outcome.terminal_code()
}

/// Describe the trip state a `wait_for_planet_side_end` last observed before
/// it exhausted its ticks.
fn planet_side_wait_mismatch_label(
    awaited: Option<u64>,
    observation: &uqm_engine::observe_port::planet_side::PlanetSideObservation,
    outcome: crate::automation::script::PlanetSideOutcomeName,
) -> String {
    format!(
        "planet_side_wait_unsatisfied:awaited={awaited:?}:expected_terminal={}:\
         generation={}:active={}:terminal={}:phase={}:crew={}",
        outcome.terminal_code(),
        observation.generation,
        observation.active,
        observation.terminal,
        uqm_engine::observe_port::planet_side::phase_name(observation.phase),
        observation.current_crew
    )
}

/// Callbacks in one repetition of the orbital-exit key sequence.
const ORBIT_EXIT_PERIOD: u64 = 6;

/// Menu keys `(cancel, up, select)` that leave orbit, one admitted callback
/// at a time.
///
/// Orbit may be left from two menus. `DoScan` (scan.c) is open right after a
/// lander returns: Cancel exits it back to `DoPlanetOrbit`, whereas Up and
/// Select there would move within the scan items and scan or dispatch again.
/// Cancel is ignored by the `DoPlanetOrbit` menu itself (`DoMenuChooser`
/// only reacts to it in the alternate cargo menu), so it is safe to press
/// first from either state. `PlanetOrbitMenu` always opens on the first item
/// (SCAN), and NAVIGATION is the last, so one Up wraps the cursor straight
/// onto it and Select confirms. `DoMenuChooser` honours Up in both the PC and
/// 3DO menu layouts. Every key is pulsed, so each press needs an intervening
/// release to register as a new press.
fn orbit_exit_menu_keys(phase: u64) -> (bool, bool, bool) {
    match phase % ORBIT_EXIT_PERIOD {
        0 => (true, false, false),
        2 => (false, true, false),
        4 => (false, false, true),
        _ => (false, false, false),
    }
}

fn next_orbit_exit_keys(phase: &AtomicU64, leave_orbit: bool) -> (bool, bool, bool) {
    if leave_orbit {
        orbit_exit_menu_keys(phase.fetch_add(1, Ordering::AcqRel))
    } else {
        phase.store(0, Ordering::Release);
        (false, false, false)
    }
}

/// Default RNG seed for scripts that predate explicit seed selection.
pub const AUTOMATION_SEED: u32 = 0x55AA_2317;

/// What the main-menu readiness record reports as having become ready.
pub const MAIN_MENU_READINESS_SUBJECT: &str = "main_menu";

/// The trace label that proves a scripted quit: the game set `CHECK_ABORT`
/// from the restart menu's Quit entry and the script declared `expect_quit`.
pub const QUIT_VERIFIED_LABEL: &str = "quit_verified:activity=0x4000";

/// The production observation that proves main-menu readiness: the restart
/// menu finished initialization and accepts input.
pub const MAIN_MENU_READINESS_OBSERVATION: &str = "restart_menu_first_frame_initialized";

// ===========================================================================
//  AutomationObserver state (global, single-threaded in RUST_OWNS_MAIN mode)
// ===========================================================================

/// Maximum number of non-state-assertion steps, including the current step,
/// searched for a pending communication response action. State assertions only
/// observe the synchronous prerequisite chain and do not consume a slot.
const SEMANTIC_LOOKAHEAD: usize = 4;
/// Mutable inner state, protected by a Mutex. In RUST_OWNS_MAIN mode this
/// is effectively uncontended (single-threaded), but the Mutex ensures
/// memory safety and Sync-ness.
struct CoordInner {
    /// Whether readiness has been observed, which starts the idle watchdog and
    /// stops the startup one.
    ready: bool,
    /// When progress was last admitted, for the idle watchdog.
    last_progress: Instant,
    sched_state: SchedulerState,
    checkpoint_step: usize,
    native_publication_pending: bool,
    #[cfg(feature = "debug-process")]
    native_playable_published: bool,
    input_seen: u64,
    present_seen: u64,
    last_observed: Instant,
    accepted_player_inputs: u64,
    pending_player_input: Option<PendingAcceptedPlayerInput>,
    /// Menu key a scripted tap held down this update after its press.
    held_repeat_key: Option<crate::automation::script::MenuKey>,
    verified_battle_frames: u64,
    native_battle_previous_ms: [Option<u64>; 3],
    /// Hyperspace position snapshot awaiting its displacement assertion.
    flight_position: FlightPositionTracker,
    pkunk_rebirth: super::pkunk_rebirth::Tracker,
    /// Battle proof survives the capture steps between Sa-Matra milestones.
    samatra: crate::automation::samatra::Controller,
    current: current_action::CurrentAction,
    patrol_response_pending: bool,
    /// Queued menu transition events that arrived while the scheduler
    /// was not in WaitingSemantic. Replayed when the scheduler enters
    /// WaitingSemantic.
    pending_transitions: Vec<(u8, u8)>,
    /// The restart menu reported that Quit was selected (activity set to
    /// `CHECK_ABORT`). The game exits right after, before another input
    /// callback, so finalization settles whether the script expected it.
    quit_selected: bool,
    pending_main_menu_ready: bool,
    /// The label of the currently armed capture step, if any.
    /// Used when the capture completes to write a PNG artifact.
    armed_capture_label: Option<String>,
    /// Declarative start scene, consumed once at the game-initialized boundary.
    pending_start_scene: PendingStartScene,
    /// Most recent communication completion consumed by a completion wait.
    consumed_communication_completions: u64,
    /// Most recent dispatch generation consumed by a dispatch wait.
    consumed_dispatch_generation: u64,
    /// Last observed planet-side (generation, phase), so transitions are traced
    /// once each without swallowing a repeated phase in a later trip.
    observed_planet_side_phase: Option<(u64, u32)>,
    /// Generation latched by `wait_for_planet_side_start`, which
    /// `wait_for_planet_side_end` must match so a settled earlier trip cannot
    /// satisfy a later wait.
    awaited_planet_side_generation: Option<u64>,
    /// Most recent communication response generation selected semantically.
    consumed_response_generation: u64,
    /// Most recent communication replay generation consumed semantically.
    consumed_replay_generation: u64,
    /// Most recent planet-menu generation selected semantically.
    consumed_planet_menu_generation: u64,
    /// Most recent battle ship picker generation confirmed semantically.
    consumed_ship_picker_generation: u64,
    orbit: crate::automation::navigation::OrbitApproach,
    departure: navigation::Departure,
    /// Release a semantically injected Select key on the next callback.
    release_semantic_select: bool,
    parity_fixture: Option<crate::automation::melee_fixture::FixtureRun>,
    save_capture: Option<super::save_capture::Request>,
}

/// The automation coordinator, holding all live state needed to drive
/// the scheduler/watchdog during the game loop.
pub struct AutomationObserver {
    pub(crate) ui: super::ui_observation::UiObservation,
    pub(crate) scene: Mutex<scenario::SceneObservation>,
    pub(crate) ending: Mutex<super::ending::Ending>,
    // Default off. Only the private headless test enables this observation.
    restore_observation: Mutex<Option<restore_receipt::RestoreObservation>>,
    spin_capture: Mutex<ship_spin_capture::SpinCapture>,
    #[cfg(test)]
    restore_test_time: Mutex<Option<Instant>>,
    pub(crate) planet_side: Mutex<uqm_engine::observe_port::planet_side::PlanetSideSnapshot>,
    pub(crate) planet_side_fixtures:
        Mutex<uqm_modes::planet_side::automation_fixture::FixtureRequests>,
    pub(crate) planet_side_sequence: Mutex<u64>,
    pub(crate) planet_side_report: Mutex<bool>,
    #[cfg(feature = "debug-process")]
    pub(crate) pending_native_presentation:
        Mutex<Option<super::native_window::NativeWindowChildState>>,
    pub(crate) activity: uqm_engine::world::activity::ActivityControl,
    pub(crate) input: uqm_engine::input::InputControls,
    _configuration: uqm_engine::configuration::Configuration,
    /// Validated seed returned at each automation-owned RNG initialization.
    seed: u32,
    /// The validated script actions.
    actions: Vec<Action>,
    native_checkpoint_plan: Option<super::native_checkpoint::NativeCheckpointPlan>,
    native_trace: Option<Mutex<super::native_trace::NativeTraceJournal>>,
    parity: Option<Mutex<super::parity::Journal>>,
    /// The typed main-menu transition assertions from the script.
    transitions: Vec<crate::automation::script::MainMenuTransition>,
    /// Watchdog limits from the script budgets.
    watchdog_limits: WatchdogLimits,
    /// Wall-clock start time.
    started_at: Instant,
    /// Output root for artifacts/traces.
    output_root: PathBuf,
    run: Run,
    orbit_exit_phase: AtomicU64,
    pub(crate) battle: super::battle_observer::BattleObservation,
    /// Opt-in battle tick/gate sampling from UQM_MELEE_BATTLE_TRACE=1.
    pub(super) battle_trace_enabled: bool,
    /// Mutable inner state.
    inner: Mutex<CoordInner>,
}

impl AutomationObserver {
    /// Initialize a run-owned coordinator with a validated script.
    ///
    /// This is called from `main.rs` after `setup_automation` succeeds.
    /// It opens admission and writes the run_start trace.
    pub fn new(
        script: ValidatedScript,
        output_root: PathBuf,
        activity: uqm_engine::world::activity::ActivityControl,
        input: uqm_engine::input::InputControls,
        configuration: uqm_engine::configuration::Configuration,
    ) -> Arc<Self> {
        #[cfg(feature = "debug-process")]
        let native_limit = super::native_window::active_native_window_config()
            .map(|config| config.runtime_contract.inventory_limits.member_bytes);
        #[cfg(not(feature = "debug-process"))]
        let native_limit = None;
        Self::init_with_native_checkpoints(
            script,
            output_root,
            native_limit,
            activity,
            input,
            configuration,
        )
    }

    fn record_start(&self, trace_failed: bool) {
        let inner = self.inner.lock();
        self.write_trace(&inner, Event::RunStart);
        if trace_failed {
            self.set_terminal(TerminalClass::TraceFailure);
        }
    }

    fn elapsed_ms(&self) -> u64 {
        if uqm_engine::host::is_replay() {
            u64::from(uqm_engine::host::now_ms())
        } else {
            self.started_at.elapsed().as_millis() as u64
        }
    }

    /// Write only deterministic runtime observations, excluding host timing.
    pub fn write_replay_summary(&self, path: &std::path::Path) -> Result<(), String> {
        let callback = self.enter_callback();
        let Some(inner) = self.inner.try_lock() else {
            return Err("cannot summarize an active automation transaction".into());
        };
        if let (Some(_), Some(journal)) = (&callback, &self.parity) {
            journal.lock().flush().map_err(|error| error.to_string())?;
        }
        let summary = serde_json::json!({
            "completed": self.terminal_class() == Some(TerminalClass::Success),
            "inputs_admitted": inner.input_seen,
            "steps": uqm_engine::host::steps(),
            "presents": inner.present_seen,
            "final_activity": self.run.terminal.get().map_or(0, |terminal| terminal.activity),
        });
        std::fs::write(path, format!("{summary}\n")).map_err(|error| error.to_string())
    }

    /// Return one atomic semantic snapshot for the backend publication.
    ///
    /// The backend calls this after presenting pixels but before the corresponding coordinator
    /// presentation callback. The ordered commit's next sequence is the length of the exact
    /// reserved trace prefix; both semantic counters are protected by the coordinator lock.
    pub fn native_window_semantic_snapshot(&self) -> (u64, u64, u64) {
        let coord = self;
        let inner = coord.inner.lock();
        (
            coord.run.commit.next_sequence(),
            inner.accepted_player_inputs,
            inner.verified_battle_frames,
        )
    }

    /// Terminate active automation when an external evidence publisher fails.
    pub fn external_trace_failure(&self, detail: impl Into<String>) {
        let Some(_callback) = self.enter_callback() else {
            return;
        };
        let detail = detail.into();
        if let Some(inner) = self.inner.try_lock() {
            self.write_trace_labeled(&inner, detail.clone());
        }
        self.run.commit.fail(std::io::Error::other(detail));
        self.set_terminal(TerminalClass::TraceFailure);
    }

    /// Activate the script's start scene after game structures and initial
    /// events are initialized, before the first activity dispatch.
    pub(crate) fn prepare_start_scene(&self, cx: &mut Cx<'_>) -> Option<scenario::ScenePlan> {
        let _callback = self.enter_callback()?;
        if self.in_transaction() {
            self.reject_reentry();
            return None;
        }
        self.complete_admitted_load(cx);

        let scene = {
            let mut inner = self.inner.lock();
            match inner
                .pending_start_scene
                .take(SceneActivationBoundary::GameInitialized)
            {
                Ok(scene) => scene,
                Err(error) => {
                    self.write_trace_labeled(&inner, error.to_string());
                    self.set_terminal(TerminalClass::SemanticMismatch);
                    return None;
                }
            }
        };

        let scene = scene?;

        match self.activate_scene(cx, scene, SceneActivationBoundary::GameInitialized, |_| {}) {
            Ok(plan) => Some(plan),
            Err(error) => {
                let inner = self.inner.lock();
                self.write_trace_labeled(&inner, error.to_string());
                self.set_terminal(TerminalClass::SemanticMismatch);
                None
            }
        }
    }

    pub(crate) fn finish_start_scene(&self, plan: &scenario::ScenePlan) {
        let Some(_callback) = self.enter_callback() else {
            return;
        };
        let Some(inner) = self.transaction() else {
            return;
        };
        self.write_trace_labeled(&inner, format!("scene_activated:{}", plan.scene.name()));
    }

    fn evaluate_state(
        &self,
        cx: &uqm_engine::battle::Cx<'_>,
        predicate: &campaign_state::StatePredicate,
        world: &campaign_state::CampaignView,
    ) -> campaign_state::Evaluation {
        let source = campaign_state::LiveCampaign {
            world,
            boss: &|| crate::automation::samatra::observe(cx),
            ui: &self.ui,
            ending: *self.ending.lock(),
            flagship_destroyed: self.battle.flagship_destroyed.load(Ordering::SeqCst),
        };
        campaign_state::evaluate(predicate, &source)
    }

    /// When a `wait_for_planet_side_end` ran out of ticks, record the last
    /// observation it saw so the failure names the state the trip stalled in.
    fn trace_unsatisfied_planet_side_wait(&self, inner: &mut CoordInner) {
        let Some(Action::WaitForPlanetSideEnd(wait)) =
            self.actions.get(inner.sched_state.step_index)
        else {
            return;
        };
        let label = planet_side_wait_mismatch_label(
            inner.awaited_planet_side_generation,
            &self.planet_side.lock().observation,
            wait.outcome,
        );
        self.write_trace_labeled(inner, label);
    }

    fn verify_activity_assertion(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
    ) -> bool {
        let Some(Action::AssertActivity(assertion)) =
            self.actions.get(inner.sched_state.step_index)
        else {
            return false;
        };
        let word = world.activity;
        let evidence = activity_evidence(assertion, word);
        let passed = evidence.passed;
        if self.write_event(inner, Event::Activity(evidence)) {
            return true;
        }
        if !passed {
            self.set_terminal(TerminalClass::SemanticMismatch);
        }
        !passed
    }
}

fn scheduler_state_after_effects(
    previous: SchedulerState,
    transitioned: SchedulerState,
    accepted: bool,
) -> SchedulerState {
    if accepted {
        transitioned
    } else {
        previous
    }
}

fn activity_evidence(assertion: &ActivityAssertion, word: u16) -> ActivityEvidence {
    ActivityEvidence {
        word,
        mask: assertion.mask,
        equals: assertion.equals,
        passed: word & assertion.mask == assertion.equals,
    }
}

impl AutomationObserver {
    pub(crate) fn seed_value(&self, domain: u32, fallback: u32) -> u32 {
        let Some(_callback) = self.enter_callback() else {
            return fallback;
        };
        let Some(domain) = SeedDomain::from_ffi(domain) else {
            return fallback;
        };
        let Some(inner) = self.inner.try_lock() else {
            return fallback;
        };
        self.write_event(
            &inner,
            Event::Seed(SeedApplication {
                domain,
                seed: self.seed,
            }),
        );
        self.seed
    }
}

fn active_automation_status(
    terminal: Option<TerminalClass>,
    game_result: i32,
) -> Result<i32, String> {
    terminal
        .map(|class| crate::automation::lifecycle::map_status(Some(class), game_result))
        .ok_or_else(|| "automation run ended without a terminal outcome".into())
}

fn consume_new_generation(consumed: &mut u64, observed: u64) -> bool {
    if observed <= *consumed {
        return false;
    }
    *consumed = observed;
    true
}

/// Map a scheduler TerminalOutcome to a TerminalClass for the runtime mirror.
/// Map a watchdog outcome to the terminal class it ends the run with.
///
/// `None` means the callback is admitted and the run continues.
fn watchdog_terminal_class(outcome: WatchdogOutcome) -> Option<TerminalClass> {
    match outcome {
        WatchdogOutcome::Admit => None,
        WatchdogOutcome::InputCounterOverflow | WatchdogOutcome::PresentationCounterOverflow => {
            Some(TerminalClass::CounterOverflow)
        }
        WatchdogOutcome::InputTimeout => Some(TerminalClass::InputTimeout),
        WatchdogOutcome::PresentationTimeout => Some(TerminalClass::PresentationTimeout),
        WatchdogOutcome::WallTimeout => Some(TerminalClass::WallTimeout),
        WatchdogOutcome::ClockRegression => Some(TerminalClass::ClockRegression),
        WatchdogOutcome::StartupTimeout => Some(TerminalClass::StartupTimeout),
        WatchdogOutcome::IdleTimeout => Some(TerminalClass::IdleTimeout),
    }
}

fn map_scheduler_terminal(terminal: Option<TerminalOutcome>) -> TerminalClass {
    match terminal {
        Some(TerminalOutcome::FinishComplete) => TerminalClass::Success,
        Some(TerminalOutcome::SemanticMismatch) => TerminalClass::SemanticMismatch,
        Some(TerminalOutcome::CaptureMismatch) => TerminalClass::CaptureMismatch,
        Some(TerminalOutcome::StateVersionOverflow) => TerminalClass::StateVersionOverflow,
        Some(TerminalOutcome::CaptureGenerationOverflow) => {
            TerminalClass::CaptureGenerationOverflow
        }
        Some(TerminalOutcome::InvalidState) => TerminalClass::SemanticMismatch,
        None => TerminalClass::CooperativeStop,
    }
}

#[cfg(test)]
fn battle_frame_floor_reached(actual: u64, minimum: u64) -> bool {
    actual >= minimum
}

// ===========================================================================
//  Unit tests
// ===========================================================================

fn terminal_waits_for_player_input_observation(
    scheduler_state: SchedulerState,
    observation_pending: bool,
) -> bool {
    scheduler_state.is_terminal() && observation_pending
}

fn accepted_player_input_count(current: u64, observed_value: i32) -> Option<u64> {
    if observed_value == 0 {
        Some(current)
    } else {
        current.checked_add(1)
    }
}

#[cfg(test)]
fn player_input_trace_label(key: crate::automation::script::PlayerKey, value: i32) -> String {
    format!("player_input:key={key:?}:value={value}")
}

#[cfg(test)]
fn player_input_observation_trace_label(
    key: crate::automation::script::PlayerKey,
    intended: i32,
    current: i32,
    pulsed: i32,
) -> String {
    format!(
        "player_input_observed:key={key:?}:intended={intended}:current={current}:pulsed={pulsed}"
    )
}

#[cfg(test)]
fn presentation_wait_trace_label(count: u64) -> String {
    format!("wait_presentations:{count}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presented(frame: Option<PresentedFrame>) -> Presented {
        Presented {
            frame,
            stop: false,
            renderer: uqm_engine::graphics::renderer::Renderer::new(),
        }
    }

    pub(super) fn process_supplied(coord: &AutomationObserver) -> bool {
        crate::automation::input_admission::with_supplied(|setup| {
            coord.process_input_at_boundary(&mut campaign_state::empty_view, false, setup)
        })
    }

    #[test]
    fn samatra_resumes_after_an_open_gate_capture() -> Result<(), Box<dyn std::error::Error>> {
        use uqm_engine::battle::observation::{samatra::Generator, ShipState};

        let source = br#"{
            "version": 1, "name": "samatra-capture", "steps": [
                {"action":"fight_samatra","max_ticks":10,"until":"gate_open"},
                {"action":"capture","label":"open-gate"},
                {"action":"fight_samatra","max_ticks":10,"until":"gate_entered"},
                {"action":"finish"}
            ], "budgets":{"max_input_ticks":30,"max_presentations":10,"max_wallclock_seconds":60}
        }"#;
        let path = "test.json";
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, path)?,
            path,
        )?;
        let output = tempfile::tempdir()?;
        let coord = AutomationObserver::new(
            script,
            output.path().into(),
            uqm_engine::World::new().activity_control(),
            Default::default(),
            Default::default(),
        );
        let config = SchedulerConfig {
            actions: &coord.actions,
            transitions: &coord.transitions,
        };
        let mut inner = coord.inner.lock();
        let advance = |inner: &mut CoordInner, event| {
            let next = scheduler_reduce(&inner.sched_state, &config, event).new_state;
            coord.accept_state(inner, next);
        };
        let fight = |inner: &mut CoordInner, activity, events, snapshot, expected| {
            let Action::FightSamatra(step) = coord.actions[inner.sched_state.step_index] else {
                panic!("expected a Sa-Matra action");
            };
            let mut view = campaign_state::empty_view();
            view.activity = activity;
            let event = coord.service_samatra(
                (events, snapshot),
                &view,
                inner,
                step,
                SchedulerEvent::AdmittedInput,
            );
            assert_eq!(coord.terminal_class(), None);
            assert_eq!(event, expected);
            advance(inner, event);
        };

        let mut events = SamatraEvents {
            generation: 1,
            ..Default::default()
        };
        let mut snapshot = SamatraSnapshot::initial((8192, 7680));
        snapshot.player = Some(ShipState {
            x: 4200,
            y: 3700,
            facing: 0,
            crew: 18,
        });
        snapshot.generators = (0..8)
            .map(|id| Generator {
                id,
                x: 4600,
                y: 4000,
                hit_points: 15,
            })
            .collect();
        fight(
            &mut inner,
            0x201,
            events,
            Some(snapshot.clone()),
            SchedulerEvent::AdmittedInput,
        );

        events.destroyed = u8::MAX;
        snapshot.remaining = 0;
        snapshot.generators.clear();
        snapshot.gate_open = true;
        fight(
            &mut inner,
            0x201,
            events,
            Some(snapshot.clone()),
            SchedulerEvent::NavigationReached,
        );

        advance(&mut inner, SchedulerEvent::AdmittedInput);
        let ActionPhase::WaitingCapture { generation } = inner.sched_state.phase else {
            panic!("expected the open-gate capture");
        };
        advance(&mut inner, SchedulerEvent::CommittedPresent { generation });

        snapshot.bomb_carrier = true;
        fight(
            &mut inner,
            0x201,
            events,
            Some(snapshot),
            SchedulerEvent::AdmittedInput,
        );
        events.gate_entered = true;
        fight(
            &mut inner,
            1,
            events,
            None,
            SchedulerEvent::NavigationReached,
        );
        assert!(matches!(
            coord.actions[inner.sched_state.step_index],
            Action::Finish
        ));
        Ok(())
    }

    #[test]
    fn commander_fixtures_keep_selection_in_pending_speech_lookahead() {
        for name in ["comm-encounter-v1", "u14-commander-replay-summary"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("scripts")
                .join(format!("{name}.json"));
            let script = crate::automation::validate_script(
                crate::automation::parse_script(&std::fs::read(&path).unwrap(), &path).unwrap(),
                &path,
            )
            .unwrap();
            let directory = tempfile::tempdir().unwrap();
            let coord = AutomationObserver::new(
                script,
                directory.path().into(),
                uqm_engine::World::new().activity_control(),
                Default::default(),
                Default::default(),
            );
            coord.inner.lock().sched_state.step_index = 13;
            assert!(matches!(
                coord.actions[13],
                Action::WaitForCommunicationResponses(_)
            ));
            assert!(coord.pending_communication_response_action(3), "{name}");
            assert!(!coord.pending_communication_response_action(0), "{name}");

            if name == "u14-commander-replay-summary" {
                assert!(!coord.pending_communication_response_action(2));
                // The extra tail assertion displaced selection from the unchanged
                // four-action window and let the timed voice fallback run instead.
                coord.inner.lock().sched_state.step_index = 12;
                assert!(!coord.pending_communication_response_action(3));
            }
        }
    }

    #[test]
    fn application_releases_its_observer_while_external_handles_remain_alive() {
        const CHILD: &str = "UQM_OBSERVER_OWNERSHIP_TEST";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "automation::coordinator::tests::application_releases_its_observer_while_external_handles_remain_alive"])
            .env(CHILD, "1").status().unwrap();
            assert!(status.success());
            return;
        }
        let source = serde_json::to_vec(&serde_json::json!({
            "version": 1, "name": "ownership", "steps": [{"action": "finish"}],
            "budgets": {"max_input_ticks": 10, "max_presentations": 10, "max_wallclock_seconds": 10}
        }))
        .unwrap();
        let script = crate::automation::validate_script(
            crate::automation::parse_script(&source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let game = uqm_engine::Game::new();
        let observer = AutomationObserver::new(
            script,
            directory.path().into(),
            game.world.activity_control(),
            uqm_engine::input::InputControls::default(),
            Default::default(),
        );
        let mut application = crate::app::Application::new(game, Some(observer.clone()));
        application.install_input(Default::default());
        assert!(Arc::ptr_eq(application.observer().unwrap(), &observer));
        let mut handle = application.game.kernel.input_runtime().observer();
        handle.checkpoint(&uqm_engine::observe::CheckpointView::FlagshipDestroyed);
        drop(handle);
        assert!(observer.battle.flagship_destroyed.load(Ordering::SeqCst));
        drop(application);
        assert_eq!(Arc::strong_count(&observer), 1);
    }

    fn seed_application(
        output: &std::path::Path,
    ) -> Result<crate::app::Application, crate::automation::AutomationError> {
        let source = br#"{"version":2,"name":"close-seed","seed":42,"fixture":"close-seed","steps":[{"action":"finish"}],"budgets":{"max_input_ticks":10,"max_presentations":10,"max_wallclock_seconds":60}}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json")?,
            "test.json",
        )?;
        let game = uqm_engine::Game::new();
        let observer = AutomationObserver::new(
            script,
            output.into(),
            game.world.activity_control(),
            Default::default(),
            Default::default(),
        );
        Ok(crate::app::Application::new(game, Some(observer)))
    }

    fn drain_seed_trace(owner: &AutomationObserver) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        owner.run.commit.publish_all(&mut bytes)?;
        Ok(bytes)
    }

    fn seed_trace(bytes: &[u8]) -> Result<Vec<TraceRecord>, Box<dyn std::error::Error>> {
        Ok(std::str::from_utf8(bytes)?
            .lines()
            .map(TraceRecord::from_jsonl)
            .collect::<Result<_, _>>()?)
    }

    fn run_snapshot(
        owner: &AutomationObserver,
    ) -> (SchedulerState, u64, u64, u64, Option<TerminalClass>, u16) {
        let inner = owner.inner.lock();
        (
            inner.sched_state,
            inner.input_seen,
            inner.present_seen,
            inner.accepted_player_inputs,
            owner.terminal_class(),
            owner.activity.activity(),
        )
    }

    #[test]
    fn retained_seed_callback_after_finalize_is_neutral() -> Result<(), Box<dyn std::error::Error>>
    {
        use crate::automation::lifecycle::TeardownReceipt;
        use crate::automation::observer::Handle;
        use uqm_engine::observe::{InputView, Observer};

        assert!(!uqm_engine::host::is_replay());
        let closed_output = tempfile::tempdir().unwrap();
        let live_output = tempfile::tempdir().unwrap();
        let closed_app = seed_application(closed_output.path())?;
        let mut retained = Handle(closed_app.observer().unwrap().clone());
        let mut live_app = seed_application(live_output.path())?;
        let mut live = Handle(live_app.observer().unwrap().clone());
        assert_eq!(retained.0.finalize(0), Ok(1));
        drop(closed_app);
        assert_eq!(Arc::strong_count(&retained.0), 1);

        let trace_path = closed_output.path().join("trace.jsonl");
        let receipt_path = closed_output.path().join("teardown-complete.json");
        let trace = std::fs::read(&trace_path).unwrap();
        let receipt_bytes = std::fs::read(&receipt_path).unwrap();
        let receipt: TeardownReceipt = serde_json::from_slice(&receipt_bytes).unwrap();
        assert_eq!(receipt.terminal, Some(TerminalClass::SemanticMismatch));
        assert_eq!((receipt.game_status, receipt.process_status), (0, 1));
        assert!(
            receipt.runtime_finalized
                && receipt.runtime_deactivated
                && receipt.callbacks_quiescent
                && receipt.trace_durable
        );
        let durable = seed_trace(&trace)?;
        assert_eq!(
            durable
                .iter()
                .filter(|r| r.kind == RecordKind::RunEnd)
                .count(),
            1
        );
        assert!(durable.iter().all(|r| r.seed_application.is_none()));
        assert!(drain_seed_trace(&retained.0)?.is_empty());
        let (closed_state, live_state) = (run_snapshot(&retained.0), run_snapshot(&live.0));
        let closed_sequence = retained.0.run.commit.next_sequence();
        let live_sequence = live.0.run.commit.next_sequence();
        let view = InputView::Seed {
            domain: SeedDomain::NEW_GAME_ID,
            fallback: 999,
        };
        let late = uqm_engine::Game::new().with_context(|cx| retained.input_admitted(&view, cx));
        let control = live_app
            .game
            .with_context(|cx| live.input_admitted(&view, cx));
        assert_eq!(late.seed, Some(999));
        assert_eq!(control.seed, Some(42));
        assert_eq!(run_snapshot(&retained.0), closed_state);
        assert_eq!(run_snapshot(&live.0), live_state);
        assert_eq!(retained.0.run.commit.next_sequence(), closed_sequence);
        assert_eq!(live.0.run.commit.next_sequence(), live_sequence + 1);
        assert!(drain_seed_trace(&retained.0)?.is_empty());
        let control = seed_trace(&drain_seed_trace(&live.0)?)?;
        assert_eq!(control.len(), 2);
        assert_eq!(control[0].kind, RecordKind::RunStart);
        assert_eq!(control[1].sequence, live_sequence);
        assert_eq!(control[1].kind, RecordKind::SeedApplication);
        assert_eq!(
            control[1].seed_application,
            Some(SeedApplication {
                domain: SeedDomain::NewGame,
                seed: 42
            })
        );
        assert_eq!(std::fs::read(&trace_path).unwrap(), trace);
        assert_eq!(std::fs::read(&receipt_path).unwrap(), receipt_bytes);
        assert!(!live_output.path().join("trace.jsonl").exists());
        assert!(!late.stop && late.planet_side.is_none() && late.comm_response.is_none());
        assert!(!retained.0.run.commit.has_failed());
        assert!(!live.0.run.commit.has_failed());
        assert!(!live_output.path().join("teardown-complete.json").exists());
        Ok(())
    }

    #[test]
    fn initialization_without_a_scene_never_enters_the_owner_slot() {
        let source = br#"{"version":1,"name":"no-scene","steps":[{"action":"finish"}],"budgets":{"max_input_ticks":10,"max_presentations":10,"max_wallclock_seconds":60}}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let output = tempfile::tempdir().unwrap();
        let observer = crate::automation::AutomationObserver::new(
            script,
            output.path().into(),
            uqm_engine::World::new().activity_control(),
            uqm_engine::input::InputControls::default(),
            Default::default(),
        );
        let before = observer.run.commit.next_sequence();
        let mut game = uqm_engine::Game::new();
        let mut battle = uqm_engine::battle::Battle::new();
        let mut cx = uqm_engine::battle::Cx::new(&mut battle, &mut game.world, &mut game.kernel);
        assert!(observer.prepare_start_scene(&mut cx).is_none());
        assert_eq!(observer.run.commit.next_sequence(), before);
    }

    #[test]
    fn replay_generation_is_consumed_once_and_retains_early_events() {
        let mut consumed = 0;

        assert!(consume_new_generation(&mut consumed, 1));
        assert_eq!(consumed, 1);
        assert!(!consume_new_generation(&mut consumed, 1));
        assert!(consume_new_generation(&mut consumed, 2));
        assert_eq!(consumed, 2);
    }
    #[test]
    fn semantic_trace_labels_bind_observed_player_input_and_presentation_waits() {
        assert_eq!(
            player_input_trace_label(crate::automation::script::PlayerKey::Thrust, 1),
            "player_input:key=Thrust:value=1"
        );
        assert_eq!(
            player_input_observation_trace_label(
                crate::automation::script::PlayerKey::Weapon,
                1,
                1,
                1,
            ),
            "player_input_observed:key=Weapon:intended=1:current=1:pulsed=1"
        );
        assert_eq!(presentation_wait_trace_label(300), "wait_presentations:300");
        use crate::automation::script::PlayerKey::Thrust;
        for (event, old) in [
            (
                Semantic::PlayerObserved {
                    key: Thrust,
                    intended: 1,
                    current: 1,
                    pulsed: 0,
                },
                player_input_observation_trace_label(Thrust, 1, 1, 0),
            ),
            (
                Semantic::PlayerApplied {
                    key: Thrust,
                    intended: 0,
                },
                player_input_trace_label(Thrust, 0),
            ),
            (
                Semantic::Presentations(300),
                presentation_wait_trace_label(300),
            ),
        ] {
            assert_eq!(event.legacy_label(), old);
        }
    }

    #[test]
    fn battle_frame_wait_requires_the_observed_floor() {
        assert!(!battle_frame_floor_reached(0, 1));
        assert!(!battle_frame_floor_reached(299, 300));
        assert!(battle_frame_floor_reached(1, 1));
        assert!(battle_frame_floor_reached(334, 300));
    }

    #[test]
    fn post_update_observation_accepts_and_rejects_without_a_presentation() {
        let press = PendingPlayerInput {
            player: PlayerSlot::One.index(),
            index: 4,
            value: 1,
        };
        assert_eq!(
            observe_player_input_with(press, |_| Some((1, 1))),
            PlayerInputObservation::Matched {
                current: 1,
                pulsed: 1,
            }
        );
        assert_eq!(
            observe_player_input_with(press, |_| Some((1, 0))),
            PlayerInputObservation::Matched {
                current: 1,
                pulsed: 0,
            }
        );
        let release = PendingPlayerInput {
            player: PlayerSlot::One.index(),
            index: 4,
            value: 0,
        };
        assert_eq!(
            observe_player_input_with(release, |_| Some((0, 0))),
            PlayerInputObservation::Matched {
                current: 0,
                pulsed: 0,
            }
        );
        assert_eq!(
            observe_player_input_with(release, |_| Some((1, 0))),
            PlayerInputObservation::Contradictory {
                current: 1,
                pulsed: 0,
            }
        );
        assert_eq!(
            observe_player_input_with(press, |_| None),
            PlayerInputObservation::Missing
        );
    }

    #[test]
    fn admitted_player_tap_observes_press_hold_and_release(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::automation::observer::Handle;
        use crate::automation::script::PlayerKey;
        use uqm_engine::observe::{InputView, Observer};

        let source = br#"{"version":1,"name":"observed-input","steps":[{"action":"tap_player_key","key":"thrust","value":1,"hold":2,"settle":1},{"action":"finish"}],"budgets":{"max_input_ticks":10,"max_presentations":10,"max_wallclock_seconds":60}}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json")?,
            "test.json",
        )?;
        let output = tempfile::tempdir()?;
        let mut game = uqm_engine::Game::new();
        let input = uqm_engine::input::InputControls::default();
        input.set_default_menu_repeat(0);
        let owner = AutomationObserver::new(
            script,
            output.path().into(),
            game.world.activity_control(),
            input.clone(),
            Default::default(),
        );
        let mut observer = Handle(owner.clone());
        let thrust = usize::from(PlayerKey::Thrust.index());
        for (tick, expected) in [(1, (1, 1)), (2, (1, 0)), (3, (0, 0))] {
            assert!(
                !game
                    .with_context(|cx| observer.input_admitted(&InputView::BeforeUpdate, cx))
                    .stop
            );
            let frame = input.immediate();
            input.advance(frame, frame, tick);
            assert_eq!(
                (
                    input.current().key[0][thrust],
                    input.pulsed().key[0][thrust]
                ),
                expected
            );
            assert!(
                !game
                    .with_context(|cx| observer.input_admitted(&InputView::AfterUpdate(0), cx))
                    .stop
            );
        }
        assert_eq!(owner.inner.lock().accepted_player_inputs, 1);
        let trace = seed_trace(&drain_seed_trace(&owner)?)?;
        let observed: Vec<_> = trace
            .iter()
            .filter_map(|record| record.label.as_deref())
            .filter(|label| label.starts_with("player_input_observed:"))
            .collect();
        assert_eq!(
            observed,
            [
                "player_input_observed:key=Thrust:intended=1:current=1:pulsed=1",
                "player_input_observed:key=Thrust:intended=1:current=1:pulsed=0",
                "player_input_observed:key=Thrust:intended=0:current=0:pulsed=0",
            ]
        );
        Ok(())
    }

    #[test]
    fn held_tap_discards_the_repeat_pulse_of_exactly_its_key() {
        use crate::automation::script::MenuKey;

        let mut discarded = Vec::new();
        assert!(discard_held_repeat(Some(MenuKey::Down), |index| {
            discarded.push(index);
            true
        }));
        assert_eq!(discarded, [6]);

        assert!(discard_held_repeat(None, |index| {
            discarded.push(index);
            true
        }));
        assert_eq!(discarded, [6], "a press or an idle update discards nothing");

        assert!(!discard_held_repeat(Some(MenuKey::Select), |_| false));
    }

    #[test]
    fn accepted_player_input_count_changes_only_for_observed_press() {
        assert_eq!(accepted_player_input_count(7, 0), Some(7));
        assert_eq!(accepted_player_input_count(7, 1), Some(8));
        assert_eq!(accepted_player_input_count(u64::MAX, 1), None);
    }

    #[test]
    fn terminal_success_waits_for_pending_player_input_observation() {
        let mut terminal = SchedulerState::initial();
        terminal.terminal = Some(TerminalOutcome::FinishComplete);

        assert!(terminal_waits_for_player_input_observation(terminal, true));
        assert!(!terminal_waits_for_player_input_observation(
            terminal, false
        ));
        assert!(!terminal_waits_for_player_input_observation(
            SchedulerState::initial(),
            true,
        ));
    }

    /// A game that exits right after the restart menu sets `CHECK_ABORT` never
    /// reaches another input callback. Only a script that declares
    /// `expect_quit` and a quit the menu reported settle as a success.
    #[test]
    fn a_quit_is_a_success_only_when_declared_and_reported() {
        const CHILD: &str = "UQM_QUIT_SETTLEMENT_TEST";
        const CASES: [&str; 3] = [
            "declared_and_reported",
            "undeclared",
            "declared_not_reported",
        ];
        let Some(case) = std::env::var_os(CHILD) else {
            for case in CASES {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "automation::coordinator::tests::a_quit_is_a_success_only_when_declared_and_reported", "--nocapture"])
                    .env(CHILD, case)
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{case}\n{}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            return;
        };
        let case = case.to_string_lossy().into_owned();
        let tap = r#"{"action":"tap_menu_key","key":"select","value":1,"hold":1,"settle":1}"#;
        let steps = if case == "undeclared" {
            format!("[{tap},{{\"action\":\"finish\"}}]")
        } else {
            format!("[{tap},{{\"action\":\"expect_quit\"}},{{\"action\":\"finish\"}}]")
        };
        let source = format!(
            r#"{{"version":1,"name":"quit-settlement","budgets":{{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60}},"steps":{steps}}}"#
        );
        let temp = tempfile::tempdir().unwrap();
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source.as_bytes(), "quit.json").unwrap(),
            "quit.json",
        )
        .unwrap();
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::new(
                script,
                temp.path().to_path_buf(),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        if case != "declared_not_reported" {
            _app.observer().unwrap().observe_quit_selected();
        }
        let status = _app.observer().unwrap().finalize(0).unwrap();
        let records: Vec<_> = std::fs::read_to_string(temp.path().join("trace.jsonl"))
            .unwrap()
            .lines()
            .map(|line| TraceRecord::from_jsonl(line).unwrap())
            .collect();
        let labels: Vec<&str> = records
            .iter()
            .filter_map(|record| record.label.as_deref())
            .collect();
        let terminal = records.last().unwrap().terminal_reason.as_deref();
        if case == "declared_and_reported" {
            assert_eq!(status, 0);
            assert_eq!(terminal, Some("success"));
            assert!(labels.contains(&QUIT_VERIFIED_LABEL), "{labels:?}");
        } else {
            assert_ne!(status, 0, "{case}: an unproven exit must fail");
            assert_eq!(terminal, Some("semantic_mismatch"));
            assert!(!labels.contains(&QUIT_VERIFIED_LABEL), "{labels:?}");
            let expected = if case == "undeclared" {
                "quit_unexpected:script_did_not_declare_expect_quit"
            } else {
                "quit_expected:game_exited_without_quit_selection"
            };
            assert!(labels.contains(&expected), "{labels:?}");
        }
    }

    #[test]
    fn autoscan_button_polls_do_not_consume_dispatch_menu_budget() {
        const CHILD: &str = "UQM_AUTOSCAN_ADMISSION_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "automation::coordinator::tests::autoscan_button_polls_do_not_consume_dispatch_menu_budget", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(
                output.status.success(),
                "{}
{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let source = br#"{"version":1,"name":"autoscan-admission","budgets":{"max_input_ticks":2000,"max_presentations":2000,"max_wallclock_seconds":60},"steps":[{"action":"select_planet_menu","phase":"dispatch","max_ticks":200},{"action":"finish"}]}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::new(
                script,
                temp.path().into(),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        let coord = _app.observer().cloned().unwrap();
        // AutoScan has already selected, and its synchronous callback owns
        // three scans of 84 lines. Dispatch cannot accept input yet.
        coord.inner.lock().release_semantic_select = true;
        for _ in 0..252 {
            assert!(!crate::automation::input_admission::with_supplied(
                |setup| coord.process_input_at_boundary(
                    &mut campaign_state::empty_view,
                    true,
                    setup
                )
            ));
        }
        {
            let inner = coord.inner.lock();
            assert!(!inner.release_semantic_select);
            assert_eq!(
                inner.input_seen, 252,
                "polls still count against the run watchdog"
            );
            assert_eq!(inner.sched_state, SchedulerState::initial());
        }
        use crate::automation::ui_observation::PlanetMenuPhase;
        coord.observe_planet_menu(PlanetMenuPhase::Dispatch as usize);
        assert!(!process_supplied(&coord));
        assert_eq!(coord.inner.lock().sched_state.step_index, 1);
        assert!(process_supplied(&coord));
        assert_eq!(_app.observer().unwrap().finalize(0).unwrap(), 0);
    }

    #[test]
    fn moon_navigation_answers_an_interrupting_patrol() {
        const CHILD: &str = "UQM_MOON_PATROL_RESPONSE_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "automation::coordinator::tests::moon_navigation_answers_an_interrupting_patrol", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let source = br#"{"version":1,"name":"moon-patrol","budgets":{"max_input_ticks":2000,"max_presentations":2000,"max_wallclock_seconds":60},"steps":[{"action":"navigate_to_moon","planet":1,"moon":2,"max_ticks":500,"encounter_response":"bye_ally"},{"action":"finish"}]}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::new(
                script,
                temp.path().into(),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        let coord = app.observer().cloned().unwrap();
        // An allied patrol hails mid-route and offers its response list.
        let ui = &coord.ui;
        ui.begin_communication();
        ui.observe_choices(&uqm_engine::observe::ResponseChoices(vec![
            Some("whats_up_ally".into()),
            Some("bye_ally".into()),
        ]));
        ui.observe_communication_responses(2);
        ui.set_communication_responses_ready(true);
        for _ in 0..4 {
            let _ = process_supplied(&coord);
        }
        assert_eq!(
            ui.take_response_request(),
            Some(1),
            "the moon route must answer the patrol with its encounter_response"
        );
        assert_eq!(coord.inner.lock().sched_state.step_index, 0);
        assert!(coord.terminal_class().is_none());
    }

    #[test]
    fn native_capture_then_activity_requires_verified_distinct_commit() {
        const CHILD: &str = "UQM_CAPTURE_ACTIVITY_COMMIT_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "automation::coordinator::tests::native_capture_then_activity_requires_verified_distinct_commit", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let source = br#"{"version":1,"name":"capture-activity","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"capture","label":"before-activity"},{"action":"assert_activity","mask":0,"equals":0},{"action":"capture","label":"after-activity"},{"action":"finish"}]}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let plan =
            super::super::native_checkpoint::NativeCheckpointPlan::derive(source, &script).unwrap();
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::init_with_native_checkpoints(
                script,
                temp.path().into(),
                Some(65536),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        let coord = _app.observer().cloned().unwrap();
        let frame = |count, generation| PresentedFrame {
            count,
            generation,
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 255],
        };
        let records = || {
            std::fs::read_to_string(temp.path().join("trace.jsonl"))
                .unwrap()
                .lines()
                .map(|line| TraceRecord::from_jsonl(line).unwrap())
                .collect::<Vec<_>>()
        };
        assert!(!process_supplied(&coord));
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(1, 1)))));
        assert_eq!(
            coord.inner.lock().sched_state.step_index,
            1,
            "capture must leave activity awaiting its runtime verification"
        );
        assert_eq!(plan.committed(&records()).unwrap().len(), 1);
        assert!(!process_supplied(&coord));
        assert_eq!(coord.inner.lock().sched_state.step_index, 2);
        assert!(!process_supplied(&coord));
        assert!(coord.inner.lock().armed_capture_label.is_none());
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(2, 1)))));
        assert_eq!(plan.committed(&records()).unwrap().len(), 2);
        assert!(!process_supplied(&coord));
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(3, 2)))));
        assert_eq!(plan.committed(&records()).unwrap().len(), 3);
        assert!(process_supplied(&coord));
        assert_eq!(_app.observer().unwrap().finalize(0).unwrap(), 0);
        let trace = records();
        let counts: Vec<_> = trace
            .iter()
            .filter(|record| record.kind == RecordKind::Checkpoint)
            .map(|record| record.presentation.as_ref().unwrap().count)
            .collect();
        assert_eq!(counts, [1, 2, 3]);
        assert_eq!(
            trace
                .iter()
                .filter(|record| record
                    .activity
                    .as_ref()
                    .is_some_and(|evidence| evidence.passed))
                .count(),
            1
        );
    }

    #[test]
    fn native_checkpoint_barrier_queues_readiness_until_prior_commit() {
        const CHILD: &str = "UQM_NATIVE_READY_BARRIER_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "automation::coordinator::tests::native_checkpoint_barrier_queues_readiness_until_prior_commit", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let source = br#"{"version":1,"name":"readiness-barrier","budgets":{"max_input_ticks":300,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"wait_for_main_menu_ready"},{"action":"wait_for_main_menu_ready"},{"action":"finish"}]}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let plan =
            super::super::native_checkpoint::NativeCheckpointPlan::derive(source, &script).unwrap();
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::init_with_native_checkpoints(
                script,
                temp.path().into(),
                Some(65536),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        let coord = _app.observer().cloned().unwrap();
        assert!(!_app.observer().unwrap().process_main_menu_ready());
        assert!(!_app.observer().unwrap().process_main_menu_ready());
        assert_eq!(coord.inner.lock().sched_state.step_index, 1);
        assert!(coord.inner.lock().pending_main_menu_ready);
        for count in 1..=2 {
            assert!(!_app
                .observer()
                .unwrap()
                .process_present(&mut presented(Some(PresentedFrame {
                    count,
                    generation: 0,
                    width: 2,
                    height: 1,
                    rgba: vec![1, 2, 3, 255, 4, 5, 6, 255]
                }))));
            let records: Vec<_> = std::fs::read_to_string(temp.path().join("trace.jsonl"))
                .unwrap()
                .lines()
                .map(|line| TraceRecord::from_jsonl(line).unwrap())
                .collect();
            assert_eq!(plan.committed(&records).unwrap().len() as u64, count);
            assert_eq!(process_supplied(&coord), count == 2);
        }
        assert!(!coord.inner.lock().pending_main_menu_ready);
        assert_eq!(_app.observer().unwrap().finalize(0).unwrap(), 0);
    }
    #[test]
    fn native_trace_keeps_ordinary_presentations_in_memory_until_a_boundary() {
        const CHILD: &str = "UQM_NATIVE_BATCHED_TRACE_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "automation::coordinator::tests::native_trace_keeps_ordinary_presentations_in_memory_until_a_boundary", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let source = br#"{"version":1,"name":"batch-test","budgets":{"max_input_ticks":200,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"wait_input_ticks","count":10},{"action":"capture","label":"end"},{"action":"finish"}]}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::init_with_native_checkpoints(
                script,
                temp.path().into(),
                Some(65536),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        let coord = _app.observer().cloned().unwrap();
        let frame = |count, generation| PresentedFrame {
            count,
            generation,
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 255],
        };
        assert!(!process_supplied(&coord));
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(1, 0)))));
        let first = std::fs::read(temp.path().join("trace.jsonl")).unwrap();
        for count in 2..=8 {
            assert!(!process_supplied(&coord));
            assert!(!_app
                .observer()
                .unwrap()
                .process_present(&mut presented(Some(frame(count, 0)))));
            assert_eq!(
                std::fs::read(temp.path().join("trace.jsonl")).unwrap(),
                first
            );
        }
        while coord.inner.lock().armed_capture_label.is_none() {
            assert!(!process_supplied(&coord));
        }
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(9, 1)))));
        let boundary = std::fs::read(temp.path().join("trace.jsonl")).unwrap();
        assert!(boundary.starts_with(&first));
        let records: Vec<_> = std::str::from_utf8(&boundary)
            .unwrap()
            .lines()
            .map(|line| TraceRecord::from_jsonl(line).unwrap())
            .collect();
        let presentations: Vec<_> = records
            .iter()
            .filter(|record| record.kind == RecordKind::Presentation)
            .map(|record| record.presentation.as_ref().unwrap().count)
            .collect();
        assert_eq!(presentations, (1..=9).collect::<Vec<_>>());
        assert!(process_supplied(&coord));
        assert_eq!(_app.observer().unwrap().finalize(0).unwrap(), 0);
        let finished = std::fs::read(temp.path().join("trace.jsonl")).unwrap();
        assert!(finished.starts_with(&boundary));
        let records: Vec<_> = std::str::from_utf8(&finished)
            .unwrap()
            .lines()
            .map(|line| TraceRecord::from_jsonl(line).unwrap())
            .collect();
        assert_eq!(records.last().unwrap().kind, RecordKind::RunEnd);
        assert!(records
            .windows(2)
            .all(|records| records[1].sequence == records[0].sequence + 1));
    }

    #[test]
    fn native_departure_checkpoint_waits_for_hyperspace_redraw() {
        const CHILD: &str = "UQM_NATIVE_DEPARTURE_FRAME_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "automation::coordinator::tests::native_departure_checkpoint_waits_for_hyperspace_redraw", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let artifacts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmp");
        std::fs::create_dir_all(&artifacts).unwrap();
        let temp = tempfile::tempdir_in(artifacts).unwrap();
        let source = br#"{"version":1,"name":"departure-frame-test","budgets":{"max_input_ticks":200,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"navigate_to_hyperspace","max_ticks":100},{"action":"finish"}]}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::init_with_native_checkpoints(
                script,
                temp.path().into(),
                Some(65536),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        let coord = _app.observer().cloned().unwrap();
        let frame = PresentedFrame {
            count: 1,
            generation: 0,
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 255],
        };
        {
            let mut inner = coord.inner.lock();
            inner.sched_state.step_index = 1;
            inner.departure.native_frame_pending = true;
            assert!(!coord.commit_native_checkpoints(&mut inner, &frame));
            assert_eq!(
                inner.checkpoint_step, 0,
                "initialization UI frame was accepted"
            );
            assert!(!inner.native_publication_pending);
        }
        coord.native_battle_frame_completed(2u16.into());
        assert!(
            coord.inner.lock().departure.native_frame_pending,
            "encounter combat must not release the departure endpoint"
        );
        coord.native_battle_frame_completed((3u16 | (1 << 9)).into());
        let mut inner = coord.inner.lock();
        assert!(!inner.departure.native_frame_pending);
        assert!(!coord.commit_native_checkpoints(&mut inner, &frame));
        assert_eq!(inner.checkpoint_step, 1);
        assert!(inner.native_publication_pending);
    }

    #[test]
    fn native_checkpoint_barrier_holds_next_action_until_committed_presentation() {
        const CHILD: &str = "UQM_NATIVE_CHECKPOINT_BARRIER_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "automation::coordinator::tests::native_checkpoint_barrier_holds_next_action_until_committed_presentation", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let source = br#"{"version":1,"name":"barrier-test","budgets":{"max_input_ticks":200,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"wait_for_main_menu_ready"},{"action":"assert_main_menu_transition","from":"NewGame","to":"LoadGame"},{"action":"assert_main_menu_transition","from":"LoadGame","to":"NewGame"},{"action":"capture","label":"menu"},{"action":"finish"}]}"#;
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "test.json").unwrap(),
            "test.json",
        )
        .unwrap();
        let plan =
            super::super::native_checkpoint::NativeCheckpointPlan::derive(source, &script).unwrap();
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::init_with_native_checkpoints(
                script,
                temp.path().into(),
                Some(65536),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        let coord = _app.observer().cloned().unwrap();
        assert!(!_app.observer().unwrap().process_main_menu_ready());
        for _ in 0..3 {
            assert!(!process_supplied(&coord));
            assert_eq!(coord.inner.lock().sched_state.step_index, 1);
            assert!(coord.inner.lock().armed_capture_label.is_none());
        }
        let frame = |count, generation| PresentedFrame {
            count,
            generation,
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 255, 4, 5, 6, 255],
        };
        assert!(!_app.observer().unwrap().process_menu_transition(0, 1));
        assert!(!_app.observer().unwrap().process_menu_transition(1, 0));
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(1, 0)))));
        let live_trace = std::fs::read_to_string(temp.path().join("trace.jsonl")).unwrap();
        let live_records: Vec<_> = live_trace
            .lines()
            .map(|line| TraceRecord::from_jsonl(line).unwrap())
            .collect();
        assert_eq!(
            live_records.len() as u64,
            _app.observer().unwrap().native_window_semantic_snapshot().0
        );
        assert_eq!(plan.committed(&live_records).unwrap().len(), 1);
        assert!(!process_supplied(&coord));
        assert_eq!(coord.inner.lock().sched_state.step_index, 2);
        assert_eq!(coord.inner.lock().pending_transitions.len(), 1);
        assert!(!process_supplied(&coord));
        assert_eq!(coord.inner.lock().sched_state.step_index, 2);
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(2, 0)))));
        assert!(!process_supplied(&coord));
        assert_eq!(coord.inner.lock().sched_state.step_index, 3);
        assert!(coord.inner.lock().pending_transitions.is_empty());
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(3, 0)))));
        assert!(!process_supplied(&coord));
        assert_eq!(
            coord.inner.lock().armed_capture_label.as_deref(),
            Some("menu")
        );
        assert!(!_app
            .observer()
            .unwrap()
            .process_present(&mut presented(Some(frame(4, 1)))));
        assert!(process_supplied(&coord));
        assert_eq!(coord.terminal_class(), Some(TerminalClass::Success));
        assert_eq!(_app.observer().unwrap().finalize(0).unwrap(), 0);
        let trace = std::fs::read(temp.path().join("trace.jsonl")).unwrap();
        let records: Vec<_> = std::str::from_utf8(&trace)
            .unwrap()
            .lines()
            .map(|line| TraceRecord::from_jsonl(line).unwrap())
            .collect();
        assert_eq!(plan.committed(&records).unwrap().len(), 4);
        let generations: Vec<_> = records
            .iter()
            .filter(|record| record.kind == RecordKind::Checkpoint)
            .map(|record| record.presentation.as_ref().unwrap().count)
            .collect();
        assert_eq!(generations, [1, 2, 3, 4]);
    }

    #[test]
    fn replay_seed_is_applied_at_each_rng_boundary() {
        const CHILD: &str = "UQM_REPLAY_SEED_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            for seed in [0, 42, u32::MAX] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "automation::coordinator::tests::replay_seed_is_applied_at_each_rng_boundary", "--nocapture"])
                    .env(CHILD, seed.to_string())
                    .output().unwrap();
                assert!(
                    output.status.success(),
                    "{}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            return;
        }
        let seed: u32 = std::env::var(CHILD).unwrap().parse().unwrap();
        let applied_seed = seed.max(1);
        let temp = tempfile::tempdir().unwrap();
        let bytes = br#"{"version":2,"name":"seed-test","seed":42,"fixture":"seed-test","budgets":{"max_input_ticks":2,"max_presentations":2,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let mut doc = crate::automation::script::parse_script(bytes, "seed-test.json").unwrap();
        doc.seed = Some(u64::from(seed));
        let script = crate::automation::script::validate_script(doc, "seed-test.json").unwrap();
        for domain in [SeedDomain::NEW_GAME_ID, SeedDomain::CAMPAIGN_BATTLE_ID] {
            let mut unobserved = uqm_engine::observe::Unobserved;
            let io = uqm_engine::observe::Io {
                observer: &mut unobserved,
            };
            let seed = uqm_engine::Game::new().with_context(|cx| {
                io.observer
                    .input_admitted(
                        &uqm_engine::observe::InputView::Seed {
                            domain,
                            fallback: 999,
                        },
                        cx,
                    )
                    .seed
            });
            assert_eq!(seed.unwrap_or(999), 999);
        }
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::new(
                script,
                temp.path().to_path_buf(),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        let mut expected = Vec::new();
        for domain in [
            SeedDomain::SUPER_MELEE_MENU_ID,
            SeedDomain::SUPER_MELEE_BATTLE_ID,
            SeedDomain::NEW_GAME_ID,
            SeedDomain::CAMPAIGN_BATTLE_ID,
        ] {
            assert_eq!(
                _app.observer().unwrap().seed_value(domain, 999),
                applied_seed
            );
            expected.push(SeedApplication {
                domain: SeedDomain::from_ffi(domain).unwrap(),
                seed: applied_seed,
            });
        }
        let mut trace = Vec::new();
        _app.observer()
            .cloned()
            .unwrap()
            .run
            .commit
            .publish_all(&mut trace)
            .unwrap();
        let applications: Vec<_> = std::str::from_utf8(&trace)
            .unwrap()
            .lines()
            .map(|line| TraceRecord::from_jsonl(line).unwrap())
            .filter_map(|record| record.seed_application)
            .collect();
        assert_eq!(applications, expected);
        let record: crate::automation::lifecycle::ResolvedScenarioRecord = serde_json::from_slice(
            &std::fs::read(temp.path().join("resolved-scenario.json")).unwrap(),
        )
        .unwrap();
        record.validate().unwrap();
        assert_eq!(record.scenario.seed, applied_seed);
        assert_eq!(record.scenario.requested_seed, seed);
    }

    /// Automation runs the Rust restart menu, so the new-campaign seed
    /// must be applied there, not only in the retired C `RestartMenu`.
    #[test]
    fn rust_restart_path_applies_and_records_the_new_game_seed() {
        const CHILD: &str = "UQM_RESTART_SEED_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "automation::coordinator::tests::rust_restart_path_applies_and_records_the_new_game_seed",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let bytes = br#"{"version":2,"name":"restart-seed","seed":1437213463,"fixture":"restart-seed","budgets":{"max_input_ticks":2,"max_presentations":2,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = crate::automation::script::parse_script(bytes, "restart-seed.json").unwrap();
        let script = crate::automation::script::validate_script(doc, "restart-seed.json").unwrap();

        // Without automation the clock seeder runs and nothing is recorded.
        assert_eq!(
            crate::mainloop::restart_menu::restart_ops::new_campaign_seed(0, || 77),
            77,
            "inactive automation must keep the clock seed"
        );

        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::new(
                script,
                temp.path().to_path_buf(),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        assert_eq!(
            crate::mainloop::restart_menu::restart_ops::new_campaign_seed(
                _app.observer().unwrap().seed_value(3, 0),
                || panic!("the clock seed must not run while automation supplies a seed"),
            ),
            1437213463,
            "the generator must be seeded from the scenario seed"
        );

        let mut trace = Vec::new();
        _app.observer()
            .cloned()
            .unwrap()
            .run
            .commit
            .publish_all(&mut trace)
            .unwrap();
        let applications: Vec<_> = std::str::from_utf8(&trace)
            .unwrap()
            .lines()
            .map(|line| TraceRecord::from_jsonl(line).unwrap())
            .filter_map(|record| record.seed_application)
            .collect();
        assert_eq!(
            applications,
            [SeedApplication {
                domain: SeedDomain::NewGame,
                seed: 1437213463,
            }]
        );
    }

    #[test]
    fn replay_stops_if_resolved_input_receipt_cannot_be_published() {
        const CHILD: &str = "UQM_REPLAY_RECEIPT_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "automation::coordinator::tests::replay_stops_if_resolved_input_receipt_cannot_be_published", "--nocapture"])
                .env(CHILD, "1").output().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("resolved-scenario.json"), b"existing").unwrap();
        let doc = crate::automation::script::parse_script(
            br#"{"version":1,"name":"receipt","budgets":{"max_input_ticks":2,"max_presentations":2,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#,
            "receipt.json",
        ).unwrap();
        let _app = {
            let game = uqm_engine::Game::new();
            let observer = Some(AutomationObserver::new(
                crate::automation::script::validate_script(doc, "receipt.json").unwrap(),
                temp.path().to_path_buf(),
                game.world.activity_control(),
                uqm_engine::input::InputControls::default(),
                Default::default(),
            ));
            crate::app::Application::new(game, observer)
        };
        assert_eq!(
            _app.observer().cloned().unwrap().terminal_class(),
            Some(TerminalClass::TraceFailure)
        );
        assert_eq!(
            std::fs::read(temp.path().join("resolved-scenario.json")).unwrap(),
            b"existing"
        );
    }

    #[test]
    fn rejected_effects_do_not_advance_scheduler_state() {
        let previous = SchedulerState::initial();
        let mut transitioned = previous;
        transitioned.step_index = 1;
        transitioned.state_version = 1;

        assert_eq!(
            scheduler_state_after_effects(previous, transitioned, false),
            previous
        );
        assert_eq!(
            scheduler_state_after_effects(previous, transitioned, true),
            transitioned
        );
    }

    #[test]
    fn application_without_automation_has_no_observer() {
        assert!(crate::app::Application::new(uqm_engine::Game::new(), None)
            .observer()
            .is_none());
    }

    #[test]
    fn activity_evidence_uses_the_complete_activity_word() {
        let assertion = ActivityAssertion {
            mask: 0x02ff,
            equals: 0x0200,
        };
        let passed = activity_evidence(&assertion, 0x1200);
        assert!(passed.passed);
        assert_eq!(passed.word, 0x1200);

        let failed = activity_evidence(&assertion, 0x0000);
        assert!(!failed.passed);
        assert_eq!(failed.mask, 0x02ff);
        assert_eq!(failed.equals, 0x0200);
    }

    #[test]
    fn capture_trace_is_bound_to_the_active_run_and_callback_counts() {
        let generation = CaptureGeneration(3);
        let mut record =
            crate::automation::capture::capture_trace_record(11, 25, generation, "capture");
        record.run = 1;
        record.input_seen = 7;
        record.present_seen = 9;

        assert_eq!(record.run, 1);
        assert_eq!(record.sequence, 11);
        assert_eq!(record.input_seen, 7);
        assert_eq!(record.present_seen, 9);
    }

    #[test]
    fn map_finish_complete_to_success() {
        assert_eq!(
            map_scheduler_terminal(Some(TerminalOutcome::FinishComplete)),
            TerminalClass::Success
        );
    }

    #[test]
    fn map_semantic_mismatch() {
        assert_eq!(
            map_scheduler_terminal(Some(TerminalOutcome::SemanticMismatch)),
            TerminalClass::SemanticMismatch
        );
    }

    #[test]
    fn map_capture_mismatch() {
        assert_eq!(
            map_scheduler_terminal(Some(TerminalOutcome::CaptureMismatch)),
            TerminalClass::CaptureMismatch
        );
    }

    #[test]
    fn map_none_to_cooperative_stop() {
        assert_eq!(map_scheduler_terminal(None), TerminalClass::CooperativeStop);
    }

    #[test]
    fn active_status_requires_a_terminal_outcome() {
        assert!(active_automation_status(None, 0).is_err());
    }

    #[test]
    fn active_status_preserves_game_failure_after_success() {
        assert_eq!(
            active_automation_status(Some(TerminalClass::Success), 7),
            Ok(7)
        );
    }

    #[test]
    fn active_status_maps_automation_failure_nonzero() {
        assert_eq!(
            active_automation_status(Some(TerminalClass::SemanticMismatch), 0),
            Ok(1)
        );
    }

    fn settled(
        generation: u64,
        terminal: u32,
    ) -> uqm_engine::observe_port::planet_side::PlanetSideObservation {
        uqm_engine::observe_port::planet_side::PlanetSideObservation {
            generation,
            active: false,
            terminal,
            ..Default::default()
        }
    }

    #[test]
    fn planet_side_wait_accepts_only_the_trip_it_is_bound_to() {
        let outcome = crate::automation::script::PlanetSideOutcomeName::Returned;
        let code = outcome.terminal_code();
        assert!(planet_side_wait_satisfied(
            Some(2),
            &settled(2, code),
            outcome
        ));
    }

    #[test]
    fn exhausted_planet_side_wait_names_the_state_it_last_observed() {
        let outcome = crate::automation::script::PlanetSideOutcomeName::Returned;
        let mut observation = settled(
            1,
            uqm_engine::observe_port::planet_side::terminal::DESTROYED,
        );
        observation.active = true;
        observation.phase = 8;
        observation.current_crew = 0;
        assert_eq!(
            planet_side_wait_mismatch_label(Some(1), &observation, outcome),
            "planet_side_wait_unsatisfied:awaited=Some(1):expected_terminal=1:\
             generation=1:active=true:terminal=2:phase=Complete:crew=0"
        );
    }

    #[test]
    fn planet_side_wait_rejects_a_trip_that_is_still_running() {
        let outcome = crate::automation::script::PlanetSideOutcomeName::Returned;
        let mut observation = settled(2, outcome.terminal_code());
        observation.active = true;
        assert!(!planet_side_wait_satisfied(Some(2), &observation, outcome));
    }

    #[test]
    fn planet_side_wait_rejects_an_earlier_settled_trip() {
        // The terminal code stays resident after a trip settles, so a wait must
        // not be satisfied by the previous trip's result.
        let outcome = crate::automation::script::PlanetSideOutcomeName::Returned;
        let code = outcome.terminal_code();
        assert!(!planet_side_wait_satisfied(
            Some(3),
            &settled(2, code),
            outcome
        ));
    }

    #[test]
    fn planet_side_wait_requires_a_started_trip() {
        let outcome = crate::automation::script::PlanetSideOutcomeName::Returned;
        let code = outcome.terminal_code();
        assert!(!planet_side_wait_satisfied(
            None,
            &settled(1, code),
            outcome
        ));
    }

    #[test]
    fn planet_side_wait_rejects_a_different_outcome() {
        use crate::automation::script::PlanetSideOutcomeName;
        let destroyed = PlanetSideOutcomeName::Destroyed.terminal_code();
        assert!(!planet_side_wait_satisfied(
            Some(1),
            &settled(1, destroyed),
            PlanetSideOutcomeName::Returned
        ));
        assert!(planet_side_wait_satisfied(
            Some(1),
            &settled(1, destroyed),
            PlanetSideOutcomeName::Destroyed
        ));
    }

    #[test]
    fn planet_side_wait_is_consumed_once() {
        let outcome = crate::automation::script::PlanetSideOutcomeName::Returned;
        let code = outcome.terminal_code();
        let mut awaited = Some(1);
        assert!(planet_side_wait_satisfied(
            awaited,
            &settled(1, code),
            outcome
        ));
        awaited = None; // the coordinator clears the latch on acceptance
        assert!(!planet_side_wait_satisfied(
            awaited,
            &settled(1, code),
            outcome
        ));
    }

    #[test]
    fn orbit_exit_cancels_then_presses_up_then_select_with_releases_between() {
        // `DoMenuChooser` only sees a new press when the pulsed key was
        // released on an intervening callback, so the sequence must be
        // press-Cancel, release, press-Up, release, press-Select, release.
        // Cancel comes first because the ship can be inside the scan menu
        // (for example right after a lander returns), where Up and Select
        // would scan instead of leaving orbit.
        assert_eq!(orbit_exit_menu_keys(0), (true, false, false));
        assert_eq!(orbit_exit_menu_keys(1), (false, false, false));
        assert_eq!(orbit_exit_menu_keys(2), (false, true, false));
        assert_eq!(orbit_exit_menu_keys(3), (false, false, false));
        assert_eq!(orbit_exit_menu_keys(4), (false, false, true));
        assert_eq!(orbit_exit_menu_keys(5), (false, false, false));
    }

    #[test]
    fn orbit_exit_never_presses_two_keys_on_one_callback() {
        for phase in 0..64 {
            let (cancel, up, select) = orbit_exit_menu_keys(phase);
            assert!(
                u8::from(cancel) + u8::from(up) + u8::from(select) <= 1,
                "phase {phase} pressed more than one key together"
            );
        }
    }

    #[test]
    fn orbit_exit_never_selects_before_cancel_and_up_have_been_pressed() {
        let first_press = |wanted: fn((bool, bool, bool)) -> bool| {
            (0..ORBIT_EXIT_PERIOD)
                .find(|phase| wanted(orbit_exit_menu_keys(*phase)))
                .expect("every key is pressed once per period")
        };
        let cancel = first_press(|keys| keys.0);
        let up = first_press(|keys| keys.1);
        let select = first_press(|keys| keys.2);
        assert!(cancel < up && up < select);
    }

    #[test]
    fn orbit_exit_sequence_repeats_so_a_missed_press_is_retried() {
        for phase in 0..64 {
            assert_eq!(
                orbit_exit_menu_keys(phase),
                orbit_exit_menu_keys(phase + ORBIT_EXIT_PERIOD),
                "phase {phase} did not repeat after one period"
            );
        }
    }

    #[test]
    fn orbit_exit_phase_restarts_at_the_cancel_press_after_a_reset() {
        let phase = AtomicU64::new(17);
        assert_eq!(next_orbit_exit_keys(&phase, false), (false, false, false));
        assert_eq!(phase.load(Ordering::Acquire), 0);
        assert_eq!(next_orbit_exit_keys(&phase, true), (true, false, false));
        assert_eq!(phase.load(Ordering::Acquire), 1);
        assert_eq!(next_orbit_exit_keys(&phase, true), (false, false, false));
    }

    #[test]
    fn every_watchdog_outcome_maps_to_its_terminal_class() {
        use super::watchdog_terminal_class;
        assert_eq!(watchdog_terminal_class(WatchdogOutcome::Admit), None);
        assert_eq!(
            watchdog_terminal_class(WatchdogOutcome::InputCounterOverflow),
            Some(TerminalClass::CounterOverflow)
        );
        assert_eq!(
            watchdog_terminal_class(WatchdogOutcome::PresentationCounterOverflow),
            Some(TerminalClass::CounterOverflow)
        );
        assert_eq!(
            watchdog_terminal_class(WatchdogOutcome::InputTimeout),
            Some(TerminalClass::InputTimeout)
        );
        assert_eq!(
            watchdog_terminal_class(WatchdogOutcome::PresentationTimeout),
            Some(TerminalClass::PresentationTimeout)
        );
        assert_eq!(
            watchdog_terminal_class(WatchdogOutcome::WallTimeout),
            Some(TerminalClass::WallTimeout)
        );
        assert_eq!(
            watchdog_terminal_class(WatchdogOutcome::ClockRegression),
            Some(TerminalClass::ClockRegression)
        );
    }
}
