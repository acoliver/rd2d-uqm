use super::*;
use std::process::Command;
use std::time::Duration;
use tempfile::TempDir;

use crate::os as sys;

#[cfg(target_os = "macos")]
#[test]
fn macos_record_classifies_an_exited_child_as_terminal_in_this_group() {
    let mut child = std::process::Command::new("/usr/bin/true")
        .spawn()
        .expect("spawn immediate-exit child");
    let child_pid = sys::Pid::try_from(child.id()).expect("child pid");
    let (own_group, _) =
        super::os::macos_group_and_state(sys::Pid::try_from(std::process::id()).unwrap())
            .expect("record for this process");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let (group, terminal) =
            super::os::macos_group_and_state(child_pid).expect("record for exited child");
        if terminal {
            assert_eq!(group, own_group);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "child never reached a terminal state"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    child.wait().expect("reap exited child");
}

#[test]
fn leader_only_outer_completion_preserves_non_unix_exit_and_timeout_policy() {
    let child = Command::new("sh").args(["-c", "exit 7"]).spawn().unwrap();
    let (status, timed_out) = finish_outer_child(child, Duration::from_secs(5)).unwrap();
    assert_eq!(status.code(), Some(7));
    assert!(!timed_out);
    let child = Command::new("sleep").arg("30").spawn().unwrap();
    let (status, timed_out) = finish_outer_child(child, Duration::from_millis(20)).unwrap();
    assert!(!status.success());
    assert!(timed_out);
}

fn first_error(mut error: &ChildSessionError) -> &ChildSessionError {
    while let ChildSessionError::PartialSpawn { primary, .. } = error {
        error = primary;
    }
    error
}

#[test]
fn linux_stat_parser_handles_spaces_parentheses_and_field_22() {
    let stat =
        "42 (worker name) with ) chars) R 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 250 20";
    assert_eq!(parse_linux_proc_start_micros(stat, 100), Some(2_500_000));
}

#[test]
fn linux_stat_parser_rejects_short_invalid_and_overflowing_values() {
    assert_eq!(parse_linux_proc_start_micros("42 (x) R 1 2", 100), None);
    assert_eq!(
        parse_linux_proc_start_micros(
            "42 (x) R 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 nope",
            100
        ),
        None
    );
    let overflow = format!(
        "42 (x) R 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 {}",
        u64::MAX
    );
    assert_eq!(parse_linux_proc_start_micros(&overflow, 100), None);
    assert_eq!(parse_linux_proc_start_micros("42 (x) R", 0), None);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_group_membership_ignores_terminal_processes() {
    assert!(super::os::linux_stat_is_live_group_member(
        "42 (live worker) S 1 599 0",
        599
    ));
    assert!(!super::os::linux_stat_is_live_group_member(
        "42 (terminal worker) Z 1 599 0",
        599
    ));
    assert!(!super::os::linux_stat_is_live_group_member(
        "42 (other group) S 1 600 0",
        599
    ));
}

fn make_config(dir: &TempDir, timeout: Duration, grace: Duration) -> ChildSessionConfig {
    let command = Command::new("sh");
    ChildSessionConfig {
        stdout_log: dir.path().join("out.log"),
        stderr_log: dir.path().join("err.log"),
        stdout_budget: 1 << 20,
        stderr_budget: 1 << 20,
        timeout,
        grace,
        executable_digest: command_executable_digest(&command).expect("digest sh"),
    }
}

fn delayed_command(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", &format!("sleep 1; {script}")]);
    command
}

#[test]
fn normal_completion_exit_zero() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let cmd = delayed_command("exit 0");
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let receipt = session.finish().expect("finish");
    assert_eq!(receipt.exit_code, Some(0));
    assert!(!receipt.term_sent);
    assert!(!receipt.kill_sent);
    assert!(receipt.output_drained);
    assert!(receipt.orphan_check_passed);
}

#[test]
fn observer_receives_only_the_exact_child_identity() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let mut command = Command::new("sh");
    command.args(["-c", "sleep 0.05; exit 0"]);
    let session = ChildSession::spawn(command, config).expect("spawn");
    let expected = session.identity().clone();
    let mut observations = 0;
    let receipt = session
        .finish_observing(|identity| {
            assert_eq!(identity, &expected);
            observations += 1;
            Ok(())
        })
        .expect("finish");
    assert!(observations > 0);
    assert_eq!(receipt.identity, expected);
    assert!(receipt.orphan_check_passed);
}

