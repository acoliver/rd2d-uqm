//! Strict native-window acceptance state shared by runtime collection and detached replay.

mod acceptance;
mod capture;
mod config_snapshots;
mod failure_bundle;
mod files;
mod handshake;
mod identity;
mod inventory;
mod linked_build;
mod output_directory;
mod presentation;
mod proof;
mod provenance;
mod retained;
mod semantic_scan;
mod window_bundle;

pub use acceptance::validate_native_acceptance_bundle;
pub(crate) use capture::decode_png_bounded;
pub use capture::{capture_native_window, observe_native_window};
pub use failure_bundle::{
    validate_native_acceptance_failure_bundle, validate_native_acceptance_setup_failure_bundle,
};
pub use files::read_physical_relative_regular_nofollow_bounded;
pub(super) use files::{digest_exact_bounded, read_regular_nofollow_bounded};
pub use handshake::{
    acknowledge_native_window_state, activate_native_window_proof, active_native_window_config,
    publish_native_window_state, read_native_window_state, ActiveNativeWindowConfig,
    NativeWindowAckPublisher, NativeWindowStateReader,
};
pub use identity::NativeOsWindow;
pub(crate) use identity::{expected_window_id, verify_claimed_window, verify_client_crop};
pub use inventory::{
    native_acceptance_failure_inventory, native_acceptance_inventory, native_artifact_inventory,
};
pub(super) use linked_build::native_linked_build_arguments_match;
pub use linked_build::NATIVE_LINKED_BUILD_ARGUMENTS;
pub use output_directory::DirectoryChangeWake;
#[cfg(feature = "debug-process")]
pub(crate) use presentation::{
    native_proof_reference_frame, publish_final_native_window_presentation,
    record_native_window_presentation,
};
pub use proof::{validate_native_window_receipt, NativeWindowProof};
pub use semantic_scan::native_window_trace_semantic_snapshot;
pub(crate) use semantic_scan::SemanticScan;
pub use window_bundle::validate_native_window_bundle;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const NATIVE_WINDOW_CONFIG_SCHEMA: &str = "uqm-native-window-config-v1";

pub const NATIVE_WINDOW_STATE_SCHEMA: &str = "uqm-native-window-state-v1";

/// Legacy committed SDL-era state schema. Readers keep it for sealed bundles;
/// new publications use COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.
pub(super) const COMMITTED_WINDOW_STATE_SCHEMA: &str = "uqm-native-window-state-v2";

pub(super) const COMMITTED_NATIVE_WINDOW_STATE_SCHEMA: &str = "uqm-native-window-state-v3";

pub const NATIVE_WINDOW_ACK_SCHEMA: &str = "uqm-native-window-ack-v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowConfigFile {
    pub schema: String,
    pub nonce: String,
    pub client_bounds: NativeWindowBounds,
    pub runtime_contract: NativeWindowRuntimeContract,
    pub acceptance_policy: NativeAcceptancePolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAcceptancePolicy {
    pub stable_presentation_floor: u64,
    pub playable_presentation_floor: u64,
    pub battle_frame_floor: u64,
}

impl NativeAcceptancePolicy {
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.stable_presentation_floor > 0
            && self.playable_presentation_floor > self.stable_presentation_floor
            && self.battle_frame_floor > 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeInventoryLimits {
    pub member_count: u32,
    pub member_bytes: u64,
    pub aggregate_bytes: u64,
    pub path_bytes: u32,
    pub aggregate_path_bytes: u64,
}

impl NativeInventoryLimits {
    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.member_count > 0
            && self.member_bytes > 0
            && self.aggregate_bytes >= self.member_bytes
            && self.path_bytes > 0
            && self.aggregate_path_bytes >= self.path_bytes as u64
    }
}

