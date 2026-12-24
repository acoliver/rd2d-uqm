//! Validation of a parsed script before any of it runs.

use super::assertions::validate_assertion_step;
use super::validate_keys::validate_key_step;
use super::validate_navigation::validate_navigation_step;
use super::waits::validate_wait_step;
use super::{
    Action, Budgets, MainMenuTransition, MenuKey, RootDocument, TapMenuKeyStep, ValidatedScript,
};
use crate::automation::error::AutomationError;
use crate::mainloop::restart_menu::types::RestartMenuItem;
use crate::time::counter_abi::ONE_SECOND;
use std::path::Path;

/// Validate a parsed [`RootDocument`] against every REQ-SCRIPT-002..006
/// invariant and return a [`ValidatedScript`].
///
/// Checks performed (all pure, no side effects):
/// - version == 1
/// - all three budgets strictly positive
/// - steps nonempty
/// - exactly one `finish`, and it is last
/// - counts nonnegative/representable, tap hold positive
/// - activity values fit `u16`, `equals & !mask == 0`
/// - labels nonempty and traversal-free
/// - typed main-menu transitions from existing `RestartMenuItem` names
/// - inclusive-limit static lower bound: the sum of statically required
///   admitted input callbacks and presentations fits within the declared
///   budgets (each maximum must be at least `required + 1`)
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-002..006
pub fn validate_script(
    doc: RootDocument,
    path: impl AsRef<Path>,
) -> Result<ValidatedScript, AutomationError> {
    let path_str = path.as_ref().to_string_lossy().into_owned();
    validate_document(doc, &path_str)
}

/// The schema version this build writes and validates against.
pub const CURRENT_SCHEMA_VERSION: u64 = 2;

/// The oldest schema version this build can still read.
pub const MINIMUM_SCHEMA_VERSION: u64 = 1;

/// Migrate a parsed document forward to [`CURRENT_SCHEMA_VERSION`].
///
/// A version 1 document declared no deterministic identity, so migration
/// supplies the existing automation RNG seed and
/// the fixture named by the scenario itself. That keeps every existing script
/// byte-identical on disk and behaviourally unchanged, while giving the
/// resolved scenario a complete identity to record.
///
/// Rejecting a future version is deliberate: a newer document may contain
/// steps this build cannot execute, and silently ignoring them would let a
/// run claim to have proved something it never attempted.
fn migrate_document(mut doc: RootDocument, path: &str) -> Result<RootDocument, AutomationError> {
    if doc.version < MINIMUM_SCHEMA_VERSION || doc.version > CURRENT_SCHEMA_VERSION {
        return Err(AutomationError::UnsupportedVersion {
            path: path.to_string(),
            found: doc.version.to_string(),
        });
    }
    if doc.version == 1 {
        if doc.seed.is_none() {
            doc.seed = Some(u64::from(crate::automation::coordinator::AUTOMATION_SEED));
        }
        if doc.fixture.is_none() {
            doc.fixture = Some(doc.name.clone());
        }
        doc.version = CURRENT_SCHEMA_VERSION;
    }
    // A version 2 document must state its own identity; defaulting it here
    // would make an omission indistinguishable from a deliberate zero.
    if doc.seed.is_none() {
        return Err(missing_field(path, "seed"));
    }
    if doc.fixture.as_ref().is_none_or(|f| f.trim().is_empty()) {
        return Err(missing_field(path, "fixture"));
    }
    Ok(doc)
}

fn missing_field(path: &str, field: &'static str) -> AutomationError {
    AutomationError::MissingField {
        path: path.into(),
        field,
    }
}

/// REQ-SCRIPT-004: budgets are strictly positive.
fn validate_budgets(budgets: &Budgets, path: &str) -> Result<(), AutomationError> {
    if budgets.max_input_ticks == 0 {
        return Err(AutomationError::InvalidValue {
            path: path.to_string(),
            field: "max_input_ticks",
            reason: "budget must be positive".to_string(),
        });
    }
    if budgets.max_presentations == 0 {
        return Err(AutomationError::InvalidValue {
            path: path.to_string(),
            field: "max_presentations",
            reason: "budget must be positive".to_string(),
        });
    }
    if budgets.max_wallclock_seconds == 0 {
        return Err(AutomationError::InvalidValue {
            path: path.to_string(),
            field: "max_wallclock_seconds",
            reason: "budget must be positive".to_string(),
        });
    }
    for (field, declared) in [
        ("max_startup_seconds", budgets.max_startup_seconds),
        ("max_idle_seconds", budgets.max_idle_seconds),
    ] {
        if let Some(seconds) = declared {
            if seconds == 0 {
                return Err(AutomationError::InvalidValue {
                    path: path.to_string(),
                    field,
                    reason: "budget must be positive".to_string(),
                });
            }
            if seconds > budgets.max_wallclock_seconds {
                return Err(AutomationError::InvalidValue {
                    path: path.to_string(),
                    field,
                    reason: "budget cannot outlast the wall-clock budget".to_string(),
                });
            }
        }
    }
    Ok(())
}