#[test]
fn observer_failure_stops_and_reaps_the_exact_child() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let mut command = Command::new("sh");
    command.args(["-c", "sleep 10"]);
    let session = ChildSession::spawn(command, config).expect("spawn");
    let failure = session
        .finish_observing(|_| Err(std::io::Error::other("observation failed")))
        .expect_err("observer failure");
    assert!(matches!(failure.error, ChildSessionError::Observer(_)));
    assert!(failure.receipt.term_sent);
    assert!(failure.receipt.orphan_check_passed);
}

/// Records the timeout each wait was given and answers with `respond`.
struct ScriptedWake<F: Fn(Duration) -> io::Result<()>> {
    calls: std::sync::Mutex<Vec<Duration>>,
    respond: F,
}

impl<F: Fn(Duration) -> io::Result<()>> ScriptedWake<F> {
    fn new(respond: F) -> Self {
        Self {
            calls: std::sync::Mutex::new(Vec::new()),
            respond,
        }
    }

    fn calls(&self) -> Vec<Duration> {
        self.calls.lock().unwrap().clone()
    }
}

impl<F: Fn(Duration) -> io::Result<()>> ChangeWait for ScriptedWake<F> {
    fn wait(&self, timeout: Duration) -> io::Result<()> {
        self.calls.lock().unwrap().push(timeout);
        (self.respond)(timeout)
    }
}

#[test]
fn immediate_wake_cannot_defeat_the_deadline_and_never_gets_more_than_a_poll() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_millis(50), Duration::from_secs(1));
    let mut command = Command::new("sh");
    command.args(["-c", "sleep 10"]);
    let session = ChildSession::spawn(command, config).expect("spawn");
    let wake = ScriptedWake::new(|_| Ok(()));
    let micros = Duration::from_micros;
    // The first read starts the deadline; each iteration then reads the
    // clock for the pre-observer check, the post-observer check and the
    // wait. The last iteration is cut short by the deadline.
    let base = std::time::Instant::now();
    let offsets = [
        micros(0),
        micros(0),
        micros(0),
        micros(0),
        micros(10_000),
        micros(10_000),
        micros(49_500),
        micros(50_000),
    ];
    let reads = std::cell::Cell::new(0);
    let clock = || {
        let read = reads.get();
        reads.set(read + 1);
        base + offsets[read]
    };
    let failure = session
        .finish_observing_with_clock(|_| Ok(()), &wake, &clock)
        .expect_err("an always-ready wake must still time out");
    assert!(matches!(
        failure.error,
        ChildSessionError::Timeout {
            term_sent: true,
            ..
        }
    ));
    assert!(failure.receipt.orphan_check_passed);
    assert_eq!(reads.get(), offsets.len());
    let deadline = base + micros(50_000);
    let timeouts = wake.calls();
    assert_eq!(timeouts, vec![SleepWait.poll_interval(), micros(500)]);
    for (offset, timeout) in [micros(0), micros(49_500)].into_iter().zip(&timeouts) {
        let now = base + offset;
        assert_eq!(
            *timeout,
            os::poll_timeout(deadline, now, wake.poll_interval())
        );
        assert!(now + *timeout <= deadline);
    }
}

#[test]
fn poll_timeout_is_one_poll_clamped_to_the_time_left() {
    let base = std::time::Instant::now();
    let deadline = base + Duration::from_millis(10);
    assert_eq!(
        os::poll_timeout(deadline, base, SleepWait.poll_interval()),
        SleepWait.poll_interval()
    );
    assert_eq!(
        os::poll_timeout(
            deadline,
            deadline - Duration::from_micros(300),
            SleepWait.poll_interval()
        ),
        Duration::from_micros(300)
    );
    assert_eq!(
        os::poll_timeout(deadline, deadline, SleepWait.poll_interval()),
        Duration::ZERO
    );
    assert_eq!(
        os::poll_timeout(
            deadline,
            deadline + Duration::from_millis(5),
            SleepWait.poll_interval()
        ),
        Duration::ZERO
    );
}

