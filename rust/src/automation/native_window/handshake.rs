//! The live handshake between the game and its observer.

use super::files::{is_lower_hex, read_regular_nofollow_bounded};
use super::output_directory::{BoundOutputDirectory, DirectoryChangeWake};
use super::proof::validate_bounds;
use super::{
    NativeAcceptancePolicy, NativeWindowAck, NativeWindowBounds, NativeWindowChildState,
    NativeWindowConfigFile, NativeWindowRuntimeContract, NATIVE_WINDOW_ACK_SCHEMA,
    NATIVE_WINDOW_CONFIG_SCHEMA,
};
use std::path::Path;

const NATIVE_CONTROL_FILE_MAX_BYTES: u64 = 65_536;

#[derive(Debug)]
pub struct NativeWindowAckPublisher {
    output_directory: BoundOutputDirectory,
    filename: std::ffi::OsString,
}

impl NativeWindowAckPublisher {
    pub fn bind(path: &std::path::Path) -> Result<Self, String> {
        let parent = path
            .parent()
            .ok_or_else(|| "native-window acknowledgement has no parent directory".to_string())?;
        let filename = path
            .file_name()
            .ok_or_else(|| "native-window acknowledgement has no filename".to_string())?;
        Ok(Self {
            output_directory: BoundOutputDirectory::open(parent)?,
            filename: filename.to_os_string(),
        })
    }

    pub fn acknowledge(&self, nonce: &str, committed_presentation: u64) -> Result<(), String> {
        if !is_lower_hex(nonce, 64) || committed_presentation == 0 {
            return Err("native-window acknowledgement violates its identity contract".to_string());
        }
        let bytes = serde_json::to_vec_pretty(&NativeWindowAck {
            schema: NATIVE_WINDOW_ACK_SCHEMA.to_string(),
            nonce: nonce.to_string(),

            committed_presentation,
        })
        .map_err(|error| format!("serialize native-window acknowledgement: {error}"))?;
        self.output_directory
            .publish(&self.filename, &bytes, "acknowledgement")
    }
}

#[derive(Debug)]
pub struct NativeWindowStateReader {
    output_directory: BoundOutputDirectory,
    filename: std::ffi::OsString,
    byte_limit: u64,
}

impl NativeWindowStateReader {
    pub fn bind(path: &std::path::Path, byte_limit: u64) -> Result<Self, String> {
        if byte_limit == 0 {
            return Err("native-window state byte budget must be nonzero".to_string());
        }
        let parent = path
            .parent()
            .ok_or_else(|| "native-window state has no parent directory".to_string())?;
        let filename = path
            .file_name()
            .ok_or_else(|| "native-window state has no filename".to_string())?;
        Ok(Self {
            output_directory: BoundOutputDirectory::open(parent)?,
            filename: filename.to_os_string(),
            byte_limit,
        })
    }

    /// Wake when the directory holding the state file changes.
    pub fn change_wake(&self) -> Result<DirectoryChangeWake, String> {
        self.output_directory.change_wake()
    }

    pub fn read(
        &self,
        expected_nonce: &str,
        expected_pid: u32,
        expected_bounds: NativeWindowBounds,
    ) -> Result<NativeWindowChildState, String> {
        let bytes = self
            .output_directory
            .read(&self.filename, self.byte_limit, "state")?;
        validate_native_window_state_bytes(&bytes, expected_nonce, expected_pid, expected_bounds)
    }

    pub fn read_if_present(
        &self,
        expected_nonce: &str,
        expected_pid: u32,
        expected_bounds: NativeWindowBounds,
    ) -> Result<Option<NativeWindowChildState>, String> {
        if !self.output_directory.contains(&self.filename)? {
            return Ok(None);
        }
        self.read(expected_nonce, expected_pid, expected_bounds)
            .map(Some)
    }
}

#[derive(Debug, Clone)]
pub struct ActiveNativeWindowConfig {
    pub nonce: String,
    pub client_bounds: NativeWindowBounds,
    pub state_path: std::path::PathBuf,
    pub ack_path: std::path::PathBuf,
    output_directory: std::sync::Arc<BoundOutputDirectory>,
    ack_wake: std::sync::Arc<DirectoryChangeWake>,
    pub runtime_contract: NativeWindowRuntimeContract,
    pub acceptance_policy: NativeAcceptancePolicy,
}

static ACTIVE_NATIVE_WINDOW_CONFIG: std::sync::OnceLock<ActiveNativeWindowConfig> =
    std::sync::OnceLock::new();

pub fn activate_native_window_proof(config_path: &Path, output_root: &Path) -> Result<(), String> {
    let bytes = read_regular_nofollow_bounded(config_path, NATIVE_CONTROL_FILE_MAX_BYTES)
        .map_err(|error| format!("read native-window config: {error}"))?;
    let config: NativeWindowConfigFile = serde_json::from_slice(&bytes)
        .map_err(|error| format!("parse native-window config: {error}"))?;
    if config.schema != NATIVE_WINDOW_CONFIG_SCHEMA
        || !is_lower_hex(&config.nonce, 64)
        || validate_bounds(config.client_bounds).is_err()
        || !config.runtime_contract.has_valid_deadline_order()
        || !config.acceptance_policy.is_valid()
    {
        return Err("native-window config violates its schema contract".to_string());
    }
    let output_directory = std::sync::Arc::new(BoundOutputDirectory::open(output_root)?);
    let ack_wake = std::sync::Arc::new(output_directory.change_wake()?);
    ACTIVE_NATIVE_WINDOW_CONFIG
        .set(ActiveNativeWindowConfig {
            nonce: config.nonce,
            client_bounds: config.client_bounds,
            state_path: output_root.join("native-window-state.json"),
            ack_path: output_root.join("native-window-ack.json"),
            output_directory,
            ack_wake,
            runtime_contract: config.runtime_contract,
            acceptance_policy: config.acceptance_policy,
        })
        .map_err(|_| "native-window proof was activated more than once".to_string())
}

