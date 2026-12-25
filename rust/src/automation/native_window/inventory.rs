//! Bounded inventories of the files a bundle retains.

#[cfg(unix)]
use super::files::digest_exact_bounded;
use super::files::is_normal_relative_path;
#[cfg(not(unix))]
use super::files::read_relative_regular_nofollow_bounded;
use super::{NativeInventoryLimits, NativeRetainedInput, NativeWindowProofError};
#[cfg(not(unix))]
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use uqm_platform::os as sys;

struct NativeInventoryBudget {
    limits: NativeInventoryLimits,
    entries: u32,
    bytes: u64,
    path_bytes: u64,
}

impl NativeInventoryBudget {
    pub(super) fn new(limits: NativeInventoryLimits) -> Result<Self, NativeWindowProofError> {
        if !limits.is_valid() {
            return Err(NativeWindowProofError::Receipt);
        }
        Ok(Self {
            limits,
            entries: 0,
            bytes: 0,
            path_bytes: 0,
        })
    }

    pub(super) fn admit_name(&mut self, name_bytes: usize) -> Result<(), NativeWindowProofError> {
        if name_bytes > self.limits.path_bytes as usize {
            return Err(NativeWindowProofError::Receipt);
        }
        self.entries = self
            .entries
            .checked_add(1)
            .ok_or(NativeWindowProofError::Receipt)?;
        if self.entries > self.limits.member_count {
            return Err(NativeWindowProofError::Receipt);
        }
        Ok(())
    }

    pub(super) fn admit_path(&mut self, path_bytes: usize) -> Result<(), NativeWindowProofError> {
        let path_bytes = u64::try_from(path_bytes).map_err(|_| NativeWindowProofError::Receipt)?;
        if path_bytes > u64::from(self.limits.path_bytes) {
            return Err(NativeWindowProofError::Receipt);
        }
        self.path_bytes = self
            .path_bytes
            .checked_add(path_bytes)
            .ok_or(NativeWindowProofError::Receipt)?;
        if self.path_bytes > self.limits.aggregate_path_bytes {
            return Err(NativeWindowProofError::Receipt);
        }
        Ok(())
    }

    pub(super) fn admit_file(&mut self, byte_length: u64) -> Result<(), NativeWindowProofError> {
        self.bytes = self
            .bytes
            .checked_add(byte_length)
            .ok_or(NativeWindowProofError::Receipt)?;
        if byte_length > self.limits.member_bytes || self.bytes > self.limits.aggregate_bytes {
            return Err(NativeWindowProofError::Receipt);
        }
        Ok(())
    }
}

/// Inventory every physical member, including names used by acceptance envelopes.
pub fn native_artifact_inventory(
    root: &Path,
    limits: NativeInventoryLimits,
) -> Result<Vec<NativeRetainedInput>, NativeWindowProofError> {
    let mut files = Vec::new();
    collect_inventory(
        root,
        "",
        "",
        &mut files,
        &mut NativeInventoryBudget::new(limits)?,
    )?;
    files.sort();
    Ok(files)
}

pub fn native_acceptance_inventory(
    root: &Path,
    limits: NativeInventoryLimits,
) -> Result<Vec<NativeRetainedInput>, NativeWindowProofError> {
    native_acceptance_inventory_excluding(root, "native-acceptance.json", limits)
}

pub fn native_acceptance_failure_inventory(
    root: &Path,
    limits: NativeInventoryLimits,
) -> Result<Vec<NativeRetainedInput>, NativeWindowProofError> {
    native_acceptance_inventory_excluding(root, "native-acceptance-failure.json", limits)
}

fn native_acceptance_inventory_excluding(
    root: &Path,
    excluded_manifest: &str,
    limits: NativeInventoryLimits,
) -> Result<Vec<NativeRetainedInput>, NativeWindowProofError> {
    let sibling_manifest = if excluded_manifest == "native-acceptance.json" {
        "native-acceptance-failure.json"
    } else {
        "native-acceptance.json"
    };
    let mut files = Vec::new();
    let mut budget = NativeInventoryBudget::new(limits)?;
    collect_inventory(
        root,
        excluded_manifest,
        sibling_manifest,
        &mut files,
        &mut budget,
    )?;
    #[cfg(unix)]
    if let Some(shared) = super::super::native_artifacts::SharedInputs::open(root, 1024 * 1024)
        .map_err(|_| NativeWindowProofError::Receipt)?
    {
        for member in shared.inventory() {
            if let Some(physical) = files
                .iter()
                .find(|file| file.relative_path == member.relative_path)
            {
                if physical != &member {
                    return Err(NativeWindowProofError::Receipt);
                }
            } else {
                budget.admit_name(member.relative_path.len())?;
                budget.admit_path(member.relative_path.len())?;
                budget.admit_file(member.byte_length)?;
                shared
                    .verify_member(root, &member.relative_path, limits.member_bytes)
                    .map_err(|_| NativeWindowProofError::Receipt)?;
                files.push(member);
            }
        }
    }
    files.sort();
    Ok(files)
}

