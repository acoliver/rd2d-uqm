use super::*;

pub(super) fn validate_shared_linked_build(
    root: &Path,
    shared: &crate::automation::native_artifacts::SharedInputs,
    executable: &NativeRetainedInput,
    limit: u64,
) -> Result<(), String> {
    let read = |name: &str| shared.read(root, &format!("inputs/linked-build/{name}"), limit);
    let receipt: NativeLinkedBuildReceipt =
        serde_json::from_slice(&read("linked-build-receipt.json")?)
            .map_err(|error| error.to_string())?;
    validate_linked_build_receipt(&receipt, executable)?;
    validate_linked_build_cargo_messages(&receipt, &read("cargo-messages.jsonl")?)?;
    for expected in [
        &receipt.cargo_messages,
        &receipt.rust_archive,
        &receipt.cargo_manifest,
        &receipt.cargo_lock,
    ] {
        let bytes = shared.read(root, &expected.relative_path, limit)?;
        if bytes.len() as u64 != expected.byte_length || sha256_hex(&bytes) != expected.sha256 {
            return Err("shared linked-build member differs from exact build receipt".into());
        }
    }
    Ok(())
}

pub(super) fn retain_linked_build_proof(
    source_root: &Path,
    destination_root: &Path,
    executable: &NativeRetainedInput,
    member_limit: u64,
) -> Result<(), String> {
    let receipt_path = source_root.join("linked-build-receipt.json");
    let receipt_bytes = read_bounded_regular(&receipt_path, member_limit)
        .map_err(|error| format!("read linked-build receipt: {error:?}"))?;
    let receipt: NativeLinkedBuildReceipt = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("parse linked-build receipt: {error}"))?;
    validate_linked_build_receipt(&receipt, executable)?;
    let cargo_messages =
        read_bounded_regular(&source_root.join("cargo-messages.jsonl"), member_limit)
            .map_err(|error| format!("read linked-build Cargo messages: {error:?}"))?;
    validate_linked_build_cargo_messages(&receipt, &cargo_messages)?;
    let members = [
        ("cargo-messages.jsonl", &receipt.cargo_messages),
        ("rust-archive.rlib", &receipt.rust_archive),
        ("Cargo.toml", &receipt.cargo_manifest),
        ("Cargo.lock", &receipt.cargo_lock),
    ];
    let mut retained = Vec::new();
    let retention = (|| -> Result<(), String> {
        for (filename, expected) in members {
            if expected.byte_length > member_limit {
                return Err(format!(
                    "linked-build member {filename} exceeds authority limit"
                ));
            }
            let source = source_root.join(filename);
            let destination = destination_root.join(filename);
            copy_regular_bounded(&source, &destination, member_limit)?;
            retained.push(destination.clone());
            validate_linked_build_member(&destination, expected)?;
        }
        let retained_receipt = destination_root.join("linked-build-receipt.json");
        write_bytes_atomic_noclobber(&retained_receipt, &receipt_bytes)?;
        retained.push(retained_receipt);
        Ok(())
    })();
    if let Err(error) = retention {
        let cleanup_errors: Vec<_> = retained
            .iter()
            .rev()
            .filter_map(|path| {
                fs::remove_file(path)
                    .err()
                    .map(|cleanup| format!("{}: {cleanup}", path.display()))
            })
            .collect();
        return if cleanup_errors.is_empty() {
            Err(error)
        } else {
            Err(format!(
                "{error}; linked-build retention cleanup failed: {}",
                cleanup_errors.join(", ")
            ))
        };
    }
    Ok(())
}

