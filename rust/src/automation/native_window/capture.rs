//! Finding the game window and capturing it through the operating system.

#[cfg(target_os = "macos")]
use super::super::child_session::{ChildSession, ChildSessionConfig, ChildSessionError};
#[cfg(target_os = "macos")]
use super::files::read_regular_nofollow_bounded;
#[cfg(target_os = "macos")]
use super::NativeWindowBounds;
use super::{NativeWindowObserverError, NativeWindowRuntimeContract, ObservedNativeWindow};
#[cfg(target_os = "macos")]
use sha2::{Digest, Sha256};
#[cfg(target_os = "macos")]
use std::fs;
use std::path::Path;
#[cfg(target_os = "macos")]
use uqm_platform::os as sys;

#[cfg(target_os = "macos")]
pub fn capture_native_window(
    window_id: u64,
    path: &Path,
    contract: NativeWindowRuntimeContract,
) -> Result<(), NativeWindowObserverError> {
    if window_id == 0 || path.exists() {
        return Err(NativeWindowObserverError::Os(
            "native screenshot destination or window identity is invalid".to_string(),
        ));
    }
    let screencapture = Path::new("/usr/sbin/screencapture");
    let executable_digest = format!(
        "{:x}",
        Sha256::digest(
            &read_regular_nofollow_bounded(screencapture, contract.inventory_limits.member_bytes,)
                .map_err(|error| {
                    NativeWindowObserverError::Os(format!("read screencapture executable: {error}"))
                })?
        )
    );
    let scratch = path.with_extension("capture-supervision");
    fs::create_dir(&scratch).map_err(|error| {
        NativeWindowObserverError::Os(format!("create capture supervision directory: {error}"))
    })?;
    let mut command = std::process::Command::new(screencapture);
    command
        .arg("-x")
        .arg("-o")
        .arg(format!("-l{window_id}"))
        .arg(path);
    sys::process::limit_file_size_before_exec(&mut command, contract.capture_budget_bytes);
    let session = ChildSession::spawn(
        command,
        ChildSessionConfig {
            stdout_log: scratch.join("stdout.log"),
            stderr_log: scratch.join("stderr.log"),
            stdout_budget: contract.observer_response_budget_bytes,
            stderr_budget: contract.observer_response_budget_bytes,
            timeout: contract.capture_timeout(),
            grace: contract.capture_kill_grace(),
            executable_digest,
        },
    );
    let outcome = match session {
        Ok(session) => session.finish(),
        Err(error) => {
            let _ = fs::remove_dir_all(&scratch);
            return Err(NativeWindowObserverError::Os(format!(
                "launch screencapture: {error}"
            )));
        }
    };
    let _ = fs::remove_dir_all(&scratch);
    match outcome {
        Ok(receipt) if receipt.exit_code == Some(0) && receipt.signal.is_none() => {}
        Ok(receipt) => {
            return Err(NativeWindowObserverError::Os(format!(
                "screencapture exited with code {:?}, signal {:?}",
                receipt.exit_code, receipt.signal
            )));
        }
        Err(failure) => {
            return match failure.error {
                ChildSessionError::BudgetExceeded { stream } => {
                    Err(NativeWindowObserverError::OutputLimit {
                        stream: format!("{stream:?}").to_ascii_lowercase(),
                        limit_bytes: contract.observer_response_budget_bytes,
                    })
                }
                ChildSessionError::Timeout { .. } => {
                    Err(NativeWindowObserverError::CaptureTimedOut(format!(
                        "supervise screencapture: {failure}"
                    )))
                }
                _ => Err(NativeWindowObserverError::Os(format!(
                    "supervise screencapture: {failure}"
                ))),
            };
        }
    }
    let bytes = read_regular_nofollow_bounded(path, contract.capture_budget_bytes)
        .map_err(|error| NativeWindowObserverError::Os(format!("read screenshot: {error}")))?;
    decode_png_bounded(&bytes, contract.capture_budget_bytes).map(|_| ())
}

pub(crate) fn decode_png_bounded(
    bytes: &[u8],
    budget: u64,
) -> Result<image::DynamicImage, NativeWindowObserverError> {
    if budget == 0 || bytes.len() as u64 > budget {
        return Err(NativeWindowObserverError::OutputLimit {
            stream: "screenshot".to_string(),
            limit_bytes: budget,
        });
    }
    let dimensions =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png)
            .into_dimensions()
            .map_err(|error| {
                NativeWindowObserverError::Os(format!("inspect screenshot: {error}"))
            })?;
    let decoded_bytes = u64::from(dimensions.0)
        .checked_mul(u64::from(dimensions.1))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| {
            NativeWindowObserverError::Os("screenshot dimensions overflowed".to_string())
        })?;
    if dimensions.0 == 0 || dimensions.1 == 0 || decoded_bytes > budget {
        return Err(NativeWindowObserverError::OutputLimit {
            stream: "screenshot-decoded".to_string(),
            limit_bytes: budget,
        });
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(dimensions.0);
    limits.max_image_height = Some(dimensions.1);
    limits.max_alloc = Some(budget);
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|error| NativeWindowObserverError::Os(format!("decode screenshot: {error}")))?;
    if decoded.width() != dimensions.0 || decoded.height() != dimensions.1 {
        return Err(NativeWindowObserverError::Os(
            "screenshot dimensions changed during decoding".to_string(),
        ));
    }
    Ok(decoded)
}

#[cfg(not(target_os = "macos"))]
pub fn capture_native_window(
    _window_id: u64,
    _path: &Path,
    _contract: NativeWindowRuntimeContract,
) -> Result<(), NativeWindowObserverError> {
    Err(NativeWindowObserverError::UnsupportedPlatform)
}

#[cfg(target_os = "macos")]
pub fn observe_native_window(
    pid: u32,
    expected_window_id: Option<u64>,
) -> Result<ObservedNativeWindow, NativeWindowObserverError> {
    let matches = uqm_platform::macos::observe(pid)
        .map_err(|error| NativeWindowObserverError::Os(error.to_string()))?
        .into_iter()
        .map(|window| ObservedNativeWindow {
            window_id: window.id as u64,
            os_bounds: NativeWindowBounds {
                x: window.x.round() as i32,
                y: window.y.round() as i32,
                width: window.width.round() as u32,
                height: window.height.round() as u32,
            },
            visible: window.on_screen,
            minimized: !window.on_screen,
        })
        .collect();
    unique_visible_window(pid, expected_window_id, matches)
}

#[cfg(not(target_os = "macos"))]
pub fn observe_native_window(
    _pid: u32,
    _expected_window_id: Option<u64>,
) -> Result<ObservedNativeWindow, NativeWindowObserverError> {
    Err(NativeWindowObserverError::UnsupportedPlatform)
}

#[cfg(target_os = "macos")]
pub(super) fn unique_visible_window(
    pid: u32,
    expected_window_id: Option<u64>,
    mut matches: Vec<ObservedNativeWindow>,
) -> Result<ObservedNativeWindow, NativeWindowObserverError> {
    matches.retain(|window| {
        window.visible
            && !window.minimized
            && expected_window_id.is_none_or(|expected| window.window_id == expected)
    });
    matches.sort_by_key(|window| {
        (
            window.window_id,
            window.os_bounds.x,
            window.os_bounds.y,
            window.os_bounds.width,
            window.os_bounds.height,
        )
    });
    matches.dedup();
    match matches.len() {
        0 => Err(NativeWindowObserverError::NotFound { pid }),
        1 => Ok(matches[0]),
        count => Err(NativeWindowObserverError::Ambiguous { pid, count }),
    }
}
