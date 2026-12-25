//! Spawning, observing and stopping one exact child.

use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::cleanup::{
    cleanup_partial_spawn, group_wait_exhausted_detail, partial_spawn_failure, reap_until,
    record_group_wait_result, remember_cleanup_failure,
};
use super::command::command_executable_digest;
use super::errors::{ChildSessionError, StreamKind};
use super::group::{
    process_group_has_other_members, process_group_member, signal_process_group, LeaderAnchor,
};
use super::process_identity::capture_identity;
use super::receipt::{receipt_from, ChildSessionFailure, ChildSessionReceipt, WaitOutcome};
use crate::child_session::output::{
    fault_error, join_reader_until, output_targets, reader_error, reader_failure, ReaderFault,
    Readers,
};
use crate::child_session::{
    monitor_handshake_timeout, spawn_guarded, ChangeWait, NestedGroupOperation,
    NestedGroupProtocol, ProcessIdentity, SleepWait, NESTED_GROUP_REGISTRATION_FD_ENV,
    NESTED_GROUP_TOKEN_READ_FD_ENV, NESTED_GROUP_TOKEN_WRITE_FD_ENV,
};
use crate::os as sys;

#[derive(Debug, Clone)]
pub struct ChildSessionConfig {
    pub stdout_log: PathBuf,
    pub stderr_log: PathBuf,
    pub stdout_budget: u64,
    pub stderr_budget: u64,
    pub timeout: Duration,
    pub grace: Duration,
    pub executable_digest: String,
}

#[derive(Debug)]
enum SupervisorEvent {
    Exited,
    Reader(ReaderFault),
    Deadline,
}

pub struct ChildSession {
    child: Child,
    anchor: LeaderAnchor,
    identity: ProcessIdentity,
    config: ChildSessionConfig,
    protocol: Option<NestedGroupProtocol>,
    registration_active: bool,
    cleanup_complete: bool,
    readers: Readers,
    timeout: Option<Duration>,
    kill_immediately: bool,
}

impl ChildSession {
    pub fn spawn(command: Command, config: ChildSessionConfig) -> Result<Self, ChildSessionError> {
        Self::spawn_inner(command, config, true)
    }

    /// Supervise a leaf candidate without giving its image access to the controller protocol.
    pub fn spawn_leaf(
        command: Command,
        config: ChildSessionConfig,
    ) -> Result<Self, ChildSessionError> {
        Self::spawn_inner(command, config, false)
    }

    fn spawn_inner(
        command: Command,
        config: ChildSessionConfig,
        inherit_protocol: bool,
    ) -> Result<Self, ChildSessionError> {
        let protocol = NestedGroupProtocol::inherited().map_err(ChildSessionError::Registration)?;
        Self::spawn_with_protocol(command, config, inherit_protocol, protocol)
    }

    /// Spawn under an explicit containment-monitor protocol.
    ///
    /// The monitor handshake is its own budget, never shorter than
    /// [`crate::child_session::MONITOR_HANDSHAKE_FLOOR`], so a short run deadline cannot
    /// cut a monitor round-trip short.
    pub(in crate::child_session) fn spawn_with_protocol(
        command: Command,
        config: ChildSessionConfig,
        inherit_protocol: bool,
        protocol: Option<NestedGroupProtocol>,
    ) -> Result<Self, ChildSessionError> {
        let handshake_timeout = monitor_handshake_timeout(config.timeout);
        Self::spawn_with_handshake(
            command,
            config,
            inherit_protocol,
            protocol,
            handshake_timeout,
        )
    }

    /// Outer tooling retains its immediate SIGKILL policy and file logs.
    pub fn spawn_outer_logged(
        command: &mut Command,
        config: ChildSessionConfig,
    ) -> Result<Self, ChildSessionError> {
        let protocol = NestedGroupProtocol::inherited().map_err(ChildSessionError::Registration)?;
        let handshake = monitor_handshake_timeout(config.timeout);
        let mut session = Self::spawn_prepared(command, config, true, protocol, handshake, None)?;
        session.kill_immediately = true;
        Ok(session)
    }

