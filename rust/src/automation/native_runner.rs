mod directories;
mod dispatch;
mod observe;
#[cfg(any(target_os = "linux", test))]
mod x11;
#[cfg(any(target_os = "linux", test))]
mod x11_finish;
#[cfg(any(target_os = "linux", test))]
mod x11_launch;
#[cfg(any(target_os = "linux", test))]
mod x11_receipt;
#[cfg(any(target_os = "linux", test))]
mod x11_setup;
#[cfg(target_os = "linux")]
mod x11_supervise;
#[cfg(any(target_os = "linux", test))]
mod x11_transaction;
use super::native_addons;
use directories::{create_run_directories, RunDirectories};

use super::native_capture::{normalize_native_capture, validate_playable_screenshot_difference};
use super::native_capture_retry::{
    capture_with_bounded_retry, CaptureAttemptRecord, CaptureAttemptSource,
};
use super::native_trace_cursor::{PrefixClaim, PrefixError};
#[cfg(test)]
use crate::automation::command_executable_digest;
#[cfg(test)]
use crate::automation::native_window::NativeInventoryLimits;
use crate::automation::native_window::{
    native_window_trace_semantic_snapshot, NativeAcceptanceFailureContract, NativeAcceptancePolicy,
    NativeWindowRuntimeContract,
};
use crate::automation::{
    capture_native_window, native_acceptance_failure_inventory, native_acceptance_inventory,
    observe_native_window, parse_script, validate_native_acceptance_bundle,
    validate_native_acceptance_failure_bundle, validate_native_acceptance_setup_failure_bundle,
    validate_script, ChildSession, ChildSessionConfig, ChildSessionError, ChildSessionFailure,
    ChildSessionReceipt, NativeAcceptanceFailureManifest, NativeAcceptanceManifest,
    NativeAcceptanceSetupFailureContract, NativeAcceptanceSetupFailureManifest,
    NativeChildCleanupReceipt, NativeExecutionIdentity, NativeLinkedBuildReceipt,
    NativeProcessIdentity, NativeRetainedInput, NativeScreenshot, NativeScreenshotStage,
    NativeWindowAck, NativeWindowAckPublisher, NativeWindowBinding, NativeWindowBounds,
    NativeWindowChildState, NativeWindowConfigFile, NativeWindowObservation,
    NativeWindowObserverError, NativeWindowProof, NativeWindowPublication, NativeWindowStateReader,
    ObservedNativeWindow, ProcessIdentity, TraceRecord, NATIVE_ACCEPTANCE_FAILURE_SCHEMA,
    NATIVE_ACCEPTANCE_SCHEMA, NATIVE_ACCEPTANCE_SETUP_FAILURE_SCHEMA,
    NATIVE_LINKED_BUILD_RECEIPT_SCHEMA, NATIVE_WINDOW_ACK_SCHEMA, NATIVE_WINDOW_CONFIG_SCHEMA,
};
use crate::mainloop::options::{DEFAULT_RESOLUTION_HEIGHT, DEFAULT_RESOLUTION_WIDTH};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use uqm_platform::os as sys;

const NATIVE_OBSERVER_HELPER_SCHEMA: &str = "uqm-native-observer-helper-v1";
const MAX_CONTENT_ARCHIVE_ENTRIES: usize = 100_000;
const MAX_CONTENT_ARCHIVE_NAME_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CONTENT_ARCHIVE_ENTRY_NAME_BYTES: usize = 4096;
const MAX_NATIVE_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeObserverHelperResponse {
    schema: String,
    result: NativeObserverHelperResult,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum NativeObserverHelperResult {
    Observed(Result<ObservedNativeWindow, NativeWindowObserverError>),
    Captured(Result<(), NativeWindowObserverError>),
}

/// The committed presentation the game is held on, and when that hold began.
#[derive(Clone, Copy)]
struct HeldPresentation {
    barrier_started: Instant,
    committed_presentation: u64,
    semantic: crate::automation::NativeWindowSemanticSnapshot,
}

/// A validated-by-the-caller OS capture and the attempts that produced it.
struct CapturedNativeWindow {
    bytes: Vec<u8>,
    attempts: Vec<CaptureAttemptRecord>,
}

/// Captures through the observer while the game is held at its barrier, so a
/// retry sees the same committed presentation.
struct HeldBarrierCapture<'a> {
    observer: &'a mut BoundedNativeObserver,
    deadline: Instant,
}

impl CaptureAttemptSource for HeldBarrierCapture<'_> {
    fn capture_attempt(&mut self, window_id: u64) -> Result<Vec<u8>, NativeWindowObserverError> {
        self.observer.capture_attempt(window_id)
    }

    fn remaining_budget(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

struct BoundedNativeObserver {
    executable: PathBuf,
    executable_digest: String,
    #[cfg(test)]
    helper_script: Option<PathBuf>,
    scratch_root: PathBuf,
    scratch_directory: std::os::fd::OwnedFd,
    scratch_identity: (u64, u64),
    members: std::collections::BTreeSet<std::ffi::OsString>,
    cleaned: bool,
    sequence: u64,
    contract: NativeWindowRuntimeContract,
}

impl BoundedNativeObserver {
    fn spawn(nonce: &str, contract: NativeWindowRuntimeContract) -> Result<Self, String> {
        if !contract.has_valid_deadline_order() {
            return Err("native observer runtime contract has invalid deadline order".to_string());
        }
        let scratch_root =
            std::env::temp_dir().join(format!("uqm-native-observer-{nonce}.noindex"));
        fs::create_dir(&scratch_root).map_err(|error| {
            format!(
                "create native observer scratch {}: {error}",
                scratch_root.display()
            )
        })?;
        let scratch_directory = open_directory_path_nofollow(&scratch_root)?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        let scratch_metadata = fs::File::from(duplicate_fd(&scratch_directory)?)
            .metadata()
            .map_err(|error| {
                format!(
                    "inspect native observer scratch {}: {error}",
                    scratch_root.display()
                )
            })?;
        let scratch_identity = (scratch_metadata.dev(), scratch_metadata.ino());
        let executable = std::env::current_exe()
            .map_err(|error| format!("resolve native observer helper executable: {error}"))?;
        let executable_digest = sha256_hex(
            &read_bounded_regular(&executable, contract.inventory_limits.member_bytes)
                .map_err(|error| format!("read native observer helper executable: {error}"))?,
        );
        Ok(Self {
            executable,
            executable_digest,
            #[cfg(test)]
            helper_script: None,
            scratch_root,
            scratch_directory,
            scratch_identity,
            members: std::collections::BTreeSet::new(),
            cleaned: false,
            sequence: 0,
            contract,
        })
    }

    fn observe(
        &mut self,
        pid: u32,
        expected_window_id: Option<u64>,
    ) -> Result<ObservedNativeWindow, NativeWindowObserverError> {
        let response_sequence = self.sequence;
        let response_path = self.next_path("observe", "json")?;
        let mut command = Command::new(&self.executable);
        #[cfg(test)]
        command.args(self.helper_script.iter());
        command
            .arg("observer-helper")
            .arg("observe")
            .arg(pid.to_string())
            .arg(
                expected_window_id
                    .map_or_else(|| "any".to_string(), |window_id| window_id.to_string()),
            )
            .arg(&response_path);
        self.run_helper(command, "observation", response_sequence)?;
        let response: NativeObserverHelperResponse =
            self.read_json_member(&response_path, self.contract.observer_response_budget_bytes)?;
        self.remove_path(&response_path)?;
        if response.schema != NATIVE_OBSERVER_HELPER_SCHEMA {
            return Err(NativeWindowObserverError::Os(
                "native observer helper response schema mismatch".to_string(),
            ));
        }
        match response.result {
            NativeObserverHelperResult::Observed(result) => result,
            NativeObserverHelperResult::Captured(_) => Err(NativeWindowObserverError::Os(
                "native observer helper returned capture evidence for observation".to_string(),
            )),
        }
    }

    /// Captures `window_id`, retrying once when `screencapture` hangs, while
    /// the presentation barrier's acknowledgement deadline still has room.
    fn capture(
        &mut self,
        window_id: u64,
        barrier_started: Instant,
    ) -> Result<CapturedNativeWindow, NativeWindowObserverError> {
        let deadline = barrier_started
            .checked_add(self.contract.acknowledgement_timeout())
            .ok_or_else(|| {
                NativeWindowObserverError::Os(
                    "native acknowledgement deadline overflowed".to_string(),
                )
            })?;
        let retry_reserve = self
            .contract
            .observer_timeout()
            .saturating_add(self.contract.observer_kill_grace());
        let report = capture_with_bounded_retry(
            &mut HeldBarrierCapture {
                observer: self,
                deadline,
            },
            window_id,
            retry_reserve,
        );
        match report.result {
            Ok(bytes) => Ok(CapturedNativeWindow {
                bytes,
                attempts: report.attempts,
            }),
            Err(error) if report.attempts.len() > 1 => {
                let attempts = serde_json::to_string(&report.attempts).map_err(|serialize| {
                    NativeWindowObserverError::Os(format!(
                        "serialize native capture attempts: {serialize}"
                    ))
                })?;
                Err(NativeWindowObserverError::Os(format!(
                    "{error}; capture attempts: {attempts}"
                )))
            }
            Err(error) => Err(error),
        }
    }

    fn capture_attempt(&mut self, window_id: u64) -> Result<Vec<u8>, NativeWindowObserverError> {
        let capture_path = self.next_path("capture", "png")?;
        let response_sequence = self.sequence;
        let response_path = self.next_path("capture", "json")?;
        let result =
            self.run_capture_helper(window_id, &capture_path, &response_path, response_sequence);
        if let Err(error) = &result {
            self.discard_capture_attempt(&capture_path, &response_path)
                .map_err(|discard| {
                    NativeWindowObserverError::Os(format!(
                        "{error}; discard failed capture attempt: {discard}"
                    ))
                })?;
        }
        result
    }

    fn run_capture_helper(
        &mut self,
        window_id: u64,
        capture_path: &Path,
        response_path: &Path,
        response_sequence: u64,
    ) -> Result<Vec<u8>, NativeWindowObserverError> {
        let mut command = Command::new(&self.executable);
        #[cfg(test)]
        command.args(self.helper_script.iter());
        command
            .arg("observer-helper")
            .arg("capture")
            .arg(window_id.to_string())
            .arg(capture_path)
            .arg(serde_json::to_string(&self.contract).map_err(|error| {
                NativeWindowObserverError::Os(format!(
                    "serialize native capture runtime contract: {error}"
                ))
            })?)
            .arg(response_path);
        self.run_helper(command, "capture", response_sequence)?;
        let response: NativeObserverHelperResponse =
            self.read_json_member(response_path, self.contract.observer_response_budget_bytes)?;
        self.remove_path(response_path)?;
        if response.schema != NATIVE_OBSERVER_HELPER_SCHEMA {
            return Err(NativeWindowObserverError::Os(
                "native capture helper response schema mismatch".to_string(),
            ));
        }
        match response.result {
            NativeObserverHelperResult::Captured(Ok(())) => {}
            NativeObserverHelperResult::Captured(Err(error)) => return Err(error),
            NativeObserverHelperResult::Observed(_) => {
                return Err(NativeWindowObserverError::Os(
                    "native capture helper returned observation evidence".to_string(),
                ));
            }
        }
        let bytes = self.read_member(capture_path, self.contract.capture_budget_bytes)?;
        self.remove_path(capture_path)?;
        Ok(bytes)
    }

    /// Removes everything a failed capture attempt can leave behind: the output,
    /// the dot-prefixed temporary file `screencapture` writes beside it, the
    /// helper response and the helper's supervision logs. A killed
    /// `screencapture` can leave a complete temporary image that must never be
    /// mistaken for a capture.
    fn discard_capture_attempt(
        &mut self,
        capture_path: &Path,
        response_path: &Path,
    ) -> Result<(), NativeWindowObserverError> {
        let capture_name = self.member_name(capture_path)?.to_os_string();
        let mut temporary = std::ffi::OsString::from(".");
        temporary.push(&capture_name);
        let supervision = Path::new(&capture_name).with_extension("capture-supervision");
        self.remove_member(&capture_name)?;
        self.unlink_member(&temporary, 0)?;
        self.remove_path(response_path)?;
        for log in ["stdout.log", "stderr.log"] {
            self.unlink_member(&supervision.join(log).into_os_string(), 0)?;
        }
        self.unlink_member(&supervision.into_os_string(), sys::AT_REMOVEDIR)
    }

    fn next_path(
        &mut self,
        operation: &str,
        extension: &str,
    ) -> Result<PathBuf, NativeWindowObserverError> {
        let sequence = self.sequence;
        self.sequence = self.sequence.checked_add(1).ok_or_else(|| {
            NativeWindowObserverError::Os("native observer sequence overflow".to_string())
        })?;
        let filename = std::ffi::OsString::from(format!("{operation}-{sequence}.{extension}"));
        if !self.members.insert(filename.clone()) {
            return Err(NativeWindowObserverError::Os(
                "native observer scratch member was reused".to_string(),
            ));
        }
        Ok(self.scratch_root.join(filename))
    }

    fn run_helper(
        &mut self,
        command: Command,
        operation: &str,
        sequence: u64,
    ) -> Result<(), NativeWindowObserverError> {
        let stdout_name = std::ffi::OsString::from(format!("{operation}-{sequence}.stdout.log"));
        let stderr_name = std::ffi::OsString::from(format!("{operation}-{sequence}.stderr.log"));
        if !self.members.insert(stdout_name.clone()) || !self.members.insert(stderr_name.clone()) {
            return Err(NativeWindowObserverError::Os(
                "native observer log member was reused".to_string(),
            ));
        }
        let stdout_log = self.scratch_root.join(&stdout_name);
        let stderr_log = self.scratch_root.join(&stderr_name);
        let session = ChildSession::spawn(
            command,
            ChildSessionConfig {
                stdout_log: stdout_log.clone(),
                stderr_log: stderr_log.clone(),
                stdout_budget: self.contract.observer_response_budget_bytes,
                stderr_budget: self.contract.observer_response_budget_bytes,
                timeout: self.contract.observer_timeout(),
                grace: self.contract.observer_kill_grace(),
                executable_digest: self.executable_digest.clone(),
            },
        )
        .map_err(|error| {
            NativeWindowObserverError::Os(format!("spawn native {operation} helper: {error}"))
        })?;
        let outcome = session.finish();
        let cleanup = self
            .remove_member(&stdout_name)
            .and_then(|()| self.remove_member(&stderr_name));
        if let Err(error) = cleanup {
            return Err(NativeWindowObserverError::Os(format!(
                "clean native {operation} helper logs: {error}"
            )));
        }
        match outcome {
            Ok(receipt) if receipt.exit_code == Some(0) && receipt.signal.is_none() => Ok(()),
            Ok(receipt) => Err(NativeWindowObserverError::Os(format!(
                "native {operation} helper exited with code {:?}, signal {:?}",
                receipt.exit_code, receipt.signal
            ))),
            Err(failure) => match failure.error {
                ChildSessionError::BudgetExceeded { stream } => {
                    Err(NativeWindowObserverError::OutputLimit {
                        stream: format!("{stream:?}").to_ascii_lowercase(),
                        limit_bytes: self.contract.observer_response_budget_bytes,
                    })
                }
                _ => Err(NativeWindowObserverError::Os(format!(
                    "supervise native {operation} helper: {failure}"
                ))),
            },
        }
    }

    fn verify_visible_root(&self) -> Result<(), NativeWindowObserverError> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        let metadata = fs::symlink_metadata(&self.scratch_root).map_err(|error| {
            NativeWindowObserverError::Os(format!(
                "inspect native observer scratch root {}: {error}",
                self.scratch_root.display()
            ))
        })?;
        if !metadata.is_dir() || (metadata.dev(), metadata.ino()) != self.scratch_identity {
            return Err(NativeWindowObserverError::Os(
                "native observer scratch root identity changed".to_string(),
            ));
        }
        Ok(())
    }

    fn member_name<'a>(
        &self,
        path: &'a Path,
    ) -> Result<&'a std::ffi::OsStr, NativeWindowObserverError> {
        if path.parent() != Some(self.scratch_root.as_path()) {
            return Err(NativeWindowObserverError::Os(
                "native observer member escaped its scratch root".to_string(),
            ));
        }
        path.file_name().ok_or_else(|| {
            NativeWindowObserverError::Os("native observer member has no filename".to_string())
        })
    }

    fn read_member(&self, path: &Path, budget: u64) -> Result<Vec<u8>, NativeWindowObserverError> {
        self.verify_visible_root()?;
        read_bounded_regular_at(&self.scratch_directory, self.member_name(path)?, budget)
    }

    fn read_json_member<T: serde::de::DeserializeOwned>(
        &self,
        path: &Path,
        budget: u64,
    ) -> Result<T, NativeWindowObserverError> {
        let bytes = self.read_member(path, budget)?;
        serde_json::from_slice(&bytes).map_err(|error| {
            NativeWindowObserverError::Os(format!("parse native observer helper response: {error}"))
        })
    }

    fn remove_path(&mut self, path: &Path) -> Result<(), NativeWindowObserverError> {
        let name = self.member_name(path)?.to_os_string();
        self.remove_member(&name)
    }

    fn remove_member(&mut self, name: &std::ffi::OsStr) -> Result<(), NativeWindowObserverError> {
        self.unlink_member(name, 0)?;
        self.members.remove(name);
        Ok(())
    }

    /// Unlinks `name` relative to the bound scratch directory; an absent entry
    /// is already removed.
    fn unlink_member(
        &self,
        name: &std::ffi::OsStr,
        flags: std::ffi::c_int,
    ) -> Result<(), NativeWindowObserverError> {
        use std::os::fd::AsFd as _;
        use std::os::unix::ffi::OsStrExt as _;
        let name_c = std::ffi::CString::new(name.as_bytes()).map_err(|_| {
            NativeWindowObserverError::Os("native observer member contains NUL".to_string())
        })?;
        if let Err(error) = sys::fs::unlink_at(self.scratch_directory.as_fd(), &name_c, flags) {
            if error.kind() != io::ErrorKind::NotFound {
                return Err(NativeWindowObserverError::Os(format!(
                    "remove native observer member {}: {error}",
                    name.to_string_lossy()
                )));
            }
        }
        Ok(())
    }

    fn cleanup(&mut self) -> Result<(), NativeWindowObserverError> {
        if self.cleaned {
            return Ok(());
        }
        for member in self.members.clone() {
            self.remove_member(&member)?;
        }
        self.verify_visible_root()?;
        fs::remove_dir(&self.scratch_root).map_err(|error| {
            NativeWindowObserverError::Os(format!(
                "remove native observer scratch {}: {error}",
                self.scratch_root.display()
            ))
        })?;
        self.cleaned = true;
        Ok(())
    }

    fn finish(mut self) -> Result<(), NativeWindowObserverError> {
        self.cleanup()
    }
}