#[must_use]
pub fn active_native_window_config() -> Option<&'static ActiveNativeWindowConfig> {
    ACTIVE_NATIVE_WINDOW_CONFIG.get()
}

pub fn publish_native_window_state(state: &NativeWindowChildState) -> Result<(), String> {
    let config = ACTIVE_NATIVE_WINDOW_CONFIG
        .get()
        .ok_or_else(|| "native-window proof is inactive".to_string())?;
    if !state.has_valid_schema()
        || state.nonce != config.nonce
        || state.pid != std::process::id()
        || state.requested_client_bounds != config.client_bounds
        || validate_bounds(state.client_bounds).is_err()
    {
        return Err("native-window child state violates its identity contract".to_string());
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|error| format!("serialize native-window state: {error}"))?;
    config.output_directory.publish(
        std::ffi::OsStr::new("native-window-state.json"),
        &bytes,
        "state",
    )?;
    wait_for_native_window_ack(
        &config.output_directory,
        &*config.ack_wake,
        &config.nonce,
        state.committed_presentation,
        config.runtime_contract.acknowledgement_timeout(),
        config.runtime_contract.observer_response_budget_bytes,
    )
}

/// How long the game waits for a wake before it reads the acknowledgement
/// again; a change the wake missed costs at most this long.
pub(super) const ACK_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_micros(200);

pub(super) fn wait_for_native_window_ack(
    output_directory: &BoundOutputDirectory,
    wake: &impl super::super::child_session::ChangeWait,
    nonce: &str,
    committed_presentation: u64,
    timeout: std::time::Duration,
    byte_limit: u64,
) -> Result<(), String> {
    wait_for_native_window_ack_with_clock(
        output_directory,
        wake,
        &std::time::Instant::now,
        nonce,
        committed_presentation,
        timeout,
        byte_limit,
    )
}

/// The acknowledgement wait with its clock supplied by the caller. Each
/// iteration reads the clock once and uses that instant both for the deadline
/// check and for the length of the wait, so a wait never reaches past the
/// deadline.
pub(super) fn wait_for_native_window_ack_with_clock(
    output_directory: &BoundOutputDirectory,
    wake: &impl super::super::child_session::ChangeWait,
    now: &impl Fn() -> std::time::Instant,
    nonce: &str,
    committed_presentation: u64,
    timeout: std::time::Duration,
    byte_limit: u64,
) -> Result<(), String> {
    let deadline = now()
        .checked_add(timeout)
        .ok_or_else(|| "native-window acknowledgement deadline overflowed".to_string())?;
    loop {
        if let Ok(bytes) = output_directory.read(
            std::ffi::OsStr::new("native-window-ack.json"),
            byte_limit,
            "acknowledgement",
        ) {
            if let Ok(ack) = serde_json::from_slice::<NativeWindowAck>(&bytes) {
                if ack.schema == NATIVE_WINDOW_ACK_SCHEMA
                    && ack.nonce == nonce
                    && ack.committed_presentation == committed_presentation
                {
                    return Ok(());
                }
            }
        }
        let now = now();
        if now >= deadline {
            return Err(format!(
                "native-window state presentation {committed_presentation} was not acknowledged"
            ));
        }
        wake.wait(ACK_POLL_INTERVAL.min(deadline.saturating_duration_since(now)))
            .map_err(|error| format!("wait for native-window acknowledgement: {error}"))?;
    }
}

pub fn acknowledge_native_window_state(
    path: &Path,
    nonce: &str,
    committed_presentation: u64,
) -> Result<(), String> {
    NativeWindowAckPublisher::bind(path)?.acknowledge(nonce, committed_presentation)
}

pub fn read_native_window_state(
    path: &Path,
    expected_nonce: &str,
    expected_pid: u32,
    expected_bounds: NativeWindowBounds,
) -> Result<NativeWindowChildState, String> {
    let bytes = read_regular_nofollow_bounded(path, NATIVE_CONTROL_FILE_MAX_BYTES)
        .map_err(|error| format!("read native-window state: {error}"))?;
    validate_native_window_state_bytes(&bytes, expected_nonce, expected_pid, expected_bounds)
}

fn validate_native_window_state_bytes(
    bytes: &[u8],
    expected_nonce: &str,
    expected_pid: u32,
    expected_bounds: NativeWindowBounds,
) -> Result<NativeWindowChildState, String> {
    let state: NativeWindowChildState = serde_json::from_slice(bytes)
        .map_err(|error| format!("parse native-window state: {error}"))?;
    if !state.has_valid_schema()
        || state.nonce != expected_nonce
        || state.pid != expected_pid
        || state.requested_client_bounds != expected_bounds
        || validate_bounds(state.client_bounds).is_err()
    {
        return Err("native-window state violates its identity contract".to_string());
    }
    Ok(state)
}
