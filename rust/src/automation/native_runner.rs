mod bounded_observer;
mod checkpoints;
mod content;
mod crash_report;
mod directories;
mod dispatch;
mod files;
mod linked_build;
mod observe;
mod outcome;
mod session;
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
use bounded_observer::{
    finish_observer, read_bounded_regular, write_observer_helper_response, BoundedNativeObserver,
    CapturedNativeWindow, NativeObserverHelperResult,
};
#[cfg(test)]
use bounded_observer::{NativeObserverHelperResponse, NATIVE_OBSERVER_HELPER_SCHEMA};
#[cfg(test)]
use checkpoints::verified_checkpoints;
use checkpoints::{verify_checkpoint_prefix, CheckpointPolicy};
#[cfg(any(target_os = "linux", test))]
use checkpoints::{verify_checkpoints_from, VerifiedCheckpoint};
#[cfg(test)]
use content::MAX_CONTENT_ARCHIVE_ENTRY_NAME_BYTES;
use content::{
    content_version_from_filename, find_content_package, materialize_content_package,
    MaterializedContent,
};
use crash_report::retain_crash_report;
#[cfg(test)]
use crash_report::{apple_timestamp_micros, crash_report_matches};
use directories::{create_run_directories, RunDirectories};
#[cfg(test)]
use files::copy_bounded_reader;
pub(super) use files::write_bytes_atomic_noclobber;
use files::{
    component_cstring, copy_executable_bounded, copy_regular_bounded, create_file_at, duplicate_fd,
    open_directory_at, open_directory_path_nofollow, open_relative_parent,
    read_regular_file_nofollow_bounded, regular_file_identity, retained_input, sha256_hex,
    sync_regular_file, write_json_atomic,
};
#[cfg(any(target_os = "linux", test))]
use files::{opened_parent, relative_regular_file_identity};
#[cfg(test)]
use linked_build::validate_linked_build_cargo_messages;
use linked_build::{retain_linked_build_proof, validate_shared_linked_build};
#[cfg(test)]
use outcome::{
    child_exit_failure, retain_and_remove_config, retain_automation, runtime_failure,
    setup_failure_contract, ChildTerminalOutcome,
};
use outcome::{finalize_run, publish_setup_failure, FinalizeRun};
use session::{
    bind_provisional_window, observe_final_if_clean_exit, HeldPresentation,
    NativeObservationSession,
};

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

const MAX_NATIVE_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Dispatch the native observer and acceptance commands using this caller's
/// executable as the bounded observer helper. Callers must route helper argv
/// back through this entrypoint; no subject-built observer is substituted.
pub fn entry_with_arguments(arguments: &[String]) -> Result<(), String> {
    dispatch::entry_with_arguments(arguments)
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

#[cfg(test)]
mod tests;

#[cfg(all(test, target_os = "macos"))]
mod crash_identity_regressions;

#[cfg(test)]
mod addon_tests;