#[test]
fn wake_failure_stops_and_reaps_the_exact_child() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let mut command = Command::new("sh");
    command.args(["-c", "sleep 10"]);
    let session = ChildSession::spawn(command, config).expect("spawn");
    let wake = ScriptedWake::new(|_| Err(io::Error::other("wake failed")));
    let failure = session
        .finish_observing_with_wake(|_| Ok(()), &wake)
        .expect_err("wake failure");
    assert!(
        matches!(&failure.error, ChildSessionError::Observer(error) if error.to_string() == "wake failed"),
        "{:?}",
        failure.error
    );
    assert!(failure.receipt.term_sent);
    assert!(failure.receipt.orphan_check_passed);
}

#[test]
fn interrupted_wake_counts_as_a_wake() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    // The child exits only once the wake has been called, so the supervisor
    // cannot see it exit before its first wait however slow the host is.
    let released = dir.path().join("released");
    let mut command = Command::new("sh");
    command.args([
        "-c",
        "until [ -e \"$1\" ]; do sleep 0.01; done; exit 0",
        "sh",
    ]);
    command.arg(&released);
    let session = ChildSession::spawn(command, config).expect("spawn");
    let wake = ScriptedWake::new(|_| {
        std::fs::write(&released, b"").expect("release the child");
        Err(io::Error::from(io::ErrorKind::Interrupted))
    });
    let receipt = session
        .finish_observing_with_wake(|_| Ok(()), &wake)
        .expect("an interrupted wake is not an error");
    assert_eq!(receipt.exit_code, Some(0));
    assert!(!wake.calls().is_empty());
}

#[test]
fn child_exit_is_detected_while_the_wake_sleeps() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let mut command = Command::new("sh");
    command.args(["-c", "sleep 0.05; exit 0"]);
    let session = ChildSession::spawn(command, config).expect("spawn");
    let wake = ScriptedWake::new(|timeout| {
        std::thread::sleep(timeout);
        Ok(())
    });
    let receipt = session
        .finish_observing_with_wake(|_| Ok(()), &wake)
        .expect("finish");
    assert_eq!(receipt.exit_code, Some(0));
    assert!(!receipt.term_sent);
    assert!(receipt.orphan_check_passed);
}

#[test]
fn nested_registration_is_bounded_by_the_handshake_budget_not_a_fixed_constant() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(60), Duration::from_secs(1));
    use std::os::fd::AsRawFd as _;
    let (registration_reader, registration_writer) = std::io::pipe().expect("registration pipe");
    let (token_reader, token_writer) = std::io::pipe().expect("token pipe");
    // Nothing ever writes the token, so the monitor "never answers".
    let protocol = NestedGroupProtocol::new(
        registration_writer.as_raw_fd(),
        token_reader.as_raw_fd(),
        token_writer.as_raw_fd(),
    );
    let started = std::time::Instant::now();
    let result = ChildSession::spawn_with_handshake(
        Command::new("sh"),
        config,
        true,
        Some(protocol),
        Duration::from_millis(50),
    );
    let elapsed = started.elapsed();
    drop((
        registration_reader,
        registration_writer,
        token_reader,
        token_writer,
    ));
    let error = match result {
        Ok(session) => panic!(
            "registration unexpectedly succeeded for pid {}",
            session.pid()
        ),
        Err(error) => error,
    };
    assert!(
        matches!(
            &error,
            ChildSessionError::Spawn(source) if source.raw_os_error() == Some(sys::ETIMEDOUT)
        ),
        "a stalled monitor must time out registration, got {error:?}"
    );
    assert!(
        elapsed < Duration::from_secs(4),
        "registration must honour the 50ms handshake budget, not a fixed 5s: {elapsed:?}"
    );
}

