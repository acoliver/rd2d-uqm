//! The receipt that ties the retained executable to one Cargo build.

use super::files::{is_lower_hex, is_normalized_absolute_path};
use super::retained::validate_retained_input;
use super::{
    retained, NativeAcceptanceManifest, NativeLinkedBuildReceipt, NativeWindowProofError,
    NATIVE_LINKED_BUILD_RECEIPT_SCHEMA,
};
use std::collections::BTreeSet;
use std::path::Path;

/// Select the same dependency features as xtask, but build only the game binary.
pub const NATIVE_LINKED_BUILD_ARGUMENTS: [&str; 12] = [
    "build",
    "--locked",
    "--manifest-path",
    "rust/Cargo.toml",
    "--workspace",
    "--release",
    "--no-default-features",
    "--features",
    "audio_heart,debug-process",
    "--bin",
    "uqm",
    "--message-format=json-render-diagnostics",
];

pub(in crate::automation) fn native_linked_build_arguments_match(arguments: &[String]) -> bool {
    let required = NATIVE_LINKED_BUILD_ARGUMENTS;
    // Standalone game builds in retained receipts used the same target and
    // features before native runs selected the workspace dependency graph.
    let standalone: Vec<_> = required
        .iter()
        .copied()
        .filter(|argument| *argument != "--workspace")
        .collect();
    [required.as_slice(), standalone.as_slice()]
        .iter()
        .any(|expected| {
            arguments == *expected
                || (arguments.len() == expected.len() + 2
                    && arguments[..expected.len()] == **expected
                    && arguments[expected.len()] == "--target-dir"
                    && is_normalized_absolute_path(&arguments[expected.len() + 1]))
        })
}

pub(super) fn validate_linked_build_receipt_bundle(
    root: &Path,
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    let limit = manifest.runtime_contract.inventory_limits.member_bytes;
    let receipt_input = manifest
        .retained_files
        .iter()
        .find(|input| input.relative_path == "inputs/linked-build/linked-build-receipt.json")
        .ok_or(NativeWindowProofError::Receipt)?;
    let receipt_bytes = validate_retained_input(root, receipt_input, limit)?;
    let receipt: NativeLinkedBuildReceipt =
        serde_json::from_slice(&receipt_bytes).map_err(|_| NativeWindowProofError::Receipt)?;
    if receipt.schema != NATIVE_LINKED_BUILD_RECEIPT_SCHEMA
        || !is_lower_hex(&receipt.source_sha, 40)
        || receipt.feature != "audio_heart,debug-process"
        || receipt.executable != manifest.executable
        || receipt
            .cargo_command
            .first()
            .is_none_or(|path| !is_normalized_absolute_path(path))
        || !is_normalized_absolute_path(&receipt.cargo_executable_path)
        || !is_normalized_absolute_path(&receipt.cargo_rust_archive_path)
        || !is_normalized_absolute_path(&receipt.cargo_out_dir)
    {
        return Err(NativeWindowProofError::Receipt);
    }
    let arguments = receipt
        .cargo_command
        .get(1..)
        .ok_or(NativeWindowProofError::Receipt)?;
    if !native_linked_build_arguments_match(arguments) {
        return Err(NativeWindowProofError::Receipt);
    }
    let members = [
        ("inputs/uqm", &receipt.executable),
        (
            "inputs/linked-build/cargo-messages.jsonl",
            &receipt.cargo_messages,
        ),
        (
            "inputs/linked-build/rust-archive.rlib",
            &receipt.rust_archive,
        ),
        ("inputs/linked-build/Cargo.toml", &receipt.cargo_manifest),
        ("inputs/linked-build/Cargo.lock", &receipt.cargo_lock),
    ];
    for (path, expected) in members {
        if expected.relative_path != path
            || manifest
                .retained_files
                .iter()
                .find(|input| input.relative_path == path)
                != Some(expected)
        {
            return Err(NativeWindowProofError::Receipt);
        }
    }
    // Matching receipt and manifest entries does not verify the retained bytes.
    retained::verify_retained_input(root, &receipt.executable, limit)?;
    retained::verify_retained_input(root, &receipt.rust_archive, limit)?;
    let cargo_messages = validate_retained_input(root, &receipt.cargo_messages, limit)?;
    validate_linked_cargo_messages(&receipt, &cargo_messages)?;
    validate_retained_input(root, &receipt.cargo_manifest, limit)?;
    validate_retained_input(root, &receipt.cargo_lock, limit)?;
    Ok(())
}

