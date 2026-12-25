use super::*;

#[test]
fn nested_group_exchange_times_out_when_token_peer_stalls() {
    use std::os::fd::AsRawFd as _;
    let (reader, writer) = std::io::pipe().expect("token pipe");
    let protocol =
        NestedGroupProtocol::new(reader.as_raw_fd(), writer.as_raw_fd(), writer.as_raw_fd());
    let error = protocol
        .exchange_with_timeout(
            NestedGroupOperation::Register,
            123,
            std::time::Duration::from_millis(1),
        )
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(sys::ETIMEDOUT));
}

/// A containment monitor that answers on a socketpair, with the first
/// reply held back until the test releases it.
struct FakeMonitor {
    protocol: NestedGroupProtocol,
    release_first_reply: std::sync::mpsc::Sender<()>,
    served: std::thread::JoinHandle<()>,
    // Keep the client-side descriptors open for the protocol's lifetime.
    _client: std::os::unix::net::UnixStream,
    _token_read: std::io::PipeReader,
    _token_write: std::io::PipeWriter,
}

impl FakeMonitor {
    fn start() -> Self {
        use std::io::Write as _;
        use std::os::fd::AsRawFd as _;

        let (client, monitor) = std::os::unix::net::UnixStream::pair().expect("socketpair");
        let (token_read, mut token_write) = std::io::pipe().expect("token pipe");
        token_write.write_all(&[0]).expect("seed the token");
        let protocol = NestedGroupProtocol::new(
            client.as_raw_fd(),
            token_read.as_raw_fd(),
            token_write.as_raw_fd(),
        );
        let (release_first_reply, first_reply_gate) = std::sync::mpsc::channel::<()>();
        let served = std::thread::spawn(move || {
            let fd = monitor.as_raw_fd();
            let first = read_nested_group_request(fd).expect("first request");
            // A closed gate means the test ended without answering.
            if first_reply_gate.recv().is_err() {
                return;
            }
            if write_nested_group_response(fd, 0, first.pid, first.pid + 1_000, first.nonce)
                .is_err()
            {
                return;
            }
            let Ok(second) = read_nested_group_request(fd) else {
                return;
            };
            let _ =
                write_nested_group_response(fd, 0, second.pid, second.pid + 1_000, second.nonce);
        });
        Self {
            protocol,
            release_first_reply,
            served,
            _client: client,
            _token_read: token_read,
            _token_write: token_write,
        }
    }

    fn finish(self) {
        drop(self.release_first_reply);
        self.served.join().expect("fake monitor thread");
    }
}

/// Spin on the clock until `window` has passed since `from`.
///
/// The monitor must answer only after the client's deadline, and the
/// client's deadline is a clock reading, so the clock is the condition.
fn wait_until_elapsed(from: std::time::Instant, window: std::time::Duration) {
    while from.elapsed() < window {
        std::thread::yield_now();
    }
}

#[test]
fn a_reply_arriving_after_a_timed_out_exchange_is_not_read_as_the_next_reply() {
    let monitor = FakeMonitor::start();
    let protocol = monitor.protocol;
    let timeout = std::time::Duration::from_millis(20);
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let first = std::thread::spawn(move || {
        started_tx
            .send(std::time::Instant::now())
            .expect("report start");
        protocol.exchange_with_timeout(NestedGroupOperation::Register, 111, timeout)
    });
    let started = started_rx.recv().expect("first exchange started");
    wait_until_elapsed(started, timeout * 5);
    monitor.release_first_reply.send(()).expect("release reply");

    let first = first.join().expect("first exchange thread");
    assert_eq!(
        first
            .expect_err("the first exchange outlived its budget")
            .raw_os_error(),
        Some(sys::ETIMEDOUT)
    );
    let anchor = protocol
        .exchange_with_timeout(
            NestedGroupOperation::Query,
            222,
            std::time::Duration::from_secs(5),
        )
        .expect("the second exchange must read its own reply");
    assert_eq!(anchor, 1_222);
    monitor.finish();
}

#[test]
fn a_reply_that_never_arrives_is_abandoned_at_the_hard_limit_and_a_late_one_is_detected() {
    let monitor = FakeMonitor::start();
    let protocol = monitor.protocol;
    let error = protocol
        .exchange_with_limits(
            NestedGroupOperation::Register,
            111,
            std::time::Duration::from_millis(20),
            std::time::Duration::from_millis(50),
        )
        .expect_err("the monitor never answered within the hard limit");
    assert_eq!(error.raw_os_error(), Some(sys::ETIMEDOUT));

    // The abandoned request's reply now lands in front of the next one.
    monitor.release_first_reply.send(()).expect("release reply");
    let error = protocol
        .exchange_with_timeout(
            NestedGroupOperation::Query,
            222,
            std::time::Duration::from_secs(5),
        )
        .expect_err("a reply to another exchange must not be accepted");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(
        error.to_string().contains("desynchronized"),
        "unexpected message: {error}"
    );
    monitor.finish();
}

#[test]
fn a_reply_with_the_right_pid_but_another_nonce_is_rejected() {
    use std::os::fd::AsRawFd as _;

    let (client, monitor) = std::os::unix::net::UnixStream::pair().expect("socketpair");
    let (token_read, mut token_write) = std::io::pipe().expect("token pipe");
    std::io::Write::write_all(&mut token_write, &[0]).expect("seed the token");
    let protocol = NestedGroupProtocol::new(
        client.as_raw_fd(),
        token_read.as_raw_fd(),
        token_write.as_raw_fd(),
    );
    let served = std::thread::spawn(move || {
        let fd = monitor.as_raw_fd();
        let request = read_nested_group_request(fd).expect("request");
        write_nested_group_response(fd, 0, request.pid, 4_242, request.nonce ^ 1).expect("reply");
    });
    let error = protocol
        .exchange_with_timeout(
            NestedGroupOperation::Query,
            111,
            std::time::Duration::from_secs(5),
        )
        .expect_err("a foreign nonce must be rejected");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    served.join().expect("fake monitor thread");
}

#[test]
fn nonces_differ_between_exchanges() {
    assert_ne!(next_nonce(), next_nonce());
}

#[test]
fn a_short_run_timeout_does_not_shorten_the_monitor_handshake() {
    assert_eq!(
        monitor_handshake_timeout(std::time::Duration::from_millis(10)),
        MONITOR_HANDSHAKE_FLOOR
    );
    let long = MONITOR_HANDSHAKE_FLOOR + std::time::Duration::from_secs(1);
    assert_eq!(monitor_handshake_timeout(long), long);
}
