use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Instant;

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
    let mut command = tool::command(cargo);
    command.current_dir(root.join("rust")).args([
        "test",
        "--locked",
        "--no-default-features",
        "--features",
        "audio_heart,debug-process",
        "-p",
        "uqm",
        "--test",
        "replay_smoke",
        "--",
        "--test-threads=1",
    ]);
    let started = Instant::now();
    let output = tool::output(&mut command)?;
    let elapsed = started.elapsed();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let results = parse_results(&stdout);
    let success = output.status.success()
        && count(&results, Outcome::Passed) >= 1
        && count(&results, Outcome::Failed) == 0
        && count(&results, Outcome::DidNotFinish) == 0;
    let report = build_report(
        commit,
        elapsed.as_secs_f64(),
        &output.status,
        &results,
        &stdout,
        &stderr,
        success,
    );
    std::fs::write(report_path, report)
        .map_err(|error| format!("write {}: {error}", report_path.display()))?;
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

fn parse_results(stdout: &str) -> Vec<(String, Outcome)> {
    let mut results = Vec::new();
    for line in stdout.lines() {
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

fn build_report(
    commit: &str,
    wall_seconds: f64,
    status: &ExitStatus,
    results: &[(String, Outcome)],
    stdout: &str,
    stderr: &str,
    success: bool,
) -> String {
    let mut report = format!(
        "# replay-nightly report\n\n- commit: {commit}\n- result: {}\n- wall time: {wall_seconds:.1} seconds\n- cargo exit status: {status}\n- counts: {}\n\n## Tests\n",
        if success { "pass" } else { "fail" },
        counts(results)
    );
    for (name, outcome) in results {
        report.push_str(&format!("- {name}: {}\n", outcome.label()));
    }
    if !success {
        report.push_str(&tail_section("stdout (last 60 lines)", &tail(stdout, 60)));
        report.push_str(&tail_section("stderr (last 40 lines)", &tail(stderr, 40)));
    }
    report
}

fn tail_section(title: &str, content: &str) -> String {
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::quality::tool::{fixture_directory, fixture_program};

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    fn run_fixture(body: &str) -> (Result<(), String>, String) {
        let root = fixture_directory();
        std::fs::create_dir(root.path().join("rust")).unwrap();
        let cargo = fixture_program(root.path(), body);
        let report = root.path().join("report.md");
        let result = run_with(root.path(), &report, cargo.as_os_str(), COMMIT);
        (result, std::fs::read_to_string(report).unwrap())
    }

    #[test]
    fn all_tests_passing_reports_each_test_as_passed() {
        let (result, report) = run_fixture(
            r#"
printf '%s\n' 'test first_test ... ok' 'test second_test ... ok' 'test result: ok. 2 passed; 0 failed; 0 ignored'
"#,
        );
        assert!(result.is_ok(), "{result:?}");
        assert!(report.contains(COMMIT), "{report}");
        assert!(report.contains("- result: pass"), "{report}");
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
        let (result, report) = run_fixture(
            r#"
echo 'error[E0308]: mismatched types' >&2
exit 101
"#,
        );
        assert!(result.unwrap_err().contains("passed=0"));
        assert!(report.contains("- result: fail"), "{report}");
        assert!(
            report.contains("error[E0308]: mismatched types"),
            "{report}"
        );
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