#[test]
fn observer_returning_after_deadline_cannot_turn_timeout_into_success() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_millis(10), Duration::from_secs(1));
    let mut command = Command::new("sh");
    command.args(["-c", "sleep 10"]);
    let session = ChildSession::spawn(command, config).expect("spawn");
    let failure = session
        .finish_observing(|_| {
            std::thread::sleep(Duration::from_millis(50));
            Ok(())
        })
        .expect_err("observer overrun must preserve timeout");
    assert!(matches!(
        failure.error,
        ChildSessionError::Timeout {
            term_sent: true,
            ..
        }
    ));
    assert!(failure.receipt.term_sent);
    assert!(failure.receipt.orphan_check_passed);
}

#[test]
fn normal_completion_exit_nonzero() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let cmd = delayed_command("exit 1");
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let receipt = session.finish().expect("finish");
    assert_eq!(receipt.exit_code, Some(1));
}

#[test]
fn stdout_drained_to_file() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let cmd = delayed_command("printf 'hello-stdout'");
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let receipt = session.finish().expect("finish");
    assert_eq!(receipt.exit_code, Some(0));
    assert_eq!(receipt.stdout_bytes, 12);
    let content = std::fs::read_to_string(dir.path().join("out.log")).expect("read log");
    assert_eq!(content, "hello-stdout");
}

#[test]
fn stderr_drained_to_file() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let cmd = delayed_command("printf 'hello-stderr' >&2");
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let receipt = session.finish().expect("finish");
    assert_eq!(receipt.exit_code, Some(0));
    assert_eq!(receipt.stderr_bytes, 12);
    let content = std::fs::read_to_string(dir.path().join("err.log")).expect("read log");
    assert_eq!(content, "hello-stderr");
}

#[test]
fn stdout_and_stderr_both_drained() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let cmd = delayed_command("printf 'OUT'; printf 'ERR' >&2");
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let receipt = session.finish().expect("finish");
    assert_eq!(receipt.stdout_bytes, 3);
    assert_eq!(receipt.stderr_bytes, 3);
}

#[test]
fn timeout_sends_sigterm_then_sigkill() {
    let dir = TempDir::new().expect("tempdir");
    // Short timeout, short grace, child ignores SIGTERM.
    let config = make_config(&dir, Duration::from_millis(200), Duration::from_millis(200));
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "trap '' TERM; while :; do :; done"]);
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let failure = session.finish().expect_err("expected timeout error");
    assert!(failure.receipt.output_drained);
    assert!(failure.receipt.orphan_check_passed);
    match failure.error {
        ChildSessionError::Timeout {
            term_sent,
            kill_sent,
        } => {
            assert!(term_sent, "SIGTERM should have been sent");
            assert!(kill_sent, "SIGKILL should have been sent");
        }
        other => panic!("expected Timeout, got {other:?}"),
    }
}

#[test]
fn timeout_sends_sigterm_child_exits() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_millis(200), Duration::from_secs(2));
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "trap 'exit 42' TERM; while :; do :; done"]);
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let failure = session.finish().expect_err("expected timeout error");
    assert!(failure.receipt.output_drained);
    assert!(failure.receipt.orphan_check_passed);
    // Child exits on SIGTERM via trap → Timeout with term_sent=true.
    match failure.error {
        ChildSessionError::Timeout {
            term_sent,
            kill_sent,
        } => {
            assert!(term_sent);
            assert!(!kill_sent, "SIGKILL should not have been needed");
        }
        other => panic!("expected Timeout, got {other:?}"),
    }
}