fn validate_document(doc: RootDocument, path: &str) -> Result<ValidatedScript, AutomationError> {
    // REQ-SCRIPT-002: closed versioned root. Every supported version is
    // migrated forward to CURRENT_SCHEMA_VERSION before validation, so the
    // rest of this function only ever sees the current shape.
    let doc = migrate_document(doc, path)?;

    // REQ-SCRIPT-002: name present (deny_unknown_fields + missing field
    // handles absence at deserialization; here we reject empty names).
    if doc.name.trim().is_empty() {
        return Err(AutomationError::InvalidValue {
            path: path.to_string(),
            field: "name",
            reason: "name must be nonempty".to_string(),
        });
    }

    validate_budgets(&doc.budgets, path)?;

    // REQ-SCRIPT-002: steps nonempty.
    if doc.steps.is_empty() {
        return Err(AutomationError::EmptySteps {
            path: path.to_string(),
        });
    }

    let steps: Vec<Action> = doc.steps;

    // Final finish semantics (REQ-SCRIPT-004).
    validate_finish_semantics(&steps, path)?;
    validate_expect_quit_placement(&steps, path)?;

    // Per-step validation.
    let mut requirements = StepRequirements::default();
    for (index, step) in steps.iter().enumerate() {
        validate_step(step, index, path, &mut requirements)?;
    }
    let StepRequirements {
        transitions,
        input_callbacks: required_input_callbacks,
        presentations: required_presentations,
    } = requirements;

    // Inclusive-limit static lower bound (REQ-SCRIPT-004, REQ-WATCH-001).
    // A maximum M admits at most M-1 callbacks; requiring N admitted callbacks
    // needs max >= N+1.
    check_static_lower_bound(
        "max_input_ticks",
        required_input_callbacks,
        doc.budgets.max_input_ticks,
        path,
    )?;
    check_static_lower_bound(
        "max_presentations",
        required_presentations,
        doc.budgets.max_presentations,
        path,
    )?;

    let seed = doc.seed.ok_or_else(|| missing_field(path, "seed"))?;
    let seed = u32::try_from(seed).map_err(|_| AutomationError::InvalidValue {
        path: path.into(),
        field: "seed",
        reason: "RNG seed must fit u32".into(),
    })?;
    let fixture = doc.fixture.ok_or_else(|| missing_field(path, "fixture"))?;
    if let Some(start_save) = &doc.start_save {
        start_save.validate(path)?;
    }
    if let Some(start_team) = &doc.start_team {
        start_team.validate(path)?;
    }
    Ok(ValidatedScript {
        name: doc.name,
        start_scene: doc.start_scene,
        budgets: doc.budgets,
        steps,
        transitions,
        seed,
        fixture,
        start_save: doc.start_save,
        start_team: doc.start_team,
        native_obligation: doc.native_obligation,
    })
}

/// Seconds the title splash waits for a key when none is pressed:
/// `WaitForAnyButton (FALSE, ONE_SECOND * 3, TRUE)` (`fmv.c:100`).
const SPLASH_WAIT_SECONDS: u64 = 3;

/// Game time units the splash waits: `ONE_SECOND * 3` (`fmv.c:100`).
pub(super) const SPLASH_WAIT_TICKS: u64 = SPLASH_WAIT_SECONDS * ONE_SECOND as u64;

/// Game time units slept per poll of the splash wait: `SleepThread
/// (ONE_SECOND / 40)` (`util.c:241`). `ONE_SECOND` is 840, so this is 21.
pub(super) const SPLASH_POLL_TICKS: u64 = ONE_SECOND as u64 / 40;

