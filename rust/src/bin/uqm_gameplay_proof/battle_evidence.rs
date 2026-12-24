use super::*;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BattleEvidenceDigest {
    semantic_trace_sha256: String,
    capture_paths: BTreeSet<String>,
}

pub(super) fn compare_battle_proofs(first: &Path, second: &Path) -> Result<(), String> {
    validate_manifest(first)?;
    validate_manifest(second)?;
    let first_manifest: LcarManifest = read_json(first)?;
    let second_manifest: LcarManifest = read_json(second)?;
    if first_manifest.input_identity != second_manifest.input_identity {
        return Err("battle comparison requires identical verified replay inputs".into());
    }
    if !first_manifest.passed || !second_manifest.passed {
        return Err("battle comparison requires two passing LCAR manifests".into());
    }
    let first_digest = battle_evidence_digest(first, &first_manifest)?;
    let second_digest = battle_evidence_digest(second, &second_manifest)?;
    if first_digest != second_digest {
        return Err(format!(
            "battle semantic/capture evidence differs: first={first_digest:?}, second={second_digest:?}"
        ));
    }
    Ok(())
}

pub(super) fn battle_evidence_digest(
    manifest_path: &Path,
    manifest: &LcarManifest,
) -> Result<BattleEvidenceDigest, String> {
    let root = manifest_path
        .parent()
        .ok_or_else(|| "battle manifest has no parent".to_string())?;
    let script = read_json_value(&artifact_path(
        root,
        manifest,
        ArtifactRole::ScriptSnapshot,
    )?)?;
    if script.get("name").and_then(|value| value.as_str()) != Some("battle-v1") {
        return Err("battle comparison LCAR does not retain battle-v1".into());
    }
    let trace = parse_trace(&artifact_path(root, manifest, ArtifactRole::Trace)?)?;
    let mut normalized = Vec::new();
    let mut menu_seed_seen = false;
    let mut battle_seed_seen = false;
    for mut record in trace {
        if matches!(
            record.kind,
            RecordKind::SeedApplication | RecordKind::SemanticAssertion | RecordKind::Capture
        ) {
            record.elapsed_ms = 0;
            record.sequence = normalized.len() as u64;
            record.input_seen = 0;
            record.present_seen = 0;
            if let Some(presentation) = &mut record.presentation {
                presentation.count = 0;
            }
            if let Some(seed) = &record.seed_application {
                if seed.seed != manifest.seed {
                    return Err("battle trace seed differs from its resolved input".into());
                }
                match seed.domain {
                    SeedDomain::SuperMeleeMenu => menu_seed_seen = true,
                    SeedDomain::SuperMeleeBattle => battle_seed_seen = true,
                    // Campaign seeding, not part of the battle boundary
                    // evidence this comparison is about.
                    SeedDomain::NewGame | SeedDomain::CampaignBattle => {}
                }
            }
            normalized.push(record);
        }
    }
    if !menu_seed_seen || !battle_seed_seen {
        return Err("battle trace lacks both menu and battle RNG boundary evidence".into());
    }
    let semantic_bytes = serde_json::to_vec(&normalized).map_err(|error| error.to_string())?;
    let capture_paths = manifest
        .artifacts
        .iter()
        .filter(|entry| entry.role == ArtifactRole::Capture)
        .map(|entry| entry.path.clone())
        .collect();
    Ok(BattleEvidenceDigest {
        semantic_trace_sha256: format!("{:x}", Sha256::digest(semantic_bytes)),
        capture_paths,
    })
}

pub(super) fn run_deterministic_negative_fixtures() -> Result<(), String> {
    #[cfg(test)]
    {
        // Recursing into cargo from inside the very tests this spawns would
        // never terminate.
        Ok(())
    }
    #[cfg(not(test))]
    {
        let status = Command::new("cargo")
            .args([
                "test",
                "--locked",
                "--manifest-path",
                "rust/Cargo.toml",
                "--bin",
                "uqm-gameplay-proof",
                "adversarial_",
            ])
            .status()
            .map_err(|error| format!("run deterministic LCAR mutation tests: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "deterministic LCAR mutation tests failed with {status}"
            ))
        }
    }
}
