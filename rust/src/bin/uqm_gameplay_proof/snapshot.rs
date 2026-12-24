use super::*;

pub(super) fn snapshot_tree(root: &Path, root_role: &str) -> Result<TreeSnapshot, String> {
    let paths = collect_paths(root)?;
    let mut entries = Vec::with_capacity(paths.len());
    for path in paths {
        let relative = relative_path(root, &path)?;
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("metadata {}: {error}", path.display()))?;
        let bytes = uqm_rust::automation::artifact::read_regular_relative_nofollow(
            root,
            Path::new(&relative),
            metadata.len(),
        )
        .map_err(|error| format!("read snapshot {}: {error}", path.display()))?;
        entries.push(TreeEntry {
            path: relative,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            bytes: bytes.len() as u64,
        });
    }
    let tree_sha256 = tree_digest(&entries);
    Ok(TreeSnapshot {
        schema: "uqm-tree-identity-v1".into(),
        root_role: root_role.into(),
        tree_sha256,
        entries,
    })
}

pub(super) fn validate_tree_snapshot(
    snapshot: &TreeSnapshot,
    role: &str,
    expected_digest: &str,
) -> Result<(), String> {
    if snapshot.schema != "uqm-tree-identity-v1"
        || snapshot.root_role != role
        || snapshot.tree_sha256 != expected_digest
        || tree_digest(&snapshot.entries) != expected_digest
    {
        return Err(format!("{role} tree snapshot identity is invalid"));
    }
    let mut paths = BTreeSet::new();
    let mut previous: Option<&str> = None;
    for entry in &snapshot.entries {
        validate_relative_path(&entry.path)?;
        if !paths.insert(&entry.path)
            || !is_hex(&entry.sha256, 64)
            || previous.is_some_and(|path| path >= entry.path.as_str())
        {
            return Err(format!(
                "{role} tree snapshot has duplicate/malformed entries"
            ));
        }
        previous = Some(&entry.path);
    }
    Ok(())
}

pub(super) fn tree_digest(entries: &[TreeEntry]) -> String {
    let mut hasher = Sha256::new();
    for entry in entries {
        hasher.update(entry.path.as_bytes());
        hasher.update([0]);
        hasher.update(entry.sha256.as_bytes());
        hasher.update([0]);
        hasher.update(entry.bytes.to_string().as_bytes());
        hasher.update(b"\n");
    }
    format!("{:x}", hasher.finalize())
}

pub(super) fn collect_artifacts(root: &Path) -> Result<Vec<ArtifactEntry>, String> {
    let mut entries = Vec::new();
    for path in collect_paths(root)? {
        let relative = relative_path(root, &path)?;
        if is_lcar_name(&relative) {
            continue;
        }
        let role = role_for_path(&relative)?;
        let metadata =
            fs::metadata(&path).map_err(|error| format!("metadata {}: {error}", path.display()))?;
        entries.push(ArtifactEntry {
            role,
            path: relative,
            sha256: hash_file(&path)?,
            bytes: metadata.len(),
        });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

pub(super) fn role_for_path(path: &str) -> Result<ArtifactRole, String> {
    let role = match path {
        "stdout.log" => ArtifactRole::StdoutLog,
        "stderr.log" => ArtifactRole::StderrLog,
        "run/trace.jsonl" => ArtifactRole::Trace,
        "run/teardown-complete.json" => ArtifactRole::TeardownReceipt,
        "run/resolved-scenario.json" => ArtifactRole::ResolvedScenario,
        "snapshots/production-manifest.json" => ArtifactRole::ProductionManifestSnapshot,
        "snapshots/uqm" => ArtifactRole::ExecutableSnapshot,
        "snapshots/script.json" => ArtifactRole::ScriptSnapshot,
        "snapshots/content-identity.json" => ArtifactRole::ContentIdentitySnapshot,
        "snapshots/config-initial.json" => ArtifactRole::InitialConfigSnapshot,
        "snapshots/config-final.json" => ArtifactRole::FinalConfigSnapshot,
        _ if path.starts_with("snapshots/config-final/") => ArtifactRole::FinalConfigSnapshotFile,
        _ if path.starts_with("run/captures/") && path.ends_with(".png") => ArtifactRole::Capture,
        _ if path.starts_with("config/") => ArtifactRole::RetainedConfigFile,
        _ => return Err(format!("unexpected evidence artifact: {path}")),
    };
    Ok(role)
}

pub(super) fn mandatory_roles() -> [ArtifactRole; 9] {
    [
        // Every bundle must say what the run was attempting, otherwise a
        // proof cannot be tied to the scenario it claims to prove.
        ArtifactRole::ResolvedScenario,
        ArtifactRole::StdoutLog,
        ArtifactRole::StderrLog,
        ArtifactRole::ProductionManifestSnapshot,
        ArtifactRole::ExecutableSnapshot,
        ArtifactRole::ScriptSnapshot,
        ArtifactRole::ContentIdentitySnapshot,
        ArtifactRole::InitialConfigSnapshot,
        ArtifactRole::FinalConfigSnapshot,
    ]
}

pub(super) fn allows_empty(role: ArtifactRole) -> bool {
    matches!(
        role,
        ArtifactRole::StdoutLog
            | ArtifactRole::StderrLog
            | ArtifactRole::FinalConfigSnapshotFile
            | ArtifactRole::RetainedConfigFile
    )
}

pub(super) fn collect_relative_files(root: &Path) -> Result<BTreeSet<String>, String> {
    collect_paths(root)?
        .into_iter()
        .map(|path| relative_path(root, &path))
        .filter(|result| {
            result
                .as_ref()
                .map(|path| !is_lcar_name(path))
                .unwrap_or(true)
        })
        .collect()
}

pub(super) fn collect_capture_paths(root: &Path) -> Result<BTreeSet<String>, String> {
    let directory = root.join("run/captures");
    if !directory.exists() {
        return Ok(BTreeSet::new());
    }
    collect_paths(&directory)?
        .into_iter()
        .map(|path| relative_path(root, &path))
        .collect()
}

pub(super) fn artifact_path(
    root: &Path,
    manifest: &LcarManifest,
    role: ArtifactRole,
) -> Result<PathBuf, String> {
    let mut entries = manifest.artifacts.iter().filter(|entry| entry.role == role);
    let entry = entries
        .next()
        .ok_or_else(|| format!("artifact role {role:?} is absent"))?;
    if entries.next().is_some() {
        return Err(format!("artifact role {role:?} is duplicated"));
    }
    Ok(root.join(&entry.path))
}

pub(super) fn revalidate_snapshot_digest(
    root: &Path,
    manifest: &LcarManifest,
    role: ArtifactRole,
    digest: &str,
) -> Result<(), String> {
    if hash_file(&artifact_path(root, manifest, role)?)? != digest {
        return Err(format!("top-level {role:?} provenance does not revalidate"));
    }
    Ok(())
}

pub(super) fn read_tree_snapshot(
    root: &Path,
    manifest: &LcarManifest,
    role: ArtifactRole,
) -> Result<TreeSnapshot, String> {
    read_json(&artifact_path(root, manifest, role)?)
}

pub(super) fn is_lcar_name(path: &str) -> bool {
    path == PASS_FILE || path == FAILURE_FILE
}

pub(super) fn is_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}