impl Drop for BoundedNativeObserver {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn read_bounded_regular(path: &Path, budget: u64) -> Result<Vec<u8>, NativeWindowObserverError> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK);
    let file = options.open(path).map_err(|error| {
        NativeWindowObserverError::Os(format!("open native observer output: {error}"))
    })?;
    read_bounded_open_file(file, budget)
}

fn read_bounded_regular_at(
    parent: &std::os::fd::OwnedFd,
    name: &std::ffi::OsStr,
    budget: u64,
) -> Result<Vec<u8>, NativeWindowObserverError> {
    use std::os::fd::AsFd as _;
    use std::os::unix::ffi::OsStrExt as _;

    let name_c = std::ffi::CString::new(name.as_bytes()).map_err(|_| {
        NativeWindowObserverError::Os("native observer member contains NUL".to_string())
    })?;
    let descriptor = sys::fd::open_at(
        parent.as_fd(),
        &name_c,
        sys::O_RDONLY | sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK,
        0,
    )
    .map_err(|error| {
        NativeWindowObserverError::Os(format!(
            "open native observer output {}: {error}",
            name.to_string_lossy()
        ))
    })?;
    read_bounded_open_file(fs::File::from(descriptor), budget)
}

fn read_bounded_open_file(
    file: fs::File,
    budget: u64,
) -> Result<Vec<u8>, NativeWindowObserverError> {
    let metadata = file.metadata().map_err(|error| {
        NativeWindowObserverError::Os(format!("inspect native observer output: {error}"))
    })?;
    if !metadata.is_file() || metadata.len() > budget {
        return Err(NativeWindowObserverError::Os(
            "native observer output violates its bounded regular-file contract".to_string(),
        ));
    }
    let read_limit = budget.checked_add(1).ok_or_else(|| {
        NativeWindowObserverError::Os("native observer output budget overflowed".to_string())
    })?;
    let mut bytes = Vec::new();
    file.take(read_limit)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            NativeWindowObserverError::Os(format!("read native observer output: {error}"))
        })?;
    if (bytes.len() as u64) > budget || (bytes.len() as u64) != metadata.len() {
        return Err(NativeWindowObserverError::Os(
            "native observer output changed length or exceeded its byte budget".to_string(),
        ));
    }
    Ok(bytes)
}

/// Dispatch the native observer and acceptance commands using this caller's
/// executable as the bounded observer helper. Callers must route helper argv
/// back through this entrypoint; no subject-built observer is substituted.
pub fn entry_with_arguments(arguments: &[String]) -> Result<(), String> {
    dispatch::entry_with_arguments(arguments)
}

