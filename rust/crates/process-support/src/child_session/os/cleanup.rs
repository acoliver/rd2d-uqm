//! Bounded cleanup: failure bookkeeping, partial spawns and the final reap.

use std::io::{self, ErrorKind};
use std::process::{Child, ExitStatus};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::errors::{ChildSessionError, StreamKind};
use super::group::{process_group_has_other_members, signal_process_group, LeaderAnchor};
use crate::child_session::output::{partial_reader_error, DrainResult};
use crate::child_session::{NestedGroupOperation, NestedGroupProtocol};
use crate::os as sys;

pub(super) fn group_wait_exhausted_detail(
    anchor: &LeaderAnchor,
    member: Option<sys::Pid>,
) -> String {
    format!(
        "group {} cleanup grace exhausted: leader_observed={}, live_member={member:?}, ignored={:?}",
        anchor.pid, anchor.observed, anchor.ignored_group_members()
    )
}

pub(super) fn record_group_wait_result(
    result: Result<Option<String>, ChildSessionError>,
    failure: &mut Option<ChildSessionError>,
    cleanup_diagnostics: &mut Vec<String>,
) -> bool {
    match result {
        Ok(None) => true,
        Ok(Some(detail)) => {
            cleanup_diagnostics.push(detail);
            false
        }
        Err(error) => {
            remember_cleanup_failure(failure, cleanup_diagnostics, error);
            false
        }
    }
}

pub(super) fn partial_spawn_failure(
    primary: ChildSessionError,
    cleanup: Result<(), ChildSessionError>,
) -> ChildSessionError {
    match cleanup {
        Ok(()) => primary,
        Err(cleanup) => ChildSessionError::PartialSpawn {
            primary: Box::new(primary),
            cleanup: Box::new(cleanup),
        },
    }
}

pub(super) fn remember_cleanup_failure(
    failure: &mut Option<ChildSessionError>,
    cleanup_diagnostics: &mut Vec<String>,
    error: ChildSessionError,
) {
    cleanup_diagnostics.push(format!("{error:?}"));
    remember_first_failure(failure, error);
}

fn append_cleanup_failure(failure: &mut Option<ChildSessionError>, error: ChildSessionError) {
    *failure = Some(match failure.take() {
        None => error,
        Some(first) => partial_spawn_failure(first, Err(error)),
    });
}

fn remember_first_failure(failure: &mut Option<ChildSessionError>, error: ChildSessionError) {
    if failure.is_none() {
        *failure = Some(error);
    }
}

pub(in crate::child_session) fn cleanup_partial_spawn(
    child: &mut Child,
    anchor: &mut LeaderAnchor,
    protocol: Option<NestedGroupProtocol>,
    grace: Duration,
    stdout: Option<JoinHandle<DrainResult>>,
    stderr: Option<JoinHandle<DrainResult>>,
) -> Result<(), ChildSessionError> {
    cleanup_partial_spawn_with_inspector(
        child,
        anchor,
        protocol,
        grace,
        stdout,
        stderr,
        process_group_has_other_members,
    )
}

pub(in crate::child_session) fn cleanup_partial_spawn_with_inspector<F>(
    child: &mut Child,
    anchor: &mut LeaderAnchor,
    protocol: Option<NestedGroupProtocol>,
    grace: Duration,
    stdout: Option<JoinHandle<DrainResult>>,
    stderr: Option<JoinHandle<DrainResult>>,
    mut inspect_group: F,
) -> Result<(), ChildSessionError>
where
    F: FnMut(u32, &[sys::Pid]) -> io::Result<bool>,
{
    let process_group = u32::try_from(anchor.pid).unwrap_or(0);
    let ignored = anchor.ignored_group_members();
    let mut failure = None;
    let mut group_empty = partial_group_is_empty(
        anchor,
        process_group,
        &ignored,
        &mut inspect_group,
        &mut failure,
    );
    for signal in [sys::SIGTERM, sys::SIGKILL] {
        if !group_empty {
            group_empty = stop_partial_group(
                anchor,
                signal,
                process_group,
                &ignored,
                grace,
                &mut inspect_group,
                &mut failure,
            );
        }
    }
    let reader_deadline = Instant::now()
        .checked_add(grace)
        .unwrap_or_else(Instant::now);
    for (handle, stream) in [(stdout, StreamKind::Stdout), (stderr, StreamKind::Stderr)] {
        if let Some(error) = partial_reader_error(handle, stream, reader_deadline) {
            append_cleanup_failure(&mut failure, error);
        }
    }
    if group_empty {
        if let Some(protocol) = protocol {
            if let Err(error) = protocol.exchange(NestedGroupOperation::Unregister, anchor.pid) {
                append_cleanup_failure(&mut failure, ChildSessionError::Registration(error));
            }
        }
    } else {
        append_cleanup_failure(
            &mut failure,
            ChildSessionError::Orphan { pid: process_group },
        );
    }
    match reap_until(child, anchor.pid as u32, grace) {
        Ok(_) => {
            if let Err(error) = anchor.mark_reaped() {
                append_cleanup_failure(&mut failure, error);
            }
        }
        Err(error) => append_cleanup_failure(&mut failure, error),
    }
    failure.map_or(Ok(()), Err)
}

