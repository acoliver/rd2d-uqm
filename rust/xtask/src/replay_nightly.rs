use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::quality::tool;

pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let report = parse_args(args)?;
    let commit = head_commit(root)?;
    run_with(root, &report, OsStr::new(&crate::quality::cargo()), &commit)
}

fn parse_args(args: &[String]) -> Result<PathBuf, String> {
    if args.len() == 2 && args[0] == "--report" {
        Ok(PathBuf::from(&args[1]))
    } else {
        Err("usage: cargo xtask replay-nightly --report PATH".into())
    }
}

fn head_commit(root: &Path) -> Result<String, String> {
    let output = tool::output(
        tool::command("git")
            .current_dir(root)
            .args(["rev-parse", "HEAD"]),
    )?;
    if !output.status.success() {
        return Err(format!(
            "git rev-parse HEAD failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if commit.is_empty() {
        return Err("git rev-parse HEAD returned no commit".into());
    }
    Ok(commit)
}

fn run_with(root: &Path, report_path: &Path, cargo: &OsStr, commit: &str) -> Result<(), String> {
    run_inner(
        root,
        report_path,
        cargo,
        commit,
        Duration::from_secs(1800),
        OsStr::new("/usr/bin/log"),
    )
}

fn run_inner(
    root: &Path,
    report_path: &Path,
    cargo: &OsStr,
    commit: &str,
    launch_limit: Duration,
    log_program: &OsStr,
) -> Result<(), String> {
    let executable = match build_tests(root, cargo) {
        Ok(executable) => executable,
        Err(failure) => {
            let report = Report {
                commit,
                status: failure.status.as_ref(),
                stderr: &failure.stderr,
                ..Report::default()
            };
            write_report(report_path, &report.text())?;
            return Err(failure.message);
        }
    };
    let launch_seconds = match probe_first_launch(&executable, launch_limit, log_program)? {
        LaunchOutcome::Launched(elapsed) => elapsed.as_secs_f64(),
        LaunchOutcome::Failed(status) => {
            write_report(report_path, &launch_failure_report(commit, &status))?;
            return Err(format!("replay-nightly: first launch failed: {status}"));
        }
        LaunchOutcome::Held { kernel_line } => {
            write_report(report_path, &not_run_report(commit, &kernel_line))?;
            return Err(format!(
                "tests did not run: macOS held the new build for more than {:.1} seconds",
                launch_limit.as_secs_f64()
            ));
        }
    };
    let mut command = tool::command(cargo);
    command.current_dir(root.join("rust"));
    command.args(test_command_args());
    command.args(["--", "--test-threads=1", "--show-output"]);
    let started = Instant::now();
    let output = tool::output(&mut command)?;
    let elapsed = started.elapsed();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let results = parse_results(&stdout);
    let parity = parse_parity(&stdout);
    let success = output.status.success()
        && count(&results, Outcome::Passed) >= 1
        && count(&results, Outcome::Failed) == 0
        && count(&results, Outcome::DidNotFinish) == 0;
    let report = Report {
        commit,
        success,
        wall_seconds: Some(elapsed.as_secs_f64()),
        status: Some(&output.status),
        first_launch: Some(launch_seconds),
        results: &results,
        parity: &parity,
        stdout: &stdout,
        stderr: &stderr,
    };
    write_report(report_path, &report.text())?;
    if success {
        Ok(())
    } else {
        Err(format!(
            "replay-nightly: {} cargo={}",
            counts(&results),
            output.status
        ))
    }
}

fn write_report(report_path: &Path, report: &str) -> Result<(), String> {
    std::fs::write(report_path, report)
        .map_err(|error| format!("write {}: {error}", report_path.display()))
}

// Shared so the build step and the real run request exactly the same artifacts.
fn test_command_args() -> [&'static str; 9] {
    [
        "test",
        "--locked",
        "--no-default-features",
        "--features",
        "audio_heart,debug-process",
        "-p",
        "uqm",
        "--test",
        "replay_smoke",
    ]
}

struct BuildFailure {
    status: Option<ExitStatus>,
    stderr: String,
    message: String,
}

fn build_tests(root: &Path, cargo: &OsStr) -> Result<PathBuf, BuildFailure> {
    let mut command = tool::command(cargo);
    command.current_dir(root.join("rust"));
    command.args(test_command_args());
    command.args(["--no-run", "--message-format=json-render-diagnostics"]);
    let output = match tool::output(&mut command) {
        Ok(output) => output,
        Err(error) => {
            return Err(BuildFailure {
                status: None,
                stderr: String::new(),
                message: error,
            });
        }
    };
    let status = output.status;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !status.success() {
        return Err(BuildFailure {
            status: Some(status),
            stderr,
            message: format!("replay-nightly: {} cargo={}", counts(&[]), status),
        });
    }
    match find_executable(&stdout) {
        Some(executable) => Ok(executable),
        None => Err(BuildFailure {
            status: Some(status),
            stderr,
            message: "replay-nightly: build produced no compiler-artifact for the uqm bin target"
                .into(),
        }),
    }
}

fn find_executable(stdout: &str) -> Option<PathBuf> {
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if message.get("reason").and_then(|value| value.as_str()) != Some("compiler-artifact") {
            continue;
        }
        let Some(target) = message.get("target") else {
            continue;
        };
        if target.get("name").and_then(|value| value.as_str()) != Some("uqm") {
            continue;
        }
        let is_bin = target
            .get("kind")
            .and_then(|value| value.as_array())
            .is_some_and(|kinds| kinds.iter().any(|kind| kind.as_str() == Some("bin")));
        if !is_bin {
            continue;
        }
        if let Some(executable) = message
            .get("executable")
            .and_then(|value| value.as_str())
            .filter(|path| !path.is_empty())
        {
            return Some(PathBuf::from(executable));
        }
    }
    None
}

enum LaunchOutcome {
    Launched(Duration),
    Failed(ExitStatus),
    Held { kernel_line: String },
}

fn probe_first_launch(
    executable: &Path,
    limit: Duration,
    log_program: &OsStr,
) -> Result<LaunchOutcome, String> {
    let mut command = tool::command(executable);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = tool::spawn(&mut command)?;
    let pid = child.id();
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let elapsed = started.elapsed();
                return Ok(if status.success() {
                    LaunchOutcome::Launched(elapsed)
                } else {
                    LaunchOutcome::Failed(status)
                });
            }
            Ok(None) => {
                if started.elapsed() >= limit {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(LaunchOutcome::Held {
                        kernel_line: kernel_line(log_program, pid, started.elapsed()),
                    });
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                return Err(format!(
                    "waiting for first launch of {}: {error}",
                    executable.display()
                ));
            }
        }
    }
}

