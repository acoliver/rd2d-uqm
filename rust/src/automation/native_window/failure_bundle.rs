//! Checks the bundles a failed run leaves behind.

use super::acceptance::acceptance_environment_is_valid;
use super::config_snapshots::{validate_config_snapshots, validate_retained_native_config};
use super::files::is_lower_hex;
use super::inventory::native_acceptance_failure_inventory;
use super::proof::validate_process;
use super::retained::{retained_content_root, validate_retained_addons, validate_retained_input};
use super::{
    provenance, retained, NativeAcceptanceFailureContract, NativeAcceptanceFailureManifest,
    NativeAcceptanceSetupFailureManifest, NativeWindowProofError, NATIVE_ACCEPTANCE_FAILURE_SCHEMA,
    NATIVE_ACCEPTANCE_SETUP_FAILURE_SCHEMA,
};
use std::path::Path;

fn validate_native_acceptance_failure_provenance(
    root: &Path,
    manifest: &NativeAcceptanceFailureManifest,
) -> Result<(), NativeWindowProofError> {
    let maximum_byte_length = manifest.runtime_contract.inventory_limits.member_bytes;
    let command = &manifest.command;
    if super::super::native_addons::command_addons(command).is_err()
        || command[0].ends_with("/cargo")
        || command[0].ends_with("/sh")
        || command[0].ends_with("/bash")
        || !acceptance_environment_is_valid(&manifest.environment)
    {
        return Err(NativeWindowProofError::Receipt);
    }
    let actual_retained_files =
        native_acceptance_failure_inventory(root, manifest.runtime_contract.inventory_limits)?;
    if actual_retained_files.is_empty() || manifest.retained_files != actual_retained_files {
        return Err(NativeWindowProofError::Receipt);
    }
    validate_retained_native_config(
        root,
        &manifest.retained_files,
        &manifest.child.process,
        None,
        manifest.runtime_contract,
        manifest.acceptance_policy,
    )?;
    retained::verify_retained_executable(
        root,
        &manifest.executable,
        &manifest.child.process,
        maximum_byte_length,
    )?;
    let script_bytes = validate_retained_input(root, &manifest.script, maximum_byte_length)?;
    retained::verify_retained_input(root, &manifest.content_package, maximum_byte_length)?;
    validate_retained_addons(
        root,
        &manifest.command,
        &manifest.retained_files,
        maximum_byte_length,
    )?;
    let document =
        crate::automation::script::parse_script(&script_bytes, &manifest.script.relative_path)
            .map_err(|_| NativeWindowProofError::Receipt)?;
    crate::automation::script::validate_script(document, &manifest.script.relative_path)
        .map_err(|_| NativeWindowProofError::Receipt)?;
    let content_parent = retained_content_root(
        root,
        &manifest.content_package,
        &manifest.retained_files,
        maximum_byte_length,
    )?;
    provenance::validate_command_paths(
        command,
        &manifest.executable,
        &manifest.script,
        &content_parent,
    )
}

pub fn validate_native_acceptance_setup_failure_bundle(
    root: &Path,
    manifest: &NativeAcceptanceSetupFailureManifest,
) -> Result<(), NativeWindowProofError> {
    if manifest.schema != NATIVE_ACCEPTANCE_SETUP_FAILURE_SCHEMA
        || manifest.passed
        || manifest.command.is_empty()
        || manifest.expected_executable_byte_length == 0
        || !is_lower_hex(&manifest.expected_executable_sha256, 64)
        || !manifest.runtime_contract.has_valid_deadline_order()
        || !manifest.acceptance_policy.is_valid()
        || manifest.error.trim().is_empty()
    {
        return Err(NativeWindowProofError::Receipt);
    }
    let retained =
        native_acceptance_failure_inventory(root, manifest.runtime_contract.inventory_limits)?;
    if retained != manifest.retained_files {
        return Err(NativeWindowProofError::Receipt);
    }
    validate_config_snapshots(root, manifest.runtime_contract.inventory_limits, false)
}

pub fn validate_native_acceptance_failure_bundle(
    root: &Path,
    manifest: &NativeAcceptanceFailureManifest,
) -> Result<(), NativeWindowProofError> {
    let child_terminal = matches!(
        (manifest.child.exit_code, manifest.child.signal),
        (Some(0..=255), None) | (None, Some(1..=i32::MAX))
    );
    let outcome_matches_contract = match manifest.failure_contract {
        NativeAcceptanceFailureContract::ChildExit => matches!(
            (manifest.child.exit_code, manifest.child.signal),
            (Some(1..=255), None) | (None, Some(1..=i32::MAX))
        ),
        NativeAcceptanceFailureContract::Observer
        | NativeAcceptanceFailureContract::ChildSupervision => child_terminal,
        NativeAcceptanceFailureContract::ConfigCleanup
        | NativeAcceptanceFailureContract::MaterializedContentCleanup
        | NativeAcceptanceFailureContract::Semantic => {
            manifest.child.exit_code == Some(0)
                && manifest.child.signal.is_none()
                && !manifest.child.term_sent
                && !manifest.child.kill_sent
        }
    };
    let config_cleanup_is_truthful = manifest.child.config_root_removed
        || (manifest.failure_contract == NativeAcceptanceFailureContract::ConfigCleanup
            && manifest
                .retained_files
                .iter()
                .any(|file| file.relative_path.starts_with("config/")));
    let content_cleanup_is_truthful = manifest.child.materialized_content_removed
        || manifest.failure_contract == NativeAcceptanceFailureContract::MaterializedContentCleanup;
    if manifest.schema != NATIVE_ACCEPTANCE_FAILURE_SCHEMA
        || manifest.passed
        || !outcome_matches_contract
        || manifest.error.is_empty()
        || !child_terminal
        || !manifest.child.output_drained
        || !manifest.child.initial_process_group_empty
        || !config_cleanup_is_truthful
        || !content_cleanup_is_truthful
        || !manifest.runtime_contract.has_valid_deadline_order()
        || !manifest.acceptance_policy.is_valid()
        || validate_process(&manifest.child.process).is_err()
    {
        return Err(NativeWindowProofError::Receipt);
    }
    validate_config_snapshots(root, manifest.runtime_contract.inventory_limits, false)?;
    if manifest.child.config_root_removed
        && !matches!(root.join("config").symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
    {
        return Err(NativeWindowProofError::Receipt);
    }
    validate_native_acceptance_failure_provenance(root, manifest)
}
