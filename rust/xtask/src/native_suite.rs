//! Source-only admission for the native autoplay suite.

mod diagnostics;
mod finish;
mod gallery;
mod journal;
mod offline;
mod recovery;
mod shared;
mod teardown;
mod transition;
use diagnostics::reserve_suite_diagnostics;
use gallery::{gallery_html, gallery_images};
use journal::{validate_outcome, validate_retained_journal, validate_retained_scenarios};
pub use offline::validate_accounting;
use recovery::recover_interrupted_with;
pub use shared::shared_members;
use teardown::validate_teardown;
use transition::validate_transition;

use crate::native_config::{Scenario, SCRIPT_LIMIT_BYTES};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uqm_rust::automation::{parse_script, validate_script, Budgets};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptAdmission {
    pub script: Scenario,
    pub budgets: Budgets,
    /// The script's own resolved seed. Recorded, never chosen here.
    pub seed: u32,
    pub action_count: usize,
    pub capture_count: usize,
    pub outer_child_timeout_ms: u64,
    pub outer_child_kill_grace_ms: u64,
}

pub fn admit_script(root: &Path, scenario: &Scenario) -> Result<ScriptAdmission, String> {
    uqm_rust::automation::native_addons::members(&scenario.addons)?;
    let path = root.join(&scenario.path);
    let bytes = crate::read_regular_file_bounded(&path, SCRIPT_LIMIT_BYTES)?;
    let document = parse_script(&bytes, &path).map_err(|error| error.to_string())?;
    let script = validate_script(document, &path).map_err(|error| error.to_string())?;
    if let Some(start_save) = script.start_save() {
        crate::native_save::verify_start_save(root, &scenario.path, start_save)?;
    }
    let runtime = scenario.runtime_contract();
    runtime.admit(&script)?;
    let script_budgets = script.budgets();
    // The script watchdog and ChildSession supervisor run concurrently. Neither
    // promises a minimum runtime; expiry of either fails the entire scenario.
    // Observer operations occur inside the child's lifetime, not after it.
    Ok(ScriptAdmission {
        script: scenario.clone(),
        budgets: script_budgets,
        seed: script.seed(),
        action_count: script.steps().len(),
        capture_count: script
            .steps()
            .iter()
            .filter(|action| matches!(action, uqm_rust::automation::Action::Capture(_)))
            .count(),
        outer_child_timeout_ms: runtime.outer_child_timeout_ms,
        outer_child_kill_grace_ms: runtime.outer_child_kill_grace_ms,
    })
}

/// Inspect the entire requested set before building or spawning any game.
pub fn preflight(root: &Path, selected: &[Scenario]) -> Result<Vec<ScriptAdmission>, String> {
    let mut admissions = Vec::new();
    let mut failures = Vec::new();
    for scenario in selected {
        match admit_script(root, scenario) {
            Ok(admission) => admissions.push(admission),
            Err(error) => failures.push(format!("{}: {error}", scenario.path)),
        }
    }
    if selected.is_empty() {
        failures.push("native suite selection is empty".into());
    }
    if !failures.is_empty() {
        return Err(format!(
            "native suite source preflight failed before build/launch:\n{}",
            failures.join("\n")
        ));
    }
    Ok(admissions)
}

/// Claim a suite root the caller named rather than one the environment did.
///
/// The CI route binds the root through the environment; the runner command
/// binds it through `--artifacts`. Both reach the same accounting, so a locally
/// produced bundle has the layout the offline validator already understands.
///
/// A root that already holds a journal belongs to a run that got there first.
/// Starting again over it would either lose that run's evidence or, with the
/// root refused for being non-empty, leave an unreadable half-bundle behind and
/// say nothing about why. So an unfinished journal is finalized into the
/// failure bundle its own run never reached, and this returns that outcome
/// instead of a fresh suite.
pub fn from_request(
    evidence_root: Option<&Path>,
    selected: &[Scenario],
) -> Result<Option<SuiteAccounting>, String> {
    let Some(root) = evidence_root else {
        return Ok(None);
    };
    let limits = crate::native_config::runtime_contract().inventory_limits;
    if let Some(status) = retained_status(root)? {
        if status.finalized {
            return Err(format!(
                "native suite root {} already holds a finalized run; a new run needs its own root",
                root.display()
            ));
        }
        let recovered = recover_interrupted(root, selected, limits)?;
        return Err(format!(
            "native suite root {} held an interrupted run, recovered as a failure bundle rather than restarted: {}",
            root.display(),
            recovered
                .first_failure
                .map_or_else(|| "no recorded failure".into(), |failure| failure.detail)
        ));
    }
    SuiteAccounting::create_with_limits(root, selected, limits).map(Some)
}