/// Whether the group has no other members yet. A failed check counts as occupied.
fn partial_group_is_empty<F>(
    anchor: &mut LeaderAnchor,
    process_group: u32,
    ignored: &[sys::Pid],
    inspect_group: &mut F,
    failure: &mut Option<ChildSessionError>,
) -> bool
where
    F: FnMut(u32, &[sys::Pid]) -> io::Result<bool>,
{
    match anchor.observe() {
        Ok(_) if anchor.observed => match inspect_group(process_group, ignored) {
            Ok(has_others) => !has_others,
            Err(error) if error.raw_os_error() == Some(sys::ESRCH) => true,
            Err(error) => {
                append_cleanup_failure(failure, ChildSessionError::ProcessGroup(error));
                false
            }
        },
        Ok(_) => false,
        Err(error) => {
            append_cleanup_failure(failure, ChildSessionError::Observer(error));
            false
        }
    }
}

/// Signal the group, then wait up to `grace` for it to empty.
fn stop_partial_group<F>(
    anchor: &mut LeaderAnchor,
    signal: i32,
    process_group: u32,
    ignored: &[sys::Pid],
    grace: Duration,
    inspect_group: &mut F,
    failure: &mut Option<ChildSessionError>,
) -> bool
where
    F: FnMut(u32, &[sys::Pid]) -> io::Result<bool>,
{
    if let Err(error) = signal_process_group(anchor, signal) {
        if error.raw_os_error() != Some(sys::ESRCH) {
            append_cleanup_failure(
                failure,
                ChildSessionError::Signal {
                    pid: process_group,
                    signal,
                    error,
                },
            );
        }
    }
    match wait_for_partial_group(anchor, process_group, ignored, grace, inspect_group) {
        Ok(empty) => empty,
        Err(error) => {
            append_cleanup_failure(failure, ChildSessionError::ProcessGroup(error));
            false
        }
    }
}

fn wait_for_partial_group<F>(
    anchor: &mut LeaderAnchor,
    process_group: u32,
    ignored: &[sys::Pid],
    duration: Duration,
    inspect_group: &mut F,
) -> io::Result<bool>
where
    F: FnMut(u32, &[sys::Pid]) -> io::Result<bool>,
{
    let deadline = Instant::now()
        .checked_add(duration)
        .unwrap_or_else(Instant::now);
    while Instant::now() < deadline {
        anchor.observe()?;
        if anchor.observed {
            match inspect_group(process_group, ignored) {
                Ok(false) => return Ok(true),
                Ok(true) => {}
                Err(error) if error.raw_os_error() == Some(sys::ESRCH) => return Ok(true),
                Err(error) => return Err(error),
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(false)
}

pub(super) fn reap_until(
    child: &mut Child,
    pid: u32,
    duration: Duration,
) -> Result<ExitStatus, ChildSessionError> {
    let deadline = Instant::now()
        .checked_add(duration)
        .unwrap_or_else(Instant::now);
    match reap_until_with(deadline, || child.try_wait()).map_err(ChildSessionError::Wait)? {
        Some(status) => Ok(status),
        None => Err(ChildSessionError::ReapTimeout { pid }),
    }
}

pub(super) fn reap_until_with<T, F>(deadline: Instant, mut try_wait: F) -> io::Result<Option<T>>
where
    F: FnMut() -> io::Result<Option<T>>,
{
    loop {
        match try_wait() {
            Ok(Some(status)) => return Ok(Some(status)),
            Ok(None) if Instant::now() >= deadline => return Ok(None),
            Ok(None) => thread::sleep(
                Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now())),
            ),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}
