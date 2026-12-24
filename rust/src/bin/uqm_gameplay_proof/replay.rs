use super::*;

/// Replay only verified retained inputs. Outcome comparison is separate from
/// input identity and excludes pixels and callback/wall-clock timing.
pub(super) fn replay_bundle(
    repo_root: &Path,
    prior: &Path,
    content: &Path,
    output_root: &Path,
) -> Result<(), String> {
    with_verified_replay(prior, |manifest| {
        let content = fs::canonicalize(content).map_err(|error| {
            format!("canonicalize replay content {}: {error}", content.display())
        })?;
        verify_replay_content(&content, manifest)?;
        interrupt::install().map_err(|error| error.to_string())?;
        let repo_root = fs::canonicalize(repo_root)
            .map_err(|error| format!("canonicalize replay repository: {error}"))?;
        let production_path =
            artifact_path(prior, manifest, ArtifactRole::ProductionManifestSnapshot)?;
        let production = parse_production(&read_json_value(&production_path)?)?;
        validate_production(&production, true)?;
        verify_source_binding(&repo_root, &production.git_head)?;
        let prior_outcome = replay_outcome(prior)?;
        let mut evidence = prepare_evidence(
            &repo_root,
            &production_path,
            &production,
            &artifact_path(prior, manifest, ArtifactRole::ExecutableSnapshot)?,
            &artifact_path(prior, manifest, ArtifactRole::ScriptSnapshot)?,
            &content,
            output_root,
        )?;
        // Check the newly copied bytes too, before starting a child. The source
        // bundle may have been changed during preparation by an external writer.
        verify_replay_copy(&evidence, manifest)?;
        execute_prepared(&repo_root, &mut evidence)?;
        let produced: LcarManifest = read_json(&output_root.join(PASS_FILE))?;
        if produced.input_identity != manifest.input_identity {
            return Err("replay input identity differs from the verified prior bundle".into());
        }
        if replay_outcome(output_root)? != prior_outcome {
            return Err("replay inputs match but semantic outcomes differ".into());
        }
        println!("input_identity\t{}", produced.input_identity);
        println!("semantic_outcome\tmatched (timing and pixels not compared)");
        println!("replays\t{}", prior.display());
        Ok(())
    })
}

/// The execution callback cannot be reached with an invalid prior inventory.
pub(super) fn with_verified_replay<T>(
    prior: &Path,
    execute: impl FnOnce(&LcarManifest) -> Result<T, String>,
) -> Result<T, String> {
    let path = prior.join(PASS_FILE);
    let manifest: LcarManifest = read_json(&path)?;
    validate_loaded_manifest(&path, &manifest)?;
    if !manifest.passed {
        return Err("replay requires a passing prior bundle".into());
    }
    execute(&manifest)
}

/// Replay runs against a content directory the caller supplies, since the
/// bundle carries the content identity but not the content bytes. Refuse any
/// directory whose tree hash is not the one the prior run recorded.
pub(super) fn verify_replay_content(content: &Path, prior: &LcarManifest) -> Result<(), String> {
    if !content.ends_with("sc2/content") {
        return Err(format!(
            "replay content {} must be an sc2/content directory",
            content.display()
        ));
    }
    let supplied = snapshot_tree(content, "content")?;
    if supplied.tree_sha256 != prior.provenance.content_tree_sha256 {
        return Err(format!(
            "replay content {} has tree hash {} but the prior bundle recorded {}",
            content.display(),
            supplied.tree_sha256,
            prior.provenance.content_tree_sha256
        ));
    }
    Ok(())
}

pub(super) fn verify_replay_copy(
    evidence: &RunEvidence,
    prior: &LcarManifest,
) -> Result<(), String> {
    let copied = &evidence.provenance;
    let original = &prior.provenance;
    if copied.production_manifest_sha256 != original.production_manifest_sha256
        || copied.executable_sha256 != original.executable_sha256
        || copied.script_sha256 != original.script_sha256
        || copied.content_tree_sha256 != original.content_tree_sha256
        || copied.initial_config_tree_sha256 != original.initial_config_tree_sha256
        || evidence.seed != prior.seed
    {
        return Err("replay snapshot changed while preparing verified inputs".into());
    }
    Ok(())
}

pub(super) fn replay_outcome(root: &Path) -> Result<Vec<TraceRecord>, String> {
    let mut outcome = Vec::new();
    for mut record in parse_trace(&root.join("run/trace.jsonl"))? {
        if matches!(
            record.kind,
            RecordKind::SeedApplication
                | RecordKind::SemanticAssertion
                | RecordKind::MenuTransition
                | RecordKind::Checkpoint
                | RecordKind::Terminal
        ) {
            record.elapsed_ms = 0;
            record.sequence = outcome.len() as u64;
            record.input_seen = 0;
            record.present_seen = 0;
            record.presentation = None;
            outcome.push(record);
        }
    }
    Ok(outcome)
}

/// Record that a run stopped, before any child existed, because of a signal.
///
/// A bundle with no explanation is indistinguishable from a machine that
/// vanished, so an interrupted run leaves a document naming the signal rather
/// than a directory of half-copied snapshots.
pub(super) fn record_interrupted_preparation(
    evidence: &RunEvidence,
    signal: i32,
) -> Result<(), String> {
    let run = evidence.output_root.join("run");
    fs::create_dir_all(&run).map_err(|error| format!("create {}: {error}", run.display()))?;
    let document = serde_json::json!({
        "schema": "uqm-interrupted-preparation-v1",
        "terminal": "interrupted",
        "signal": signal,
        "phase": "prepare-evidence",
        "detail": "the run was interrupted before the game was started, so no child process existed to tear down",
    });
    let path = run.join("teardown-complete.json");
    fs::write(
        &path,
        serde_json::to_vec_pretty(&document)
            .map_err(|error| format!("serialize interruption receipt: {error}"))?,
    )
    .map_err(|error| format!("write {}: {error}", path.display()))
}
