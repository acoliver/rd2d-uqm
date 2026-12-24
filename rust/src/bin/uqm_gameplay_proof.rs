use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use uqm_rust::automation::{
    interrupt, verified_command_digest, ChildSession, ChildSessionConfig, ChildSessionError,
    ChildSessionReceipt, RecordKind, RunLock, SeedDomain, TeardownReceipt, TerminalClass,
    TraceRecord,
};

#[path = "uqm_gameplay_proof/files.rs"]
mod files;
use files::{
    collect_paths, copy_new, hash_file, read_json, read_json_value, relative_path,
    validate_relative_path, write_atomic_new_json, write_new_json,
};

const USAGE: &str = "usage: uqm-gameplay-proof \
run REPO_ROOT PRODUCTION_MANIFEST SCRIPT OUTPUT_ROOT | \
validate LCAR_MANIFEST | \
validate-negative-fixtures | \
compare-battle FIRST_LCAR SECOND_LCAR | \
list [DOMAIN] | \
select CHANGED_PATH... | \
report BUNDLE_DIR | \
replay REPO_ROOT PRIOR_BUNDLE CONTENT_DIR OUTPUT_ROOT | \
gallery SUITE_ROOT";

const SCHEMA: &str = "uqm-lcar-v2";

/// Every LCAR schema this build can validate.
///
/// Named as a set rather than compared to one constant so a bundle carrying an
/// unknown version is rejected by name, and so adding a version is a visible
/// change here rather than a silent widening.
const SUPPORTED_SCHEMAS: &[&str] = &[SCHEMA];
/// The game child composes frames in memory; no window, no SDL driver.
const HEADLESS_ARGUMENT: &str = "--headless-display";
const HEADLESS_RENDERER: &str = "rd2d-headless";
/// Recorded by bundles sealed before the SDL host was retired. Read, never written.
const LEGACY_RENDERER: &str = "sdl2-software-dummy";
const FAILURE_FILE: &str = "failure-lcar-v2.json";
const PASS_FILE: &str = "lcar-v2.json";
const PRODUCTION_SCHEMA: &str = "uqm-deterministic-artifacts-v4";
const PRODUCTION_FEATURES: [&str; 1] = ["audio_heart"];
const LOG_BUDGET: u64 = 64 * 1024 * 1024;
const TIMEOUT_SECONDS: u64 = 900;

#[derive(Debug, Clone)]
struct ProductionManifest {
    git_head: String,
    target: String,
    profile: String,
    features: Vec<String>,
    executable: ProductionArtifact,
}

