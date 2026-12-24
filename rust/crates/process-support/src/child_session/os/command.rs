//! The executable a command would run, and the digest it must match.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::errors::ChildSessionError;
use crate::identity::{digest_hex, sha256_file};

fn resolve_command_executable(command: &Command) -> io::Result<PathBuf> {
    let program = Path::new(command.get_program());
    if program.components().count() != 1 {
        let path = if program.is_absolute() {
            program.to_path_buf()
        } else {
            command
                .get_current_dir()
                .map(Path::to_path_buf)
                .unwrap_or(std::env::current_dir()?)
                .join(program)
        };
        return path.canonicalize();
    }
    let configured_path = command
        .get_envs()
        .find(|(name, _)| *name == "PATH")
        .and_then(|(_, value)| value.map(std::ffi::OsStr::to_os_string));
    let search_path = configured_path
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_else(|| "/usr/bin:/bin".into());
    let child_directory = command
        .get_current_dir()
        .map(Path::to_path_buf)
        .unwrap_or(std::env::current_dir()?);
    for directory in std::env::split_paths(&search_path) {
        let directory = if directory.is_absolute() {
            directory
        } else {
            child_directory.join(directory)
        };
        let candidate = directory.join(program);
        if candidate.is_file() {
            return candidate.canonicalize();
        }
    }
    Err(io::Error::new(
        ErrorKind::NotFound,
        format!("{} was not found on PATH", program.display()),
    ))
}

fn command_executable_identity(command: &Command) -> Result<(PathBuf, String), ChildSessionError> {
    let path = resolve_command_executable(command).map_err(|error| {
        ChildSessionError::ExecutableIdentity {
            path: PathBuf::from(command.get_program()),
            error,
        }
    })?;
    let digest = sha256_file(&path)
        .map(|digest| digest_hex(&digest))
        .map_err(|error| ChildSessionError::ExecutableIdentity {
            path: path.clone(),
            error,
        })?;
    Ok((path, digest))
}

/// Resolve and hash the executable that a command would run.
pub fn command_executable_digest(command: &Command) -> Result<String, ChildSessionError> {
    command_executable_identity(command).map(|(_, digest)| digest)
}

/// Verify a declared digest against the executable a command would run.
///
/// A run must not proceed under a digest nobody checked, so the run that
/// owns an output root calls this before launching its child.
pub fn verified_command_digest(
    command: &Command,
    declared: &str,
) -> Result<String, ChildSessionError> {
    let (path, actual) = command_executable_identity(command)?;
    if actual != declared {
        return Err(ChildSessionError::ExecutableDigestMismatch {
            path,
            declared: declared.to_string(),
            actual,
        });
    }
    Ok(actual)
}
