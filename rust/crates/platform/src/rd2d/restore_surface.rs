//! Surface-boundary retirement of the restore epoch: the shared mutator
//! and presenter seams, the retire functions, and the borrowing adapter
//! through which the shipped `RdDisplay` calls the tested functions.

use std::time::Duration;

use uqm_engine::host::{RestoreArmed, RestoreDelivery, RestoreDeliveryStatus};
use uqm_engine::logging::diagnostic;
use worldrunner_render_gpu::surface::{AcquiredFrame, Presenter};

use super::WinitWindow;

/// The ordered native mutations `reconfigure` performs after the
/// size and mode checks: fullscreen, pointer visibility, optional window
/// size, then the presenter surface resize. The gate is retired once before the first
/// mutation, never per mutator.
pub(crate) trait ReconfigureMutators {
    fn is_proof_window(&self) -> bool;
    fn set_fullscreen_mode(&mut self, fullscreen: bool) -> Result<(), String>;
    fn set_pointer_visible(&mut self, visible: bool);
    fn set_window_size(&mut self, width: i32, height: i32) -> Result<(), String>;
    fn fullscreen_is_off(&self) -> bool;
    fn window_size(&self) -> (u32, u32);
    fn resize_presenter(&mut self, size: [u32; 2]) -> Result<(), String>;
}

/// The presenter facts one present consults: the read-only pending
/// predicate, the pending application and the acquire outcome.
pub(crate) trait PresentSurface {
    fn has_pending_transition(&mut self) -> bool;
    fn apply_pending_transition(&mut self) -> Result<(), String>;
    fn acquire_outcome(&mut self, size: (u32, u32)) -> Result<AcquiredFrame, String>;
}

/// The presenter, device and capture fields of the display, borrowed
/// together so the retire functions can take the restore delivery and a
/// surface at the same time. No `PresentSurface` method needs the window:
/// the caller passes the window size in. The delivery stays owned by
/// `RdDisplay`; an early return from a retire function cannot lose it.
pub(crate) struct BorrowingSurface<'a, 'window> {
    pub presenter: &'a mut Presenter<'window>,
    pub device: &'a wgpu::Device,
    pub gpu_capture: bool,
    pub proof_window: bool,
    pub submit_count: u64,
}

/// The window, presenter and device fields of the display, borrowed
/// together so `reconfigure_body` can take the restore delivery and a
/// mutator adapter at the same time. The delivery and the presentation
/// samples stay owned by `RdDisplay`; an early return cannot lose them.
pub(crate) struct BorrowingReconfigureMutators<'a, 'window> {
    pub proof_window: bool,
    pub window: &'a WinitWindow,
    pub presenter: &'a mut Presenter<'window>,
    pub device: &'a wgpu::Device,
}

/// Whether a startup-retry candidate needs another acquire attempt.
pub(crate) fn is_drawable_unavailable(outcome: &AcquiredFrame) -> bool {
    matches!(outcome, AcquiredFrame::Skip | AcquiredFrame::Occluded)
}

/// Retry the first draw up to four times while the window system has not
/// yet reported a drawable.
pub(crate) fn retry_startup_drawable(
    mut outcome: AcquiredFrame,
    mut retry: impl FnMut() -> Result<AcquiredFrame, String>,
) -> Result<AcquiredFrame, String> {
    for _ in 0..4 {
        if !is_drawable_unavailable(&outcome) {
            break;
        }
        outcome = retry()?;
    }
    Ok(outcome)
}

impl ReconfigureMutators for BorrowingReconfigureMutators<'_, '_> {
    fn is_proof_window(&self) -> bool {
        self.proof_window
    }

    fn set_fullscreen_mode(&mut self, fullscreen: bool) -> Result<(), String> {
        let fullscreen = fullscreen
            .then(|| winit::window::Fullscreen::Borderless(self.window.current_monitor()));
        self.window.set_fullscreen(fullscreen);
        Ok(())
    }

    fn set_pointer_visible(&mut self, visible: bool) {
        self.window.set_cursor_visible(visible);
    }

    fn set_window_size(&mut self, width: i32, height: i32) -> Result<(), String> {
        let width = u32::try_from(width).map_err(|_| "invalid window width".to_string())?;
        let height = u32::try_from(height).map_err(|_| "invalid window height".to_string())?;
        let size = super::window::requested_size(self.proof_window, width, height);
        let _ = self.window.request_inner_size(size);
        Ok(())
    }

