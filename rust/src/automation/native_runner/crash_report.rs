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
    let (clock, fraction) = clock.split_once('.')?;
    let seconds = days_since_epoch(three_numbers(date, '-')?)?
        .checked_mul(86400)?
        .checked_add(seconds_of_day(three_numbers(clock, ':')?)?)?
        .checked_sub(zone_offset_seconds(zone)?)?;
    u64::try_from(seconds)
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(fraction_micros(fraction)?)
}

#[cfg(target_os = "macos")]
fn three_numbers(text: &str, separator: char) -> Option<[i64; 3]> {
    let numbers = text
        .split(separator)
        .map(str::parse::<i64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    numbers.try_into().ok()
}

#[cfg(target_os = "macos")]
fn days_since_epoch([year, month, day]: [i64; 3]) -> Option<i64> {
    if !(1970..=9999).contains(&year) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last_day = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=last_day).contains(&day) {
        return None;
    }
    // Count years from March so the leap day falls at the end of a year.
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    Some(
        era * 146097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year
            - 719468,
    )
}

#[cfg(target_os = "macos")]
fn seconds_of_day([hour, minute, second]: [i64; 3]) -> Option<i64> {
    let valid = (0..24).contains(&hour) && (0..60).contains(&minute) && (0..60).contains(&second);
    valid.then_some(hour * 3600 + minute * 60 + second)
}

#[cfg(target_os = "macos")]
fn fraction_micros(fraction: &str) -> Option<u64> {
    if !(1..=6).contains(&fraction.len()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    fraction
        .parse::<u64>()
        .ok()?
        .checked_mul(10u64.pow(6 - fraction.len() as u32))
}

/// Reads a `+HHMM` or `-HHMM` offset.
#[cfg(target_os = "macos")]
fn zone_offset_seconds(zone: &str) -> Option<i64> {
    if zone.len() != 5 {
        return None;
    }
    let sign = match zone.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hours = zone.get(1..3)?.parse::<i64>().ok()?;
    let minutes = zone.get(3..5)?.parse::<i64>().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some((hours * 60 + minutes) * 60 * sign)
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
