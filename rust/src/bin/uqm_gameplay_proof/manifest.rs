use super::*;

pub(super) fn validate_manifest(path: &Path) -> Result<(), String> {
    let manifest: LcarManifest = read_json(path)?;
    validate_loaded_manifest(path, &manifest)
}

pub(super) fn validate_loaded_manifest(path: &Path, manifest: &LcarManifest) -> Result<(), String> {
    let root = path
        .parent()
        .ok_or_else(|| "LCAR manifest has no parent".to_string())?;
    validate_manifest_identity(path, manifest)?;
    validate_inventory(root, manifest)?;
    validate_provenance(root, manifest)?;
    validate_command(manifest)?;
    validate_scenario_binding(root, manifest)?;
    if manifest.input_identity != input_identity(root, manifest)? {
        return Err("LCAR replay input identity does not match retained inputs".into());
    }
    validate_result(root, manifest)
}

pub(super) fn read_validated_script(
    path: &Path,
) -> Result<uqm_rust::automation::script::ValidatedScript, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("read script {}: {error}", path.display()))?;
    let doc = uqm_rust::automation::script::parse_script(&bytes, path)
        .map_err(|error| error.to_string())?;
    uqm_rust::automation::script::validate_script(doc, path).map_err(|error| error.to_string())
}