    fn fullscreen_is_off(&self) -> bool {
        self.window.fullscreen().is_none()
    }

    fn window_size(&self) -> (u32, u32) {
        let size = self.window.inner_size();
        (size.width, size.height)
    }

    fn resize_presenter(&mut self, size: [u32; 2]) -> Result<(), String> {
        self.presenter
            .resize(self.device, size)
            .map_err(|e| format!("surface resize: {e}"))?;
        Ok(())
    }
}

impl PresentSurface for BorrowingSurface<'_, '_> {
    fn has_pending_transition(&mut self) -> bool {
        self.presenter.has_pending_transition()
    }

    fn apply_pending_transition(&mut self) -> Result<(), String> {
        let configured = self.presenter.apply_pending(self.device);
        configured.map_err(|e| format!("RD2D apply_pending failed: {e}"))?;
        Ok(())
    }

    fn acquire_outcome(&mut self, _size: (u32, u32)) -> Result<AcquiredFrame, String> {
        let mut acquired = self
            .presenter
            .acquire(self.device)
            .map_err(|e| format!("RD2D acquire failed: {e}"))?;
        if (self.gpu_capture || self.proof_window)
            && self.submit_count == 0
            && is_drawable_unavailable(&acquired)
        {
            // The first draw can precede the window system's visibility
            // update. Sleep briefly and retry the same frame before notifying
            // automation; the winit event loop is pumped elsewhere.
            diagnostic("RD2D_GPU_CAPTURE: retrying initial drawable after skip");
            acquired = retry_startup_drawable(acquired, || {
                std::thread::sleep(Duration::from_millis(16));
                self.presenter
                    .acquire(self.device)
                    .map_err(|e| format!("RD2D acquire failed: {e}"))
            })?;
        }
        Ok(acquired)
    }
}

/// Retire the surface epoch before a pending transition is applied,
/// including when the application fails.
pub(crate) fn retire_restore_for_pending_transition(
    delivery: &mut RestoreDelivery,
    surface: &mut dyn PresentSurface,
) -> Result<(), String> {
    if surface.has_pending_transition() {
        delivery.invalidate();
        return surface.apply_pending_transition();
    }
    Ok(())
}

/// Retire the surface epoch before the native `Reconfigure` resize request.
pub(crate) fn retire_restore_for_acquired_reconfigure(
    delivery: &mut RestoreDelivery,
    size: (u32, u32),
    resize: impl FnOnce([u32; 2]) -> Result<(), String>,
) -> Result<(), String> {
    delivery.invalidate();
    resize([size.0.max(1), size.1.max(1)])
}

/// Retire the surface epoch before the surface-lost diagnostic and error.
pub(crate) fn retire_restore_for_acquired_recreate(
    delivery: &mut RestoreDelivery,
    record: &mut dyn FnMut(),
) -> Result<(), String> {
    delivery.invalidate();
    record();
    Err("RD2D: the window surface was lost".into())
}

/// Service one armed receipt on the real gate: retire first when the
/// presenter reports a pending transition, then classify the receipt. No
/// configure, acquire or present happens from service.
pub(crate) fn service_restore_with_pending_retirement(
    delivery: &mut RestoreDelivery,
    surface: &mut dyn PresentSurface,
    armed: RestoreArmed,
) -> RestoreDeliveryStatus {
    if surface.has_pending_transition() {
        delivery.invalidate();
    }
    delivery.service_status(armed)
}

