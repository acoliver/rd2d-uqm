//! The fixed protocol a nested process group uses to register with its monitor.

use std::io;
use std::os::fd::RawFd;

use crate::os as sys;
use crate::os::clock::monotonic_millis;

/// Environment variable carrying the full-duplex nested-group registration descriptor.
pub const NESTED_GROUP_REGISTRATION_FD_ENV: &str = "UQM_CI_NESTED_GROUP_FD";
/// Environment variable carrying the serialization-token read descriptor.
pub const NESTED_GROUP_TOKEN_READ_FD_ENV: &str = "UQM_CI_NESTED_GROUP_TOKEN_READ_FD";
/// Environment variable carrying the serialization-token write descriptor.
pub const NESTED_GROUP_TOKEN_WRITE_FD_ENV: &str = "UQM_CI_NESTED_GROUP_TOKEN_WRITE_FD";

/// Operation in the fixed nested process-group registration protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum NestedGroupOperation {
    Register = b'+',
    Query = b'?',
    Unregister = b'-',
}

impl TryFrom<u8> for NestedGroupOperation {
    type Error = io::Error;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            b'+' => Ok(Self::Register),
            b'?' => Ok(Self::Query),
            b'-' => Ok(Self::Unregister),
            _ => Err(io::Error::from_raw_os_error(sys::EPROTO)),
        }
    }
}

/// A decoded request from the fixed nested process-group protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NestedGroupRequest {
    pub operation: NestedGroupOperation,
    pub pid: sys::Pid,
    /// Chosen by the requester and echoed in the reply, so a reply that
    /// belongs to another exchange is detected rather than mistaken for this one.
    pub nonce: u64,
}

/// Wire size of one request: operation, three zero bytes, PID, nonce.
const NESTED_GROUP_REQUEST_LEN: usize = 16;
/// Wire size of one reply: status, PID, anchor PID, echoed nonce.
const NESTED_GROUP_RESPONSE_LEN: usize = 20;
/// Budget for an exchange to hand the token back once it has finished.
const TOKEN_RELEASE_BUDGET_MS: u64 = 100;
/// How long a written request waits for its reply, whatever the caller's
/// budget. The reply must be consumed before the token is released or the
/// stream is out of step for the next requester.
const REPLY_HARD_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);
/// The least a monitor handshake is given, independent of the run deadline.
pub const MONITOR_HANDSHAKE_FLOOR: std::time::Duration = std::time::Duration::from_secs(5);

/// Inherited descriptors for token-serialized containment-monitor exchanges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NestedGroupProtocol {
    registration: RawFd,
    token_read: RawFd,
    token_write: RawFd,
}

impl NestedGroupProtocol {
    #[must_use]
    pub const fn new(registration: RawFd, token_read: RawFd, token_write: RawFd) -> Self {
        Self {
            registration,
            token_read,
            token_write,
        }
    }