    /// Capture bounded prefixes without imposing an output quota on build tools.
    /// An absent timeout keeps the caller's unbounded execution policy; cleanup is bounded.
    pub fn spawn_outer_captured(
        command: &mut Command,
        timeout: Option<Duration>,
        limit: usize,
    ) -> Result<Self, ChildSessionError> {
        let config = ChildSessionConfig {
            stdout_log: PathBuf::new(),
            stderr_log: PathBuf::new(),
            stdout_budget: u64::MAX,
            stderr_budget: u64::MAX,
            timeout: timeout.unwrap_or_default(),
            grace: Duration::from_secs(2),
            executable_digest: command_executable_digest(command)?,
        };
        let protocol = NestedGroupProtocol::inherited().map_err(ChildSessionError::Registration)?;
        let handshake = monitor_handshake_timeout(config.timeout);
        let mut session =
            Self::spawn_prepared(command, config, true, protocol, handshake, Some(limit))?;
        session.timeout = timeout;
        session.kill_immediately = true;
        Ok(session)
    }

    /// Spawn under an explicit protocol and monitor handshake budget.
    pub(in crate::child_session) fn spawn_with_handshake(
        mut command: Command,
        config: ChildSessionConfig,
        inherit_protocol: bool,
        protocol: Option<NestedGroupProtocol>,
        handshake_timeout: Duration,
    ) -> Result<Self, ChildSessionError> {
        Self::spawn_prepared(
            &mut command,
            config,
            inherit_protocol,
            protocol,
            handshake_timeout,
            None,
        )
    }

    fn spawn_prepared(
        command: &mut Command,
        config: ChildSessionConfig,
        inherit_protocol: bool,
        protocol: Option<NestedGroupProtocol>,
        handshake_timeout: Duration,
        capture_limit: Option<usize>,
    ) -> Result<Self, ChildSessionError> {
        let (stdout_file, stderr_file) = output_targets(&config, capture_limit)?;
        prepare_child_command(command, inherit_protocol, protocol, handshake_timeout);
        let exchange_timeout = handshake_timeout;
        let mut child = spawn_guarded(command).map_err(ChildSessionError::Spawn)?;
        let pid = child.id();
        let mut anchor = LeaderAnchor::new(pid, None)?;
        let mut readers = Readers::new();
        let admission = (|| {
            if let Some(protocol) = protocol {
                anchor.monitor_anchor_pid = Some(
                    protocol
                        .exchange_with_timeout(
                            NestedGroupOperation::Query,
                            anchor.pid,
                            exchange_timeout,
                        )
                        .map_err(ChildSessionError::Registration)?,
                );
            }
            let identity = capture_identity(pid, &config.executable_digest)?;
            readers.start(&mut child, stdout_file, stderr_file, &config)?;
            Ok(identity)
        })();
        let identity = admission.map_err(|error| {
            partial_spawn_failure(
                error,
                cleanup_partial_spawn(
                    &mut child,
                    &mut anchor,
                    protocol,
                    config.grace,
                    readers.stdout.take(),
                    readers.stderr.take(),
                ),
            )
        })?;
        Ok(Self {
            child,
            anchor,
            identity,
            timeout: Some(config.timeout),
            kill_immediately: false,
            config,
            protocol,
            registration_active: protocol.is_some(),
            cleanup_complete: false,
            readers,
        })
    }

    #[must_use]
    pub fn identity(&self) -> &ProcessIdentity {
        &self.identity
    }

    #[must_use]
    pub fn pid(&self) -> u32 {
        self.identity.pid
    }

    pub fn finish(self) -> Result<ChildSessionReceipt, ChildSessionFailure> {
        self.finish_observing(|_| Ok(()))
    }

    /// Wait for the exact child while invoking a parent-side observer.
    ///
    /// Observer failure triggers the same targeted stop-and-reap path as
    /// reader and wait failures. The callback never owns child cleanup.
    pub fn finish_observing<F>(
        self,
        observer: F,
    ) -> Result<ChildSessionReceipt, ChildSessionFailure>
    where
        F: FnMut(&ProcessIdentity) -> io::Result<()>,
    {
        self.finish_observing_with_wake(observer, &SleepWait)
    }

