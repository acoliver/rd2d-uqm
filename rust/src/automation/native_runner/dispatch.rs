//! Dispatch for the native acceptance entrypoint. Each arm of the
//! argument match is handled by a private function so the dispatch stays
//! readable and each command's parsing and validation stays in one place.

use super::{
    capture_native_window, observe_native_window, read_regular_file_nofollow_bounded, run,
    validate_native_acceptance_bundle, write_observer_helper_response, NativeAcceptanceManifest,
    NativeAcceptancePolicy, NativeObserverHelperResult, NativeWindowRuntimeContract, RunInputs,
    MAX_NATIVE_MANIFEST_BYTES,
};
use std::path::Path;

/// Dispatch the native observer and acceptance commands using this caller's
/// executable as the bounded observer helper. Callers must route helper argv
/// back through this entrypoint; no subject-built observer is substituted.
pub(super) fn entry_with_arguments(arguments: &[String]) -> Result<(), String> {
    match arguments {
        [_, helper, operation, pid, expected_window_id, response]
            if helper == "observer-helper" && operation == "observe" =>
        {
            observer_helper_observe(pid, expected_window_id, response)
        }
        [_, helper, operation, window_id, capture, runtime_contract, response]
            if helper == "observer-helper" && operation == "capture" =>
        {
            observer_helper_capture(window_id, capture, runtime_contract, response)
        }
        [_, command, executable, content, script, evidence, executable_length, executable_sha256, runtime_contract, acceptance_policy, linked_build_proof, linked_build_member_limit]
            if command == "run" =>
        {
            run_command(RunCommandArguments {
                executable,
                content,
                script,
                evidence,
                executable_length,
                executable_sha256,
                runtime_contract,
                acceptance_policy,
                linked_build_proof,
                linked_build_member_limit,
            })
        }
        #[cfg(target_os = "linux")]
        [_, command, route, output, runtime_contract] if command == "prepare-x11" => {
            prepare_x11(route, output, runtime_contract)
        }
        #[cfg(target_os = "linux")]
        [_, command, executable, sha256, content, config_dir, root] if command == "run-x11" => {
            run_x11(executable, sha256, content, config_dir, root)
        }
        [_, command, manifest] if command == "validate-internal-consistency" => {
            validate_internal_consistency(manifest)
        }
        _ => Err(concat!(
            "usage: uqm-native-acceptance <run EXECUTABLE CONTENT SCRIPT EVIDENCE_ROOT EXECUTABLE_LENGTH EXECUTABLE_SHA256 RUNTIME_CONTRACT ACCEPTANCE_POLICY LINKED_BUILD_PROOF LINKED_BUILD_MEMBER_LIMIT",
            "|prepare-x11 ROUTE ROOT RUNTIME_CONTRACT|run-x11 EXECUTABLE SHA256 CONTENT CONFIG_DIR ROOT (Linux only)",
            "|validate-internal-consistency MANIFEST>"
        )
        .to_string()),
    }
}

fn observer_helper_observe(
    pid: &str,
    expected_window_id: &str,
    response: &str,
) -> Result<(), String> {
    let pid = pid
        .parse::<u32>()
        .map_err(|error| format!("parse observer target PID: {error}"))?;
    let expected_window_id = match expected_window_id {
        "any" => None,
        value => Some(
            value
                .parse::<u64>()
                .map_err(|error| format!("parse expected native window identity: {error}"))?,
        ),
    };
    write_observer_helper_response(
        Path::new(response),
        NativeObserverHelperResult::Observed(observe_native_window(pid, expected_window_id)),
    )
}

fn observer_helper_capture(
    window_id: &str,
    capture: &str,
    runtime_contract: &str,
    response: &str,
) -> Result<(), String> {
    let window_id = window_id
        .parse::<u64>()
        .map_err(|error| format!("parse capture window identity: {error}"))?;
    let runtime_contract: NativeWindowRuntimeContract = serde_json::from_str(runtime_contract)
        .map_err(|error| format!("parse native capture runtime contract: {error}"))?;
    if !runtime_contract.has_valid_deadline_order() {
        return Err("native capture runtime contract has invalid deadline order".to_string());
    }
    write_observer_helper_response(
        Path::new(response),
        NativeObserverHelperResult::Captured(capture_native_window(
            window_id,
            Path::new(capture),
            runtime_contract,
        )),
    )
}