    /// Parse the descriptor contract. It must be entirely present or absent.
    pub fn inherited() -> io::Result<Option<Self>> {
        let names = [
            NESTED_GROUP_REGISTRATION_FD_ENV,
            NESTED_GROUP_TOKEN_READ_FD_ENV,
            NESTED_GROUP_TOKEN_WRITE_FD_ENV,
        ];
        let values = names.map(std::env::var_os);
        if values.iter().all(Option::is_none) {
            return Ok(None);
        }
        let mut descriptors = [0; 3];
        for (index, value) in values.into_iter().enumerate() {
            let value = value.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "incomplete nested-group descriptor contract: missing {}",
                        names[index]
                    ),
                )
            })?;
            let value = value.into_string().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not UTF-8", names[index]),
                )
            })?;
            descriptors[index] = value.parse::<RawFd>().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not a descriptor", names[index]),
                )
            })?;
            if descriptors[index] < 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is negative", names[index]),
                ));
            }
        }
        Ok(Some(Self::new(
            descriptors[0],
            descriptors[1],
            descriptors[2],
        )))
    }

    pub fn apply_environment(self, command: &mut std::process::Command) {
        command
            .env(
                NESTED_GROUP_REGISTRATION_FD_ENV,
                self.registration.to_string(),
            )
            .env(NESTED_GROUP_TOKEN_READ_FD_ENV, self.token_read.to_string())
            .env(
                NESTED_GROUP_TOKEN_WRITE_FD_ENV,
                self.token_write.to_string(),
            );
    }

    #[must_use]
    pub const fn descriptors(self) -> [RawFd; 3] {
        [self.registration, self.token_read, self.token_write]
    }

    /// Clear close-on-exec on every protocol descriptor.
    ///
    /// This performs only `fcntl`, so it is suitable for a pre-exec hook.
    pub fn make_inheritable(self) -> io::Result<()> {
        for descriptor in self.descriptors() {
            sys::fd::set_inheritable(descriptor)?;
        }
        Ok(())
    }

    /// Perform one token-serialized request/acknowledgment exchange.
    ///
    /// The I/O path uses deadline-bounded `clock_gettime`, `poll`, `read`, and
    /// `write` calls, so a stalled monitor cannot block `pre_exec` indefinitely.
    pub fn exchange(self, operation: NestedGroupOperation, pid: sys::Pid) -> io::Result<sys::Pid> {
        self.exchange_with_timeout(operation, pid, std::time::Duration::from_secs(5))
    }

    /// Perform one exchange within a single timeout budget.
    ///
    /// The budget bounds waiting for the token and writing the request. Once
    /// the request is written its reply is always consumed (up to
    /// [`REPLY_HARD_LIMIT`]) before the token is released, so a slow monitor
    /// cannot leave a stale reply for the next requester. A reply that
    /// arrives after the budget is reported as `ETIMEDOUT`.
    pub fn exchange_with_timeout(
        self,
        operation: NestedGroupOperation,
        pid: sys::Pid,
        timeout: std::time::Duration,
    ) -> io::Result<sys::Pid> {
        self.exchange_with_limits(operation, pid, timeout, REPLY_HARD_LIMIT)
    }

    fn exchange_with_limits(
        self,
        operation: NestedGroupOperation,
        pid: sys::Pid,
        timeout: std::time::Duration,
        reply_hard_limit: std::time::Duration,
    ) -> io::Result<sys::Pid> {
        let started = monotonic_millis()?;
        let budget = duration_millis(timeout);
        let deadline = started.saturating_add(budget);
        let release_reserve = (budget / 4).clamp(1, 100).min(budget);
        let operation_deadline = deadline.saturating_sub(release_reserve);
        let mut token = [0_u8; 1];
        sys::fd::read_exact_until(self.token_read, &mut token, operation_deadline)?;
        let result = exchange_locked_until(
            self.registration,
            operation,
            pid,
            next_nonce(),
            operation_deadline,
            duration_millis(reply_hard_limit),
        );
        // The release gets its own budget: the token must go back even when
        // the exchange ran past the caller's deadline.
        let release = monotonic_millis().and_then(|now| {
            sys::fd::write_all_until(
                self.token_write,
                &token,
                now.saturating_add(TOKEN_RELEASE_BUDGET_MS),
            )
        });
        match (result, release) {
            (Ok(anchor), Ok(())) => Ok(anchor),
            (Err(error), _) | (Ok(_), Err(error)) => Err(error),
        }
    }
}

/// A nonce unique to this process and exchange. It uses only atomics and
/// `getpid`, so it is safe in `pre_exec`.
fn next_nonce() -> u64 {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let pid = std::process::id();
    let count = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    (u64::from(pid) << 32) | u64::from(count)
}

/// How long a monitor handshake may take for a run with this timeout.
#[must_use]
pub fn monitor_handshake_timeout(run_timeout: std::time::Duration) -> std::time::Duration {
    run_timeout.max(MONITOR_HANDSHAKE_FLOOR)
}

