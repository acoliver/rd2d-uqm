//! The proof: observations and screenshots go in, a receipt comes out.

use super::files::{is_lower_hex, is_normal_relative_path};
use super::{
    NativeAcceptancePolicy, NativeProcessIdentity, NativeScreenshot, NativeScreenshotStage,
    NativeWindowBinding, NativeWindowBounds, NativeWindowObservation, NativeWindowProofError,
    NativeWindowReceipt, NATIVE_WINDOW_RECEIPT_SCHEMA,
};

pub struct NativeWindowProof {
    checkpoint_plan: Option<super::super::native_checkpoint::NativeCheckpointPlan>,
    expected_process: NativeProcessIdentity,
    expected_client_bounds: NativeWindowBounds,
    acceptance_policy: NativeAcceptancePolicy,
    binding: Option<NativeWindowBinding>,
    first_visible_presentation: Option<u64>,
    last_presentation: Option<u64>,
    pub(super) stable_presentations: u64,
    input_events: u64,
    battle_frames: u64,
    observations: Vec<NativeWindowObservation>,
    screenshots: Vec<NativeScreenshot>,
}

impl NativeWindowProof {
    #[must_use]
    pub fn new(
        expected_process: NativeProcessIdentity,
        expected_client_bounds: NativeWindowBounds,
        acceptance_policy: NativeAcceptancePolicy,
    ) -> Self {
        Self {
            checkpoint_plan: None,
            expected_process,
            expected_client_bounds,
            acceptance_policy,
            binding: None,
            first_visible_presentation: None,
            last_presentation: None,
            stable_presentations: 0,
            input_events: 0,
            battle_frames: 0,
            observations: Vec::new(),
            screenshots: Vec::new(),
        }
    }

    /// Bind the controller-derived selected source before any observation.
    #[must_use]
    pub fn for_script(
        mut self,
        plan: super::super::native_checkpoint::NativeCheckpointPlan,
    ) -> Self {
        self.checkpoint_plan = Some(plan);
        self
    }

    #[must_use]
    pub fn checkpoint_plan(
        &self,
    ) -> Option<&super::super::native_checkpoint::NativeCheckpointPlan> {
        self.checkpoint_plan.as_ref()
    }

    #[must_use]
    pub fn requires_linked_floors(&self) -> bool {
        self.checkpoint_plan
            .as_ref()
            .is_none_or(|plan| plan.linked_floors)
    }

    #[must_use]
    pub fn bound_window_id(&self) -> Option<u64> {
        self.binding.as_ref().map(|binding| binding.window_id)
    }