/// Automation service points the splash wait can reach, with no key pressed.
///
/// `WaitForAnyButtonUntil` (`util.c:222-249`) calls
/// `input_ffi::nested_input` once per loop pass,
/// which is one admitted input callback, and `AnyButtonPress` before the loop
/// services nothing. The loop runs while `get_time_counter () < timeOut`, and
/// pass `k` starts no earlier than `k * SPLASH_POLL_TICKS` after `timeOut` was
/// computed because each pass sleeps at least that long (`SleepThread` sleeps
/// 25 ms, which `SDLWrapper_get_time_counter` converts to exactly 21 units). Pass
/// `k` therefore runs only if `k * 21 < 2520`, which allows passes 0 to 119.
pub(super) const SPLASH_SERVICED_CALLBACKS: u64 = SPLASH_WAIT_TICKS.div_ceil(SPLASH_POLL_TICKS);

/// The restart menu's own first `DoInput` pass: `DoInput` services automation
/// (`gameinp.c:448`) before `DoRestart` runs its first-frame initialization,
/// which reports readiness (`do_restart.rs`, `process_main_menu_ready`).
const RESTART_MENU_FIRST_FRAME_CALLBACKS: u64 = 1;

/// Most admitted input callbacks between run start and restart-menu readiness
/// when no key is pressed, charged to `wait_for_main_menu_ready`.
///
/// Derived from source, not measured. The other startup steps before the
/// splash wait (`LoadKernel`, `FadeScreen` with `SleepThreadUntil`, and
/// `BackgroundInitKernel`, which only calls `UpdateInputState` and
/// `TaskSwitch`) never call an automation service point, and the first-frame
/// fade-in also uses `SleepThreadUntil`. So the total is the splash wait plus
/// the menu's first pass: 120 + 1 = 121. Cross-checks: readiness was observed
/// at input tick 112 locally and 93 hosted, and at 12 when a key skipped the
/// splash.
pub const MAIN_MENU_READY_MAX_INPUT_CALLBACKS: u64 =
    SPLASH_SERVICED_CALLBACKS + RESTART_MENU_FIRST_FRAME_CALLBACKS;

/// Admitted-callback and transition tallies accumulated across script steps.
#[derive(Default)]
pub(super) struct StepRequirements {
    pub(super) transitions: Vec<MainMenuTransition>,
    pub(super) input_callbacks: u64,
    pub(super) presentations: u64,
}

impl StepRequirements {
    pub(super) fn add_input_callbacks(
        &mut self,
        amount: u64,
        index: usize,
        path: &str,
        detail: &str,
    ) -> Result<(), AutomationError> {
        self.input_callbacks = self.input_callbacks.checked_add(amount).ok_or_else(|| {
            AutomationError::ArithmeticOverflow {
                path: path.to_string(),
                reason: format!("required input ticks overflow at step {index}{detail}"),
            }
        })?;
        Ok(())
    }

    pub(super) fn add_presentations(
        &mut self,
        amount: u64,
        index: usize,
        path: &str,
        detail: &str,
    ) -> Result<(), AutomationError> {
        self.presentations = self.presentations.checked_add(amount).ok_or_else(|| {
            AutomationError::ArithmeticOverflow {
                path: path.to_string(),
                reason: format!("required presentations overflow at step {index}{detail}"),
            }
        })?;
        Ok(())
    }

    /// Charge a bounded wait: its final tick is the base callback already
    /// charged for the step, so only the remainder is added here.
    pub(super) fn add_bounded_wait(
        &mut self,
        max_ticks: u64,
        index: usize,
        path: &str,
    ) -> Result<(), AutomationError> {
        self.add_input_callbacks(
            max_ticks.saturating_sub(1),
            index,
            path,
            &format!(": max_ticks={max_ticks}"),
        )
    }
}

/// Validate one script step and charge its admitted-callback requirements.
fn validate_step(
    step: &Action,
    index: usize,
    path: &str,
    requirements: &mut StepRequirements,
) -> Result<(), AutomationError> {
    if matches!(step, Action::WaitForMainMenuReady(_)) {
        // Readiness is a runtime observation, not a scripted callback, but the
        // splash it waits through services automation on the way.
        return requirements.add_input_callbacks(
            MAIN_MENU_READY_MAX_INPUT_CALLBACKS,
            index,
            path,
            ": wait_for_main_menu_ready",
        );
    }
    // Every other action consumes at least one admitted input callback,
    // including immediate assertions, capture arming, and the final Finish action.
    requirements.add_input_callbacks(1, index, path, "")?;
    if let Some(result) = validate_key_step(step, index, path, requirements) {
        return result;
    }
    if let Some(result) = validate_wait_step(step, index, path, requirements) {
        return result;
    }
    if let Some(result) = validate_navigation_step(step, index, path, requirements) {
        return result;
    }
    validate_assertion_step(step, index, path, requirements)
}

