use super::*;

#[test]
fn observer_fixture_accepts_trusted_system_program_symlinks(
) -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::symlink;

    let temporary = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmp");
    fs::create_dir_all(&temporary)?;
    let base = tempfile::Builder::new()
        .prefix("observer-fixture-")
        .tempdir_in(temporary)?;
    let scratch = base.path().join("scratch");
    fs::create_dir(&scratch)?;
    let executable = base.path().join("echo");
    symlink("/bin/echo", &executable)?;
    let observer = observer_for_helper_test(&scratch, executable, runtime_contract());
    assert_eq!(
        observer.executable_digest,
        command_executable_digest(&Command::new("/bin/echo"))?
    );
    observer.finish()?;
    assert!(!scratch.exists());
    Ok(())
}

#[test]
fn observer_helper_that_never_responds_is_terminated_killed_and_reaped() {
    let mut command = Command::new("/bin/sleep");
    command.arg("30");
    sys::process::before_exec(&mut command, || sys::signal::ignore(sys::SIGTERM));
    let scratch = tempfile::tempdir().unwrap();
    let executable = PathBuf::from("/bin/sleep");
    let mut observer = observer_for_helper_test(
        scratch.path(),
        executable,
        NativeWindowRuntimeContract {
            observer_timeout_ms: 10,
            observer_kill_grace_ms: 10,
            ..runtime_contract()
        },
    );
    let started = std::time::Instant::now();
    let error = observer.run_helper(command, "test", 1).unwrap_err();

    assert!(error.to_string().contains("term=true, kill=true"));
    assert!(started.elapsed() < Duration::from_secs(2));
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
}

#[test]
fn hung_screencapture_is_discarded_and_retried_once_inside_the_barrier() {
    let helper_directory = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let mut observer = observer_for_capture_helper_test(
        scratch.path(),
        hung_then_healthy_capture_helper(helper_directory.path()),
        runtime_contract(),
    );

    let captured = observer.capture(7, Instant::now()).unwrap();

    assert_eq!(captured.bytes, b"png");
    assert_eq!(captured.attempts.len(), 2);
    assert!(captured.attempts[0].retried);
    assert!(!scratch.path().join(".capture-0.png").exists());
    assert!(!scratch.path().join("capture-0.png").exists());
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
}

#[test]
fn hung_screencapture_without_barrier_budget_fails_and_leaves_nothing_behind() {
    let helper_directory = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let mut observer = observer_for_capture_helper_test(
        scratch.path(),
        hung_then_healthy_capture_helper(helper_directory.path()),
        runtime_contract(),
    );
    let barrier_started = Instant::now()
        .checked_sub(Duration::from_secs(60))
        .expect("monotonic clock has run for a minute");

    let error = observer.capture(7, barrier_started).err().unwrap();

    assert!(
        matches!(error, NativeWindowObserverError::CaptureTimedOut(_)),
        "expected the helper's capture timeout, got {error:?}"
    );
    assert!(!scratch.path().join(".capture-0.png").exists());
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
}

#[test]
fn capture_timeout_is_independent_of_an_inherited_script_writer() {
    let helper_directory = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let script = hung_then_healthy_capture_helper(helper_directory.path());
    // A concurrent fork can retain this writable inode until its exec,
    // even though the descriptor is close-on-exec.
    let writer = fs::OpenOptions::new().write(true).open(&script).unwrap();
    let mut observer = observer_for_capture_helper_test(scratch.path(), script, runtime_contract());
    let barrier_started = Instant::now()
        .checked_sub(Duration::from_secs(60))
        .expect("monotonic clock has run for a minute");

    let error = observer.capture(7, barrier_started).err().unwrap();

    assert!(
        matches!(error, NativeWindowObserverError::CaptureTimedOut(_)),
        "expected the helper's capture timeout, got {error:?}"
    );
    assert!(!scratch.path().join(".capture-0.png").exists());
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
    drop(writer);
}

#[test]
fn observer_helper_output_flood_is_typed_and_group_cleaned() {
    let scratch = tempfile::tempdir().unwrap();
    let executable = ["/bin/bash", "/usr/bin/bash", "/bin/sh"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| {
            fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
        })
        .expect("a regular shell executable is required for the observer flood test");
    let mut observer = observer_for_helper_test(
        scratch.path(),
        executable.clone(),
        NativeWindowRuntimeContract {
            observer_response_budget_bytes: 128,
            ..runtime_contract()
        },
    );
    let mut command = Command::new(&executable);

    command.args(["-c", "while :; do printf 0123456789abcdef; done"]);
    let error = observer.run_helper(command, "flood", 1).unwrap_err();
    assert!(matches!(
        error,
        NativeWindowObserverError::OutputLimit {
            stream,
            limit_bytes: 128
        } if stream == "stdout"
    ));
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
}

#[test]
fn observer_cleanup_stays_bound_when_the_visible_root_is_replaced() {
    let base = tempfile::tempdir().unwrap();
    let scratch = base.path().join("scratch");
    fs::create_dir(&scratch).unwrap();
    let executable = PathBuf::from("/bin/echo");
    let mut observer = observer_for_helper_test(&scratch, executable, runtime_contract());
    let member = observer.next_path("response", "json").unwrap();
    fs::write(&member, b"retained").unwrap();

    let retained = base.path().join("retained-scratch");
    fs::rename(&scratch, &retained).unwrap();
    fs::create_dir(&scratch).unwrap();
    fs::write(scratch.join("unrelated"), b"do not remove").unwrap();

    assert!(observer.finish().is_err());
    assert!(!retained.join("response-0.json").exists());
    assert_eq!(
        fs::read(scratch.join("unrelated")).unwrap(),
        b"do not remove"
    );
}

#[test]
fn observer_member_reads_reject_symlink_replacement() {
    use std::os::unix::fs::symlink;

    let scratch = tempfile::tempdir().unwrap();
    let outside = tempfile::NamedTempFile::new().unwrap();
    fs::write(outside.path(), b"outside").unwrap();
    let executable = PathBuf::from("/bin/echo");
    let mut observer = observer_for_helper_test(scratch.path(), executable, runtime_contract());
    let member = observer.next_path("response", "json").unwrap();
    symlink(outside.path(), &member).unwrap();

    assert!(observer.read_member(&member, 1024).is_err());
    observer.finish().unwrap();
    assert_eq!(fs::read(outside.path()).unwrap(), b"outside");
}

#[cfg(unix)]
#[test]
fn observer_output_rejects_symlinks_and_fifos_without_blocking() {
    use std::os::unix::fs::{symlink, OpenOptionsExt as _};

    let root = tempfile::tempdir().unwrap();
    let regular = root.path().join("regular");
    let linked = root.path().join("linked");
    let fifo = root.path().join("fifo");
    fs::write(&regular, b"outside").unwrap();
    symlink(&regular, &linked).unwrap();
    assert!(read_bounded_regular(&linked, 1024).is_err());

    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    assert!(fs::OpenOptions::new()
        .read(true)
        .custom_flags(sys::O_NONBLOCK)
        .open(&fifo)
        .is_ok());
    assert!(read_bounded_regular(&fifo, 1024).is_err());
}
