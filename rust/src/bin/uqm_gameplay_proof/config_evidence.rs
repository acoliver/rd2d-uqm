use super::*;

pub(super) fn record_config_diagnostic(
    evidence: &RunEvidence,
    earlier: Option<FailedContract>,
    process: Option<&ProcessReceipt>,
    failure: Option<&ConfigFinalizationFailure>,
    child_error: Option<&str>,
) -> Result<(), String> {
    let removed = config_root_removed(&evidence.config_root);
    let first = earlier.or(failure.map(|failure| failure.contract));
    let bounded = |text: &str| text.chars().take(4096).collect::<String>();
    let document = serde_json::json!({
        "schema": "uqm-config-finalization-failure-v1",
        "passed": false,
        "first_failed_contract": first,
        "process": process,
        "config_root_removed": removed.as_ref().ok(),
        "config_inspection_error": removed.as_ref().err().map(|error| bounded(error)),
        "finalization_failed_contract": failure.map(|failure| failure.contract),
        "finalization_detail": failure.map(|failure| bounded(&failure.detail)),
        "child_error": child_error.map(bounded),
    });
    let detail = format!("proof stopped at {first:?}; finalization: {failure:?}; child: {child_error:?}; config inspection: {removed:?}");
    write_new_json(
        &evidence
            .output_root
            .join("config-finalization-failure.json"),
        &document,
    )
    .map_err(|error| format!("{detail}; diagnostic publication failed: {error}"))?;
    Err(detail)
}

#[derive(Debug, Serialize)]
pub(super) struct ConfigFinalizationFailure {
    pub(super) contract: FailedContract,
    pub(super) detail: String,
}

pub(super) fn finalize_config_evidence(
    evidence: &mut RunEvidence,
) -> Result<(), ConfigFinalizationFailure> {
    finalize_config_with(evidence, write_config_snapshot_file, |path| {
        fs::remove_dir_all(path)
    })
}

pub(super) fn finalize_config_with(
    evidence: &mut RunEvidence,
    write: impl FnMut(&Path, &[u8]) -> Result<(), String>,
    remove: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<(), ConfigFinalizationFailure> {
    let retention = retain_final_config(evidence, write);
    let cleanup = remove(&evidence.config_root)
        .map_err(|error| format!("remove mutable config root: {error}"))
        .and_then(|()| {
            config_root_removed(&evidence.config_root).and_then(|removed| {
                if removed {
                    Ok(())
                } else {
                    Err("mutable config root remains after cleanup".into())
                }
            })
        });
    let final_config = match (retention, cleanup) {
        (Ok(final_config), Ok(())) => final_config,
        (retention, cleanup) => {
            let (contract, detail) = match (retention, cleanup) {
                (Err(retention), Err(cleanup)) => (FailedContract::ConfigRetention, format!("final config retention failed: {retention}; config cleanup also failed: {cleanup}")),
                (Err(retention), Ok(())) => (FailedContract::ConfigRetention, format!("final config retention failed: {retention}; mutable config was removed")),
                (Ok(_), Err(cleanup)) => (FailedContract::ConfigCleanup, format!("config cleanup failed: {cleanup}")),
                (Ok(_), Ok(())) => unreachable!(),
            };
            return Err(ConfigFinalizationFailure { contract, detail });
        }
    };
    evidence.provenance.final_config_tree_sha256 = final_config.tree_sha256;
    uqm_rust::automation::artifact::sync_directory(&evidence.output_root).map_err(|error| {
        ConfigFinalizationFailure {
            contract: FailedContract::ConfigCleanup,
            detail: format!("sync mutable config removal: {error}"),
        }
    })?;
    Ok(())
}

pub(super) fn config_root_removed(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(format!("inspect mutable config root: {error}")),
    }
}

