//! One native acceptance run, from retained inputs to the final manifest.

use super::*;
use crate::automation::native_artifacts::SharedInputs;
use crate::automation::native_checkpoint::NativeCheckpointPlan;
use crate::automation::{native_budget, native_isolation};

/// How far the run got with starting the game.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChildStart {
    NotAttempted,
    Attempted,
    Spawned,
}

struct RetainedSources {
    shared: Option<SharedInputs>,
    directories: RunDirectories,
    executable: PathBuf,
    script: PathBuf,
    content: PathBuf,
    executable_input: NativeRetainedInput,
    script_input: NativeRetainedInput,
    content_input: NativeRetainedInput,
    script_bytes: Vec<u8>,
}

struct PreparedRun {
    sources: RetainedSources,
    checkpoint_plan: NativeCheckpointPlan,
    materialized_content: MaterializedContent,
    addons: Vec<String>,
    nonce: String,
    proof_config: PathBuf,
}

pub(super) fn run(inputs: RunInputs<'_>) -> Result<(), String> {
    directories::admit_root(inputs.root)?;
    let fresh_root = create_fresh_root(inputs.root)?;
    let root = fresh_root.path();
    let _budget = native_budget::begin(root, inputs.runtime_contract.inventory_limits)?;
    let mut child = ChildStart::NotAttempted;
    let Err(error) = run_in_root(&inputs, root, &mut child) else {
        return Ok(());
    };
    if child != ChildStart::Spawned {
        publish_setup_failure(
            root,
            inputs.expected_executable_length,
            inputs.expected_executable_sha256,
            inputs.runtime_contract,
            inputs.acceptance_policy,
            child == ChildStart::Attempted,
            &error,
        )
        .map_err(|publication| {
            format!("{error}; setup failure publication failed: {publication}")
        })?;
    }
    Err(error)
}

fn run_in_root(inputs: &RunInputs<'_>, root: &Path, child: &mut ChildStart) -> Result<(), String> {
    let PreparedRun {
        sources,
        checkpoint_plan,
        materialized_content,
        addons,
        nonce,
        proof_config,
    } = prepare_run(inputs, root)?;
    let runtime_contract = inputs.runtime_contract;
    let automation = &sources.directories.automation;
    let ack_publisher = NativeWindowAckPublisher::bind(&automation.join("native-window-ack.json"))?;
    let state_reader = NativeWindowStateReader::bind(
        &automation.join("native-window-state.json"),
        runtime_contract.observer_response_budget_bytes,
    )?;
    let state_wake = state_reader.change_wake()?;
    let mut observer = BoundedNativeObserver::spawn(&nonce, runtime_contract)?;
    let command_arguments = native_addons::game_arguments(
        [
            &sources.executable,
            &sources.directories.config_root,
            &sources.directories.content_root,
            &sources.script,
            automation,
            &proof_config,
        ],
        &addons,
    );
    let command = confined_command(inputs, root, &sources, &command_arguments)?;
    *child = ChildStart::Attempted;
    let session = ChildSession::spawn_leaf(
        command,
        child_session_config(
            root,
            runtime_contract,
            sources.executable_input.sha256.clone(),
        ),
    )
    .map_err(|error| format!("spawn exact linked executable: {error}"))?;
    *child = ChildStart::Spawned;
    let identity = session.identity().clone();
    let mut observation = begin_observation(
        inputs,
        root,
        &sources,
        &identity,
        nonce,
        checkpoint_plan,
        (state_reader, ack_publisher),
    );
    let session_result = session.finish_observing_with_wake(
        |identity| {
            if state_wake.take_changed() || observation.first_visible_presentation.is_none() {
                observation.observe(identity, &mut observer)?;
            }
            Ok(())
        },
        &state_wake,
    );
    let final_observation =
        observe_final_if_clean_exit(&mut observation, &session_result, &identity);
    let observer_result = final_observation.and(finish_observer(observer));
    finalize_run(FinalizeRun {
        root,
        automation,
        config_root: &sources.directories.config_root,
        command: &command_arguments,
        executable: &sources.executable_input,
        script: &sources.script_input,
        content_package: &sources.content_input,
        runtime_contract,
        acceptance_policy: inputs.acceptance_policy,
        observation,
        materialized_content,
        session_result,
        observer_result,
    })
}

fn prepare_run(inputs: &RunInputs<'_>, root: &Path) -> Result<PreparedRun, String> {
    let limit = inputs.linked_build_member_limit;
    let runtime_contract = inputs.runtime_contract;
    let sources = retain_sources(inputs, root)?;
    let checkpoint_plan = prepare_script(inputs, &sources)?;
    validate_expected_executable(
        &sources.executable_input,
        inputs.expected_executable_length,
        inputs.expected_executable_sha256,
    )?;
    let materialized_content = materialize_content_package(
        &sources.content,
        &sources.directories.content_root,
        runtime_contract.content_expansion_budget_bytes,
        Some(&sources.content_input),
    )?;
    let addons = native_addons::prepare(root, sources.shared.as_ref(), limit)?;
    let nonce = fresh_nonce()?;
    validate_requested_bounds(runtime_contract.expected_client_bounds)?;
    let proof_config = root.join("native-window-proof.json");
    write_json_atomic(
        &proof_config,
        &NativeWindowConfigFile {
            schema: NATIVE_WINDOW_CONFIG_SCHEMA.to_string(),
            nonce: nonce.clone(),
            client_bounds: runtime_contract.expected_client_bounds,
            runtime_contract,
            acceptance_policy: inputs.acceptance_policy,
        },
    )?;
    Ok(PreparedRun {
        sources,
        checkpoint_plan,
        materialized_content,
        addons,
        nonce,
        proof_config,
    })
}