fn duration_millis(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// The deadline for a single unbudgeted protocol read or write.
fn default_io_deadline() -> io::Result<u64> {
    Ok(monotonic_millis()?.saturating_add(5_000))
}

fn exchange_locked_until(
    registration_fd: RawFd,
    operation: NestedGroupOperation,
    pid: sys::Pid,
    nonce: u64,
    deadline: u64,
    reply_hard_limit_millis: u64,
) -> io::Result<sys::Pid> {
    let mut request = [0_u8; NESTED_GROUP_REQUEST_LEN];
    request[0] = operation as u8;
    request[4..8].copy_from_slice(&pid.to_ne_bytes());
    request[8..16].copy_from_slice(&nonce.to_ne_bytes());
    sys::fd::write_all_until(registration_fd, &request, deadline)?;
    // The request is out, so its reply is read to completion even past the
    // caller's deadline; abandoning it would leave it in front of the next reply.
    let reply_deadline = monotonic_millis()?
        .saturating_add(reply_hard_limit_millis)
        .max(deadline);
    let mut response = [0_u8; NESTED_GROUP_RESPONSE_LEN];
    sys::fd::read_exact_until(registration_fd, &mut response, reply_deadline)?;
    let status = i32::from_ne_bytes([response[0], response[1], response[2], response[3]]);
    let response_pid = i32::from_ne_bytes([response[4], response[5], response[6], response[7]]);
    let anchor_pid = i32::from_ne_bytes([response[8], response[9], response[10], response[11]]);
    let response_nonce = u64::from_ne_bytes([
        response[12],
        response[13],
        response[14],
        response[15],
        response[16],
        response[17],
        response[18],
        response[19],
    ]);
    if response_nonce != nonce {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "nested-group protocol desynchronized: reply {response_nonce:#x} (pid {response_pid}) answers a different exchange than request {nonce:#x} (pid {pid})"
            ),
        ));
    }
    if response_pid != pid
        || status != 0
        || (operation != NestedGroupOperation::Unregister && anchor_pid <= 0)
    {
        return Err(io::Error::from_raw_os_error(sys::EPROTO));
    }
    if monotonic_millis()? >= deadline {
        return Err(io::Error::from_raw_os_error(sys::ETIMEDOUT));
    }
    Ok(anchor_pid)
}

/// Read and validate one fixed-size registration request.
pub fn read_nested_group_request(fd: RawFd) -> io::Result<NestedGroupRequest> {
    let mut request = [0_u8; NESTED_GROUP_REQUEST_LEN];
    sys::fd::read_exact_until(fd, &mut request, default_io_deadline()?)?;
    if request[1..4] != [0; 3] {
        return Err(io::Error::from_raw_os_error(sys::EPROTO));
    }
    Ok(NestedGroupRequest {
        operation: NestedGroupOperation::try_from(request[0])?,
        pid: i32::from_ne_bytes([request[4], request[5], request[6], request[7]]),
        nonce: u64::from_ne_bytes([
            request[8],
            request[9],
            request[10],
            request[11],
            request[12],
            request[13],
            request[14],
            request[15],
        ]),
    })
}

/// Write one fixed-size registration acknowledgment, echoing the request's `nonce`.
pub fn write_nested_group_response(
    fd: RawFd,
    status: i32,
    pid: sys::Pid,
    anchor: sys::Pid,
    nonce: u64,
) -> io::Result<()> {
    let mut response = [0_u8; NESTED_GROUP_RESPONSE_LEN];
    response[..4].copy_from_slice(&status.to_ne_bytes());
    response[4..8].copy_from_slice(&pid.to_ne_bytes());
    response[8..12].copy_from_slice(&anchor.to_ne_bytes());
    response[12..20].copy_from_slice(&nonce.to_ne_bytes());
    sys::fd::write_all_until(fd, &response, default_io_deadline()?)
}

#[cfg(test)]
mod tests;
