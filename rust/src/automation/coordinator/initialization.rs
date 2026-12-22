//! Initial scheduler state for an app-owned automation observer.

use super::*;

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

impl AutomationObserver {
    pub(super) fn init_with_native_checkpoints(
        script: ValidatedScript,
        output_root: PathBuf,
        native_limit: Option<u64>,
        activity: uqm_engine::world::activity::ActivityControl,
        input: uqm_engine::input::InputControls,
        configuration: uqm_engine::configuration::Configuration,
    ) -> Arc<Self> {
        let native_trace = native_limit
            .map(|limit| {
                super::native_trace::NativeTraceJournal::create(&output_root, limit).map(Mutex::new)
            })
            .transpose();
        let checkpoint_plan = Self::derive_checkpoint_plan(native_limit.is_some(), &script);
        let native_checkpoint_plan = checkpoint_plan
            .as_ref()
            .ok()
            .and_then(|plan| plan.as_ref())
            .cloned();
        let resolved_failed = Self::write_resolved_scenario(&output_root, &script);

        let budgets = script.budgets();
        let start_scene = script.start_scene();
        let actions = script.steps().to_vec();
        let transitions = script.transitions().to_vec();

        let watchdog_limits = Self::watchdog_limits(&budgets);
        let now = Self::clock_start();

        let parity = Self::create_parity(&output_root);
        let parity_failed = Self::trace_initialization_failed(&parity, "parity");
        let native_trace_failed = Self::trace_initialization_failed(&native_trace, "native");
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
            native_checkpoint_plan,
            native_trace: native_trace.ok().flatten(),
            parity: parity.ok().flatten(),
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

        coord.record_start(
            resolved_failed || checkpoint_plan.is_err() || native_trace_failed || parity_failed,
        );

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

    /// Write the resolved scenario and print its failure. Returns whether
    /// writing the scenario failed.
    fn write_resolved_scenario(output_root: &PathBuf, script: &ValidatedScript) -> bool {
        // Missing input identity must stop automation before any step executes.
        let resolved_result =
            crate::automation::lifecycle::write_resolved_scenario(output_root, &script.resolved())
                .map_err(|error| error.to_string());
        if let Err(error) = &resolved_result {
            eprintln!("automation: cannot record the resolved scenario: {error}");
        }
        resolved_result.is_err()
    }

    /// Derive the native checkpoint plan when a native limit applies.
    fn derive_checkpoint_plan(
        enabled: bool,
        script: &ValidatedScript,
    ) -> Result<Option<super::native_checkpoint::NativeCheckpointPlan>, String> {
        enabled
            .then(|| super::native_checkpoint::NativeCheckpointPlan::derive(&[], script))
            .transpose()
    }
}