#[derive(Clone, Copy)]
struct RunCommandArguments<'a> {
    executable: &'a str,
    content: &'a str,
    script: &'a str,
    evidence: &'a str,
    executable_length: &'a str,
    executable_sha256: &'a str,
    runtime_contract: &'a str,
    acceptance_policy: &'a str,
    linked_build_proof: &'a str,
    linked_build_member_limit: &'a str,
}

fn run_command(arguments: RunCommandArguments<'_>) -> Result<(), String> {
    let RunCommandArguments {
        executable,
        content,
        script,
        evidence,
        executable_length,
        executable_sha256,
        runtime_contract,
        acceptance_policy,
        linked_build_proof,
        linked_build_member_limit,
    } = arguments;
    let executable_length = executable_length
        .parse::<u64>()
        .map_err(|error| format!("parse expected executable length: {error}"))?;
    let linked_build_member_limit = linked_build_member_limit
        .parse::<u64>()
        .map_err(|error| format!("parse linked-build member limit: {error}"))?;
    if linked_build_member_limit == 0 {
        return Err("linked-build member limit must be nonzero".to_string());
    }
    let runtime_contract: NativeWindowRuntimeContract = serde_json::from_str(runtime_contract)
        .map_err(|error| format!("parse native runtime contract: {error}"))?;
    runtime_contract.validate()?;
    let acceptance_policy: NativeAcceptancePolicy = serde_json::from_str(acceptance_policy)
        .map_err(|error| format!("parse native acceptance policy: {error}"))?;
    if !acceptance_policy.is_valid() {
        return Err("native acceptance policy is invalid".to_string());
    }
    let evidence_root = Path::new(evidence);
    run(RunInputs {
        executable: Path::new(executable),
        content: Path::new(content),
        script: Path::new(script),
        root: evidence_root,
        expected_executable_length: executable_length,
        expected_executable_sha256: executable_sha256,
        runtime_contract,
        acceptance_policy,
        linked_build_proof: Path::new(linked_build_proof),
        linked_build_member_limit,
    })?;
    println!("{}", evidence_root.join("native-acceptance.json").display());
    Ok(())
}

#[cfg(target_os = "linux")]
fn prepare_x11(route: &str, output: &str, runtime_contract: &str) -> Result<(), String> {
    let runtime_contract = serde_json::from_str(runtime_contract)
        .map_err(|error| format!("parse X11 runtime contract: {error}"))?;
    let config = super::x11_setup::prepare(Path::new(route), Path::new(output), runtime_contract)?;
    println!("{}", config.display());
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_x11(
    executable: &str,
    sha256: &str,
    content: &str,
    config_dir: &str,
    root: &str,
) -> Result<(), String> {
    let launch = super::x11_launch::PreparedLaunch::admit(super::x11_launch::RunInputs {
        executable: Path::new(executable),
        expected_sha256: sha256,
        content: Path::new(content),
        config_dir: Path::new(config_dir),
        root: Path::new(root),
    })?;
    launch.run_with(|child, outer_deadline| {
        super::x11_supervise::supervise(
            child,
            super::x11_supervise::SuperviseInputs {
                plan: &launch.plan,
                config: &launch.config,
                automation: &launch.automation,
                receipts: &launch.receipts,
                trace_limit: launch.config.runtime_contract.inventory_limits.member_bytes,
                outer_deadline,
            },
        )
    })?;
    println!("{}", Path::new(root).join("x11-exit.json").display());
    Ok(())
}

fn validate_internal_consistency(manifest: &str) -> Result<(), String> {
    let path = Path::new(manifest);
    let root = path
        .parent()
        .ok_or_else(|| "manifest has no parent directory".to_string())?;
    let bytes = read_regular_file_nofollow_bounded(path, MAX_NATIVE_MANIFEST_BYTES)?;
    let manifest: NativeAcceptanceManifest =
        serde_json::from_slice(&bytes).map_err(|error| format!("parse manifest: {error}"))?;
    validate_native_acceptance_bundle(root, &manifest)
        .map_err(|error| format!("validate manifest: {error:?}"))
}