pub(super) fn input_identity(root: &Path, manifest: &LcarManifest) -> Result<String, String> {
    let script = read_validated_script(&artifact_path(
        root,
        manifest,
        ArtifactRole::ScriptSnapshot,
    )?)?;
    let material = serde_json::json!({
        "schema": "uqm-replay-input-v1",
        "scenario_identity": script.resolved().replay_identity().map_err(|error| error.to_string())?,
        "seed": manifest.seed,
        "git_head": manifest.git_head,
        "target": manifest.target,
        "profile": manifest.profile,
        "features": manifest.features,
        "renderer": manifest.renderer,
        "environment": manifest.environment,
        "production_manifest_sha256": manifest.provenance.production_manifest_sha256,
        "executable_sha256": manifest.provenance.executable_sha256,
        "script_sha256": manifest.provenance.script_sha256,
        "content_tree_sha256": manifest.provenance.content_tree_sha256,
        "initial_config_tree_sha256": manifest.provenance.initial_config_tree_sha256,
    });
    let bytes = serde_json::to_vec(&material).map_err(|error| error.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(super) fn validate_scenario_binding(
    root: &Path,
    manifest: &LcarManifest,
) -> Result<(), String> {
    let script = read_validated_script(&artifact_path(
        root,
        manifest,
        ArtifactRole::ScriptSnapshot,
    )?)?;
    let record: uqm_rust::automation::lifecycle::ResolvedScenarioRecord = read_json(
        &artifact_path(root, manifest, ArtifactRole::ResolvedScenario)?,
    )?;
    record.validate().map_err(|error| error.to_string())?;
    if record.scenario != script.resolved() {
        return Err("resolved scenario differs from the retained script inputs".into());
    }
    if manifest.seed != script.seed() {
        return Err("LCAR seed differs from the resolved script seed".into());
    }
    if manifest
        .artifacts
        .iter()
        .any(|entry| entry.role == ArtifactRole::Trace)
    {
        for record in parse_trace(&artifact_path(root, manifest, ArtifactRole::Trace)?)? {
            match (&record.kind, &record.seed_application) {
                (RecordKind::SeedApplication, Some(application))
                    if application.seed == script.seed() => {}
                (RecordKind::SeedApplication, _) | (_, Some(_)) => {
                    return Err(
                        "trace RNG seed application differs from the resolved script seed".into(),
                    );
                }
                _ => {}
            }
        }
    }
    Ok(())
}

pub(super) fn verify_content_unchanged(evidence: &RunEvidence) -> Result<(), String> {
    let current = snapshot_tree(&evidence.content_root, "content")?;
    if current.tree_sha256 != evidence.provenance.content_tree_sha256 {
        return Err(format!(
            "content {} changed while the game ran; the recorded content identity no longer describes this run",
            evidence.content_root.display()
        ));
    }
    Ok(())
}

/// Print the published matrix, optionally for one domain.
pub(super) fn validate_manifest_identity(
    path: &Path,
    manifest: &LcarManifest,
) -> Result<(), String> {
    let expected_name = if manifest.passed {
        PASS_FILE
    } else {
        FAILURE_FILE
    };
    // One reason per rejection. A single message covering every check cannot
    // tell a stale bundle from a wrong binary from a corrupt field, which is
    // the distinction a reviewer needs first.
    if path.file_name().and_then(|name| name.to_str()) != Some(expected_name) {
        return Err(format!(
            "LCAR result file is named {:?} but a manifest with passed={} must be {expected_name}",
            path.file_name().unwrap_or_default(),
            manifest.passed
        ));
    }
    if !SUPPORTED_SCHEMAS.contains(&manifest.schema.as_str()) {
        return Err(format!(
            "unsupported LCAR schema {:?}; this build validates: {}",
            manifest.schema,
            SUPPORTED_SCHEMAS.join(", ")
        ));
    }
    if !is_hex(&manifest.git_head, 40) {
        return Err(format!(
            "LCAR git head {:?} is not a full 40-hex commit",
            manifest.git_head
        ));
    }
    let headless = match manifest.renderer.as_str() {
        HEADLESS_RENDERER => true,
        LEGACY_RENDERER => false,
        other => {
            return Err(format!(
                "LCAR renderer {other:?} is not an accepted renderer ({HEADLESS_RENDERER} or the \
                 sealed {LEGACY_RENDERER})"
            ))
        }
    };
    if manifest.profile != "release" {
        return Err(format!(
            "LCAR profile {:?} is not release",
            manifest.profile
        ));
    }
    if manifest.features != PRODUCTION_FEATURES {
        return Err(format!(
            "LCAR features {:?} are not the production features {PRODUCTION_FEATURES:?}",
            manifest.features
        ));
    }
    if !supported_target(&manifest.target) {
        return Err(format!(
            "LCAR target {:?} is not in the supported matrix",
            manifest.target
        ));
    }
    if manifest.process.executable_sha256 != manifest.provenance.executable_sha256 {
        return Err(format!(
            "LCAR was produced by a different binary than it claims: process {} but provenance {}",
            manifest.process.executable_sha256, manifest.provenance.executable_sha256
        ));
    }
    validate_renderer_environment(manifest, headless)
}

fn validate_renderer_environment(manifest: &LcarManifest, headless: bool) -> Result<(), String> {
    // A sealed SDL-era bundle recorded the dummy drivers it ran under; a run
    // under the headless display option records no environment at all.
    let expected_env = if headless {
        BTreeMap::new()
    } else {
        BTreeMap::from([
            ("SDL_AUDIODRIVER".into(), "dummy".into()),
            ("SDL_VIDEODRIVER".into(), "dummy".into()),
        ])
    };
    if manifest.environment != expected_env {
        return Err("LCAR environment is not exact for its renderer".into());
    }
    Ok(())
}

pub(super) fn validate_inventory(root: &Path, manifest: &LcarManifest) -> Result<(), String> {
    let conflicting_result = if manifest.passed {
        FAILURE_FILE
    } else {
        PASS_FILE
    };
    if root
        .join(conflicting_result)
        .try_exists()
        .map_err(|error| format!("inspect conflicting result: {error}"))?
    {
        return Err("LCAR bundle contains conflicting result manifests".into());
    }
    if manifest.artifacts.is_empty() {
        return Err("LCAR artifact inventory is empty".into());
    }
    let mut paths = BTreeSet::new();
    let mut roles = BTreeMap::<ArtifactRole, usize>::new();
    for entry in &manifest.artifacts {
        validate_relative_path(&entry.path)?;
        if role_for_path(&entry.path)? != entry.role {
            return Err(format!("artifact role does not match path: {}", entry.path));
        }
        if !paths.insert(entry.path.clone()) {
            return Err(format!("duplicate artifact path: {}", entry.path));
        }
        if !is_hex(&entry.sha256, 64) || entry.bytes == 0 && !allows_empty(entry.role) {
            return Err(format!("invalid artifact identity: {}", entry.path));
        }
        *roles.entry(entry.role).or_default() += 1;
        validate_artifact_file(root, entry)?;
    }
    let actual = collect_relative_files(root)?;
    if actual != paths {
        return Err(format!(
            "artifact inventory is not exact: manifest={paths:?}, actual={actual:?}"
        ));
    }
    validate_role_counts(manifest.passed, &roles)
}

fn validate_artifact_file(root: &Path, entry: &ArtifactEntry) -> Result<(), String> {
    let artifact = root.join(&entry.path);
    let metadata = fs::metadata(&artifact)
        .map_err(|error| format!("missing artifact {}: {error}", artifact.display()))?;
    if !metadata.is_file() || metadata.len() != entry.bytes || hash_file(&artifact)? != entry.sha256
    {
        return Err(format!(
            "artifact identity mismatch: {}",
            artifact.display()
        ));
    }
    Ok(())
}

fn validate_role_counts(passed: bool, roles: &BTreeMap<ArtifactRole, usize>) -> Result<(), String> {
    for role in mandatory_roles() {
        if roles.get(&role) != Some(&1) {
            return Err(format!("mandatory artifact role {role:?} is not unique"));
        }
    }
    if passed && roles.get(&ArtifactRole::Capture).copied().unwrap_or(0) == 0 {
        return Err("passing LCAR has no capture artifacts".into());
    }
    if passed {
        for role in [ArtifactRole::Trace, ArtifactRole::TeardownReceipt] {
            if roles.get(&role) != Some(&1) {
                return Err(format!("passing LCAR lacks {role:?}"));
            }
        }
    }
    Ok(())
}

pub(super) fn validate_provenance(root: &Path, manifest: &LcarManifest) -> Result<(), String> {
    let fields = [
        &manifest.provenance.production_manifest_sha256,
        &manifest.provenance.executable_sha256,
        &manifest.provenance.script_sha256,
        &manifest.provenance.content_tree_sha256,
        &manifest.provenance.initial_config_tree_sha256,
        &manifest.provenance.final_config_tree_sha256,
    ];
    if fields.iter().any(|digest| !is_hex(digest, 64)) {
        return Err("top-level provenance contains a malformed SHA-256".into());
    }
    revalidate_snapshot_digest(
        root,
        manifest,
        ArtifactRole::ProductionManifestSnapshot,
        &manifest.provenance.production_manifest_sha256,
    )?;
    revalidate_snapshot_digest(
        root,
        manifest,
        ArtifactRole::ExecutableSnapshot,
        &manifest.provenance.executable_sha256,
    )?;
    revalidate_snapshot_digest(
        root,
        manifest,
        ArtifactRole::ScriptSnapshot,
        &manifest.provenance.script_sha256,
    )?;
    let content = read_tree_snapshot(root, manifest, ArtifactRole::ContentIdentitySnapshot)?;
    let initial = read_tree_snapshot(root, manifest, ArtifactRole::InitialConfigSnapshot)?;
    let final_config = read_tree_snapshot(root, manifest, ArtifactRole::FinalConfigSnapshot)?;
    validate_tree_snapshot(
        &content,
        "content",
        &manifest.provenance.content_tree_sha256,
    )?;
    validate_tree_snapshot(
        &initial,
        "initial_config",
        &manifest.provenance.initial_config_tree_sha256,
    )?;
    validate_tree_snapshot(
        &final_config,
        "final_config",
        &manifest.provenance.final_config_tree_sha256,
    )?;
    if !initial.entries.is_empty() {
        return Err("initial config must be the fresh empty profile this runner executes".into());
    }
    let production_path = artifact_path(root, manifest, ArtifactRole::ProductionManifestSnapshot)?;
    validate_final_config_files(root, manifest, &final_config)?;
    let production = parse_production(&read_json_value(&production_path)?)?;
    validate_production(&production, false)?;
    if production.git_head != manifest.git_head
        || production.target != manifest.target
        || production.profile != manifest.profile
        || production.features != manifest.features
        || production.executable.sha256 != manifest.provenance.executable_sha256
    {
        return Err("retained production snapshot does not bind the LCAR identity".into());
    }
    Ok(())
}

pub(super) fn validate_final_config_files(
    root: &Path,
    manifest: &LcarManifest,
    snapshot: &TreeSnapshot,
) -> Result<(), String> {
    let expected: BTreeMap<_, _> = snapshot
        .entries
        .iter()
        .map(|entry| {
            (
                format!("snapshots/config-final/{}", entry.path),
                (entry.sha256.clone(), entry.bytes),
            )
        })
        .collect();
    let actual: BTreeMap<_, _> = manifest
        .artifacts
        .iter()
        .filter(|entry| entry.role == ArtifactRole::FinalConfigSnapshotFile)
        .map(|entry| (entry.path.clone(), (entry.sha256.clone(), entry.bytes)))
        .collect();
    if expected != actual {
        return Err("retained final config does not match final config identity snapshot".into());
    }
    for entry in manifest
        .artifacts
        .iter()
        .filter(|entry| entry.role == ArtifactRole::RetainedConfigFile)
    {
        let relative = entry
            .path
            .strip_prefix("config/")
            .ok_or_else(|| "retained config path is invalid".to_string())?;
        if manifest.cleanup.config_root_removed
            || expected.get(&format!("snapshots/config-final/{relative}"))
                != Some(&(entry.sha256.clone(), entry.bytes))
        {
            return Err("mutable config leftovers differ from retained final config".into());
        }
    }
    for (path, (digest, length)) in actual {
        let bytes = uqm_rust::automation::artifact::read_regular_relative_nofollow(
            root,
            Path::new(&path),
            length,
        )
        .map_err(|error| format!("read retained final config: {error}"))?;
        if bytes.len() as u64 != length || format!("{:x}", Sha256::digest(bytes)) != digest {
            return Err("retained final config bytes differ from identity snapshot".into());
        }
    }
    Ok(())
}

pub(super) fn validate_command(manifest: &LcarManifest) -> Result<(), String> {
    let executable = manifest
        .command
        .first()
        .ok_or_else(|| "recorded command is empty".to_string())?;
    let executable = Path::new(executable);
    if !executable.is_absolute()
        || executable
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err("recorded executable path is not absolute and normalized".into());
    }
    // Commands describe the original run location. Revalidate that all operands
    // refer to that one bundle, without opening those old absolute paths when a
    // transported bundle is validated elsewhere.
    let recorded_root = executable
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "recorded executable lacks a bundle root".to_string())?;
    let content_argument = manifest
        .command
        .get(1)
        .filter(|argument| content_argument_is_valid(argument))
        .ok_or_else(|| {
            "recorded content command path is not an absolute normalized sc2/content".to_string()
        })?;
    let mut expected = vec![
        recorded_root.join("snapshots/uqm").display().to_string(),
        content_argument.clone(),
        format!("--configdir={}", recorded_root.join("config").display()),
        format!(
            "--automation-script={}",
            recorded_root.join("snapshots/script.json").display()
        ),
        format!(
            "--automation-output={}",
            recorded_root.join("run").display()
        ),
        "--res=640x480".into(),
        "--windowed".into(),
        "--scroll=pc".into(),
    ];
    if manifest.renderer == HEADLESS_RENDERER {
        expected.push(HEADLESS_ARGUMENT.into());
    }
    if manifest.command != expected {
        return Err("recorded gameplay command is not the exact supported command".into());
    }
    Ok(())
}