fn kernel_line(log_program: &OsStr, pid: u32, waited: Duration) -> String {
    // The line may date from the start of the launch, so search the whole wait.
    let window = format!("{}m", waited.as_secs() / 60 + 2);
    let predicate = format!("process == \"kernel\" AND eventMessage CONTAINS \"Security policy would not allow process: {pid}\"");
    let mut command = tool::command(log_program);
    command.args([
        "show",
        "--last",
        &window,
        "--style",
        "compact",
        "--predicate",
        &predicate,
    ]);
    let Ok(output) = tool::output(&mut command) else {
        return "none found".into();
    };
    if !output.status.success() {
        return "none found".into();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find(|line| line.contains("Security policy"))
        .map(str::to_string)
        .unwrap_or_else(|| "none found".into())
}

fn launch_failure_report(commit: &str, status: &ExitStatus) -> String {
    format!(
        "# replay-nightly report\n\n- commit: {commit}\n- result: fail\n- first launch exit status: {status}\n"
    )
}

fn not_run_report(commit: &str, kernel_line: &str) -> String {
    format!(
        "# replay-nightly report\n\n- commit: {commit}\n- result: not run\n- tests did not run: macOS held the new build\n- kernel line: {kernel_line}\n"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Passed,
    Failed,
    Ignored,
    DidNotFinish,
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::Ignored => "ignored",
            Outcome::DidNotFinish => "did not finish",
        }
    }
}

struct ParityLine {
    name: String,
    passed: bool,
}