    /// [`Self::finish_observing`] where the gap between polls ends early
    /// when `wake` reports a change. `wake` is never given more than one
    /// poll interval, so a missed change costs one interval, not a hang.
    pub fn finish_observing_with_wake<F, W>(
        self,
        observer: F,
        wake: &W,
    ) -> Result<ChildSessionReceipt, ChildSessionFailure>
    where
        F: FnMut(&ProcessIdentity) -> io::Result<()>,
        W: ChangeWait,
    {
        self.finish_observing_with_clock(observer, wake, &Instant::now)
    }

    /// [`Self::finish_observing_with_wake`] with the clock supplied by the
    /// caller.
    pub(in crate::child_session) fn finish_observing_with_clock<F, W>(
        mut self,
        mut observer: F,
        wake: &W,
        now: &impl Fn() -> Instant,
    ) -> Result<ChildSessionReceipt, ChildSessionFailure>
    where
        F: FnMut(&ProcessIdentity) -> io::Result<()>,
        W: ChangeWait,
    {
        let event = self.wait_for_event(&mut observer, wake, now);
        let outcome = match event {
            Ok(SupervisorEvent::Exited) => self.teardown_and_reap(None),
            Ok(SupervisorEvent::Reader(fault)) => self.teardown_and_reap(Some(fault_error(fault))),
            Ok(SupervisorEvent::Deadline) => {
                self.teardown_and_reap(Some(ChildSessionError::Timeout {
                    term_sent: false,
                    kill_sent: false,
                }))
            }
            Err(error) => self.teardown_and_reap(Some(error)),
        };
        let reader_deadline = Instant::now()
            .checked_add(self.config.grace)
            .unwrap_or_else(Instant::now);
        let mut stdout = join_reader_until(
            self.readers.stdout.take(),
            StreamKind::Stdout,
            reader_deadline,
        );
        let mut stderr = join_reader_until(
            self.readers.stderr.take(),
            StreamKind::Stderr,
            reader_deadline,
        );
        let orphan_ok = outcome.group_empty;
        let mut receipt = receipt_from(
            &self.identity,
            &outcome,
            &mut stdout,
            &mut stderr,
            orphan_ok,
        );
        for (stream, result) in [(StreamKind::Stdout, &stdout), (StreamKind::Stderr, &stderr)] {
            if let Some(error) = reader_failure(result, stream) {
                receipt.cleanup_diagnostics.push(error.to_string());
            }
        }
        let failure = outcome
            .failure
            .or_else(|| reader_error(stdout, StreamKind::Stdout))
            .or_else(|| reader_error(stderr, StreamKind::Stderr))
            .or_else(|| {
                (!orphan_ok).then_some(ChildSessionError::Orphan {
                    pid: self.identity.pid,
                })
            });
        match failure {
            Some(error) => Err(ChildSessionFailure {
                error,
                receipt: Box::new(receipt),
            }),
            None => Ok(receipt),
        }
    }

