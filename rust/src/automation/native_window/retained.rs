//! A retained input is trusted only after its bytes match the bound digest.
use super::super::native_checkpoint::NativeCheckpointPlan;
use super::files::{
    digest_exact_bounded, is_lower_hex, is_normal_relative_path,
    read_relative_regular_nofollow_bounded,
};
use super::{
    NativeAcceptanceManifest, NativeProcessIdentity, NativeRetainedInput, NativeWindowProofError,
    NATIVE_WINDOW_STATE_SCHEMA,
};
use crate::automation::script::{parse_script, validate_script};
use sha2::{Digest, Sha256};
#[cfg(not(unix))]
use std::fs;
#[cfg(not(unix))]
use std::path::Component;
use std::path::{Path, PathBuf};

pub(super) fn verify_retained_input(
    root: &Path,
    input: &NativeRetainedInput,
    maximum_byte_length: u64,
) -> Result<(), NativeWindowProofError> {
    validate_retained_input_identity(input, maximum_byte_length)?;
    let relative = Path::new(&input.relative_path);
    #[cfg(unix)]
    if relative.starts_with("inputs") {
        if let Some(shared) = super::super::native_artifacts::SharedInputs::open(root, 1024 * 1024)
            .map_err(|_| NativeWindowProofError::Receipt)?
        {
            if let Some(member) = shared.members.get(&input.relative_path) {
                if member.byte_length != input.byte_length || member.sha256 != input.sha256 {
                    return Err(NativeWindowProofError::Receipt);
                }
                return shared
                    .verify_member(root, &input.relative_path, maximum_byte_length)
                    .map_err(|_| NativeWindowProofError::Receipt);
            }
        }
    }
    #[cfg(unix)]
    let file = super::super::artifact::ArtifactDirectory::open(root)
        .and_then(|directory| directory.open_member(relative));
    #[cfg(not(unix))]
    let file = super::files::open_physical_relative_nofollow(root, relative, input.byte_length)
        .map(|(file, _)| file);
    let mut file = file.map_err(|_| NativeWindowProofError::Receipt)?;
    let metadata = file
        .metadata()
        .map_err(|_| NativeWindowProofError::Receipt)?;
    if !metadata.is_file()
        || metadata.len() != input.byte_length
        || digest_exact_bounded(&mut file, input.byte_length, maximum_byte_length)? != input.sha256
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

pub(super) fn verify_retained_executable(
    root: &Path,
    input: &NativeRetainedInput,
    process: &NativeProcessIdentity,
    limit: u64,
) -> Result<(), NativeWindowProofError> {
    verify_retained_input(root, input, limit)?;
    if input.sha256 != process.executable_sha256 {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

pub(super) fn validate_checkpoint_plan(
    source: &[u8],
    manifest: &NativeAcceptanceManifest,
) -> Result<(), NativeWindowProofError> {
    let path = &manifest.script.relative_path;
    let document = parse_script(source, path).map_err(|_| NativeWindowProofError::Receipt)?;
    let script = validate_script(document, path).map_err(|_| NativeWindowProofError::Receipt)?;
    let mut plan = NativeCheckpointPlan::derive(source, &script)
        .map_err(|_| NativeWindowProofError::Receipt)?;
    // Before explicit obligations, this script name selected the linked floors.
    // Replay that contract only for historical publication histories.
    if script.native_obligation.is_none()
        && manifest
            .publications
            .iter()
            .all(|publication| publication.state.schema == NATIVE_WINDOW_STATE_SCHEMA)
    {
        plan.linked_floors = script.name() == "linked-playable-v1";
    }
    if manifest.window.checkpoint_plan.as_ref() != Some(&plan) {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

fn validate_retained_input_identity(
    input: &NativeRetainedInput,
    maximum_byte_length: u64,
) -> Result<(), NativeWindowProofError> {
    if !is_normal_relative_path(&input.relative_path)
        || input.byte_length == 0
        || input.byte_length > maximum_byte_length
        || !is_lower_hex(&input.sha256, 64)
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(())
}

pub(super) fn validate_retained_input(
    root: &Path,
    input: &NativeRetainedInput,
    maximum_byte_length: u64,
) -> Result<Vec<u8>, NativeWindowProofError> {
    validate_retained_input_identity(input, maximum_byte_length)?;
    let relative = Path::new(&input.relative_path);
    #[cfg(not(unix))]
    {
        let mut current = root.to_path_buf();
        let component_count = relative.components().count();
        for (position, component) in relative.components().enumerate() {
            let Component::Normal(name) = component else {
                return Err(NativeWindowProofError::Receipt);
            };
            current.push(name);
            let metadata =
                fs::symlink_metadata(&current).map_err(|_| NativeWindowProofError::Receipt)?;
            if metadata.file_type().is_symlink()
                || (position + 1 == component_count && !metadata.is_file())
                || (position + 1 < component_count && !metadata.is_dir())
            {
                return Err(NativeWindowProofError::Receipt);
            }
        }
    }
    let bytes = read_relative_regular_nofollow_bounded(root, relative, input.byte_length)
        .map_err(|_| NativeWindowProofError::Receipt)?;
    if bytes.len() as u64 != input.byte_length
        || format!("{:x}", Sha256::digest(&bytes)) != input.sha256
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(bytes)
}

pub(super) fn validate_retained_addons(
    root: &Path,
    command: &[String],
    retained: &[NativeRetainedInput],
    limit: u64,
) -> Result<(), NativeWindowProofError> {
    let addons = super::super::native_addons::command_addons(command)
        .map_err(|_| NativeWindowProofError::Receipt)?;
    let expected = super::super::native_addons::members(&addons)
        .map_err(|_| NativeWindowProofError::Receipt)?;
    let actual: Vec<_> = retained
        .iter()
        .filter(|file| file.relative_path.starts_with("inputs/content/addons/"))
        .collect();
    if actual.len() != expected.len() || expected.iter().any(|file| !actual.contains(&file)) {
        return Err(NativeWindowProofError::Receipt);
    }
    for member in expected {
        validate_retained_input(root, &member, limit)?;
    }
    Ok(())
}

pub(super) fn retained_content_root(
    root: &Path,
    content_package: &NativeRetainedInput,
    retained_files: &[NativeRetainedInput],
    maximum_byte_length: u64,
) -> Result<PathBuf, NativeWindowProofError> {
    let package_path = Path::new(&content_package.relative_path);
    let packages = package_path
        .parent()
        .filter(|path| path.file_name().is_some_and(|name| name == "packages"))
        .ok_or(NativeWindowProofError::Receipt)?;
    let content_root = packages.parent().ok_or(NativeWindowProofError::Receipt)?;
    let filename = package_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(NativeWindowProofError::Receipt)?;
    let version = filename
        .strip_prefix("uqm-")
        .and_then(|value| value.strip_suffix("-content.uqm"))
        .filter(|value| {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'.')
        })
        .ok_or(NativeWindowProofError::Receipt)?;
    let version_path = content_root.join("version");
    let version_path = version_path
        .to_str()
        .ok_or(NativeWindowProofError::Receipt)?;
    let version_input = retained_files
        .iter()
        .find(|input| input.relative_path == version_path)
        .ok_or(NativeWindowProofError::Receipt)?;
    if validate_retained_input(root, version_input, maximum_byte_length)?
        != format!("{version}\n").as_bytes()
    {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(content_root.to_path_buf())
}