/// Enforce `max >= required + 1` using checked arithmetic.
fn check_static_lower_bound(
    budget_name: &str,
    required: u64,
    max: u64,
    path: &str,
) -> Result<(), AutomationError> {
    let needed = required
        .checked_add(1)
        .ok_or_else(|| AutomationError::ArithmeticOverflow {
            path: path.to_string(),
            reason: format!("required {budget_name} + 1 overflow"),
        })?;
    if max < needed {
        // Find the offending step index for a precise message by reporting
        // the aggregate; the per-step contributions are already validated.
        return Err(AutomationError::InsufficientBudget {
            path: path.to_string(),
            step: 0,
            reason: format!(
                "{budget_name}={max} admits at most {} callbacks but the script statically requires {required} admitted (need at least {needed})",
                max.saturating_sub(1)
            ),
        });
    }
    Ok(())
}

/// Validate final-`finish` semantics: exactly one finish, and it is last.
fn validate_finish_semantics(steps: &[Action], path: &str) -> Result<(), AutomationError> {
    let finish_count = steps.iter().filter(|a| matches!(a, Action::Finish)).count();
    if finish_count == 0 {
        return Err(AutomationError::FinishSemantics {
            path: path.to_string(),
            reason: "script must contain exactly one final 'finish' step, found none".to_string(),
        });
    }
    if finish_count > 1 {
        return Err(AutomationError::FinishSemantics {
            path: path.to_string(),
            reason: format!("script must contain exactly one 'finish' step, found {finish_count}"),
        });
    }
    // Exactly one: it must be last. `steps` is guaranteed nonempty because
    // empty steps were rejected above, but guard defensively rather than
    // panicking.
    let is_last_finish = steps
        .last()
        .map(|last| matches!(last, Action::Finish))
        .unwrap_or(false);
    if !is_last_finish {
        return Err(AutomationError::FinishSemantics {
            path: path.to_string(),
            reason: "'finish' must be the last step".to_string(),
        });
    }
    Ok(())
}

/// `expect_quit` is only meaningful as the quit selection's outcome: it follows
/// a `select` tap and is followed directly by `finish`.
fn validate_expect_quit_placement(steps: &[Action], path: &str) -> Result<(), AutomationError> {
    for (index, step) in steps.iter().enumerate() {
        if !matches!(step, Action::ExpectQuit(_)) {
            continue;
        }
        let after_select = index
            .checked_sub(1)
            .and_then(|previous| steps.get(previous))
            .is_some_and(|previous| {
                matches!(
                    previous,
                    Action::TapMenuKey(TapMenuKeyStep {
                        key: MenuKey::Select,
                        ..
                    })
                )
            });
        let before_finish = matches!(steps.get(index + 1), Some(Action::Finish));
        if !after_select || !before_finish {
            return Err(AutomationError::step(
                path,
                index,
                "expect_quit must directly follow a tap_menu_key select and directly precede finish",
            ));
        }
    }
    Ok(())
}

/// Parse a `RestartMenuItem` from its canonical name, rejecting unknown
/// stringly-typed values and raw indices.
pub(super) fn parse_menu_item(
    name: &str,
    step: usize,
    path: &str,
) -> Result<RestartMenuItem, AutomationError> {
    match name {
        "NewGame" => Ok(RestartMenuItem::NewGame),
        "LoadGame" => Ok(RestartMenuItem::LoadGame),
        "SuperMelee" => Ok(RestartMenuItem::SuperMelee),
        "Setup" => Ok(RestartMenuItem::Setup),
        "Quit" => Ok(RestartMenuItem::Quit),
        other => Err(AutomationError::step(
            path,
            step,
            format!(
                "assert_main_menu_transition: unknown menu item '{other}'; expected one of: NewGame, LoadGame, SuperMelee, Setup, Quit"
            ),
        )),
    }
}
