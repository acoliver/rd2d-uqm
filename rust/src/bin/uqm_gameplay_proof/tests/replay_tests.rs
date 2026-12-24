use super::*;
use serde_json::json;

fn mutate_manifest(fixture: &Fixture, mutation: impl FnOnce(&mut serde_json::Value)) {
    let mut value = read_json_value(&fixture.path).unwrap();
    mutation(&mut value);
    fs::write(&fixture.path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

#[test]
fn replay_rejects_tampered_prior_before_source_check_or_spawn() {
    let fixture = fixture();
    let prior = fixture.path.parent().unwrap();
    fs::write(prior.join("snapshots/script.json"), b"tampered").unwrap();
    let output = prior.join("must-not-be-created");
    let error = replay_bundle(
        Path::new("/nonexistent-replay-repo"),
        prior,
        &fixture.content,
        &output,
    )
    .unwrap_err();
    assert!(error.contains("artifact identity mismatch"), "{error}");
    assert!(!output.exists());
}

#[test]
fn replay_untouched_inputs_reach_preparation_using_only_retained_bytes() {
    let fixture = fixture();
    let original = fixture.path.parent().unwrap();
    let relocated = tempfile::tempdir().unwrap();
    let prior = relocated.path().join("prior");
    fs::rename(original, &prior).unwrap();
    assert!(!original.exists());
    let prior = prior.as_path();
    let destination = tempfile::tempdir().unwrap();
    with_verified_replay(prior, |manifest| {
        let production_path =
            artifact_path(prior, manifest, ArtifactRole::ProductionManifestSnapshot)?;
        let production = parse_production(&read_json_value(&production_path)?)?;
        let evidence = prepare_evidence(
            Path::new("/unused-repository"),
            &production_path,
            &production,
            &artifact_path(prior, manifest, ArtifactRole::ExecutableSnapshot)?,
            &artifact_path(prior, manifest, ArtifactRole::ScriptSnapshot)?,
            &fixture.content,
            &destination.path().join("replay"),
        )?;
        verify_replay_copy(&evidence, manifest)?;
        assert!(collect_paths(&evidence.config_root).unwrap().is_empty());
        assert!(!evidence.output_root.join("snapshots/config-final").exists());
        assert!(
            !read_tree_snapshot(prior, manifest, ArtifactRole::FinalConfigSnapshot)?
                .entries
                .is_empty()
        );
        assert_eq!(
            fs::read(evidence.output_root.join("snapshots/uqm")).unwrap(),
            b"executable"
        );
        assert!(!evidence.output_root.join("snapshots/sc2").exists());
        assert_eq!(evidence.seed, 42);
        assert_eq!(
            evidence.command[1],
            format!("--contentdir={}", fixture.content.display())
        );
        let mut changed = manifest.clone();
        changed.seed = 43;
        assert!(verify_replay_copy(&evidence, &changed).is_err());
        Ok(())
    })
    .unwrap();
}

#[test]
fn replay_untouched_relocated_bundle_remains_verifiable() {
    let fixture = fixture();
    let destination = tempfile::tempdir().unwrap();
    let original = fixture.path.parent().unwrap();
    for source in collect_paths(original).unwrap() {
        let target = destination
            .path()
            .join(source.strip_prefix(original).unwrap());
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(source, target).unwrap();
    }
    with_verified_replay(destination.path(), |_| Ok(())).unwrap();
}

#[test]
fn bundle_carries_content_identity_but_no_content_bytes() {
    let fixture = fixture();
    let root = fixture.path.parent().unwrap();
    assert!(!root.join("snapshots/sc2").exists());
    let manifest: LcarManifest = read_json(&fixture.path).unwrap();
    assert!(manifest
        .artifacts
        .iter()
        .any(|entry| entry.role == ArtifactRole::ContentIdentitySnapshot));
    assert!(manifest
        .artifacts
        .iter()
        .all(|entry| !entry.path.starts_with("snapshots/sc2/")));
    // A retained content copy is not part of the artifact contract, so a
    // bundle that smuggles one back in cannot validate.
    fs::create_dir_all(root.join("snapshots/sc2/content")).unwrap();
    fs::write(root.join("snapshots/sc2/content/test-data"), b"content").unwrap();
    let error = with_verified_replay(root, |_| Ok(())).unwrap_err();
    assert!(error.contains("artifact inventory is not exact"), "{error}");
}

#[test]
fn run_refuses_to_bind_content_that_changed_while_the_game_ran() {
    let fixture = fixture();
    let evidence = pending_config(&fixture);
    verify_content_unchanged(&evidence).unwrap();
    fs::write(fixture.content.join("test-data"), b"changed").unwrap();
    let error = verify_content_unchanged(&evidence).unwrap_err();
    assert!(error.contains("changed while the game ran"), "{error}");
}

#[test]
fn replay_accepts_content_whose_tree_hash_matches_the_record() {
    let fixture = fixture();
    let manifest: LcarManifest = read_json(&fixture.path).unwrap();
    verify_replay_content(&fixture.content, &manifest).unwrap();
}

#[test]
fn replay_rejects_content_with_one_changed_file_before_creating_output() {
    let fixture = fixture();
    let prior = fixture.path.parent().unwrap();
    fs::write(fixture.content.join("test-data"), b"changed").unwrap();
    let output = prior.join("must-not-be-created");
    let error = replay_bundle(
        Path::new("/nonexistent-replay-repo"),
        prior,
        &fixture.content,
        &output,
    )
    .unwrap_err();
    assert!(
        error.contains("has tree hash") && error.contains("prior bundle recorded"),
        "{error}"
    );
    assert!(!output.exists());
}

#[test]
fn replay_rejects_content_with_an_added_file() {
    let fixture = fixture();
    let manifest: LcarManifest = read_json(&fixture.path).unwrap();
    fs::write(fixture.content.join("extra"), b"x").unwrap();
    let error = verify_replay_content(&fixture.content, &manifest).unwrap_err();
    assert!(error.contains("has tree hash"), "{error}");
}

#[test]
fn replay_rejects_content_that_is_not_an_sc2_content_directory() {
    let fixture = fixture();
    let manifest: LcarManifest = read_json(&fixture.path).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::write(elsewhere.path().join("test-data"), b"content").unwrap();
    let error = verify_replay_content(elsewhere.path(), &manifest).unwrap_err();
    assert!(
        error.contains("must be an sc2/content directory"),
        "{error}"
    );
}

#[test]
fn replay_requires_a_content_path_argument() {
    let arguments =
        |parts: &[&str]| -> Vec<String> { parts.iter().map(|part| (*part).to_string()).collect() };
    let error = dispatch(&arguments(&["proof", "replay", "repo", "prior", "out"])).unwrap_err();
    assert!(
        error.contains("replay REPO_ROOT PRIOR_BUNDLE CONTENT_DIR OUTPUT_ROOT"),
        "{error}"
    );
}

#[test]
fn replay_rejects_a_missing_content_directory() {
    let fixture = fixture();
    let prior = fixture.path.parent().unwrap();
    let error = replay_bundle(
        Path::new("/nonexistent-replay-repo"),
        prior,
        &prior.join("no-such-content"),
        &prior.join("must-not-be-created"),
    )
    .unwrap_err();
    assert!(error.contains("canonicalize replay content"), "{error}");
}

#[test]
fn recorded_content_directory_must_be_absolute_normalized_sc2_content() {
    for argument in [
        "--contentdir=relative/sc2/content",
        "--contentdir=/repo/sc2/content/../other",
        "--contentdir=/repo/elsewhere",
        "--content=/repo/sc2/content",
    ] {
        assert!(!content_argument_is_valid(argument), "{argument}");
    }
    assert!(content_argument_is_valid("--contentdir=/repo/sc2/content"));
}

#[test]
fn replay_uninventoried_temporary_files_and_conflicting_results_are_rejected() {
    for path in ["unrecorded.tmp", FAILURE_FILE] {
        let fixture = fixture();
        let root = fixture.path.parent().unwrap();
        fs::write(root.join(path), b"unexpected evidence").unwrap();
        let mut executed = false;
        assert!(
            with_verified_replay(root, |_| {
                executed = true;
                Ok(())
            })
            .is_err(),
            "{path}"
        );
        assert!(!executed);
    }
}

#[test]
fn replay_tampered_inventory_never_reaches_execution_callback() {
    for path in [
        "snapshots/uqm",
        "snapshots/script.json",
        "snapshots/config-initial.json",
        "run/resolved-scenario.json",
        "run/trace.jsonl",
    ] {
        let fixture = fixture();
        let prior = fixture.path.parent().unwrap();
        fs::write(prior.join(path), b"tampered input").unwrap();
        let mut executed = false;
        let result = with_verified_replay(prior, |_| {
            executed = true;
            Ok(())
        });
        assert!(result.is_err(), "{path}");
        assert!(!executed, "{path}");
    }
}

fn refresh_inventory(fixture: &Fixture) -> LcarManifest {
    let mut manifest: LcarManifest = read_json(&fixture.path).unwrap();
    manifest.artifacts = collect_artifacts(fixture.path.parent().unwrap()).unwrap();
    manifest
}

#[test]
fn replay_rehashed_same_count_script_mutation_is_not_the_recorded_scenario() {
    let fixture = fixture();
    let root = fixture.path.parent().unwrap();
    let path = root.join("snapshots/script.json");
    let mut script = read_json_value(&path).unwrap();
    script["steps"][1]["minimum"] = json!(2);
    fs::write(&path, serde_json::to_vec(&script).unwrap()).unwrap();
    let mut manifest = refresh_inventory(&fixture);
    manifest.provenance.script_sha256 = hash_file(&path).unwrap();
    manifest.input_identity = input_identity(root, &manifest).unwrap();
    fs::write(&fixture.path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = with_verified_replay(root, |_| -> Result<(), String> {
        panic!("must not execute")
    })
    .unwrap_err();
    assert!(error.contains("resolved scenario differs"), "{error}");
}

#[test]
fn replay_zero_request_binds_the_nonzero_seed_that_is_actually_applied() {
    let fixture = fixture();
    let root = fixture.path.parent().unwrap();
    let old: LcarManifest = read_json(&fixture.path).unwrap();
    let script_path = root.join("snapshots/script.json");
    let mut source = read_json_value(&script_path).unwrap();
    source["seed"] = json!(0);
    fs::write(&script_path, serde_json::to_vec(&source).unwrap()).unwrap();
    let scenario = read_validated_script(&script_path).unwrap().resolved();
    assert_eq!(scenario.requested_seed, 0);
    assert_eq!(scenario.seed, 1);
    let record = uqm_rust::automation::lifecycle::ResolvedScenarioRecord {
        replay_identity: scenario.replay_identity().unwrap(),
        scenario,
    };
    fs::write(
        root.join("run/resolved-scenario.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    let trace_path = root.join("run/trace.jsonl");
    let mut records = parse_trace(&trace_path).unwrap();
    records[4].seed_application.as_mut().unwrap().seed = 1;
    fs::write(
        &trace_path,
        records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>(),
    )
    .unwrap();
    let mut manifest = refresh_inventory(&fixture);
    manifest.seed = 1;
    manifest.provenance.script_sha256 = hash_file(&script_path).unwrap();
    manifest.input_identity = input_identity(root, &manifest).unwrap();
    assert_ne!(manifest.input_identity, old.input_identity);
    fs::write(&fixture.path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    with_verified_replay(root, |_| Ok(())).unwrap();
}

#[test]
fn replay_rehashed_wrong_applied_seed_is_rejected() {
    let fixture = fixture();
    let root = fixture.path.parent().unwrap();
    let path = root.join("run/trace.jsonl");
    let mut records = parse_trace(&path).unwrap();
    records[4].seed_application.as_mut().unwrap().seed = 43;
    fs::write(
        &path,
        records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>(),
    )
    .unwrap();
    let manifest = refresh_inventory(&fixture);
    fs::write(&fixture.path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = with_verified_replay(root, |_| -> Result<(), String> {
        panic!("must not execute")
    })
    .unwrap_err();
    assert!(
        error.contains("trace RNG seed application differs"),
        "{error}"
    );
}

#[test]
fn replay_input_identity_binds_provenance_but_not_outcomes() {
    let fixture = fixture();
    let root = fixture.path.parent().unwrap();
    let manifest: LcarManifest = read_json(&fixture.path).unwrap();
    let expected = input_identity(root, &manifest).unwrap();
    for mutate in [
        (|m: &mut LcarManifest| m.seed += 1) as fn(&mut LcarManifest),
        |m| m.provenance.executable_sha256 = "0".repeat(64),
        |m| m.provenance.script_sha256 = "0".repeat(64),
        |m| m.provenance.content_tree_sha256 = "0".repeat(64),
        |m| m.provenance.initial_config_tree_sha256 = "0".repeat(64),
        |m| m.provenance.production_manifest_sha256 = "0".repeat(64),
    ] {
        let mut changed = manifest.clone();
        mutate(&mut changed);
        assert_ne!(expected, input_identity(root, &changed).unwrap());
    }
    let mut changed_outcome = manifest;
    changed_outcome.provenance.final_config_tree_sha256 = "0".repeat(64);
    changed_outcome.process.exit_code = Some(1);
    assert_eq!(expected, input_identity(root, &changed_outcome).unwrap());
}

#[test]
fn replay_outcomes_compare_semantics_without_claiming_pixel_or_timing_equality() {
    let fixture = fixture();
    let root = fixture.path.parent().unwrap();
    let expected = replay_outcome(root).unwrap();
    let trace_path = root.join("run/trace.jsonl");
    let mut records = parse_trace(&trace_path).unwrap();
    for record in &mut records {
        record.elapsed_ms += 100;
        record.present_seen += 10;
        record.input_seen += 20;
    }
    fs::write(
        &trace_path,
        records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>(),
    )
    .unwrap();
    fs::write(root.join("run/captures/frame.png"), b"different pixels").unwrap();
    assert_eq!(expected, replay_outcome(root).unwrap());
    records[2].label = Some("different_semantic_outcome".into());
    fs::write(
        &trace_path,
        records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>(),
    )
    .unwrap();
    assert_ne!(expected, replay_outcome(root).unwrap());
}

#[test]
fn valid_fixture_passes_offline_validation() {
    let fixture = fixture();
    validate_manifest(&fixture.path).unwrap();
}

/// Each rejection category #32 names must be distinguishable by its message.
///
/// Asserting only that validation failed would pass even if every cause
/// collapsed back into one opaque string, which is what this replaced.
/// A named rejection case: what to break, and the phrase that must name it.
type RejectionCase<'a> = (&'a str, &'a dyn Fn(&mut serde_json::Value), &'a str);

#[test]
fn each_rejection_names_its_own_cause() {
    let cases: [RejectionCase<'_>; 6] = [
        (
            "unknown schema",
            &|value| value["schema"] = json!("uqm-lcar-v99"),
            "unsupported LCAR schema",
        ),
        (
            "corrupt commit",
            &|value| value["git_head"] = json!("not-a-commit"),
            "not a full 40-hex commit",
        ),
        (
            "wrong seed",
            &|value| value["seed"] = json!(1234),
            "LCAR seed differs from the resolved script seed",
        ),
        (
            "wrong renderer",
            &|value| value["renderer"] = json!("opengl"),
            "not an accepted renderer",
        ),
        (
            "wrong profile",
            &|value| value["profile"] = json!("debug"),
            "is not release",
        ),
        (
            "wrong binary",
            &|value| {
                value["process"]["executable_sha256"] = json!("0".repeat(64));
            },
            "produced by a different binary",
        ),
    ];

    for (name, mutate, expected) in cases {
        let fixture = fixture();
        mutate_manifest(&fixture, mutate);
        let error =
            validate_manifest(&fixture.path).expect_err(&format!("{name} must be rejected"));
        assert!(
            error.contains(expected),
            "{name}: expected a message containing {expected:?}, got {error:?}"
        );
    }
}

#[test]
fn the_supported_schema_set_is_what_the_writer_emits() {
    // A validator that accepts a version nothing writes, or rejects the
    // one it does, is worse than no version check.
    assert!(SUPPORTED_SCHEMAS.contains(&SCHEMA));
}

#[test]
fn adversarial_empty_artifact_inventory_fails() {
    let fixture = fixture();
    mutate_manifest(&fixture, |value| value["artifacts"] = json!([]));
    assert!(validate_manifest(&fixture.path).is_err());
}

#[test]
fn adversarial_traversal_path_fails() {
    let fixture = fixture();
    mutate_manifest(&fixture, |value| {
        value["artifacts"][0]["path"] = json!("../escape")
    });
    assert!(validate_manifest(&fixture.path).is_err());
}

#[test]
fn adversarial_duplicate_path_fails() {
    let fixture = fixture();
    mutate_manifest(&fixture, |value| {
        let duplicate = value["artifacts"][0].clone();
        value["artifacts"].as_array_mut().unwrap().push(duplicate);
    });
    assert!(validate_manifest(&fixture.path).is_err());
}

#[test]
fn adversarial_malformed_provenance_fails() {
    let fixture = fixture();
    mutate_manifest(&fixture, |value| {
        value["provenance"]["script_sha256"] = json!("bad")
    });
    assert!(validate_manifest(&fixture.path).is_err());
}

#[test]
fn adversarial_mutated_artifact_fails() {
    let fixture = fixture();
    fs::write(
        fixture
            .path
            .parent()
            .unwrap()
            .join("run/captures/frame.png"),
        b"mutated",
    )
    .unwrap();
    assert!(validate_manifest(&fixture.path).is_err());
}

#[test]
fn adversarial_unknown_manifest_field_fails() {
    let fixture = fixture();
    mutate_manifest(&fixture, |value| value["forged"] = json!(true));
    assert!(validate_manifest(&fixture.path).is_err());
}

#[test]
fn adversarial_forged_failure_contract_fails() {
    let fixture = fixture();
    let failure = fixture.path.parent().unwrap().join(FAILURE_FILE);
    mutate_manifest(&fixture, |value| {
        value["passed"] = json!(false);
        value["first_failed_contract"] = json!("nonzero_child");
    });
    fs::rename(&fixture.path, &failure).unwrap();
    assert!(validate_manifest(&failure).is_err());
}

#[test]
fn adversarial_mutated_trace_sequence_fails() {
    let fixture = fixture();
    let trace = fixture.path.parent().unwrap().join("run/trace.jsonl");
    let text = fs::read_to_string(&trace)
        .unwrap()
        .replacen("\"sequence\":1", "\"sequence\":9", 1);
    fs::write(trace, text).unwrap();
    assert!(validate_manifest(&fixture.path).is_err());
}