/// The content directory is recorded by path only; its bytes are bound by the
/// tree hash in the content identity snapshot, not retained in the bundle.
pub(super) fn content_argument_is_valid(argument: &str) -> bool {
    argument.strip_prefix("--contentdir=").is_some_and(|path| {
        let path = Path::new(path);
        path.is_absolute()
            && path.ends_with("sc2/content")
            && !path
                .components()
                .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    })
}

pub(super) fn validate_result(root: &Path, manifest: &LcarManifest) -> Result<(), String> {
    if manifest.cleanup.orphan_check_passed != manifest.process.orphan_check_passed
        || manifest.cleanup.output_drained != manifest.process.output_drained
        || manifest.cleanup.config_root_removed != config_root_removed(&root.join("config"))?
    {
        return Err("parent cleanup facts do not match retained evidence".into());
    }
    if manifest.passed {
        if manifest.first_failed_contract.is_some()
            || manifest.process.exit_code != Some(0)
            || manifest.process.signal.is_some()
            || !manifest.cleanup.exact_child_reaped
            || !manifest.cleanup.orphan_check_passed
            || !manifest.cleanup.output_drained
            || !manifest.cleanup.config_root_removed
        {
            return Err("passing LCAR has a failing process or cleanup receipt".into());
        }
        validate_teardown(root, manifest, true)?;
        validate_trace_and_captures(root, true)
    } else {
        let contract = manifest
            .first_failed_contract
            .ok_or_else(|| "failing LCAR lacks first_failed_contract".to_string())?;
        validate_failure_contract(root, manifest, contract)
    }
}

