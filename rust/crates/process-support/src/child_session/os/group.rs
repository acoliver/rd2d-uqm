//! The child's process group: its unreaped leader and its remaining members.

use std::io;

use super::errors::ChildSessionError;
use crate::os as sys;

#[derive(Debug)]
pub(in crate::child_session) struct LeaderAnchor {
    pub(super) pid: sys::Pid,
    pub(super) monitor_anchor_pid: Option<sys::Pid>,
    pub(super) observed: bool,
    reaped: bool,
}

impl LeaderAnchor {
    pub(in crate::child_session) fn new(
        pid: u32,
        monitor_anchor_pid: Option<sys::Pid>,
    ) -> Result<Self, ChildSessionError> {
        Ok(Self {
            pid: sys::Pid::try_from(pid).map_err(|_| {
                ChildSessionError::Wait(io::Error::other("child PID does not fit pid_t"))
            })?,
            monitor_anchor_pid,
            observed: false,
            reaped: false,
        })
    }

    pub(in crate::child_session) fn observe(&mut self) -> io::Result<bool> {
        if self.reaped {
            return Err(io::Error::other("cannot observe a reaped leader anchor"));
        }
        if self.observed {
            return Ok(true);
        }
        // WNOWAIT leaves the exact child waitable, so its PID and
        // process-group identity cannot be reused before group cleanup is
        // complete.
        match sys::process::has_exited_without_reaping(self.pid) {
            Ok(exited) => self.observed = exited,
            // A leader that no longer exists as a child is the absence this
            // observation is looking for, not a failure to observe. Cleanup
            // already treats ESRCH that way everywhere else it asks the
            // kernel about this process; ECHILD is the same answer from
            // waitid. Reporting it as an observer failure displaces the
            // failure the caller was actually trying to record.
            Err(error) if error.raw_os_error() == Some(sys::ECHILD) => self.observed = true,
            Err(error) => return Err(error),
        }
        Ok(self.observed)
    }

    fn permits_group_operation(&self) -> bool {
        !self.reaped
    }

    pub(super) fn mark_reaped(&mut self) -> Result<(), ChildSessionError> {
        if self.reaped {
            return Err(ChildSessionError::CleanupState {
                detail: "leader may be reaped only once",
            });
        }
        self.reaped = true;
        Ok(())
    }

    pub(super) fn ignored_group_members(&self) -> [sys::Pid; 2] {
        [self.pid, self.monitor_anchor_pid.unwrap_or(0)]
    }
}

/// Read the group and terminal state of a PID from the `KERN_PROC_PID`
/// record.
///
/// `proc_listpids` filters by group without reporting each process's own
/// group, and `proc_pidinfo` refuses a process that has exited but has not
/// been reaped, which is exactly the process this check must classify. The
/// record answers both questions and carries the PID, so a record that does
/// not describe the requested process is rejected rather than trusted.
#[cfg(target_os = "macos")]
fn macos_process_group_and_state(pid: sys::Pid) -> Option<(i32, bool)> {
    // Offsets within the record: kp_proc.p_stat, kp_proc.p_pid, and
    // kp_eproc.e_pgid.
    const STATE_OFFSET: usize = 36;
    const PID_OFFSET: usize = 40;
    const GROUP_OFFSET: usize = 564;
    const MINIMUM_RECORD: usize = GROUP_OFFSET + std::mem::size_of::<i32>();
    const ZOMBIE_STATE: u8 = 5;

    let record = sys::process::kernel_process_record(pid, MINIMUM_RECORD)?;
    let field = |offset: usize| -> i32 {
        let mut bytes = [0_u8; 4];
        bytes.copy_from_slice(&record[offset..offset + 4]);
        i32::from_ne_bytes(bytes)
    };
    if field(PID_OFFSET) != pid {
        return None;
    }
    Some((field(GROUP_OFFSET), record[STATE_OFFSET] == ZOMBIE_STATE))
}

#[cfg(target_os = "macos")]
pub(super) fn process_group_member(
    process_group: u32,
    ignored: &[sys::Pid],
) -> io::Result<Option<sys::Pid>> {
    let group = i32::try_from(process_group)
        .map_err(|_| io::Error::other("process group does not fit c_int"))?;
    for pid in sys::process::process_group_pids(process_group)?
        .into_iter()
        .filter(|pid| *pid > 0 && !ignored.contains(pid))
    {
        // The filter can name a process that has left the group, whose PID
        // was reused, or that has exited unreaped.
        let Some((member_group, terminal)) = macos_process_group_and_state(pid) else {
            continue;
        };
        if member_group == group && !terminal {
            return Ok(Some(pid));
        }
    }
    Ok(None)
}

#[cfg(target_os = "macos")]
#[cfg(test)]
pub(in crate::child_session) fn macos_group_and_state(pid: sys::Pid) -> Option<(i32, bool)> {
    macos_process_group_and_state(pid)
}

#[cfg(target_os = "linux")]
pub(in crate::child_session) fn linux_stat_is_live_group_member(
    stat: &str,
    process_group: u32,
) -> bool {
    let Some(after_comm) = stat.rfind(')') else {
        return false;
    };
    let mut fields = stat[after_comm + 1..].split_whitespace();
    let state = fields.next();
    let pgrp = fields.nth(1).and_then(|field| field.parse::<u32>().ok());
    state != Some("Z") && pgrp == Some(process_group)
}

#[cfg(target_os = "linux")]
pub(super) fn process_group_member(
    process_group: u32,
    ignored: &[sys::Pid],
) -> io::Result<Option<sys::Pid>> {
    for entry in std::fs::read_dir("/proc")? {
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if ignored
            .iter()
            .any(|ignored| u32::try_from(*ignored).ok() == Some(pid))
        {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if linux_stat_is_live_group_member(&stat, process_group) {
            return Ok(Some(pid as sys::Pid));
        }
    }
    Ok(None)
}

pub(super) fn process_group_has_other_members(
    process_group: u32,
    ignored: &[sys::Pid],
) -> io::Result<bool> {
    process_group_member(process_group, ignored).map(|member| member.is_some())
}

pub(super) fn signal_process_group(
    anchor: &LeaderAnchor,
    signal: std::ffi::c_int,
) -> io::Result<()> {
    assert!(
        anchor.permits_group_operation(),
        "process-group signal requires an unreaped leader anchor"
    );
    // The unreaped exact leader prevents reuse of this process-group ID.
    sys::process::send_signal_to_group(anchor.pid, signal)
}

#[cfg(test)]
mod anchor_tests;
