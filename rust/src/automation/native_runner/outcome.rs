use super::*;

#[derive(Clone, Copy)]
pub(super) struct ChildTerminalOutcome {
    pub(super) exit_code: Option<i32>,
    pub(super) signal: Option<i32>,
    pub(super) term_sent: bool,
    pub(super) kill_sent: bool,
}

pub(super) fn runtime_failure(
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

pub(super) fn clean_child_outcome(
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

pub(super) struct AcceptanceManifestInputs<'a> {
    pub(super) command: &'a [String],
    pub(super) executable: &'a NativeRetainedInput,
    pub(super) script: &'a NativeRetainedInput,
    pub(super) content_package: &'a NativeRetainedInput,
    pub(super) runtime_contract: NativeWindowRuntimeContract,
    pub(super) acceptance_policy: NativeAcceptancePolicy,
    pub(super) child: &'a NativeChildCleanupReceipt,
}

pub(super) fn build_acceptance_manifest(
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

pub(super) struct FinalizeRun<'a> {
    pub(super) root: &'a Path,
    pub(super) automation: &'a Path,
    pub(super) config_root: &'a Path,
    pub(super) command: &'a [String],
    pub(super) executable: &'a NativeRetainedInput,
    pub(super) script: &'a NativeRetainedInput,
    pub(super) content_package: &'a NativeRetainedInput,
    pub(super) runtime_contract: NativeWindowRuntimeContract,
    pub(super) acceptance_policy: NativeAcceptancePolicy,
    pub(super) observation: NativeObservationSession,
    pub(super) materialized_content: MaterializedContent,
    pub(super) session_result: Result<ChildSessionReceipt, ChildSessionFailure>,
    pub(super) observer_result: Result<(), String>,
}

pub(super) fn setup_failure_contract(
    child_spawn_attempted: bool,
) -> NativeAcceptanceSetupFailureContract {
    if child_spawn_attempted {
        NativeAcceptanceSetupFailureContract::ChildSpawn
    } else {
        NativeAcceptanceSetupFailureContract::Preparation
    }
}

pub(super) fn publish_setup_failure(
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

/// What was left after the run's working files were retained or removed.
struct RetainedOutput {
    observer_result: Result<(), String>,
    config_root_removed: bool,
    materialized_content_removed: bool,
}

/// Runs every cleanup step, even after one fails, and keeps the first error.
fn retain_run_output(
    root: &Path,
    config_root: &Path,
    runtime_contract: NativeWindowRuntimeContract,
    observer_result: Result<(), String>,
    materialized_content: &mut MaterializedContent,
) -> RetainedOutput {
    let content_cleanup = materialized_content.cleanup();
    let shared_cleanup = remove_shared_runtime_links(root);
    let config_retention = retain_and_remove_config(root, runtime_contract.inventory_limits);
    let config_root_removed = !config_root.exists();
    let automation_retention = retain_automation(root, runtime_contract.inventory_limits);
    RetainedOutput {
        observer_result: observer_result
            .and(shared_cleanup)
            .and(config_retention)
            .and(automation_retention),
        config_root_removed,
        materialized_content_removed: content_cleanup.is_ok()
            && materialized_content.is_removed().unwrap_or(false),
    }
}

fn publish_run_failure(
    context: &FailureManifestContext<'_>,
    contract: NativeAcceptanceFailureContract,
    error: &str,
) -> Result<(), String> {
    let manifest_path = publish_failure_manifest(context, contract, error)?;
    Err(format!("{error}; evidence: {}", manifest_path.display()))
}

pub(super) fn finalize_run(inputs: FinalizeRun<'_>) -> Result<(), String> {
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
    let RetainedOutput {
        observer_result,
        config_root_removed,
        materialized_content_removed,
    } = retain_run_output(
        root,
        config_root,
        runtime_contract,
        observer_result,
        &mut materialized_content,
    );
    let retained_automation = automation.with_file_name("automation");
    let automation = retained_automation.as_path();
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
        return publish_run_failure(&failure_context, contract, &error);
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
    match acceptance_result {
        Ok(manifest) => write_json_atomic(&root.join("native-acceptance.json"), &manifest),
        Err(error) => publish_run_failure(
            &failure_context,
            NativeAcceptanceFailureContract::Semantic,
            &error,
        ),
    }
}

pub(super) fn remove_shared_runtime_links(root: &Path) -> Result<(), String> {
    let Some(shared) =
        crate::automation::native_artifacts::SharedInputs::open(root, MAX_NATIVE_MANIFEST_BYTES)?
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

pub(super) fn retain_automation(
    root: &Path,
    limits: crate::automation::native_window::NativeInventoryLimits,
) -> Result<(), String> {
    let source = root.join("runtime-automation");
    if !source.exists() {
        return Ok(());
    }
    let result = (|| {
        let files = crate::automation::native_window::native_artifact_inventory(&source, limits)
            .map_err(|error| format!("inventory runtime automation: {error:?}"))?;
        let destination = root.join("automation");
        crate::automation::native_budget::reserve_directory(&destination)?;
        fs::create_dir(&destination).map_err(|error| error.to_string())?;
        for member in files {
            let output = destination.join(&member.relative_path);
            if let Some(parent) = output.parent() {
                crate::automation::native_budget::reserve_directory(parent)?;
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

pub(super) fn retain_and_remove_config(
    root: &Path,
    limits: crate::automation::native_window::NativeInventoryLimits,
) -> Result<(), String> {
    let config = root.join("config");
    let retained = (|| {
        let files = crate::automation::native_window::native_artifact_inventory(&config, limits)
            .map_err(|error| format!("inventory final native config: {error:?}"))?;
        let destination = root.join("config-final");
        crate::automation::native_budget::reserve_directory(&destination)?;
        fs::create_dir(&destination)
            .map_err(|error| format!("claim final native config: {error}"))?;
        for member in &files {
            let output = destination.join(&member.relative_path);
            if let Some(parent) = output.parent() {
                crate::automation::native_budget::reserve_directory(parent)?;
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

pub(super) fn child_exit_failure(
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

pub(super) struct FailureManifestContext<'a> {
    pub(super) root: &'a Path,
    pub(super) command: &'a [String],
    pub(super) executable: &'a NativeRetainedInput,
    pub(super) script: &'a NativeRetainedInput,
    pub(super) content_package: &'a NativeRetainedInput,
    pub(super) runtime_contract: NativeWindowRuntimeContract,
    pub(super) acceptance_policy: NativeAcceptancePolicy,
    pub(super) child: &'a NativeChildCleanupReceipt,
}

pub(super) fn publish_failure_manifest(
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

pub(super) fn publish_failure_without_crash(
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
