use super::*;

pub(super) fn run_proof(
    repo_root: &Path,
    production_path: &Path,
    script: &Path,
    output_root: &Path,
) -> Result<(), String> {
    // Record interruptions before the first byte of work. Preparing evidence
    // copies the executable and hashes the whole content tree, which takes
    // long enough that a signal arriving during it is likely rather than
    // theoretical. Installing after that leaves the longest phase of the run
    // under the default disposition, where a signal kills the process outright
    // and the bundle it leaves behind says nothing about why it stopped.
    interrupt::install().map_err(|error| error.to_string())?;
    let repo_root = fs::canonicalize(repo_root)
        .map_err(|error| format!("canonicalize repository {}: {error}", repo_root.display()))?;
    let production_value = read_json_value(production_path)?;
    let production = parse_production(&production_value)?;
    validate_production(&production, true)?;
    verify_source_binding(&repo_root, &production.git_head)?;
    let executable = repo_root.join(&production.executable.path);
    if hash_file(&executable)? != production.executable.sha256 {
        return Err("production executable hash differs from production manifest".into());
    }
    let script = fs::canonicalize(script)
        .map_err(|error| format!("canonicalize script {}: {error}", script.display()))?;
    let content = repo_root.join("sc2/content");
    let mut evidence = prepare_evidence(
        &repo_root,
        production_path,
        &production,
        &executable,
        &script,
        &content,
        output_root,
    )?;
    execute_prepared(&repo_root, &mut evidence)
}

pub(super) fn execute_prepared(repo_root: &Path, evidence: &mut RunEvidence) -> Result<(), String> {
    // An interruption that arrived while evidence was being prepared stops the
    // run here, before a child exists, and says so. Continuing would spawn the
    // game after the operator already asked for it to stop.
    if let Some(signal) = interrupt::interrupted() {
        let detail = format!("interrupted by signal {signal} while preparing evidence");
        if let Err(failure) = finalize_config_evidence(evidence) {
            return record_config_diagnostic(evidence, None, None, Some(&failure), Some(&detail));
        }
        record_interrupted_preparation(evidence, signal)?;
        return Err(detail);
    }

    // The run owns its output root for as long as it is producing evidence
    // there. Ownership is released when this guard drops, on every path.
    let _ownership = RunLock::acquire(
        &evidence.output_root,
        &evidence.provenance.executable_sha256,
    )
    .map_err(|error| error.to_string())?;
    let receipt = supervise_child(
        repo_root,
        &evidence.output_root.join("snapshots/uqm"),
        &evidence.content_root,
        &evidence.output_root.join("snapshots/script.json"),
        evidence,
    );
    // The bundle binds the content by tree hash and does not carry the bytes,
    // so a run whose content moved underneath it cannot be bound to that hash.
    verify_content_unchanged(evidence)?;
    complete_run(evidence, receipt)
}

pub(super) fn prepare_evidence(
    repo_root: &Path,
    production_path: &Path,
    production: &ProductionManifest,
    executable: &Path,
    script: &Path,
    content: &Path,
    output_root: &Path,
) -> Result<RunEvidence, String> {
    fs::create_dir(output_root)
        .map_err(|error| format!("create fresh output {}: {error}", output_root.display()))?;
    let output_root = fs::canonicalize(output_root)
        .map_err(|error| format!("canonicalize output {}: {error}", output_root.display()))?;
    let snapshots = output_root.join("snapshots");
    let config_root = output_root.join("config");
    fs::create_dir(&snapshots).map_err(|error| format!("create snapshots: {error}"))?;
    fs::create_dir(&config_root).map_err(|error| format!("create config: {error}"))?;

    copy_new(production_path, &snapshots.join("production-manifest.json"))?;
    copy_new(executable, &snapshots.join("uqm"))?;
    copy_new(script, &snapshots.join("script.json"))?;
    let content = fs::canonicalize(content)
        .map_err(|error| format!("canonicalize content {}: {error}", content.display()))?;
    let content_snapshot = snapshot_tree(&content, "content")?;
    let seed = read_validated_script(&snapshots.join("script.json"))?.seed();
    write_new_json(&snapshots.join("content-identity.json"), &content_snapshot)?;
    let initial_config = snapshot_tree(&config_root, "initial_config")?;
    write_new_json(&snapshots.join("config-initial.json"), &initial_config)?;

    let run_root = output_root.join("run");
    let command = vec![
        snapshots.join("uqm").display().to_string(),
        format!("--contentdir={}", content.display()),
        format!("--configdir={}", config_root.display()),
        format!(
            "--automation-script={}",
            snapshots.join("script.json").display()
        ),
        format!("--automation-output={}", run_root.display()),
        "--res=640x480".into(),
        "--windowed".into(),
        "--scroll=pc".into(),
        HEADLESS_ARGUMENT.into(),
    ];
    let environment = BTreeMap::new();
    let provenance = Provenance {
        production_manifest_sha256: hash_file(&snapshots.join("production-manifest.json"))?,
        executable_sha256: hash_file(&snapshots.join("uqm"))?,
        script_sha256: hash_file(&snapshots.join("script.json"))?,
        content_tree_sha256: content_snapshot.tree_sha256,
        initial_config_tree_sha256: initial_config.tree_sha256,
        final_config_tree_sha256: String::new(),
    };
    let _ = repo_root;
    Ok(RunEvidence {
        output_root,
        content_root: content,
        config_root,
        production: production.clone(),
        seed,
        command,
        environment,
        provenance,
    })
}

