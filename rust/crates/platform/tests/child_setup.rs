//! Children that run a hook between `fork` and `exec`.
//!
//! These tests have a binary of their own because `fork` copies the whole
//! process: beside tests that open windows, GPUs and audio devices, a child can
//! inherit a system library another thread was still initializing, and macOS
//! kills it before the hook runs.
#![cfg(unix)]

use std::process::Command;

use uqm_platform::os::process::{before_exec, limit_file_size_before_exec, send_signal};
use uqm_platform::os::{signal, Pid, SIGTERM};

#[cfg(target_os = "macos")]
#[test]
fn an_accepted_sandbox_profile_lets_the_child_run() {
    let mut command = Command::new("/usr/bin/true");
    uqm_platform::macos::sandbox::restrict_candidate(
        &mut command,
        std::ffi::CString::new("(version 1) (allow default)").unwrap(),
    );
    assert!(command.status().unwrap().success());
}

#[cfg(target_os = "macos")]
#[test]
fn a_refused_sandbox_profile_fails_the_spawn() {
    let mut command = Command::new("/usr/bin/true");
    uqm_platform::macos::sandbox::restrict_candidate(
        &mut command,
        std::ffi::CString::new("not a profile").unwrap(),
    );
    // std reports a pre-exec failure without an OS code as EINVAL, so only
    // the refusal itself is observable.
    assert!(command.status().is_err());
}

#[test]
fn an_ignored_signal_is_inherited_across_exec() {
    let mut command = Command::new("/bin/sleep");
    command.arg("30");
    before_exec(&mut command, || signal::ignore(SIGTERM));
    let mut child = command.spawn().unwrap();
    let pid = Pid::try_from(child.id()).unwrap();
    send_signal(pid, SIGTERM).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        child.try_wait().unwrap().is_none(),
        "SIGTERM was not ignored"
    );
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn a_child_cannot_write_past_its_file_size_limit() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("out");
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg("trap '' XFSZ; head -c 4096 /dev/zero > \"$1\"")
        .arg("sh")
        .arg(&target);
    limit_file_size_before_exec(&mut command, 1_024);
    let status = command.status().unwrap();
    assert!(!status.success());
    assert_eq!(std::fs::metadata(&target).unwrap().len(), 1_024);
}
