//! One native observation poll. Kept apart from the supervision loop so the
//! step order and the error texts can be reviewed against the original
//! `observe` without the surrounding session plumbing in the way.

use super::{
    bind_provisional_window, native_identity, write_bytes_atomic_noclobber, BoundedNativeObserver,
    HeldPresentation, NativeObservationSession,
};
use crate::automation::{
    NativeScreenshotStage, NativeWindowBinding, NativeWindowChildState, NativeWindowObservation,
    NativeWindowObserverError, ObservedNativeWindow, ProcessIdentity,
};
use std::io;
use std::time::Instant;

impl NativeObservationSession {
    pub(super) fn observe(
        &mut self,
        identity: &ProcessIdentity,
        observer: &mut BoundedNativeObserver,
    ) -> io::Result<()> {
        // The game blocks on the acknowledgement from the moment it published,
        // which is no later than this poll.
        let barrier_started = Instant::now();
        let Some(state) = self.read_first_publication(identity)? else {
            return Ok(());
        };
        let checkpoints = self.pending_checkpoints(&state)?;
        if self.first_visible_presentation.is_some()
            && checkpoints.is_empty()
            && self.linked_stage(&state)?.is_none()
        {
            return self.acknowledge_publication(&state);
        }
        let Some(observed) = self.observe_window(identity, observer, &state)? else {
            return Ok(());
        };
        self.write_os_observation_diagnostic(&state, &observed, observer.sequence)?;
        super::native_window::verify_claimed_window(&state, &observed).map_err(io::Error::other)?;
        if !self.window_is_bound(&observed, &state)? {
            return self.hold_unbound_publication(&state);
        }
        super::native_window::verify_client_crop(&state, &observed).map_err(io::Error::other)?;
        self.record_visible_and_capture(&mut VisibleCapture {
            identity,
            observer,
            observed: &observed,
            barrier_started,
            state: &state,
            checkpoints,
        })?;
        self.verify_state_unchanged(identity, &state)
    }

    /// Read the first publication for this poll. `None` means there is no
    /// new publication, so `observe` returns `Ok(())`.
    fn read_first_publication(
        &self,
        identity: &ProcessIdentity,
    ) -> io::Result<Option<NativeWindowChildState>> {
        if let Err(error) = &self.backing_verification {
            return Err(io::Error::other(error.clone()));
        }
        let Some(state) = self
            .state_reader
            .read_if_present(&self.nonce, identity.pid, self.requested_bounds)
            .map_err(io::Error::other)?
        else {
            return Ok(None);
        };
        if state.committed_presentation == self.last_presentation {
            return Ok(None);
        }
        if state.committed_presentation <= self.last_presentation {
            return Err(io::Error::other(format!(
                "native presentation regressed from {} to {}",
                self.last_presentation, state.committed_presentation
            )));
        }
        Ok(Some(state))
    }

    /// Observe the window for this poll. `None` means the window was not
    /// found before the first visible presentation, so `observe` returns
    /// `Ok(())`.
    fn observe_window(
        &mut self,
        identity: &ProcessIdentity,
        observer: &mut BoundedNativeObserver,
        state: &NativeWindowChildState,
    ) -> io::Result<Option<ObservedNativeWindow>> {
        let expected_id = super::native_window::expected_window_id(
            self.proof.bound_window_id().or(self.provisional_window_id),
            state,
        )
        .map_err(io::Error::other)?;
        match observer.observe(identity.pid, expected_id) {
            Ok(observed) => Ok(Some(observed)),
            Err(NativeWindowObserverError::NotFound { .. })
                if self.first_visible_presentation.is_none() =>
            {
                Ok(None)
            }
            Err(error) => Err(io::Error::other(error)),
        }
    }

    /// Check visibility and bind the provisional window. `false` means the
    /// publication is held unbound.
    fn window_is_bound(
        &mut self,
        observed: &ObservedNativeWindow,
        state: &NativeWindowChildState,
    ) -> io::Result<bool> {
        if !observed.visible || observed.minimized {
            if self.first_visible_presentation.is_some() {
                return Err(io::Error::other(
                    "native window lost visibility after the first visible presentation",
                ));
            }
            return Ok(false);
        }
        if self.first_visible_presentation.is_none()
            && !bind_provisional_window(
                &mut self.provisional_window_id,
                observed,
                state.client_bounds,
            )
            .map_err(io::Error::other)?
        {
            return Ok(false);
        }
        Ok(true)
    }

    /// Read the state again and confirm the captures did not change it.
    fn verify_state_unchanged(
        &mut self,
        identity: &ProcessIdentity,
        state: &NativeWindowChildState,
    ) -> io::Result<()> {
        let after = self
            .state_reader
            .read(&self.nonce, identity.pid, self.requested_bounds)
            .map_err(io::Error::other)?;
        if after != *state {
            return Err(io::Error::other(
                "native publication changed during capture",
            ));
        }
        self.acknowledge_publication(state)
    }