fn write_observer_helper_response(
    path: &Path,
    result: NativeObserverHelperResult,
) -> Result<(), String> {
    write_json_atomic(
        path,
        &NativeObserverHelperResponse {
            schema: NATIVE_OBSERVER_HELPER_SCHEMA.to_string(),
            result,
        },
    )
}
fn bind_provisional_window(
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

struct NativeObservationSession {
    backing_verification: Result<(), String>,
    state_reader: NativeWindowStateReader,
    ack_publisher: NativeWindowAckPublisher,

    screenshots: PathBuf,
    evidence_root: PathBuf,
    nonce: String,
    requested_bounds: NativeWindowBounds,
    acceptance_policy: NativeAcceptancePolicy,
    proof: NativeWindowProof,
    last_presentation: u64,
    provisional_window_id: Option<u64>,
    first_visible_presentation: Option<u64>,
    recorded_input_events: u64,
    recorded_battle_frames: u64,
    playable_captured: bool,
    checkpoint_count: usize,
    trace_limit: u64,
    trace_path: PathBuf,
    trace_cursor: super::native_trace_cursor::TraceCursor,
    publications: Vec<NativeWindowPublication>,
}

impl NativeObservationSession {
    fn pending_checkpoints(&mut self, state: &NativeWindowChildState) -> io::Result<Vec<usize>> {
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

    fn acknowledge_publication(&mut self, state: &NativeWindowChildState) -> io::Result<()> {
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

    fn hold_unbound_publication(&mut self, state: &NativeWindowChildState) -> io::Result<()> {
        // The first publication is also the visibility boundary. Keep it held
        // until the compositor binds it, so linked floors start at frame one.
        self.pending_checkpoints(state)?;
        Ok(())
    }

    fn observe_final_publication(&mut self, identity: &ProcessIdentity) -> io::Result<()> {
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

    fn linked_stage(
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

    fn validate_post_capture_window(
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

    fn capture_stage(
        &mut self,
        observer: &mut BoundedNativeObserver,
        observed: &ObservedNativeWindow,
        binding: NativeWindowBinding,
        held: HeldPresentation,
        stage: NativeScreenshotStage,
    ) -> io::Result<()> {
        let HeldPresentation {
            barrier_started,
            committed_presentation,
            semantic,
        } = held;
        let filename = match stage {
            NativeScreenshotStage::Stable => "stable.png".to_string(),
            NativeScreenshotStage::Playable => "playable.png".to_string(),
            NativeScreenshotStage::Checkpoint { action_index } => {
                format!("checkpoint-{action_index:04}.png")
            }
        };
        let path = self.screenshots.join(filename);
        let capture_budget = observer.contract.capture_budget_bytes;
        let CapturedNativeWindow {
            bytes: captured,
            attempts,
        } = observer
            .capture(observed.window_id, barrier_started)
            .map_err(io::Error::other)?;
        if attempts.len() > 1 {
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
            .map_err(io::Error::other)?;
        }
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
        if stage == NativeScreenshotStage::Playable {
            let stable_path = self.screenshots.join("stable.png");
            let stable = read_regular_file_nofollow_bounded(&stable_path, capture_budget)
                .map_err(io::Error::other)?;
            validate_playable_screenshot_difference(&stable, &bytes).map_err(io::Error::other)?;
        }
        if let NativeScreenshotStage::Checkpoint { action_index } = stage {
            let plan = self
                .proof
                .checkpoint_plan()
                .ok_or_else(|| io::Error::other("missing native checkpoint plan"))?;
            if let Some(previous) = plan
                .previous_capture_for_change(action_index)
                .map_err(io::Error::other)?
            {
                let previous = read_regular_file_nofollow_bounded(
                    &self
                        .screenshots
                        .join(format!("checkpoint-{previous:04}.png")),
                    capture_budget,
                )
                .map_err(io::Error::other)?;
                super::native_capture_change::validate_change(&previous, &bytes, capture_budget)
                    .map_err(io::Error::other)?;
            }
        }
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
            semantic,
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
                trace_record_count: semantic.trace_record_count,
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

fn validate_run_paths(executable: &Path, content: &Path, script: &Path) -> Result<PathBuf, String> {
    for (label, path) in [
        ("executable", executable),
        ("content", content),
        ("script", script),
    ] {
        if !path.is_absolute() {
            return Err(format!("{label} path must be absolute: {}", path.display()));
        }
    }
    for (label, path) in [("executable", executable), ("script", script)] {
        let metadata = fs::symlink_metadata(path)
            .map_err(|error| format!("inspect {label} {}: {error}", path.display()))?;
        if !metadata.file_type().is_file() {
            return Err(format!("{label} is not a regular file: {}", path.display()));
        }
    }
    let content_metadata = fs::symlink_metadata(content)
        .map_err(|error| format!("inspect content {}: {error}", content.display()))?;
    if !content_metadata.file_type().is_dir() {
        return Err(format!("content is not a directory: {}", content.display()));
    }
    fs::canonicalize(content)
        .map_err(|error| format!("canonicalize content {}: {error}", content.display()))
}

#[derive(Clone, Copy)]
struct ChildTerminalOutcome {
    exit_code: Option<i32>,
    signal: Option<i32>,
    term_sent: bool,
    kill_sent: bool,
}

fn runtime_failure(
    session_error: Option<(&ChildSessionError, String)>,
    child: ChildTerminalOutcome,
    observer_result: Result<(), String>,
    config_root_removed: bool,
    materialized_content_removed: bool,
) -> Result<Option<(NativeAcceptanceFailureContract, String)>, String> {
    let clean_child = clean_child_outcome(
        child.exit_code,
        child.signal,
        child.term_sent,
        child.kill_sent,
    );
    let observer_cleanup_error = observer_result.err();
    if let Some((error_kind, mut error)) = session_error {
        if let Some(cleanup) = observer_cleanup_error {
            error.push_str(&format!("; observer cleanup failed: {cleanup}"));
        }
        return match error_kind {
            ChildSessionError::Observer(_) => {
                Ok(Some((NativeAcceptanceFailureContract::Observer, error)))
            }
            _ => Ok(Some((
                NativeAcceptanceFailureContract::ChildSupervision,
                error,
            ))),
        };
    }
    if let Some((contract, mut error)) = child_exit_failure(child.exit_code, child.signal) {
        if let Some(cleanup) = observer_cleanup_error {
            error.push_str(&format!("; observer cleanup failed: {cleanup}"));
        }
        return Ok(Some((contract, error)));
    }
    if let Some(error) = observer_cleanup_error {
        return Ok(Some((NativeAcceptanceFailureContract::Observer, error)));
    }
    if !config_root_removed {
        return if clean_child {
            Ok(Some((
                NativeAcceptanceFailureContract::ConfigCleanup,
                "isolated config root was not removed".to_string(),
            )))
        } else {
            Err("config cleanup failure cannot produce a clean failure receipt".to_string())
        };
    }
    if !materialized_content_removed {
        return if clean_child {
            Ok(Some((
                NativeAcceptanceFailureContract::MaterializedContentCleanup,
                "materialized content was not removed".to_string(),
            )))
        } else {
            Err("content cleanup failure cannot produce a clean failure receipt".to_string())
        };
    }
    Ok(None)
}

fn clean_child_outcome(
    exit_code: Option<i32>,
    signal: Option<i32>,
    term_sent: bool,
    kill_sent: bool,
) -> bool {
    matches!(
        (exit_code, signal, term_sent, kill_sent),
        (Some(0), None, false, false)
    )
}

#[cfg(target_os = "macos")]
fn launchd_manager_value(subcommand: &str) -> Result<String, String> {
    let output = Command::new("/bin/launchctl")
        .arg(subcommand)
        .env_clear()
        .output()
        .map_err(|error| format!("cannot query launchd {subcommand}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "launchctl {subcommand} failed with status {}",
            output.status
        ));
    }
    std::str::from_utf8(&output.stdout)
        .map(str::trim)
        .map(str::to_string)
        .map_err(|error| format!("launchd {subcommand} is not UTF-8: {error}"))
}

/// The supervision bounds for the game child, taken from the contract this
/// scenario was handed, including its own outer deadline.
fn child_session_config(
    root: &Path,
    runtime_contract: NativeWindowRuntimeContract,
    executable_digest: String,
) -> ChildSessionConfig {
    ChildSessionConfig {
        stdout_log: root.join("stdout.log"),
        stderr_log: root.join("stderr.log"),
        stdout_budget: runtime_contract.child_stdout_budget_bytes,
        stderr_budget: runtime_contract.child_stderr_budget_bytes,
        timeout: runtime_contract.outer_child_timeout(),
        grace: runtime_contract.outer_child_kill_grace(),
        executable_digest,
    }
}

#[cfg(target_os = "macos")]
fn native_execution_identity() -> Result<NativeExecutionIdentity, String> {
    let launchd_manager_uid = launchd_manager_value("manageruid")?
        .parse::<u32>()
        .map_err(|error| format!("launchd manager UID is invalid: {error}"))?;
    Ok(NativeExecutionIdentity {
        real_uid: sys::process::real_user_id(),
        effective_uid: sys::process::effective_user_id(),
        launchd_manager_uid,
        launchd_manager_name: launchd_manager_value("managername")?,
    })
}

#[cfg(not(target_os = "macos"))]
fn native_execution_identity() -> Result<NativeExecutionIdentity, String> {
    Err("native execution identity requires the macOS Aqua session".to_string())
}

fn finish_observer(observer: BoundedNativeObserver) -> Result<(), String> {
    observer
        .finish()
        .map_err(|error| format!("finish native observer: {error}"))
}

struct AcceptanceManifestInputs<'a> {
    command: &'a [String],
    executable: &'a NativeRetainedInput,
    script: &'a NativeRetainedInput,
    content_package: &'a NativeRetainedInput,
    runtime_contract: NativeWindowRuntimeContract,
    acceptance_policy: NativeAcceptancePolicy,
    child: &'a NativeChildCleanupReceipt,
}

fn build_acceptance_manifest(
    root: &Path,
    automation: &Path,
    observation: NativeObservationSession,
    inputs: AcceptanceManifestInputs<'_>,
) -> Result<NativeAcceptanceManifest, String> {
    let trace_path = automation.join("trace.jsonl");
    for name in LIVE_PUBLISHED_FILES {
        sync_regular_file(&automation.join(name))?;
    }
    let (input_events, battle_frames) = trace_semantics(
        &trace_path,
        inputs.runtime_contract.inventory_limits.member_bytes,
    )?;
    if input_events != observation.recorded_input_events
        || battle_frames != observation.recorded_battle_frames
    {
        return Err("final semantic evidence contradicts the final observed snapshot".to_string());
    }
    let trace_input = retained_input(root, &trace_path)?;
    let manifest = NativeAcceptanceManifest {
        schema: NATIVE_ACCEPTANCE_SCHEMA.to_string(),
        command: inputs.command.to_vec(),
        // The child runs with a cleared environment: nothing is set for it.
        environment: BTreeMap::new(),
        execution_identity: native_execution_identity()?,
        executable: inputs.executable.clone(),
        script: inputs.script.clone(),
        content_package: inputs.content_package.clone(),
        runtime_contract: inputs.runtime_contract,
        acceptance_policy: inputs.acceptance_policy,
        retained_files: native_acceptance_inventory(root, inputs.runtime_contract.inventory_limits)
            .map_err(|error| format!("inventory native acceptance evidence: {error:?}"))?,
        trace_path: trace_input.relative_path,
        trace_byte_length: trace_input.byte_length,
        trace_sha256: trace_input.sha256,
        child: inputs.child.clone(),
        window: observation
            .proof
            .finish()
            .map_err(|error| format!("finish native-window proof: {error:?}"))?,
        publications: observation.publications,
        passed: true,
    };
    validate_native_acceptance_bundle(root, &manifest)
        .map_err(|error| format!("self-validate native acceptance: {error:?}"))?;
    Ok(manifest)
}

struct RunInputs<'a> {
    executable: &'a Path,
    content: &'a Path,
    script: &'a Path,
    root: &'a Path,
    expected_executable_length: u64,
    expected_executable_sha256: &'a str,
    runtime_contract: NativeWindowRuntimeContract,
    acceptance_policy: NativeAcceptancePolicy,
    linked_build_proof: &'a Path,
    linked_build_member_limit: u64,
}
struct FinalizeRun<'a> {
    root: &'a Path,
    automation: &'a Path,
    config_root: &'a Path,
    command: &'a [String],
    executable: &'a NativeRetainedInput,
    script: &'a NativeRetainedInput,
    content_package: &'a NativeRetainedInput,
    runtime_contract: NativeWindowRuntimeContract,
    acceptance_policy: NativeAcceptancePolicy,
    observation: NativeObservationSession,
    materialized_content: MaterializedContent,
    session_result: Result<ChildSessionReceipt, ChildSessionFailure>,
    observer_result: Result<(), String>,
}

fn setup_failure_contract(child_spawn_attempted: bool) -> NativeAcceptanceSetupFailureContract {
    if child_spawn_attempted {
        NativeAcceptanceSetupFailureContract::ChildSpawn
    } else {
        NativeAcceptanceSetupFailureContract::Preparation
    }
}

struct ResolvedNativeSources {
    shared: Option<super::native_artifacts::SharedInputs>,
    executable: PathBuf,
    script: PathBuf,
    content_package: PathBuf,
    content_filename: std::ffi::OsString,
    retained_script_name: std::ffi::OsString,
}

fn resolve_native_sources(
    root: &Path,
    executable: &Path,
    content: &Path,
    script: &Path,
    limit: u64,
) -> Result<ResolvedNativeSources, String> {
    let shared = std::env::var_os("UQM_NATIVE_SHARED_INPUTS")
        .map(|value| {
            let value = value
                .into_string()
                .map_err(|_| "non-UTF8 shared input binding".to_string())?;
            serde_json::from_str::<super::native_artifacts::SharedInputs>(&value)
                .map_err(|error| format!("parse shared input binding: {error}"))
        })
        .transpose()?;
    if let Some(shared) = &shared {
        shared.validate(root)?;
        write_json_atomic(&root.join("shared-inputs.json"), shared)?;
    }
    let retained_script_name = script
        .file_name()
        .ok_or("script has no filename")?
        .to_os_string();
    let (executable, script, content_package, content_filename) = if let Some(shared) = &shared {
        let script_name = script
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("invalid script name")?;
        let package_name = shared
            .members
            .keys()
            .find(|name| name.starts_with("inputs/content/packages/"))
            .ok_or("shared content package is missing")?;
        (
            shared.path(root, "inputs/uqm", limit)?,
            shared.path(root, &format!("inputs/{script_name}"), limit)?,
            shared.path(root, package_name, limit)?,
            Path::new(package_name)
                .file_name()
                .ok_or("invalid package name")?
                .to_os_string(),
        )
    } else {
        let content = validate_run_paths(executable, content, script)?;
        let package = find_content_package(&content)?;
        let filename = package
            .file_name()
            .ok_or("content package has no filename")?
            .to_os_string();
        (
            fs::canonicalize(executable).map_err(|error| error.to_string())?,
            fs::canonicalize(script).map_err(|error| error.to_string())?,
            package,
            filename,
        )
    };
    Ok(ResolvedNativeSources {
        shared,
        executable,
        script,
        content_package,
        content_filename,
        retained_script_name,
    })
}

fn retain_runtime_inputs(
    root: &Path,
    shared: Option<&super::native_artifacts::SharedInputs>,
    executable: (&Path, &Path),
    script: (&Path, &Path),
    content: (&Path, &Path),
    limit: u64,
) -> Result<(), String> {
    if let Some(shared) = shared {
        for destination in [executable.1, script.1, content.1] {
            let logical = destination
                .strip_prefix(root)
                .map_err(|error| error.to_string())?
                .to_str()
                .ok_or("non-UTF8 runtime alias")?;
            shared.link_runtime(root, logical, limit)?;
        }
    } else {
        copy_executable_bounded(executable.0, executable.1, limit)?;
        copy_regular_bounded(script.0, script.1, limit)?;
        copy_regular_bounded(content.0, content.1, limit)?;
    }
    Ok(())
}

/// Retain the committed save with the run's inputs and place it in the slot
/// file the game reads, so the scenario starts from it through the real Load
/// menu. The save directory is `<configdir>/save`, which the game would
/// otherwise create empty.
fn install_start_save(
    source: &Path,
    start_save: &super::script::StartSave,
    inputs: &Path,
    config_root: &Path,
    limit: u64,
) -> Result<(), String> {
    let save_directory = config_root.join("save");
    super::native_budget::reserve_directory(&save_directory)?;
    fs::create_dir_all(&save_directory)
        .map_err(|error| format!("create {}: {error}", save_directory.display()))?;
    copy_regular_bounded(source, &inputs.join("start-save.sav"), limit)?;
    copy_regular_bounded(
        source,
        &save_directory.join(start_save.slot_file_name()),
        limit,
    )
}

/// Install the script's committed start save, when it declares one. The save
/// path is relative to the directory the script was read from.
fn install_script_start_save(
    validated_script: &super::script::ValidatedScript,
    script_source_dir: Option<&Path>,
    inputs: &Path,
    config_root: &Path,
    limit: u64,
) -> Result<(), String> {
    let Some(start_save) = validated_script.start_save() else {
        return Ok(());
    };
    let source_dir =
        script_source_dir.ok_or("script has no directory to resolve start_save against")?;
    install_start_save(
        &source_dir.join(&start_save.path),
        start_save,
        inputs,
        config_root,
        limit,
    )
}

/// Install the script's committed start team, when it declares one, into the
/// teams directory the melee fleet browser reads (`<configdir>/teams`), which
/// the game would otherwise create empty.
fn install_script_start_team(
    validated_script: &super::script::ValidatedScript,
    script_source_dir: Option<&Path>,
    config_root: &Path,
    limit: u64,
) -> Result<(), String> {
    let Some(start_team) = validated_script.start_team() else {
        return Ok(());
    };
    let source_dir =
        script_source_dir.ok_or("script has no directory to resolve start_team against")?;
    let teams_directory = config_root.join("teams");
    super::native_budget::reserve_directory(&teams_directory)?;
    fs::create_dir_all(&teams_directory)
        .map_err(|error| format!("create {}: {error}", teams_directory.display()))?;
    copy_regular_bounded(
        &source_dir.join(&start_team.path),
        &teams_directory.join(start_team.file_name()),
        limit,
    )
}

/// The directory that holds the shared runtime inputs, when the run uses them.
fn shared_runtime_root(
    shared: Option<&super::native_artifacts::SharedInputs>,
    root: &Path,
    limit: u64,
) -> Result<Option<PathBuf>, String> {
    shared
        .map(|shared| {
            shared.path(root, "inputs/uqm", limit).and_then(|path| {
                path.parent()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
                    .ok_or("missing shared root".into())
            })
        })
        .transpose()
}

/// Read the final native publication, but only after the child exited cleanly.
fn observe_final_if_clean_exit(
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

fn run(inputs: RunInputs<'_>) -> Result<(), String> {
    let RunInputs {
        executable,
        content,
        script,
        root,
        expected_executable_length,
        expected_executable_sha256,
        runtime_contract,
        acceptance_policy,
        linked_build_proof,
        linked_build_member_limit,
    } = inputs;
    directories::admit_root(root)?;
    let script_source_dir = script.parent().map(Path::to_path_buf);
    let fresh_root = create_fresh_root(root)?;
    let root = fresh_root.path();
    let _budget = super::native_budget::begin(root, runtime_contract.inventory_limits)?;
    let mut child_spawned = false;
    let mut child_spawn_attempted = false;
    let result = (|| -> Result<(), String> {
        let ResolvedNativeSources {
            shared,
            executable,
            script,
            content_package,
            content_filename,
            retained_script_name,
        } = resolve_native_sources(root, executable, content, script, linked_build_member_limit)?;
        let RunDirectories {
            inputs,
            content_root,
            content_packages,
            linked_build,
            automation,
            screenshots,
            config_root,
        } = create_run_directories(root)?;

        let retained_executable = inputs.join("uqm");
        let retained_script = inputs.join(retained_script_name);
        let content_version = content_version_from_filename(&content_filename)?;
        let retained_content = content_packages.join(&content_filename);
        retain_runtime_inputs(
            root,
            shared.as_ref(),
            (&executable, &retained_executable),
            (&script, &retained_script),
            (&content_package, &retained_content),
            linked_build_member_limit,
        )?;
        write_bytes_atomic_noclobber(
            &content_root.join("version"),
            format!("{content_version}\n").as_bytes(),
        )?;
        let executable_input = retained_input(root, &retained_executable)?;
        let script_input = retained_input(root, &retained_script)?;
        let content_input = retained_input(root, &retained_content)?;
        let script_bytes =
            read_regular_file_nofollow_bounded(&retained_script, linked_build_member_limit)?;
        if let Some(shared) = &shared {
            validate_shared_linked_build(
                root,
                shared,
                &executable_input,
                linked_build_member_limit,
            )?;
        } else {
            retain_linked_build_proof(
                linked_build_proof,
                &linked_build,
                &executable_input,
                linked_build_member_limit,
            )?;
        }
        let document = parse_script(&script_bytes, &retained_script)
            .map_err(|error| format!("parse script: {error}"))?;
        let validated_script = validate_script(document, &retained_script)
            .map_err(|error| format!("validate script: {error}"))?;
        install_script_start_save(
            &validated_script,
            script_source_dir.as_deref(),
            &inputs,
            &config_root,
            linked_build_member_limit,
        )?;
        install_script_start_team(
            &validated_script,
            script_source_dir.as_deref(),
            &config_root,
            linked_build_member_limit,
        )?;
        let checkpoint_plan = super::native_checkpoint::NativeCheckpointPlan::derive(
            &script_bytes,
            &validated_script,
        )?;

        validate_expected_executable(
            &executable_input,
            expected_executable_length,
            expected_executable_sha256,
        )?;
        let materialized_content = materialize_content_package(
            &retained_content,
            &content_root,
            runtime_contract.content_expansion_budget_bytes,
            Some(&content_input),
        )?;
        let addons = native_addons::prepare(root, shared.as_ref(), linked_build_member_limit)?;
        let nonce = fresh_nonce()?;
        let requested_bounds = runtime_contract.expected_client_bounds;
        validate_requested_bounds(requested_bounds)?;
        let proof_config = root.join("native-window-proof.json");
        write_json_atomic(
            &proof_config,
            &NativeWindowConfigFile {
                schema: NATIVE_WINDOW_CONFIG_SCHEMA.to_string(),
                nonce: nonce.clone(),
                client_bounds: requested_bounds,
                runtime_contract,
                acceptance_policy,
            },
        )?;

        let ack_publisher =
            NativeWindowAckPublisher::bind(&automation.join("native-window-ack.json"))?;
        let state_reader = NativeWindowStateReader::bind(
            &automation.join("native-window-state.json"),
            runtime_contract.observer_response_budget_bytes,
        )?;
        let state_wake = state_reader.change_wake()?;
        let mut observer = BoundedNativeObserver::spawn(&nonce, runtime_contract)?;
        let command_arguments = super::native_addons::game_arguments(
            [
                &retained_executable,
                &config_root,
                &content_root,
                &retained_script,
                &automation,
                &proof_config,
            ],
            &addons,
        );
        let mut command = Command::new(&retained_executable);
        command.args(&command_arguments[1..]).env_clear();
        let shared_root = shared_runtime_root(shared.as_ref(), root, linked_build_member_limit)?;
        super::native_isolation::confine_candidate(
            &mut command,
            &config_root,
            &automation,
            shared_root.as_deref(),
        )?;
        super::native_budget::reserve(
            &root.join("stdout.log"),
            runtime_contract.child_stdout_budget_bytes,
        )?;
        super::native_budget::reserve(
            &root.join("stderr.log"),
            runtime_contract.child_stderr_budget_bytes,
        )?;
        child_spawn_attempted = true;
        let session = ChildSession::spawn_leaf(
            command,
            child_session_config(root, runtime_contract, executable_input.sha256.clone()),
        )
        .map_err(|error| format!("spawn exact linked executable: {error}"))?;
        child_spawned = true;
        let child_process_identity = session.identity().clone();
        let child_identity = native_identity(&child_process_identity, &nonce);
        let mut observation = NativeObservationSession {
            backing_verification: verify_spawned_executable(
                &child_process_identity,
                &retained_executable,
                &executable_input,
            ),
            state_reader,
            ack_publisher,
            screenshots,
            evidence_root: root.to_path_buf(),
            nonce: nonce.clone(),
            requested_bounds,
            acceptance_policy,
            proof: NativeWindowProof::new(child_identity, requested_bounds, acceptance_policy)
                .for_script(checkpoint_plan),
            last_presentation: 0,
            provisional_window_id: None,
            first_visible_presentation: None,
            recorded_input_events: 0,
            recorded_battle_frames: 0,
            playable_captured: false,
            checkpoint_count: 0,
            trace_limit: runtime_contract.inventory_limits.member_bytes,
            trace_path: automation.join("trace.jsonl"),
            trace_cursor: Default::default(),
            publications: Vec::new(),
        };
        let session_result = session.finish_observing_with_wake(
            |identity| {
                if state_wake.take_changed() || observation.first_visible_presentation.is_none() {
                    observation.observe(identity, &mut observer)?;
                }
                Ok(())
            },
            &state_wake,
        );

        let final_observation_result =
            observe_final_if_clean_exit(&mut observation, &session_result, &child_process_identity);
        let observer_finish_result = finish_observer(observer);
        let observer_result = final_observation_result.and(observer_finish_result);
        finalize_run(FinalizeRun {
            root,
            automation: &automation,
            config_root: &config_root,
            command: &command_arguments,
            executable: &executable_input,
            script: &script_input,
            content_package: &content_input,
            runtime_contract,
            acceptance_policy,
            observation,
            materialized_content,
            session_result,
            observer_result,
        })
    })();
    if let Err(error) = result {
        if !child_spawned {
            if let Err(publication) = publish_setup_failure(
                root,
                expected_executable_length,
                expected_executable_sha256,
                runtime_contract,
                acceptance_policy,
                child_spawn_attempted,
                &error,
            ) {
                return Err(format!(
                    "{error}; setup failure publication failed: {publication}"
                ));
            }
        }
        return Err(error);
    }
    Ok(())
}
/// Reject authority bounds that do not match the linked runtime resolution.
fn validate_requested_bounds(requested_bounds: NativeWindowBounds) -> Result<(), String> {
    if requested_bounds.width
        != u32::try_from(DEFAULT_RESOLUTION_WIDTH)
            .map_err(|_| "default resolution width is invalid".to_string())?
        || requested_bounds.height
            != u32::try_from(DEFAULT_RESOLUTION_HEIGHT)
                .map_err(|_| "default resolution height is invalid".to_string())?
    {
        return Err("authority native bounds differ from the linked runtime resolution".into());
    }
    Ok(())
}

fn publish_setup_failure(
    root: &Path,
    expected_executable_byte_length: u64,
    expected_executable_sha256: &str,
    runtime_contract: NativeWindowRuntimeContract,
    acceptance_policy: NativeAcceptancePolicy,
    child_spawn_attempted: bool,
    error: &str,
) -> Result<(), String> {
    let config_root = root.join("config");
    let mut error = error.to_string();
    if config_root.exists() {
        if let Err(retention) = retain_and_remove_config(root, runtime_contract.inventory_limits) {
            error.push_str(&format!("; {retention}"));
        }
    }
    if let Err(retention) = retain_automation(root, runtime_contract.inventory_limits) {
        error.push_str(&format!("; {retention}"));
    }
    remove_shared_runtime_links(root)?;
    let retained_files =
        native_acceptance_failure_inventory(root, runtime_contract.inventory_limits)
            .map_err(|inventory| format!("inventory native setup failure: {inventory:?}"))?;
    let manifest = NativeAcceptanceSetupFailureManifest {
        schema: NATIVE_ACCEPTANCE_SETUP_FAILURE_SCHEMA.to_string(),
        command: std::env::args().collect(),
        expected_executable_byte_length,
        expected_executable_sha256: expected_executable_sha256.to_string(),
        runtime_contract,
        acceptance_policy,
        retained_files,
        failure_contract: setup_failure_contract(child_spawn_attempted),
        error: error.to_string(),
        passed: false,
    };
    validate_native_acceptance_setup_failure_bundle(root, &manifest)
        .map_err(|validation| format!("self-validate native setup failure: {validation:?}"))?;
    write_json_atomic(&root.join("native-acceptance-failure.json"), &manifest)
}

fn finalize_run(inputs: FinalizeRun<'_>) -> Result<(), String> {
    let FinalizeRun {
        root,
        automation,
        config_root,
        command,
        executable,
        script,
        content_package,
        runtime_contract,
        acceptance_policy,
        observation,
        mut materialized_content,
        session_result,
        observer_result,
    } = inputs;
    let content_cleanup_result = materialized_content.cleanup();
    let shared_cleanup = remove_shared_runtime_links(root);
    let observer_result = observer_result.and(shared_cleanup);
    let config_retention = retain_and_remove_config(root, runtime_contract.inventory_limits);
    let config_root_removed = !config_root.exists();
    let automation_retention = retain_automation(root, runtime_contract.inventory_limits);
    let observer_result = observer_result
        .and(config_retention)
        .and(automation_retention);
    let retained_automation = automation.with_file_name("automation");
    let automation = retained_automation.as_path();
    let materialized_content_removed =
        content_cleanup_result.is_ok() && materialized_content.is_removed().unwrap_or(false);
    let (session_receipt, session_error) = match session_result {
        Ok(receipt) => (receipt, None),
        Err(failure) => {
            let error = format!("{failure}");
            (*failure.receipt, Some((failure.error, error)))
        }
    };
    let child_cleanup = NativeChildCleanupReceipt {
        process: native_identity(&session_receipt.identity, &observation.nonce),
        exit_code: session_receipt.exit_code,
        signal: session_receipt.signal,
        term_sent: session_receipt.term_sent,
        kill_sent: session_receipt.kill_sent,
        stdout_bytes: session_receipt.stdout_bytes,
        stderr_bytes: session_receipt.stderr_bytes,
        output_drained: session_receipt.output_drained,
        initial_process_group_empty: session_receipt.orphan_check_passed,
        config_root_removed,
        materialized_content_removed,
    };
    let failure_context = FailureManifestContext {
        root,
        command,
        executable,
        script,
        content_package,
        runtime_contract,
        acceptance_policy,
        child: &child_cleanup,
    };
    let failure = runtime_failure(
        session_error
            .as_ref()
            .map(|(error_kind, error)| (error_kind, error.clone())),
        ChildTerminalOutcome {
            exit_code: session_receipt.exit_code,
            signal: session_receipt.signal,
            term_sent: session_receipt.term_sent,
            kill_sent: session_receipt.kill_sent,
        },
        observer_result,
        config_root_removed,
        materialized_content_removed,
    )?;
    if let Some((contract, error)) = failure {
        let manifest_path = publish_failure_manifest(&failure_context, contract, &error)?;
        return Err(format!("{error}; evidence: {}", manifest_path.display()));
    }
    let acceptance_result = build_acceptance_manifest(
        root,
        automation,
        observation,
        AcceptanceManifestInputs {
            command,
            executable,
            script,
            content_package,
            runtime_contract,
            acceptance_policy,
            child: &child_cleanup,
        },
    );
    let manifest = match acceptance_result {
        Ok(manifest) => manifest,
        Err(error) => {
            let manifest_path = publish_failure_manifest(
                &failure_context,
                NativeAcceptanceFailureContract::Semantic,
                &error,
            )?;
            return Err(format!("{error}; evidence: {}", manifest_path.display()));
        }
    };
    write_json_atomic(&root.join("native-acceptance.json"), &manifest)
}

fn remove_shared_runtime_links(root: &Path) -> Result<(), String> {
    let Some(shared) =
        super::native_artifacts::SharedInputs::open(root, MAX_NATIVE_MANIFEST_BYTES)?
    else {
        return Ok(());
    };
    for member in shared.inventory() {
        let path = root.join(&member.relative_path);
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                if retained_input(root, &path)? != member {
                    return Err("shared runtime alias changed".into());
                }
                fs::remove_file(&path).map_err(|error| error.to_string())?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}

fn retain_automation(
    root: &Path,
    limits: super::native_window::NativeInventoryLimits,
) -> Result<(), String> {
    let source = root.join("runtime-automation");
    if !source.exists() {
        return Ok(());
    }
    let result = (|| {
        let files = super::native_window::native_artifact_inventory(&source, limits)
            .map_err(|error| format!("inventory runtime automation: {error:?}"))?;
        let destination = root.join("automation");
        super::native_budget::reserve_directory(&destination)?;
        fs::create_dir(&destination).map_err(|error| error.to_string())?;
        for member in files {
            let output = destination.join(&member.relative_path);
            if let Some(parent) = output.parent() {
                super::native_budget::reserve_directory(parent)?;
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            copy_regular_bounded(
                &source.join(&member.relative_path),
                &output,
                limits.member_bytes,
            )?;
            if retained_input(&destination, &output)? != member {
                return Err("automation changed during retention".into());
            }
        }
        Ok(())
    })();
    let cleanup =
        fs::remove_dir_all(&source).map_err(|error| format!("remove runtime automation: {error}"));
    match (result, cleanup) {
        (Err(error), Err(cleanup)) => Err(format!("{error}; {cleanup}")),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn retain_and_remove_config(
    root: &Path,
    limits: super::native_window::NativeInventoryLimits,
) -> Result<(), String> {
    let config = root.join("config");
    let retained = (|| {
        let files = super::native_window::native_artifact_inventory(&config, limits)
            .map_err(|error| format!("inventory final native config: {error:?}"))?;
        let destination = root.join("config-final");
        super::native_budget::reserve_directory(&destination)?;
        fs::create_dir(&destination)
            .map_err(|error| format!("claim final native config: {error}"))?;
        for member in &files {
            let output = destination.join(&member.relative_path);
            if let Some(parent) = output.parent() {
                super::native_budget::reserve_directory(parent)?;
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            copy_regular_bounded(
                &config.join(&member.relative_path),
                &output,
                limits.member_bytes,
            )?;
            let actual = retained_input(&destination, &output)?;
            if actual != *member {
                return Err("native config changed during retention".into());
            }
        }
        write_json_atomic(
            &root.join("config-final.json"),
            &serde_json::json!({
                "schema": "uqm-native-final-config-v1", "files": files,
            }),
        )
    })();
    let cleanup =
        fs::remove_dir_all(&config).map_err(|error| format!("remove native config: {error}"));
    match (retained, cleanup) {
        (Err(error), Err(cleanup)) => Err(format!("{error}; {cleanup}")),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn child_exit_failure(
    exit_code: Option<i32>,
    signal: Option<i32>,
) -> Option<(NativeAcceptanceFailureContract, String)> {
    match (exit_code, signal) {
        (Some(0), None) => None,
        (Some(code), None) => Some((
            NativeAcceptanceFailureContract::ChildExit,
            format!("native child exited with status {code}"),
        )),
        (None, Some(signal)) => Some((
            NativeAcceptanceFailureContract::ChildExit,
            format!("native child terminated by signal {signal}"),
        )),
        _ => Some((
            NativeAcceptanceFailureContract::ChildSupervision,
            "native child produced a contradictory terminal state".to_string(),
        )),
    }
}

struct FailureManifestContext<'a> {
    root: &'a Path,
    command: &'a [String],
    executable: &'a NativeRetainedInput,
    script: &'a NativeRetainedInput,
    content_package: &'a NativeRetainedInput,
    runtime_contract: NativeWindowRuntimeContract,
    acceptance_policy: NativeAcceptancePolicy,
    child: &'a NativeChildCleanupReceipt,
}

/// Retain the operating system's crash report for a child that died by signal.
///
/// A signal tells you the run died, not where. macOS writes a report with a
/// backtrace for exactly this case and then nobody reads it, so copy the one
/// belonging to this run into the evidence before the manifest is inventoried.
/// The report is written asynchronously, so wait briefly for it to appear.
#[cfg(target_os = "macos")]
fn retain_crash_report(
    root: &Path,
    process: &NativeProcessIdentity,
    executable: &str,
) -> Result<(), String> {
    let pid = process.pid;
    let home = std::env::var_os("HOME").ok_or("crash report lookup has no HOME")?;
    let floor = std::time::SystemTime::now() - std::time::Duration::from_secs(1800);
    let reports = Path::new(&home).join("Library/Logs/DiagnosticReports");
    let deadline_seconds = 20;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(deadline_seconds);
    loop {
        if let Ok(entries) = fs::read_dir(&reports) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|value| value.to_str()) != Some("ips") {
                    continue;
                }
                let recent = entry
                    .metadata()
                    .ok()
                    .and_then(|metadata| metadata.modified().ok())
                    .is_some_and(|modified| modified >= floor);
                if !recent {
                    continue;
                }
                let Ok(bytes) = read_regular_file_nofollow_bounded(&path, 1024 * 1024) else {
                    continue;
                };
                if !crash_report_matches(&bytes, process, executable) {
                    continue;
                }
                return write_bytes_atomic_noclobber(&root.join("crash-report.ips"), &bytes);
            }
        }
        if std::time::Instant::now() >= deadline {
            // Record why nothing was retained. A silent absence is
            // indistinguishable from "the report was never looked for".
            let candidates = fs::read_dir(&reports)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter(|entry| {
                            entry.path().extension().and_then(|value| value.to_str()) == Some("ips")
                        })
                        .count()
                })
                .map_or_else(
                    |error| format!("unreadable: {error}"),
                    |count| format!("{count} report(s) present"),
                );
            return write_bytes_atomic_noclobber(
                &root.join("crash-report-absent.txt"),
                format!(
                    "no crash report for pid {pid} after {}s\ndirectory: {}\n{candidates}\n",
                    deadline_seconds,
                    reports.display()
                )
                .as_bytes(),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[cfg(target_os = "macos")]
fn crash_report_matches(bytes: &[u8], process: &NativeProcessIdentity, executable: &str) -> bool {
    if bytes.len() > 1024 * 1024 {
        return false;
    }
    // Apple .ips files contain a metadata object followed by a separate report object.
    let mut documents =
        serde_json::Deserializer::from_slice(bytes).into_iter::<serde_json::Value>();
    let Some(Ok(first)) = documents.next() else {
        return false;
    };
    let report = if first.get("pid").is_some() {
        first
    } else {
        let Some(Ok(report)) = documents.next() else {
            return false;
        };
        report
    };
    if documents.next().is_some()
        || report.get("pid").and_then(serde_json::Value::as_u64) != Some(u64::from(process.pid))
        || report.get("procPath").and_then(serde_json::Value::as_str) != Some(executable)
    {
        return false;
    }
    let Some(start) = process.start_time.parse::<u64>().ok() else {
        return false;
    };
    let launch = report
        .get("procLaunch")
        .and_then(serde_json::Value::as_str)
        .and_then(apple_timestamp_micros);
    let capture = report
        .get("captureTime")
        .and_then(serde_json::Value::as_str)
        .and_then(apple_timestamp_micros);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_micros()).ok());
    // procLaunch is printed at millisecond precision; process identity retains microseconds.
    matches!((launch, capture, now), (Some(launch), Some(capture), Some(now))
        if launch / 1000 == start / 1000 && capture >= start && capture <= now)
}

#[cfg(target_os = "macos")]
fn apple_timestamp_micros(text: &str) -> Option<u64> {
    let (date, rest) = text.split_once(' ')?;
    let (clock, zone) = rest.split_once(' ')?;
    let date = date
        .split('-')
        .map(str::parse::<i64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let (clock, fraction) = clock.split_once('.')?;
    let clock = clock
        .split(':')
        .map(str::parse::<i64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if date.len() != 3
        || clock.len() != 3
        || !(1970..=9999).contains(&date[0])
        || !(1..=12).contains(&date[1])
        || !(1..=31).contains(&date[2])
        || !(0..24).contains(&clock[0])
        || !(0..60).contains(&clock[1])
        || !(0..60).contains(&clock[2])
        || fraction.is_empty()
        || fraction.len() > 6
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || zone.len() != 5
        || !matches!(zone.as_bytes()[0], b'+' | b'-')
    {
        return None;
    }
    let leap = date[0] % 4 == 0 && (date[0] % 100 != 0 || date[0] % 400 == 0);
    let last_day = match date[1] {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if date[2] > last_day {
        return None;
    }
    let offset_hours = zone.get(1..3)?.parse::<i64>().ok()?;
    let offset_minutes = zone.get(3..5)?.parse::<i64>().ok()?;
    if offset_hours > 23 || offset_minutes > 59 {
        return None;
    }
    let year = date[0] - i64::from(date[1] <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let month = date[1] + if date[1] > 2 { -3 } else { 9 };
    let doy = (153 * month + 2) / 5 + date[2] - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    let offset =
        (offset_hours * 60 + offset_minutes) * 60 * if zone.starts_with('-') { -1 } else { 1 };
    let seconds = days
        .checked_mul(86400)?
        .checked_add(clock[0] * 3600 + clock[1] * 60 + clock[2])?
        .checked_sub(offset)?;
    let fraction = fraction
        .parse::<u64>()
        .ok()?
        .checked_mul(10u64.pow(6 - fraction.len() as u32))?;
    u64::try_from(seconds)
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(fraction)
}

/// Other platforms retain nothing here; their crash artefacts are configured
/// outside this harness.
#[cfg(not(target_os = "macos"))]
fn retain_crash_report(
    _root: &Path,
    _process: &NativeProcessIdentity,
    _executable: &str,
) -> Result<(), String> {
    Ok(())
}

fn publish_failure_manifest(
    context: &FailureManifestContext<'_>,
    contract: NativeAcceptanceFailureContract,
    error: &str,
) -> Result<PathBuf, String> {
    if context.child.signal.is_some() {
        // Retain before the inventory runs, so the report is indexed with the
        // rest of the evidence rather than appearing as an unexpected file.
        let executable = context
            .command
            .first()
            .ok_or("crash diagnostic has no child executable")?;
        if let Err(retention) =
            retain_crash_report(context.root, &context.child.process, executable)
        {
            return publish_failure_without_crash(
                context,
                contract,
                &format!("{error}; crash diagnostic: {retention}"),
            );
        }
    }
    publish_failure_without_crash(context, contract, error)
}

fn publish_failure_without_crash(
    context: &FailureManifestContext<'_>,
    contract: NativeAcceptanceFailureContract,
    error: &str,
) -> Result<PathBuf, String> {
    let manifest = NativeAcceptanceFailureManifest {
        schema: NATIVE_ACCEPTANCE_FAILURE_SCHEMA.to_string(),
        command: context.command.to_vec(),
        // The child runs with a cleared environment: nothing is set for it.
        environment: BTreeMap::new(),
        executable: context.executable.clone(),
        script: context.script.clone(),
        content_package: context.content_package.clone(),
        runtime_contract: context.runtime_contract,
        acceptance_policy: context.acceptance_policy,
        retained_files: native_acceptance_failure_inventory(
            context.root,
            context.runtime_contract.inventory_limits,
        )
        .map_err(|cause| format!("inventory failed native acceptance failure: {cause:?}"))?,
        child: context.child.clone(),
        failure_contract: contract,
        error: error.to_string(),
        passed: false,
    };
    validate_native_acceptance_failure_bundle(context.root, &manifest)
        .map_err(|cause| format!("self-validate failed native acceptance: {cause:?}"))?;
    let manifest_path = context.root.join("native-acceptance-failure.json");
    write_json_atomic(&manifest_path, &manifest)?;
    Ok(manifest_path)
}

fn find_content_package(content: &Path) -> Result<PathBuf, String> {
    let mut packages = Vec::new();
    for entry in fs::read_dir(content)
        .map_err(|error| format!("read content directory {}: {error}", content.display()))?
    {
        let entry = entry.map_err(|error| format!("read content entry: {error}"))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("inspect content entry {}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(format!(
                "content directory contains a non-regular entry: {}",
                path.display()
            ));
        }
        if path.extension().and_then(|value| value.to_str()) == Some("uqm") {
            packages.push(path);
        }
    }
    if packages.len() != 1 {
        return Err(format!(
            "content directory must contain exactly one .uqm package, found {}",
            packages.len()
        ));
    }
    Ok(packages.remove(0))
}

fn content_version_from_filename(filename: &std::ffi::OsStr) -> Result<&str, String> {
    let filename = filename
        .to_str()
        .ok_or_else(|| "content package filename is not UTF-8".to_string())?;
    let version = filename
        .strip_prefix("uqm-")
        .and_then(|value| value.strip_suffix("-content.uqm"))
        .ok_or_else(|| "content package filename does not encode its version".to_string())?;
    if version.is_empty()
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return Err("content package filename has an invalid version".to_string());
    }
    Ok(version)
}

#[derive(Clone, Copy)]
enum MaterializedEntryKind {
    File,
    Directory,
}

struct MaterializedEntry {
    relative_path: PathBuf,
    kind: MaterializedEntryKind,
}

struct MaterializedContent {
    root: std::os::fd::OwnedFd,
    entries: Vec<MaterializedEntry>,
    top_level: std::collections::BTreeSet<std::ffi::OsString>,
}

impl MaterializedContent {
    fn cleanup(&mut self) -> Result<(), String> {
        use std::os::fd::AsFd as _;

        while let Some(entry) = self.entries.pop() {
            let removal = (|| -> Result<(), String> {
                let (parent, filename) = open_relative_parent(&self.root, &entry.relative_path)?;
                let flags = match entry.kind {
                    MaterializedEntryKind::File => 0,
                    MaterializedEntryKind::Directory => sys::AT_REMOVEDIR,
                };
                sys::fs::unlink_at(parent.as_fd(), &filename, flags).map_err(|error| {
                    format!(
                        "remove materialized content {}: {error}",
                        entry.relative_path.display()
                    )
                })
            })();
            if let Err(error) = removal {
                self.entries.push(entry);
                return Err(error);
            }
        }
        Ok(())
    }

    fn is_removed(&self) -> Result<bool, String> {
        use std::os::fd::AsFd as _;
        use std::os::unix::ffi::OsStrExt as _;

        for name in &self.top_level {
            let name = std::ffi::CString::new(name.as_bytes())
                .map_err(|_| "materialized top-level name contains a NUL byte".to_string())?;
            let present =
                sys::fs::exists_at_no_follow(self.root.as_fd(), &name).map_err(|error| {
                    format!(
                        "inspect materialized content {}: {error}",
                        name.to_string_lossy()
                    )
                })?;
            if present {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl Drop for MaterializedContent {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn materialize_content_package(
    package: &Path,
    content_root: &Path,
    budget_bytes: u64,
    expected: Option<&NativeRetainedInput>,
) -> Result<MaterializedContent, String> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW);
    let mut package_file = options
        .open(package)
        .map_err(|error| format!("open content package {}: {error}", package.display()))?;
    let metadata = package_file
        .metadata()
        .map_err(|error| format!("inspect content package {}: {error}", package.display()))?;
    if !metadata.is_file() {
        return Err(format!(
            "content package is not a regular file: {}",
            package.display()
        ));
    }
    if let Some(expected) = expected {
        let mut digest = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let read = package_file
                .read(&mut buffer)
                .map_err(|error| format!("hash content package {}: {error}", package.display()))?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
        }
        if metadata.len() != expected.byte_length
            || format!("{:x}", digest.finalize()) != expected.sha256
        {
            return Err("retained content package changed before archive parsing".to_string());
        }
        package_file
            .rewind()
            .map_err(|error| format!("rewind content package {}: {error}", package.display()))?;
    }
    let mut archive = zip::ZipArchive::new(package_file)
        .map_err(|error| format!("parse content package {}: {error}", package.display()))?;
    let root = open_directory_path_nofollow(content_root)?;
    let mut materialized = MaterializedContent {
        root,
        entries: Vec::new(),
        top_level: std::collections::BTreeSet::new(),
    };
    let extraction = extract_archive(&mut archive, &mut materialized, budget_bytes);
    if let Err(error) = extraction {
        return match materialized.cleanup() {
            Ok(()) => Err(error),
            Err(cleanup) => Err(format!(
                "{error}; partial content cleanup failed: {cleanup}"
            )),
        };
    }
    Ok(materialized)
}

fn extract_archive(
    archive: &mut zip::ZipArchive<fs::File>,
    materialized: &mut MaterializedContent,
    budget_bytes: u64,
) -> Result<(), String> {
    if archive.len() > MAX_CONTENT_ARCHIVE_ENTRIES {
        return Err(format!(
            "content package contains more than {MAX_CONTENT_ARCHIVE_ENTRIES} entries"
        ));
    }
    let mut declared_expanded = 0_u64;
    let mut written_expanded = 0_u64;
    let mut name_bytes = 0_u64;
    let mut seen = std::collections::BTreeSet::new();
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("read content package entry {index}: {error}"))?;
        let entry_name_bytes = entry.name_raw().len();
        if entry_name_bytes > MAX_CONTENT_ARCHIVE_ENTRY_NAME_BYTES {
            return Err(format!(
                "content package entry {index} has an overlong name"
            ));
        }
        name_bytes = name_bytes
            .checked_add(entry_name_bytes as u64)
            .ok_or_else(|| "content package entry-name length overflowed".to_string())?;
        if name_bytes > MAX_CONTENT_ARCHIVE_NAME_BYTES {
            return Err(format!(
                "content package entry names exceed {MAX_CONTENT_ARCHIVE_NAME_BYTES} bytes"
            ));
        }
        let relative = validate_archive_entry(index, &entry)?;
        if !seen.insert(relative.clone()) {
            return Err(format!(
                "content package entry {index} duplicates an earlier path"
            ));
        }
        declared_expanded = declared_expanded
            .checked_add(entry.size())
            .ok_or_else(|| "content package expanded length overflowed".to_string())?;
        if declared_expanded > budget_bytes {
            return Err(format!(
                "content package exceeds expansion budget {budget_bytes}"
            ));
        }
        let first = relative
            .components()
            .next()
            .ok_or_else(|| format!("content package entry {index} has an empty path"))?;
        materialized
            .top_level
            .insert(first.as_os_str().to_os_string());
        if entry.is_dir() {
            ensure_directories(materialized, &relative)?;
        } else {
            let expected = entry.size();
            extract_archive_file(
                materialized,
                &relative,
                &mut entry,
                expected,
                &mut written_expanded,
                budget_bytes,
            )?;
        }
    }
    Ok(())
}

fn validate_archive_entry(
    index: usize,
    entry: &zip::read::ZipFile<'_, fs::File>,
) -> Result<PathBuf, String> {
    let relative = entry
        .enclosed_name()
        .ok_or_else(|| format!("content package entry {index} has an unsafe path"))?
        .to_path_buf();
    let Some(std::path::Component::Normal(first)) = relative.components().next() else {
        return Err(format!(
            "content package entry {index} has an empty or unsafe path"
        ));
    };
    if first == "version" || first == "packages" {
        return Err(format!(
            "content package entry {index} conflicts with retained input layout"
        ));
    }
    if let Some(mode) = entry.unix_mode() {
        let kind = u64::from(mode) & u64::from(sys::S_IFMT);
        let expected = if entry.is_dir() {
            u64::from(sys::S_IFDIR)
        } else {
            u64::from(sys::S_IFREG)
        };
        if kind != 0 && kind != expected {
            return Err(format!(
                "content package entry {index} has an unsupported or contradictory Unix file type"
            ));
        }
    }
    Ok(relative)
}

fn extract_archive_file<R: io::Read>(
    materialized: &mut MaterializedContent,
    relative: &Path,
    input: &mut R,
    expected: u64,
    written_expanded: &mut u64,
    budget_bytes: u64,
) -> Result<(), String> {
    let (parent, filename) = ensure_parent_directories(materialized, relative)?;
    let mut output = create_file_at(&parent, &filename, relative)?;
    materialized.entries.push(MaterializedEntry {
        relative_path: relative.to_path_buf(),
        kind: MaterializedEntryKind::File,
    });
    let mut buffer = [0_u8; 64 * 1024];
    let mut written = 0_u64;
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|error| format!("extract content entry {}: {error}", relative.display()))?;
        if read == 0 {
            break;
        }
        written = written
            .checked_add(read as u64)
            .ok_or_else(|| "content entry written length overflowed".to_string())?;
        *written_expanded = written_expanded
            .checked_add(read as u64)
            .ok_or_else(|| "content package written length overflowed".to_string())?;
        if written > expected || *written_expanded > budget_bytes {
            return Err(format!(
                "content entry {} exceeds the authority expansion budget",
                relative.display()
            ));
        }
        output
            .write_all(&buffer[..read])
            .map_err(|error| format!("extract content entry {}: {error}", relative.display()))?;
    }
    if written != expected {
        return Err(format!(
            "content entry {} length changed during extraction",
            relative.display()
        ));
    }
    use std::os::unix::fs::PermissionsExt as _;
    output
        .set_permissions(fs::Permissions::from_mode(0o640))
        .and_then(|()| output.sync_all())
        .map_err(|error| format!("publish content entry {}: {error}", relative.display()))
}

fn ensure_parent_directories(
    materialized: &mut MaterializedContent,
    relative: &Path,
) -> Result<(std::os::fd::OwnedFd, std::ffi::CString), String> {
    let parent = relative
        .parent()
        .ok_or_else(|| format!("content entry has no parent: {}", relative.display()))?;
    let directory = ensure_directories(materialized, parent)?;
    let filename = relative
        .file_name()
        .ok_or_else(|| format!("content entry has no filename: {}", relative.display()))?;
    Ok((directory, component_cstring(filename)?))
}

fn ensure_directories(
    materialized: &mut MaterializedContent,
    relative: &Path,
) -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::AsFd as _;

    let mut current = duplicate_fd(&materialized.root)?;
    let mut traversed = PathBuf::new();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(format!("unsafe content directory {}", relative.display()));
        };
        let name_c = component_cstring(name)?;
        traversed.push(name);
        let created = match sys::fs::make_directory_at(current.as_fd(), &name_c, 0o700) {
            Ok(()) => {
                materialized.entries.push(MaterializedEntry {
                    relative_path: traversed.clone(),
                    kind: MaterializedEntryKind::Directory,
                });
                true
            }
            Err(error) if error.raw_os_error() == Some(sys::EEXIST) => false,
            Err(error) => {
                return Err(format!(
                    "create content directory {}: {error}",
                    traversed.display()
                ));
            }
        };
        current = open_directory_at(&current, &name_c, &traversed)?;
        if created {
            sys::fs::change_mode(current.as_fd(), 0o750).map_err(|error| {
                format!("publish content directory {}: {error}", traversed.display())
            })?;
        }
    }
    Ok(current)
}

fn open_directory_path_nofollow(path: &Path) -> Result<std::os::fd::OwnedFd, String> {
    let resolved;
    let path = if path.is_absolute() {
        let parent = path
            .parent()
            .ok_or_else(|| format!("content root has no parent directory: {}", path.display()))?;
        let name = path
            .file_name()
            .ok_or_else(|| format!("content root has no directory name: {}", path.display()))?;
        resolved = fs::canonicalize(parent)
            .map_err(|error| format!("resolve content-root parent {}: {error}", parent.display()))?
            .join(name);
        resolved.as_path()
    } else {
        path
    };
    let mut current = if path.is_absolute() {
        open_directory_raw(c"/", Path::new("/"))?
    } else {
        open_directory_raw(c".", Path::new("."))?
    };
    for component in path.components() {
        match component {
            std::path::Component::RootDir | std::path::Component::CurDir => continue,
            std::path::Component::Normal(name) => {
                current = open_directory_at(&current, &component_cstring(name)?, path)?;
            }
            _ => return Err(format!("unsafe content root path: {}", path.display())),
        }
    }
    Ok(current)
}

fn open_relative_parent(
    root: &std::os::fd::OwnedFd,
    relative: &Path,
) -> Result<(std::os::fd::OwnedFd, std::ffi::CString), String> {
    let mut current = duplicate_fd(root)?;
    let parent = relative.parent().unwrap_or_else(|| Path::new(""));
    for component in parent.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(format!("unsafe materialized path: {}", relative.display()));
        };
        current = open_directory_at(&current, &component_cstring(name)?, parent)?;
    }
    let filename = relative
        .file_name()
        .ok_or_else(|| format!("materialized path has no filename: {}", relative.display()))?;
    Ok((current, component_cstring(filename)?))
}

fn open_directory_raw(
    path: &std::ffi::CStr,
    display: &Path,
) -> Result<std::os::fd::OwnedFd, String> {
    sys::fd::open(
        path,
        sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC | sys::O_NOFOLLOW,
    )
    .map_err(|error| format!("open content directory {}: {error}", display.display()))
}

fn open_directory_at(
    parent: &std::os::fd::OwnedFd,
    name: &std::ffi::CStr,
    display: &Path,
) -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::AsFd as _;

    sys::fd::open_at(
        parent.as_fd(),
        name,
        sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC | sys::O_NOFOLLOW,
        0,
    )
    .map_err(|error| format!("open content directory {}: {error}", display.display()))
}

fn create_file_at(
    parent: &std::os::fd::OwnedFd,
    name: &std::ffi::CStr,
    display: &Path,
) -> Result<fs::File, String> {
    use std::os::fd::AsFd as _;

    sys::fd::open_at(
        parent.as_fd(),
        name,
        sys::O_WRONLY | sys::O_CREAT | sys::O_EXCL | sys::O_CLOEXEC | sys::O_NOFOLLOW,
        0o600,
    )
    .map(fs::File::from)
    .map_err(|error| format!("create content entry {}: {error}", display.display()))
}

fn duplicate_fd(fd: &std::os::fd::OwnedFd) -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::AsFd as _;

    sys::fd::duplicate_close_on_exec(fd.as_fd())
        .map_err(|error| format!("duplicate content directory descriptor: {error}"))
}