#[test]
fn byte_budgets_are_inclusive_and_independent_for_each_stream() {
    for (stdout_budget, stderr_budget, script, expected_overflow) in [
        (10, 10, "printf 'AAAAAAAAAA'; printf 'BBBBBBBBBB' >&2", None),
        (9, 10, "printf 'AAAAAAAAAA'", Some(StreamKind::Stdout)),
        (10, 9, "printf 'BBBBBBBBBB' >&2", Some(StreamKind::Stderr)),
    ] {
        let dir = TempDir::new().expect("tempdir");
        let mut config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
        config.stdout_budget = stdout_budget;
        config.stderr_budget = stderr_budget;
        let session = ChildSession::spawn(delayed_command(script), config).expect("spawn");
        let receipt = match (expected_overflow, session.finish()) {
            (None, Ok(receipt)) => {
                assert_eq!(receipt.exit_code, Some(0));
                assert!(!receipt.term_sent);
                assert!(!receipt.kill_sent);
                assert!(receipt.cleanup_diagnostics.is_empty());
                receipt
            }
            (Some(expected), Err(failure)) => {
                assert!(matches!(
                    failure.error,
                    ChildSessionError::BudgetExceeded { stream } if stream == expected
                ));
                *failure.receipt
            }
            (expected, result) => {
                panic!("expected overflow {expected:?}, got {result:?}")
            }
        };
        let (expected_stdout, expected_stderr): (&[u8], &[u8]) = match expected_overflow {
            None => (b"AAAAAAAAAA", b"BBBBBBBBBB"),
            Some(StreamKind::Stdout) => (b"AAAAAAAAA", b""),
            Some(StreamKind::Stderr) => (b"", b"BBBBBBBBB"),
        };
        assert_eq!(
            std::fs::read(dir.path().join("out.log")).unwrap(),
            expected_stdout
        );
        assert_eq!(
            std::fs::read(dir.path().join("err.log")).unwrap(),
            expected_stderr
        );
        assert_eq!(
            receipt.stdout_bytes,
            u64::try_from(expected_stdout.len()).unwrap()
        );
        assert_eq!(
            receipt.stderr_bytes,
            u64::try_from(expected_stderr.len()).unwrap()
        );
        assert!(receipt.reaped_status.is_some());
        assert!(receipt.output_drained);
        assert!(receipt.orphan_check_passed);
    }
}

#[test]
fn byte_budget_exceeded_on_stdout() {
    let dir = TempDir::new().expect("tempdir");
    let mut config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    config.stdout_budget = 4; // tiny budget
    let cmd = delayed_command("printf 'AAAAAAAAAA'"); // 10 bytes > 4
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let failure = session.finish().expect_err("expected budget error");
    assert!(failure.receipt.output_drained);
    assert!(failure.receipt.orphan_check_passed);
    assert_eq!(failure.receipt.stdout_bytes, 4);
    match failure.error {
        ChildSessionError::BudgetExceeded { stream } => {
            assert_eq!(stream, StreamKind::Stdout);
        }
        other => panic!("expected BudgetExceeded, got {other:?}"),
    }
}

#[test]
fn byte_budget_exceeded_on_stderr() {
    let dir = TempDir::new().expect("tempdir");
    let mut config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    config.stderr_budget = 4;
    let cmd = delayed_command("printf 'BBBBBBBBBB' >&2");
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let failure = session.finish().expect_err("expected budget error");
    assert!(failure.receipt.output_drained);
    assert!(failure.receipt.orphan_check_passed);
    assert_eq!(failure.receipt.stderr_bytes, 4);
    match failure.error {
        ChildSessionError::BudgetExceeded { stream } => {
            assert_eq!(stream, StreamKind::Stderr);
        }
        other => panic!("expected BudgetExceeded, got {other:?}"),
    }
}
#[test]
fn unbounded_writer_tiny_budget_is_stopped_reaped_and_drained_promptly() {
    let dir = TempDir::new().expect("tempdir");
    let mut config = make_config(&dir, Duration::from_secs(10), Duration::from_millis(100));
    config.stdout_budget = 16;
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "while :; do printf '1234567890'; done"]);
    let started = std::time::Instant::now();
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let failure = session.finish().expect_err("budget must terminate writer");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(matches!(
        failure.error,
        ChildSessionError::BudgetExceeded {
            stream: StreamKind::Stdout
        }
    ));
    assert_eq!(failure.receipt.stdout_bytes, 16);
    assert!(failure.receipt.term_sent || failure.receipt.kill_sent);
    assert!(failure.receipt.output_drained);
    assert!(failure.receipt.orphan_check_passed);
}

