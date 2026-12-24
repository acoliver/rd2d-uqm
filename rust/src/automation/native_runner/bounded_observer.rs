use super::*;

pub(super) const NATIVE_OBSERVER_HELPER_SCHEMA: &str = "uqm-native-observer-helper-v1";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NativeObserverHelperResponse {
    pub(super) schema: String,
    pub(super) result: NativeObserverHelperResult,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum NativeObserverHelperResult {
    Observed(Result<ObservedNativeWindow, NativeWindowObserverError>),
    Captured(Result<(), NativeWindowObserverError>),
}

/// A validated-by-the-caller OS capture and the attempts that produced it.
pub(super) struct CapturedNativeWindow {
    pub(super) bytes: Vec<u8>,
    pub(super) attempts: Vec<CaptureAttemptRecord>,
}

/// Captures through the observer while the game is held at its barrier, so a
/// retry sees the same committed presentation.
pub(super) struct HeldBarrierCapture<'a> {
    pub(super) observer: &'a mut BoundedNativeObserver,
    pub(super) deadline: Instant,
}

impl CaptureAttemptSource for HeldBarrierCapture<'_> {
    fn capture_attempt(&mut self, window_id: u64) -> Result<Vec<u8>, NativeWindowObserverError> {
        self.observer.capture_attempt(window_id)
    }

    fn remaining_budget(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

pub(super) struct BoundedNativeObserver {
    pub(super) executable: PathBuf,
    pub(super) executable_digest: String,
    #[cfg(test)]
    pub(super) helper_script: Option<PathBuf>,
    pub(super) scratch_root: PathBuf,
    pub(super) scratch_directory: std::os::fd::OwnedFd,
    pub(super) scratch_identity: (u64, u64),
    pub(super) members: std::collections::BTreeSet<std::ffi::OsString>,
    pub(super) cleaned: bool,
    pub(super) sequence: u64,
    pub(super) contract: NativeWindowRuntimeContract,
}

impl BoundedNativeObserver {
    pub(super) fn spawn(
        nonce: &str,
        contract: NativeWindowRuntimeContract,
    ) -> Result<Self, String> {
        if !contract.has_valid_deadline_order() {
            return Err("native observer runtime contract has invalid deadline order".to_string());
        }
        let scratch_root =
            std::env::temp_dir().join(format!("uqm-native-observer-{nonce}.noindex"));
        fs::create_dir(&scratch_root).map_err(|error| {
            format!(
                "create native observer scratch {}: {error}",
                scratch_root.display()
            )
        })?;
        let scratch_directory = open_directory_path_nofollow(&scratch_root)?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        let scratch_metadata = fs::File::from(duplicate_fd(&scratch_directory)?)
            .metadata()
            .map_err(|error| {
                format!(
                    "inspect native observer scratch {}: {error}",
                    scratch_root.display()
                )
            })?;
        let scratch_identity = (scratch_metadata.dev(), scratch_metadata.ino());
        let executable = std::env::current_exe()
            .map_err(|error| format!("resolve native observer helper executable: {error}"))?;
        let executable_digest = sha256_hex(
            &read_bounded_regular(&executable, contract.inventory_limits.member_bytes)
                .map_err(|error| format!("read native observer helper executable: {error}"))?,
        );
        Ok(Self {
            executable,
            executable_digest,
            #[cfg(test)]
            helper_script: None,
            scratch_root,
            scratch_directory,
            scratch_identity,
            members: std::collections::BTreeSet::new(),
            cleaned: false,
            sequence: 0,
            contract,
        })
    }

    pub(super) fn observe(
        &mut self,
        pid: u32,
        expected_window_id: Option<u64>,
    ) -> Result<ObservedNativeWindow, NativeWindowObserverError> {
        let response_sequence = self.sequence;
        let response_path = self.next_path("observe", "json")?;
        let mut command = Command::new(&self.executable);
        #[cfg(test)]
        command.args(self.helper_script.iter());
        command
            .arg("observer-helper")
            .arg("observe")
            .arg(pid.to_string())
            .arg(
                expected_window_id
                    .map_or_else(|| "any".to_string(), |window_id| window_id.to_string()),
            )
            .arg(&response_path);
        self.run_helper(command, "observation", response_sequence)?;
        let response: NativeObserverHelperResponse =
            self.read_json_member(&response_path, self.contract.observer_response_budget_bytes)?;
        self.remove_path(&response_path)?;
        if response.schema != NATIVE_OBSERVER_HELPER_SCHEMA {
            return Err(NativeWindowObserverError::Os(
                "native observer helper response schema mismatch".to_string(),
            ));
        }
        match response.result {
            NativeObserverHelperResult::Observed(result) => result,
            NativeObserverHelperResult::Captured(_) => Err(NativeWindowObserverError::Os(
                "native observer helper returned capture evidence for observation".to_string(),
            )),
        }
    }

    /// Captures `window_id`, retrying once when `screencapture` hangs, while
    /// the presentation barrier's acknowledgement deadline still has room.
    pub(super) fn capture(
        &mut self,
        window_id: u64,
        barrier_started: Instant,
    ) -> Result<CapturedNativeWindow, NativeWindowObserverError> {
        let deadline = barrier_started
            .checked_add(self.contract.acknowledgement_timeout())
            .ok_or_else(|| {
                NativeWindowObserverError::Os(
                    "native acknowledgement deadline overflowed".to_string(),
                )
            })?;
        let retry_reserve = self
            .contract
            .observer_timeout()
            .saturating_add(self.contract.observer_kill_grace());
        let report = capture_with_bounded_retry(
            &mut HeldBarrierCapture {
                observer: self,
                deadline,
            },
            window_id,
            retry_reserve,
        );
        match report.result {
            Ok(bytes) => Ok(CapturedNativeWindow {
                bytes,
                attempts: report.attempts,
            }),
            Err(error) if report.attempts.len() > 1 => {
                let attempts = serde_json::to_string(&report.attempts).map_err(|serialize| {
                    NativeWindowObserverError::Os(format!(
                        "serialize native capture attempts: {serialize}"
                    ))
                })?;
                Err(NativeWindowObserverError::Os(format!(
                    "{error}; capture attempts: {attempts}"
                )))
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn capture_attempt(
        &mut self,
        window_id: u64,
    ) -> Result<Vec<u8>, NativeWindowObserverError> {
        let capture_path = self.next_path("capture", "png")?;
        let response_sequence = self.sequence;
        let response_path = self.next_path("capture", "json")?;
        let result =
            self.run_capture_helper(window_id, &capture_path, &response_path, response_sequence);
        if let Err(error) = &result {
            self.discard_capture_attempt(&capture_path, &response_path)
                .map_err(|discard| {
                    NativeWindowObserverError::Os(format!(
                        "{error}; discard failed capture attempt: {discard}"
                    ))
                })?;
        }
        result
    }

    pub(super) fn run_capture_helper(
        &mut self,
        window_id: u64,
        capture_path: &Path,
        response_path: &Path,
        response_sequence: u64,
    ) -> Result<Vec<u8>, NativeWindowObserverError> {
        let mut command = Command::new(&self.executable);
        #[cfg(test)]
        command.args(self.helper_script.iter());
        command
            .arg("observer-helper")
            .arg("capture")
            .arg(window_id.to_string())
            .arg(capture_path)
            .arg(serde_json::to_string(&self.contract).map_err(|error| {
                NativeWindowObserverError::Os(format!(
                    "serialize native capture runtime contract: {error}"
                ))
            })?)
            .arg(response_path);
        self.run_helper(command, "capture", response_sequence)?;
        let response: NativeObserverHelperResponse =
            self.read_json_member(response_path, self.contract.observer_response_budget_bytes)?;
        self.remove_path(response_path)?;
        if response.schema != NATIVE_OBSERVER_HELPER_SCHEMA {
            return Err(NativeWindowObserverError::Os(
                "native capture helper response schema mismatch".to_string(),
            ));
        }
        match response.result {
            NativeObserverHelperResult::Captured(Ok(())) => {}
            NativeObserverHelperResult::Captured(Err(error)) => return Err(error),
            NativeObserverHelperResult::Observed(_) => {
                return Err(NativeWindowObserverError::Os(
                    "native capture helper returned observation evidence".to_string(),
                ));
            }
        }
        let bytes = self.read_member(capture_path, self.contract.capture_budget_bytes)?;
        self.remove_path(capture_path)?;
        Ok(bytes)
    }

    /// Removes everything a failed capture attempt can leave behind: the output,
    /// the dot-prefixed temporary file `screencapture` writes beside it, the
    /// helper response and the helper's supervision logs. A killed
    /// `screencapture` can leave a complete temporary image that must never be
    /// mistaken for a capture.
    pub(super) fn discard_capture_attempt(
        &mut self,
        capture_path: &Path,
        response_path: &Path,
    ) -> Result<(), NativeWindowObserverError> {
        let capture_name = self.member_name(capture_path)?.to_os_string();
        let mut temporary = std::ffi::OsString::from(".");
        temporary.push(&capture_name);
        let supervision = Path::new(&capture_name).with_extension("capture-supervision");
        self.remove_member(&capture_name)?;
        self.unlink_member(&temporary, 0)?;
        self.remove_path(response_path)?;
        for log in ["stdout.log", "stderr.log"] {
            self.unlink_member(&supervision.join(log).into_os_string(), 0)?;
        }
        self.unlink_member(&supervision.into_os_string(), sys::AT_REMOVEDIR)
    }

    pub(super) fn next_path(
        &mut self,
        operation: &str,
        extension: &str,
    ) -> Result<PathBuf, NativeWindowObserverError> {
        let sequence = self.sequence;
        self.sequence = self.sequence.checked_add(1).ok_or_else(|| {
            NativeWindowObserverError::Os("native observer sequence overflow".to_string())
        })?;
        let filename = std::ffi::OsString::from(format!("{operation}-{sequence}.{extension}"));
        if !self.members.insert(filename.clone()) {
            return Err(NativeWindowObserverError::Os(
                "native observer scratch member was reused".to_string(),
            ));
        }
        Ok(self.scratch_root.join(filename))
    }

    pub(super) fn run_helper(
        &mut self,
        command: Command,
        operation: &str,
        sequence: u64,
    ) -> Result<(), NativeWindowObserverError> {
        let stdout_name = std::ffi::OsString::from(format!("{operation}-{sequence}.stdout.log"));
        let stderr_name = std::ffi::OsString::from(format!("{operation}-{sequence}.stderr.log"));
        if !self.members.insert(stdout_name.clone()) || !self.members.insert(stderr_name.clone()) {
            return Err(NativeWindowObserverError::Os(
                "native observer log member was reused".to_string(),
            ));
        }
        let stdout_log = self.scratch_root.join(&stdout_name);
        let stderr_log = self.scratch_root.join(&stderr_name);
        let session = ChildSession::spawn(
            command,
            ChildSessionConfig {
                stdout_log: stdout_log.clone(),
                stderr_log: stderr_log.clone(),
                stdout_budget: self.contract.observer_response_budget_bytes,
                stderr_budget: self.contract.observer_response_budget_bytes,
                timeout: self.contract.observer_timeout(),
                grace: self.contract.observer_kill_grace(),
                executable_digest: self.executable_digest.clone(),
            },
        )
        .map_err(|error| {
            NativeWindowObserverError::Os(format!("spawn native {operation} helper: {error}"))
        })?;
        let outcome = session.finish();
        let cleanup = self
            .remove_member(&stdout_name)
            .and_then(|()| self.remove_member(&stderr_name));
        if let Err(error) = cleanup {
            return Err(NativeWindowObserverError::Os(format!(
                "clean native {operation} helper logs: {error}"
            )));
        }
        match outcome {
            Ok(receipt) if receipt.exit_code == Some(0) && receipt.signal.is_none() => Ok(()),
            Ok(receipt) => Err(NativeWindowObserverError::Os(format!(
                "native {operation} helper exited with code {:?}, signal {:?}",
                receipt.exit_code, receipt.signal
            ))),
            Err(failure) => match failure.error {
                ChildSessionError::BudgetExceeded { stream } => {
                    Err(NativeWindowObserverError::OutputLimit {
                        stream: format!("{stream:?}").to_ascii_lowercase(),
                        limit_bytes: self.contract.observer_response_budget_bytes,
                    })
                }
                _ => Err(NativeWindowObserverError::Os(format!(
                    "supervise native {operation} helper: {failure}"
                ))),
            },
        }
    }

    pub(super) fn verify_visible_root(&self) -> Result<(), NativeWindowObserverError> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        let metadata = fs::symlink_metadata(&self.scratch_root).map_err(|error| {
            NativeWindowObserverError::Os(format!(
                "inspect native observer scratch root {}: {error}",
                self.scratch_root.display()
            ))
        })?;
        if !metadata.is_dir() || (metadata.dev(), metadata.ino()) != self.scratch_identity {
            return Err(NativeWindowObserverError::Os(
                "native observer scratch root identity changed".to_string(),
            ));
        }
        Ok(())
    }

    pub(super) fn member_name<'a>(
        &self,
        path: &'a Path,
    ) -> Result<&'a std::ffi::OsStr, NativeWindowObserverError> {
        if path.parent() != Some(self.scratch_root.as_path()) {
            return Err(NativeWindowObserverError::Os(
                "native observer member escaped its scratch root".to_string(),
            ));
        }
        path.file_name().ok_or_else(|| {
            NativeWindowObserverError::Os("native observer member has no filename".to_string())
        })
    }

    pub(super) fn read_member(
        &self,
        path: &Path,
        budget: u64,
    ) -> Result<Vec<u8>, NativeWindowObserverError> {
        self.verify_visible_root()?;
        read_bounded_regular_at(&self.scratch_directory, self.member_name(path)?, budget)
    }

    pub(super) fn read_json_member<T: serde::de::DeserializeOwned>(
        &self,
        path: &Path,
        budget: u64,
    ) -> Result<T, NativeWindowObserverError> {
        let bytes = self.read_member(path, budget)?;
        serde_json::from_slice(&bytes).map_err(|error| {
            NativeWindowObserverError::Os(format!("parse native observer helper response: {error}"))
        })
    }

    pub(super) fn remove_path(&mut self, path: &Path) -> Result<(), NativeWindowObserverError> {
        let name = self.member_name(path)?.to_os_string();
        self.remove_member(&name)
    }

    pub(super) fn remove_member(
        &mut self,
        name: &std::ffi::OsStr,
    ) -> Result<(), NativeWindowObserverError> {
        self.unlink_member(name, 0)?;
        self.members.remove(name);
        Ok(())
    }

    /// Unlinks `name` relative to the bound scratch directory; an absent entry
    /// is already removed.
    pub(super) fn unlink_member(
        &self,
        name: &std::ffi::OsStr,
        flags: std::ffi::c_int,
    ) -> Result<(), NativeWindowObserverError> {
        use std::os::fd::AsFd as _;
        use std::os::unix::ffi::OsStrExt as _;
        let name_c = std::ffi::CString::new(name.as_bytes()).map_err(|_| {
            NativeWindowObserverError::Os("native observer member contains NUL".to_string())
        })?;
        if let Err(error) = sys::fs::unlink_at(self.scratch_directory.as_fd(), &name_c, flags) {
            if error.kind() != io::ErrorKind::NotFound {
                return Err(NativeWindowObserverError::Os(format!(
                    "remove native observer member {}: {error}",
                    name.to_string_lossy()
                )));
            }
        }
        Ok(())
    }

    pub(super) fn cleanup(&mut self) -> Result<(), NativeWindowObserverError> {
        if self.cleaned {
            return Ok(());
        }
        for member in self.members.clone() {
            self.remove_member(&member)?;
        }
        self.verify_visible_root()?;
        fs::remove_dir(&self.scratch_root).map_err(|error| {
            NativeWindowObserverError::Os(format!(
                "remove native observer scratch {}: {error}",
                self.scratch_root.display()
            ))
        })?;
        self.cleaned = true;
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<(), NativeWindowObserverError> {
        self.cleanup()
    }
}

impl Drop for BoundedNativeObserver {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

pub(super) fn read_bounded_regular(
    path: &Path,
    budget: u64,
) -> Result<Vec<u8>, NativeWindowObserverError> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK);
    let file = options.open(path).map_err(|error| {
        NativeWindowObserverError::Os(format!("open native observer output: {error}"))
    })?;
    read_bounded_open_file(file, budget)
}

pub(super) fn read_bounded_regular_at(
    parent: &std::os::fd::OwnedFd,
    name: &std::ffi::OsStr,
    budget: u64,
) -> Result<Vec<u8>, NativeWindowObserverError> {
    use std::os::fd::AsFd as _;
    use std::os::unix::ffi::OsStrExt as _;

    let name_c = std::ffi::CString::new(name.as_bytes()).map_err(|_| {
        NativeWindowObserverError::Os("native observer member contains NUL".to_string())
    })?;
    let descriptor = sys::fd::open_at(
        parent.as_fd(),
        &name_c,
        sys::O_RDONLY | sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK,
        0,
    )
    .map_err(|error| {
        NativeWindowObserverError::Os(format!(
            "open native observer output {}: {error}",
            name.to_string_lossy()
        ))
    })?;
    read_bounded_open_file(fs::File::from(descriptor), budget)
}

pub(super) fn read_bounded_open_file(
    file: fs::File,
    budget: u64,
) -> Result<Vec<u8>, NativeWindowObserverError> {
    let metadata = file.metadata().map_err(|error| {
        NativeWindowObserverError::Os(format!("inspect native observer output: {error}"))
    })?;
    if !metadata.is_file() || metadata.len() > budget {
        return Err(NativeWindowObserverError::Os(
            "native observer output violates its bounded regular-file contract".to_string(),
        ));
    }
    let read_limit = budget.checked_add(1).ok_or_else(|| {
        NativeWindowObserverError::Os("native observer output budget overflowed".to_string())
    })?;
    let mut bytes = Vec::new();
    file.take(read_limit)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            NativeWindowObserverError::Os(format!("read native observer output: {error}"))
        })?;
    if (bytes.len() as u64) > budget || (bytes.len() as u64) != metadata.len() {
        return Err(NativeWindowObserverError::Os(
            "native observer output changed length or exceeded its byte budget".to_string(),
        ));
    }
    Ok(bytes)
}

pub(super) fn write_observer_helper_response(
    path: &Path,
    result: NativeObserverHelperResult,
) -> Result<(), String> {
    write_json_atomic(
        path,
        &NativeObserverHelperResponse {
            schema: NATIVE_OBSERVER_HELPER_SCHEMA.to_string(),
            result,
        },
    )
}

pub(super) fn finish_observer(observer: BoundedNativeObserver) -> Result<(), String> {
    observer
        .finish()
        .map_err(|error| format!("finish native observer: {error}"))
}
