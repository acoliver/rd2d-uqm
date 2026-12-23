#![forbid(unsafe_code)]
use std::error::Error;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[path = "replay_smoke/reentry.rs"]
mod reentry;

fn install_content(root: &Path) -> Result<(), Box<dyn Error>> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sc2/content");
    let archive = std::fs::File::open(source.join("packages/uqm-0.8.0-content.uqm"))?;
    let content = root.join("content");
    zip::ZipArchive::new(archive)?.extract(&content)?;
    std::fs::copy(source.join("version"), content.join("version"))?;
    Ok(())
}

fn scratch_with_content(prefix: &str) -> Result<tempfile::TempDir, Box<dyn Error>> {
    let root = tempfile::Builder::new().prefix(prefix).tempdir()?;
    install_content(root.path())?;
    Ok(root)
}

fn run_replay(
    root: &Path,
    scenario: &str,
    run: &str,
    parity: bool,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join(format!("{scenario}.json"));
    run_script(root, &script, run, parity)
}

fn run_script(
    root: &Path,
    path: &Path,
    run: &str,
    parity: bool,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let directory = root.join(run);
    std::fs::create_dir(&directory)?;
    let directory = directory.canonicalize()?;
    let script: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    if let Some(save) = script["start_save"]["path"].as_str() {
        let saves = directory.join("config/save");
        std::fs::create_dir_all(&saves)?;
        std::fs::copy(
            path.parent().ok_or("script has no directory")?.join(save),
            saves.join("uqmsave.00"),
        )?;
    }
    let summary = directory.join("summary.json");
    let log = std::fs::File::create(directory.join("game.log"))?;
    let mut command = Command::new(env!("CARGO_BIN_EXE_uqm"));
    if parity {
        command.env("UQM_PARITY", "1");
    } else {
        command.env_remove("UQM_PARITY");
    }
    let mut child = command
        .arg("--replay")
        .arg(path)
        .arg("--replay-summary")
        .arg(&summary)
        .arg("--automation-output")
        .arg(directory.join("automation"))
        .arg("--configdir")
        .arg(directory.join("config"))
        .arg("--contentdir")
        .arg(root.join("content").canonicalize()?)
        .args(["--res", "320x240", "--scale", "none"])
        .env("RUST_LOG", "info")
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log))
        .spawn()?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= Duration::from_secs(420) {
            child.kill()?;
            child.wait()?;
            panic!(
                "{run} exceeded the scenario wall-clock budget: {}",
                std::fs::read_to_string(directory.join("game.log"))?
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "{run} failed: {}
summary: {:?}
trace tail: {:?}",
        std::fs::read_to_string(directory.join("game.log"))?,
        std::fs::read_to_string(&summary),
        std::fs::read_to_string(directory.join("automation/trace.jsonl")).map(|trace| {
            trace
                .lines()
                .rev()
                .take(8)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
    );
    Ok(serde_json::from_slice(&std::fs::read(summary)?)?)
}

#[test]
fn super_melee_replays_complete_with_equal_nonempty_summaries() -> Result<(), Box<dyn Error>> {
    let root = scratch_with_content("replay-smoke-")?;
    let first = run_replay(root.path(), "super-melee-v1", "first", false)?;
    let second = run_replay(root.path(), "super-melee-v1", "second", false)?;
    for summary in [&first, &second] {
        assert_eq!(summary["completed"], true);
        for counter in ["inputs_admitted", "steps", "presents"] {
            assert!(
                summary[counter]
                    .as_u64()
                    .ok_or("counter is not an unsigned integer")?
                    > 0,
                "{counter}: {summary}"
            );
        }
        assert_eq!(summary["final_activity"], 0);
    }
    assert_eq!(first, second);
    eprintln!("replay summaries match: {first}");
    Ok(())
}

#[test]
fn solar_system_save_load_restores_sol_after_a_hyperspace_exit() -> Result<(), Box<dyn Error>> {
    let root = scratch_with_content("replay-solar-save-")?;
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native/sol-save-load-v1.json");
    let summary = run_script(root.path(), &script, "roundtrip", false)?;
    assert_eq!(summary["completed"], true, "{summary}");
    assert_eq!(summary["final_activity"], 4, "{summary}");
    assert!(
        summary["inputs_admitted"]
            .as_u64()
            .ok_or("input counter is not unsigned")?
            > 0
    );
    Ok(())
}

#[test]
#[serial_test::serial]
fn starbase_visits_run_the_owned_outfit_and_shipyard_sessions() -> Result<(), Box<dyn Error>> {
    let root = scratch_with_content("replay-starbase-ui-")?;
    let summary = run_replay(root.path(), "starbase-visit-v1", "visit", false)?;
    assert_eq!(summary["completed"], true, "{summary}");
    assert_eq!(summary["final_activity"], 4, "{summary}");
    assert_eq!(summary["inputs_admitted"], 1305, "{summary}");
    assert_eq!(summary["presents"], 2471, "{summary}");
    Ok(())
}

#[test]
fn campaign_failure_replays_complete_twice_with_identical_summaries() -> Result<(), Box<dyn Error>>
{
    let root = scratch_with_content("replay-campaign-")?;
    for scenario in ["lost-battle-v1", "lander-destroyed-v1"] {
        let first = run_replay(root.path(), scenario, &format!("{scenario}-first"), false)?;
        let second = run_replay(root.path(), scenario, &format!("{scenario}-second"), false)?;
        assert_eq!(first["completed"], true, "{scenario}: {first}");
        assert_eq!(first, second, "{scenario}");
        eprintln!("{scenario} replay summaries match: {first}");
    }
    Ok(())
}

#[test]
#[cfg(feature = "debug-process")]
fn quasispace_roundtrip_restores_the_saved_hyperspace_position() -> Result<(), Box<dyn Error>> {
    let root = scratch_with_content("replay-portal-")?;
    let summary = run_replay(
        root.path(),
        "campaign-s08f-portal-roundtrip",
        "roundtrip",
        false,
    )?;
    assert_eq!(summary["completed"], true);
    assert_eq!(summary["final_activity"], 515);
    Ok(())
}

#[cfg(feature = "debug-process")]
fn run_parity_scenario(root: &Path, name: &str) -> Result<(), Box<dyn Error>> {
    let scenario = format!("parity-{name}");
    let summary = run_replay(root, &scenario, name, true)?;
    assert_eq!(summary["completed"], true, "{name}: {summary}");
    let trace = std::fs::read_to_string(root.join(name).join("automation/parity.trace"))?;
    for boundary in ["I ", "S ", "P "] {
        assert!(
            trace.lines().any(|line| line.starts_with(boundary)),
            "{name} lacks {boundary}"
        );
    }
    let fields = std::fs::read_to_string(root.join(name).join("automation/parity.fields"))?;
    assert!(fields.contains("mode.boundary"), "{name} lacks mode fields");
    Ok(())
}

#[test]
#[cfg(feature = "debug-process")]
fn bounded_parity_scenarios_exercise_the_production_observer() -> Result<(), Box<dyn Error>> {
    let root = scratch_with_content("parity-runtime-")?;
    let path = root.path();
    let mut failed = Vec::new();
    for name in [
        "androsynth-blazer",
        "pkunk-rebirth",
        "chmmr-satellites",
        "death-spawn",
        "mixed-collision",
        "pool-full",
        "frame-sets",
        "star-contact",
        "melee-cyborg-a",
        "melee-cyborg-b",
        "melee-cyborg-c",
        "melee-cyborg-d",
        "new-game",
        "samatra",
    ] {
        // Catch a failed assertion so the remaining scenarios still run.
        let passed = match std::panic::catch_unwind(|| run_parity_scenario(path, name)) {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                println!("{name}: {error}");
                false
            }
            Err(_) => false,
        };
        if passed {
            println!("parity-scenario {name}: passed");
        } else {
            println!("parity-scenario {name}: failed");
            failed.push(name);
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("parity scenarios failed: {}", failed.join(", ")).into())
    }
}
