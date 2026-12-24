//! Path checks, bounded reads and digests for retained evidence.

use super::NativeWindowProofError;
use sha2::{Digest, Sha256};
#[cfg(not(unix))]
use std::fs;
use std::path::{Component, Path};

pub(super) fn is_normal_relative_path(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('\\')
        && Path::new(value)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn valid_absolute_path(value: &str) -> bool {
    let path = Path::new(value);
    path.is_absolute()
        && path.components().all(|component| {
            matches!(
                component,
                Component::RootDir | Component::Prefix(_) | Component::Normal(_)
            )
        })
}

pub(super) fn valid_bound_command_path(value: &str) -> bool {
    valid_absolute_path(value)
        || (!value.is_empty()
            && !value.contains('\\')
            && Path::new(value)
                .components()
                .all(|component| matches!(component, Component::CurDir | Component::Normal(_))))
}

pub(super) fn read_relative_regular_nofollow_bounded(
    root: &Path,
    relative: &Path,
    limit: u64,
) -> std::io::Result<Vec<u8>> {
    #[cfg(unix)]
    if relative.starts_with("inputs") {
        if let Some(shared) = super::super::native_artifacts::SharedInputs::open(root, 1024 * 1024)
            .map_err(std::io::Error::other)?
        {
            let name = relative
                .to_str()
                .ok_or_else(|| std::io::Error::other("input is not UTF-8"))?;
            if let Some(member) = shared.members.get(name) {
                if member.byte_length > limit {
                    return Err(std::io::Error::other("shared member exceeds read bound"));
                }
                return shared
                    .read(root, name, limit)
                    .map_err(std::io::Error::other);
            }
        }
    }
    read_physical_relative_regular_nofollow_bounded(root, relative, limit)
}

/// Read one physical member, without consulting the shared-input descriptor.
/// Unix traverses components through directory descriptors.
#[cfg(unix)]
pub fn read_physical_relative_regular_nofollow_bounded(
    root: &Path,
    relative: &Path,
    limit: u64,
) -> std::io::Result<Vec<u8>> {
    super::super::artifact::read_regular_relative_nofollow(root, relative, limit)
}

/// Read one physical member on targets without Unix directory descriptors.
#[cfg(not(unix))]
pub fn read_physical_relative_regular_nofollow_bounded(
    root: &Path,
    relative: &Path,
    limit: u64,
) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let (file, length) = open_physical_relative_nofollow(root, relative, limit)?;
    let mut bytes = Vec::new();
    file.take(length.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != length {
        return Err(std::io::Error::other(
            "regular file length changed during read",
        ));
    }
    Ok(bytes)
}

#[cfg(not(unix))]
pub(super) fn open_physical_relative_nofollow(
    root: &Path,
    relative: &Path,
    limit: u64,
) -> std::io::Result<(fs::File, u64)> {
    let mut current = root.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(Component::Normal(name)) = parts.next() {
        current.push(name);
        let metadata = fs::symlink_metadata(&current)?;
        if parts.peek().is_some() && metadata.is_dir() {
            continue;
        }
        if parts.peek().is_none() && metadata.is_file() && metadata.len() <= limit {
            return Ok((fs::File::open(&current)?, metadata.len()));
        }
        break;
    }
    Err(std::io::Error::other(
        "regular file type, path or byte limit is invalid",
    ))
}

pub(in crate::automation) fn read_regular_nofollow_bounded(
    path: &Path,
    limit: u64,
) -> std::io::Result<Vec<u8>> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let filename = path.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no file name")
    })?;
    read_relative_regular_nofollow_bounded(parent, Path::new(filename), limit)
}

pub(super) fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub(in crate::automation) fn digest_exact_bounded<R: std::io::Read>(
    reader: &mut R,
    expected: u64,
    limit: u64,
) -> Result<String, NativeWindowProofError> {
    if expected > limit {
        return Err(NativeWindowProofError::Receipt);
    }
    let mut digest = Sha256::new();
    let mut byte_length = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|_| NativeWindowProofError::Receipt)?;
        if read == 0 {
            break;
        }
        byte_length = byte_length
            .checked_add(read as u64)
            .ok_or(NativeWindowProofError::Receipt)?;
        if byte_length > expected || byte_length > limit {
            return Err(NativeWindowProofError::Receipt);
        }
        digest.update(&buffer[..read]);
    }
    if byte_length != expected {
        return Err(NativeWindowProofError::Receipt);
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub(super) fn is_normalized_absolute_path(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute()
        && path.components().all(|component| {
            matches!(
                component,
                std::path::Component::RootDir | std::path::Component::Normal(_)
            )
        })
}
