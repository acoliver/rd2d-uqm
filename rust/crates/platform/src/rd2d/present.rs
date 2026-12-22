//! The capture handling of `RdDisplay::present_frame`, split out of
//! `mod.rs`. The helpers run in the order the caller names them: the
//! captured-frame case first, then the CPU-composed case. Panic texts,
//! diagnostic lines and logging decisions are unchanged.

use uqm_engine::graphics::presented_frame::PresentedFrame;
use uqm_engine::host::{PresentFrame, TailSpriteBatch};
use uqm_engine::logging::diagnostic;

use super::{
    capture::{normalize_bottom_first_rgba, require_submitted_capture},
    present_composed_on_cpu, PresentOutcome,
};
use crate::compose::{compose_layers, LOGICAL};

impl super::RdDisplay {
    /// The captured-frame case with GPU capture on: require a submitted
    /// capture, read it back, normalize it, and decide whether to log.
    pub(super) fn gpu_capture(
        &mut self,
        outcome: PresentOutcome,
        generation: u64,
    ) -> PresentedFrame {
        require_submitted_capture(outcome, generation)
            .unwrap_or_else(|error| panic!("RD2D GPU capture refused: {error}"));
        let bytes = self
            .gpu
            .read_capture()
            .unwrap_or_else(|error| panic!("RD2D GPU capture failed: {error}"));
        let rgba = normalize_bottom_first_rgba(&bytes, LOGICAL)
            .unwrap_or_else(|error| panic!("RD2D GPU capture normalization failed: {error}"));
        let report_capture = if generation == 0 {
            // Generation 0 is logged once.
            !std::mem::replace(&mut self.gpu_capture_logged_zero, true)
        } else if generation > self.gpu_capture_last_logged_generation {
            // Later generations only when higher than the last one logged.
            self.gpu_capture_last_logged_generation = generation;
            true
        } else {
            false
        };
        if report_capture {
            diagnostic(&format!(
                "RD2D_GPU_CAPTURE: provenance=logical-texture generation={generation} presented={} submit={}",
                self.presentation_count, self.submit_count
            ));
        }
        PresentedFrame {
            count: self.presentation_count,
            generation,
            width: LOGICAL[0],
            height: LOGICAL[1],
            rgba,
        }
    }

    /// The CPU-composed case with GPU capture off. Composes the frame only
    /// when the present did not already compose it on the CPU, then returns
    /// a clone of the composed pixels.
    pub(super) fn cpu_composed(
        &mut self,
        frame: &PresentFrame<'_>,
        outcome: PresentOutcome,
        tail: Option<&TailSpriteBatch>,
        generation: u64,
    ) -> PresentedFrame {
        if !present_composed_on_cpu(outcome, tail.is_some(), self.gpu.gpu_compose.is_some()) {
            compose_layers(frame, &mut self.composed);
        }
        PresentedFrame {
            count: self.presentation_count,
            generation,
            width: LOGICAL[0],
            height: LOGICAL[1],
            rgba: self.composed.clone(),
        }
    }
}