    pub fn observe_visible(
        &mut self,
        observation: NativeWindowObservation,
    ) -> Result<(), NativeWindowProofError> {
        validate_process(&observation.binding.process)?;
        validate_bounds(observation.binding.client_bounds)?;
        validate_bounds(observation.binding.os_bounds)?;
        if observation.binding.process != self.expected_process {
            return Err(NativeWindowProofError::ExpectedProcessChanged);
        }
        if observation.binding.client_bounds != self.expected_client_bounds {
            return Err(NativeWindowProofError::ExpectedClientBoundsChanged {
                expected: self.expected_client_bounds,
                actual: observation.binding.client_bounds,
            });
        }
        if !observation
            .binding
            .os_bounds
            .contains(observation.binding.client_bounds)
        {
            return Err(NativeWindowProofError::OsBoundsDoNotContainClient {
                client: observation.binding.client_bounds,
                os: observation.binding.os_bounds,
            });
        }
        if !observation.visible || observation.minimized {
            return Err(NativeWindowProofError::NotVisible);
        }
        if observation.semantic.accepted_player_inputs > observation.semantic.trace_record_count
            || (observation.semantic.verified_battle_frames > 0
                && observation.semantic.trace_record_count == 0)
        {
            return Err(NativeWindowProofError::Receipt);
        }
        if let Some(binding) = &self.binding {
            if binding != &observation.binding {
                return Err(NativeWindowProofError::BindingChanged {
                    expected_window_id: binding.window_id,
                    actual_window_id: observation.binding.window_id,
                    expected_os_bounds: binding.os_bounds,
                    actual_os_bounds: observation.binding.os_bounds,
                });
            }
            let previous_presentation = self
                .last_presentation
                .ok_or(NativeWindowProofError::PresentationOrder)?;
            if observation.committed_presentation <= previous_presentation {
                return Err(NativeWindowProofError::PresentationOrder);
            }
            let previous = self
                .observations
                .last()
                .ok_or(NativeWindowProofError::Receipt)?
                .semantic;
            if observation.semantic.trace_record_count < previous.trace_record_count
                || observation.semantic.accepted_player_inputs < previous.accepted_player_inputs
                || observation.semantic.verified_battle_frames < previous.verified_battle_frames
            {
                return Err(NativeWindowProofError::Receipt);
            }
            self.stable_presentations = observation
                .committed_presentation
                .checked_sub(
                    self.first_visible_presentation
                        .ok_or(NativeWindowProofError::PresentationOrder)?,
                )
                .ok_or(NativeWindowProofError::PresentationOrder)?;
        } else {
            if observation.binding.window_id == 0 {
                return Err(NativeWindowProofError::InvalidIdentity);
            }
            self.first_visible_presentation = Some(observation.committed_presentation);
            self.binding = Some(observation.binding.clone());
        }
        self.last_presentation = Some(observation.committed_presentation);
        self.input_events = observation.semantic.accepted_player_inputs;
        self.battle_frames = observation.semantic.verified_battle_frames;
        self.observations.push(observation);
        Ok(())
    }

    pub fn record_screenshot(
        &mut self,
        screenshot: NativeScreenshot,
    ) -> Result<(), NativeWindowProofError> {
        self.check_screenshot_identity(&screenshot)?;
        self.check_screenshot_stage(&screenshot)?;
        self.check_checkpoint_change(&screenshot)?;
        self.screenshots.push(screenshot);
        Ok(())
    }

    fn check_screenshot_identity(
        &self,
        screenshot: &NativeScreenshot,
    ) -> Result<(), NativeWindowProofError> {
        let binding = self
            .binding
            .as_ref()
            .ok_or(NativeWindowProofError::ScreenshotIdentity)?;
        let semantic = self
            .observations
            .last()
            .ok_or(NativeWindowProofError::ScreenshotIdentity)?
            .semantic;
        if &screenshot.binding != binding
            || screenshot.post_capture_observation.binding != screenshot.binding
            || screenshot.post_capture_observation.committed_presentation
                != screenshot.committed_presentation
            || !screenshot.post_capture_observation.visible
            || screenshot.post_capture_observation.minimized
            || screenshot.post_capture_observation.semantic != semantic
            || screenshot.input_events != semantic.accepted_player_inputs
            || screenshot.trace_record_count != semantic.trace_record_count
            || screenshot.battle_frames != semantic.verified_battle_frames
            || screenshot.committed_presentation != self.last_presentation.unwrap_or_default()
            || !is_normal_relative_path(&screenshot.relative_path)
            || !is_normal_relative_path(&screenshot.original_os_capture.relative_path)
            || screenshot.original_os_capture.relative_path == screenshot.relative_path
            || screenshot.original_os_capture.byte_length == 0
            || !is_lower_hex(&screenshot.original_os_capture.sha256, 64)
            || screenshot.byte_length == 0
            || !is_lower_hex(&screenshot.sha256, 64)
        {
            return Err(NativeWindowProofError::ScreenshotIdentity);
        }
        Ok(())
    }