fn component_cstring(value: &std::ffi::OsStr) -> Result<std::ffi::CString, String> {
    use std::os::unix::ffi::OsStrExt as _;

    std::ffi::CString::new(value.as_bytes())
        .map_err(|_| "content path component contains a NUL byte".to_string())
}

struct FreshRoot {
    previous_directory: std::os::fd::OwnedFd,
    _directory: std::os::fd::OwnedFd,
}

impl FreshRoot {
    fn path(&self) -> &Path {
        Path::new(".")
    }
}

impl Drop for FreshRoot {
    fn drop(&mut self) {
        use std::os::fd::AsFd as _;

        // The process is exiting after a production run. Tests need the restore
        // so a bound-root check cannot affect later cases in the same binary.
        if let Err(error) = sys::fs::change_directory(self.previous_directory.as_fd()) {
            eprintln!("uqm-native-acceptance: restore working directory: {error}");
        }
    }
}

fn create_fresh_root(root: &Path) -> Result<FreshRoot, String> {
    use std::ffi::CString;
    use std::os::fd::AsFd as _;
    use std::os::unix::ffi::OsStrExt as _;

    let requested_parent = root
        .parent()
        .ok_or_else(|| format!("evidence root has no parent: {}", root.display()))?;
    let parent_path = fs::canonicalize(requested_parent).map_err(|error| {
        format!(
            "resolve evidence root parent {}: {error}",
            requested_parent.display()
        )
    })?;
    let filename_os = root
        .file_name()
        .ok_or_else(|| format!("evidence root has no filename: {}", root.display()))?;
    let parent = CString::new(parent_path.as_os_str().as_bytes())
        .map_err(|_| "evidence root parent contains a NUL byte".to_string())?;
    let filename = CString::new(filename_os.as_bytes())
        .map_err(|_| "evidence root filename contains a NUL byte".to_string())?;
    let parent_fd = sys::fd::open(
        &parent,
        sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC | sys::O_NOFOLLOW,
    )
    .map_err(|error| format!("open evidence root parent: {error}"))?;
    let previous_directory = sys::fd::open(c".", sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC)
        .map_err(|error| format!("bind current directory: {error}"))?;
    sys::fs::make_directory_at(parent_fd.as_fd(), &filename, 0o700)
        .map_err(|error| format!("create evidence root: {error}"))?;
    let remove_partial_root = || {
        let _ = sys::fs::unlink_at(parent_fd.as_fd(), &filename, sys::AT_REMOVEDIR);
    };
    let directory = sys::fd::open_at(
        parent_fd.as_fd(),
        &filename,
        sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC | sys::O_NOFOLLOW,
        0,
    )
    .map_err(|error| {
        remove_partial_root();
        format!("bind evidence root: {error}")
    })?;
    sys::fs::change_mode(directory.as_fd(), 0o750).map_err(|error| {
        remove_partial_root();
        format!("publish evidence root: {error}")
    })?;
    sys::fs::change_directory(directory.as_fd()).map_err(|error| {
        remove_partial_root();
        format!("enter bound evidence root: {error}")
    })?;
    Ok(FreshRoot {
        previous_directory,
        _directory: directory,
    })
}