/// The journal state a previous run left in `root`, if it left one.
///
/// The status document is published with the suite's first transition, before
/// any child runs, so its presence is what separates a root some run already
/// claimed from a root that merely has something else in it.
fn retained_status(root: &Path) -> Result<Option<SuiteManifest>, String> {
    let bytes = match crate::evidence::read_regular_relative(root, "suite-status.json") {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("read retained suite status: {error}")),
    };
    let status: SuiteManifest = serde_json::from_slice(&bytes)
        .map_err(|error| format!("parse retained suite status: {error}"))?;
    let selected: Vec<_> = status
        .scenarios
        .iter()
        .map(|row| row.script.clone())
        .collect();
    if status.finalized && validate_accounting(root, &selected).is_ok() {
        return Ok(Some(status));
    }
    let intent =
        match crate::evidence::read_regular_relative(root, "suite-finalization-intent.json") {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !status.finalized => None,
            Err(error) => {
                return Err(format!(
                    "incomplete finalization has no recovery intent: {error}"
                ));
            }
        };
    if let Some(intent) = intent {
        let prior: SuiteManifest =
            serde_json::from_slice(&intent).map_err(|error| error.to_string())?;
        let prior_event = crate::evidence::read_regular_relative(
            root,
            &format!("suite-events/{:06}.json", prior.sequence),
        )
        .map_err(|error| error.to_string())?;
        if prior_event != intent
            || prior.finalized
            || prior.request != status.request
            || if status.finalized {
                prior.sequence.checked_add(1) != Some(status.sequence)
            } else {
                prior != status
            }
        {
            return Err("finalization recovery intent contradicts the journal".into());
        }
        return Ok(Some(prior));
    }
    Ok(Some(status))
}

/// Finalize the journal an interrupted run left behind.
///
/// An interrupted run publishes its last transition and then stops, so its
/// journal is intact but carries no manifest, index or catalog and no offline
/// reader will accept it. Recovery rebinds that journal to the same selection,
/// records the interruption against whichever row was active, and publishes the
/// failure bundle the run never reached. The interrupted attempt keeps the
/// duration the journal already recorded: it was measured by a process that no
/// longer exists, and this one cannot measure it after the fact.
pub fn recover_interrupted(
    root: &Path,
    selected: &[Scenario],
    limits: uqm_rust::automation::native_window::NativeInventoryLimits,
) -> Result<SuiteManifest, String> {
    recover_interrupted_with(root, selected, limits, |_| Ok(()))
}

/// Preserve the execution error even if publication also fails.
pub fn conclude(
    suite: &mut SuiteAccounting,
    result: Result<(), String>,
    phase: SuitePhase,
) -> Result<(), String> {
    let publication = (|| {
        if let Err(detail) = &result {
            let active = suite
                .manifest
                .scenarios
                .iter()
                .position(|row| matches!(row.state, ScenarioState::Attempted));
            suite.fail(phase, active, detail.clone())?;
        }
        suite.finish()?;
        let selected = suite
            .manifest
            .scenarios
            .iter()
            .map(|row| row.script.clone())
            .collect::<Vec<_>>();
        validate_accounting(&suite.root, &selected)?;
        println!(
            "native suite index: {}",
            suite.root.join("suite-index.json").display()
        );
        Ok(())
    })();
    match (result, publication) {
        (Err(original), Err(publication)) => {
            Err(format!("{original}; suite publication: {publication}"))
        }
        (Err(original), Ok(())) => Err(original),
        (Ok(()), publication) => publication,
    }
}

