//! X11 client capture for a trusted child on a private display.

use super::NativeWindowBounds;
#[cfg(target_os = "linux")]
use std::io::Read as _;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
#[cfg(target_os = "linux")]
use std::time::Instant;

const QUERY_LIMIT: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct X11Window {
    pub(super) pid: u32,
    pub(super) xid: u32,
    pub(super) bounds: NativeWindowBounds,
}

pub(super) struct X11Capture {
    pub(super) window: X11Window,
    pub(super) png: Vec<u8>,
}

/// Check that exactly one viewable client belongs to the tracked PID before
/// and after capture. The caller still has to verify the image against the output readback.
// Only the Linux transaction acknowledges a held presentation through this
// wrapper; its test double exercises capture_with directly.
#[cfg(target_os = "linux")]
pub(super) fn capture(
    pid: u32,
    expected: NativeWindowBounds,
    deadline: Instant,
    png_limit: usize,
) -> Result<X11Capture, String> {
    capture_with(pid, expected, png_limit, |program, args, limit| {
        bounded_output(program, args, limit, deadline)
    })
}

fn capture_with(
    pid: u32,
    expected: NativeWindowBounds,
    png_limit: usize,
    mut output: impl FnMut(&str, &[&str], usize) -> Result<Vec<u8>, String>,
) -> Result<X11Capture, String> {
    if pid == 0 || expected.width == 0 || expected.height == 0 {
        return Err("X11 capture needs a PID and nonzero client bounds".into());
    }
    let before = observe(pid, &mut output)?;
    if before.bounds != expected {
        return Err("X11 client bounds differ from the held presentation".into());
    }
    let xid = format!("0x{:x}", before.xid);
    let png = output("import", &["-window", &xid, "png:-"], png_limit)?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("X11 capture did not return PNG data".into());
    }
    let after = observe(pid, &mut output)?;
    if before != after {
        return Err("X11 window identity or bounds changed during capture".into());
    }
    Ok(X11Capture { window: after, png })
}

fn observe(
    pid: u32,
    output: &mut impl FnMut(&str, &[&str], usize) -> Result<Vec<u8>, String>,
) -> Result<X11Window, String> {
    let pid_arg = pid.to_string();
    let ids = output(
        "xdotool",
        &["search", "--onlyvisible", "--pid", &pid_arg],
        QUERY_LIMIT,
    )?;
    let ids = std::str::from_utf8(&ids).map_err(|_| "invalid X11 discovery text")?;
    let mut matches = ids.lines();
    let xid: u32 = matches
        .next()
        .and_then(|line| line.parse().ok())
        .filter(|id| *id != 0)
        .ok_or("X11 discovery did not return a valid window ID")?;
    if matches.next().is_some() {
        return Err("X11 discovery returned multiple windows for the PID".into());
    }
    let xid_arg = format!("0x{xid:x}");
    let owner = output("xprop", &["-id", &xid_arg, "_NET_WM_PID"], QUERY_LIMIT)?;
    let owner = std::str::from_utf8(&owner).map_err(|_| "invalid X11 PID text")?;
    if owner.trim_end() != format!("_NET_WM_PID(CARDINAL) = {pid}") {
        return Err("X11 _NET_WM_PID differs from the tracked PID or is malformed".into());
    }
    let info = output("xwininfo", &["-id", &xid_arg], QUERY_LIMIT)?;
    let info = std::str::from_utf8(&info).map_err(|_| "invalid xwininfo text")?;
    let bounds = client_bounds(info, xid)?;
    Ok(X11Window { pid, xid, bounds })
}

fn client_bounds(info: &str, xid: u32) -> Result<NativeWindowBounds, String> {
    let field = |key: &str| -> Result<&str, String> {
        let mut fields = info
            .lines()
            .filter_map(|line| line.trim_start().strip_prefix(key));
        let value = fields
            .next()
            .ok_or_else(|| format!("xwininfo is missing {key}"))?
            .trim();
        if fields.next().is_some() {
            return Err(format!("xwininfo repeats {key}"));
        }
        Ok(value)
    };
    let id = field("xwininfo: Window id:")?
        .split_whitespace()
        .next()
        .and_then(|value| value.strip_prefix("0x"))
        .and_then(|value| u32::from_str_radix(value, 16).ok());
    if id != Some(xid) || field("Map State:")? != "IsViewable" {
        return Err("xwininfo did not identify the expected viewable X11 client".into());
    }
    let x = field("Absolute upper-left X:")?
        .parse()
        .map_err(|_| "invalid X11 client x")?;
    let y = field("Absolute upper-left Y:")?
        .parse()
        .map_err(|_| "invalid X11 client y")?;
    let width = field("Width:")?
        .parse()
        .map_err(|_| "invalid X11 client width")?;
    let height = field("Height:")?
        .parse()
        .map_err(|_| "invalid X11 client height")?;
    if width == 0 || height == 0 {
        return Err("X11 client bounds cannot be empty".into());
    }
    Ok(NativeWindowBounds {
        x,
        y,
        width,
        height,
    })
}

// GNU timeout is part of the Linux proof image. Keep a single deadline across
// discovery, capture and revalidation, including when a tool stops writing.
#[cfg(target_os = "linux")]
fn bounded_output(
    program: &str,
    args: &[&str],
    limit: usize,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    let budget = deadline.saturating_duration_since(Instant::now());
    if budget.as_millis() == 0 {
        return Err(format!("{program} exceeded the X11 deadline"));
    }
    let budget = format!("{}.{:03}s", budget.as_secs(), budget.subsec_millis());
    let mut child = Command::new("timeout")
        .args(["--signal=KILL", &budget, program])
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("start {program}: {error}"))?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .ok_or_else(|| format!("{program} had no piped stdout"))
        .and_then(|stdout| {
            stdout
                .take((limit as u64).saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(|error| format!("read {program} output: {error}"))
        });
    let status = child
        .wait()
        .map_err(|error| format!("wait for {program}: {error}"))?;
    read?;
    if bytes.len() > limit {
        return Err(format!("{program} exceeded its X11 output budget"));
    }
    if Instant::now() >= deadline {
        return Err(format!("{program} exceeded the X11 deadline"));
    }
    if !status.success() {
        return Err(format!("{program} failed ({status})"));
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "x11_tests.rs"]
mod tests;