pub(super) fn retain_final_config(
    evidence: &RunEvidence,
    mut write: impl FnMut(&Path, &[u8]) -> Result<(), String>,
) -> Result<TreeSnapshot, String> {
    let destination = evidence.output_root.join("snapshots/config-final");
    let paths = collect_paths(&evidence.config_root)?;
    fs::create_dir(&destination)
        .map_err(|error| format!("create final config snapshot: {error}"))?;
    let mut entries = Vec::new();
    for path in paths {
        let relative = relative_path(&evidence.config_root, &path)?;
        let bytes = uqm_rust::automation::artifact::read_regular_relative_nofollow(
            &evidence.output_root,
            &Path::new("config").join(&relative),
            LOG_BUDGET,
        )
        .map_err(|error| format!("read final config {relative}: {error}"))?;
        let target = destination.join(&relative);
        let parent = target
            .parent()
            .ok_or_else(|| "final config file lacks parent".to_string())?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("create final config directory: {error}"))?;
        write(&target, &bytes)?;
        for directory in parent
            .ancestors()
            .take_while(|path| path.starts_with(&destination))
        {
            uqm_rust::automation::artifact::sync_directory(directory)
                .map_err(|error| format!("sync final config directory: {error}"))?;
        }
        entries.push(TreeEntry {
            path: relative,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            bytes: bytes.len() as u64,
        });
    }
    let snapshot = TreeSnapshot {
        schema: "uqm-tree-identity-v1".into(),
        root_role: "final_config".into(),
        tree_sha256: tree_digest(&entries),
        entries,
    };
    // Check the stored bytes and the source again before deleting the mutable profile.
    if snapshot_tree(&destination, "final_config")? != snapshot
        || snapshot_tree(&evidence.config_root, "final_config")? != snapshot
    {
        return Err("final config changed while retaining its snapshot".into());
    }
    write_new_json(
        &evidence.output_root.join("snapshots/config-final.json"),
        &snapshot,
    )?;
    uqm_rust::automation::artifact::sync_directory(&destination)
        .map_err(|error| format!("sync final config snapshot: {error}"))?;
    uqm_rust::automation::artifact::sync_directory(&evidence.output_root.join("snapshots"))
        .map_err(|error| format!("sync snapshots: {error}"))?;
    Ok(snapshot)
}

pub(super) fn write_config_snapshot_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("create final config file: {error}"))?;
    file.write_all(bytes)
        .map_err(|error| format!("write final config file: {error}"))?;
    let mut permissions = file
        .metadata()
        .map_err(|error| format!("stat final config file: {error}"))?
        .permissions();
    permissions.set_readonly(true);
    file.set_permissions(permissions)
        .map_err(|error| format!("seal final config file: {error}"))?;
    file.sync_all()
        .map_err(|error| format!("sync final config file: {error}"))
}

pub(super) fn inspect_child_evidence(
    evidence: &RunEvidence,
    process: &ProcessReceipt,
) -> Result<(), FailedContract> {
    let teardown_path = evidence.output_root.join("run/teardown-complete.json");
    if !teardown_path.is_file() {
        return Err(FailedContract::MissingTeardown);
    }
    let teardown: TeardownReceipt =
        read_json(&teardown_path).map_err(|_| FailedContract::TeardownEvidence)?;
    if teardown.schema != "uqm-teardown-v1"
        || teardown.process_status != process.exit_code.unwrap_or(1)
        || !teardown.runtime_finalized
        || !teardown.runtime_deactivated
        || !teardown.callbacks_quiescent
        || !teardown.trace_durable
    {
        return Err(FailedContract::TeardownEvidence);
    }
    if process.exit_code != Some(0) || process.signal.is_some() {
        return if teardown
            .terminal
            .is_some_and(|terminal| !terminal.is_success())
        {
            Err(FailedContract::SemanticEvidence)
        } else {
            Err(FailedContract::NonzeroChild)
        };
    }
    if teardown.terminal != Some(TerminalClass::Success)
        || teardown.game_status != 0
        || teardown.process_status != 0
    {
        return Err(FailedContract::SemanticEvidence);
    }
    validate_trace_and_captures(&evidence.output_root, true)
        .map_err(|_| FailedContract::SemanticEvidence)
}

pub(super) fn classify_session_error(error: &ChildSessionError) -> FailedContract {
    match error {
        ChildSessionError::Timeout { .. } => FailedContract::Timeout,
        ChildSessionError::BudgetExceeded { .. } => FailedContract::Budget,
        ChildSessionError::Reader { .. } | ChildSessionError::JoinPanic { .. } => {
            FailedContract::Reader
        }
        _ => FailedContract::NonzeroChild,
    }
}

pub(super) fn unavailable_receipt(executable_digest: &str) -> ChildSessionReceipt {
    ChildSessionReceipt::unobserved(uqm_rust::automation::ProcessIdentity {
        pid: 0,
        start_time: String::new(),
        executable_digest: executable_digest.into(),
    })
}