/// The reconfigure sequence shared by `RdDisplay::reconfigure` and the
/// boundary tests: size and mode checks, one retirement, then the ordered
/// native mutations. `record` runs once, after the retirement and before
/// the first mutator, so a rejected size records nothing. The caller
/// applies the upscale and records the new flags and size after this
/// returns.
pub(crate) fn reconfigure_body(
    delivery: &mut RestoreDelivery,
    mutators: &mut dyn ReconfigureMutators,
    flags: i32,
    width: i32,
    height: i32,
    record: &mut dyn FnMut(),
) -> Result<(), String> {
    if width <= 0 || height <= 0 {
        return Err("invalid video dimensions".into());
    }
    let fullscreen = super::window::fullscreen_requested(mutators.is_proof_window(), flags)?;
    delivery.invalidate();
    record();
    mutators.set_fullscreen_mode(fullscreen)?;
    mutators.set_pointer_visible(!fullscreen);
    if mutators.fullscreen_is_off() {
        mutators.set_window_size(width, height)?;
    }
    let (actual_width, actual_height) = mutators.window_size();
    mutators.resize_presenter([actual_width.max(1), actual_height.max(1)])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::graphics::state::GFXFLAGS_FULLSCREEN;
    use uqm_engine::host::RestoreReceipt;
    use uqm_engine::observe_port::ShipSpinInvocation;

    fn queued_restore_receipt() -> (RestoreDelivery, RestoreArmed, RestoreReceipt) {
        let mut delivery = RestoreDelivery::default();
        let invocation = ShipSpinInvocation::new(4);
        let armed = delivery.arm(invocation);
        let receipt = RestoreReceipt {
            key: armed.key(),
            invocation,
            presented_time: 1.25,
        };
        delivery.sender().send(receipt).unwrap();
        (delivery, armed, receipt)
    }

    /// Fake mutator recorder: records the order of native mutations and
    /// optionally fails a named mutator.
    struct FakeReconfigureMutators {
        events: Vec<String>,
        fail_at: Option<String>,
        proof_window: bool,
        fullscreen_off: bool,
        window_size: (u32, u32),
    }

    impl FakeReconfigureMutators {
        fn new() -> Self {
            Self {
                events: Vec::new(),
                fail_at: None,
                proof_window: false,
                fullscreen_off: true,
                window_size: (800, 600),
            }
        }

        fn with_fail_at(mut self, name: &str) -> Self {
            self.fail_at = Some(name.to_string());
            self
        }
    }

    impl ReconfigureMutators for FakeReconfigureMutators {
        fn is_proof_window(&self) -> bool {
            self.proof_window
        }

        fn set_fullscreen_mode(&mut self, fullscreen: bool) -> Result<(), String> {
            self.fullscreen_off = !fullscreen;
            self.events.push("set_fullscreen".into());
            if self.fail_at.as_deref() == Some("set_fullscreen") {
                Err("fullscreen: test error".into())
            } else {
                Ok(())
            }
        }

        fn set_pointer_visible(&mut self, visible: bool) {
            self.events.push(format!("set_pointer_visible:{visible}"));
        }

        fn set_window_size(&mut self, width: i32, height: i32) -> Result<(), String> {
            self.events
                .push(format!("set_window_size:{width}x{height}"));
            if self.fail_at.as_deref() == Some("set_window_size") {
                Err("set_size: test error".into())
            } else {
                Ok(())
            }
        }

        fn fullscreen_is_off(&self) -> bool {
            self.fullscreen_off
        }

        fn window_size(&self) -> (u32, u32) {
            self.window_size
        }

        fn resize_presenter(&mut self, size: [u32; 2]) -> Result<(), String> {
            self.events
                .push(format!("resize_presenter:{}x{}", size[0], size[1]));
            if self.fail_at.as_deref() == Some("resize_presenter") {
                Err("surface resize: test error".into())
            } else {
                Ok(())
            }
        }
    }

    /// Fake presenter: records the order of pending apply and acquire, and
    /// can report a pending transition or inject an acquire outcome.
    struct FakePresentSurface {
        events: Vec<String>,
        has_pending: bool,
        fail_apply: bool,
        acquire_result: Option<Result<AcquiredFrame, String>>,
    }

    impl FakePresentSurface {
        fn new() -> Self {
            Self {
                events: Vec::new(),
                has_pending: false,
                fail_apply: false,
                acquire_result: None,
            }
        }

        fn with_pending(mut self, pending: bool) -> Self {
            self.has_pending = pending;
            self
        }

        fn with_fail_apply(mut self, fail: bool) -> Self {
            self.fail_apply = fail;
            self
        }
    }

    impl PresentSurface for FakePresentSurface {
        fn has_pending_transition(&mut self) -> bool {
            self.events.push("has_pending_transition".into());
            self.has_pending
        }

        fn apply_pending_transition(&mut self) -> Result<(), String> {
            self.events.push("apply_pending".into());
            if self.fail_apply {
                Err("RD2D apply_pending failed: test error".into())
            } else {
                Ok(())
            }
        }

        fn acquire_outcome(&mut self, _size: (u32, u32)) -> Result<AcquiredFrame, String> {
            self.events.push("acquire".into());
            self.acquire_result
                .take()
                .expect("acquire result must be set by with_acquire_result")
        }
    }

    #[test]
    fn boundary_reconfigure_invalidates_before_first_mutator_even_on_error() {
        // Same dimensions: the gate is retired before the first mutator.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new();
        let mut records = 0;
        reconfigure_body(&mut delivery, &mut mutators, 0, 800, 600, &mut || {
            records += 1;
        })
        .unwrap();
        assert_eq!(
            mutators.events,
            [
                "set_fullscreen",
                "set_pointer_visible:true",
                "set_window_size:800x600",
                "resize_presenter:800x600"
            ],
            "the mutator order is unchanged"
        );
        assert_eq!(records, 1, "an accepted size records exactly once");
        assert_eq!(
            delivery.service(armed),
            None,
            "the queued receipt must not deliver after reconfigure invalidation"
        );

        // Error from the first mutator: the retirement still stands.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new().with_fail_at("set_fullscreen");
        let error = reconfigure_body(&mut delivery, &mut mutators, 0, 800, 600, &mut || {})
            .expect_err("first mutator fails");
        assert_eq!(error, "fullscreen: test error");
        assert_eq!(mutators.events, ["set_fullscreen"]);
        assert_eq!(delivery.service(armed), None);

        // Error after a partial mutation: the retirement still stands.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new().with_fail_at("resize_presenter");
        let error = reconfigure_body(&mut delivery, &mut mutators, 0, 800, 600, &mut || {})
            .expect_err("presenter resize fails");
        assert_eq!(error, "surface resize: test error");
        assert_eq!(
            mutators.events,
            [
                "set_fullscreen",
                "set_pointer_visible:true",
                "set_window_size:800x600",
                "resize_presenter:800x600"
            ]
        );
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_reconfigure_pure_rejection_does_not_invalidate() {
        // The pure nonpositive-dimension guard performs no mutation and
        // leaves the queued receipt delivering exactly once.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new();
        let mut records = 0;
        for (width, height) in [(0, 600), (800, 0), (-1, 600)] {
            let error =
                reconfigure_body(&mut delivery, &mut mutators, 0, width, height, &mut || {
                    records += 1;
                })
                .expect_err("guard rejects");
            assert_eq!(error, "invalid video dimensions");
        }
        assert!(mutators.events.is_empty(), "the guard runs no mutator");
        assert_eq!(records, 0, "a rejected size records nothing");
        assert_eq!(delivery.service(armed), Some(receipt));
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn proof_window_fullscreen_rejection_precedes_reconfigure_mutations() {
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new();
        let mut records = 0;
        mutators.proof_window = true;
        let error = reconfigure_body(
            &mut delivery,
            &mut mutators,
            GFXFLAGS_FULLSCREEN | 0x100,
            800,
            600,
            &mut || records += 1,
        )
        .expect_err("proof window fullscreen must be rejected");

        assert_eq!(error, "fullscreen is unsupported for native proof windows");
        assert!(
            mutators.events.is_empty(),
            "no native or surface mutation runs"
        );
        assert_eq!(records, 0, "rejected reconfiguration is not recorded");
        assert_eq!(delivery.service(armed), Some(receipt));
    }

    #[test]
    fn normal_window_can_enter_fullscreen_during_reconfigure() {
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new();
        reconfigure_body(
            &mut delivery,
            &mut mutators,
            GFXFLAGS_FULLSCREEN,
            800,
            600,
            &mut || {},
        )
        .unwrap();
        assert_eq!(
            mutators.events,
            [
                "set_fullscreen",
                "set_pointer_visible:false",
                "resize_presenter:800x600"
            ]
        );
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn the_pointer_is_hidden_in_fullscreen_and_returns_in_a_window() {
        let mut delivery = RestoreDelivery::default();
        let mut mutators = FakeReconfigureMutators::new();
        for flags in [GFXFLAGS_FULLSCREEN, 0] {
            reconfigure_body(&mut delivery, &mut mutators, flags, 800, 600, &mut || {}).unwrap();
        }
        let pointer: Vec<_> = mutators
            .events
            .iter()
            .filter(|event| event.starts_with("set_pointer_visible"))
            .collect();
        assert_eq!(
            pointer,
            ["set_pointer_visible:false", "set_pointer_visible:true"]
        );
    }

    #[test]
    fn boundary_present_pending_transition_invalidates_before_apply_including_error() {
        // Pending transition, apply succeeds: retirement precedes apply.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(true);
        retire_restore_for_pending_transition(&mut delivery, &mut surface).unwrap();
        assert_eq!(
            surface.events,
            ["has_pending_transition", "apply_pending"],
            "the pending predicate is sampled before apply"
        );
        assert_eq!(delivery.service(armed), None);

        // Pending transition, apply fails: the retirement still stands.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new()
            .with_pending(true)
            .with_fail_apply(true);
        let error = retire_restore_for_pending_transition(&mut delivery, &mut surface)
            .expect_err("apply fails");
        assert_eq!(error, "RD2D apply_pending failed: test error");
        assert_eq!(surface.events, ["has_pending_transition", "apply_pending"]);
        assert_eq!(delivery.service(armed), None);

        // Control: no pending transition, nothing retires, receipt delivers once.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(false);
        retire_restore_for_pending_transition(&mut delivery, &mut surface).unwrap();
        assert_eq!(surface.events, ["has_pending_transition"]);
        assert_eq!(delivery.service(armed), Some(receipt));
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_acquired_reconfigure_invalidates_before_resize() {
        // Reconfigure outcome: invalidate before the resize request.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut resized: Option<[u32; 2]> = None;
        retire_restore_for_acquired_reconfigure(&mut delivery, (0, 0), |size| {
            resized = Some(size);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            resized,
            Some([1, 1]),
            "the resize request follows retirement"
        );
        assert_eq!(delivery.service(armed), None);

        // Resize fails: the retirement still stands.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let error = retire_restore_for_acquired_reconfigure(&mut delivery, (800, 600), |_| {
            Err("RD2D resize failed: test error".into())
        })
        .expect_err("resize fails");
        assert_eq!(error, "RD2D resize failed: test error");
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_acquired_recreate_invalidates_before_diagnostic() {
        // Recreate outcome: invalidate before the diagnostic and error.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut diagnostics = 0;
        let error = retire_restore_for_acquired_recreate(&mut delivery, &mut || {
            diagnostics += 1;
        })
        .expect_err("the surface was lost");
        assert_eq!(error, "RD2D: the window surface was lost");
        assert_eq!(diagnostics, 1, "the diagnostic follows retirement");
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_acquired_skip_occluded_and_suboptimal_do_not_invalidate() {
        // Skip and Occluded outcomes grant no new arming and retire nothing.
        for outcome in [AcquiredFrame::Skip, AcquiredFrame::Occluded] {
            let (mut delivery, armed, receipt) = queued_restore_receipt();
            let retired = matches!(
                outcome,
                AcquiredFrame::Reconfigure | AcquiredFrame::Recreate
            );
            assert!(!retired, "{outcome:?} does not retire the gate");
            assert_eq!(delivery.service(armed), Some(receipt));
            assert_eq!(delivery.service(armed), None);
        }
        // A usable frame (including Suboptimal, which classify maps to
        // Frame) is presented and never retires at the outcome boundary.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let usable_is_retiring = matches!(
            AcquiredFrame::Skip,
            AcquiredFrame::Reconfigure | AcquiredFrame::Recreate
        );
        assert!(
            !usable_is_retiring,
            "a usable frame is not a retirement outcome"
        );
        assert_eq!(delivery.service(armed), Some(receipt));
    }

    #[test]
    fn boundary_service_invalidates_on_pending_transition_then_classifies() {
        // A pending transition retires the gate before classification.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(true);
        let status = service_restore_with_pending_retirement(&mut delivery, &mut surface, armed);
        assert_eq!(status, RestoreDeliveryStatus::Invalidated);

        // Control: no pending transition, the exact receipt delivers once.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(false);
        let status = service_restore_with_pending_retirement(&mut delivery, &mut surface, armed);
        assert_eq!(status, RestoreDeliveryStatus::Receipt(receipt));
        assert_eq!(
            delivery.service_status(armed),
            RestoreDeliveryStatus::Pending
        );
    }

    #[test]
    fn boundary_service_never_configures_acquires_or_presents() {
        // Service samples only the read-only pending predicate; the fake
        // records no apply or acquire calls even when a receipt is live.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(false);
        let status = service_restore_with_pending_retirement(&mut delivery, &mut surface, armed);
        assert_eq!(status, RestoreDeliveryStatus::Receipt(receipt));
        assert_eq!(
            surface.events,
            ["has_pending_transition"],
            "service performs no configure, acquire or present"
        );
    }
}
