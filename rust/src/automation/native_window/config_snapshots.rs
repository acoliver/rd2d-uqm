//! Checks the configuration files a run retains.

use super::files::read_relative_regular_nofollow_bounded;
use super::inventory::native_artifact_inventory;
use super::retained::validate_retained_input;
use super::{
    NativeAcceptancePolicy, NativeInventoryLimits, NativeProcessIdentity, NativeRetainedInput,
    NativeWindowBounds, NativeWindowConfigFile, NativeWindowProofError,
    NativeWindowRuntimeContract, NATIVE_WINDOW_CONFIG_SCHEMA,
};
use serde::Deserialize;
use std::path::Path;

pub(super) fn validate_retained_native_config(
    root: &Path,
    retained_files: &[NativeRetainedInput],
    process: &NativeProcessIdentity,
    expected_bounds: Option<NativeWindowBounds>,
    runtime_contract: NativeWindowRuntimeContract,
    acceptance_policy: NativeAcceptancePolicy,
) -> Result<(), NativeWindowProofError> {
    let input = retained_files
        .iter()
        .find(|input| input.relative_path == "native-window-proof.json")
        .ok_or(NativeWindowProofError::Receipt)?;
    let bytes =
        validate_retained_input(root, input, runtime_contract.inventory_limits.member_bytes)?;
    let config: NativeWindowConfigFile =
        serde_json::from_slice(&bytes).map_err(|_| NativeWindowProofError::Receipt)?;
    if config.schema != NATIVE_WINDOW_CONFIG_SCHEMA
        || config.nonce != process.nonce
        || expected_bounds.is_some_and(|bounds| config.client_bounds != bounds)
        || config.runtime_contract != runtime_contract
        || config.acceptance_policy != acceptance_policy
        || !config.runtime_contract.has_valid_deadline_order()
        || !config.acceptance_policy.is_valid()
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeConfigSnapshot {
    schema: String,
    files: Vec<NativeRetainedInput>,
}

pub(super) fn validate_config_snapshots(
    root: &Path,
    limits: NativeInventoryLimits,
    required: bool,
) -> Result<(), NativeWindowProofError> {
    let read = |name: &str| -> Result<Option<NativeConfigSnapshot>, NativeWindowProofError> {
        match read_relative_regular_nofollow_bounded(root, Path::new(name), 1024 * 1024) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| NativeWindowProofError::Receipt),
            Err(error) if !required && error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(NativeWindowProofError::Receipt),
        }
    };
    if let Some(initial) = read("config-initial.json")? {
        if initial.schema != "uqm-native-initial-config-v1" || !initial.files.is_empty() {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    if let Some(final_config) = read("config-final.json")? {
        let files = match root.join("config-final").symlink_metadata() {
            Ok(_) => native_artifact_inventory(&root.join("config-final"), limits)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(NativeWindowProofError::Receipt),
        };
        if final_config.schema != "uqm-native-final-config-v1" || final_config.files != files {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    Ok(())
}

pub(super) fn validate_config_lifecycle(
    root: &Path,
    limits: NativeInventoryLimits,
) -> Result<(), NativeWindowProofError> {
    validate_config_snapshots(root, limits, true)?;
    for name in ["config", "runtime-automation"] {
        if !matches!(root.join(name).symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    Ok(())
}
