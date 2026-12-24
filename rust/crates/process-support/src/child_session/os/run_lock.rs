//! Exclusive ownership of a run output root, and recovery from a departed owner.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::errors::ChildSessionError;
use super::process_identity::{
    current_process_identity, process_executable_digest, process_exists, process_start_micros,
};
use crate::child_session::ProcessIdentity;
use crate::os as sys;

const RUN_LOCK_SCHEMA: &str = "uqm-run-lock-v1";

pub(crate) const RUN_LOCK_RECORD_NAME: &str = ".uqm-run-owner.json";

const RUN_LOCK_GUARD_NAME: &str = ".uqm-run-owner.guard";

const RUN_LOCK_MAX_BYTES: u64 = 16 * 1024;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RunLockRecord {
    schema: String,
    owner: ProcessIdentity,
    run_executable_digest: String,
}

/// A durable record that a provably absent run owner was replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunLockRecovery {
    /// Exact identity from the stale owner record.
    pub previous_owner: ProcessIdentity,
    /// Path of the atomically published recovery record.
    pub record_path: PathBuf,
}

#[derive(Debug)]
pub struct RunLock {
    guard: File,
    guard_path: PathBuf,
    record_path: PathBuf,
    recovery: Option<RunLockRecovery>,
    owns_record: bool,
    released: bool,
}

/// Where a run root's ownership guard and owner record live.
///
/// Both sit next to the root, named after it, so the root itself stays a
/// pure evidence tree. A root without a parent keeps them inside itself,
/// which only arises for a filesystem root.
pub(super) fn lock_paths(root: &Path) -> (PathBuf, PathBuf) {
    match (root.parent(), root.file_name()) {
        (Some(parent), Some(name)) => {
            let name = name.to_string_lossy();
            (
                parent.join(format!(".{name}{RUN_LOCK_GUARD_NAME}")),
                parent.join(format!(".{name}{RUN_LOCK_RECORD_NAME}")),
            )
        }
        _ => (
            root.join(RUN_LOCK_GUARD_NAME),
            root.join(RUN_LOCK_RECORD_NAME),
        ),
    }
}

impl RunLock {
    pub fn acquire(root: &Path, run_executable_digest: &str) -> Result<Self, ChildSessionError> {
        std::fs::create_dir_all(root).map_err(|error| ChildSessionError::RunLockIo {
            path: root.to_path_buf(),
            operation: "create output root",
            error,
        })?;
        let root = root
            .canonicalize()
            .map_err(|error| ChildSessionError::RunLockIo {
                path: root.to_path_buf(),
                operation: "resolve output root",
                error,
            })?;
        // Ownership metadata is control plane, not evidence, so it is kept
        // beside the run root rather than inside it. A run root is an
        // inventoried evidence tree and must contain nothing it did not
        // produce.
        let (guard_path, record_path) = lock_paths(&root);
        let guard = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&guard_path)
            .map_err(|error| ChildSessionError::RunLockIo {
                path: guard_path.clone(),
                operation: "open guard",
                error,
            })?;
        match sys::lock::try_lock_exclusive(guard.as_fd()) {
            Ok(true) => {}
            Ok(false) => return Err(classify_existing_lock(&root, &record_path)?),
            Err(error) => {
                return Err(ChildSessionError::RunLockIo {
                    path: guard_path,
                    operation: "acquire guard",
                    error,
                });
            }
        }

        let owner = current_process_identity()?;
        let mut run_lock = Self {
            guard,
            guard_path,
            record_path,
            recovery: None,
            owns_record: false,
            released: false,
        };
        if run_lock.record_path.exists() {
            let existing = read_lock_record(&root, &run_lock.record_path)?;
            match classify_owner(&existing.owner) {
                OwnerState::Absent => {
                    let recovery_path = publish_recovery(&root, &existing, &owner)?;
                    run_lock.recovery = Some(RunLockRecovery {
                        previous_owner: existing.owner,
                        record_path: recovery_path,
                    });
                }
                OwnerState::Matching => {
                    return Err(ChildSessionError::RunLockConflict {
                        root,
                        owner: Box::new(existing.owner),
                    });
                }
                OwnerState::Ambiguous(detail) => {
                    return Err(ChildSessionError::RunLockAmbiguous {
                        root,
                        owner: Some(Box::new(existing.owner)),
                        detail,
                    });
                }
            }
        }
        let record = RunLockRecord {
            schema: RUN_LOCK_SCHEMA.to_string(),
            owner,
            run_executable_digest: run_executable_digest.to_string(),
        };
        atomic_publish_json(&run_lock.record_path, &record, "publish owner")?;
        run_lock.owns_record = true;
        Ok(run_lock)
    }

    pub fn release(&mut self) -> Result<(), ChildSessionError> {
        if self.released {
            return Ok(());
        }
        if self.owns_record {
            match std::fs::remove_file(&self.record_path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(ChildSessionError::RunLockIo {
                        path: self.record_path.clone(),
                        operation: "remove owner",
                        error,
                    });
                }
            }
            self.owns_record = false;
        }
        match std::fs::remove_file(&self.guard_path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(ChildSessionError::RunLockIo {
                    path: self.guard_path.clone(),
                    operation: "remove guard",
                    error,
                });
            }
        }
        sys::lock::unlock(self.guard.as_fd()).map_err(|error| ChildSessionError::RunLockIo {
            path: self.guard_path.clone(),
            operation: "release guard",
            error,
        })?;
        self.released = true;
        Ok(())
    }
}

