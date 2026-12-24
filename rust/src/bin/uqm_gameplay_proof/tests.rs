#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_resolved_scenario_is_a_known_and_required_artifact() {
        // The proof refuses artifacts it cannot classify, which is how this
        // file first surfaced. Classify it, and require it: a bundle that
        // cannot say what it was attempting proves nothing in particular.
        assert!(matches!(
            role_for_path("run/resolved-scenario.json"),
            Ok(ArtifactRole::ResolvedScenario)
        ));
        assert!(mandatory_roles().contains(&ArtifactRole::ResolvedScenario));
    }

    #[test]
    fn an_unclassifiable_artifact_is_still_refused() {
        assert!(role_for_path("run/whatever.json").is_err());
    }

    pub(super) struct Fixture {
        _temp: tempfile::TempDir,
        _content_temp: tempfile::TempDir,
        path: PathBuf,
        /// The `sc2/content` directory the fixture run read. It is outside the
        /// bundle, which carries only its tree identity.
        content: PathBuf,
    }

    fn record(sequence: u64, kind: RecordKind) -> TraceRecord {
        TraceRecord {
            schema: TraceRecord::SCHEMA,
            run: 1,
            sequence,
            input_seen: sequence,
            present_seen: 1,
            elapsed_ms: sequence,
            kind,
            label: None,
            from: None,
            to: None,
            terminal_reason: None,
            seed_application: None,
            presentation: None,
            activity: None,
            readiness: None,
            command_acknowledgement: None,
            checkpoint: None,
            failure: None,
            native_battle: None,
            #[cfg(feature = "debug-process")]
            ship_spin: None,
        }
    }

    pub(super) fn fixture() -> Fixture {
        fixture_for(true)
    }

    /// `headless` is the current run shape; `false` is a sealed SDL-era bundle.
    pub(super) fn fixture_for(headless: bool) -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("run/captures")).unwrap();
        fs::create_dir_all(root.join("snapshots")).unwrap();
        fs::write(root.join("stdout.log"), b"").unwrap();
        fs::write(root.join("stderr.log"), b"").unwrap();
        fs::write(root.join("snapshots/uqm"), b"executable").unwrap();
        write_new_json(&root.join("snapshots/script.json"), &json!({
            "version": 2, "name": "fixture", "fixture": "fixture", "seed": 42,
            "budgets": {"max_input_ticks": 10, "max_presentations": 10, "max_wallclock_seconds": 10},
            "steps": [{"action":"wait_presentations","count":1},
                {"action":"assert_battle_frames","minimum":1},
                {"action":"capture","label":"frame"}, {"action":"finish"}]
        })).unwrap();
        let content_temp = tempfile::tempdir().unwrap();
        let content_root = fs::canonicalize(content_temp.path())
            .unwrap()
            .join("sc2/content");
        fs::create_dir_all(&content_root).unwrap();
        fs::write(content_root.join("test-data"), b"content").unwrap();
        let target = if cfg!(target_arch = "aarch64") {
            if cfg!(target_os = "macos") {
                "aarch64-apple-darwin"
            } else {
                "aarch64-unknown-linux-gnu"
            }
        } else if cfg!(target_os = "macos") {
            "x86_64-apple-darwin"
        } else {
            "x86_64-unknown-linux-gnu"
        };
        let executable_digest = hash_file(&root.join("snapshots/uqm")).unwrap();
        let production = json!({
            "schema": PRODUCTION_SCHEMA,
            "git_head": "a".repeat(40),
            "dirty": false,
            "target": target,
            "profile": "release",
            "features": PRODUCTION_FEATURES,
            "artifacts": [{"role":"executable","path":"rust/target/release/uqm","sha256":executable_digest}]
        });
        write_new_json(
            &root.join("snapshots/production-manifest.json"),
            &production,
        )
        .unwrap();
        let content = snapshot_tree(&content_root, "content").unwrap();
        let initial = TreeSnapshot {
            schema: "uqm-tree-identity-v1".into(),
            root_role: "initial_config".into(),
            tree_sha256: format!("{:x}", Sha256::digest([])),
            entries: vec![],
        };
        fs::create_dir_all(root.join("snapshots/config-final/nested")).unwrap();
        write_config_snapshot_file(
            &root.join("snapshots/config-final/nested/settings.cfg"),
            b"final profile",
        )
        .unwrap();
        write_config_snapshot_file(&root.join("snapshots/config-final/empty"), b"").unwrap();
        let final_config =
            snapshot_tree(&root.join("snapshots/config-final"), "final_config").unwrap();
        write_new_json(&root.join("snapshots/content-identity.json"), &content).unwrap();
        write_new_json(&root.join("snapshots/config-initial.json"), &initial).unwrap();
        write_new_json(&root.join("snapshots/config-final.json"), &final_config).unwrap();
        fs::write(root.join("run/captures/frame.png"), b"png").unwrap();
        let mut records = vec![record(0, RecordKind::RunStart)];
        let mut present = record(1, RecordKind::Presentation);
        present.presentation = Some(uqm_rust::automation::PresentationEvidence {
            count: 1,
            generation: 1,
            width: 1,
            height: 1,
        });
        records.push(present);
        let mut semantic = record(2, RecordKind::SemanticAssertion);
        semantic.label = Some("battle_progress_passed".into());
        records.push(semantic);
        let mut capture = record(3, RecordKind::Capture);
        capture.label = Some("frame_gen1".into());
        capture.presentation = Some(uqm_rust::automation::PresentationEvidence {
            count: 1,
            generation: 1,
            width: 1,
            height: 1,
        });
        records.push(capture);
        let mut seed = record(4, RecordKind::SeedApplication);
        seed.seed_application = Some(uqm_rust::automation::trace::SeedApplication {
            domain: SeedDomain::SuperMeleeBattle,
            seed: 42,
        });
        records.push(seed);
        records.push(record(5, RecordKind::RunEnd));
        let trace = records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>();
        fs::write(root.join("run/trace.jsonl"), trace).unwrap();
        let teardown = TeardownReceipt {
            schema: "uqm-teardown-v1".into(),
            terminal: Some(TerminalClass::Success),
            game_status: 0,
            process_status: 0,
            runtime_finalized: true,
            runtime_deactivated: true,
            callbacks_quiescent: true,
            trace_durable: true,
        };
        write_new_json(&root.join("run/teardown-complete.json"), &teardown).unwrap();
        uqm_rust::automation::lifecycle::write_resolved_scenario(
            &root.join("run"),
            &read_validated_script(&root.join("snapshots/script.json"))
                .unwrap()
                .resolved(),
        )
        .unwrap();
        let artifacts = collect_artifacts(root).unwrap();
        let canonical_root = fs::canonicalize(root).unwrap();
        let mut manifest = LcarManifest {
            schema: SCHEMA.into(),
            passed: true,
            first_failed_contract: None,
            git_head: "a".repeat(40),
            command: vec![
                canonical_root.join("snapshots/uqm").display().to_string(),
                format!("--contentdir={}", content_root.display()),
                format!("--configdir={}", canonical_root.join("config").display()),
                format!(
                    "--automation-script={}",
                    canonical_root.join("snapshots/script.json").display()
                ),
                format!(
                    "--automation-output={}",
                    canonical_root.join("run").display()
                ),
                "--res=640x480".into(),
                "--windowed".into(),
                "--scroll=pc".into(),
            ]
            .into_iter()
            .chain(headless.then(|| HEADLESS_ARGUMENT.to_string()))
            .collect(),
            environment: if headless {
                BTreeMap::new()
            } else {
                BTreeMap::from([
                    ("SDL_AUDIODRIVER".into(), "dummy".into()),
                    ("SDL_VIDEODRIVER".into(), "dummy".into()),
                ])
            },
            target: target.into(),
            profile: "release".into(),
            features: PRODUCTION_FEATURES
                .iter()
                .map(|feature| (*feature).into())
                .collect(),
            renderer: if headless {
                HEADLESS_RENDERER
            } else {
                LEGACY_RENDERER
            }
            .into(),
            seed: 42,
            input_identity: String::new(),
            provenance: Provenance {
                production_manifest_sha256: hash_file(
                    &root.join("snapshots/production-manifest.json"),
                )
                .unwrap(),
                executable_sha256: executable_digest,
                script_sha256: hash_file(&root.join("snapshots/script.json")).unwrap(),
                content_tree_sha256: content.tree_sha256,
                initial_config_tree_sha256: initial.tree_sha256,
                final_config_tree_sha256: final_config.tree_sha256,
            },
            process: ProcessReceipt {
                pid: 42,
                start_time: "1".into(),
                executable_sha256: hash_file(&root.join("snapshots/uqm")).unwrap(),
                exit_code: Some(0),
                signal: None,
                term_sent: false,
                kill_sent: false,
                stdout_bytes: 0,
                stderr_bytes: 0,
                output_drained: true,
                orphan_check_passed: true,
            },
            cleanup: CleanupReceipt {
                exact_child_reaped: true,
                orphan_check_passed: true,
                output_drained: true,
                config_root_removed: true,
            },
            artifacts,
        };
        manifest.input_identity = input_identity(root, &manifest).unwrap();
        let path = root.join(PASS_FILE);
        write_new_json(&path, &manifest).unwrap();
        Fixture {
            _temp: temp,
            _content_temp: content_temp,
            path,
            content: content_root,
        }
    }

    pub(super) fn pending_config(fixture: &Fixture) -> RunEvidence {
        let root = fixture.path.parent().unwrap();
        let manifest: LcarManifest = read_json(&fixture.path).unwrap();
        fs::remove_file(&fixture.path).unwrap();
        fs::remove_file(root.join("snapshots/config-final.json")).unwrap();
        fs::remove_dir_all(root.join("snapshots/config-final")).unwrap();
        fs::create_dir(root.join("config")).unwrap();
        RunEvidence {
            output_root: fs::canonicalize(root).unwrap(),
            content_root: fixture.content.clone(),
            config_root: root.join("config"),
            production: parse_production(
                &read_json_value(&root.join("snapshots/production-manifest.json")).unwrap(),
            )
            .unwrap(),
            seed: manifest.seed,
            command: manifest.command,
            environment: manifest.environment,
            provenance: manifest.provenance,
        }
    }

    #[test]
    fn a_sealed_sdl_dummy_bundle_and_a_headless_bundle_both_validate() {
        for headless in [true, false] {
            let fixture = fixture_for(headless);
            validate_manifest(&fixture.path)
                .unwrap_or_else(|error| panic!("headless={headless}: {error}"));
        }
    }

    #[test]
    fn a_bundle_cannot_mix_the_legacy_renderer_with_the_headless_run_shape() {
        let fixture = fixture_for(false);
        let mut manifest: LcarManifest = read_json(&fixture.path).unwrap();
        manifest.environment = BTreeMap::new();
        assert!(validate_manifest_identity(&fixture.path, &manifest).is_err());
        let mut manifest: LcarManifest = read_json(&fixture.path).unwrap();
        manifest.command.push(HEADLESS_ARGUMENT.into());
        assert!(validate_command(&manifest).is_err());
        let headless = fixture_for(true);
        let mut manifest: LcarManifest = read_json(&headless.path).unwrap();
        manifest.environment = BTreeMap::from([("SDL_VIDEODRIVER".into(), "dummy".into())]);
        assert!(validate_manifest_identity(&headless.path, &manifest).is_err());
        let mut manifest: LcarManifest = read_json(&headless.path).unwrap();
        manifest.command.pop();
        assert!(validate_command(&manifest).is_err());
    }

    #[test]
    fn final_config_bytes_survive_successful_cleanup() {
        let fixture = fixture();
        let mut evidence = pending_config(&fixture);
        fs::create_dir(evidence.config_root.join("nested")).unwrap();
        fs::write(
            evidence.config_root.join("nested/settings.cfg"),
            b"final profile",
        )
        .unwrap();
        fs::write(evidence.config_root.join("empty"), b"").unwrap();
        let receipt = config_fixture_receipt(&evidence);
        complete_run(&mut evidence, Ok(receipt)).unwrap();
        validate_manifest(&fixture.path).unwrap();
        assert!(!evidence.config_root.exists());
        assert_eq!(
            fs::read(
                evidence
                    .output_root
                    .join("snapshots/config-final/nested/settings.cfg")
            )
            .unwrap(),
            b"final profile"
        );
        assert_eq!(
            fs::read(evidence.output_root.join("snapshots/config-final/empty")).unwrap(),
            b""
        );
    }

    fn config_fixture_receipt(evidence: &RunEvidence) -> ChildSessionReceipt {
        let mut receipt = unavailable_receipt(&evidence.provenance.executable_sha256);
        receipt.identity.pid = 42;
        receipt.identity.start_time = "fixture-start".into();
        receipt.exit_code = Some(0);
        receipt.output_drained = true;
        receipt.orphan_check_passed = true;
        receipt
    }

    #[test]
    fn failed_child_final_config_is_retained_and_validates_after_cleanup() {
        for cleanup_fails in [false, true] {
            let fixture = fixture();
            let mut evidence = pending_config(&fixture);
            fs::write(
                evidence.config_root.join("settings.cfg"),
                b"failed run profile",
            )
            .unwrap();
            let mut receipt = config_fixture_receipt(&evidence);
            receipt.exit_code = Some(1);
            receipt.term_sent = true;
            let child_result = Err((
                ChildSessionError::Timeout {
                    term_sent: true,
                    kill_sent: false,
                },
                Box::new(receipt),
            ));
            let result = complete_run_with(&mut evidence, child_result, |evidence| {
                finalize_config_with(evidence, write_config_snapshot_file, |path| {
                    if cleanup_fails {
                        Err(std::io::Error::from_raw_os_error(uqm_platform::os::EACCES))
                    } else {
                        fs::remove_dir_all(path)
                    }
                })
            });
            assert!(result.is_err());
            assert!(!fixture.path.exists());
            assert_eq!(
                fs::read(
                    evidence
                        .output_root
                        .join("snapshots/config-final/settings.cfg")
                )
                .unwrap(),
                b"failed run profile"
            );
            if cleanup_fails {
                let diagnostic = read_json_value(
                    &evidence
                        .output_root
                        .join("config-finalization-failure.json"),
                )
                .unwrap();
                assert_eq!(diagnostic["first_failed_contract"], "timeout");
                assert_eq!(diagnostic["finalization_failed_contract"], "config_cleanup");
                assert_eq!(diagnostic["config_root_removed"], false);
            } else {
                assert!(!evidence.config_root.exists());
                validate_manifest(&evidence.output_root.join(FAILURE_FILE)).unwrap();
            }
        }
    }

    #[test]
    fn empty_final_config_validates_without_a_retained_directory() {
        let fixture = fixture();
        let mut evidence = pending_config(&fixture);
        let receipt = config_fixture_receipt(&evidence);
        complete_run(&mut evidence, Ok(receipt)).unwrap();
        fs::remove_dir(evidence.output_root.join("snapshots/config-final")).unwrap();
        validate_manifest(&fixture.path).unwrap();
    }

    #[test]
    fn final_config_rehashed_inconsistency_missing_and_extra_files_are_rejected() {
        for mutation in [
            "tamper",
            "rehash",
            "missing",
            "missing_reindexed",
            "extra",
            "extra_reindexed",
            "tree_hash",
            "length",
            "order",
        ] {
            let fixture = fixture();
            let root = fixture.path.parent().unwrap();
            let path = root.join("snapshots/config-final/nested/settings.cfg");
            let mut manifest: LcarManifest = read_json(&fixture.path).unwrap();
            match mutation {
                "tamper" | "rehash" => {
                    fs::remove_file(&path).unwrap();
                    fs::write(&path, b"changed profile").unwrap();
                }
                "missing" | "missing_reindexed" => {
                    fs::remove_file(root.join("snapshots/config-final/empty")).unwrap();
                }
                "extra" | "extra_reindexed" => {
                    fs::write(root.join("snapshots/config-final/extra"), b"").unwrap();
                }
                _ => {
                    let tree_path = root.join("snapshots/config-final.json");
                    let mut snapshot: TreeSnapshot = read_json(&tree_path).unwrap();
                    match mutation {
                        "tree_hash" => snapshot.entries[1].sha256 = "a".repeat(64),
                        "length" => snapshot.entries[1].bytes += 1,
                        "order" => snapshot.entries.reverse(),
                        _ => unreachable!(),
                    }
                    snapshot.tree_sha256 = tree_digest(&snapshot.entries);
                    manifest.provenance.final_config_tree_sha256 = snapshot.tree_sha256.clone();
                    fs::write(tree_path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
                }
            }
            if !matches!(mutation, "tamper" | "missing" | "extra") {
                manifest.artifacts = collect_artifacts(root).unwrap();
            }
            assert!(
                validate_loaded_manifest(&fixture.path, &manifest).is_err(),
                "{mutation}"
            );
        }
    }

    #[test]
    fn final_config_disk_and_cleanup_failures_do_not_publish_proof() {
        for boundary in ["write", "cleanup", "earlier_child", "diagnostic"] {
            let fixture = fixture();
            let mut evidence = pending_config(&fixture);
            fs::write(evidence.config_root.join("settings.cfg"), b"retain me").unwrap();
            if boundary == "diagnostic" {
                fs::create_dir(
                    evidence
                        .output_root
                        .join("config-finalization-failure.json"),
                )
                .unwrap();
            }
            let mut receipt = config_fixture_receipt(&evidence);
            if boundary == "earlier_child" {
                receipt.exit_code = Some(3);
            }
            let result = complete_run_with(&mut evidence, Ok(receipt), |evidence| {
                finalize_config_with(
                    evidence,
                    |path, bytes| {
                        if matches!(boundary, "write" | "diagnostic") {
                            let mut file = OpenOptions::new()
                                .create_new(true)
                                .write(true)
                                .open(path)
                                .unwrap();
                            file.write_all(&bytes[..1]).unwrap();
                            return Err(std::io::Error::from_raw_os_error(
                                uqm_platform::os::ENOSPC,
                            )
                            .to_string());
                        }
                        write_config_snapshot_file(path, bytes)
                    },
                    |_| Err(std::io::Error::from_raw_os_error(uqm_platform::os::EACCES)),
                )
            });
            let error = result.unwrap_err();
            assert!(evidence.config_root.is_dir());
            assert!(!fixture.path.exists());
            assert!(!evidence.output_root.join(FAILURE_FILE).exists());
            if boundary == "diagnostic" {
                assert!(error.contains("diagnostic publication failed"), "{error}");
                assert!(error.contains("ConfigRetention"), "{error}");
                continue;
            }
            let diagnostic = read_json_value(
                &evidence
                    .output_root
                    .join("config-finalization-failure.json"),
            )
            .unwrap();
            assert_eq!(diagnostic["passed"], false);
            assert_eq!(diagnostic["config_root_removed"], false);
            let first = match boundary {
                "write" => "config_retention",
                "earlier_child" => "teardown_evidence",
                _ => "config_cleanup",
            };
            assert_eq!(diagnostic["first_failed_contract"], first);
            assert!(
                fs::metadata(
                    evidence
                        .output_root
                        .join("config-finalization-failure.json")
                )
                .unwrap()
                .len()
                    < 16384
            );
        }
    }

    #[test]
    fn final_config_failure_diagnostics_bound_external_text() {
        let fixture = fixture();
        let evidence = pending_config(&fixture);
        let failure = ConfigFinalizationFailure {
            contract: FailedContract::ConfigRetention,
            detail: "x".repeat(20000),
        };
        assert!(record_config_diagnostic(
            &evidence,
            Some(FailedContract::Timeout),
            None,
            Some(&failure),
            None
        )
        .is_err());
        let diagnostic = read_json_value(
            &evidence
                .output_root
                .join("config-finalization-failure.json"),
        )
        .unwrap();
        assert_eq!(
            diagnostic["finalization_detail"].as_str().unwrap().len(),
            4096
        );
        assert_eq!(diagnostic["first_failed_contract"], "timeout");
        assert_eq!(
            diagnostic["finalization_failed_contract"],
            "config_retention"
        );
        assert!(!fixture.path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn final_config_source_symlinks_and_read_failures_remove_owned_runtime_state() {
        use std::os::unix::fs::symlink;
        for boundary in ["file", "directory", "root", "missing", "destination"] {
            let fixture = fixture();
            let mut evidence = pending_config(&fixture);
            let outside = tempfile::tempdir().unwrap();
            fs::write(outside.path().join("secret"), b"must not copy").unwrap();
            match boundary {
                "file" => symlink(
                    outside.path().join("secret"),
                    evidence.config_root.join("secret"),
                )
                .unwrap(),
                "directory" => {
                    symlink(outside.path(), evidence.config_root.join("external")).unwrap()
                }
                "root" => {
                    fs::remove_dir(&evidence.config_root).unwrap();
                    symlink(outside.path(), &evidence.config_root).unwrap();
                }
                "missing" => fs::remove_dir(&evidence.config_root).unwrap(),
                "destination" => fs::write(
                    evidence.output_root.join("snapshots/config-final"),
                    b"collision",
                )
                .unwrap(),
                _ => unreachable!(),
            }
            let receipt = config_fixture_receipt(&evidence);
            assert!(
                complete_run(&mut evidence, Ok(receipt)).is_err(),
                "{boundary}"
            );
            assert!(!fixture.path.exists());
            let diagnostic = read_json_value(
                &evidence
                    .output_root
                    .join("config-finalization-failure.json"),
            )
            .unwrap();
            assert_eq!(diagnostic["first_failed_contract"], "config_retention");
            assert_eq!(diagnostic["config_root_removed"], true);
            assert_eq!(
                fs::read(outside.path().join("secret")).unwrap(),
                b"must not copy"
            );
        }
    }

    #[test]
    fn final_config_source_changes_during_copy_fail_proof_but_still_clean_config() {
        for boundary in ["read", "change", "oversize"] {
            let fixture = fixture();
            let mut evidence = pending_config(&fixture);
            let source = evidence.config_root.clone();
            fs::write(source.join("a"), b"first").unwrap();
            fs::write(source.join("b"), b"second").unwrap();
            if boundary == "oversize" {
                OpenOptions::new()
                    .write(true)
                    .open(source.join("b"))
                    .unwrap()
                    .set_len(LOG_BUDGET + 1)
                    .unwrap();
            }
            let receipt = config_fixture_receipt(&evidence);
            let error = complete_run_with(&mut evidence, Ok(receipt), |evidence| {
                finalize_config_with(
                    evidence,
                    |path, bytes| {
                        write_config_snapshot_file(path, bytes)?;
                        if path.file_name().unwrap() == "a" {
                            match boundary {
                                "read" => fs::remove_file(source.join("b")).unwrap(),
                                "change" => fs::write(source.join("a"), b"changed source").unwrap(),
                                _ => {}
                            }
                        }
                        Ok(())
                    },
                    |path| fs::remove_dir_all(path),
                )
            })
            .unwrap_err();
            assert!(error.contains("ConfigRetention"), "{error}");
            assert!(!source.exists());
            assert!(!fixture.path.exists());
            let diagnostic = read_json_value(
                &evidence
                    .output_root
                    .join("config-finalization-failure.json"),
            )
            .unwrap();
            assert_eq!(diagnostic["first_failed_contract"], "config_retention");
            assert_eq!(diagnostic["config_root_removed"], true);
        }
    }

    #[test]
    fn spawn_failure_still_retains_and_cleans_config_without_claiming_a_child() {
        let fixture = fixture();
        let mut evidence = pending_config(&fixture);
        fs::write(evidence.config_root.join("settings.cfg"), b"retain me").unwrap();
        let receipt = unavailable_receipt(&evidence.provenance.executable_sha256);
        let error = ChildSessionError::Spawn(std::io::Error::other("spawn fixture"));
        assert!(complete_run(&mut evidence, Err((error, Box::new(receipt)))).is_err());
        assert!(!evidence.config_root.exists());
        assert_eq!(
            fs::read(
                evidence
                    .output_root
                    .join("snapshots/config-final/settings.cfg")
            )
            .unwrap(),
            b"retain me"
        );
        let diagnostic = read_json_value(
            &evidence
                .output_root
                .join("config-finalization-failure.json"),
        )
        .unwrap();
        assert!(diagnostic["process"].is_null());
        assert_eq!(diagnostic["config_root_removed"], true);
        assert!(!fixture.path.exists());
    }

    #[path = "replay_tests.rs"]
    mod replay_tests;
}
