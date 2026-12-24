use super::*;

/// The committed presentation the game is held on, and when that hold began.
#[derive(Clone, Copy)]
pub(super) struct HeldPresentation {
    pub(super) barrier_started: Instant,
    pub(super) committed_presentation: u64,
    pub(super) semantic: crate::automation::NativeWindowSemanticSnapshot,
}

pub(super) fn bind_provisional_window(
    provisional_window_id: &mut Option<u64>,
    observed: &ObservedNativeWindow,
    client_bounds: NativeWindowBounds,
) -> Result<bool, String> {
    match *provisional_window_id {
        Some(window_id) if window_id != observed.window_id => {
            return Err("native window identity changed before its geometry converged".to_string());
        }
        Some(_) => {}
        None => *provisional_window_id = Some(observed.window_id),
    }
    // The native game creates a borderless window. A containing rectangle can
    // still be the compositor's transient one-pixel launch outline.
    Ok(observed.os_bounds == client_bounds)
}

pub(super) struct NativeObservationSession {
    pub(super) backing_verification: Result<(), String>,
    pub(super) state_reader: NativeWindowStateReader,
    pub(super) ack_publisher: NativeWindowAckPublisher,

    pub(super) screenshots: PathBuf,
    pub(super) evidence_root: PathBuf,
    pub(super) nonce: String,
    pub(super) requested_bounds: NativeWindowBounds,
    pub(super) acceptance_policy: NativeAcceptancePolicy,
    pub(super) proof: NativeWindowProof,
    pub(super) last_presentation: u64,
    pub(super) provisional_window_id: Option<u64>,
    pub(super) first_visible_presentation: Option<u64>,
    pub(super) recorded_input_events: u64,
    pub(super) recorded_battle_frames: u64,
    pub(super) playable_captured: bool,
    pub(super) checkpoint_count: usize,
    pub(super) trace_limit: u64,
    pub(super) trace_path: PathBuf,
    pub(super) trace_cursor: crate::automation::native_trace_cursor::TraceCursor,
    pub(super) publications: Vec<NativeWindowPublication>,
}

fn stage_filename(stage: NativeScreenshotStage) -> String {
    match stage {
        NativeScreenshotStage::Stable => "stable.png".to_string(),
        NativeScreenshotStage::Playable => "playable.png".to_string(),
        NativeScreenshotStage::Checkpoint { action_index } => {
            format!("checkpoint-{action_index:04}.png")
        }
    }
}

impl NativeObservationSession {
    pub(super) fn pending_checkpoints(
        &mut self,
        state: &NativeWindowChildState,
    ) -> io::Result<Vec<usize>> {
        verify_checkpoint_prefix(
            &mut self.trace_cursor,
            &self.trace_path,
            self.trace_limit,
            self.proof.checkpoint_plan(),
            state,
            self.checkpoint_count,
            CheckpointPolicy::PermissivePrefix,
        )
    }

    pub(super) fn acknowledge_publication(
        &mut self,
        state: &NativeWindowChildState,
    ) -> io::Result<()> {
        if !self.pending_checkpoints(state)?.is_empty() {
            return Err(io::Error::other(
                "native checkpoint has no visible committed OS capture",
            ));
        }
        if state.semantic.accepted_player_inputs < self.recorded_input_events
            || state.semantic.verified_battle_frames < self.recorded_battle_frames
        {
            return Err(io::Error::other(
                "native semantic snapshot counters regressed",
            ));
        }
        self.recorded_input_events = state.semantic.accepted_player_inputs;
        self.recorded_battle_frames = state.semantic.verified_battle_frames;
        self.ack_publisher
            .acknowledge(&self.nonce, state.committed_presentation)
            .map_err(io::Error::other)?;
        self.publications.push(NativeWindowPublication {
            acknowledgement: NativeWindowAck {
                schema: NATIVE_WINDOW_ACK_SCHEMA.to_string(),
                nonce: self.nonce.clone(),
                committed_presentation: state.committed_presentation,
            },
            state: state.clone(),
        });
        self.last_presentation = state.committed_presentation;
        Ok(())
    }