/// Copies the executable, script and content into the evidence root and checks
/// the executable against its linked-build proof.
fn retain_sources(inputs: &RunInputs<'_>, root: &Path) -> Result<RetainedSources, String> {
    let limit = inputs.linked_build_member_limit;
    let resolved = resolve_native_sources(
        root,
        inputs.executable,
        inputs.content,
        inputs.script,
        limit,
    )?;
    let directories = create_run_directories(root)?;
    let executable = directories.inputs.join("uqm");
    let script = directories.inputs.join(resolved.retained_script_name);
    let content_version = content_version_from_filename(&resolved.content_filename)?;
    let content = directories
        .content_packages
        .join(&resolved.content_filename);
    let shared = resolved.shared;
    retain_runtime_inputs(
        root,
        shared.as_ref(),
        (&resolved.executable, &executable),
        (&resolved.script, &script),
        (&resolved.content_package, &content),
        limit,
    )?;
    write_bytes_atomic_noclobber(
        &directories.content_root.join("version"),
        format!("{content_version}\n").as_bytes(),
    )?;
    let executable_input = retained_input(root, &executable)?;
    let script_input = retained_input(root, &script)?;
    let content_input = retained_input(root, &content)?;
    let script_bytes = read_regular_file_nofollow_bounded(&script, limit)?;
    if let Some(shared) = &shared {
        validate_shared_linked_build(root, shared, &executable_input, limit)?;
    } else {
        retain_linked_build_proof(
            inputs.linked_build_proof,
            &directories.linked_build,
            &executable_input,
            limit,
        )?;
    }
    Ok(RetainedSources {
        shared,
        directories,
        executable,
        script,
        content,
        executable_input,
        script_input,
        content_input,
        script_bytes,
    })
}

/// Validates the retained script, installs the save and team it starts from,
/// and derives its checkpoints.
fn prepare_script(
    inputs: &RunInputs<'_>,
    sources: &RetainedSources,
) -> Result<NativeCheckpointPlan, String> {
    let limit = inputs.linked_build_member_limit;
    let source_directory = inputs.script.parent();
    let directories = &sources.directories;
    let document = parse_script(&sources.script_bytes, &sources.script)
        .map_err(|error| format!("parse script: {error}"))?;
    let script = validate_script(document, &sources.script)
        .map_err(|error| format!("validate script: {error}"))?;
    install_script_start_save(
        &script,
        source_directory,
        &directories.inputs,
        &directories.config_root,
        limit,
    )?;
    install_script_start_team(&script, source_directory, &directories.config_root, limit)?;
    NativeCheckpointPlan::derive(&sources.script_bytes, &script)
}

fn confined_command(
    inputs: &RunInputs<'_>,
    root: &Path,
    sources: &RetainedSources,
    arguments: &[String],
) -> Result<Command, String> {
    let mut command = Command::new(&sources.executable);
    command.args(&arguments[1..]).env_clear();
    let shared_root = shared_runtime_root(
        sources.shared.as_ref(),
        root,
        inputs.linked_build_member_limit,
    )?;
    native_isolation::confine_candidate(
        &mut command,
        &sources.directories.config_root,
        &sources.directories.automation,
        shared_root.as_deref(),
    )?;
    native_budget::reserve(
        &root.join("stdout.log"),
        inputs.runtime_contract.child_stdout_budget_bytes,
    )?;
    native_budget::reserve(
        &root.join("stderr.log"),
        inputs.runtime_contract.child_stderr_budget_bytes,
    )?;
    Ok(command)
}

fn begin_observation(
    inputs: &RunInputs<'_>,
    root: &Path,
    sources: &RetainedSources,
    identity: &ProcessIdentity,
    nonce: String,
    checkpoint_plan: NativeCheckpointPlan,
    (state_reader, ack_publisher): (NativeWindowStateReader, NativeWindowAckPublisher),
) -> NativeObservationSession {
    let requested_bounds = inputs.runtime_contract.expected_client_bounds;
    let acceptance_policy = inputs.acceptance_policy;
    NativeObservationSession {
        backing_verification: verify_spawned_executable(
            identity,
            &sources.executable,
            &sources.executable_input,
        ),
        state_reader,
        ack_publisher,
        screenshots: sources.directories.screenshots.clone(),
        evidence_root: root.to_path_buf(),
        requested_bounds,
        acceptance_policy,
        proof: NativeWindowProof::new(
            native_identity(identity, &nonce),
            requested_bounds,
            acceptance_policy,
        )
        .for_script(checkpoint_plan),
        nonce,
        last_presentation: 0,
        provisional_window_id: None,
        first_visible_presentation: None,
        recorded_input_events: 0,
        recorded_battle_frames: 0,
        playable_captured: false,
        checkpoint_count: 0,
        trace_limit: inputs.runtime_contract.inventory_limits.member_bytes,
        trace_path: sources.directories.automation.join("trace.jsonl"),
        trace_cursor: Default::default(),
        publications: Vec::new(),
    }
}