fn parse_results(stdout: &str) -> Vec<(String, Outcome)> {
    let mut results = Vec::new();
    for line in stdout.lines() {
        // Everything after these markers is captured test output, not results.
        if line == "successes:" || line == "failures:" {
            break;
        }
        let Some(rest) = line.strip_prefix("test ") else {
            continue;
        };
        if rest.starts_with("result:") {
            continue;
        }
        let Some(index) = rest.find(" ...") else {
            continue;
        };
        let name = &rest[..index];
        if name.is_empty() {
            continue;
        }
        let result = rest[index + 4..].trim_start();
        let outcome = if result == "ok" {
            Outcome::Passed
        } else if result == "FAILED" {
            Outcome::Failed
        } else if result.starts_with("ignored") {
            Outcome::Ignored
        } else {
            Outcome::DidNotFinish
        };
        results.push((name.to_string(), outcome));
    }
    results
}

fn parse_parity(stdout: &str) -> Vec<ParityLine> {
    let mut lines = Vec::new();
    for line in stdout.lines() {
        let Some(rest) = line.strip_prefix("parity-scenario ") else {
            continue;
        };
        let Some((name, outcome)) = rest.rsplit_once(": ") else {
            continue;
        };
        let passed = match outcome {
            "passed" => true,
            "failed" => false,
            _ => continue,
        };
        if name.is_empty() {
            continue;
        }
        lines.push(ParityLine {
            name: name.to_string(),
            passed,
        });
    }
    lines
}

fn count(results: &[(String, Outcome)], wanted: Outcome) -> usize {
    results.iter().filter(|(_, r)| *r == wanted).count()
}

fn counts(results: &[(String, Outcome)]) -> String {
    format!(
        "passed={} failed={} ignored={} did_not_finish={}",
        count(results, Outcome::Passed),
        count(results, Outcome::Failed),
        count(results, Outcome::Ignored),
        count(results, Outcome::DidNotFinish)
    )
}

#[derive(Default)]
struct Report<'a> {
    commit: &'a str,
    success: bool,
    wall_seconds: Option<f64>,
    status: Option<&'a ExitStatus>,
    first_launch: Option<f64>,
    results: &'a [(String, Outcome)],
    parity: &'a [ParityLine],
    stdout: &'a str,
    stderr: &'a str,
}

impl Report<'_> {
    fn text(&self) -> String {
        let mut report = format!(
            "# replay-nightly report\n\n- commit: {}\n- result: {}\n",
            self.commit,
            if self.success { "pass" } else { "fail" }
        );
        if let Some(wall_seconds) = self.wall_seconds {
            report.push_str(&format!("- wall time: {wall_seconds:.1} seconds\n"));
        }
        if let Some(status) = self.status {
            report.push_str(&format!("- cargo exit status: {status}\n"));
        }
        if let Some(first_launch) = self.first_launch {
            report.push_str(&format!("- first launch: {first_launch:.1} seconds\n"));
        }
        report.push_str(&format!("- counts: {}\n\n## Tests\n", counts(self.results)));
        for (name, outcome) in self.results {
            report.push_str(&format!("- {name}: {}\n", outcome.label()));
        }
        if !self.parity.is_empty() {
            report.push_str("\n## Parity scenarios\n\n");
        }
        for line in self.parity {
            let outcome = if line.passed { "passed" } else { "failed" };
            report.push_str(&format!("- {}: {outcome}\n", line.name));
        }
        if !self.success {
            report.push_str(&tail_section(
                "stdout (last 60 lines)",
                &tail(self.stdout, 60),
            ));
            report.push_str(&tail_section(
                "stderr (last 40 lines)",
                &tail(self.stderr, 40),
            ));
        }
        report
    }
}

fn tail_section(title: &str, content: &str) -> String {
    if content.is_empty() {
        return String::new();
    }
    let fence = fence_for(content);
    format!("\n## {title}\n\n{fence}\n{content}\n{fence}\n")
}

