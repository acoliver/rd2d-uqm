use super::*;

/// Retain the operating system's crash report for a child that died by signal.
///
/// A signal tells you the run died, not where. macOS writes a report with a
/// backtrace for exactly this case and then nobody reads it, so copy the one
/// belonging to this run into the evidence before the manifest is inventoried.
/// The report is written asynchronously, so wait briefly for it to appear.
#[cfg(target_os = "macos")]
pub(super) fn retain_crash_report(
    root: &Path,
    process: &NativeProcessIdentity,
    executable: &str,
) -> Result<(), String> {
    let pid = process.pid;
    let home = std::env::var_os("HOME").ok_or("crash report lookup has no HOME")?;
    let floor = std::time::SystemTime::now() - std::time::Duration::from_secs(1800);
    let reports = Path::new(&home).join("Library/Logs/DiagnosticReports");
    let deadline_seconds = 20;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(deadline_seconds);
    loop {
        if let Ok(entries) = fs::read_dir(&reports) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|value| value.to_str()) != Some("ips") {
                    continue;
                }
                let recent = entry
                    .metadata()
                    .ok()
                    .and_then(|metadata| metadata.modified().ok())
                    .is_some_and(|modified| modified >= floor);
                if !recent {
                    continue;
                }
                let Ok(bytes) = read_regular_file_nofollow_bounded(&path, 1024 * 1024) else {
                    continue;
                };
                if !crash_report_matches(&bytes, process, executable) {
                    continue;
                }
                return write_bytes_atomic_noclobber(&root.join("crash-report.ips"), &bytes);
            }
        }
        if std::time::Instant::now() >= deadline {
            // Record why nothing was retained. A silent absence is
            // indistinguishable from "the report was never looked for".
            let candidates = fs::read_dir(&reports)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter(|entry| {
                            entry.path().extension().and_then(|value| value.to_str()) == Some("ips")
                        })
                        .count()
                })
                .map_or_else(
                    |error| format!("unreadable: {error}"),
                    |count| format!("{count} report(s) present"),
                );
            return write_bytes_atomic_noclobber(
                &root.join("crash-report-absent.txt"),
                format!(
                    "no crash report for pid {pid} after {}s\ndirectory: {}\n{candidates}\n",
                    deadline_seconds,
                    reports.display()
                )
                .as_bytes(),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[cfg(target_os = "macos")]
pub(super) fn crash_report_matches(
    bytes: &[u8],
    process: &NativeProcessIdentity,
    executable: &str,
) -> bool {
    if bytes.len() > 1024 * 1024 {
        return false;
    }
    // Apple .ips files contain a metadata object followed by a separate report object.
    let mut documents =
        serde_json::Deserializer::from_slice(bytes).into_iter::<serde_json::Value>();
    let Some(Ok(first)) = documents.next() else {
        return false;
    };
    let report = if first.get("pid").is_some() {
        first
    } else {
        let Some(Ok(report)) = documents.next() else {
            return false;
        };
        report
    };
    if documents.next().is_some()
        || report.get("pid").and_then(serde_json::Value::as_u64) != Some(u64::from(process.pid))
        || report.get("procPath").and_then(serde_json::Value::as_str) != Some(executable)
    {
        return false;
    }
    let Some(start) = process.start_time.parse::<u64>().ok() else {
        return false;
    };
    let launch = report
        .get("procLaunch")
        .and_then(serde_json::Value::as_str)
        .and_then(apple_timestamp_micros);
    let capture = report
        .get("captureTime")
        .and_then(serde_json::Value::as_str)
        .and_then(apple_timestamp_micros);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_micros()).ok());
    // procLaunch is printed at millisecond precision; process identity retains microseconds.
    matches!((launch, capture, now), (Some(launch), Some(capture), Some(now))
        if launch / 1000 == start / 1000 && capture >= start && capture <= now)
}

#[cfg(target_os = "macos")]
pub(super) fn apple_timestamp_micros(text: &str) -> Option<u64> {
    let (date, rest) = text.split_once(' ')?;
    let (clock, zone) = rest.split_once(' ')?;
    let date = date
        .split('-')
        .map(str::parse::<i64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let (clock, fraction) = clock.split_once('.')?;
    let clock = clock
        .split(':')
        .map(str::parse::<i64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if date.len() != 3
        || clock.len() != 3
        || !(1970..=9999).contains(&date[0])
        || !(1..=12).contains(&date[1])
        || !(1..=31).contains(&date[2])
        || !(0..24).contains(&clock[0])
        || !(0..60).contains(&clock[1])
        || !(0..60).contains(&clock[2])
        || fraction.is_empty()
        || fraction.len() > 6
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || zone.len() != 5
        || !matches!(zone.as_bytes()[0], b'+' | b'-')
    {
        return None;
    }
    let leap = date[0] % 4 == 0 && (date[0] % 100 != 0 || date[0] % 400 == 0);
    let last_day = match date[1] {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if date[2] > last_day {
        return None;
    }
    let offset_hours = zone.get(1..3)?.parse::<i64>().ok()?;
    let offset_minutes = zone.get(3..5)?.parse::<i64>().ok()?;
    if offset_hours > 23 || offset_minutes > 59 {
        return None;
    }
    let year = date[0] - i64::from(date[1] <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let month = date[1] + if date[1] > 2 { -3 } else { 9 };
    let doy = (153 * month + 2) / 5 + date[2] - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    let offset =
        (offset_hours * 60 + offset_minutes) * 60 * if zone.starts_with('-') { -1 } else { 1 };
    let seconds = days
        .checked_mul(86400)?
        .checked_add(clock[0] * 3600 + clock[1] * 60 + clock[2])?
        .checked_sub(offset)?;
    let fraction = fraction
        .parse::<u64>()
        .ok()?
        .checked_mul(10u64.pow(6 - fraction.len() as u32))?;
    u64::try_from(seconds)
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(fraction)
}

/// Other platforms retain nothing here; their crash artefacts are configured
/// outside this harness.
#[cfg(not(target_os = "macos"))]
pub(super) fn retain_crash_report(
    _root: &Path,
    _process: &NativeProcessIdentity,
    _executable: &str,
) -> Result<(), String> {
    Ok(())
}