pub(super) fn supervise_child(
    repo_root: &Path,
    executable: &Path,
    content: &Path,
    script: &Path,
    evidence: &RunEvidence,
) -> Result<ChildSessionReceipt, (ChildSessionError, Box<ChildSessionReceipt>)> {
    let run_root = evidence.output_root.join("run");
    let mut command = Command::new(executable);
    command
        .arg(format!("--contentdir={}", content.display()))
        .arg(format!("--configdir={}", evidence.config_root.display()))
        .arg(format!("--automation-script={}", script.display()))
        .arg(format!("--automation-output={}", run_root.display()))
        .args([
            "--res=640x480",
            "--windowed",
            "--scroll=pc",
            HEADLESS_ARGUMENT,
        ])
        .current_dir(repo_root)
        .env_clear();
    // The run must not proceed under a digest nobody checked: the declared
    // provenance is verified against the binary this command would launch.
    if let Err(error) = verified_command_digest(&command, &evidence.provenance.executable_sha256) {
        return Err((
            error,
            Box::new(unavailable_receipt(&evidence.provenance.executable_sha256)),
        ));
    }
    let config = ChildSessionConfig {
        stdout_log: evidence.output_root.join("stdout.log"),
        stderr_log: evidence.output_root.join("stderr.log"),
        stdout_budget: LOG_BUDGET,
        stderr_budget: LOG_BUDGET,
        timeout: Duration::from_secs(TIMEOUT_SECONDS),
        grace: Duration::from_secs(5),
        executable_digest: evidence.provenance.executable_sha256.clone(),
    };
    let session = match ChildSession::spawn(command, config) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("child spawn failed before a trustworthy process receipt existed: {error}");
            return Err((
                error,
                Box::new(unavailable_receipt(&evidence.provenance.executable_sha256)),
            ));
        }
    };
    // An interruption arriving at the supervisor becomes an observer failure,
    // which routes into the same targeted stop-and-reap path as any other
    // failure. Dying on the signal would leave the game running.
    session
        .finish_observing(|_| match interrupt::interrupted() {
            Some(signal) => Err(interrupt::interruption_error(signal)),
            None => Ok(()),
        })
        .map_err(|failure| (failure.error, failure.receipt))
}

pub(super) fn complete_run(
    evidence: &mut RunEvidence,
    child_result: Result<ChildSessionReceipt, (ChildSessionError, Box<ChildSessionReceipt>)>,
) -> Result<(), String> {
    complete_run_with(evidence, child_result, finalize_config_evidence)
}

pub(super) fn complete_run_with(
    evidence: &mut RunEvidence,
    child_result: Result<ChildSessionReceipt, (ChildSessionError, Box<ChildSessionReceipt>)>,
    finalize: impl FnOnce(&mut RunEvidence) -> Result<(), ConfigFinalizationFailure>,
) -> Result<(), String> {
    let (session_contract, process) = match child_result {
        Ok(receipt) => (None, ProcessReceipt::from(receipt)),
        Err((error, receipt)) if receipt.identity.pid != 0 => (
            Some(classify_session_error(&error)),
            ProcessReceipt::from(*receipt),
        ),
        Err((error, _)) => {
            let failure = finalize(evidence).err();
            return record_config_diagnostic(
                evidence,
                Some(classify_session_error(&error)),
                None,
                failure.as_ref(),
                Some(&error.to_string()),
            );
        }
    };
    let first_failed_contract =
        session_contract.or(inspect_child_evidence(evidence, &process).err());
    if let Err(failure) = finalize(evidence) {
        return record_config_diagnostic(
            evidence,
            first_failed_contract,
            Some(&process),
            Some(&failure),
            None,
        );
    }
    let cleanup = CleanupReceipt {
        exact_child_reaped: process.exit_code.is_some() || process.signal.is_some(),
        orphan_check_passed: process.orphan_check_passed,
        output_drained: process.output_drained,
        config_root_removed: config_root_removed(&evidence.config_root)?,
    };
    let passed = first_failed_contract.is_none();
    let artifacts = collect_artifacts(&evidence.output_root)?;
    let mut manifest = LcarManifest {
        schema: SCHEMA.into(),
        passed,
        first_failed_contract,
        git_head: evidence.production.git_head.clone(),
        command: evidence.command.clone(),
        environment: evidence.environment.clone(),
        target: evidence.production.target.clone(),
        profile: evidence.production.profile.clone(),
        features: evidence.production.features.clone(),
        renderer: HEADLESS_RENDERER.into(),
        seed: evidence.seed,
        input_identity: String::new(),
        provenance: evidence.provenance.clone(),
        process,
        cleanup,
        artifacts,
    };
    manifest.input_identity = input_identity(&evidence.output_root, &manifest)?;
    let name = if passed { PASS_FILE } else { FAILURE_FILE };
    let manifest_path = evidence.output_root.join(name);
    write_atomic_new_json(&manifest_path, &manifest)?;
    validate_manifest(&manifest_path)?;
    if passed {
        Ok(())
    } else {
        Err(format!(
            "gameplay proof failed at {:?}; evidence: {}",
            manifest.first_failed_contract,
            manifest_path.display()
        ))
    }
}