/// Runtime bounds shared by the game child and its native-window observer.
pub use super::native_contract::NativeWindowRuntimeContract;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowSemanticSnapshot {
    pub trace_record_count: u64,
    pub accepted_player_inputs: u64,
    pub verified_battle_frames: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeTracePrefix {
    pub byte_length: u64,
    pub sha256: String,
}

impl NativeTracePrefix {
    #[cfg(unix)]
    pub(super) fn verify<'a>(&self, trace: &'a [u8]) -> Option<&'a [u8]> {
        let end = usize::try_from(self.byte_length).ok()?;
        let prefix = trace.get(..end)?;
        (prefix.ends_with(b"\n") && format!("{:x}", Sha256::digest(prefix)) == self.sha256)
            .then_some(prefix)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowChildState {
    pub schema: String,
    pub nonce: String,
    pub pid: u32,
    /// SDL-era window id. Only legacy v1/v2 publications carry it; sealed
    /// bundles keep their original identity, new publications never set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdl_window_id: Option<u32>,
    /// Opaque engine window token from the platform, never an OS id. Required
    /// and nonzero on committed v3 publications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_token: Option<u64>,
    /// The OS window the game says it owns, in that OS's own id space. The
    /// observer checks it against the window it finds for this PID; it is
    /// never the token. Required on committed v3 publications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_window: Option<NativeOsWindow>,
    pub committed_presentation: u64,
    pub shown: bool,
    pub requested_client_bounds: NativeWindowBounds,
    pub client_bounds: NativeWindowBounds,
    pub semantic: NativeWindowSemanticSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_prefix: Option<NativeTracePrefix>,
}

impl NativeWindowChildState {
    /// The schema and the identity fields it allows, which is the whole
    /// identity contract: legacy SDL-era shapes keep their SDL id, committed
    /// v3 carries a token and an OS window instead.
    fn has_valid_schema(&self) -> bool {
        identity::state_identity_is_valid(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedNativeWindow {
    pub window_id: u64,
    pub os_bounds: NativeWindowBounds,
    pub visible: bool,
    pub minimized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeWindowObserverError {
    UnsupportedPlatform,
    Os(String),
    /// `screencapture` was still alive at the capture timeout and was
    /// terminated. macOS can hang it in its post-capture metadata step after
    /// the image is written; the killed process's output is never trusted.
    CaptureTimedOut(String),
    OutputLimit {
        stream: String,
        limit_bytes: u64,
    },
    NotFound {
        pid: u32,
    },
    Ambiguous {
        pid: u32,
        count: usize,
    },
}

impl std::fmt::Display for NativeWindowObserverError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedPlatform => {
                formatter.write_str("native-window observation is unsupported on this platform")
            }
            Self::Os(detail) => write!(formatter, "native-window OS observation failed: {detail}"),
            Self::CaptureTimedOut(detail) => {
                write!(formatter, "native-window OS observation failed: {detail}")
            }
            Self::OutputLimit {
                stream,
                limit_bytes,
            } => write!(
                formatter,
                "native-window {stream} output exceeded {limit_bytes} bytes"
            ),
            Self::NotFound { pid } => write!(
                formatter,
                "no native window belongs to exact child PID {pid}"
            ),
            Self::Ambiguous { pid, count } => write!(
                formatter,
                "{count} native windows belong to exact child PID {pid}"
            ),
        }
    }
}

impl std::error::Error for NativeWindowObserverError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowAck {
    pub schema: String,
    pub nonce: String,
    pub committed_presentation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowPublication {
    pub state: NativeWindowChildState,
    pub acknowledgement: NativeWindowAck,
}

pub const NATIVE_WINDOW_RECEIPT_SCHEMA: &str = "uqm-native-window-proof-v3";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeProcessIdentity {
    pub pid: u32,
    pub start_time: String,
    pub executable_sha256: String,
    pub nonce: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl NativeWindowBounds {
    #[must_use]
    pub fn contains(self, inner: Self) -> bool {
        let left = i64::from(self.x);
        let top = i64::from(self.y);
        let right = left + i64::from(self.width);
        let bottom = top + i64::from(self.height);
        let inner_left = i64::from(inner.x);
        let inner_top = i64::from(inner.y);
        let inner_right = inner_left + i64::from(inner.width);
        let inner_bottom = inner_top + i64::from(inner.height);
        left <= inner_left && top <= inner_top && right >= inner_right && bottom >= inner_bottom
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowBinding {
    pub process: NativeProcessIdentity,
    pub window_id: u64,
    pub client_bounds: NativeWindowBounds,
    pub os_bounds: NativeWindowBounds,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowObservation {
    pub binding: NativeWindowBinding,
    pub committed_presentation: u64,
    pub visible: bool,
    pub minimized: bool,
    pub semantic: NativeWindowSemanticSnapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeScreenshotStage {
    Stable,
    Playable,
    Checkpoint { action_index: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeScreenshot {
    /// Exact, uncropped OS output. The normalized image below is derived from
    /// this image using the recorded OS/client bounds and Lanczos3 downsampling.
    pub original_os_capture: NativeRetainedInput,
    pub stage: NativeScreenshotStage,
    pub binding: NativeWindowBinding,
    pub post_capture_observation: NativeWindowObservation,
    pub committed_presentation: u64,
    pub input_events: u64,
    pub trace_record_count: u64,
    pub battle_frames: u64,
    pub relative_path: String,
    pub byte_length: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindowReceipt {
    pub schema: String,
    pub checkpoint_plan: Option<super::native_checkpoint::NativeCheckpointPlan>,
    pub acceptance_policy: NativeAcceptancePolicy,
    pub binding: NativeWindowBinding,
    pub first_visible_presentation: u64,
    pub final_committed_presentation: u64,
    pub stable_presentations: u64,
    pub input_events: u64,
    pub battle_frames: u64,
    pub observations: Vec<NativeWindowObservation>,
    pub screenshots: Vec<NativeScreenshot>,
    pub passed: bool,
}

pub const NATIVE_ACCEPTANCE_SCHEMA: &str = "uqm-native-window-acceptance-v4";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeChildCleanupReceipt {
    pub process: NativeProcessIdentity,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub term_sent: bool,
    pub kill_sent: bool,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub output_drained: bool,
    pub initial_process_group_empty: bool,
    pub config_root_removed: bool,
    pub materialized_content_removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeRetainedInput {
    pub relative_path: String,
    pub byte_length: u64,
    pub sha256: String,
}

pub const NATIVE_LINKED_BUILD_RECEIPT_SCHEMA: &str = "uqm-native-linked-build-v2";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeLinkedBuildReceipt {
    pub schema: String,
    pub source_sha: String,
    pub cargo_command: Vec<String>,
    pub feature: String,
    pub cargo_executable_path: String,
    pub cargo_rust_archive_path: String,
    pub cargo_out_dir: String,
    pub executable: NativeRetainedInput,
    pub cargo_messages: NativeRetainedInput,
    pub rust_archive: NativeRetainedInput,
    pub cargo_manifest: NativeRetainedInput,
    pub cargo_lock: NativeRetainedInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeExecutionIdentity {
    pub real_uid: u32,
    pub effective_uid: u32,
    pub launchd_manager_uid: u32,
    pub launchd_manager_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAcceptanceManifest {
    pub schema: String,
    pub command: Vec<String>,
    pub environment: std::collections::BTreeMap<String, String>,
    pub execution_identity: NativeExecutionIdentity,
    pub executable: NativeRetainedInput,
    pub script: NativeRetainedInput,
    pub content_package: NativeRetainedInput,
    pub runtime_contract: NativeWindowRuntimeContract,
    pub acceptance_policy: NativeAcceptancePolicy,
    pub retained_files: Vec<NativeRetainedInput>,
    pub trace_path: String,
    pub trace_byte_length: u64,
    pub trace_sha256: String,
    pub child: NativeChildCleanupReceipt,
    pub window: NativeWindowReceipt,
    #[serde(with = "super::native_publication_history")]
    pub publications: Vec<NativeWindowPublication>,
    pub passed: bool,
}

pub const NATIVE_ACCEPTANCE_FAILURE_SCHEMA: &str = "uqm-native-window-acceptance-failure-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeAcceptanceFailureContract {
    ChildSupervision,
    ChildExit,
    Observer,
    ConfigCleanup,
    MaterializedContentCleanup,
    Semantic,
}

pub const NATIVE_ACCEPTANCE_SETUP_FAILURE_SCHEMA: &str =
    "uqm-native-window-acceptance-setup-failure-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeAcceptanceSetupFailureContract {
    Preparation,
    ChildSpawn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAcceptanceSetupFailureManifest {
    pub schema: String,
    pub command: Vec<String>,
    pub expected_executable_byte_length: u64,
    pub expected_executable_sha256: String,
    pub runtime_contract: NativeWindowRuntimeContract,
    pub acceptance_policy: NativeAcceptancePolicy,
    pub retained_files: Vec<NativeRetainedInput>,
    pub failure_contract: NativeAcceptanceSetupFailureContract,
    pub error: String,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAcceptanceFailureManifest {
    pub schema: String,
    pub command: Vec<String>,
    pub environment: std::collections::BTreeMap<String, String>,
    pub executable: NativeRetainedInput,
    pub script: NativeRetainedInput,
    pub content_package: NativeRetainedInput,
    pub runtime_contract: NativeWindowRuntimeContract,
    pub acceptance_policy: NativeAcceptancePolicy,
    pub retained_files: Vec<NativeRetainedInput>,
    pub child: NativeChildCleanupReceipt,
    pub failure_contract: NativeAcceptanceFailureContract,
    pub error: String,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeWindowProofError {
    InvalidIdentity,
    InvalidBounds,
    ExpectedProcessChanged,
    ExpectedClientBoundsChanged {
        expected: NativeWindowBounds,
        actual: NativeWindowBounds,
    },
    OsBoundsDoNotContainClient {
        client: NativeWindowBounds,
        os: NativeWindowBounds,
    },
    BindingChanged {
        expected_window_id: u64,
        actual_window_id: u64,
        expected_os_bounds: NativeWindowBounds,
        actual_os_bounds: NativeWindowBounds,
    },
    NotVisible,
    PresentationOrder,
    StableFloor,
    PlayableFloor,
    MissingInput,
    BattleFloor,
    ScreenshotIdentity,
    ScreenshotStage,
    Receipt,
}

impl std::fmt::Display for NativeWindowProofError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidIdentity => formatter.write_str("invalid native process identity"),
            Self::InvalidBounds => formatter.write_str("invalid native window bounds"),
            Self::ExpectedProcessChanged => {
                formatter.write_str("observed process differs from the expected child")
            }
            Self::ExpectedClientBoundsChanged { expected, actual } => write!(
                formatter,
                "observed client bounds changed from {expected:?} to {actual:?}"
            ),
            Self::OsBoundsDoNotContainClient { client, os } => write!(
                formatter,
                "native OS bounds {os:?} do not contain client bounds {client:?}"
            ),
            Self::BindingChanged {
                expected_window_id,
                actual_window_id,
                expected_os_bounds,
                actual_os_bounds,
            } => write!(
                formatter,
                "native window binding changed from id {expected_window_id} {expected_os_bounds:?} to id {actual_window_id} {actual_os_bounds:?}"
            ),
            Self::NotVisible => formatter.write_str("native window is not visible"),
            Self::PresentationOrder => {
                formatter.write_str("native presentation order is invalid")
            }
            Self::StableFloor => formatter.write_str("stable presentation floor was not met"),
            Self::PlayableFloor => formatter.write_str("playable presentation floor was not met"),
            Self::MissingInput => formatter.write_str("accepted player input is missing"),
            Self::BattleFloor => formatter.write_str("battle-frame floor was not met"),
            Self::ScreenshotIdentity => {
                formatter.write_str("native screenshot identity is invalid")
            }
            Self::ScreenshotStage => formatter.write_str("native screenshot stage is invalid"),
            Self::Receipt => formatter.write_str("native-window receipt is invalid"),
        }
    }
}

impl std::error::Error for NativeWindowProofError {}

#[cfg(test)]
mod tests {
    use super::acceptance::{acceptance_environment_is_valid, validate_recorded_semantics};
    #[cfg(target_os = "macos")]
    use super::capture::unique_visible_window;
    use super::files::{read_relative_regular_nofollow_bounded, valid_bound_command_path};
    use super::handshake::{
        wait_for_native_window_ack, wait_for_native_window_ack_with_clock, ACK_POLL_INTERVAL,
    };
    use super::linked_build::validate_linked_build_receipt_bundle;
    use super::output_directory::BoundOutputDirectory;
    use super::proof::normalized_positive_process_start;
    use super::*;
    use std::fs;
    use std::path::Path;
    #[cfg(unix)]
    use uqm_platform::os as sys;

    #[cfg(unix)]
    #[test]
    fn prefix_commitment_rejects_rewrite_truncation_and_partial_publication() {
        let good = b"first\nsecond\n";
        let claim = NativeTracePrefix {
            byte_length: good.len() as u64,
            sha256: format!("{:x}", Sha256::digest(good)),
        };
        assert_eq!(
            claim.verify(b"first\nsecond\nterminal\n"),
            Some(good.as_slice())
        );
        for mutation in [b"First\nsecond\n".as_slice(), b"first\n", b"first\nsecond"] {
            assert!(claim.verify(mutation).is_none());
        }
        let partial = b"first\nsecond";
        let claim = NativeTracePrefix {
            byte_length: partial.len() as u64,
            sha256: format!("{:x}", Sha256::digest(partial)),
        };
        assert!(claim.verify(partial).is_none());
    }

    #[test]
    fn linked_build_commands_preserve_target_features_and_retained_receipts() {
        let workspace: Vec<_> = NATIVE_LINKED_BUILD_ARGUMENTS
            .into_iter()
            .map(str::to_string)
            .collect();
        let standalone: Vec<_> = workspace
            .iter()
            .filter(|argument| *argument != "--workspace")
            .cloned()
            .collect();
        for arguments in [workspace, standalone] {
            assert!(native_linked_build_arguments_match(&arguments));
            let mut target = arguments.clone();
            target.extend(["--target-dir".into(), "/build/target".into()]);
            assert!(native_linked_build_arguments_match(&target));
            *target.last_mut().unwrap() = "relative/target".into();
            assert!(!native_linked_build_arguments_match(&target));
            for (index, value) in arguments.iter().enumerate() {
                let mut changed = arguments.clone();
                changed[index] = format!("{value}-wrong");
                assert!(
                    !native_linked_build_arguments_match(&changed),
                    "{changed:?}"
                );
            }
            let mut extra = arguments;
            extra.push("--all-targets".into());
            assert!(!native_linked_build_arguments_match(&extra));
        }
    }

    #[test]
    fn general_checkpoint_proof_does_not_inherit_battle_floors_and_requires_every_action() {
        let bytes = include_bytes!("../../scripts/main-menu-v1.json");
        let script = crate::automation::validate_script(
            crate::automation::parse_script(bytes, "menu.json").unwrap(),
            "menu.json",
        )
        .unwrap();
        let plan =
            super::super::native_checkpoint::NativeCheckpointPlan::derive(bytes, &script).unwrap();
        let mut proof =
            NativeWindowProof::new(process(), bounds(), policy()).for_script(plan.clone());
        for (index, checkpoint) in plan.checkpoints.iter().enumerate() {
            let mut observed = observation(index as u64 + 1);
            observed.semantic = NativeWindowSemanticSnapshot {
                trace_record_count: index as u64 + 1,
                accepted_player_inputs: 0,
                verified_battle_frames: 0,
            };
            proof.observe_visible(observed.clone()).unwrap();
            let stage = NativeScreenshotStage::Checkpoint {
                action_index: checkpoint.action_index,
            };
            let mut shot = screenshot(stage, index as u64 + 1);
            shot.post_capture_observation = observed.clone();
            shot.input_events = 0;
            shot.battle_frames = 0;
            shot.trace_record_count = observed.semantic.trace_record_count;
            shot.sha256 = format!("{:x}", Sha256::digest(index.to_le_bytes()));
            shot.relative_path = format!("screenshots/checkpoint-{index}.png");
            shot.original_os_capture.relative_path =
                format!("screenshots/checkpoint-{index}.os.png");
            proof.record_screenshot(shot.clone()).unwrap();
            assert!(proof.record_screenshot(shot).is_err());
        }
        let receipt = proof.finish().unwrap();
        assert_eq!(receipt.battle_frames, 0);
        validate_native_window_receipt(&receipt).unwrap();
        let mut missing = receipt.clone();
        missing.screenshots.pop();
        assert!(validate_native_window_receipt(&missing).is_err());
        let mut switched = receipt.clone();
        switched.checkpoint_plan.as_mut().unwrap().linked_floors = true;
        assert!(validate_native_window_receipt(&switched).is_err());
    }

    #[test]
    fn process_start_identity_is_normalized_positive_decimal() {
        for valid in ["1", "1234", "18446744073709551616"] {
            assert!(normalized_positive_process_start(valid));
        }
        for invalid in ["", "0", "01", "+1", "-1", "1.0", " 1"] {
            assert!(!normalized_positive_process_start(invalid));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn darwin_observer_selects_one_visible_window_among_hidden_and_duplicate_entries() {
        let visible = ObservedNativeWindow {
            window_id: 41,
            os_bounds: NativeWindowBounds {
                x: 80,
                y: 48,
                width: 1280,
                height: 992,
            },
            visible: true,
            minimized: false,
        };
        let hidden = ObservedNativeWindow {
            window_id: 42,
            visible: false,
            minimized: true,
            ..visible
        };
        assert_eq!(
            unique_visible_window(7, None, vec![hidden, hidden, visible, visible, hidden]).unwrap(),
            visible
        );

        let second_visible = ObservedNativeWindow {
            window_id: 43,
            ..visible
        };
        assert_eq!(
            unique_visible_window(7, None, vec![visible, second_visible]),
            Err(NativeWindowObserverError::Ambiguous { pid: 7, count: 2 })
        );
        assert_eq!(
            unique_visible_window(
                7,
                Some(second_visible.window_id),
                vec![visible, second_visible]
            )
            .unwrap(),
            second_visible
        );
        let conflicting_duplicate = ObservedNativeWindow {
            os_bounds: NativeWindowBounds {
                x: 81,
                ..visible.os_bounds
            },
            ..visible
        };
        assert_eq!(
            unique_visible_window(
                7,
                Some(visible.window_id),
                vec![visible, conflicting_duplicate]
            ),
            Err(NativeWindowObserverError::Ambiguous { pid: 7, count: 2 })
        );
    }

    /// A fixture root laid out as a suite `scenarios/NNNN` directory, which is
    /// the only layout the shared-inputs check accepts. The guard keeps the
    /// temporary parent alive for the whole test.
    struct ScenarioRoot {
        _guard: tempfile::TempDir,
        path: std::path::PathBuf,
    }

    impl ScenarioRoot {
        fn new() -> std::io::Result<Self> {
            let guard = tempfile::tempdir()?;
            let path = guard.path().join("scenarios").join("0001");
            fs::create_dir_all(&path)?;
            Ok(Self {
                _guard: guard,
                path,
            })
        }

        fn path(&self) -> &std::path::Path {
            &self.path
        }
    }

    fn process() -> NativeProcessIdentity {
        NativeProcessIdentity {
            pid: 42,
            start_time: "1234".to_string(),
            executable_sha256: format!("{:x}", Sha256::digest(b"native-executable")),
            nonce: "b".repeat(64),
        }
    }

    fn bounds() -> NativeWindowBounds {
        NativeWindowBounds {
            x: 100,
            y: 120,
            width: 640,
            height: 480,
        }
    }

    fn policy() -> NativeAcceptancePolicy {
        NativeAcceptancePolicy {
            stable_presentation_floor: 120,
            playable_presentation_floor: 300,
            battle_frame_floor: 300,
        }
    }

    fn runtime_contract() -> NativeWindowRuntimeContract {
        NativeWindowRuntimeContract {
            expected_input_ticks: None,
            capture_timeout_ms: 30_000,
            capture_kill_grace_ms: 5_000,
            observer_timeout_ms: 40_000,
            observer_kill_grace_ms: 5_000,
            acknowledgement_timeout_ms: 95_000,
            outer_child_timeout_ms: 300_000,
            outer_child_kill_grace_ms: 5_000,
            child_stdout_budget_bytes: 16_777_216,
            child_stderr_budget_bytes: 16_777_216,
            observer_response_budget_bytes: 65_536,
            capture_budget_bytes: 67_108_864,
            content_expansion_budget_bytes: 33_554_432,
            inventory_limits: NativeInventoryLimits {
                member_count: 10_000,
                member_bytes: 67_108_864,
                aggregate_bytes: 268_435_456,
                path_bytes: 4096,
                aggregate_path_bytes: 8_388_608,
            },
            expected_client_bounds: bounds(),
        }
    }
    fn observation(presentation: u64) -> NativeWindowObservation {
        NativeWindowObservation {
            binding: NativeWindowBinding {
                process: process(),
                window_id: 99,
                client_bounds: bounds(),
                os_bounds: NativeWindowBounds {
                    x: 94,
                    y: 92,
                    width: 652,
                    height: 514,
                },
            },
            committed_presentation: presentation,
            visible: true,
            minimized: false,
            semantic: NativeWindowSemanticSnapshot {
                trace_record_count: 1,
                accepted_player_inputs: 0,
                verified_battle_frames: 0,
            },
        }
    }

    fn semantic_observation(
        presentation: u64,
        trace_record_count: u64,
        accepted_player_inputs: u64,
        verified_battle_frames: u64,
    ) -> NativeWindowObservation {
        let mut observation = observation(presentation);
        observation.semantic = NativeWindowSemanticSnapshot {
            trace_record_count,
            accepted_player_inputs,
            verified_battle_frames,
        };
        observation
    }

    fn advance(proof: &mut NativeWindowProof, through: u64) {
        for presentation in 0..=through {
            proof.observe_visible(observation(presentation)).unwrap();
        }
    }

    fn screenshot(stage: NativeScreenshotStage, presentation: u64) -> NativeScreenshot {
        let input_events = u64::from(stage == NativeScreenshotStage::Playable);
        let trace_record_count = match stage {
            NativeScreenshotStage::Stable => 1,
            NativeScreenshotStage::Playable | NativeScreenshotStage::Checkpoint { .. } => 5,
        };
        let battle_frames = if stage == NativeScreenshotStage::Playable {
            policy().battle_frame_floor
        } else {
            0
        };
        let post_capture_observation = semantic_observation(
            presentation,
            trace_record_count,
            input_events,
            battle_frames,
        );
        NativeScreenshot {
            original_os_capture: NativeRetainedInput {
                relative_path: format!("screenshots/{presentation}.os.png"),
                byte_length: 128,
                sha256: "a".repeat(64),
            },
            stage,
            binding: post_capture_observation.binding.clone(),
            post_capture_observation,
            committed_presentation: presentation,
            input_events,
            trace_record_count,
            battle_frames,
            relative_path: format!("screenshots/{presentation}.png"),
            byte_length: 128,
            sha256: match stage {
                NativeScreenshotStage::Stable => "c".repeat(64),
                NativeScreenshotStage::Playable | NativeScreenshotStage::Checkpoint { .. } => {
                    "d".repeat(64)
                }
            },
        }
    }

    fn trace_record(
        sequence: u64,
        kind: crate::automation::trace::RecordKind,
        label: Option<&str>,
    ) -> crate::automation::trace::TraceRecord {
        let terminal_reason =
            (kind == crate::automation::trace::RecordKind::RunEnd).then(|| "success".to_string());
        crate::automation::trace::TraceRecord {
            schema: crate::automation::trace::TraceRecord::SCHEMA,
            run: 0,
            sequence,
            input_seen: sequence,
            present_seen: sequence,
            elapsed_ms: sequence,
            kind,
            label: label.map(str::to_string),
            from: None,
            to: None,
            terminal_reason,
            seed_application: None,
            presentation: None,
            activity: None,
            readiness: None,
            command_acknowledgement: None,
            checkpoint: None,
            failure: None,
            native_battle: None,
            #[cfg(feature = "debug-process")]
            ship_spin: None,
        }
    }

    #[test]
    fn command_paths_accept_only_absolute_or_descriptor_bound_normal_paths() {
        assert!(valid_bound_command_path("/tmp/uqm"));
        assert!(valid_bound_command_path("./inputs/uqm"));
        assert!(valid_bound_command_path("inputs/uqm"));
        assert!(!valid_bound_command_path("../uqm"));
        assert!(!valid_bound_command_path("./inputs/../uqm"));
        assert!(!valid_bound_command_path("C:\\uqm"));
        assert!(!valid_bound_command_path(""));
    }

    #[test]
    fn stable_stage_rejects_119_and_121_and_accepts_exactly_120_presentations() {
        let mut short = NativeWindowProof::new(process(), bounds(), policy());
        advance(&mut short, 119);
        assert_eq!(short.stable_presentations, 119);
        assert_eq!(
            short.record_screenshot(screenshot(NativeScreenshotStage::Stable, 119)),
            Err(NativeWindowProofError::ScreenshotStage)
        );

        let mut exact = NativeWindowProof::new(process(), bounds(), policy());
        advance(&mut exact, 120);
        assert_eq!(exact.stable_presentations, 120);
        assert!(exact
            .record_screenshot(screenshot(NativeScreenshotStage::Stable, 120))
            .is_ok());

        let mut late = NativeWindowProof::new(process(), bounds(), policy());
        advance(&mut late, 121);
        assert_eq!(late.stable_presentations, 121);
        assert_eq!(
            late.record_screenshot(screenshot(NativeScreenshotStage::Stable, 121)),
            Err(NativeWindowProofError::ScreenshotStage)
        );
    }

    /// Rewrite the bundle command as root-relative descriptors.
    fn descriptor_bound_manifest(manifest: &NativeAcceptanceManifest) -> NativeAcceptanceManifest {
        let mut descriptor_bound = manifest.clone();
        descriptor_bound.command = vec![
            "./inputs/uqm".to_string(),
            "--configdir=./config".to_string(),
            "--contentdir=./inputs/content".to_string(),
            "--automation-script=./inputs/linked-playable-v1.json".to_string(),
            "--automation-output=./runtime-automation".to_string(),
            "--native-window-proof=./native-window-proof.json".to_string(),
        ];
        descriptor_bound
    }

    #[test]
    fn native_bundle_requires_original_os_capture_and_reproducible_crop() {
        let (root, receipt, _) = playable_acceptance_fixture();
        let raw = root.path().join("screenshots/120.os.png");
        let original = fs::read(&raw).expect("retain the original full-window OS image");
        fs::remove_file(&raw).unwrap();
        assert!(validate_native_window_bundle(
            root.path(),
            &receipt,
            runtime_contract().inventory_limits
        )
        .is_err());
        fs::write(&raw, b"different OS capture").unwrap();
        assert!(validate_native_window_bundle(
            root.path(),
            &receipt,
            runtime_contract().inventory_limits
        )
        .is_err());
        let other = fs::read(root.path().join("screenshots/300.os.png")).unwrap();
        fs::write(&raw, &other).unwrap();
        let mut forged = receipt.clone();
        forged.screenshots[0].original_os_capture.byte_length = other.len() as u64;
        forged.screenshots[0].original_os_capture.sha256 = format!("{:x}", Sha256::digest(&other));
        assert!(validate_native_window_bundle(
            root.path(),
            &forged,
            runtime_contract().inventory_limits
        )
        .is_err());
        fs::write(&raw, original).unwrap();
        assert!(validate_native_window_bundle(
            root.path(),
            &receipt,
            runtime_contract().inventory_limits
        )
        .is_ok());
    }

    /// Build the accepted playable bundle used by the acceptance-validation tests.
    #[test]
    fn native_final_config_receipt_cannot_disagree_with_rehashed_inventory() {
        let (root, _, mut manifest) = playable_acceptance_fixture();
        validate_native_acceptance_bundle(root.path(), &manifest).unwrap();
        fs::write(root.path().join("config-final/uqm.cfg"), b"volume=17\n").unwrap();
        manifest.retained_files =
            native_acceptance_inventory(root.path(), manifest.runtime_contract.inventory_limits)
                .unwrap();
        assert!(validate_native_acceptance_bundle(root.path(), &manifest).is_err());
    }

    fn playable_acceptance_fixture() -> (ScenarioRoot, NativeWindowReceipt, NativeAcceptanceManifest)
    {
        let mut proof = NativeWindowProof::new(process(), bounds(), policy());
        advance(&mut proof, 120);
        proof
            .record_screenshot(screenshot(NativeScreenshotStage::Stable, 120))
            .unwrap();
        for presentation in 121..299 {
            proof.observe_visible(observation(presentation)).unwrap();
        }
        proof
            .observe_visible(semantic_observation(299, 5, 1, 300))
            .unwrap();
        assert_eq!(proof.stable_presentations, 299);
        assert_eq!(
            proof.record_screenshot(screenshot(NativeScreenshotStage::Playable, 299)),
            Err(NativeWindowProofError::ScreenshotStage)
        );

        proof
            .observe_visible(semantic_observation(300, 5, 1, 300))
            .unwrap();
        proof
            .record_screenshot(screenshot(NativeScreenshotStage::Playable, 300))
            .unwrap();
        let mut receipt = proof.finish().unwrap();
        assert_eq!(receipt.stable_presentations, 300);
        assert!(receipt.passed);
        assert!(validate_native_window_receipt(&receipt).is_ok());

        let root = ScenarioRoot::new().unwrap();
        for screenshot in &mut receipt.screenshots {
            let pixel = match screenshot.stage {
                NativeScreenshotStage::Stable => image::Rgb([0, 0, 0]),
                NativeScreenshotStage::Playable | NativeScreenshotStage::Checkpoint { .. } => {
                    image::Rgb([255, 255, 255])
                }
            };
            let os_bounds = screenshot.binding.os_bounds;
            let image = image::RgbImage::from_pixel(os_bounds.width, os_bounds.height, pixel);
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            let raw = bytes.into_inner();
            let bytes = super::super::native_capture::normalize_native_capture(
                &raw,
                os_bounds,
                bounds(),
                runtime_contract().capture_budget_bytes,
            )
            .unwrap();
            let path = root.path().join(&screenshot.relative_path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, &bytes).unwrap();
            fs::write(
                root.path()
                    .join(&screenshot.original_os_capture.relative_path),
                &raw,
            )
            .unwrap();
            screenshot.original_os_capture.byte_length = raw.len() as u64;
            screenshot.original_os_capture.sha256 = format!("{:x}", Sha256::digest(&raw));
            screenshot.byte_length = bytes.len() as u64;
            screenshot.sha256 = format!("{:x}", Sha256::digest(&bytes));
        }
        let playable_position = receipt
            .screenshots
            .iter()
            .position(|screenshot| screenshot.stage == NativeScreenshotStage::Playable)
            .unwrap();
        let playable_path = root
            .path()
            .join(&receipt.screenshots[playable_position].relative_path);
        let original_playable = fs::read(&playable_path).unwrap();
        let equal_pixels = image::RgbaImage::from_pixel(
            bounds().width,
            bounds().height,
            image::Rgba([0, 0, 0, 255]),
        );
        let mut equal_bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(equal_pixels)
            .write_to(&mut equal_bytes, image::ImageFormat::Png)
            .unwrap();
        let equal_bytes = equal_bytes.into_inner();
        assert_ne!(original_playable, equal_bytes);
        fs::write(&playable_path, &equal_bytes).unwrap();
        let mut equal_pixel_receipt = receipt.clone();
        equal_pixel_receipt.screenshots[playable_position].byte_length = equal_bytes.len() as u64;
        equal_pixel_receipt.screenshots[playable_position].sha256 =
            format!("{:x}", Sha256::digest(&equal_bytes));
        assert_eq!(
            validate_native_window_bundle(
                root.path(),
                &equal_pixel_receipt,
                runtime_contract().inventory_limits,
            ),
            Err(NativeWindowProofError::ScreenshotStage)
        );
        fs::write(&playable_path, original_playable).unwrap();
        assert!(validate_native_window_bundle(
            root.path(),
            &receipt,
            runtime_contract().inventory_limits,
        )
        .is_ok());
        let mut altered_post_capture = receipt.clone();
        altered_post_capture.screenshots[0]
            .post_capture_observation
            .binding
            .window_id += 1;
        assert_eq!(
            validate_native_window_receipt(&altered_post_capture),
            Err(NativeWindowProofError::ScreenshotIdentity)
        );
        let mut reordered_post_capture = receipt.clone();
        reordered_post_capture.screenshots.swap(0, 1);
        assert_eq!(
            validate_native_window_receipt(&reordered_post_capture),
            Err(NativeWindowProofError::Receipt)
        );
        let trace_records = [
            trace_record(0, crate::automation::trace::RecordKind::RunStart, None),
            trace_record(
                1,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("player_input_observed:key=Thrust:intended=1:current=1:pulsed=1"),
            ),
            trace_record(
                2,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("player_input:key=Thrust:value=1"),
            ),
            trace_record(
                3,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("battle_frames_verified:count=300"),
            ),
            trace_record(4, crate::automation::trace::RecordKind::RunEnd, None),
        ];
        let trace_bytes = trace_records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>()
            .into_bytes();
        let trace_path = root.path().join("automation/trace.jsonl");
        fs::create_dir_all(trace_path.parent().unwrap()).unwrap();
        fs::write(&trace_path, &trace_bytes).unwrap();
        fs::create_dir(root.path().join("config-final")).unwrap();
        fs::write(
            root.path().join("config-initial.json"),
            br#"{"schema":"uqm-native-initial-config-v1","files":[]}"#,
        )
        .unwrap();
        fs::write(
            root.path().join("config-final.json"),
            br#"{"schema":"uqm-native-final-config-v1","files":[]}"#,
        )
        .unwrap();
        let executable_bytes = b"native-executable";
        let executable_path = root.path().join("inputs/uqm");
        fs::create_dir_all(executable_path.parent().unwrap()).unwrap();
        fs::write(&executable_path, executable_bytes).unwrap();
        let executable_input = NativeRetainedInput {
            relative_path: "inputs/uqm".to_string(),
            byte_length: executable_bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(executable_bytes)),
        };
        let linked_root = root.path().join("inputs/linked-build");
        fs::create_dir_all(&linked_root).unwrap();
        let linked_members: [(&str, &[u8]); 4] = [
            (
                "cargo-messages.jsonl",
                concat!(
                    "{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///repo/rust#uqm@0.8.0\",\"target\":{\"name\":\"uqm\",\"kind\":[\"bin\"]},\"executable\":\"/tmp/uqm\",\"filenames\":[]}\n",
                    "{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///repo/rust#uqm@0.8.0\",\"target\":{\"name\":\"uqm_rust\",\"kind\":[\"rlib\"]},\"executable\":null,\"filenames\":[\"/tmp/libuqm_rust-a.rlib\"]}\n",
                    "{\"reason\":\"build-script-executed\",\"package_id\":\"path+file:///repo/rust/crates/platform#uqm-platform@0.8.0\",\"out_dir\":\"/tmp/out\"}\n",
                    "{\"reason\":\"build-finished\",\"success\":true}\n"
                )
                .as_bytes(),
            ),
            ("rust-archive.rlib", b"rust archive"),
            ("Cargo.toml", b"[package]\nname = \"uqm\"\n"),
            ("Cargo.lock", b"# lock\n"),
        ];
        let linked_input = |filename: &str| {
            let bytes = linked_members
                .iter()
                .find_map(|(name, bytes)| (*name == filename).then_some(*bytes))
                .unwrap();
            NativeRetainedInput {
                relative_path: format!("inputs/linked-build/{filename}"),
                byte_length: bytes.len() as u64,
                sha256: format!("{:x}", Sha256::digest(bytes)),
            }
        };
        for (filename, bytes) in linked_members {
            fs::write(linked_root.join(filename), bytes).unwrap();
        }
        let linked_receipt = NativeLinkedBuildReceipt {
            schema: NATIVE_LINKED_BUILD_RECEIPT_SCHEMA.to_string(),
            source_sha: "a".repeat(40),
            cargo_command: std::iter::once("/toolchain/cargo")
                .chain(NATIVE_LINKED_BUILD_ARGUMENTS)
                .map(str::to_string)
                .collect(),
            feature: "audio_heart,debug-process".to_string(),
            cargo_executable_path: "/tmp/uqm".to_string(),
            cargo_rust_archive_path: "/tmp/libuqm_rust-a.rlib".to_string(),
            cargo_out_dir: "/tmp/out".to_string(),
            executable: executable_input.clone(),
            cargo_messages: linked_input("cargo-messages.jsonl"),
            rust_archive: linked_input("rust-archive.rlib"),
            cargo_manifest: linked_input("Cargo.toml"),
            cargo_lock: linked_input("Cargo.lock"),
        };
        fs::write(
            linked_root.join("linked-build-receipt.json"),
            serde_json::to_vec(&linked_receipt).unwrap(),
        )
        .unwrap();
        let script_bytes = include_bytes!("../../scripts/linked-playable-v1.json");
        let script_path = root.path().join("inputs/linked-playable-v1.json");
        fs::write(&script_path, script_bytes).unwrap();
        let content_bytes = b"native-content-package";
        let content_path = root
            .path()
            .join("inputs/content/packages/uqm-0.8.0-content.uqm");
        fs::create_dir_all(content_path.parent().unwrap()).unwrap();
        fs::write(&content_path, content_bytes).unwrap();
        fs::write(root.path().join("inputs/content/version"), b"0.8.0\n").unwrap();
        fs::write(
            root.path().join("native-window-proof.json"),
            serde_json::to_vec(&NativeWindowConfigFile {
                schema: NATIVE_WINDOW_CONFIG_SCHEMA.to_string(),
                nonce: receipt.binding.process.nonce.clone(),
                client_bounds: receipt.binding.client_bounds,
                runtime_contract: runtime_contract(),
                acceptance_policy: policy(),
            })
            .unwrap(),
        )
        .unwrap();
        fs::write(
            root.path().join("automation/native-window-state.json"),
            serde_json::to_vec(&NativeWindowChildState {
                trace_prefix: None,
                schema: NATIVE_WINDOW_STATE_SCHEMA.to_string(),
                nonce: receipt.binding.process.nonce.clone(),
                pid: receipt.binding.process.pid,
                sdl_window_id: Some(17),
                window_token: None,
                os_window: None,
                committed_presentation: 300,
                shown: true,
                requested_client_bounds: receipt.binding.client_bounds,
                client_bounds: receipt.binding.client_bounds,
                semantic: receipt.observations.last().unwrap().semantic,
            })
            .unwrap(),
        )
        .unwrap();
        fs::write(
            root.path().join("automation/native-window-ack.json"),
            serde_json::to_vec(&NativeWindowAck {
                schema: NATIVE_WINDOW_ACK_SCHEMA.to_string(),
                nonce: receipt.binding.process.nonce.clone(),
                committed_presentation: 300,
            })
            .unwrap(),
        )
        .unwrap();
        let manifest = NativeAcceptanceManifest {
            schema: NATIVE_ACCEPTANCE_SCHEMA.to_string(),
            command: vec![
                "/tmp/inputs/uqm".to_string(),
                "--configdir=/tmp/config".to_string(),
                "--contentdir=/tmp/inputs/content".to_string(),
                "--automation-script=/tmp/inputs/linked-playable-v1.json".to_string(),
                "--automation-output=/tmp/runtime-automation".to_string(),
                "--native-window-proof=/tmp/native-window-proof.json".to_string(),
            ],
            environment: std::collections::BTreeMap::from([(
                "SDL_AUDIODRIVER".to_string(),
                "dummy".to_string(),
            )]),
            execution_identity: NativeExecutionIdentity {
                real_uid: 501,
                effective_uid: 501,
                launchd_manager_uid: 501,
                launchd_manager_name: "Aqua".to_string(),
            },
            executable: executable_input,
            script: NativeRetainedInput {
                relative_path: "inputs/linked-playable-v1.json".to_string(),
                byte_length: script_bytes.len() as u64,
                sha256: format!("{:x}", Sha256::digest(script_bytes)),
            },
            content_package: NativeRetainedInput {
                relative_path: "inputs/content/packages/uqm-0.8.0-content.uqm".to_string(),
                byte_length: content_bytes.len() as u64,
                sha256: format!("{:x}", Sha256::digest(content_bytes)),
            },
            runtime_contract: runtime_contract(),
            acceptance_policy: policy(),
            retained_files: native_acceptance_inventory(
                root.path(),
                runtime_contract().inventory_limits,
            )
            .unwrap(),
            trace_path: "automation/trace.jsonl".to_string(),
            trace_byte_length: trace_bytes.len() as u64,
            trace_sha256: format!("{:x}", Sha256::digest(&trace_bytes)),
            child: NativeChildCleanupReceipt {
                process: receipt.binding.process.clone(),
                exit_code: Some(0),
                signal: None,
                term_sent: false,
                kill_sent: false,
                stdout_bytes: 0,
                stderr_bytes: 0,
                output_drained: true,
                initial_process_group_empty: true,
                config_root_removed: true,
                materialized_content_removed: true,
            },
            window: receipt.clone(),
            publications: receipt
                .observations
                .iter()
                .map(|observation| NativeWindowPublication {
                    state: NativeWindowChildState {
                        trace_prefix: None,
                        schema: NATIVE_WINDOW_STATE_SCHEMA.to_string(),
                        nonce: receipt.binding.process.nonce.clone(),
                        pid: receipt.binding.process.pid,
                        sdl_window_id: Some(17),
                        window_token: None,
                        os_window: None,
                        committed_presentation: observation.committed_presentation,
                        shown: true,
                        requested_client_bounds: receipt.binding.client_bounds,
                        client_bounds: observation.binding.client_bounds,
                        semantic: observation.semantic,
                    },
                    acknowledgement: NativeWindowAck {
                        schema: NATIVE_WINDOW_ACK_SCHEMA.to_string(),
                        nonce: receipt.binding.process.nonce.clone(),
                        committed_presentation: observation.committed_presentation,
                    },
                })
                .collect(),
            passed: true,
        };
        let mut manifest = manifest;
        add_fixture_checkpoint(root.path(), &mut manifest);
        (root, receipt, manifest)
    }

    fn add_fixture_checkpoint(root: &Path, manifest: &mut NativeAcceptanceManifest) {
        let source = br#"{"version":1,"name":"linked-playable-v1","native_obligation":"linked_playable","budgets":{"max_input_ticks":2500,"max_presentations":5000,"max_wallclock_seconds":240},"steps":[{"action":"assert_battle_frames","minimum":300},{"action":"finish"}]}"#;
        fs::write(root.join(&manifest.script.relative_path), source).unwrap();
        manifest.script.byte_length = source.len() as u64;
        manifest.script.sha256 = format!("{:x}", Sha256::digest(source));
        let script = crate::automation::validate_script(
            crate::automation::parse_script(source, "fixture.json").unwrap(),
            "fixture.json",
        )
        .unwrap();
        let plan =
            super::super::native_checkpoint::NativeCheckpointPlan::derive(source, &script).unwrap();
        let mut records: Vec<crate::automation::TraceRecord> =
            fs::read_to_string(root.join(&manifest.trace_path))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
        let mut end = records.pop().unwrap();
        let frame = crate::automation::trace::PresentationEvidence {
            count: 300,
            generation: 1,
            width: 320,
            height: 240,
        };
        let mut present = trace_record(4, crate::automation::trace::RecordKind::Presentation, None);
        present.presentation = Some(frame.clone());
        records.push(present);
        let mut marker = trace_record(5, crate::automation::trace::RecordKind::Checkpoint, None);
        marker.presentation = Some(frame);
        marker.checkpoint = Some(crate::automation::trace::CheckpointEvidence {
            id: plan.checkpoints[0].id.clone(),
        });
        records.push(marker);
        end.sequence = 6;
        records.push(end);
        let bytes = records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>()
            .into_bytes();
        fs::write(root.join(&manifest.trace_path), &bytes).unwrap();
        manifest.trace_byte_length = bytes.len() as u64;
        manifest.trace_sha256 = format!("{:x}", Sha256::digest(&bytes));
        manifest.window.checkpoint_plan = Some(plan);
        manifest
            .window
            .observations
            .last_mut()
            .unwrap()
            .semantic
            .trace_record_count = 7;
        let shot = manifest.window.screenshots.last_mut().unwrap();
        shot.trace_record_count = 7;
        shot.post_capture_observation.semantic.trace_record_count = 7;
        let mut checkpoint = shot.clone();
        checkpoint.stage = NativeScreenshotStage::Checkpoint { action_index: 0 };
        checkpoint.relative_path = "screenshots/checkpoint-0000.png".into();
        checkpoint.original_os_capture.relative_path = "screenshots/checkpoint-0000.os.png".into();
        fs::copy(
            root.join(&shot.relative_path),
            root.join(&checkpoint.relative_path),
        )
        .unwrap();
        fs::copy(
            root.join(&shot.original_os_capture.relative_path),
            root.join(&checkpoint.original_os_capture.relative_path),
        )
        .unwrap();
        manifest.window.screenshots.push(checkpoint);
        let state = &mut manifest.publications.last_mut().unwrap().state;
        state.semantic.trace_record_count = 7;
        fs::write(
            root.join("automation/native-window-state.json"),
            serde_json::to_vec(state).unwrap(),
        )
        .unwrap();
        manifest.retained_files =
            native_acceptance_inventory(root, runtime_contract().inventory_limits).unwrap();
    }

    #[test]
    fn native_final_semantics_follow_publications_after_the_last_checkpoint() {
        let (root, _, mut manifest) = playable_acceptance_fixture();
        let mut records: Vec<crate::automation::TraceRecord> =
            fs::read_to_string(root.path().join(&manifest.trace_path))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
        let mut end = records.pop().unwrap();
        let mut observed = records[1].clone();
        observed.sequence = 6;
        let mut accepted = records[2].clone();
        accepted.sequence = 7;
        records.extend([observed, accepted]);
        end.sequence = 8;
        records.push(end);
        manifest
            .publications
            .last_mut()
            .unwrap()
            .state
            .semantic
            .trace_record_count = 6;
        manifest
            .window
            .observations
            .last_mut()
            .unwrap()
            .semantic
            .trace_record_count = 6;
        for shot in manifest
            .window
            .screenshots
            .iter_mut()
            .filter(|shot| shot.committed_presentation == 300)
        {
            shot.trace_record_count = 6;
            shot.post_capture_observation.semantic.trace_record_count = 6;
        }
        assert!(
            super::super::native_checkpoint::validate_correlations(&manifest, &records).is_ok()
        );
        let mut publication = manifest.publications.last().unwrap().clone();
        publication.state.committed_presentation += 1;
        publication.acknowledgement.committed_presentation += 1;
        publication.state.semantic = native_window_trace_semantic_snapshot(&records).unwrap();
        assert_eq!(
            publication.state.semantic.accepted_player_inputs,
            manifest.window.input_events + 1
        );
        manifest.publications.push(publication);
        assert!(validate_recorded_semantics(&manifest, &records).is_ok());
        manifest
            .publications
            .last_mut()
            .unwrap()
            .state
            .semantic
            .accepted_player_inputs -= 1;
        assert!(validate_recorded_semantics(&manifest, &records).is_err());
    }

    #[test]
    fn playable_floor_rejects_299_and_accepts_300_with_semantic_evidence() {
        let (_root, receipt, manifest) = playable_acceptance_fixture();
        assert_eq!(receipt.stable_presentations, 300);
        assert!(receipt.passed);
        assert!(manifest.passed);
    }

    #[cfg(unix)]
    #[test]
    fn shared_virtual_inventory_preserves_identity_and_empty_objects() {
        use super::super::native_artifacts::{ArtifactBudget, SharedSnapshot};

        let suite = tempfile::tempdir().unwrap();
        let scenario = suite.path().join("scenarios/0000");
        fs::create_dir_all(&scenario).unwrap();
        let limits = runtime_contract().inventory_limits;
        let mut store =
            SharedSnapshot::create(&suite.path().join("shared"), ArtifactBudget::new(limits))
                .unwrap();
        store.insert("inputs/uqm", b"binary").unwrap();
        store.insert("inputs/empty", b"").unwrap();
        store.seal().unwrap();
        let references = store
            .references(&["inputs/uqm".into(), "inputs/empty".into()])
            .unwrap();
        let reference_bytes = serde_json::to_vec(&references).unwrap();
        fs::write(scenario.join("shared-inputs.json"), &reference_bytes).unwrap();
        let expected: Vec<_> = [
            ("inputs/empty", b"".as_slice()),
            ("inputs/uqm", b"binary".as_slice()),
            ("shared-inputs.json", reference_bytes.as_slice()),
        ]
        .into_iter()
        .map(|(path, bytes)| NativeRetainedInput {
            relative_path: path.into(),
            byte_length: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        })
        .collect();
        let object = suite
            .path()
            .join("shared")
            .join(&references.members["inputs/uqm"].relative_path);
        for inventory in [
            native_acceptance_inventory,
            native_acceptance_failure_inventory,
        ] {
            assert_eq!(inventory(&scenario, limits).unwrap(), expected);
            let physical = scenario.join("inputs/uqm");
            fs::create_dir_all(scenario.join("inputs")).unwrap();
            fs::write(&physical, b"mutant").unwrap();
            assert_eq!(
                inventory(&scenario, limits),
                Err(NativeWindowProofError::Receipt)
            );
            fs::remove_file(physical).unwrap();
            for bytes in [b"mutant".as_slice(), b"binary!", b"bin"] {
                fs::remove_file(&object).unwrap();
                fs::write(&object, bytes).unwrap();
                assert_eq!(
                    inventory(&scenario, limits),
                    Err(NativeWindowProofError::Receipt)
                );
            }
            fs::remove_file(&object).unwrap();
            fs::write(&object, b"binary").unwrap();
            assert_eq!(inventory(&scenario, limits).unwrap(), expected);
        }
    }

    #[test]
    fn shared_native_receipt_replays_retained_inputs_after_relocation() {
        use super::super::native_artifacts::{ArtifactBudget, SharedInputs, SharedSnapshot};
        let (source, _, mut manifest) = playable_acceptance_fixture();
        let suite = tempfile::tempdir().unwrap();
        let scenario = suite.path().join("scenarios/0000");
        fs::create_dir_all(&scenario).unwrap();
        let limits = manifest.runtime_contract.inventory_limits;
        let mut store =
            SharedSnapshot::create(&suite.path().join("shared"), ArtifactBudget::new(limits))
                .unwrap();
        let mut names = Vec::new();
        for member in &manifest.retained_files {
            let bytes = fs::read(source.path().join(&member.relative_path)).unwrap();
            if member.relative_path.starts_with("inputs/") {
                store.insert(&member.relative_path, &bytes).unwrap();
                names.push(member.relative_path.clone());
            } else {
                let output = scenario.join(&member.relative_path);
                fs::create_dir_all(output.parent().unwrap()).unwrap();
                fs::write(output, bytes).unwrap();
            }
        }
        store.seal().unwrap();
        let references = store.references(&names).unwrap();
        fs::write(
            scenario.join("shared-inputs.json"),
            serde_json::to_vec(&references).unwrap(),
        )
        .unwrap();
        drop(source);
        manifest.retained_files = native_acceptance_inventory(&scenario, limits).unwrap();
        validate_native_acceptance_bundle(&scenario, &manifest).unwrap();

        // The runner publishes v2 states, then writes the success manifest with compact history.
        let trace = fs::read(scenario.join(&manifest.trace_path)).unwrap();
        for publication in &mut manifest.publications {
            let state = &mut publication.state;
            let prefix_len = trace
                .split_inclusive(|byte| *byte == b'\n')
                .take(state.semantic.trace_record_count as usize)
                .map(<[u8]>::len)
                .sum::<usize>();
            state.schema = COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.to_string();
            state.sdl_window_id = None;
            state.window_token = Some(17);
            state.os_window = Some(NativeOsWindow::MacosWindowNumber(99));
            state.trace_prefix = Some(NativeTracePrefix {
                byte_length: prefix_len as u64,
                sha256: format!("{:x}", Sha256::digest(&trace[..prefix_len])),
            });
        }
        fs::write(
            scenario.join("automation/native-window-state.json"),
            serde_json::to_vec(&manifest.publications.last().unwrap().state).unwrap(),
        )
        .unwrap();
        manifest.retained_files = native_acceptance_inventory(&scenario, limits).unwrap();
        let manifest_path = scenario.join("native-acceptance.json");
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

        let relocated = tempfile::tempdir().unwrap();
        let relocated_suite = relocated.path().join("suite");
        fs::rename(suite.path(), &relocated_suite).unwrap();
        let scenario = relocated_suite.join("scenarios/0000");
        let decoded: NativeAcceptanceManifest =
            serde_json::from_slice(&fs::read(scenario.join("native-acceptance.json")).unwrap())
                .unwrap();
        assert_eq!(decoded.publications, manifest.publications);
        validate_native_acceptance_bundle(&scenario, &decoded).unwrap();

        let mut forged = decoded.clone();
        forged.publications[0]
            .state
            .trace_prefix
            .as_mut()
            .unwrap()
            .sha256 = "0".repeat(64);
        assert!(validate_native_acceptance_bundle(&scenario, &forged).is_err());
        let references = SharedInputs::open(&scenario, 1024 * 1024).unwrap().unwrap();
        let executable = references
            .path(&scenario, "inputs/uqm", limits.member_bytes)
            .unwrap();
        fs::remove_file(&executable).unwrap();
        fs::write(executable, b"different executable").unwrap();
        assert!(validate_native_acceptance_bundle(&scenario, &decoded).is_err());
    }

    #[test]
    fn linked_playable_bundle_before_explicit_obligations_still_replays() {
        let (root, _, mut manifest) = playable_acceptance_fixture();
        let script_path = root.path().join(&manifest.script.relative_path);
        let source = fs::read_to_string(&script_path)
            .unwrap()
            .replace(r#""native_obligation":"linked_playable","#, "");
        fs::write(script_path, source.as_bytes()).unwrap();
        manifest.script.byte_length = source.len() as u64;
        manifest.script.sha256 = format!("{:x}", Sha256::digest(source.as_bytes()));
        manifest
            .window
            .checkpoint_plan
            .as_mut()
            .unwrap()
            .source_sha256 = manifest.script.sha256.clone();
        manifest.retained_files =
            native_acceptance_inventory(root.path(), manifest.runtime_contract.inventory_limits)
                .unwrap();
        validate_native_acceptance_bundle(root.path(), &manifest).unwrap();
    }

    #[test]
    fn native_checkpoint_bundle_rejects_forged_plans_and_rehashed_action_evidence() {
        let (root, _, manifest) = playable_acceptance_fixture();
        assert!(validate_native_acceptance_bundle(root.path(), &manifest).is_ok());
        for mutation in 0..7 {
            let mut changed = manifest.clone();
            let plan = changed.window.checkpoint_plan.as_mut().unwrap();
            match mutation {
                0 => plan.source_sha256 = "0".repeat(64),
                1 => plan.resolved_sha256 = "0".repeat(64),
                2 => plan.linked_floors = false,
                3 => plan.checkpoints.clear(),
                4 => plan.checkpoints.push(plan.checkpoints[0].clone()),
                5 => plan.checkpoints[0].id.push('x'),
                6 => plan.checkpoints[0].action_index += 1,
                _ => unreachable!(),
            }
            assert!(
                validate_native_acceptance_bundle(root.path(), &changed).is_err(),
                "plan mutation {mutation}"
            );
        }
        let original = fs::read(root.path().join(&manifest.trace_path)).unwrap();
        let records: Vec<crate::automation::TraceRecord> = original
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect();
        for mutation in 0..5 {
            let mut records = records.clone();
            match mutation {
                0 => records[5].checkpoint.as_mut().unwrap().id.push('x'),
                1 => records[5].presentation.as_mut().unwrap().generation += 1,
                2 => records[5].presentation.as_mut().unwrap().count += 1,
                3 => records[3].label = Some("battle_frames_verified:count=299".into()),
                4 => records[5].kind = crate::automation::trace::RecordKind::InputTick,
                _ => unreachable!(),
            }
            let bytes = records
                .iter()
                .map(|record| record.to_jsonl().unwrap())
                .collect::<String>()
                .into_bytes();
            fs::write(root.path().join(&manifest.trace_path), &bytes).unwrap();
            let mut changed = manifest.clone();
            changed.trace_byte_length = bytes.len() as u64;
            changed.trace_sha256 = format!("{:x}", Sha256::digest(&bytes));
            changed.retained_files =
                native_acceptance_inventory(root.path(), runtime_contract().inventory_limits)
                    .unwrap();
            assert!(
                validate_native_acceptance_bundle(root.path(), &changed).is_err(),
                "rehashed trace mutation {mutation}"
            );
        }
        fs::write(root.path().join(&manifest.trace_path), original).unwrap();
        assert!(validate_native_acceptance_bundle(root.path(), &manifest).is_ok());
    }

    #[test]
    fn linked_build_receipt_mutations_are_rejected() {
        let (root, _receipt, manifest) = playable_acceptance_fixture();
        let relocated = tempfile::tempdir().unwrap();
        for retained in &manifest.retained_files {
            let source = root.path().join(&retained.relative_path);
            let destination = relocated.path().join(&retained.relative_path);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::copy(source, destination).unwrap();
        }
        assert!(validate_native_acceptance_bundle(relocated.path(), &manifest).is_ok());
        let mut descriptor_bound = manifest.clone();
        descriptor_bound.command = vec![
            "./inputs/uqm".to_string(),
            "--configdir=./config".to_string(),
            "--contentdir=./inputs/content".to_string(),
            "--automation-script=./inputs/linked-playable-v1.json".to_string(),
            "--automation-output=./runtime-automation".to_string(),
            "--native-window-proof=./native-window-proof.json".to_string(),
        ];
        assert!(validate_native_acceptance_bundle(root.path(), &descriptor_bound).is_ok());
        let linked_receipt_path = root
            .path()
            .join("inputs/linked-build/linked-build-receipt.json");
        let linked_receipt_bytes = fs::read(&linked_receipt_path).unwrap();
        let linked_receipt_value: serde_json::Value =
            serde_json::from_slice(&linked_receipt_bytes).unwrap();
        let mutations = [
            ("schema", serde_json::json!("wrong")),
            (
                "cargo_command",
                serde_json::json!(["/toolchain/cargo", "build"]),
            ),
            ("feature", serde_json::json!("audio_heart")),
            ("cargo_executable_path", serde_json::json!("/tmp/other")),
            ("cargo_rust_archive_path", serde_json::json!("/tmp/other.a")),
            ("cargo_out_dir", serde_json::json!("/tmp/other-out")),
        ];
        for (field, replacement) in mutations {
            let mut changed = linked_receipt_value.clone();
            changed[field] = replacement;
            let changed_bytes = serde_json::to_vec(&changed).unwrap();
            fs::write(&linked_receipt_path, &changed_bytes).unwrap();
            let mut changed_manifest = descriptor_bound.clone();
            let retained = changed_manifest
                .retained_files
                .iter_mut()
                .find(|input| {
                    input.relative_path == "inputs/linked-build/linked-build-receipt.json"
                })
                .unwrap();
            retained.byte_length = changed_bytes.len() as u64;
            retained.sha256 = format!("{:x}", Sha256::digest(&changed_bytes));
            assert_eq!(
                validate_linked_build_receipt_bundle(root.path(), &changed_manifest),
                Err(NativeWindowProofError::Receipt)
            );
        }
        fs::write(&linked_receipt_path, &linked_receipt_bytes).unwrap();
        for field in [
            "executable",
            "cargo_messages",
            "rust_archive",
            "cargo_manifest",
            "cargo_lock",
        ] {
            let mut changed = linked_receipt_value.clone();
            changed[field]["sha256"] = serde_json::json!("0".repeat(64));
            let changed_bytes = serde_json::to_vec(&changed).unwrap();
            fs::write(&linked_receipt_path, &changed_bytes).unwrap();
            let mut changed_manifest = descriptor_bound.clone();
            let retained = changed_manifest
                .retained_files
                .iter_mut()
                .find(|input| {
                    input.relative_path == "inputs/linked-build/linked-build-receipt.json"
                })
                .unwrap();
            retained.byte_length = changed_bytes.len() as u64;
            retained.sha256 = format!("{:x}", Sha256::digest(&changed_bytes));
            assert_eq!(
                validate_linked_build_receipt_bundle(root.path(), &changed_manifest),
                Err(NativeWindowProofError::Receipt),
                "accepted mutated {field} identity"
            );
        }
        fs::write(&linked_receipt_path, &linked_receipt_bytes).unwrap();
        for member in [
            "inputs/uqm",
            "inputs/linked-build/cargo-messages.jsonl",
            "inputs/linked-build/rust-archive.rlib",
            "inputs/linked-build/Cargo.toml",
            "inputs/linked-build/Cargo.lock",
        ] {
            let path = root.path().join(member);
            let original = fs::read(&path).unwrap();
            let mut changed = original.clone();
            changed.push(b'x');
            fs::write(&path, changed).unwrap();
            assert_eq!(
                validate_linked_build_receipt_bundle(root.path(), &descriptor_bound),
                Err(NativeWindowProofError::Receipt),
                "accepted mutated retained member {member}"
            );
            fs::write(path, original).unwrap();
        }
    }

    /// The success manifest keeps its original 1 MiB reservation. A healthy
    /// 5073-presentation run once failed it by retaining one verbose record per
    /// presentation; the history is now stored compactly, without dropping any.
    #[test]
    fn a_long_runs_manifest_fits_the_one_mebibyte_reservation_without_losing_publications() {
        let (_root, _receipt, mut manifest) = playable_acceptance_fixture();
        let template = manifest.publications[0].clone();
        manifest.publications = (1..=24_000_u64)
            .map(|count| {
                let mut publication = template.clone();
                publication.state.committed_presentation = count;
                publication.acknowledgement.committed_presentation = count;
                publication.state.semantic.trace_record_count = 2 * count + count % 3;
                publication.state.semantic.accepted_player_inputs = count / 40;
                publication
            })
            .collect();
        let encoded = serde_json::to_vec(&manifest).unwrap();
        assert!(encoded.len() <= 1024 * 1024, "{}", encoded.len());
        let decoded: NativeAcceptanceManifest = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, manifest);
    }

    #[test]
    fn sparse_publications_retain_every_observation_and_capture_obligation() {
        let (root, _receipt, mut manifest) = playable_acceptance_fixture();
        let required: std::collections::BTreeSet<_> = manifest
            .window
            .screenshots
            .iter()
            .map(|shot| shot.committed_presentation)
            .chain([
                manifest.window.first_visible_presentation,
                manifest.window.final_committed_presentation,
            ])
            .collect();
        manifest
            .window
            .observations
            .retain(|observation| required.contains(&observation.committed_presentation));
        manifest
            .publications
            .retain(|publication| required.contains(&publication.state.committed_presentation));
        assert!(manifest.publications.len() < 10);
        validate_native_acceptance_bundle(root.path(), &manifest).unwrap();
        let mut missing_capture = manifest.clone();
        missing_capture.publications.retain(|publication| {
            publication.state.committed_presentation != policy().stable_presentation_floor
        });
        assert!(validate_native_acceptance_bundle(root.path(), &missing_capture).is_err());
        let mut reordered = manifest.clone();
        reordered.publications.swap(0, 1);
        assert!(validate_native_acceptance_bundle(root.path(), &reordered).is_err());
    }

    #[test]
    fn forged_publications_are_rejected() {
        let (root, _receipt, manifest) = playable_acceptance_fixture();
        let mut missing_publication = manifest.clone();
        missing_publication.publications.remove(120);
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &missing_publication),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_ack = manifest.clone();
        forged_ack.publications[120]
            .acknowledgement
            .committed_presentation += 1;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_ack),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_publication_semantics = manifest.clone();
        forged_publication_semantics.publications[120]
            .state
            .semantic
            .trace_record_count += 1;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_publication_semantics),
            Err(NativeWindowProofError::Receipt)
        );
        assert!(validate_native_acceptance_bundle(root.path(), &manifest).is_ok());
    }

    fn assert_failure_config_binding(root: &Path, manifest: &NativeAcceptanceFailureManifest) {
        for name in ["config-initial.json", "config-final.json"] {
            let path = root.join(name);
            let original = fs::read(&path).unwrap();
            fs::write(&path, br#"{"schema":"forged","files":[]}"#).unwrap();
            let mut changed = manifest.clone();
            changed.retained_files = native_acceptance_failure_inventory(
                root,
                manifest.runtime_contract.inventory_limits,
            )
            .unwrap();
            assert!(validate_native_acceptance_failure_bundle(root, &changed).is_err());
            fs::write(path, original).unwrap();
        }
    }

    #[test]
    fn bundle_policy_and_configuration_mismatches_are_rejected() {
        let (root, _receipt, manifest) = playable_acceptance_fixture();
        let descriptor_bound = descriptor_bound_manifest(&manifest);
        let script_path = root.path().join("inputs/linked-playable-v1.json");
        let content_path = root
            .path()
            .join("inputs/content/packages/uqm-0.8.0-content.uqm");
        let mut sparse_observations = manifest.clone();
        let stable_presentation = sparse_observations.window.screenshots[0].committed_presentation;
        let playable_presentation =
            sparse_observations.window.screenshots[1].committed_presentation;
        let first_visible = sparse_observations.window.first_visible_presentation;
        sparse_observations
            .window
            .observations
            .retain(|observation| {
                matches!(
                    observation.committed_presentation,
                    presentation
                        if presentation == first_visible
                            || presentation == stable_presentation
                            || presentation == playable_presentation
                )
            });
        assert!(validate_native_acceptance_bundle(root.path(), &sparse_observations).is_ok());
        let mut invalid_policy = manifest.clone();
        invalid_policy.acceptance_policy.stable_presentation_floor = 0;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &invalid_policy),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_runtime = manifest.clone();
        forged_runtime.runtime_contract.capture_timeout_ms += 1;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_runtime),
            Err(NativeWindowProofError::Receipt)
        );
        let mut mismatched_receipt_policy = manifest.clone();
        mismatched_receipt_policy
            .window
            .acceptance_policy
            .battle_frame_floor += 1;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &mismatched_receipt_policy),
            Err(NativeWindowProofError::Receipt)
        );
        let config_path = root.path().join("native-window-proof.json");
        let config_bytes = fs::read(&config_path).unwrap();
        let mut mismatched_config: NativeWindowConfigFile =
            serde_json::from_slice(&config_bytes).unwrap();
        mismatched_config.acceptance_policy.battle_frame_floor += 1;
        fs::write(
            &config_path,
            serde_json::to_vec(&mismatched_config).unwrap(),
        )
        .unwrap();
        let mut config_bound_manifest = manifest.clone();
        config_bound_manifest.retained_files =
            native_acceptance_inventory(root.path(), runtime_contract().inventory_limits).unwrap();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &config_bound_manifest),
            Err(NativeWindowProofError::Receipt)
        );
        fs::write(&config_path, config_bytes).unwrap();

        let failure_manifest = NativeAcceptanceFailureManifest {
            schema: NATIVE_ACCEPTANCE_FAILURE_SCHEMA.to_string(),
            command: manifest.command.clone(),
            environment: manifest.environment.clone(),
            executable: manifest.executable.clone(),
            script: manifest.script.clone(),
            content_package: manifest.content_package.clone(),
            runtime_contract: runtime_contract(),
            acceptance_policy: policy(),
            retained_files: manifest.retained_files.clone(),
            child: NativeChildCleanupReceipt {
                exit_code: None,
                signal: Some(15),
                term_sent: true,
                ..manifest.child.clone()
            },
            failure_contract: NativeAcceptanceFailureContract::ChildSupervision,
            error: "native observer interrupted child supervision".to_string(),
            passed: false,
        };
        assert!(validate_native_acceptance_failure_bundle(root.path(), &failure_manifest).is_ok());
        assert_failure_config_binding(root.path(), &failure_manifest);
        let mut descriptor_bound_failure = failure_manifest.clone();
        descriptor_bound_failure.command = descriptor_bound.command.clone();
        assert!(
            validate_native_acceptance_failure_bundle(root.path(), &descriptor_bound_failure)
                .is_ok()
        );
        let mut failure_invalid_policy = failure_manifest.clone();
        failure_invalid_policy
            .acceptance_policy
            .playable_presentation_floor = 0;
        assert_eq!(
            validate_native_acceptance_failure_bundle(root.path(), &failure_invalid_policy),
            Err(NativeWindowProofError::Receipt)
        );
        let mut failure_forged_runtime = failure_manifest.clone();
        failure_forged_runtime
            .runtime_contract
            .observer_response_budget_bytes += 1;
        assert_eq!(
            validate_native_acceptance_failure_bundle(root.path(), &failure_forged_runtime),
            Err(NativeWindowProofError::Receipt)
        );
        let mut child_exit = failure_manifest.clone();
        child_exit.failure_contract = NativeAcceptanceFailureContract::ChildExit;
        assert!(validate_native_acceptance_failure_bundle(root.path(), &child_exit).is_ok());
        let mut semantic_signal = failure_manifest.clone();
        semantic_signal.failure_contract = NativeAcceptanceFailureContract::Semantic;
        assert_eq!(
            validate_native_acceptance_failure_bundle(root.path(), &semantic_signal),
            Err(NativeWindowProofError::Receipt)
        );
        let mut observer_signal = failure_manifest.clone();
        observer_signal.failure_contract = NativeAcceptanceFailureContract::Observer;
        assert!(validate_native_acceptance_failure_bundle(root.path(), &observer_signal).is_ok());
        let mut config_cleanup_signal = failure_manifest.clone();
        config_cleanup_signal.failure_contract = NativeAcceptanceFailureContract::ConfigCleanup;
        assert_eq!(
            validate_native_acceptance_failure_bundle(root.path(), &config_cleanup_signal),
            Err(NativeWindowProofError::Receipt)
        );
        let mut observer_successful_exit = failure_manifest.clone();
        observer_successful_exit.failure_contract = NativeAcceptanceFailureContract::Observer;
        observer_successful_exit.child.exit_code = Some(0);
        observer_successful_exit.child.signal = None;
        observer_successful_exit.child.term_sent = false;
        assert!(
            validate_native_acceptance_failure_bundle(root.path(), &observer_successful_exit)
                .is_ok()
        );
        let mut observer_after_term = observer_successful_exit.clone();
        observer_after_term.child.exit_code = None;
        observer_after_term.child.signal = Some(sys::SIGTERM);
        observer_after_term.child.term_sent = true;
        assert!(
            validate_native_acceptance_failure_bundle(root.path(), &observer_after_term).is_ok()
        );
        let mut child_exit_zero = observer_successful_exit;
        child_exit_zero.failure_contract = NativeAcceptanceFailureContract::ChildExit;
        assert_eq!(
            validate_native_acceptance_failure_bundle(root.path(), &child_exit_zero),
            Err(NativeWindowProofError::Receipt)
        );
        fs::write(
            root.path().join("native-acceptance-failure.json"),
            serde_json::to_vec(&failure_manifest).unwrap(),
        )
        .unwrap();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &manifest),
            Err(NativeWindowProofError::Receipt)
        );
        assert!(validate_native_acceptance_failure_bundle(root.path(), &failure_manifest).is_ok());
        fs::write(
            root.path().join("native-acceptance.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert_eq!(
            validate_native_acceptance_failure_bundle(root.path(), &failure_manifest),
            Err(NativeWindowProofError::Receipt)
        );
        fs::remove_file(root.path().join("native-acceptance.json")).unwrap();
        fs::remove_file(root.path().join("native-acceptance-failure.json")).unwrap();
        let mut forged_failure = failure_manifest.clone();
        forged_failure.child.output_drained = false;
        assert_eq!(
            validate_native_acceptance_failure_bundle(root.path(), &forged_failure),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_failure_contract = serde_json::to_value(&failure_manifest).unwrap();
        forged_failure_contract["failure_contract"] = serde_json::json!("unknown");
        assert!(
            serde_json::from_value::<NativeAcceptanceFailureManifest>(forged_failure_contract)
                .is_err()
        );

        let mut forged_cleanup = manifest.clone();
        forged_cleanup.child.initial_process_group_empty = false;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_cleanup),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_command = manifest.clone();
        forged_command.command[0] = "/usr/bin/cargo".to_string();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_command),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_environment = manifest.clone();
        forged_environment
            .environment
            .insert("SDL_VIDEODRIVER".to_string(), "dummy".to_string());
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_environment),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_root_identity = manifest.clone();
        forged_root_identity.execution_identity.real_uid = 0;
        forged_root_identity.execution_identity.effective_uid = 0;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_root_identity),
            Err(NativeWindowProofError::Receipt)
        );
        let mut mismatched_identity = manifest.clone();
        mismatched_identity.execution_identity.effective_uid += 1;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &mismatched_identity),
            Err(NativeWindowProofError::Receipt)
        );
        let mut mismatched_launchd_identity = manifest.clone();
        mismatched_launchd_identity
            .execution_identity
            .launchd_manager_uid += 1;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &mismatched_launchd_identity),
            Err(NativeWindowProofError::Receipt)
        );
        let mut non_aqua_identity = manifest.clone();
        non_aqua_identity.execution_identity.launchd_manager_name = "Background".to_string();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &non_aqua_identity),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_process = manifest.clone();
        forged_process.child.process.pid += 1;
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_process),
            Err(NativeWindowProofError::Receipt)
        );
        let mut forged_trace = manifest.clone();
        forged_trace.trace_sha256 = "0".repeat(64);
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_trace),
            Err(NativeWindowProofError::Receipt)
        );
        let original_script = fs::read(&script_path).unwrap();
        fs::write(&script_path, b"{}\n").unwrap();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &manifest),
            Err(NativeWindowProofError::Receipt)
        );
        fs::write(&script_path, original_script).unwrap();
        let original_content = fs::read(&content_path).unwrap();
        let state_path = root.path().join("automation/native-window-state.json");
        let state_bytes = fs::read(&state_path).unwrap();
        let mut state: NativeWindowChildState = serde_json::from_slice(&state_bytes).unwrap();
        state.sdl_window_id = None;
        fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
        let mut coherent_state_tamper = manifest.clone();
        coherent_state_tamper.retained_files =
            native_acceptance_inventory(root.path(), runtime_contract().inventory_limits).unwrap();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &coherent_state_tamper),
            Err(NativeWindowProofError::Receipt)
        );
        fs::write(&state_path, state_bytes).unwrap();
        let ack_path = root.path().join("automation/native-window-ack.json");
        let ack_bytes = fs::read(&ack_path).unwrap();
        let mut ack: NativeWindowAck = serde_json::from_slice(&ack_bytes).unwrap();
        ack.committed_presentation -= 1;
        fs::write(&ack_path, serde_json::to_vec(&ack).unwrap()).unwrap();
        let mut coherent_ack_tamper = manifest.clone();
        coherent_ack_tamper.retained_files =
            native_acceptance_inventory(root.path(), runtime_contract().inventory_limits).unwrap();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &coherent_ack_tamper),
            Err(NativeWindowProofError::Receipt)
        );
        fs::write(&ack_path, ack_bytes).unwrap();
        fs::write(&content_path, b"tampered-content").unwrap();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &manifest),
            Err(NativeWindowProofError::Receipt)
        );
        fs::write(&content_path, original_content).unwrap();
        let mut forged_content = manifest.clone();
        forged_content.content_package.sha256 = "0".repeat(64);
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &forged_content),
            Err(NativeWindowProofError::Receipt)
        );
        let mut omitted_inventory = manifest.clone();
        omitted_inventory.retained_files.pop();
        let mut unretained_content_route = manifest.clone();
        unretained_content_route.command[2] = "--contentdir=/tmp/unretained".to_string();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &unretained_content_route),
            Err(NativeWindowProofError::Receipt)
        );
        let mut extra_command_argument = manifest.clone();
        extra_command_argument.command.push("--forged".to_string());
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &extra_command_argument),
            Err(NativeWindowProofError::Receipt)
        );
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &omitted_inventory),
            Err(NativeWindowProofError::Receipt)
        );
        let unexpected = root.path().join("unexpected.bin");
        fs::write(&unexpected, b"unexpected").unwrap();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &manifest),
            Err(NativeWindowProofError::Receipt)
        );
        fs::remove_file(unexpected).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let backup = root.path().join("inputs/linked-playable-v1.backup");
            fs::rename(&script_path, &backup).unwrap();
            symlink(&backup, &script_path).unwrap();
            assert_eq!(
                validate_native_acceptance_bundle(root.path(), &manifest),
                Err(NativeWindowProofError::Receipt)
            );
            fs::remove_file(&script_path).unwrap();
            fs::rename(backup, &script_path).unwrap();
        }
        let mut identical_screenshots = manifest.clone();
        identical_screenshots.window.screenshots[1].sha256 =
            identical_screenshots.window.screenshots[0].sha256.clone();
        assert_eq!(
            validate_native_acceptance_bundle(root.path(), &identical_screenshots),
            Err(NativeWindowProofError::ScreenshotStage)
        );
    }

    #[test]
    fn screenshot_and_observation_identity_is_enforced() {
        let (root, receipt, _manifest) = playable_acceptance_fixture();
        let stable_position = receipt
            .screenshots
            .iter()
            .position(|screenshot| screenshot.stage == NativeScreenshotStage::Stable)
            .unwrap();
        let stable_path = root
            .path()
            .join(&receipt.screenshots[stable_position].relative_path);
        let original_stable = fs::read(&stable_path).unwrap();
        let wrong_dimensions = image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]));
        let mut wrong_dimension_bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(wrong_dimensions)
            .write_to(&mut wrong_dimension_bytes, image::ImageFormat::Png)
            .unwrap();
        let wrong_dimension_bytes = wrong_dimension_bytes.into_inner();
        fs::write(&stable_path, &wrong_dimension_bytes).unwrap();
        let mut wrong_dimension_receipt = receipt.clone();
        wrong_dimension_receipt.screenshots[stable_position].byte_length =
            wrong_dimension_bytes.len() as u64;
        wrong_dimension_receipt.screenshots[stable_position].sha256 =
            format!("{:x}", Sha256::digest(&wrong_dimension_bytes));
        assert_eq!(
            validate_native_window_bundle(
                root.path(),
                &wrong_dimension_receipt,
                runtime_contract().inventory_limits,
            ),
            Err(NativeWindowProofError::ScreenshotIdentity)
        );
        fs::write(&stable_path, original_stable).unwrap();

        let mut oversized_claim = receipt.clone();
        oversized_claim.screenshots[stable_position].byte_length = runtime_contract()
            .inventory_limits
            .member_bytes
            .checked_add(1)
            .unwrap();
        assert_eq!(
            validate_native_window_bundle(
                root.path(),
                &oversized_claim,
                runtime_contract().inventory_limits,
            ),
            Err(NativeWindowProofError::ScreenshotIdentity)
        );

        fs::write(
            root.path().join(&receipt.screenshots[0].relative_path),
            b"tampered",
        )
        .unwrap();
        assert_eq!(
            validate_native_window_bundle(
                root.path(),
                &receipt,
                runtime_contract().inventory_limits,
            ),
            Err(NativeWindowProofError::ScreenshotIdentity)
        );

        let mut omitted_observation = receipt.clone();
        omitted_observation.observations.pop();
        assert!(validate_native_window_receipt(&omitted_observation).is_err());

        let mut unsafe_screenshot_path = receipt.clone();
        unsafe_screenshot_path.screenshots[0].relative_path = "../stable.png".to_string();
        assert_eq!(
            validate_native_window_receipt(&unsafe_screenshot_path),
            Err(NativeWindowProofError::ScreenshotIdentity)
        );
    }

    #[test]
    fn semantic_trace_labels_require_exact_ordered_authoritative_pairs() {
        let valid = [
            trace_record(
                0,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("player_input_observed:key=Weapon:intended=1:current=1:pulsed=1"),
            ),
            trace_record(
                1,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("player_input:key=Weapon:value=1"),
            ),
            trace_record(
                2,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("player_input_observed:key=Weapon:intended=0:current=0:pulsed=0"),
            ),
            trace_record(
                3,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("player_input:key=Weapon:value=0"),
            ),
            trace_record(
                4,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("battle_frames_reached:count=23:minimum=1"),
            ),
            trace_record(
                5,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("battle_frames_verified:count=300"),
            ),
        ];
        assert_eq!(
            native_window_trace_semantic_snapshot(&valid[..5]).unwrap(),
            NativeWindowSemanticSnapshot {
                trace_record_count: 5,
                accepted_player_inputs: 1,
                verified_battle_frames: 23,
            }
        );
        assert_eq!(
            native_window_trace_semantic_snapshot(&valid).unwrap(),
            NativeWindowSemanticSnapshot {
                trace_record_count: 6,
                accepted_player_inputs: 1,
                verified_battle_frames: 300,
            }
        );
        for forged in [
            "player_input:key=Unknown:value=1",
            "player_input:key=Weapon:value=01",
            "battle_frames_reached:count=0:minimum=1",
            "battle_frames_reached:count=1:minimum=0",
            "battle_frames_reached:count=01:minimum=1",
            "battle_frames_reached:count=1:minimum=01",
            "battle_frames_reached:value=1:minimum=1",
            "battle_frames_verified:count=0300",
            "battle_frames_verified:value=300",
        ] {
            let records = [trace_record(
                0,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some(forged),
            )];
            assert_eq!(
                native_window_trace_semantic_snapshot(&records),
                Err(NativeWindowProofError::Receipt)
            );
        }
        let held = [
            trace_record(
                0,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("player_input_observed:key=Weapon:intended=1:current=1:pulsed=0"),
            ),
            trace_record(
                1,
                crate::automation::trace::RecordKind::SemanticAssertion,
                Some("player_input:key=Weapon:value=1"),
            ),
        ];
        assert_eq!(
            native_window_trace_semantic_snapshot(&held).unwrap(),
            NativeWindowSemanticSnapshot {
                trace_record_count: 2,
                accepted_player_inputs: 0,
                verified_battle_frames: 0,
            }
        );
        for (observed, accepted) in [
            (
                "player_input_observed:key=Weapon:intended=1:current=1:pulsed=1",
                "player_input:key=Thrust:value=1",
            ),
            (
                "player_input_observed:key=Weapon:intended=0:current=0:pulsed=0",
                "player_input:key=Weapon:value=1",
            ),
        ] {
            let records = [
                trace_record(
                    0,
                    crate::automation::trace::RecordKind::SemanticAssertion,
                    Some(observed),
                ),
                trace_record(
                    1,
                    crate::automation::trace::RecordKind::SemanticAssertion,
                    Some(accepted),
                ),
            ];
            assert_eq!(
                native_window_trace_semantic_snapshot(&records),
                Err(NativeWindowProofError::Receipt)
            );
        }
        let wrong_kind = [trace_record(
            0,
            crate::automation::trace::RecordKind::Presentation,
            Some("battle_frames_verified:count=300"),
        )];
        assert_eq!(
            native_window_trace_semantic_snapshot(&wrong_kind),
            Err(NativeWindowProofError::Receipt)
        );
    }

    #[test]
    fn playable_capture_rejects_an_earlier_semantically_eligible_presentation() {
        let mut proof = NativeWindowProof::new(process(), bounds(), policy());
        advance(&mut proof, 120);
        proof
            .record_screenshot(screenshot(NativeScreenshotStage::Stable, 120))
            .unwrap();
        for presentation in 121..300 {
            proof.observe_visible(observation(presentation)).unwrap();
        }
        proof
            .observe_visible(semantic_observation(300, 5, 1, 300))
            .unwrap();
        proof
            .observe_visible(semantic_observation(301, 5, 1, 300))
            .unwrap();
        let mut late = screenshot(NativeScreenshotStage::Playable, 301);
        late.binding = observation(301).binding;
        late.committed_presentation = 301;
        assert_eq!(
            proof.record_screenshot(late),
            Err(NativeWindowProofError::ScreenshotStage)
        );
    }

    #[test]
    fn rejects_os_bounds_that_do_not_contain_the_client() {
        let mut proof = NativeWindowProof::new(process(), bounds(), policy());
        let mut transitional = observation(0);
        transitional.binding.os_bounds = NativeWindowBounds {
            x: 321,
            y: 31,
            width: 1278,
            height: 990,
        };
        assert_eq!(
            proof.observe_visible(transitional),
            Err(NativeWindowProofError::OsBoundsDoNotContainClient {
                client: bounds(),
                os: NativeWindowBounds {
                    x: 321,
                    y: 31,
                    width: 1278,
                    height: 990,
                },
            })
        );
    }

    #[test]
    fn rejects_window_identity_or_bounds_changes() {
        let mut proof = NativeWindowProof::new(process(), bounds(), policy());
        proof.observe_visible(observation(0)).unwrap();
        let mut changed = observation(1);
        let expected_window_id = changed.binding.window_id;
        let expected_os_bounds = changed.binding.os_bounds;
        changed.binding.window_id += 1;
        let actual_window_id = changed.binding.window_id;
        assert_eq!(
            proof.observe_visible(changed),
            Err(NativeWindowProofError::BindingChanged {
                expected_window_id,
                actual_window_id,
                expected_os_bounds,
                actual_os_bounds: expected_os_bounds,
            })
        );
    }

    #[test]
    fn a_cleared_child_environment_and_a_sealed_sdl_one_are_the_only_accepted_ones() {
        let env = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        assert!(acceptance_environment_is_valid(&env(&[])));
        assert!(acceptance_environment_is_valid(&env(&[(
            "SDL_AUDIODRIVER",
            "dummy"
        )])));
        assert!(!acceptance_environment_is_valid(&env(&[(
            "SDL_AUDIODRIVER",
            "pulseaudio"
        )])));
        assert!(!acceptance_environment_is_valid(&env(&[("UQM_RD2D", "1")])));
        assert!(!acceptance_environment_is_valid(&env(&[
            ("SDL_AUDIODRIVER", "dummy"),
            ("SDL_VIDEODRIVER", "dummy"),
        ])));
    }

    #[test]
    fn a_stale_frame_for_an_already_recorded_presentation_is_not_accepted_twice() {
        let mut proof = NativeWindowProof::new(process(), bounds(), policy());
        proof.observe_visible(observation(10)).unwrap();
        for stale in [10, 9, 0] {
            assert_eq!(
                proof.observe_visible(observation(stale)),
                Err(NativeWindowProofError::PresentationOrder),
                "presentation {stale} repeated or went backwards"
            );
        }
        proof.observe_visible(observation(11)).unwrap();
    }

    #[test]
    fn acknowledgement_requires_exact_nonce_and_presentation() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("native-window-ack.json");
        let output_directory = BoundOutputDirectory::open(root.path()).unwrap();
        let wake = output_directory.change_wake().unwrap();
        let nonce = "a".repeat(64);
        let wrong_nonce = "b".repeat(64);
        assert_eq!(
            wait_for_native_window_ack(
                &output_directory,
                &wake,
                &nonce,
                41,
                std::time::Duration::MAX,
                4096,
            )
            .unwrap_err(),
            "native-window acknowledgement deadline overflowed"
        );

        acknowledge_native_window_state(&path, &wrong_nonce, 41).unwrap();
        assert!(wait_for_native_window_ack(
            &output_directory,
            &wake,
            &nonce,
            41,
            std::time::Duration::from_millis(5),
            4096,
        )
        .is_err());

        acknowledge_native_window_state(&path, &nonce, 40).unwrap();
        assert!(wait_for_native_window_ack(
            &output_directory,
            &wake,
            &nonce,
            41,
            std::time::Duration::from_millis(5),
            4096,
        )
        .is_err());

        fs::write(&path, b"not-json\n").unwrap();
        let writer_path = path.clone();
        let writer_nonce = nonce.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            acknowledge_native_window_state(&writer_path, &writer_nonce, 41).unwrap();
        });
        wait_for_native_window_ack(
            &output_directory,
            &wake,
            &nonce,
            41,
            std::time::Duration::from_secs(60),
            4096,
        )
        .unwrap();
        writer.join().unwrap();
        assert!(!root.path().join(".native-window-ack.json.tmp").exists());
    }

    /// Answers every wait at once, or fails it, and records the timeouts.
    struct ScriptedAckWake {
        calls: std::sync::Mutex<Vec<std::time::Duration>>,
        failure: Option<&'static str>,
    }

    impl ScriptedAckWake {
        fn new(failure: Option<&'static str>) -> Self {
            Self {
                calls: std::sync::Mutex::new(Vec::new()),
                failure,
            }
        }
    }

    impl super::super::child_session::ChangeWait for ScriptedAckWake {
        fn wait(&self, timeout: std::time::Duration) -> std::io::Result<()> {
            self.calls.lock().unwrap().push(timeout);
            match self.failure {
                Some(message) => Err(std::io::Error::other(message)),
                None => Ok(()),
            }
        }
    }

    /// Reads a scripted instant per call and fails once the script runs out,
    /// so a loop that reads the clock more often than expected is caught.
    struct ScriptedClock {
        base: std::time::Instant,
        offsets: Vec<std::time::Duration>,
        reads: std::cell::Cell<usize>,
    }

    impl ScriptedClock {
        fn new(offsets: Vec<std::time::Duration>) -> Self {
            Self {
                base: std::time::Instant::now(),
                offsets,
                reads: std::cell::Cell::new(0),
            }
        }

        fn now(&self) -> std::time::Instant {
            let read = self.reads.get();
            self.reads.set(read + 1);
            self.base + self.offsets[read]
        }
    }

    #[test]
    fn immediate_wake_rejects_a_wrong_nonce_and_still_times_out() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("native-window-ack.json");
        let output_directory = BoundOutputDirectory::open(root.path()).unwrap();
        let wake = ScriptedAckWake::new(None);
        acknowledge_native_window_state(&path, &"b".repeat(64), 41).unwrap();
        let micros = std::time::Duration::from_micros;
        // The first read starts the deadline; every later read is one loop
        // iteration. The last reads fall inside the final poll interval and
        // exactly on the deadline.
        let clock = ScriptedClock::new(vec![
            micros(0),
            micros(0),
            micros(150),
            micros(500),
            micros(900),
            micros(1000),
        ]);

        let error = wait_for_native_window_ack_with_clock(
            &output_directory,
            &wake,
            &|| clock.now(),
            &"a".repeat(64),
            41,
            micros(1000),
            4096,
        )
        .unwrap_err();

        assert_eq!(
            error,
            "native-window state presentation 41 was not acknowledged"
        );
        assert_eq!(clock.reads.get(), 6);
        let deadline = clock.base + micros(1000);
        let timeouts = wake.calls.lock().unwrap().clone();
        assert_eq!(
            timeouts,
            vec![micros(200), micros(200), micros(200), micros(100)]
        );
        for (offset, timeout) in [0, 150, 500, 900].into_iter().zip(&timeouts) {
            let now = clock.base + micros(offset);
            assert_eq!(
                *timeout,
                ACK_POLL_INTERVAL.min(deadline.saturating_duration_since(now))
            );
            assert!(now + *timeout <= deadline);
        }
    }

    #[test]
    fn acknowledgement_wait_reports_a_wake_failure() {
        let root = tempfile::tempdir().unwrap();
        let output_directory = BoundOutputDirectory::open(root.path()).unwrap();
        let wake = ScriptedAckWake::new(Some("queue broke"));

        let error = wait_for_native_window_ack(
            &output_directory,
            &wake,
            &"a".repeat(64),
            41,
            std::time::Duration::from_secs(60),
            4096,
        )
        .unwrap_err();

        assert_eq!(error, "wait for native-window acknowledgement: queue broke");
        assert_eq!(wake.calls.lock().unwrap().len(), 1);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    mod change_wake {
        use super::*;
        use std::time::{Duration, Instant};

        fn publish(bound: &BoundOutputDirectory) {
            bound
                .publish(std::ffi::OsStr::new("state.json"), b"{}", "state")
                .unwrap();
        }

        #[test]
        fn publish_wakes_a_long_wait() {
            let root = tempfile::tempdir().unwrap();
            let bound = std::sync::Arc::new(BoundOutputDirectory::open(root.path()).unwrap());
            let wake = bound.change_wake().unwrap();
            let publisher = {
                let bound = std::sync::Arc::clone(&bound);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(50));
                    publish(&bound);
                })
            };
            let started = Instant::now();
            wake.wait(Duration::from_secs(10)).unwrap();
            assert!(started.elapsed() < Duration::from_secs(5));
            publisher.join().unwrap();
        }

        #[test]
        fn wait_times_out_without_a_change() {
            let root = tempfile::tempdir().unwrap();
            let bound = BoundOutputDirectory::open(root.path()).unwrap();
            let wake = bound.change_wake().unwrap();
            let started = Instant::now();
            wake.wait(Duration::from_millis(20)).unwrap();
            assert!(started.elapsed() >= Duration::from_millis(20));
        }

        #[test]
        fn timer_ticks_do_not_request_state_reads_but_publications_do() {
            let root = tempfile::tempdir().unwrap();
            let bound = BoundOutputDirectory::open(root.path()).unwrap();
            let wake = bound.change_wake().unwrap();
            assert!(wake.take_changed());
            assert!(!wake.take_changed());
            wake.wait(Duration::from_millis(20)).unwrap();
            assert!(!wake.take_changed());
            publish(&bound);
            wake.wait(Duration::from_secs(10)).unwrap();
            assert!(wake.take_changed());
            assert!(!wake.take_changed());
        }

        #[test]
        fn zero_timeout_returns_immediately() {
            let root = tempfile::tempdir().unwrap();
            let bound = BoundOutputDirectory::open(root.path()).unwrap();
            let wake = bound.change_wake().unwrap();
            let started = Instant::now();
            wake.wait(Duration::ZERO).unwrap();
            assert!(started.elapsed() < Duration::from_millis(10));
        }

        #[cfg(target_os = "macos")]
        #[test]
        fn a_timer_left_armed_by_a_directory_wake_does_not_cut_the_next_wait_short() {
            let root = tempfile::tempdir().unwrap();
            let bound = BoundOutputDirectory::open(root.path()).unwrap();
            let wake = bound.change_wake().unwrap();
            // The directory wins and the 5 ms timer is left armed.
            publish(&bound);
            wake.wait(Duration::from_millis(5)).unwrap();
            // Let that timer fire while nobody is waiting.
            std::thread::sleep(Duration::from_millis(50));
            let started = Instant::now();
            wake.wait(Duration::from_millis(30)).unwrap();
            assert!(started.elapsed() >= Duration::from_millis(30));
        }

        #[test]
        fn change_before_the_wait_is_not_lost() {
            let root = tempfile::tempdir().unwrap();
            let bound = BoundOutputDirectory::open(root.path()).unwrap();
            let wake = bound.change_wake().unwrap();
            publish(&bound);
            let started = Instant::now();
            wake.wait(Duration::from_secs(10)).unwrap();
            assert!(started.elapsed() < Duration::from_secs(5));
        }

        #[test]
        fn watch_follows_the_bound_directory_after_the_path_is_replaced() {
            let root = tempfile::tempdir().unwrap();
            let visible = root.path().join("output");
            let retained = root.path().join("output-retained");
            fs::create_dir(&visible).unwrap();
            let bound = BoundOutputDirectory::open(&visible).unwrap();
            let wake = bound.change_wake().unwrap();
            fs::rename(&visible, &retained).unwrap();
            fs::create_dir(&visible).unwrap();

            publish(&bound);

            assert!(retained.join("state.json").exists());
            let started = Instant::now();
            wake.wait(Duration::from_secs(10)).unwrap();
            assert!(started.elapsed() < Duration::from_secs(5));
        }
    }

    #[cfg(unix)]
    #[test]
    fn bound_output_publication_ignores_a_replacement_root_path() {
        let root = tempfile::tempdir().unwrap();
        let visible = root.path().join("output");
        let retained = root.path().join("output-retained");
        fs::create_dir(&visible).unwrap();
        let bound = BoundOutputDirectory::open(&visible).unwrap();
        fs::rename(&visible, &retained).unwrap();
        fs::create_dir(&visible).unwrap();

        bound
            .publish(std::ffi::OsStr::new("state.json"), b"bound", "state")
            .unwrap();

        assert_eq!(fs::read(retained.join("state.json")).unwrap(), b"bound\n");
        assert!(!visible.join("state.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn bound_acknowledgement_publisher_ignores_a_replacement_root_path() {
        let root = tempfile::tempdir().unwrap();
        let visible = root.path().join("output");
        let retained = root.path().join("output-retained");
        fs::create_dir(&visible).unwrap();
        let publisher =
            NativeWindowAckPublisher::bind(&visible.join("native-window-ack.json")).unwrap();
        fs::rename(&visible, &retained).unwrap();
        fs::create_dir(&visible).unwrap();
        let nonce = "a".repeat(64);

        publisher.acknowledge(&nonce, 41).unwrap();

        let acknowledgement: NativeWindowAck =
            serde_json::from_slice(&fs::read(retained.join("native-window-ack.json")).unwrap())
                .unwrap();
        assert_eq!(acknowledgement.nonce, nonce);
        assert_eq!(acknowledgement.committed_presentation, 41);
        assert!(!visible.join("native-window-ack.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn bound_state_reader_ignores_a_replacement_root_path() {
        let root = tempfile::tempdir().unwrap();
        let visible = root.path().join("output");
        let retained = root.path().join("output-retained");
        fs::create_dir(&visible).unwrap();
        let reader =
            NativeWindowStateReader::bind(&visible.join("native-window-state.json"), 4096).unwrap();
        fs::rename(&visible, &retained).unwrap();
        fs::create_dir(&visible).unwrap();
        let nonce = "a".repeat(64);
        let bounds = NativeWindowBounds {
            x: 0,
            y: 0,
            width: 1280,
            height: 960,
        };
        let retained_state = NativeWindowChildState {
            trace_prefix: None,
            schema: NATIVE_WINDOW_STATE_SCHEMA.to_string(),
            nonce: nonce.clone(),
            pid: std::process::id(),
            sdl_window_id: Some(17),
            window_token: None,
            os_window: None,
            committed_presentation: 41,
            shown: true,
            requested_client_bounds: bounds,
            client_bounds: bounds,
            semantic: NativeWindowSemanticSnapshot {
                trace_record_count: 90,
                accepted_player_inputs: 12,
                verified_battle_frames: 30,
            },
        };
        fs::write(
            retained.join("native-window-state.json"),
            serde_json::to_vec(&retained_state).unwrap(),
        )
        .unwrap();
        fs::write(
            visible.join("native-window-state.json"),
            b"attacker-controlled",
        )
        .unwrap();

        let observed = reader
            .read_if_present(&nonce, std::process::id(), bounds)
            .unwrap()
            .unwrap();
        assert_eq!(observed, retained_state);
    }

    #[cfg(unix)]
    #[test]
    fn detached_reads_reject_symlinked_intermediate_components() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        fs::write(external.path().join("capture.png"), b"png").unwrap();
        symlink(external.path(), root.path().join("screenshots")).unwrap();

        assert!(read_relative_regular_nofollow_bounded(
            root.path(),
            Path::new("screenshots/capture.png"),
            1024,
        )
        .is_err());
        assert_eq!(
            native_acceptance_inventory(root.path(), runtime_contract().inventory_limits),
            Err(NativeWindowProofError::Receipt)
        );
    }

    #[test]
    fn native_inventory_enforces_each_authority_budget() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("alpha"), b"ab").unwrap();
        fs::write(root.path().join("beta"), b"cd").unwrap();
        let limits = runtime_contract().inventory_limits;
        assert_eq!(
            native_acceptance_inventory(root.path(), limits)
                .unwrap()
                .len(),
            2
        );

        assert!(native_acceptance_inventory(
            root.path(),
            NativeInventoryLimits {
                member_count: 1,
                ..limits
            },
        )
        .is_err());
        assert!(native_acceptance_inventory(
            root.path(),
            NativeInventoryLimits {
                member_bytes: 1,
                ..limits
            },
        )
        .is_err());
        assert!(native_acceptance_inventory(
            root.path(),
            NativeInventoryLimits {
                aggregate_bytes: 3,
                ..limits
            },
        )
        .is_err());
        assert!(native_acceptance_inventory(
            root.path(),
            NativeInventoryLimits {
                path_bytes: 4,
                ..limits
            },
        )
        .is_err());
        assert!(native_acceptance_inventory(
            root.path(),
            NativeInventoryLimits {
                aggregate_path_bytes: 8,
                ..limits
            },
        )
        .is_err());
    }

    #[test]
    fn retained_file_digest_rejects_deterministic_growth_and_truncation() {
        let mut grew = std::io::Cursor::new(b"abcd");
        assert_eq!(
            digest_exact_bounded(&mut grew, 3, 3),
            Err(NativeWindowProofError::Receipt)
        );
        let mut truncated = std::io::Cursor::new(b"abc");
        assert_eq!(
            digest_exact_bounded(&mut truncated, 4, 4),
            Err(NativeWindowProofError::Receipt)
        );
        let mut over_limit = std::io::Cursor::new(b"abc");
        assert_eq!(
            digest_exact_bounded(&mut over_limit, 3, 2),
            Err(NativeWindowProofError::Receipt)
        );
        let mut exact = std::io::Cursor::new(b"abc");
        assert_eq!(
            digest_exact_bounded(&mut exact, 3, 3).unwrap(),
            format!("{:x}", Sha256::digest(b"abc"))
        );
    }

    #[test]
    fn native_inventory_counts_directories_and_the_excluded_manifest() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("native-acceptance.json"), b"manifest").unwrap();
        let limits = NativeInventoryLimits {
            member_count: 1,
            ..runtime_contract().inventory_limits
        };
        assert!(native_acceptance_inventory(root.path(), limits)
            .unwrap()
            .is_empty());

        let directory = root.path().join("payload");
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("value"), b"value").unwrap();
        assert!(native_acceptance_inventory(root.path(), limits).is_err());
    }

    #[test]
    fn screenshot_decoder_enforces_encoded_and_decoded_byte_budgets() {
        use image::ImageEncoder as _;

        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[0; 40_000], 100, 100, image::ColorType::Rgba8.into())
            .unwrap();
        assert!(decode_png_bounded(&png, 100_000).is_ok());
        assert_eq!(
            decode_png_bounded(&png, png.len() as u64 - 1),
            Err(NativeWindowObserverError::OutputLimit {
                stream: "screenshot".to_string(),
                limit_bytes: png.len() as u64 - 1,
            })
        );
        assert!(png.len() < 1_024);
        assert_eq!(
            decode_png_bounded(&png, 1_024),
            Err(NativeWindowObserverError::OutputLimit {
                stream: "screenshot-decoded".to_string(),
                limit_bytes: 1_024,
            })
        );
    }

    #[test]
    fn setup_failure_envelope_rejects_invalid_contract_and_inventory() {
        let root = tempfile::tempdir().unwrap();
        let mut manifest = NativeAcceptanceSetupFailureManifest {
            schema: NATIVE_ACCEPTANCE_SETUP_FAILURE_SCHEMA.to_string(),
            command: vec!["uqm-native-acceptance".to_string()],
            expected_executable_byte_length: 1,
            expected_executable_sha256: "a".repeat(64),
            runtime_contract: runtime_contract(),
            acceptance_policy: policy(),
            retained_files: Vec::new(),
            failure_contract: NativeAcceptanceSetupFailureContract::Preparation,
            error: "invalid content package version".to_string(),
            passed: false,
        };
        assert!(validate_native_acceptance_setup_failure_bundle(root.path(), &manifest).is_ok());

        manifest.passed = true;
        assert_eq!(
            validate_native_acceptance_setup_failure_bundle(root.path(), &manifest),
            Err(NativeWindowProofError::Receipt)
        );
        manifest.passed = false;
        manifest.retained_files.push(NativeRetainedInput {
            relative_path: "forged".to_string(),
            byte_length: 1,
            sha256: "b".repeat(64),
        });
        assert_eq!(
            validate_native_acceptance_setup_failure_bundle(root.path(), &manifest),
            Err(NativeWindowProofError::Receipt)
        );
    }

    #[cfg(unix)]
    #[test]
    fn native_inventory_handles_deep_trees_without_recursive_walking() {
        let root = tempfile::tempdir().unwrap();
        let mut directory = root.path().to_path_buf();
        for _ in 0..300 {
            directory.push("d");
            fs::create_dir(&directory).unwrap();
        }
        fs::write(directory.join("value"), b"value").unwrap();

        let inventory =
            native_acceptance_inventory(root.path(), runtime_contract().inventory_limits).unwrap();
        assert_eq!(inventory.len(), 1);
        assert!(inventory[0].relative_path.ends_with("/value"));
    }

    #[cfg(unix)]
    #[test]
    fn runtime_state_read_rejects_a_symlink() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let bounds = NativeWindowBounds {
            x: 1,
            y: 2,
            width: 1280,
            height: 960,
        };
        let target = root.path().join("target.json");
        fs::write(
            &target,
            serde_json::to_vec(&NativeWindowChildState {
                trace_prefix: None,
                schema: NATIVE_WINDOW_STATE_SCHEMA.to_string(),
                nonce: "a".repeat(64),
                pid: 42,
                sdl_window_id: Some(7),
                window_token: None,
                os_window: None,
                committed_presentation: 1,
                shown: true,
                requested_client_bounds: bounds,
                client_bounds: bounds,
                semantic: NativeWindowSemanticSnapshot {
                    trace_record_count: 0,
                    accepted_player_inputs: 0,
                    verified_battle_frames: 0,
                },
            })
            .unwrap(),
        )
        .unwrap();
        let alias = root.path().join("state.json");
        symlink(target, &alias).unwrap();
        assert!(read_native_window_state(&alias, &"a".repeat(64), 42, bounds).is_err());
    }
}

#[cfg(test)]
mod addon_provenance_tests {
    use super::retained::validate_retained_addons;
    use std::fs;

    #[test]
    fn addon_proof_requires_exact_pinned_inventory_and_retained_bytes() {
        let root = tempfile::tempdir().unwrap();
        let mut command = vec!["fixed".into(); 6];
        validate_retained_addons(root.path(), &command, &[], 64 * 1024 * 1024).unwrap();
        let pins = crate::automation::native_addons::members(&["3dovideo".into()]).unwrap();
        assert!(validate_retained_addons(root.path(), &command, &pins, 64 * 1024 * 1024).is_err());
        command.push("--addon=3dovideo".into());
        assert!(validate_retained_addons(root.path(), &command, &[], 64 * 1024 * 1024).is_err());
        assert!(validate_retained_addons(root.path(), &command, &pins, 64 * 1024 * 1024).is_err());
        let first = root.path().join(&pins[0].relative_path);
        fs::create_dir_all(first.parent().unwrap()).unwrap();
        fs::write(first, vec![0; pins[0].byte_length as usize]).unwrap();
        assert!(validate_retained_addons(root.path(), &command, &pins, 64 * 1024 * 1024).is_err());
    }
}