pub(super) fn validate_failure_contract(
    root: &Path,
    manifest: &LcarManifest,
    contract: FailedContract,
) -> Result<(), String> {
    match contract {
        FailedContract::ConfigRetention => Err(
            "incomplete config retention cannot form an LCAR proof; inspect its diagnostic".into(),
        ),
        FailedContract::Timeout if !(manifest.process.term_sent || manifest.process.kill_sent) => {
            Err("timeout failure lacks stop evidence".into())
        }
        FailedContract::Reader | FailedContract::Budget
            if !manifest.cleanup.exact_child_reaped || !manifest.cleanup.orphan_check_passed =>
        {
            Err("reader/budget failure lacks child cleanup evidence".into())
        }
        FailedContract::NonzeroChild
            if manifest.process.exit_code == Some(0) && manifest.process.signal.is_none() =>
        {
            Err("nonzero-child contract has a successful status".into())
        }
        FailedContract::MissingTeardown
            if has_artifact(manifest, ArtifactRole::TeardownReceipt) =>
        {
            Err("missing-teardown contract includes a teardown receipt".into())
        }
        FailedContract::SemanticEvidence => validate_semantic_failure(root, manifest),
        FailedContract::TeardownEvidence => {
            if validate_teardown(root, manifest, false).is_ok() {
                return Err("teardown-evidence contract contains an acceptable receipt".into());
            }
            Ok(())
        }
        FailedContract::ConfigCleanup
            if manifest.cleanup.config_root_removed || !root.join("config").exists() =>
        {
            Err("config-cleanup failure does not retain the failed cleanup state".into())
        }
        FailedContract::ConfigCleanup
            if !has_artifact(manifest, ArtifactRole::RetainedConfigFile) =>
        {
            Err("config-cleanup failure lacks retained config evidence".into())
        }
        _ => Ok(()),
    }
}