    fn check_screenshot_stage(
        &self,
        screenshot: &NativeScreenshot,
    ) -> Result<(), NativeWindowProofError> {
        let stage_is_valid = match screenshot.stage {
            NativeScreenshotStage::Checkpoint { action_index } => {
                self.checkpoint_is_next(action_index)
            }
            NativeScreenshotStage::Stable => {
                self.stable_presentations == self.acceptance_policy.stable_presentation_floor
                    && !self
                        .screenshots
                        .iter()
                        .any(|existing| existing.stage == NativeScreenshotStage::Playable)
            }
            NativeScreenshotStage::Playable => self.is_first_playable(screenshot),
        };
        if !stage_is_valid
            || self
                .screenshots
                .iter()
                .any(|existing| existing.stage == screenshot.stage)
        {
            return Err(NativeWindowProofError::ScreenshotStage);
        }
        Ok(())
    }

    fn checkpoint_is_next(&self, action_index: usize) -> bool {
        self.checkpoint_plan.as_ref().is_some_and(|plan| {
            let count = self
                .screenshots
                .iter()
                .filter(|shot| matches!(shot.stage, NativeScreenshotStage::Checkpoint { .. }))
                .count();
            plan.checkpoints
                .get(count)
                .is_some_and(|item| item.action_index == action_index)
        })
    }

    fn is_first_playable(&self, screenshot: &NativeScreenshot) -> bool {
        let first_visible = self.first_visible_presentation.unwrap_or_default();
        let prior_eligible = self
            .observations
            .iter()
            .take(self.observations.len().saturating_sub(1))
            .any(|observation| {
                observation
                    .committed_presentation
                    .checked_sub(first_visible)
                    .is_some_and(|post_visible| {
                        post_visible >= self.acceptance_policy.playable_presentation_floor
                            && observation.semantic.accepted_player_inputs > 0
                            && observation.semantic.verified_battle_frames
                                >= self.acceptance_policy.battle_frame_floor
                    })
            });
        self.stable_presentations >= self.acceptance_policy.playable_presentation_floor
            && self
                .screenshots
                .iter()
                .any(|existing| existing.stage == NativeScreenshotStage::Stable)
            && screenshot.input_events > 0
            && screenshot.battle_frames >= self.acceptance_policy.battle_frame_floor
            && !prior_eligible
    }

    fn check_checkpoint_change(
        &self,
        screenshot: &NativeScreenshot,
    ) -> Result<(), NativeWindowProofError> {
        if let NativeScreenshotStage::Checkpoint { action_index } = screenshot.stage {
            let plan = self
                .checkpoint_plan
                .as_ref()
                .ok_or(NativeWindowProofError::Receipt)?;
            if let Some(previous) = plan
                .previous_capture_for_change(action_index)
                .map_err(|_| NativeWindowProofError::ScreenshotStage)?
            {
                let prior = self
                    .screenshots
                    .iter()
                    .find(|shot| {
                        shot.stage
                            == (NativeScreenshotStage::Checkpoint {
                                action_index: previous,
                            })
                    })
                    .ok_or(NativeWindowProofError::ScreenshotStage)?;
                if prior.sha256 == screenshot.sha256 {
                    return Err(NativeWindowProofError::ScreenshotStage);
                }
            }
        }
        Ok(())
    }

    fn validate_linked_floors(&self) -> Result<(), NativeWindowProofError> {
        if self.stable_presentations < self.acceptance_policy.stable_presentation_floor {
            return Err(NativeWindowProofError::StableFloor);
        }
        if self.stable_presentations < self.acceptance_policy.playable_presentation_floor {
            return Err(NativeWindowProofError::PlayableFloor);
        }
        if self.input_events == 0 {
            return Err(NativeWindowProofError::MissingInput);
        }
        if self.battle_frames < self.acceptance_policy.battle_frame_floor {
            return Err(NativeWindowProofError::BattleFloor);
        }
        for stage in [
            NativeScreenshotStage::Stable,
            NativeScreenshotStage::Playable,
        ] {
            if !self.screenshots.iter().any(|shot| shot.stage == stage) {
                return Err(NativeWindowProofError::ScreenshotStage);
            }
        }
        let floors: Vec<_> = self
            .screenshots
            .iter()
            .filter(|shot| !matches!(shot.stage, NativeScreenshotStage::Checkpoint { .. }))
            .collect();
        if floors.len() != 2 || floors[0].sha256 == floors[1].sha256 {
            return Err(NativeWindowProofError::ScreenshotStage);
        }
        Ok(())
    }