    fn wait_for_event(
        &mut self,
        observer: &mut impl FnMut(&ProcessIdentity) -> io::Result<()>,
        wake: &impl ChangeWait,
        now: &impl Fn() -> Instant,
    ) -> Result<SupervisorEvent, ChildSessionError> {
        let deadline = self
            .timeout
            .map(|duration| {
                now()
                    .checked_add(duration)
                    .ok_or_else(|| ChildSessionError::Wait(io::Error::other("deadline overflow")))
            })
            .transpose()?;
        loop {
            if self.kill_immediately && self.anchor.observe().map_err(ChildSessionError::Wait)? {
                return Ok(SupervisorEvent::Exited);
            }
            if deadline.is_some_and(|deadline| now() >= deadline) {
                return Ok(SupervisorEvent::Deadline);
            }
            observer(&self.identity).map_err(ChildSessionError::Observer)?;
            if deadline.is_some_and(|deadline| now() >= deadline) {
                return Ok(SupervisorEvent::Deadline);
            }
            match self.readers.faults.try_recv() {
                Ok(fault) => return Ok(SupervisorEvent::Reader(fault)),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
                | Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            match self.anchor.observe() {
                Ok(true) => return Ok(SupervisorEvent::Exited),
                Ok(false) => {
                    let now = now();
                    if deadline.is_some_and(|deadline| now >= deadline) {
                        return Ok(SupervisorEvent::Deadline);
                    }
                    let timeout = deadline.map_or(wake.poll_interval(), |deadline| {
                        poll_timeout(deadline, now, wake.poll_interval())
                    });
                    match wake.wait(timeout) {
                        Ok(()) => {}
                        Err(error) if error.kind() == ErrorKind::Interrupted => {}
                        Err(error) => return Err(ChildSessionError::Observer(error)),
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(ChildSessionError::Wait(error)),
            }
        }
    }

    fn teardown_and_reap(&mut self, mut failure: Option<ChildSessionError>) -> WaitOutcome {
        let mut cleanup_diagnostics = Vec::new();
        if let Err(error) = self.anchor.observe() {
            remember_cleanup_failure(
                &mut failure,
                &mut cleanup_diagnostics,
                ChildSessionError::Wait(error),
            );
        }

        let descendants_observed = self.anchor.observed
            && match process_group_has_other_members(
                self.identity.pid,
                &self.anchor.ignored_group_members(),
            ) {
                Ok(present) => present,
                Err(error) => {
                    remember_cleanup_failure(
                        &mut failure,
                        &mut cleanup_diagnostics,
                        ChildSessionError::ProcessGroup(error),
                    );
                    false
                }
            };
        let mut term_sent = false;
        if !self.kill_immediately {
            self.record_group_signal(
                sys::SIGTERM,
                &mut term_sent,
                &mut failure,
                &mut cleanup_diagnostics,
            );
        }
        let mut group_empty = if self.kill_immediately {
            self.anchor.observed && !descendants_observed && failure.is_none()
        } else {
            self.record_group_wait(&mut failure, &mut cleanup_diagnostics)
        };
        let mut kill_sent = false;
        if !group_empty {
            self.record_group_signal(
                sys::SIGKILL,
                &mut kill_sent,
                &mut failure,
                &mut cleanup_diagnostics,
            );
            group_empty = self.record_group_wait(&mut failure, &mut cleanup_diagnostics);
        }

        if group_empty && self.registration_active {
            if let Some(protocol) = self.protocol {
                let pid = self.anchor.pid;
                if let Err(error) = protocol.exchange(NestedGroupOperation::Unregister, pid) {
                    remember_cleanup_failure(
                        &mut failure,
                        &mut cleanup_diagnostics,
                        ChildSessionError::Registration(error),
                    );
                } else {
                    self.registration_active = false;
                }
            }
        }

        let status = self.record_reap(&mut failure, &mut cleanup_diagnostics);

        if matches!(failure, Some(ChildSessionError::Timeout { .. })) {
            failure = Some(ChildSessionError::Timeout {
                term_sent,
                kill_sent,
            });
        }
        WaitOutcome {
            status,
            descendants_observed,
            term_sent,
            kill_sent,
            group_empty,
            failure,
            cleanup_diagnostics,
        }
    }

    fn record_reap(
        &mut self,
        failure: &mut Option<ChildSessionError>,
        cleanup_diagnostics: &mut Vec<String>,
    ) -> Option<ExitStatus> {
        match reap_until(&mut self.child, self.anchor.pid as u32, self.config.grace) {
            Ok(status) => {
                if let Err(error) = self.anchor.mark_reaped() {
                    remember_cleanup_failure(failure, cleanup_diagnostics, error);
                } else {
                    self.cleanup_complete = true;
                }
                Some(status)
            }
            Err(error) => {
                remember_cleanup_failure(failure, cleanup_diagnostics, error);
                None
            }
        }
    }

    fn record_group_signal(
        &self,
        signal: i32,
        sent: &mut bool,
        failure: &mut Option<ChildSessionError>,
        cleanup_diagnostics: &mut Vec<String>,
    ) {
        match self.signal_group_if_present(signal) {
            Ok(was_sent) => *sent = was_sent,
            Err(error) => remember_cleanup_failure(failure, cleanup_diagnostics, error),
        }
    }

    fn record_group_wait(
        &mut self,
        failure: &mut Option<ChildSessionError>,
        cleanup_diagnostics: &mut Vec<String>,
    ) -> bool {
        record_group_wait_result(
            self.wait_for_group(self.config.grace),
            failure,
            cleanup_diagnostics,
        )
    }

    fn wait_for_group(&mut self, duration: Duration) -> Result<Option<String>, ChildSessionError> {
        let deadline = Instant::now()
            .checked_add(duration)
            .ok_or_else(|| ChildSessionError::Wait(io::Error::other("deadline overflow")))?;
        loop {
            match self.anchor.observe() {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(ChildSessionError::Wait(error)),
            }
            let member = if self.anchor.observed {
                process_group_member(self.identity.pid, &self.anchor.ignored_group_members())
                    .map_err(ChildSessionError::ProcessGroup)?
            } else {
                None
            };
            if self.anchor.observed && member.is_none() {
                return Ok(None);
            }
            if Instant::now() >= deadline {
                return Ok(Some(group_wait_exhausted_detail(&self.anchor, member)));
            }
            thread::sleep(
                Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now())),
            );
        }
    }

    fn signal_group_if_present(&self, signal: i32) -> Result<bool, ChildSessionError> {
        if self.anchor.observed
            && !process_group_has_other_members(
                self.identity.pid,
                &self.anchor.ignored_group_members(),
            )
            .map_err(ChildSessionError::ProcessGroup)?
        {
            return Ok(false);
        }
        match signal_process_group(&self.anchor, signal) {
            Ok(()) => Ok(true),
            Err(error) if error.raw_os_error() == Some(sys::ESRCH) => Ok(false),
            Err(error) => Err(ChildSessionError::Signal {
                pid: self.identity.pid,
                signal,
                error,
            }),
        }
    }
}

impl Drop for ChildSession {
    fn drop(&mut self) {
        if !self.cleanup_complete {
            let _ = self.teardown_and_reap(None);
        }
        let reader_deadline = Instant::now()
            .checked_add(self.config.grace)
            .unwrap_or_else(Instant::now);
        let _ = join_reader_until(
            self.readers.stdout.take(),
            StreamKind::Stdout,
            reader_deadline,
        );
        let _ = join_reader_until(
            self.readers.stderr.take(),
            StreamKind::Stderr,
            reader_deadline,
        );
    }
}

/// How long one wake may sleep: a poll interval, never past the deadline.
pub(in crate::child_session) fn poll_timeout(
    deadline: Instant,
    now: Instant,
    interval: Duration,
) -> Duration {
    interval.min(deadline.saturating_duration_since(now))
}

fn prepare_child_command(
    command: &mut Command,
    inherit_protocol: bool,
    protocol: Option<NestedGroupProtocol>,
    handshake_timeout: Duration,
) {
    if !inherit_protocol {
        for name in [
            NESTED_GROUP_REGISTRATION_FD_ENV,
            NESTED_GROUP_TOKEN_READ_FD_ENV,
            NESTED_GROUP_TOKEN_WRITE_FD_ENV,
        ] {
            command.env_remove(name);
        }
    }
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    // Captured by value so the hook only reads a Copy Duration after fork.
    let exchange_timeout = handshake_timeout;
    // The hook is async-signal-safe: setsid, setpgid, fcntl, poll, read,
    // write and getpid. A nested group stays in the monitor's session so
    // its stable anchor can join; an unmonitored child owns a session.
    sys::process::before_exec(command, move || {
        let Some(protocol) = protocol else {
            return sys::process::start_new_session();
        };
        sys::process::start_new_process_group()?;
        protocol.make_inheritable()?;
        let pid = sys::Pid::try_from(std::process::id())
            .map_err(|_| io::Error::from_raw_os_error(sys::EOVERFLOW))?;
        protocol.exchange_with_timeout(NestedGroupOperation::Register, pid, exchange_timeout)?;
        if !inherit_protocol {
            for descriptor in protocol.descriptors() {
                sys::fd::set_close_on_exec(descriptor)?;
            }
        }
        Ok(())
    });
}