impl RunLock {
    /// Recovery performed while taking ownership, if a stale owner record
    /// had to be reclaimed.
    #[must_use]
    pub fn recovery(&self) -> Option<&RunLockRecovery> {
        self.recovery.as_ref()
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

enum OwnerState {
    Absent,
    Matching,
    Ambiguous(String),
}

fn classify_existing_lock(
    root: &Path,
    record_path: &Path,
) -> Result<ChildSessionError, ChildSessionError> {
    let record = read_lock_record(root, record_path)?;
    Ok(match classify_owner(&record.owner) {
        OwnerState::Matching => ChildSessionError::RunLockConflict {
            root: root.to_path_buf(),
            owner: Box::new(record.owner),
        },
        OwnerState::Absent => ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: Some(Box::new(record.owner)),
            detail: "the recorded owner is absent while another process holds the guard"
                .to_string(),
        },
        OwnerState::Ambiguous(detail) => ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: Some(Box::new(record.owner)),
            detail,
        },
    })
}

fn classify_owner(expected: &ProcessIdentity) -> OwnerState {
    match process_exists(expected.pid) {
        Ok(false) => OwnerState::Absent,
        Err(error) => OwnerState::Ambiguous(format!("cannot test owner existence: {error}")),
        Ok(true) => {
            let start_time = match process_start_micros(expected.pid) {
                Some(value) => value.to_string(),
                None => {
                    return OwnerState::Ambiguous(
                        "live owner start time is unavailable".to_string(),
                    );
                }
            };
            let executable_digest = match process_executable_digest(expected.pid) {
                Ok(value) => value,
                Err(error) => {
                    return OwnerState::Ambiguous(format!(
                        "live owner executable identity is unavailable: {error}"
                    ));
                }
            };
            let observed = ProcessIdentity {
                pid: expected.pid,
                start_time,
                executable_digest,
            };
            if expected.matches(&observed) {
                OwnerState::Matching
            } else {
                OwnerState::Ambiguous(format!(
                    "live pid identity differs: recorded start {} executable {}, observed start {} executable {}",
                    expected.start_time,
                    expected.executable_digest,
                    observed.start_time,
                    observed.executable_digest
                ))
            }
        }
    }
}

fn read_lock_record(root: &Path, path: &Path) -> Result<RunLockRecord, ChildSessionError> {
    let metadata =
        std::fs::metadata(path).map_err(|error| ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: None,
            detail: format!("cannot inspect lock record {}: {error}", path.display()),
        })?;
    if !metadata.is_file() || metadata.len() > RUN_LOCK_MAX_BYTES {
        return Err(ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: None,
            detail: "lock record is not a bounded regular file".to_string(),
        });
    }
    let bytes = std::fs::read(path).map_err(|error| ChildSessionError::RunLockAmbiguous {
        root: root.to_path_buf(),
        owner: None,
        detail: format!("cannot read lock record: {error}"),
    })?;
    let record: RunLockRecord =
        serde_json::from_slice(&bytes).map_err(|error| ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: None,
            detail: format!("cannot parse lock record: {error}"),
        })?;
    if record.schema != RUN_LOCK_SCHEMA || record.run_executable_digest.is_empty() {
        return Err(ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: Some(Box::new(record.owner)),
            detail: "lock record schema or run executable digest is invalid".to_string(),
        });
    }
    Ok(record)
}

pub(super) fn atomic_publish_json<T: serde::Serialize>(
    path: &Path,
    value: &T,
    operation: &'static str,
) -> Result<(), ChildSessionError> {
    let pending = path.with_extension(format!("pending-{}", std::process::id()));
    let bytes = serde_json::to_vec(value).map_err(|error| ChildSessionError::RunLockIo {
        path: path.to_path_buf(),
        operation,
        error: io::Error::other(error),
    })?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&pending)
        .map_err(|error| ChildSessionError::RunLockIo {
            path: pending.clone(),
            operation,
            error,
        })?;
    let publish = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            std::fs::rename(&pending, path)
        });
    if let Err(error) = publish {
        let _ = std::fs::remove_file(&pending);
        return Err(ChildSessionError::RunLockIo {
            path: path.to_path_buf(),
            operation,
            error,
        });
    }
    Ok(())
}

fn publish_recovery(
    root: &Path,
    previous: &RunLockRecord,
    recovered_by: &ProcessIdentity,
) -> Result<PathBuf, ChildSessionError> {
    #[derive(serde::Serialize)]
    struct RecoveryRecord<'a> {
        schema: &'static str,
        previous: &'a RunLockRecord,
        recovered_by: &'a ProcessIdentity,
    }
    let path = root.join(format!(
        ".uqm-run-lock-recovery-{}-{}-{}.json",
        previous.owner.pid, previous.owner.start_time, recovered_by.pid
    ));
    atomic_publish_json(
        &path,
        &RecoveryRecord {
            schema: "uqm-run-lock-recovery-v1",
            previous,
            recovered_by,
        },
        "record stale-owner recovery",
    )?;
    Ok(path)
}

#[cfg(test)]
mod ownership_tests;