    /// Record the visible observation and capture the linked stage and
    /// checkpoints, then leave `first_visible_presentation` set.
    fn record_visible_and_capture(&mut self, capture: &mut VisibleCapture<'_>) -> io::Result<()> {
        let binding = NativeWindowBinding {
            process: native_identity(capture.identity, &self.nonce),
            window_id: capture.observed.window_id,
            client_bounds: capture.state.client_bounds,
            os_bounds: capture.observed.os_bounds,
        };
        self.check_and_record_semantic_counters(capture.state)?;
        self.record_visible_observation(capture.state, capture.observed, &binding)?;
        self.first_visible_presentation
            .get_or_insert(capture.state.committed_presentation);
        self.capture_linked_stage_and_checkpoints(&CaptureLinkedInputs {
            observer: &mut *capture.observer,
            observed: capture.observed,
            binding,
            barrier_started: capture.barrier_started,
            state: capture.state,
            checkpoints: &capture.checkpoints,
        })
    }

    fn write_os_observation_diagnostic(
        &self,
        state: &NativeWindowChildState,
        observed: &ObservedNativeWindow,
        sequence: u64,
    ) -> io::Result<()> {
        let diagnostic = serde_json::to_vec_pretty(&serde_json::json!({
            "schema": "uqm-native-observation-diagnostic-v1",
            "state": state,
            "observed": observed,
            "client_contained": observed.os_bounds.contains(state.client_bounds),
        }))
        .map_err(io::Error::other)?;
        write_bytes_atomic_noclobber(
            &self.evidence_root.join(format!(
                "os-observation-{}-{}.json",
                state.committed_presentation, sequence
            )),
            &diagnostic,
        )
        .map_err(io::Error::other)
    }

    fn check_and_record_semantic_counters(
        &mut self,
        state: &NativeWindowChildState,
    ) -> io::Result<()> {
        if state.semantic.accepted_player_inputs < self.recorded_input_events
            || state.semantic.verified_battle_frames < self.recorded_battle_frames
        {
            return Err(io::Error::other(
                "native semantic snapshot counters regressed",
            ));
        }
        self.recorded_input_events = state.semantic.accepted_player_inputs;
        self.recorded_battle_frames = state.semantic.verified_battle_frames;
        Ok(())
    }

    fn record_visible_observation(
        &mut self,
        state: &NativeWindowChildState,
        observed: &ObservedNativeWindow,
        binding: &NativeWindowBinding,
    ) -> io::Result<()> {
        self.proof
            .observe_visible(NativeWindowObservation {
                binding: binding.clone(),
                committed_presentation: state.committed_presentation,
                visible: observed.visible,
                minimized: observed.minimized,
                semantic: state.semantic,
            })
            .map_err(|error| {
                io::Error::other(format!("record native-window observation: {error:?}"))
            })
    }

    fn capture_linked_stage_and_checkpoints(
        &mut self,
        inputs: &CaptureLinkedInputs<'_>,
    ) -> io::Result<()> {
        let CaptureLinkedInputs {
            observer,
            observed,
            binding,
            barrier_started,
            state,
            checkpoints,
        } = inputs;
        let held = || HeldPresentation {
            barrier_started: *barrier_started,
            committed_presentation: state.committed_presentation,
            semantic: state.semantic,
        };
        if let Some(stage) = self.linked_stage(state)? {
            self.capture_stage(observer, observed, binding.clone(), held(), stage)?;
        }
        self.capture_checkpoints(&mut CheckpointCapture {
            observer,
            observed,
            binding,
            held: HeldPresentation {
                barrier_started: *barrier_started,
                committed_presentation: state.committed_presentation,
                semantic: state.semantic,
            },
            checkpoints,
        })
    }

    fn capture_checkpoints(&mut self, capture: &mut CheckpointCapture<'_>) -> io::Result<()> {
        for action_index in capture.checkpoints.iter().copied() {
            self.capture_stage(
                capture.observer,
                capture.observed,
                capture.binding.clone(),
                capture.held.clone(),
                NativeScreenshotStage::Checkpoint { action_index },
            )?;
            self.checkpoint_count += 1;
        }
        Ok(())
    }
}

/// The values `record_visible_and_capture` needs for one visible poll.
/// Bundled so the helper takes one argument instead of one per value.
struct VisibleCapture<'a> {
    identity: &'a ProcessIdentity,
    observer: &'a mut BoundedNativeObserver,
    observed: &'a ObservedNativeWindow,
    barrier_started: Instant,
    state: &'a NativeWindowChildState,
    checkpoints: Vec<usize>,
}

/// The values `capture_checkpoints` needs. Bundled so the helper takes one
/// argument instead of one per value.
struct CheckpointCapture<'a> {
    observer: &'a mut BoundedNativeObserver,
    observed: &'a ObservedNativeWindow,
    binding: &'a NativeWindowBinding,
    held: HeldPresentation,
    checkpoints: &'a [usize],
}

/// Values the linked-stage and checkpoint capture needs. Bundled so the
/// capture helper takes one argument instead of one per value.
struct CaptureLinkedInputs<'a> {
    observer: &'a mut BoundedNativeObserver,
    observed: &'a ObservedNativeWindow,
    binding: NativeWindowBinding,
    barrier_started: Instant,
    state: &'a NativeWindowChildState,
    checkpoints: &'a [usize],
}