fn validate_shared_linked_build(
    root: &Path,
    shared: &super::native_artifacts::SharedInputs,
    executable: &NativeRetainedInput,
    limit: u64,
) -> Result<(), String> {
    let read = |name: &str| shared.read(root, &format!("inputs/linked-build/{name}"), limit);
    let receipt: NativeLinkedBuildReceipt =
        serde_json::from_slice(&read("linked-build-receipt.json")?)
            .map_err(|error| error.to_string())?;
    validate_linked_build_receipt(&receipt, executable)?;
    validate_linked_build_cargo_messages(&receipt, &read("cargo-messages.jsonl")?)?;
    for expected in [
        &receipt.cargo_messages,
        &receipt.rust_archive,
        &receipt.cargo_manifest,
        &receipt.cargo_lock,
    ] {
        let bytes = shared.read(root, &expected.relative_path, limit)?;
        if bytes.len() as u64 != expected.byte_length || sha256_hex(&bytes) != expected.sha256 {
            return Err("shared linked-build member differs from exact build receipt".into());
        }
    }
    Ok(())
}

fn retain_linked_build_proof(
    source_root: &Path,
    destination_root: &Path,
    executable: &NativeRetainedInput,
    member_limit: u64,
) -> Result<(), String> {
    let receipt_path = source_root.join("linked-build-receipt.json");
    let receipt_bytes = read_bounded_regular(&receipt_path, member_limit)
        .map_err(|error| format!("read linked-build receipt: {error:?}"))?;
    let receipt: NativeLinkedBuildReceipt = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("parse linked-build receipt: {error}"))?;
    validate_linked_build_receipt(&receipt, executable)?;
    let cargo_messages =
        read_bounded_regular(&source_root.join("cargo-messages.jsonl"), member_limit)
            .map_err(|error| format!("read linked-build Cargo messages: {error:?}"))?;
    validate_linked_build_cargo_messages(&receipt, &cargo_messages)?;
    let members = [
        ("cargo-messages.jsonl", &receipt.cargo_messages),
        ("rust-archive.rlib", &receipt.rust_archive),
        ("Cargo.toml", &receipt.cargo_manifest),
        ("Cargo.lock", &receipt.cargo_lock),
    ];
    let mut retained = Vec::new();
    let retention = (|| -> Result<(), String> {
        for (filename, expected) in members {
            if expected.byte_length > member_limit {
                return Err(format!(
                    "linked-build member {filename} exceeds authority limit"
                ));
            }
            let source = source_root.join(filename);
            let destination = destination_root.join(filename);
            copy_regular_bounded(&source, &destination, member_limit)?;
            retained.push(destination.clone());
            validate_linked_build_member(&destination, expected)?;
        }
        let retained_receipt = destination_root.join("linked-build-receipt.json");
        write_bytes_atomic_noclobber(&retained_receipt, &receipt_bytes)?;
        retained.push(retained_receipt);
        Ok(())
    })();
    if let Err(error) = retention {
        let cleanup_errors: Vec<_> = retained
            .iter()
            .rev()
            .filter_map(|path| {
                fs::remove_file(path)
                    .err()
                    .map(|cleanup| format!("{}: {cleanup}", path.display()))
            })
            .collect();
        return if cleanup_errors.is_empty() {
            Err(error)
        } else {
            Err(format!(
                "{error}; linked-build retention cleanup failed: {}",
                cleanup_errors.join(", ")
            ))
        };
    }
    Ok(())
}