#[derive(Debug, Clone)]
struct ProductionArtifact {
    path: String,
    sha256: String,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum FailedContract {
    Timeout,
    Reader,
    Budget,
    NonzeroChild,
    MissingTeardown,
    SemanticEvidence,
    TeardownEvidence,
    ConfigRetention,
    ConfigCleanup,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum ArtifactRole {
    StdoutLog,
    StderrLog,
    Trace,
    TeardownReceipt,
    ResolvedScenario,
    Capture,
    ProductionManifestSnapshot,
    ExecutableSnapshot,
    ScriptSnapshot,
    ContentIdentitySnapshot,
    InitialConfigSnapshot,
    FinalConfigSnapshot,
    FinalConfigSnapshotFile,
    RetainedConfigFile,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ArtifactEntry {
    role: ArtifactRole,
    path: String,
    sha256: String,
    bytes: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProcessReceipt {
    pid: u32,
    start_time: String,
    executable_sha256: String,
    exit_code: Option<i32>,
    signal: Option<i32>,
    term_sent: bool,
    kill_sent: bool,
    stdout_bytes: u64,
    stderr_bytes: u64,
    output_drained: bool,
    orphan_check_passed: bool,
}

impl From<ChildSessionReceipt> for ProcessReceipt {
    fn from(receipt: ChildSessionReceipt) -> Self {
        Self {
            pid: receipt.identity.pid,
            start_time: receipt.identity.start_time,
            executable_sha256: receipt.identity.executable_digest,
            exit_code: receipt.exit_code,
            signal: receipt.signal,
            term_sent: receipt.term_sent,
            kill_sent: receipt.kill_sent,
            stdout_bytes: receipt.stdout_bytes,
            stderr_bytes: receipt.stderr_bytes,
            output_drained: receipt.output_drained,
            orphan_check_passed: receipt.orphan_check_passed,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CleanupReceipt {
    exact_child_reaped: bool,
    orphan_check_passed: bool,
    output_drained: bool,
    config_root_removed: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Provenance {
    production_manifest_sha256: String,
    executable_sha256: String,
    script_sha256: String,
    content_tree_sha256: String,
    initial_config_tree_sha256: String,
    final_config_tree_sha256: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LcarManifest {
    schema: String,
    passed: bool,
    first_failed_contract: Option<FailedContract>,
    git_head: String,
    command: Vec<String>,
    environment: BTreeMap<String, String>,
    target: String,
    profile: String,
    features: Vec<String>,
    renderer: String,
    seed: u32,
    input_identity: String,
    provenance: Provenance,
    process: ProcessReceipt,
    cleanup: CleanupReceipt,
    artifacts: Vec<ArtifactEntry>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct TreeSnapshot {
    schema: String,
    root_role: String,
    tree_sha256: String,
    entries: Vec<TreeEntry>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct TreeEntry {
    path: String,
    sha256: String,
    bytes: u64,
}

struct RunEvidence {
    output_root: PathBuf,
    /// The content directory the game reads. It lives outside the evidence
    /// bundle; the bundle keeps only its tree identity.
    content_root: PathBuf,
    config_root: PathBuf,
    production: ProductionManifest,
    seed: u32,
    command: Vec<String>,
    environment: BTreeMap<String, String>,
    provenance: Provenance,
}

fn main() {
    // The harness composes no frames of its own; the game child it launches
    // carries the headless display option.
    uqm_platform::install_headless_with(false, uqm_engine::host::AudioMode::Device);
    if let Err(error) = run() {
        eprintln!("uqm-gameplay-proof: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    dispatch(&args)
}

fn dispatch(args: &[String]) -> Result<(), String> {
    match args.get(1).map(String::as_str) {
        Some("run") if args.len() == 6 => run_proof(
            Path::new(&args[2]),
            Path::new(&args[3]),
            Path::new(&args[4]),
            Path::new(&args[5]),
        ),
        Some("validate") if args.len() == 3 => validate_manifest(Path::new(&args[2])),
        Some("validate-negative-fixtures") if args.len() == 2 => {
            run_deterministic_negative_fixtures()
        }
        Some("compare-battle") if args.len() == 4 => {
            compare_battle_proofs(Path::new(&args[2]), Path::new(&args[3]))
        }
        Some("list") if args.len() == 2 => list_scenarios(None),
        Some("list") if args.len() == 3 => list_scenarios(Some(&args[2])),
        Some("select") if args.len() >= 2 => select_scenarios(&args[2..]),
        Some("report") if args.len() == 3 => report_bundle(Path::new(&args[2])),
        Some("gallery") if args.len() == 3 => build_gallery(Path::new(&args[2])),
        Some("replay") if args.len() == 6 => replay_bundle(
            Path::new(&args[2]),
            Path::new(&args[3]),
            Path::new(&args[4]),
            Path::new(&args[5]),
        ),
        _ => Err(USAGE.into()),
    }
}

#[path = "uqm_gameplay_proof/battle_evidence.rs"]
mod battle_evidence;
#[path = "uqm_gameplay_proof/config_cleanup_regressions.rs"]
#[cfg(test)]
mod config_cleanup_regressions;
#[path = "uqm_gameplay_proof/config_evidence.rs"]
mod config_evidence;
#[path = "uqm_gameplay_proof/manifest.rs"]
mod manifest;
#[path = "uqm_gameplay_proof/provenance.rs"]
mod provenance;
#[path = "uqm_gameplay_proof/replay.rs"]
mod replay;
#[path = "uqm_gameplay_proof/report.rs"]
mod report;
#[path = "uqm_gameplay_proof/run.rs"]
mod run;
#[path = "uqm_gameplay_proof/snapshot.rs"]
mod snapshot;
#[path = "uqm_gameplay_proof/tests.rs"]
#[cfg(test)]
mod tests;
#[path = "uqm_gameplay_proof/trace.rs"]
mod trace;

use battle_evidence::run_deterministic_negative_fixtures;
use battle_evidence::{
    battle_evidence_digest, compare_battle_proofs, run_deterministic_negative_fixtures,
};
use config_evidence::{
    classify_session_error, config_root_removed, finalize_config_evidence, finalize_config_with,
    inspect_child_evidence, record_config_diagnostic, retain_final_config, unavailable_receipt,
    write_config_snapshot_file,
};
use manifest::{
    content_argument_is_valid, input_identity, read_validated_script, validate_command,
    validate_failure_contract, validate_final_config_files, validate_inventory,
    validate_loaded_manifest, validate_manifest, validate_manifest_identity, validate_provenance,
    validate_result, validate_scenario_binding, validate_teardown, verify_content_unchanged,
};
use provenance::{
    git_command, git_output, host_target, parse_production, required_string, supported_target,
    validate_production, verify_source_binding,
};
use replay::{
    record_interrupted_preparation, replay_bundle, replay_outcome, verify_replay_content,
    verify_replay_copy, with_verified_replay,
};
use report::{
    build_gallery, list_scenarios, report_bundle, report_terminal, run_dir, scenario_name,
    select_scenarios,
};
use run::{
    complete_run, complete_run_with, execute_prepared, prepare_evidence, run_proof, supervise_child,
};
use snapshot::{
    allows_empty, artifact_path, collect_artifacts, collect_capture_paths, collect_relative_files,
    is_hex, is_lcar_name, mandatory_roles, read_tree_snapshot, revalidate_snapshot_digest,
    role_for_path, snapshot_tree, tree_digest, validate_tree_snapshot,
};
use trace::{
    capture_base, parse_trace, validate_captures_differ, validate_presentation,
    validate_semantic_assertion, validate_trace_and_captures, validate_trace_failure,
};