pub(super) fn validate_linked_build_receipt(
    receipt: &NativeLinkedBuildReceipt,
    executable: &NativeRetainedInput,
) -> Result<(), String> {
    if receipt.schema != NATIVE_LINKED_BUILD_RECEIPT_SCHEMA
        || receipt.source_sha.len() != 40
        || !receipt
            .source_sha
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || receipt.feature != "audio_heart,debug-process"
        || receipt.executable != *executable
        || !Path::new(&receipt.cargo_executable_path).is_absolute()
        || !Path::new(&receipt.cargo_rust_archive_path).is_absolute()
        || !Path::new(&receipt.cargo_out_dir).is_absolute()
    {
        return Err("linked-build receipt contract or executable identity differs".to_string());
    }
    let arguments = receipt
        .cargo_command
        .get(1..)
        .ok_or_else(|| "linked-build Cargo command is empty".to_string())?;
    if !crate::automation::native_window::native_linked_build_arguments_match(arguments) {
        return Err("linked-build Cargo command is not the strict linked-test build".to_string());
    }
    let expected_paths = [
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
    if expected_paths
        .into_iter()
        .any(|(path, input)| input.relative_path != path || !valid_sha256(&input.sha256))
    {
        return Err("linked-build receipt has an invalid retained member identity".to_string());
    }
    Ok(())
}

pub(super) fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn unique_uqm_package(
    receipt: &NativeLinkedBuildReceipt,
    messages: &[serde_json::Value],
) -> Result<String, String> {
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
    match (package_ids.next(), package_ids.next()) {
        (Some(package_id), None) => Ok(package_id),
        _ => Err("linked-build Cargo capture has no unique UQM package identity".to_string()),
    }
}

fn is_target(message: &serde_json::Value, package_id: &str, name: &str, kind: &str) -> bool {
    message["package_id"].as_str() == Some(package_id)
        && message["target"]["name"] == name
        && cargo_target_has_kind(message, kind)
}

/// The `libuqm_rust-*.rlib` files a compiler message lists.
fn uqm_rust_archives(message: &serde_json::Value) -> impl Iterator<Item = String> + '_ {
    message["filenames"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter(|path| {
            let filename = Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            filename.starts_with("libuqm_rust-") && filename.ends_with(".rlib")
        })
        .map(str::to_string)
}

pub(super) fn validate_linked_build_cargo_messages(
    receipt: &NativeLinkedBuildReceipt,
    bytes: &[u8],
) -> Result<(), String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| format!("linked-build Cargo messages are not UTF-8: {error}"))?;
    let messages: Vec<serde_json::Value> = text
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .map_err(|error| format!("invalid linked-build Cargo message: {error}"))
        })
        .collect::<Result<_, _>>()?;
    let package_id = unique_uqm_package(receipt, &messages)?;
    // The SDL probe build script whose OUT_DIR the receipt records is uqm-platform's.
    let build_package = package_id.replace("#uqm@", "/crates/platform#uqm-platform@");
    let mut executables = std::collections::BTreeSet::new();
    let mut rust_archives = std::collections::BTreeSet::new();
    let mut out_dirs = std::collections::BTreeSet::new();
    let mut build_finished = Vec::new();
    for message in &messages {
        match message["reason"].as_str() {
            Some("compiler-artifact") if is_target(message, &package_id, "uqm", "bin") => {
                executables.extend(message["executable"].as_str().map(str::to_string));
            }
            Some("compiler-artifact") if is_target(message, &package_id, "uqm_rust", "rlib") => {
                rust_archives.extend(uqm_rust_archives(message));
            }
            Some("build-script-executed")
                if message["package_id"].as_str() == Some(build_package.as_str()) =>
            {
                if let Some(path) = message["out_dir"].as_str() {
                    out_dirs.insert(path.to_string());
                }
            }
            Some("build-finished") => build_finished.push(message["success"] == true),
            _ => {}
        }
    }
    if executables != BTreeSet::from([receipt.cargo_executable_path.clone()])
        || rust_archives != BTreeSet::from([receipt.cargo_rust_archive_path.clone()])
        || out_dirs != BTreeSet::from([receipt.cargo_out_dir.clone()])
        || build_finished != [true]
    {
        return Err("linked-build Cargo capture differs from the receipt".to_string());
    }
    Ok(())
}

pub(super) fn cargo_target_has_kind(message: &serde_json::Value, expected: &str) -> bool {
    message["target"]["kind"]
        .as_array()
        .is_some_and(|kinds| kinds.iter().any(|kind| kind == expected))
}

pub(super) fn validate_linked_build_member(
    path: &Path,
    expected: &NativeRetainedInput,
) -> Result<(), String> {
    let (byte_length, sha256) = regular_file_identity(path)?;
    if byte_length != expected.byte_length || sha256 != expected.sha256 {
        return Err(format!(
            "retained linked-build member {} differs from its receipt",
            path.display()
        ));
    }
    Ok(())
}