fn validate_linked_build_receipt(
    receipt: &NativeLinkedBuildReceipt,
    executable: &NativeRetainedInput,
) -> Result<(), String> {
    if receipt.schema != NATIVE_LINKED_BUILD_RECEIPT_SCHEMA
        || receipt.source_sha.len() != 40
        || !receipt
            .source_sha
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || receipt.feature != "audio_heart,debug-process"
        || receipt.executable != *executable
        || !Path::new(&receipt.cargo_executable_path).is_absolute()
        || !Path::new(&receipt.cargo_rust_archive_path).is_absolute()
        || !Path::new(&receipt.cargo_out_dir).is_absolute()
    {
        return Err("linked-build receipt contract or executable identity differs".to_string());
    }
    let arguments = receipt
        .cargo_command
        .get(1..)
        .ok_or_else(|| "linked-build Cargo command is empty".to_string())?;
    if !super::native_window::native_linked_build_arguments_match(arguments) {
        return Err("linked-build Cargo command is not the strict linked-test build".to_string());
    }
    let expected_paths = [
        (
            "inputs/linked-build/cargo-messages.jsonl",
            &receipt.cargo_messages,
        ),
        (
            "inputs/linked-build/rust-archive.rlib",
            &receipt.rust_archive,
        ),
        ("inputs/linked-build/Cargo.toml", &receipt.cargo_manifest),
        ("inputs/linked-build/Cargo.lock", &receipt.cargo_lock),
    ];
    if expected_paths
        .into_iter()
        .any(|(path, input)| input.relative_path != path || !valid_sha256(&input.sha256))
    {
        return Err("linked-build receipt has an invalid retained member identity".to_string());
    }
    Ok(())
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn validate_linked_build_cargo_messages(
    receipt: &NativeLinkedBuildReceipt,
    bytes: &[u8],
) -> Result<(), String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| format!("linked-build Cargo messages are not UTF-8: {error}"))?;
    let messages: Vec<serde_json::Value> = text
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .map_err(|error| format!("invalid linked-build Cargo message: {error}"))
        })
        .collect::<Result<_, _>>()?;
    let package_ids: std::collections::BTreeSet<_> = messages
        .iter()
        .filter(|message| {
            message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "uqm"
                && cargo_target_has_kind(message, "bin")
                && message["executable"].as_str() == Some(receipt.cargo_executable_path.as_str())
        })
        .filter_map(|message| message["package_id"].as_str().map(str::to_string))
        .collect();
    let mut package_ids = package_ids.into_iter();
    let (Some(package_id), None) = (package_ids.next(), package_ids.next()) else {
        return Err("linked-build Cargo capture has no unique UQM package identity".to_string());
    };
    // The SDL probe build script whose OUT_DIR the receipt records is uqm-platform's.
    let build_package = package_id.replace("#uqm@", "/crates/platform#uqm-platform@");
    let mut executables = std::collections::BTreeSet::new();
    let mut rust_archives = std::collections::BTreeSet::new();
    let mut out_dirs = std::collections::BTreeSet::new();
    let mut build_finished = Vec::new();
    for message in &messages {
        match message["reason"].as_str() {
            Some("compiler-artifact")
                if message["package_id"].as_str() == Some(package_id.as_str())
                    && message["target"]["name"] == "uqm"
                    && cargo_target_has_kind(message, "bin") =>
            {
                if let Some(path) = message["executable"].as_str() {
                    executables.insert(path.to_string());
                }
            }
            Some("compiler-artifact")
                if message["package_id"].as_str() == Some(package_id.as_str())
                    && message["target"]["name"] == "uqm_rust"
                    && cargo_target_has_kind(message, "rlib") =>
            {
                for path in message["filenames"].as_array().into_iter().flatten() {
                    let Some(path) = path.as_str() else { continue };
                    let filename = Path::new(path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default();
                    if filename.starts_with("libuqm_rust-") && filename.ends_with(".rlib") {
                        rust_archives.insert(path.to_string());
                    }
                }
            }
            Some("build-script-executed")
                if message["package_id"].as_str() == Some(build_package.as_str()) =>
            {
                if let Some(path) = message["out_dir"].as_str() {
                    out_dirs.insert(path.to_string());
                }
            }
            Some("build-finished") => build_finished.push(message["success"] == true),
            _ => {}
        }
    }
    if executables != BTreeSet::from([receipt.cargo_executable_path.clone()])
        || rust_archives != BTreeSet::from([receipt.cargo_rust_archive_path.clone()])
        || out_dirs != BTreeSet::from([receipt.cargo_out_dir.clone()])
        || build_finished != [true]
    {
        return Err("linked-build Cargo capture differs from the receipt".to_string());
    }
    Ok(())
}