    pub fn finish(self) -> Result<NativeWindowReceipt, NativeWindowProofError> {
        if self.requires_linked_floors() {
            self.validate_linked_floors()?;
        }
        if let Some(plan) = &self.checkpoint_plan {
            let captured: Vec<_> = self
                .screenshots
                .iter()
                .filter_map(|shot| match shot.stage {
                    NativeScreenshotStage::Checkpoint { action_index } => Some(action_index),
                    _ => None,
                })
                .collect();
            if captured
                != plan
                    .checkpoints
                    .iter()
                    .map(|item| item.action_index)
                    .collect::<Vec<_>>()
                || captured.is_empty()
            {
                return Err(NativeWindowProofError::ScreenshotStage);
            }
        }
        Ok(NativeWindowReceipt {
            schema: NATIVE_WINDOW_RECEIPT_SCHEMA.to_string(),
            checkpoint_plan: self.checkpoint_plan,
            acceptance_policy: self.acceptance_policy,
            binding: self.binding.ok_or(NativeWindowProofError::NotVisible)?,
            first_visible_presentation: self
                .first_visible_presentation
                .ok_or(NativeWindowProofError::NotVisible)?,
            final_committed_presentation: self
                .last_presentation
                .ok_or(NativeWindowProofError::NotVisible)?,
            stable_presentations: self.stable_presentations,
            input_events: self.input_events,
            battle_frames: self.battle_frames,
            observations: self.observations,
            screenshots: self.screenshots,
            passed: true,
        })
    }
}

pub(super) fn normalized_positive_process_start(value: &str) -> bool {
    !value.is_empty() && !value.starts_with("0") && value.bytes().all(|byte| byte.is_ascii_digit())
}

pub(super) fn validate_process(
    process: &NativeProcessIdentity,
) -> Result<(), NativeWindowProofError> {
    if process.pid == 0
        || !normalized_positive_process_start(&process.start_time)
        || !is_lower_hex(&process.executable_sha256, 64)
        || !is_lower_hex(&process.nonce, 64)
    {
        return Err(NativeWindowProofError::InvalidIdentity);
    }
    Ok(())
}

pub(super) fn validate_bounds(bounds: NativeWindowBounds) -> Result<(), NativeWindowProofError> {
    if bounds.width == 0 || bounds.height == 0 {
        return Err(NativeWindowProofError::InvalidBounds);
    }
    Ok(())
}

pub fn validate_native_window_receipt(
    receipt: &NativeWindowReceipt,
) -> Result<(), NativeWindowProofError> {
    if receipt.schema != NATIVE_WINDOW_RECEIPT_SCHEMA
        || !receipt.passed
        || !receipt.acceptance_policy.is_valid()
    {
        return Err(NativeWindowProofError::Receipt);
    }
    let mut proof = NativeWindowProof::new(
        receipt.binding.process.clone(),
        receipt.binding.client_bounds,
        receipt.acceptance_policy,
    );
    if let Some(plan) = &receipt.checkpoint_plan {
        proof = proof.for_script(plan.clone());
    }
    let mut recorded_screenshots = 0;
    for observation in &receipt.observations {
        proof.observe_visible(observation.clone())?;
        for screenshot in receipt.screenshots.iter().filter(|screenshot| {
            screenshot.committed_presentation == observation.committed_presentation
        }) {
            proof.record_screenshot(screenshot.clone())?;
            recorded_screenshots += 1;
        }
    }
    if recorded_screenshots != receipt.screenshots.len()
        || receipt.input_events != proof.input_events
        || receipt.battle_frames != proof.battle_frames
    {
        return Err(NativeWindowProofError::Receipt);
    }
    let rebuilt = proof.finish()?;
    if rebuilt != *receipt {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}