#[test]
fn identity_captures_pid_and_start_time() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let cmd = delayed_command("exit 0");
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let id = session.identity();
    assert!(id.pid > 0);
    // start_time should be a numeric string (microseconds), not "unknown".
    assert_ne!(id.start_time, "unknown");
    assert!(
        id.start_time.parse::<u64>().is_ok(),
        "start_time should be numeric"
    );
    assert_eq!(
        id.executable_digest,
        command_executable_digest(&Command::new("sh")).expect("digest sh")
    );
    let _ = session.finish();
}

#[test]
fn identity_survives_a_child_that_exits_before_it_is_captured() {
    let mut child = Command::new("/usr/bin/true")
        .spawn()
        .expect("spawn immediate-exit child");
    let pid = child.id();
    // Observing leaves the child waitable, so its PID stays pinned while unreaped.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !sys::process::has_exited_without_reaping(sys::Pid::try_from(pid).unwrap())
        .expect("observe child")
    {
        assert!(
            std::time::Instant::now() < deadline,
            "child must reach a terminal state"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    let identity = capture_identity(pid, "deadbeef").expect("identity of an exited child");
    assert_eq!(identity.pid, pid);
    assert!(
        identity
            .start_time
            .parse::<u64>()
            .is_ok_and(|start| start > 0),
        "start_time should be numeric: {}",
        identity.start_time
    );

    child.wait().expect("reap exited child");
}

#[test]
fn drop_backstop_kills_orphan() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(10), Duration::from_millis(100));
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "while :; do :; done"]);
    // Intentionally do NOT call finish(); let Drop clean up.
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let pid = session.pid();
    drop(session);
    // After Drop, the child should be dead.
    let alive = sys::process::exists(pid as sys::Pid).expect("probe child");
    assert!(!alive, "child should be killed by Drop backstop");
    assert!(
        !dir.path().join(super::os::RUN_LOCK_RECORD_NAME).exists(),
        "Drop must release the run-output owner record"
    );
}

#[test]
fn log_file_must_not_exist() {
    let dir = TempDir::new().expect("tempdir");
    let log_path = dir.path().join("out.log");
    std::fs::write(&log_path, "pre-existing").expect("write");
    let cmd = Command::new("true");
    let config = ChildSessionConfig {
        stdout_log: log_path,
        stderr_log: dir.path().join("err.log"),
        stdout_budget: 1 << 20,
        stderr_budget: 1 << 20,
        timeout: Duration::from_secs(5),
        grace: Duration::from_secs(2),
        executable_digest: command_executable_digest(&cmd).expect("digest true"),
    };
    let error = match ChildSession::spawn(cmd, config) {
        Ok(session) => panic!("log setup unexpectedly spawned pid {}", session.pid()),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        ChildSessionError::LogOpen {
            stream: StreamKind::Stdout,
            ..
        }
    ));
    assert!(!dir.path().join("err.log").exists());
}

#[test]
fn receipt_contains_identity() {
    let dir = TempDir::new().expect("tempdir");
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_secs(2));
    let cmd = delayed_command("exit 0");
    let session = ChildSession::spawn(cmd, config).expect("spawn");
    let expected_identity = session.identity().clone();
    let receipt = session.finish().expect("finish");
    assert_eq!(receipt.identity, expected_identity);
}

fn command_with_pipe_holding_descendant(pid_file: &std::path::Path, ignore_term: bool) -> Command {
    let mut command = Command::new("sh");
    command
        .env("DESCENDANT_PID_FILE", pid_file)
        .env(
            "DESCENDANT_IGNORE_TERM",
            if ignore_term { "1" } else { "0" },
        )
        .args([
            "-c",
            "sh -c 'trap \"\" HUP; if [ \"$DESCENDANT_IGNORE_TERM\" = 1 ]; then trap \"\" TERM; fi; printf descendant-stdout; printf descendant-stderr >&2; printf %s \"$$\" > \"$DESCENDANT_PID_FILE\"; while :; do sleep 1; done' & while [ ! -s \"$DESCENDANT_PID_FILE\" ]; do sleep 0.01; done; sleep 0.05; exit 0",
        ]);
    command
}

fn read_pid(path: &std::path::Path) -> u32 {
    std::fs::read_to_string(path)
        .expect("read descendant pid")
        .parse()
        .expect("parse descendant pid")
}