fn tail(text: &str, count: usize) -> String {
    text.lines()
        .rev()
        .take(count)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

// A fence longer than any backtick run in the content cannot be closed by it.
fn fence_for(content: &str) -> String {
    let mut longest = 0usize;
    let mut run = 0usize;
    for ch in content.chars() {
        if ch == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat(longest.max(2) + 1)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::quality::tool::{fixture_directory, fixture_program};

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    const GAME_OK: &str = "printf '#!/bin/sh\\nexit 0\\n' > game.sh";
    const GAME_HANGS: &str = "printf '#!/bin/sh\\nexec sleep 60\\n' > game.sh";
    const GAME_FAILS: &str = "printf '#!/bin/sh\\nexit 1\\n' > game.sh";

    fn build_step(game: &str) -> String {
        format!(
            "{game}\nprintf '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"uqm\",\"kind\":[\"bin\"]}},\"executable\":\"%s/game.sh\"}}\\n' \"$(pwd)\""
        )
    }

    fn fixture_script(build_body: &str, test_body: &str) -> String {
        format!(
            "\nprintf '%s\\n' \"$*\" >> calls.log\ncase \"$*\" in\n*--no-run*)\n{build_body}\n  exit 0\n  ;;\nesac\n{test_body}\n"
        )
    }

    fn run_fixture_with(
        build_body: &str,
        test_body: &str,
        launch_limit: Duration,
        log_body: Option<&str>,
    ) -> (Result<(), String>, String, String) {
        let root = fixture_directory();
        std::fs::create_dir(root.path().join("rust")).unwrap();
        let cargo = fixture_program(root.path(), &fixture_script(build_body, test_body));
        let log_program: PathBuf = match log_body {
            Some(body) => fixture_program(root.path(), body),
            None => PathBuf::from("/usr/bin/log"),
        };
        let report = root.path().join("report.md");
        let result = run_inner(
            root.path(),
            &report,
            cargo.as_os_str(),
            COMMIT,
            launch_limit,
            log_program.as_os_str(),
        );
        let report = std::fs::read_to_string(&report).unwrap();
        let calls =
            std::fs::read_to_string(root.path().join("rust").join("calls.log")).unwrap_or_default();
        (result, report, calls)
    }

    fn run_fixture(test_body: &str) -> (Result<(), String>, String) {
        let (result, report, _) = run_fixture_with(
            &build_step(GAME_OK),
            test_body,
            Duration::from_secs(30),
            None,
        );
        (result, report)
    }

    #[test]
    fn all_tests_passing_reports_each_test_as_passed() {
        let (result, report) = run_fixture(
            r#"printf '%s\n' 'test first_test ... ok' 'test second_test ... ok' 'test result: ok. 2 passed; 0 failed; 0 ignored'"#,
        );
        assert!(result.is_ok(), "{result:?}");
        assert!(report.contains(COMMIT), "{report}");
        assert!(report.contains("- result: pass"), "{report}");
        assert!(report.contains("- first launch:"), "{report}");
        assert!(report.contains("- first_test: passed"), "{report}");
        assert!(report.contains("- second_test: passed"), "{report}");
    }

    #[test]
    fn a_failed_test_reports_the_failure_and_output_tails() {
        let (result, report) = run_fixture(
            r#"
printf '%s\n' 'test good_test ... ok' '```rust' 'test bad_test ... FAILED' 'failure detail line'
echo 'stderr detail line' >&2
exit 101
"#,
        );
        assert!(result.unwrap_err().contains("failed=1"));
        assert!(report.contains("- result: fail"), "{report}");
        assert!(report.contains("- bad_test: failed"), "{report}");
        assert!(report.contains("failure detail line"), "{report}");
        assert!(report.contains("stderr detail line"), "{report}");
        assert!(report.contains("````"), "{report}");
    }

    #[test]
    fn a_test_without_a_result_did_not_finish() {
        let (result, report) = run_fixture(
            r#"
printf '%s\n' 'test finished_test ... ok' 'test dying_test ...'
exit 101
"#,
        );
        assert!(result.unwrap_err().contains("did_not_finish=1"));
        assert!(report.contains("- finished_test: passed"), "{report}");
        assert!(report.contains("- dying_test: did not finish"), "{report}");
    }

    #[test]
    fn exit_zero_with_no_tests_is_a_failure() {
        let (result, report) =
            run_fixture(r#"printf '%s\n' 'test result: ok. 0 passed; 0 failed; 0 ignored'"#);
        assert!(result.unwrap_err().contains("passed=0"));
        assert!(report.contains("- result: fail"), "{report}");
    }

    #[test]
    fn a_build_failure_reports_the_compiler_stderr() {
        let (result, report, _) = run_fixture_with(
            "echo 'error[E0308]: mismatched types' >&2\nexit 101",
            "",
            Duration::from_secs(30),
            None,
        );
        assert!(result.unwrap_err().contains("passed=0"));
        assert!(report.contains("- result: fail"), "{report}");
        assert!(
            report.contains("error[E0308]: mismatched types"),
            "{report}"
        );
    }

    #[test]
    fn a_held_first_launch_reports_not_run_with_the_kernel_line() {
        let (result, report, calls) = run_fixture_with(
            &build_step(GAME_HANGS),
            "printf '%s\\n' 'test never_runs ... ok'",
            Duration::from_millis(200),
            Some(
                "printf '%s\\n' 'Dec 22 07:00:00 kernel: Security policy would not allow process: 4242' 'unrelated line'",
            ),
        );
        let error = result.unwrap_err();
        assert!(error.starts_with("tests did not run"), "{error}");
        assert!(report.contains("- result: not run"), "{report}");
        assert!(
            report.contains("tests did not run: macOS held the new build"),
            "{report}"
        );
        assert!(
            report.contains("kernel line: Dec 22 07:00:00 kernel: Security policy"),
            "{report}"
        );
        assert_eq!(calls.lines().count(), 1, "{calls}");
    }

    #[test]
    fn a_held_first_launch_with_a_failing_log_reports_no_kernel_line() {
        let (result, report, calls) = run_fixture_with(
            &build_step(GAME_HANGS),
            "printf '%s\\n' 'test never_runs ... ok'",
            Duration::from_millis(200),
            Some("exit 1"),
        );
        let error = result.unwrap_err();
        assert!(error.starts_with("tests did not run"), "{error}");
        assert!(report.contains("- result: not run"), "{report}");
        assert!(report.contains("kernel line: none found"), "{report}");
        assert_eq!(calls.lines().count(), 1, "{calls}");
    }

    #[test]
    fn a_failing_first_launch_is_fail_not_not_run() {
        let (result, report, calls) = run_fixture_with(
            &build_step(GAME_FAILS),
            "printf '%s\\n' 'test never_runs ... ok'",
            Duration::from_secs(30),
            None,
        );
        assert!(result.is_err(), "{result:?}");
        assert!(report.contains("- result: fail"), "{report}");
        assert!(!report.contains("not run"), "{report}");
        assert_eq!(calls.lines().count(), 1, "{calls}");
    }

    #[test]
    fn parity_scenario_lines_appear_in_the_report() {
        let (result, report) = run_fixture(
            r#"printf '%s\n' 'test bounded_parity_scenarios_exercise_the_production_observer ... ok' 'test result: ok. 1 passed; 0 failed; 0 ignored' 'parity-scenario alpha: passed' 'parity-scenario beta: failed'"#,
        );
        assert!(result.is_ok(), "{result:?}");
        assert!(report.contains("## Parity scenarios"), "{report}");
        assert!(report.contains("- alpha: passed"), "{report}");
        assert!(report.contains("- beta: failed"), "{report}");
    }

    #[test]
    fn a_test_line_after_the_successes_marker_is_not_counted() {
        let (result, report) = run_fixture(
            r#"printf '%s\n' 'test good_test ... ok' 'test result: ok. 1 passed; 0 failed; 0 ignored' 'successes:' 'test sneaky ... FAILED'"#,
        );
        assert!(result.is_ok(), "{result:?}");
        assert!(report.contains("- good_test: passed"), "{report}");
        assert!(!report.contains("sneaky"), "{report}");
    }

    #[test]
    fn wrong_arguments_are_a_usage_error() {
        let root = fixture_directory();
        assert!(run(root.path(), &[]).is_err());
        assert!(run(root.path(), &["--bogus".into()]).is_err());
        assert!(run(root.path(), &["--report".into()]).is_err());
        assert!(run(
            root.path(),
            &["--report".into(), "x".into(), "extra".into()]
        )
        .is_err());
    }
}
