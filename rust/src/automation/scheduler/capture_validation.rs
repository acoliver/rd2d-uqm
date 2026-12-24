//  Capture generation model (execution-contract §2.4)
// ===========================================================================

/// A nonzero capture generation. `0` means "no capture requested".
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CaptureGeneration(pub u64);

impl CaptureGeneration {
    /// `true` if this generation is armed (nonzero).
    #[must_use]
    pub const fn is_armed(self) -> bool {
        self.0 != 0
    }

    /// Reserve the next nonzero generation using checked add.
    ///
    /// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
    /// @requirement REQ-SCHED-001, REQ-SCHED-003
    #[must_use]
    pub fn next(self) -> Option<CaptureGeneration> {
        self.0.checked_add(1).map(CaptureGeneration)
    }
}

/// Result of validating a capture completion against the pending request.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureValidation {
    /// Generation matches — completion allowed.
    Match,
    /// Generation is zero — no capture was armed.
    Zero,
    /// Generation is stale — it is less than the pending request.
    Stale,
    /// Generation is a duplicate — it equals an already-completed request.
    Duplicate,
    /// Generation is in the future — it exceeds the pending request.
    Future,
}

/// Validate a capture completion against pending metadata.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[must_use]
pub fn validate_capture_completion(
    pending: CaptureGeneration,
    completed: CaptureGeneration,
    already_completed: bool,
) -> CaptureValidation {
    if completed.0 == 0 {
        return CaptureValidation::Zero;
    }
    if already_completed {
        return CaptureValidation::Duplicate;
    }
    if !pending.is_armed() {
        // Nothing pending — any nonzero is stale (nothing to complete).
        return CaptureValidation::Stale;
    }
    match completed.0.cmp(&pending.0) {
        std::cmp::Ordering::Equal => CaptureValidation::Match,
        std::cmp::Ordering::Less => CaptureValidation::Stale,
        std::cmp::Ordering::Greater => CaptureValidation::Future,
    }
}