fn process_is_live(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        let stat = match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
            Err(_) => return true,
        };
        let Some(after_comm) = stat.rfind(')') else {
            return true;
        };
        stat[after_comm + 1..].split_whitespace().next() != Some("Z")
    }

    #[cfg(not(target_os = "linux"))]
    {
        sys::process::exists(pid as sys::Pid).unwrap_or(true)
    }
}

#[test]
fn direct_exit_terminates_descendant_holding_both_output_pipes() {
    let dir = TempDir::new().expect("tempdir");
    let pid_file = dir.path().join("descendant.pid");
    // The grace also bounds the reader join, so it must exceed scheduling
    // jitter on a loaded machine, as in the sibling test below.
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_millis(500));
    let command = command_with_pipe_holding_descendant(&pid_file, false);
    let session = ChildSession::spawn(command, config).expect("spawn");

    let receipt = session.finish().expect("finish");
    let descendant_pid = read_pid(&pid_file);

    assert_eq!(receipt.exit_code, Some(0));
    assert!(receipt.term_sent);
    assert!(!receipt.kill_sent);
    assert!(receipt.output_drained);
    assert!(receipt.orphan_check_passed);
    assert!(!process_is_live(descendant_pid));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.log")).expect("read stdout log"),
        "descendant-stdout"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("err.log")).expect("read stderr log"),
        "descendant-stderr"
    );
}

#[test]
fn direct_exit_kills_term_ignoring_descendant_without_blocking_readers() {
    let dir = TempDir::new().expect("tempdir");
    let pid_file = dir.path().join("descendant.pid");
    // The grace also bounds the reader join, so it must exceed scheduling
    // jitter on a loaded machine. The elapsed-time assertion below is what
    // proves the readers are not blocked.
    let config = make_config(&dir, Duration::from_secs(5), Duration::from_millis(500));
    let command = command_with_pipe_holding_descendant(&pid_file, true);
    let started = std::time::Instant::now();
    let session = ChildSession::spawn(command, config).expect("spawn");

    let receipt = session.finish().expect("finish");
    let descendant_pid = read_pid(&pid_file);

    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(receipt.exit_code, Some(0));
    assert!(receipt.term_sent);
    assert!(receipt.kill_sent);
    assert!(receipt.output_drained);
    assert!(receipt.orphan_check_passed);
    assert!(!process_is_live(descendant_pid));
}

fn partial_cleanup_child(seconds: &str) -> (std::process::Child, super::os::LeaderAnchor) {
    let mut command = Command::new("/bin/sleep");
    command.arg(seconds);
    sys::process::before_exec(&mut command, sys::process::start_new_session);
    let child = command.spawn().expect("spawn isolated cleanup child");
    let anchor = super::os::LeaderAnchor::new(child.id(), None).expect("create leader anchor");
    (child, anchor)
}

/// A leader reaped before cleanup runs must not displace the failure the
/// caller was trying to report.
///
/// This is the condition behind the intermittent coverage failure on
/// macOS: waitid answers ECHILD for an already-reaped child, and treating
/// that as an observer failure means the group inspector never runs, so
/// its error is never recorded.
#[test]
fn a_leader_reaped_before_cleanup_still_reports_the_inspection_failure() {
    let (mut child, mut anchor) = partial_cleanup_child("10");
    // Something else reaped the leader first.
    child.kill().expect("kill cleanup child");
    child.wait().expect("reap cleanup child");

    assert!(
        anchor
            .observe()
            .expect("a departed leader is not an observation failure"),
        "a reaped leader must read as observed"
    );

    let error = super::os::cleanup_partial_spawn_with_inspector(
        &mut child,
        &mut anchor,
        Some(NestedGroupProtocol::new(-1, -1, -1)),
        Duration::from_millis(50),
        None,
        None,
        |_, _| Err(std::io::Error::from_raw_os_error(sys::EIO)),
    )
    .expect_err("inspection failure must be retained");
    assert!(
        matches!(
            first_error(&error),
            super::os::ChildSessionError::ProcessGroup(_)
        ),
        "the retained failure must be the inspection error, got {error:?}"
    );
    assert!(error
        .to_string()
        .contains("cleanup: process group still has members"));
}