#[cfg(unix)]
fn open_at(directory: &fs::File, name: &std::ffi::OsStr) -> std::io::Result<fs::File> {
    use std::{ffi::CString, os::fd::AsFd as _, os::unix::ffi::OsStrExt as _};

    let name = CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path contains NUL"))?;
    sys::fd::open_at(
        directory.as_fd(),
        &name,
        sys::O_RDONLY | sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK,
        0,
    )
    .map(fs::File::from)
}

#[cfg(unix)]
fn directory_names(
    directory: &fs::File,
    budget: &mut NativeInventoryBudget,
) -> Result<Vec<std::ffi::OsString>, NativeWindowProofError> {
    use std::os::fd::AsFd as _;

    let mut names = Vec::new();
    for name in sys::fs::DirectoryNames::open(directory.as_fd())
        .map_err(|_| NativeWindowProofError::Receipt)?
    {
        let name = name.map_err(|_| NativeWindowProofError::Receipt)?;
        budget.admit_name(name.len())?;
        names.push(name);
    }
    names.sort();
    Ok(names)
}

#[cfg(unix)]
fn collect_inventory(
    root: &Path,
    excluded_manifest: &str,
    sibling_manifest: &str,
    files: &mut Vec<NativeRetainedInput>,
    budget: &mut NativeInventoryBudget,
) -> Result<(), NativeWindowProofError> {
    use std::os::unix::{ffi::OsStrExt as _, fs::OpenOptionsExt as _};

    let directory = fs::OpenOptions::new()
        .read(true)
        .custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_DIRECTORY)
        .open(root)
        .map_err(|_| NativeWindowProofError::Receipt)?;
    let mut pending = vec![(directory, PathBuf::new())];
    while let Some((directory, relative_directory)) = pending.pop() {
        let names = directory_names(&directory, budget)?;
        for name in names {
            let mut opened =
                open_at(&directory, &name).map_err(|_| NativeWindowProofError::Receipt)?;
            let metadata = opened
                .metadata()
                .map_err(|_| NativeWindowProofError::Receipt)?;
            let relative = relative_directory.join(&name);
            budget.admit_path(relative.as_os_str().as_bytes().len())?;
            if metadata.is_dir() {
                pending.push((opened, relative));
                continue;
            }
            if !metadata.is_file() {
                return Err(NativeWindowProofError::Receipt);
            }
            let relative_path = relative
                .to_str()
                .filter(|value| is_normal_relative_path(value))
                .ok_or(NativeWindowProofError::Receipt)?;
            budget.admit_file(metadata.len())?;
            if relative_path == excluded_manifest {
                continue;
            }
            if relative_path == sibling_manifest {
                return Err(NativeWindowProofError::Receipt);
            }
            let sha256 =
                digest_exact_bounded(&mut opened, metadata.len(), budget.limits.member_bytes)?;
            files.push(NativeRetainedInput {
                relative_path: relative_path.to_string(),
                byte_length: metadata.len(),
                sha256,
            });
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn collect_directory(
    root: &Path,
    directory: &Path,
    excluded_manifest: &str,
    sibling_manifest: &str,
    files: &mut Vec<NativeRetainedInput>,
    budget: &mut NativeInventoryBudget,
) -> Result<(), NativeWindowProofError> {
    let mut paths = fs::read_dir(directory)
        .map_err(|_| NativeWindowProofError::Receipt)?
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|_| NativeWindowProofError::Receipt)
        })
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    for path in paths {
        let name_bytes = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(NativeWindowProofError::Receipt)?
            .len();
        budget.admit_name(name_bytes)?;
        let metadata = fs::symlink_metadata(&path).map_err(|_| NativeWindowProofError::Receipt)?;
        if metadata.file_type().is_symlink() {
            return Err(NativeWindowProofError::Receipt);
        }
        if metadata.is_dir() {
            collect_directory(
                root,
                &path,
                excluded_manifest,
                sibling_manifest,
                files,
                budget,
            )?;
            continue;
        }
        if !metadata.is_file() {
            return Err(NativeWindowProofError::Receipt);
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|_| NativeWindowProofError::Receipt)?;
        let relative_path = relative
            .to_str()
            .filter(|value| is_normal_relative_path(value))
            .ok_or(NativeWindowProofError::Receipt)?;
        budget.admit_path(relative_path.len())?;
        budget.admit_file(metadata.len())?;
        if relative_path == excluded_manifest {
            continue;
        }
        if relative_path == sibling_manifest {
            return Err(NativeWindowProofError::Receipt);
        }
        let bytes = read_relative_regular_nofollow_bounded(root, relative, metadata.len())
            .map_err(|_| NativeWindowProofError::Receipt)?;
        if bytes.len() as u64 != metadata.len() {
            return Err(NativeWindowProofError::Receipt);
        }
        files.push(NativeRetainedInput {
            relative_path: relative_path.to_string(),
            byte_length: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn collect_inventory(
    root: &Path,
    excluded_manifest: &str,
    sibling_manifest: &str,
    files: &mut Vec<NativeRetainedInput>,
    budget: &mut NativeInventoryBudget,
) -> Result<(), NativeWindowProofError> {
    let metadata = fs::symlink_metadata(root).map_err(|_| NativeWindowProofError::Receipt)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(NativeWindowProofError::Receipt);
    }
    collect_directory(
        root,
        root,
        excluded_manifest,
        sibling_manifest,
        files,
        budget,
    )
}