fn validate_linked_cargo_messages(
    receipt: &NativeLinkedBuildReceipt,
    bytes: &[u8],
) -> Result<(), NativeWindowProofError> {
    let text = std::str::from_utf8(bytes).map_err(|_| NativeWindowProofError::Receipt)?;
    let messages: Vec<serde_json::Value> = text
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).map_err(|_| NativeWindowProofError::Receipt))
        .collect::<Result<_, _>>()?;
    let package_id = linked_package_id(receipt, &messages)?;
    let outputs = CargoOutputs::collect(&messages, &package_id);
    if outputs.executables != BTreeSet::from([receipt.cargo_executable_path.clone()])
        || outputs.rust_archives != BTreeSet::from([receipt.cargo_rust_archive_path.clone()])
        || outputs.out_dirs != BTreeSet::from([receipt.cargo_out_dir.clone()])
        || outputs.build_finished != [true]
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

fn linked_package_id(
    receipt: &NativeLinkedBuildReceipt,
    messages: &[serde_json::Value],
) -> Result<String, NativeWindowProofError> {
    let package_ids: BTreeSet<_> = messages
        .iter()
        .filter(|message| {
            message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "uqm"
                && cargo_target_has_kind(message, "bin")
                && message["executable"].as_str() == Some(receipt.cargo_executable_path.as_str())
        })
        .filter_map(|message| message["package_id"].as_str().map(str::to_string))
        .collect();
    let mut package_ids = package_ids.into_iter();
    let (Some(package_id), None) = (package_ids.next(), package_ids.next()) else {
        return Err(NativeWindowProofError::Receipt);
    };
    Ok(package_id)
}

#[derive(Default)]
struct CargoOutputs {
    executables: BTreeSet<String>,
    rust_archives: BTreeSet<String>,
    out_dirs: BTreeSet<String>,
    build_finished: Vec<bool>,
}

impl CargoOutputs {
    fn collect(messages: &[serde_json::Value], package_id: &str) -> Self {
        let build_package = package_id.replace("#uqm@", "/crates/platform#uqm-platform@");
        let mut outputs = Self::default();
        for message in messages {
            match message["reason"].as_str() {
                Some("compiler-artifact")
                    if message["package_id"].as_str() == Some(package_id)
                        && message["target"]["name"] == "uqm"
                        && cargo_target_has_kind(message, "bin") =>
                {
                    if let Some(path) = message["executable"].as_str() {
                        outputs.executables.insert(path.to_string());
                    }
                }
                Some("compiler-artifact")
                    if message["package_id"].as_str() == Some(package_id)
                        && message["target"]["name"] == "uqm_rust"
                        && cargo_target_has_kind(message, "rlib") =>
                {
                    outputs.rust_archives.extend(uqm_rust_archives(message));
                }
                Some("build-script-executed")
                    if message["package_id"].as_str() == Some(build_package.as_str()) =>
                {
                    if let Some(path) = message["out_dir"].as_str() {
                        outputs.out_dirs.insert(path.to_string());
                    }
                }
                Some("build-finished") => outputs.build_finished.push(message["success"] == true),
                _ => {}
            }
        }
        outputs
    }
}

fn uqm_rust_archives(message: &serde_json::Value) -> Vec<String> {
    let mut archives = Vec::new();
    for path in message["filenames"].as_array().into_iter().flatten() {
        let Some(path) = path.as_str() else { continue };
        let filename = Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if filename.starts_with("libuqm_rust-") && filename.ends_with(".rlib") {
            archives.push(path.to_string());
        }
    }
    archives
}

fn cargo_target_has_kind(message: &serde_json::Value, expected: &str) -> bool {
    message["target"]["kind"]
        .as_array()
        .is_some_and(|kinds| kinds.iter().any(|kind| kind == expected))
}