fn assert_exact_child_reaped(pid: u32) {
    let result = sys::process::has_exited_without_reaping(pid as sys::Pid);
    assert!(
        matches!(&result, Err(error) if error.raw_os_error() == Some(sys::ECHILD)),
        "a reaped child is no longer waitable, got {result:?}"
    );
}

#[test]
fn partial_cleanup_accepts_an_already_exited_leader_and_reaps_it() {
    let (mut child, mut anchor) = partial_cleanup_child("0.01");
    let pid = child.id();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !anchor.observe().expect("observe cleanup child") {
        assert!(
            std::time::Instant::now() < deadline,
            "cleanup child did not exit"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    super::os::cleanup_partial_spawn(
        &mut child,
        &mut anchor,
        None,
        Duration::from_millis(100),
        None,
        None,
    )
    .expect("clean already-exited child");
    assert_exact_child_reaped(pid);
}

#[test]
fn partial_cleanup_reaps_after_reader_join_failure_without_touching_unrelated_group() {
    let (mut child, mut anchor) = partial_cleanup_child("10");
    let pid = child.id();
    let (mut unrelated, _) = partial_cleanup_child("10");
    let reader =
        std::thread::spawn(|| -> super::os::DrainResult { panic!("injected reader failure") });

    // The reader panics immediately, but the deadline is the grace
    // period, and under a loaded runner the join can lose that race.
    // One second leaves the assertion about the JoinPanic intact.
    let error = super::os::cleanup_partial_spawn(
        &mut child,
        &mut anchor,
        None,
        Duration::from_secs(1),
        Some(reader),
        None,
    )
    .expect_err("reader failure must be reported after cleanup");
    assert!(matches!(
        error,
        super::os::ChildSessionError::JoinPanic {
            stream: super::os::StreamKind::Stdout
        }
    ));
    assert_exact_child_reaped(pid);
    assert!(unrelated.try_wait().expect("inspect unrelated").is_none());
    unrelated.kill().expect("kill unrelated");
    unrelated.wait().expect("reap unrelated");
}

#[test]
fn partial_cleanup_reaps_after_group_inspection_failure_and_retains_registration() {
    let (mut child, mut anchor) = partial_cleanup_child("10");
    let pid = child.id();
    let invalid_protocol = NestedGroupProtocol::new(-1, -1, -1);
    // The inspector is reached only once the leader has exited, so the
    // grace has to outlast SIGTERM taking effect. At 50ms a loaded machine
    // reaches the deadline first, skips the inspection entirely, and the
    // failure this asserts on is never recorded.
    let error = super::os::cleanup_partial_spawn_with_inspector(
        &mut child,
        &mut anchor,
        Some(invalid_protocol),
        Duration::from_secs(30),
        None,
        None,
        |_, _| Err(std::io::Error::from_raw_os_error(sys::EIO)),
    )
    .expect_err("inspection failure must be retained");
    assert!(
        matches!(
            first_error(&error),
            super::os::ChildSessionError::ProcessGroup(_)
        ),
        "the retained failure must be the inspection error, got {error:?}"
    );
    assert!(error
        .to_string()
        .contains("cleanup: process group still has members"));
    assert_exact_child_reaped(pid);
}

#[test]
fn partial_cleanup_reaps_after_unregister_failure() {
    let (mut child, mut anchor) = partial_cleanup_child("10");
    let pid = child.id();
    let invalid_protocol = NestedGroupProtocol::new(-1, -1, -1);
    // The unregister path runs only once the group is empty, which needs
    // SIGTERM to take effect first. At 100 ms a loaded runner reaches the
    // deadline first and reports Orphan instead of the registration error.
    let error = super::os::cleanup_partial_spawn(
        &mut child,
        &mut anchor,
        Some(invalid_protocol),
        Duration::from_secs(1),
        None,
        None,
    )
    .expect_err("unregister failure must be reported after cleanup");
    assert!(matches!(
        error,
        super::os::ChildSessionError::Registration(_)
    ));
    assert_exact_child_reaped(pid);
}