fn has_artifact(manifest: &LcarManifest, role: ArtifactRole) -> bool {
    manifest.artifacts.iter().any(|entry| entry.role == role)
}

fn validate_semantic_failure(root: &Path, manifest: &LcarManifest) -> Result<(), String> {
    validate_teardown(root, manifest, false)?;
    let receipt: TeardownReceipt = read_json(&artifact_path(
        root,
        manifest,
        ArtifactRole::TeardownReceipt,
    )?)?;
    if receipt.terminal.is_none_or(TerminalClass::is_success) {
        return Err("semantic failure lacks a typed failing terminal outcome".into());
    }
    let trace = artifact_path(root, manifest, ArtifactRole::Trace)?;
    validate_trace_failure(&trace)
}

pub(super) fn validate_teardown(
    root: &Path,
    manifest: &LcarManifest,
    passing: bool,
) -> Result<(), String> {
    let path = artifact_path(root, manifest, ArtifactRole::TeardownReceipt)?;
    let receipt: TeardownReceipt = read_json(&path)?;
    if receipt.schema != "uqm-teardown-v1"
        || receipt.process_status != manifest.process.exit_code.unwrap_or(1)
        || !receipt.runtime_finalized
        || !receipt.runtime_deactivated
        || !receipt.callbacks_quiescent
        || !receipt.trace_durable
    {
        return Err("typed teardown receipt facts are invalid".into());
    }
    if passing
        && (receipt.terminal != Some(TerminalClass::Success)
            || receipt.game_status != 0
            || receipt.process_status != 0)
    {
        return Err("passing teardown receipt is not successful".into());
    }
    Ok(())
}