fn cargo_target_has_kind(message: &serde_json::Value, expected: &str) -> bool {
    message["target"]["kind"]
        .as_array()
        .is_some_and(|kinds| kinds.iter().any(|kind| kind == expected))
}

fn validate_linked_build_member(path: &Path, expected: &NativeRetainedInput) -> Result<(), String> {
    let (byte_length, sha256) = regular_file_identity(path)?;
    if byte_length != expected.byte_length || sha256 != expected.sha256 {
        return Err(format!(
            "retained linked-build member {} differs from its receipt",
            path.display()
        ));
    }
    Ok(())
}

fn copy_executable_bounded(source: &Path, destination: &Path, limit: u64) -> Result<(), String> {
    copy_regular_bounded(source, destination, limit)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

        let mut options = fs::OpenOptions::new();
        options
            .read(true)
            .custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW);
        let file = match options.open(destination) {
            Ok(file) => file,
            Err(error) => {
                return copy_failure_cleanup(
                    destination,
                    format!(
                        "open retained executable {} for mode binding: {error}",
                        destination.display()
                    ),
                );
            }
        };
        if let Err(error) = file.set_permissions(fs::Permissions::from_mode(0o550)) {
            drop(file);
            return copy_failure_cleanup(
                destination,
                format!(
                    "set retained executable mode on {}: {error}",
                    destination.display()
                ),
            );
        }
        let metadata = match file.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                drop(file);
                return copy_failure_cleanup(
                    destination,
                    format!(
                        "inspect retained executable {} after mode binding: {error}",
                        destination.display()
                    ),
                );
            }
        };
        if !metadata.is_file() || metadata.permissions().mode() & 0o7777 != 0o550 {
            drop(file);
            return copy_failure_cleanup(
                destination,
                format!(
                    "retained executable {} does not have exact mode 0550",
                    destination.display()
                ),
            );
        }
    }
    Ok(())
}

fn copy_regular_bounded(source: &Path, destination: &Path, limit: u64) -> Result<(), String> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut input_options = fs::OpenOptions::new();
    input_options.read(true);
    #[cfg(unix)]
    input_options.custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW);
    let input = input_options
        .open(source)
        .map_err(|error| format!("open linked-build input {}: {error}", source.display()))?;
    let metadata = input
        .metadata()
        .map_err(|error| format!("inspect linked-build input {}: {error}", source.display()))?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(format!(
            "linked-build input is not a bounded regular file: {}",
            source.display()
        ));
    }
    copy_bounded_reader(input, source, destination, metadata.len(), limit)
}

fn copy_bounded_reader<R: io::Read>(
    input: R,
    source: &Path,
    destination: &Path,
    expected_length: u64,
    limit: u64,
) -> Result<(), String> {
    if expected_length > limit {
        return Err("copy exceeds member bound".into());
    }
    super::native_budget::reserve(destination, expected_length)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| {
            format!(
                "create linked-build input {}: {error}",
                destination.display()
            )
        })?;
    let mut input = input;
    let copied = match io::copy(&mut input.by_ref().take(expected_length), &mut output) {
        Ok(copied) => copied,
        Err(error) => {
            drop(output);
            return copy_failure_cleanup(
                destination,
                format!("copy linked-build input {}: {error}", source.display()),
            );
        }
    };
    let mut extra = [0_u8; 1];
    if copied > limit || copied != expected_length || !matches!(input.read(&mut extra), Ok(0)) {
        drop(output);
        return copy_failure_cleanup(
            destination,
            format!(
                "linked-build input {} changed length or exceeded its limit",
                source.display()
            ),
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Err(error) = output.set_permissions(fs::Permissions::from_mode(0o640)) {
            drop(output);
            return copy_failure_cleanup(
                destination,
                format!(
                    "publish linked-build input {}: {error}",
                    destination.display()
                ),
            );
        }
    }
    if let Err(error) = output.sync_all() {
        drop(output);
        return copy_failure_cleanup(
            destination,
            format!("sync linked-build input {}: {error}", destination.display()),
        );
    }
    Ok(())
}

fn copy_failure_cleanup(destination: &Path, failure: String) -> Result<(), String> {
    match fs::remove_file(destination) {
        Ok(()) => Err(failure),
        Err(error) => Err(format!(
            "{failure}; remove partial linked-build input {}: {error}",
            destination.display()
        )),
    }
}

/// How strictly a publication's own trace-prefix commitment is enforced.
///
/// The committed-prefix publication (v2 legacy or v3 token-bearing) is the
/// only shape the future Linux consumer may accept; the macOS session still
/// tolerates a v1 publication that carries no trace commitment.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckpointPolicy {
    PermissivePrefix,
    CommittedPrefixOnly,
}

/// Verify the committed trace prefix a publication claims against the journal
/// bytes observed now, and report the checkpoint obligations it newly commits.
///
/// Shared by the macOS observation path and the future Linux consumer. The
/// cursor and the semantic claim travel with the session so a caller that
/// polls the same journal keeps its incremental parse.
fn verify_checkpoint_prefix(
    cursor: &mut super::native_trace_cursor::TraceCursor,
    trace_path: &Path,
    trace_limit: u64,
    plan: Option<&super::native_checkpoint::NativeCheckpointPlan>,
    state: &NativeWindowChildState,
    handled_checkpoints: usize,
    policy: CheckpointPolicy,
) -> io::Result<Vec<usize>> {
    Ok(verified_checkpoints(
        cursor,
        trace_path,
        trace_limit,
        plan,
        state,
        handled_checkpoints,
        policy,
    )?
    .into_iter()
    .map(|checkpoint| checkpoint.action_index)
    .collect())
}