    pub(super) fn hold_unbound_publication(
        &mut self,
        state: &NativeWindowChildState,
    ) -> io::Result<()> {
        // The first publication is also the visibility boundary. Keep it held
        // until the compositor binds it, so linked floors start at frame one.
        self.pending_checkpoints(state)?;
        Ok(())
    }

    pub(super) fn observe_final_publication(
        &mut self,
        identity: &ProcessIdentity,
    ) -> io::Result<()> {
        if let Err(error) = &self.backing_verification {
            return Err(io::Error::other(error.clone()));
        }
        let state = self
            .state_reader
            .read_if_present(&self.nonce, identity.pid, self.requested_bounds)
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other("final native publication is missing"))?;
        if state.committed_presentation == self.last_presentation {
            let observed = self
                .publications
                .last()
                .ok_or_else(|| io::Error::other("final native publication was not observed"))?;
            if observed.state != state {
                return Err(io::Error::other(
                    "final native publication changed after acknowledgement",
                ));
            }
            return Ok(());
        }
        if state.committed_presentation <= self.last_presentation {
            return Err(io::Error::other(format!(
                "final native presentation regressed from {} to {}",
                self.last_presentation, state.committed_presentation
            )));
        }
        if state.semantic.accepted_player_inputs < self.recorded_input_events
            || state.semantic.verified_battle_frames < self.recorded_battle_frames
        {
            return Err(io::Error::other(
                "final native semantic snapshot counters regressed",
            ));
        }
        self.recorded_input_events = state.semantic.accepted_player_inputs;
        self.recorded_battle_frames = state.semantic.verified_battle_frames;
        self.acknowledge_publication(&state)
    }

    pub(super) fn linked_stage(
        &self,
        state: &NativeWindowChildState,
    ) -> io::Result<Option<NativeScreenshotStage>> {
        if !self.proof.requires_linked_floors() {
            return Ok(None);
        }
        let Some(first) = self.first_visible_presentation else {
            return Ok(None);
        };
        let count = state
            .committed_presentation
            .checked_sub(first)
            .ok_or_else(|| io::Error::other("presentation regressed before visibility"))?;
        if count == self.acceptance_policy.stable_presentation_floor {
            Ok(Some(NativeScreenshotStage::Stable))
        } else if count >= self.acceptance_policy.playable_presentation_floor
            && !self.playable_captured
            && state.semantic.accepted_player_inputs > 0
            && state.semantic.verified_battle_frames >= self.acceptance_policy.battle_frame_floor
        {
            Ok(Some(NativeScreenshotStage::Playable))
        } else {
            Ok(None)
        }
    }

    pub(super) fn validate_post_capture_window(
        before: &ObservedNativeWindow,
        after: &ObservedNativeWindow,
    ) -> Result<(), String> {
        if !after.visible || after.minimized {
            return Err("native window lost compositor visibility during capture".to_string());
        }
        if after.window_id != before.window_id {
            return Err("native window identity changed during capture".to_string());
        }
        if after.os_bounds != before.os_bounds {
            return Err("native window bounds changed during capture".to_string());
        }
        Ok(())
    }

    /// Keeps the record of a capture that needed more than one attempt.
    fn retain_capture_attempts(
        &self,
        path: &Path,
        committed_presentation: u64,
        attempts: &[CaptureAttemptRecord],
    ) -> io::Result<()> {
        if attempts.len() <= 1 {
            return Ok(());
        }
        let record = serde_json::to_vec_pretty(&serde_json::json!({
            "schema": "uqm-native-capture-attempts-v1",
            "committed_presentation": committed_presentation,
            "attempts": attempts,
        }))
        .map_err(io::Error::other)?;
        write_bytes_atomic_noclobber(
            &self.evidence_root.join(format!(
                "os-capture-attempts-{committed_presentation}-{}.json",
                path.file_stem().unwrap_or_default().to_string_lossy()
            )),
            &record,
        )
        .map_err(io::Error::other)
    }

    /// Requires a playable or checkpoint picture to differ from the earlier
    /// picture it is meant to follow.
    fn validate_capture_change(
        &self,
        stage: NativeScreenshotStage,
        bytes: &[u8],
        capture_budget: u64,
    ) -> io::Result<()> {
        let earlier = |name: &str| {
            read_regular_file_nofollow_bounded(&self.screenshots.join(name), capture_budget)
                .map_err(io::Error::other)
        };
        match stage {
            NativeScreenshotStage::Stable => Ok(()),
            NativeScreenshotStage::Playable => {
                validate_playable_screenshot_difference(&earlier("stable.png")?, bytes)
                    .map_err(io::Error::other)
            }
            NativeScreenshotStage::Checkpoint { action_index } => {
                let plan = self
                    .proof
                    .checkpoint_plan()
                    .ok_or_else(|| io::Error::other("missing native checkpoint plan"))?;
                let Some(previous) = plan
                    .previous_capture_for_change(action_index)
                    .map_err(io::Error::other)?
                else {
                    return Ok(());
                };
                crate::automation::native_capture_change::validate_change(
                    &earlier(&format!("checkpoint-{previous:04}.png"))?,
                    bytes,
                    capture_budget,
                )
                .map_err(io::Error::other)
            }
        }
    }

    pub(super) fn capture_stage(
        &mut self,
        observer: &mut BoundedNativeObserver,
        observed: &ObservedNativeWindow,
        binding: NativeWindowBinding,
        held: HeldPresentation,
        stage: NativeScreenshotStage,
    ) -> io::Result<()> {
        let committed_presentation = held.committed_presentation;
        let path = self.screenshots.join(stage_filename(stage));
        let capture_budget = observer.contract.capture_budget_bytes;
        let CapturedNativeWindow {
            bytes: captured,
            attempts,
        } = observer
            .capture(observed.window_id, held.barrier_started)
            .map_err(io::Error::other)?;
        self.retain_capture_attempts(&path, committed_presentation, &attempts)?;
        let raw_path = path.with_extension("os.png");
        write_bytes_atomic_noclobber(&raw_path, &captured).map_err(io::Error::other)?;
        let original_os_capture =
            retained_input(&self.evidence_root, &raw_path).map_err(io::Error::other)?;
        let bytes = normalize_native_capture(
            &captured,
            observed.os_bounds,
            binding.client_bounds,
            capture_budget,
        )
        .map_err(io::Error::other)?;
        self.validate_capture_change(stage, &bytes, capture_budget)?;
        let post_capture = observer
            .observe(binding.process.pid, Some(observed.window_id))
            .map_err(io::Error::other)?;
        Self::validate_post_capture_window(observed, &post_capture).map_err(io::Error::other)?;
        let post_capture_observation = NativeWindowObservation {
            binding: NativeWindowBinding {
                process: binding.process.clone(),
                window_id: post_capture.window_id,
                client_bounds: binding.client_bounds,
                os_bounds: post_capture.os_bounds,
            },
            committed_presentation,
            visible: post_capture.visible,
            minimized: post_capture.minimized,
            semantic: held.semantic,
        };
        write_bytes_atomic_noclobber(&path, &bytes).map_err(io::Error::other)?;
        let screenshot_input =
            retained_input(&self.evidence_root, &path).map_err(io::Error::other)?;
        self.proof
            .record_screenshot(NativeScreenshot {
                original_os_capture,
                stage,
                binding,
                post_capture_observation,
                committed_presentation,
                input_events: self.recorded_input_events,
                trace_record_count: held.semantic.trace_record_count,
                battle_frames: self.recorded_battle_frames,
                relative_path: screenshot_input.relative_path,
                byte_length: screenshot_input.byte_length,
                sha256: screenshot_input.sha256,
            })
            .map_err(|error| io::Error::other(format!("record native screenshot: {error:?}")))?;
        self.playable_captured |= stage == NativeScreenshotStage::Playable;
        Ok(())
    }
}

/// Read the final native publication, but only after the child exited cleanly.
pub(super) fn observe_final_if_clean_exit(
    observation: &mut NativeObservationSession,
    session_result: &Result<ChildSessionReceipt, ChildSessionFailure>,
    identity: &ProcessIdentity,
) -> Result<(), String> {
    let exited_cleanly = session_result
        .as_ref()
        .is_ok_and(|receipt| receipt.exit_code == Some(0) && receipt.signal.is_none());
    if !exited_cleanly {
        return Ok(());
    }
    observation
        .observe_final_publication(identity)
        .map_err(|error| format!("observe final native publication: {error}"))
}
