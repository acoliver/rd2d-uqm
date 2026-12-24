//! Initial scheduler state for an app-owned automation observer.

use super::super::{native_checkpoint::NativeCheckpointPlan, native_trace::NativeTraceJournal};
use super::*;
use std::path::Path;

impl CoordInner {
    pub(super) fn new(
        now: Instant,
        pending_start_scene: PendingStartScene,
        first: Option<&Action>,
    ) -> Self {
        Self {
            sched_state: SchedulerState::initial(),
            checkpoint_step: 0,
            native_publication_pending: false,
            #[cfg(feature = "debug-process")]
            native_playable_published: false,
            ready: false,
            last_progress: now,
            input_seen: 0,
            present_seen: 0,
            last_observed: now,
            accepted_player_inputs: 0,
            pending_player_input: None,
            held_repeat_key: None,
            verified_battle_frames: 0,
            native_battle_previous_ms: [None; 3],
            flight_position: FlightPositionTracker::default(),
            pkunk_rebirth: Default::default(),
            samatra: Default::default(),
            current: current_action::CurrentAction::new(first),
            patrol_response_pending: false,
            pending_transitions: Vec::new(),
            quit_selected: false,
            pending_main_menu_ready: false,
            armed_capture_label: None,
            pending_start_scene,
            consumed_communication_completions: 0,
            consumed_dispatch_generation: 0,
            observed_planet_side_phase: None,
            awaited_planet_side_generation: None,
            consumed_response_generation: 0,
            consumed_replay_generation: 0,
            consumed_planet_menu_generation: 0,
            consumed_ship_picker_generation: 0,
            release_semantic_select: false,

            parity_fixture: None,
            save_capture: crate::automation::save_capture::Request::from_environment(),
            orbit: Default::default(),
            departure: Default::default(),
        }
    }
}

/// The opt-in loop-timing trace flags, read once at observer startup.
struct LoopTimingTrace {
    enabled: bool,
    present_source: bool,
}

impl LoopTimingTrace {
    fn from_environment() -> Self {
        Self {
            enabled: std::env::var("UQM_LOOP_TIMING").as_deref() == Ok("1"),
            present_source: std::env::var("UQM_PRESENT_SOURCE").as_deref() == Ok("1"),
        }
    }

    /// Sample the host clock only when the opt-in is set, so platform-less
    /// observers never touch it.
    fn origin(&self) -> Option<Duration> {
        self.enabled.then(uqm_engine::host::elapsed)
    }

    /// Arm the engine probe with the sample taken at startup.
    fn start_trace(&self, origin: Option<Duration>) {
        if let Some(origin) = origin {
            uqm_engine::threading::loop_timing::start_trace(origin, self.present_source);
        }
    }
}

/// The journals and plans opened before the first record is written.
struct StartupRecords {
    native_trace: std::io::Result<Option<Mutex<NativeTraceJournal>>>,
    checkpoint_plan: Option<NativeCheckpointPlan>,
    parity: Option<Mutex<super::super::parity::Journal>>,
    failed: bool,
}

impl StartupRecords {
    fn open(output_root: &Path, native_limit: Option<u64>, script: &ValidatedScript) -> Self {
        let native_trace = native_limit
            .map(|limit| NativeTraceJournal::create(output_root, limit).map(Mutex::new))
            .transpose();
        let checkpoint_plan = native_limit
            .is_some()
            .then(|| NativeCheckpointPlan::derive(&[], script))
            .transpose();
        // Missing input identity must stop automation before any step executes.
        let resolved =
            crate::automation::lifecycle::write_resolved_scenario(output_root, &script.resolved());
        if let Err(error) = &resolved {
            eprintln!("automation: cannot record the resolved scenario: {error}");
        }
        Self {
            native_trace,
            failed: resolved.is_err() || checkpoint_plan.is_err(),
            checkpoint_plan: checkpoint_plan.ok().flatten(),
            parity: None,
        }
    }

    /// Open the parity journal, then report either journal that failed.
    fn open_parity(&mut self, output_root: &Path) {
        let parity = AutomationObserver::create_parity(output_root);
        self.failed |= AutomationObserver::trace_initialization_failed(&parity, "parity");
        self.failed |=
            AutomationObserver::trace_initialization_failed(&self.native_trace, "native");
        self.parity = parity.ok().flatten();
    }
}

impl AutomationObserver {
    pub(super) fn init_with_native_checkpoints(
        script: ValidatedScript,
        output_root: PathBuf,
        native_limit: Option<u64>,
        activity: uqm_engine::world::activity::ActivityControl,
        input: uqm_engine::input::InputControls,
        configuration: uqm_engine::configuration::Configuration,
    ) -> Arc<Self> {
        let mut records = StartupRecords::open(&output_root, native_limit, &script);

        let budgets = script.budgets();
        let start_scene = script.start_scene();
        let actions = script.steps().to_vec();
        let transitions = script.transitions().to_vec();

        let watchdog_limits = Self::watchdog_limits(&budgets);
        let now = Self::clock_start();

        records.open_parity(&output_root);
        let battle_trace_enabled = std::env::var("UQM_MELEE_BATTLE_TRACE").as_deref() == Ok("1");
        let inner = CoordInner::new(now, PendingStartScene::new(start_scene), actions.first());
        let coord = AutomationObserver {
            ui: Default::default(),
            scene: Default::default(),
            ending: Default::default(),
            restore_observation: Mutex::new(None),
            spin_capture: Default::default(),
            #[cfg(test)]
            restore_test_time: Mutex::new(None),
            planet_side: Default::default(),
            planet_side_fixtures: Default::default(),
            planet_side_sequence: Default::default(),
            planet_side_report: Default::default(),
            #[cfg(feature = "debug-process")]
            pending_native_presentation: Default::default(),
            activity,
            input,
            _configuration: configuration,
            seed: script.seed(),
            actions,
            native_checkpoint_plan: records.checkpoint_plan,
            native_trace: records.native_trace.ok().flatten(),
            parity: records.parity,
            transitions,
            watchdog_limits,
            started_at: now,
            output_root,
            run: Run::default(),
            orbit_exit_phase: AtomicU64::new(0),
            battle: Default::default(),
            battle_trace_enabled,
            inner: Mutex::new(inner),
        };

        coord.record_start(records.failed);

        Arc::new(coord)
    }

    /// Read the trace flags, bracket the two uptime samples with the
    /// startup clock, and arm the trace. Returns the shared startup instant.
    fn clock_start() -> Instant {
        let trace = LoopTimingTrace::from_environment();
        #[cfg(target_os = "macos")]
        let host_before = (std::env::var("UQM_WINDOW_STREAM_CLOCK").as_deref() == Ok("1")
            && !uqm_engine::host::is_replay())
        .then(uqm_platform::macos::uptime_raw_ns)
        .flatten();
        let now = Instant::now();
        let trace_origin = trace.origin();
        #[cfg(target_os = "macos")]
        if let Some(before) = host_before {
            if let Some(after) = uqm_platform::macos::uptime_raw_ns() {
                eprintln!("UQM_WINDOW_STREAM_CLOCK: before_ns={before} after_ns={after}");
            }
        }
        trace.start_trace(trace_origin);
        now
    }
}