#[derive(Debug, PartialEq, Eq)]
struct VerifiedCheckpoint {
    action_index: usize,
    reference: Option<super::native_checkpoint::CaptureReference>,
}

fn verified_checkpoints(
    cursor: &mut super::native_trace_cursor::TraceCursor,
    trace_path: &Path,
    trace_limit: u64,
    plan: Option<&super::native_checkpoint::NativeCheckpointPlan>,
    state: &NativeWindowChildState,
    handled_checkpoints: usize,
    policy: CheckpointPolicy,
) -> io::Result<Vec<VerifiedCheckpoint>> {
    verify_checkpoints_from(cursor, plan, state, handled_checkpoints, policy, || {
        read_regular_file_nofollow_bounded(trace_path, trace_limit).map_err(io::Error::other)
    })
}

fn verify_checkpoints_from<B: AsRef<[u8]>>(
    cursor: &mut super::native_trace_cursor::TraceCursor,
    plan: Option<&super::native_checkpoint::NativeCheckpointPlan>,
    state: &NativeWindowChildState,
    handled_checkpoints: usize,
    policy: CheckpointPolicy,
    read: impl FnOnce() -> io::Result<B>,
) -> io::Result<Vec<VerifiedCheckpoint>> {
    let strict = policy == CheckpointPolicy::CommittedPrefixOnly;
    if strict
        && (state.schema != super::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA
            || state.trace_prefix.is_none())
    {
        return Err(io::Error::other(
            "native publication has no committed trace prefix",
        ));
    }
    let Some(plan) = plan else {
        return if strict {
            Err(io::Error::other(
                "native publication requires a checkpoint plan",
            ))
        } else {
            Ok(Vec::new())
        };
    };
    if state.semantic.trace_record_count == 0 {
        return if strict {
            Err(io::Error::other("native publication has no trace records"))
        } else {
            Ok(Vec::new())
        };
    }
    let observed = read()?;
    let bytes = observed.as_ref();
    // The candidate still owns the writable journal. Revalidate its current bytes.
    let prefix = match &state.trace_prefix {
        Some(claim) => claim
            .verify(bytes)
            .ok_or_else(|| io::Error::other("native trace prefix commitment mismatch"))?,
        None => bytes,
    };
    let count = usize::try_from(state.semantic.trace_record_count).map_err(io::Error::other)?;
    if strict
        && prefix
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .count()
            != count
    {
        return Err(io::Error::other(
            "native committed prefix record count differs from publication",
        ));
    }
    let claim = PrefixClaim {
        count,
        plan,
        semantic: &state.semantic,
        handled_checkpoints,
    };
    let verified = if strict {
        cursor.verify_prefix_with_references(prefix, &claim, true)
    } else {
        cursor.verify_prefix(prefix, &claim)
    }
    .map_err(prefix_error)?;
    if verified.committed < handled_checkpoints {
        return Err(io::Error::other("native committed checkpoints regressed"));
    }
    if verified
        .new_marker_frames
        .iter()
        .any(|frame| *frame != Some(state.committed_presentation))
    {
        return Err(io::Error::other(
            "native checkpoint missed its committed presentation",
        ));
    }
    let mut references = verified.capture_references.into_iter();
    Ok(plan.checkpoints[handled_checkpoints..verified.committed]
        .iter()
        .map(|item| VerifiedCheckpoint {
            action_index: item.action_index,
            reference: references.next().flatten(),
        })
        .collect())
}

/// Present a rejected publication prefix with the failure the controller reports.
fn prefix_error(error: PrefixError) -> io::Error {
    match error {
        PrefixError::Trace(error) => io::Error::other(error),
        PrefixError::Short | PrefixError::SemanticMismatch => {
            io::Error::other("native checkpoint trace cursor differs from publication")
        }
        PrefixError::Semantic(error) => io::Error::other(error),
        PrefixError::Checkpoint(message) => io::Error::other(message),
    }
}

fn read_regular_file_nofollow_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    super::native_window::read_regular_nofollow_bounded(path, limit)
        .map_err(|error| format!("read regular file {}: {error}", path.display()))
}

fn validate_expected_executable(
    retained: &NativeRetainedInput,
    expected_length: u64,
    expected_sha256: &str,
) -> Result<(), String> {
    if retained.byte_length != expected_length || retained.sha256 != expected_sha256 {
        return Err(
            "retained executable differs from the linked build output selected by xtask"
                .to_string(),
        );
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn regular_file_identity(path: &Path) -> Result<(u64, String), String> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW);
    let mut file = options
        .open(path)
        .map_err(|error| format!("open regular file {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("inspect opened file {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("path is not a regular file: {}", path.display()));
    }
    let mut digest = Sha256::new();
    let mut byte_length = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("read regular file {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        byte_length = byte_length
            .checked_add(count as u64)
            .ok_or_else(|| format!("regular file length overflow: {}", path.display()))?;
        digest.update(&buffer[..count]);
    }
    if byte_length != metadata.len() {
        return Err(format!(
            "regular file changed while reading: {}",
            path.display()
        ));
    }
    Ok((byte_length, format!("{:x}", digest.finalize())))
}

#[cfg(target_os = "macos")]
fn verify_spawned_executable(
    identity: &ProcessIdentity,
    expected_path: &Path,
    expected: &NativeRetainedInput,
) -> Result<(), String> {
    let backing_path = sys::process::executable_path(identity.pid).map_err(|error| {
        format!(
            "cannot resolve executable backing child PID {}: {error}",
            identity.pid
        )
    })?;
    let expected_canonical = expected_path
        .canonicalize()
        .map_err(|error| format!("canonicalize retained executable: {error}"))?;
    let backing_canonical = backing_path
        .canonicalize()
        .map_err(|error| format!("canonicalize child executable backing path: {error}"))?;
    if backing_canonical != expected_canonical {
        return Err(format!(
            "child executable backing path mismatch: expected {}, got {}",
            expected_canonical.display(),
            backing_canonical.display()
        ));
    }
    let (byte_length, sha256) = regular_file_identity(&backing_canonical)?;
    if byte_length != expected.byte_length || sha256 != expected.sha256 {
        return Err(
            "child executable backing identity contradicts retained executable".to_string(),
        );
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn verify_spawned_executable(
    _identity: &ProcessIdentity,
    _expected_path: &Path,
    _expected: &NativeRetainedInput,
) -> Result<(), String> {
    Err("native executable backing verification is supported only on macOS".to_string())
}

fn retained_input(root: &Path, path: &Path) -> Result<NativeRetainedInput, String> {
    let (byte_length, sha256) = relative_regular_file_identity(path)?;
    let relative = path
        .strip_prefix(root)
        .map_err(|_| format!("retained input escaped evidence root: {}", path.display()))?;
    Ok(NativeRetainedInput {
        relative_path: relative.to_string_lossy().into_owned(),
        byte_length,
        sha256,
    })
}

fn native_identity(identity: &ProcessIdentity, nonce: &str) -> NativeProcessIdentity {
    NativeProcessIdentity {
        pid: identity.pid,
        start_time: identity.start_time.clone(),
        executable_sha256: identity.executable_digest.clone(),
        nonce: nonce.to_string(),
    }
}

fn fresh_nonce() -> Result<String, String> {
    use std::io::Read as _;
    let mut random = [0_u8; 32];
    fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut random))
        .map_err(|error| format!("read OS randomness: {error}"))?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Files the game rewrites for every presentation without syncing them.
const LIVE_PUBLISHED_FILES: [&str; 3] = [
    "trace.jsonl",
    "native-window-state.json",
    "native-window-ack.json",
];

/// Flush a finished regular file to stable storage without following links.
fn sync_regular_file(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(sys::O_NOFOLLOW | sys::O_NONBLOCK)
        .open(path)
        .map_err(|error| format!("open {} for sync: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("inspect {} for sync: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    file.sync_all()
        .map_err(|error| format!("sync {}: {error}", path.display()))
}

fn trace_semantics(path: &Path, limit: u64) -> Result<(u64, u64), String> {
    let bytes = read_regular_file_nofollow_bounded(path, limit)?;
    if bytes.is_empty() || !bytes.ends_with(b"\n") {
        return Err("trace must be nonempty and newline terminated".to_string());
    }
    let text = std::str::from_utf8(&bytes).map_err(|error| format!("trace UTF-8: {error}"))?;
    let records = text
        .lines()
        .enumerate()
        .map(|(sequence, line)| {
            let record: TraceRecord = serde_json::from_str(line)
                .map_err(|error| format!("parse trace record: {error}"))?;
            if !record.has_valid_schema() || record.sequence != sequence as u64 {
                return Err("trace sequence/schema mismatch".to_string());
            }
            Ok(record)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let semantic = native_window_trace_semantic_snapshot(&records)
        .map_err(|error| format!("validate native trace semantics: {error:?}"))?;
    Ok((
        semantic.accepted_player_inputs,
        semantic.verified_battle_frames,
    ))
}

#[cfg(unix)]
fn opened_parent(path: &Path) -> Result<(std::os::fd::OwnedFd, std::ffi::CString), String> {
    use std::os::unix::ffi::OsStrExt as _;

    let parent = path
        .parent()
        .ok_or_else(|| format!("path has no parent: {}", path.display()))?;
    let filename = path
        .file_name()
        .ok_or_else(|| format!("path has no filename: {}", path.display()))?;
    let parent = std::ffi::CString::new(parent.as_os_str().as_bytes())
        .map_err(|_| format!("path parent contains NUL: {}", path.display()))?;
    let filename = std::ffi::CString::new(filename.as_bytes())
        .map_err(|_| format!("path filename contains NUL: {}", path.display()))?;
    let descriptor = sys::fd::open(
        &parent,
        sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC | sys::O_NOFOLLOW,
    )
    .map_err(|error| format!("open parent directory {}: {error}", path.display()))?;
    Ok((descriptor, filename))
}

#[cfg(unix)]
fn relative_regular_file_identity(path: &Path) -> Result<(u64, String), String> {
    use std::os::fd::AsFd as _;

    let (parent, filename) = opened_parent(path)?;
    let descriptor = sys::fd::open_at(
        parent.as_fd(),
        &filename,
        sys::O_RDONLY | sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK,
        0,
    )
    .map_err(|error| format!("open retained input {}: {error}", path.display()))?;
    let mut file = fs::File::from(descriptor);
    let metadata = file
        .metadata()
        .map_err(|error| format!("inspect retained input {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("retained input is not regular: {}", path.display()));
    }
    let mut digest = Sha256::new();
    let mut byte_length = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("read retained input {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        byte_length = byte_length
            .checked_add(count as u64)
            .ok_or_else(|| format!("retained input length overflow: {}", path.display()))?;
        digest.update(&buffer[..count]);
    }
    if byte_length != metadata.len() {
        return Err(format!(
            "retained input changed while reading: {}",
            path.display()
        ));
    }
    Ok((byte_length, format!("{:x}", digest.finalize())))
}

#[cfg(not(unix))]
fn relative_regular_file_identity(path: &Path) -> Result<(u64, String), String> {
    regular_file_identity(path)
}

#[cfg(unix)]
pub(super) fn write_bytes_atomic_noclobber(path: &Path, bytes: &[u8]) -> Result<(), String> {
    super::native_budget::reserve(path, bytes.len() as u64)?;
    use std::os::fd::AsFd as _;
    use std::os::unix::ffi::OsStringExt as _;
    use std::os::unix::fs::PermissionsExt as _;

    let (parent, filename) = opened_parent(path)?;
    let temporary_name = path
        .file_name()
        .ok_or_else(|| format!("path has no filename: {}", path.display()))?
        .to_os_string();
    let mut temporary_name = temporary_name.into_vec();
    temporary_name.extend_from_slice(b".tmp");
    let temporary_name = std::ffi::CString::new(temporary_name)
        .map_err(|_| format!("temporary path contains NUL: {}", path.display()))?;
    let descriptor = sys::fd::open_at(
        parent.as_fd(),
        &temporary_name,
        sys::O_WRONLY | sys::O_CREAT | sys::O_EXCL | sys::O_CLOEXEC | sys::O_NOFOLLOW,
        0o600,
    )
    .map_err(|error| format!("create temporary for {}: {error}", path.display()))?;
    let mut file = fs::File::from(descriptor);
    use std::io::Write as _;
    if let Err(error) = file
        .write_all(bytes)
        .and_then(|()| file.set_permissions(fs::Permissions::from_mode(0o640)))
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = sys::fs::unlink_at(parent.as_fd(), &temporary_name, 0);
        return Err(format!("write temporary for {}: {error}", path.display()));
    }
    drop(file);
    if let Err(error) = sys::fs::link_at(parent.as_fd(), &temporary_name, parent.as_fd(), &filename)
    {
        let _ = sys::fs::unlink_at(parent.as_fd(), &temporary_name, 0);
        return Err(format!("publish {}: {error}", path.display()));
    }
    sys::fs::unlink_at(parent.as_fd(), &temporary_name, 0)
        .map_err(|error| format!("remove temporary for {}: {error}", path.display()))?;
    sys::fs::sync(parent.as_fd())
        .map_err(|error| format!("sync parent for {}: {error}", path.display()))?;
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn write_bytes_atomic_noclobber(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|error| format!("create {}: {error}", path.display()))?;
    use std::io::Write as _;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("write {}: {error}", path.display()))
}

fn write_json_atomic(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|error| format!("serialize {}: {error}", path.display()))?;
    bytes.push(b'\n');
    write_bytes_atomic_noclobber(path, &bytes)
}

#[cfg(test)]
mod tests;

#[cfg(all(test, target_os = "macos"))]
mod crash_identity_regressions;

#[cfg(test)]
mod addon_tests;
