//! Presented frames: scheduling, captures and the native trace.

use super::*;

impl AutomationObserver {
    pub(super) fn write_native_trace(&self, publish: bool) -> std::io::Result<()> {
        let Some(journal) = &self.native_trace else {
            return Ok(());
        };
        let mut journal = journal.lock();
        if publish {
            journal.publish(&self.run.commit)
        } else {
            journal.stage(&self.run.commit)
        }
    }

    #[cfg(feature = "debug-process")]
    pub(in crate::automation) fn native_trace_prefix(
        &self,
    ) -> Option<crate::automation::native_window::NativeTracePrefix> {
        self.native_trace
            .as_ref()
            .map(|journal| journal.lock().prefix())
    }

    pub(super) fn native_publication_boundary(&self, presentation: u64, stopping: bool) -> bool {
        let mut inner = self.inner.lock();
        let checkpoint = std::mem::take(&mut inner.native_publication_pending);
        let boundary = presentation == 1 || checkpoint || stopping;
        #[cfg(feature = "debug-process")]
        if self
            .native_checkpoint_plan
            .as_ref()
            .is_some_and(|plan| plan.linked_floors)
        {
            if let Some(config) = crate::automation::native_window::active_native_window_config() {
                let policy = config.acceptance_policy;
                let post_visible = presentation - 1;
                let stable = post_visible == policy.stable_presentation_floor;
                let playable = !inner.native_playable_published
                    && post_visible >= policy.playable_presentation_floor
                    && inner.accepted_player_inputs > 0
                    && inner.verified_battle_frames >= policy.battle_frame_floor;
                inner.native_playable_published |= playable;
                return boundary || stable || playable;
            }
        }
        boundary
    }

    /// Process a committed present callback. Returns true if the game loop
    /// should stop.
    pub fn process_present(&self, presented: &mut Presented) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return true;
        };
        if self.in_transaction() {
            return true;
        }
        let committed_presentation = presented.frame.as_ref().map(|frame| frame.count);
        let stop = self.process_present_inner(presented.frame.take());
        let boundary = committed_presentation
            .is_some_and(|presentation| self.native_publication_boundary(presentation, stop));
        if let Err(error) = self.write_native_trace(boundary || stop) {
            self.external_trace_failure(format!("native trace prefix publication failed: {error}"));
            return true;
        }
        #[cfg(feature = "debug-process")]
        if let Some(committed_presentation) = committed_presentation {
            if let Err(error) = crate::automation::native_window::record_native_window_presentation(
                self,
                &presented.renderer,
                committed_presentation,
                boundary,
            ) {
                self.external_trace_failure(format!(
                    "native-window state publication failed: {error}"
                ));
                return true;
            }
        }
        stop
    }

    pub(super) fn process_present_inner(&self, frame: Option<PresentedFrame>) -> bool {
        let mut inner = self.inner.lock();

        if self.terminal_class().is_some() {
            return true;
        }
        if self.reject_unobserved_player_input(&mut inner) {
            return true;
        }

        if self.admit_boundary(&mut inner, CallbackKind::Present) {
            return true;
        }

        let Some(frame) = frame else {
            self.capture_failure("presented-frame evidence is unavailable");
            return true;
        };
        if let Err(error) = frame.validate() {
            self.capture_failure(error);
            return true;
        }

        if self.native_checkpoint_pending(&inner) {
            if self.write_presentation_trace(&inner, &frame) {
                return true;
            }
            return self.commit_native_checkpoints(&mut inner, &frame);
        }
        let config = SchedulerConfig {
            actions: &self.actions,
            transitions: &self.transitions,
        };
        let transition = scheduler_reduce(
            &inner.sched_state,
            &config,
            SchedulerEvent::CommittedPresent {
                generation: CaptureGeneration(frame.generation),
            },
        );
        let previous_state = inner.sched_state;
        inner.sched_state = transition.new_state;

        if self.write_presentation_trace(&inner, &frame) {
            inner.sched_state = previous_state;
            return true;
        }
        if !self.apply_effects(&mut inner, &transition.effects, Some(&frame)) {
            inner.sched_state =
                scheduler_state_after_effects(previous_state, transition.new_state, false);
            return true;
        }
        self.enter_current_action(&mut inner, previous_state);
        if self.commit_native_checkpoints(&mut inner, &frame) {
            return true;
        }

        if inner.sched_state.is_terminal() {
            if terminal_waits_for_player_input_observation(
                inner.sched_state,
                inner.pending_player_input.is_some(),
            ) {
                return false;
            }
            let class = map_scheduler_terminal(inner.sched_state.terminal);
            self.set_terminal(class);
            return true;
        }

        false
    }

    pub(super) fn capture_presented_frame(
        &self,
        inner: &mut CoordInner,
        label: &str,
        generation: CaptureGeneration,
        frame: &PresentedFrame,
    ) {
        if frame.generation != generation.0 {
            return self.capture_failure("presented-frame generation mismatch");
        }
        let png_data = match frame.encode_png() {
            Ok(png) => png,
            Err(error) => return self.capture_failure(error),
        };
        let capture_dir = self.output_root.join("captures");
        if let Err(error) =
            crate::automation::artifact::write_durable(&capture_dir, label, "png", &png_data)
        {
            return self.capture_failure(format!("durable PNG publication failed: {error}"));
        }

        if let Err(error) = ship_spin_capture::await_os_capture(label) {
            return self.capture_failure(error);
        }
        self.write_event(
            inner,
            Event::Capture {
                label,
                frame: crate::automation::capture::presentation_evidence(frame),
            },
        );
    }

    pub(super) fn capture_failure(&self, error: impl std::fmt::Display) {
        eprintln!("[automation] capture failed: {error}");
        self.set_terminal(TerminalClass::TraceFailure);
    }
}