/// The phase that first prevented the exact requested suite from completing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuitePhase {
    Preflight,
    Build,
    Execute,
    Validate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScenarioState {
    NotRun,
    Attempted,
    Completed {
        manifest: uqm_rust::automation::NativeRetainedInput,
    },
    Failed {
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioAccounting {
    pub script: Scenario,
    pub directory: String,
    pub state: ScenarioState,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuiteFailure {
    pub phase: SuitePhase,
    pub scenario: Option<usize>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuiteManifest {
    pub schema: String,
    pub sequence: u64,
    pub request: uqm_rust::automation::NativeRetainedInput,
    pub scenarios: Vec<ScenarioAccounting>,
    pub first_failure: Option<SuiteFailure>,
    pub elapsed_ms: u64,
    pub finalized: bool,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SuiteIndex {
    schema: String,
    passed: bool,
    files: Vec<uqm_rust::automation::NativeRetainedInput>,
}
/// The suite-owned teardown receipt every finalized bundle carries.
pub const TEARDOWN_RELATIVE: &str = "suite-teardown.json";

const TEARDOWN_SCHEMA: &str = "uqm-native-suite-teardown-v1";

/// How much of a faulted child's captured output is retained per stream.
///
/// The supervisor already bounds what it reads; this bounds what the bundle
/// keeps, so 32 faulted scenarios cannot spend the whole artifact budget on
/// logs. The receipt records the full observed length beside the retained one,
/// so a truncated log is visibly truncated rather than quietly short.
const FAULT_LOG_LIMIT: u64 = 64 * 1024;

/// The marker the neutral supervision fields carry when no child was spawned.
const NOT_LAUNCHED: &str = "not-launched";

/// What the controller observed when the scenario's child returned.
///
/// This is the controller's own account of the child process, separate from
/// the manifest the child writes for itself. A child that dies before it can
/// write anything still leaves one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultClass {
    /// The attempt failed before any child process existed.
    NotLaunched,
    /// The child ran to completion under supervision and exited zero.
    Completed,
    /// The child exited nonzero.
    Exit,
    /// The child was terminated by a signal it did not choose.
    Signal,
    /// The child exceeded its authorized timeout and was terminated.
    Timeout,
    /// The child exceeded an authorized output limit and was terminated.
    OutputLimit,
    /// The child left descendants in the process group the controller owns.
    EscapedDescendants,
    /// The child could not be started at all.
    LaunchFailed,
    /// Supervision itself failed, so the child's outcome is not established.
    SupervisionFailed,
}

/// The controller's account of one supervised scenario child.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerSupervision {
    pub class: FaultClass,
    /// The first contract the child broke, or a statement that it broke none.
    pub detail: String,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub termination_reason: String,
    pub termination_signal: String,
    pub process_group_cleanup: String,
    pub pipe_cleanup: String,
    /// The descendants the controller found still owning the group, if any.
    pub descendant_survivors: Option<String>,
    pub stdout_bytes_seen: u64,
    pub stderr_bytes_seen: u64,
    /// Bounded retained diagnostics, present when the child did not complete.
    pub stdout_log: Option<uqm_rust::automation::NativeRetainedInput>,
    pub stderr_log: Option<uqm_rust::automation::NativeRetainedInput>,
}

impl ControllerSupervision {
    /// The neutral row for an attempt that failed before any child existed.
    pub fn not_launched(detail: String) -> Self {
        Self {
            class: FaultClass::NotLaunched,
            detail,
            exit_code: None,
            signal: None,
            timed_out: false,
            termination_reason: NOT_LAUNCHED.into(),
            termination_signal: NOT_LAUNCHED.into(),
            process_group_cleanup: NOT_LAUNCHED.into(),
            pipe_cleanup: NOT_LAUNCHED.into(),
            descendant_survivors: None,
            stdout_bytes_seen: 0,
            stderr_bytes_seen: 0,
            stdout_log: None,
            stderr_log: None,
        }
    }

    /// Whether this row leaves no process state behind.
    ///
    /// A fault is not a dirty teardown. A child that timed out, was signalled
    /// or exited nonzero still leaves the host clean when its process group was
    /// verified empty and its pipes were drained. Only a surviving descendant,
    /// an unverified group or an undrained pipe makes this false.
    #[must_use]
    pub fn process_state_clear(&self) -> bool {
        if self.class == FaultClass::NotLaunched {
            return true;
        }
        self.descendant_survivors.is_none()
            && self.pipe_cleanup == "complete"
            && self.process_group_cleanup == "verified-empty"
    }
}

/// One selected scenario's teardown row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeardownRow {
    pub scenario: usize,
    pub directory: String,
    pub script: Scenario,
    /// Absent when this process did not supervise a child for the row, which
    /// is either because none was ever attempted or because the attempt
    /// belonged to a process that no longer exists.
    pub supervision: Option<ControllerSupervision>,
}

/// What the suite can say about the process state it leaves behind.
///
/// This receipt covers the controller's own children. It does not speak for
/// host state the controller never owned, and it says so rather than implying
/// a wider guarantee than it can support.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuiteTeardown {
    pub schema: String,
    /// True only when every attempted row was supervised by this process and
    /// each one left its process group verified empty with its pipes drained.
    pub process_state_clear: bool,
    pub scope: String,
    pub scenarios: Vec<TeardownRow>,
}

impl SuiteTeardown {
    const SCOPE: &'static str =
        "the controller's own scenario children: process-group emptiness, pipe drain and \
         escaped-descendant observation. It does not attest to host state this controller never \
         owned, and an attempt supervised by a process that no longer exists is never claimed as \
         clear.";

    fn build(manifest: &SuiteManifest, rows: &[Option<ControllerSupervision>]) -> Self {
        let scenarios: Vec<TeardownRow> = manifest
            .scenarios
            .iter()
            .enumerate()
            .map(|(scenario, row)| TeardownRow {
                scenario,
                directory: row.directory.clone(),
                script: row.script.clone(),
                supervision: rows.get(scenario).cloned().flatten(),
            })
            .collect();
        Self {
            schema: TEARDOWN_SCHEMA.into(),
            process_state_clear: derive_process_state_clear(manifest, &scenarios),
            scope: Self::SCOPE.into(),
            scenarios,
        }
    }
}

/// Whether the controller can honestly claim it left no process state.
///
/// An attempted row with no supervision is not clear: the process that would
/// have observed the teardown is gone, and this one cannot observe it after
/// the fact. A row that was never attempted created no process state at all.
fn derive_process_state_clear(manifest: &SuiteManifest, rows: &[TeardownRow]) -> bool {
    manifest.scenarios.len() == rows.len()
        && manifest.scenarios.iter().zip(rows).all(|(state, row)| {
            match (&state.state, &row.supervision) {
                (ScenarioState::NotRun, None) => true,
                (_, Some(supervision)) => supervision.process_state_clear(),
                (_, None) => false,
            }
        })
}

/// The checked teardown receipt of a finalized bundle, for reporting.
pub fn read_teardown(bundle: &Path, manifest: &SuiteManifest) -> Result<SuiteTeardown, String> {
    let snapshot = crate::evidence::EvidenceReader::open_native(bundle)
        .map_err(|error| format!("open native suite {}: {error}", bundle.display()))?;
    validate_teardown(&snapshot, manifest)
}

/// Durable serial accounting. Every transition is published before the next child action.
pub struct SuiteAccounting {
    root: std::path::PathBuf,
    publisher: crate::evidence::EvidencePublisher,
    manifest: SuiteManifest,
    started: std::time::Instant,
    /// Elapsed time this process did not measure, carried from a journal it
    /// took over. Suite duration has to keep rising across the handover, and
    /// the earlier run's clock is gone with the process that read it.
    carried_ms: u64,
    member_started: Option<std::time::Instant>,
    budget: uqm_rust::automation::native_artifacts::ArtifactBudget,
    diagnostics: std::collections::BTreeMap<String, u64>,
    /// The controller's account of each scenario child it supervised. A slot
    /// stays empty when this process never supervised a child for that row.
    teardown: Vec<Option<ControllerSupervision>>,
}

impl SuiteAccounting {
    #[cfg(test)]
    pub fn create(root: &Path, selected: &[Scenario]) -> Result<Self, String> {
        Self::create_with_limits(
            root,
            selected,
            crate::native_config::runtime_contract().inventory_limits,
        )
    }

    pub fn create_with_limits(
        root: &Path,
        selected: &[Scenario],
        limits: uqm_rust::automation::native_window::NativeInventoryLimits,
    ) -> Result<Self, String> {
        let scenarios = selected
            .iter()
            .enumerate()
            .map(|(index, script)| ScenarioAccounting {
                script: script.clone(),
                directory: format!("scenarios/{index:04}"),
                state: ScenarioState::NotRun,
                elapsed_ms: 0,
            })
            .collect::<Vec<_>>();
        if selected.is_empty()
            || selected
                .iter()
                .map(|script| &script.path)
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != selected.len()
        {
            return Err("native suite selection must be nonempty and unique".into());
        }
        match std::fs::create_dir(root) {
            Ok(()) => {}
            Err(error) => return Err(format!("create native suite root: {error}")),
        }
        let publisher =
            crate::evidence::EvidencePublisher::open(root).map_err(|error| error.to_string())?;
        if !crate::evidence::inventory(root)
            .map_err(|error| error.to_string())?
            .is_empty()
            || std::fs::read_dir(root)
                .map_err(|error| error.to_string())?
                .next()
                .is_some()
        {
            return Err("native suite root must be empty".into());
        }
        let request = serde_json::to_vec_pretty(selected).map_err(|error| error.to_string())?;
        let budget = uqm_rust::automation::native_artifacts::ArtifactBudget::new(limits);
        budget.reserve("suite-request.json", request.len() as u64)?;
        budget.reserve_directory("scenarios")?;
        let diagnostics =
            reserve_suite_diagnostics(&budget, limits, selected.len(), request.len())?;
        publisher
            .create("suite-request.json", &request)
            .map_err(|error| error.to_string())?;
        std::fs::create_dir(root.join("scenarios")).map_err(|error| error.to_string())?;
        let mut suite = Self {
            root: root.to_path_buf(),
            publisher,
            manifest: SuiteManifest {
                schema: "uqm-native-suite-v1".into(),
                sequence: 0,
                request: crate::retained_identity("suite-request.json", &request),
                scenarios,
                first_failure: None,
                elapsed_ms: 0,
                finalized: false,
                passed: false,
            },
            started: std::time::Instant::now(),
            carried_ms: 0,
            member_started: None,
            budget,
            diagnostics,
            teardown: vec![None; selected.len()],
        };
        suite.persist()?;
        Ok(suite)
    }

    pub fn shared_budget(&self) -> uqm_rust::automation::native_artifacts::ArtifactBudget {
        self.budget.clone()
    }

    /// Record what the controller observed of one scenario child.
    ///
    /// `stdout` and `stderr` are the child's captured streams. They are
    /// retained, bounded, only when the child did not complete: a successful
    /// child already published its own bundle, and a faulted one may have
    /// published nothing at all, which is exactly when its output is the only
    /// diagnostic left.
    pub fn record_supervision(
        &mut self,
        index: usize,
        mut supervision: ControllerSupervision,
        stdout: &[u8],
        stderr: &[u8],
    ) -> Result<(), String> {
        if !matches!(
            self.manifest.scenarios.get(index).map(|row| &row.state),
            Some(ScenarioState::Attempted)
        ) {
            return Err("controller supervision belongs to the live attempt".into());
        }
        if self.teardown[index].is_some() {
            return Err("controller supervision was already recorded for this attempt".into());
        }
        if supervision.class != FaultClass::Completed
            && supervision.class != FaultClass::NotLaunched
        {
            supervision.stdout_log = self.retain_fault_log(index, "stdout", stdout)?;
            supervision.stderr_log = self.retain_fault_log(index, "stderr", stderr)?;
        }
        if !supervision.self_consistent() {
            return Err(format!(
                "controller supervision for scenario {index} contradicts the fault class it \
                 declares: {supervision:?}"
            ));
        }
        self.teardown[index] = Some(supervision);
        Ok(())
    }

    pub fn retain_gpu_diagnostics(
        &self,
        index: usize,
        report: &crate::native_gpu::Report,
    ) -> Result<(), String> {
        for (name, text) in [
            ("gpu-errors.log", &report.errors),
            ("gpu-collection.log", &report.status),
        ] {
            self.publish(
                &format!("scenario-diagnostics/{index:04}/{name}"),
                text.as_bytes(),
            )
            .map_err(|error| format!("publish GPU diagnostics: {error}"))?;
        }
        Ok(())
    }

    fn retain_fault_log(
        &self,
        index: usize,
        stream: &str,
        bytes: &[u8],
    ) -> Result<Option<uqm_rust::automation::NativeRetainedInput>, String> {
        if bytes.is_empty() {
            return Ok(None);
        }
        let relative = fault_log_relative(index, stream);
        let bound = usize::try_from(FAULT_LOG_LIMIT).map_err(|error| error.to_string())?;
        let retained = &bytes[..bytes.len().min(bound)];
        self.publish(&relative, retained)
            .map_err(|error| format!("publish {relative}: {error}"))?;
        Ok(Some(crate::retained_identity(&relative, retained)))
    }

    fn publish(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        let bound = self
            .diagnostics
            .get(name)
            .ok_or_else(|| std::io::Error::other("unreserved suite diagnostic"))?;
        if bytes.len() as u64 > *bound {
            return Err(std::io::Error::other(
                "suite diagnostic exceeded reservation",
            ));
        }
        if name == "suite-status.json" {
            self.publisher.replace(name, bytes)
        } else {
            self.publisher.create(name, bytes)
        }
    }

    pub fn scenario_allowance(
        &self,
        index: usize,
    ) -> Result<uqm_rust::automation::native_window::NativeInventoryLimits, String> {
        let row = self
            .manifest
            .scenarios
            .get(index)
            .ok_or("scenario outside selection")?;
        if !matches!(row.state, ScenarioState::Attempted) {
            return Err("allowance requires the current serial attempt".into());
        }
        let mut limits = self.budget.remaining()?;
        limits.member_bytes = limits.member_bytes.min(limits.aggregate_bytes);
        let prefix = row.directory.len() as u64 + 1;
        limits.path_bytes = limits
            .path_bytes
            .checked_sub(prefix as u32)
            .ok_or("suite path capacity exhausted")?;
        limits.aggregate_path_bytes = limits
            .aggregate_path_bytes
            .checked_sub(prefix * u64::from(limits.member_count))
            .ok_or("suite path capacity exhausted")?;
        if !limits.is_valid() {
            return Err("suite evidence capacity exhausted before launch".into());
        }
        Ok(limits)
    }

    pub fn account_scenario(&self, index: usize) -> Result<(), String> {
        let directory = self.directory(index)?;
        match std::fs::symlink_metadata(&directory) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Ok(metadata) if metadata.is_dir() => {}
            _ => return Err("scenario output is not a readable directory".into()),
        }
        let mut pending = vec![directory];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
                let path = entry.map_err(|error| error.to_string())?.path();
                let metadata =
                    std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
                let relative = path
                    .strip_prefix(&self.root)
                    .map_err(|error| error.to_string())?
                    .to_str()
                    .ok_or("non-UTF8 scenario output")?;
                if metadata.is_dir() {
                    self.budget.reserve_directory(relative)?;
                    pending.push(path);
                } else if metadata.is_file() {
                    self.budget.reserve(relative, metadata.len())?;
                } else {
                    return Err("scenario output contains a nonregular member".into());
                }
            }
        }
        Ok(())
    }

    fn persist(&mut self) -> Result<(), String> {
        self.persist_with(|_| Ok(()))
    }

    fn persist_with(
        &mut self,
        mut published: impl FnMut(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        self.manifest.elapsed_ms = self
            .carried_ms
            .checked_add(millis(self.started.elapsed())?)
            .ok_or("native suite elapsed milliseconds overflow")?;
        let bytes = serde_json::to_vec_pretty(&self.manifest).map_err(|error| error.to_string())?;
        self.publish(
            &format!("suite-events/{:06}.json", self.manifest.sequence),
            &bytes,
        )
        .map_err(|error| error.to_string())?;
        published("suite-final-event")?;
        self.publish("suite-status.json", &bytes)
            .map_err(|error| error.to_string())?;
        published("suite-status.json")?;
        self.manifest.sequence = self
            .manifest
            .sequence
            .checked_add(1)
            .ok_or("suite sequence overflow")?;
        Ok(())
    }

    pub fn directory(&self, index: usize) -> Result<std::path::PathBuf, String> {
        self.manifest
            .scenarios
            .get(index)
            .map(|row| self.root.join(&row.directory))
            .ok_or_else(|| "native suite scenario index is outside selection".into())
    }

    pub fn begin(&mut self, index: usize) -> Result<(), String> {
        if self.manifest.finalized
            || self.manifest.first_failure.is_some()
            || self
                .manifest
                .scenarios
                .iter()
                .position(|row| !matches!(row.state, ScenarioState::Completed { .. }))
                != Some(index)
            || !matches!(self.manifest.scenarios[index].state, ScenarioState::NotRun)
        {
            return Err("native suite attempt violates serial selection order".into());
        }
        self.budget
            .reserve_directory(&self.manifest.scenarios[index].directory)?;
        self.manifest.scenarios[index].state = ScenarioState::Attempted;
        self.member_started = Some(std::time::Instant::now());
        self.persist()
    }

    pub fn complete(&mut self, index: usize) -> Result<(), String> {
        let row = self
            .manifest
            .scenarios
            .get(index)
            .ok_or("scenario is outside selection")?;
        if self.manifest.finalized
            || self.manifest.first_failure.is_some()
            || !matches!(row.state, ScenarioState::Attempted)
        {
            return Err("native suite completion requires a live attempt".into());
        }
        let relative = format!("{}/native-acceptance.json", row.directory);
        let bytes = crate::evidence::read_regular_relative(&self.root, &relative)
            .map_err(|error| error.to_string())?;
        let proof: uqm_rust::automation::NativeAcceptanceManifest = serde_json::from_slice(&bytes)
            .map_err(|error| format!("parse native scenario proof: {error}"))?;
        row.script.validate_proof(&proof.script, &proof.command)?;
        uqm_rust::automation::validate_native_acceptance_bundle(&self.directory(index)?, &proof)
            .map_err(|error| format!("validate native scenario proof: {error:?}"))?;
        self.manifest.scenarios[index].elapsed_ms = millis(
            self.member_started
                .ok_or("missing scenario start")?
                .elapsed(),
        )?;
        self.manifest.scenarios[index].state = ScenarioState::Completed {
            manifest: crate::retained_identity(&relative, &bytes),
        };
        self.member_started = None;
        self.persist()
    }

    pub fn fail(
        &mut self,
        phase: SuitePhase,
        scenario: Option<usize>,
        detail: String,
    ) -> Result<(), String> {
        self.record_failure(phase, scenario, detail, None)
    }

    /// `retained_elapsed_ms` is the duration to record for the failed row when
    /// this process did not measure the attempt. Only recovery of an
    /// interrupted journal is in that position: the attempt began in a process
    /// that no longer exists, so its duration is whatever that process recorded
    /// rather than something this one can invent.
    fn record_failure(
        &mut self,
        phase: SuitePhase,
        scenario: Option<usize>,
        detail: String,
        retained_elapsed_ms: Option<u64>,
    ) -> Result<(), String> {
        if self.manifest.finalized || self.manifest.first_failure.is_some() || detail.is_empty() {
            return Err("native suite failure must identify its first contract".into());
        }
        if let Some(index) = scenario {
            let elapsed_ms = match retained_elapsed_ms {
                Some(retained) => retained,
                None => millis(
                    self.member_started
                        .ok_or("missing scenario start")?
                        .elapsed(),
                )?,
            };
            let row = self
                .manifest
                .scenarios
                .get_mut(index)
                .ok_or("failed scenario is outside selection")?;
            if !matches!(row.state, ScenarioState::Attempted) {
                return Err("native suite failed row must have been attempted".into());
            }
            row.state = ScenarioState::Failed {
                detail: detail.clone(),
            };
            row.elapsed_ms = elapsed_ms;
            self.member_started = None;
        } else if self.member_started.is_some() {
            return Err("active attempt requires a scenario-bound failure".into());
        }
        self.manifest.first_failure = Some(SuiteFailure {
            phase,
            scenario,
            detail,
        });
        self.persist()
    }

    pub fn finish(&mut self) -> Result<(), String> {
        self.finish_with(|_| Ok(()))
    }
}

/// Where a faulted child's bounded captured stream is retained.
///
/// This lives outside `scenarios/`, because a scenario directory's inventory
/// is bound to the manifest the child published for itself; adding controller
/// output to it would invalidate the child's own proof.
fn fault_log_relative(scenario: usize, stream: &str) -> String {
    format!("suite-faults/{scenario:04}.{stream}.log")
}

fn millis(duration: std::time::Duration) -> Result<u64, String> {
    u64::try_from(duration.as_millis())
        .map_err(|_| "native suite elapsed milliseconds overflow".into())
}

fn inventory(root: &Path) -> Result<Vec<uqm_rust::automation::NativeRetainedInput>, String> {
    Ok(crate::evidence::inventory(root)
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|file| file.relative_path != "suite-index.json")
        .cloned()
        .collect())
}

#[cfg(test)]
mod accounting_tests;
#[cfg(test)]
mod finalization_regressions;
#[cfg(test)]
mod journal_regressions;
#[cfg(test)]
mod teardown_regressions;
