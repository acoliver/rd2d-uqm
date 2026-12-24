use super::*;

/// Print the published matrix, optionally for one domain.
pub(super) fn list_scenarios(domain: Option<&str>) -> Result<(), String> {
    use uqm_rust::automation::suite::{Domain, MATRIX};

    if let Some(name) = domain {
        let selected = Domain::ALL
            .iter()
            .find(|candidate| candidate.name() == name)
            .ok_or_else(|| {
                format!(
                    "unknown domain {name:?}; known domains: {}",
                    Domain::ALL
                        .iter()
                        .map(|domain| domain.name())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        for scenario in uqm_rust::automation::suite::scenarios_for(*selected) {
            println!("{scenario}");
        }
        return Ok(());
    }

    for row in MATRIX {
        let domains = row
            .domains
            .iter()
            .map(|domain| domain.name())
            .collect::<Vec<_>>()
            .join(",");
        let tag = match row.fixture {
            Some(kind) => format!("fixture:{kind:?}"),
            None if row.composed_journey => format!("journey:{domains}"),
            None => domains,
        };
        println!("{}\t{tag}", row.scenario);
    }
    Ok(())
}

/// Print the scenarios that must run for the given changed paths.
pub(super) fn select_scenarios(paths: &[String]) -> Result<(), String> {
    for scenario in uqm_rust::automation::suite::select_for_changed_paths(paths) {
        println!("{scenario}");
    }
    Ok(())
}

/// Index every capture a suite produced, with the scenario that produced it.
///
/// A suite that runs thirty-two scenarios produces captures nobody will open
/// one directory at a time. The index gives each image a scenario, a size and
/// a digest, so a reviewer can see what was actually presented and a later run
/// can be compared against it rather than described.
///
/// Writes `gallery.json` at the suite root and prints a readable summary.
pub(super) fn build_gallery(suite: &Path) -> Result<(), String> {
    // A single-scenario run is its own bundle. Descending into it as well
    // would find its own run/ directory and count the same captures twice.
    let mut bundles: Vec<PathBuf> = Vec::new();
    if run_dir(suite).join("captures").is_dir() {
        bundles.push(suite.to_path_buf());
    } else {
        let entries =
            fs::read_dir(suite).map_err(|error| format!("read {}: {error}", suite.display()))?;
        for entry in entries {
            let path = entry
                .map_err(|error| format!("read {}: {error}", suite.display()))?
                .path();
            if path.is_dir() && run_dir(&path).join("captures").is_dir() {
                bundles.push(path);
            }
        }
        bundles.sort();
    }
    if bundles.is_empty() {
        return Err(format!(
            "{} contains no scenario bundle with captures",
            suite.display()
        ));
    }

    let mut images = Vec::new();
    for bundle in &bundles {
        let run = run_dir(bundle);
        let scenario = scenario_name(&run).unwrap_or_else(|| {
            bundle
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("unknown")
                .to_string()
        });
        let captures = run.join("captures");
        let mut files: Vec<PathBuf> = fs::read_dir(&captures)
            .map_err(|error| format!("read {}: {error}", captures.display()))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect();
        files.sort();
        for file in files {
            let bytes =
                fs::read(&file).map_err(|error| format!("read {}: {error}", file.display()))?;
            let name = file
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_string();
            images.push(serde_json::json!({
                "scenario": scenario,
                "checkpoint": name.trim_end_matches(".png"),
                "path": file.strip_prefix(suite).unwrap_or(&file).display().to_string(),
                "byte_length": bytes.len(),
                "sha256": format!("{:x}", Sha256::digest(&bytes)),
            }));
        }
    }

    let gallery = serde_json::json!({
        "schema": "uqm-autoplay-gallery-v1",
        "scenarios": bundles.len(),
        "captures": images.len(),
        "images": images,
    });
    let path = suite.join("gallery.json");
    fs::write(
        &path,
        serde_json::to_vec_pretty(&gallery)
            .map_err(|error| format!("serialize gallery: {error}"))?,
    )
    .map_err(|error| format!("write {}: {error}", path.display()))?;

    print_gallery(&images, bundles.len());
    Ok(())
}

fn print_gallery(images: &[serde_json::Value], scenario_count: usize) {
    println!("scenarios\t{scenario_count}");
    println!("captures\t{}", images.len());
    for image in images {
        println!(
            "{}\t{}\t{}",
            image["scenario"].as_str().unwrap_or("?"),
            image["checkpoint"].as_str().unwrap_or("?"),
            image["sha256"].as_str().unwrap_or("?")
        );
    }
}

/// The scenario a run recorded, if it got far enough to record one.
pub(super) fn scenario_name(run: &Path) -> Option<String> {
    let text = fs::read_to_string(run.join("resolved-scenario.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value["scenario"]["name"].as_str().map(str::to_owned)
}

/// Replay only verified retained inputs. Outcome comparison is separate from
/// input identity and excludes pixels and callback/wall-clock timing.
/// Where a bundle keeps its run documents.
///
/// A full LCAR bundle nests them under `run/` beside its snapshots; a bare
/// scenario bundle writes them at the top level. Both are produced by this
/// repository, so a reader that understands only one of them silently fails
/// on half the evidence.
pub(super) fn run_dir(bundle: &Path) -> PathBuf {
    let nested = bundle.join("run");
    if nested.is_dir() {
        nested
    } else {
        bundle.to_path_buf()
    }
}

/// Summarise a produced bundle, including the scenario it actually replayed.
pub(super) fn report_bundle(bundle: &Path) -> Result<(), String> {
    let run = run_dir(bundle);
    let resolved_path = run.join("resolved-scenario.json");
    let resolved: Option<uqm_rust::automation::lifecycle::ResolvedScenarioRecord> =
        match std::fs::read_to_string(&resolved_path) {
            Ok(text) => Some(
                serde_json::from_str(&text)
                    .map_err(|error| format!("parse {}: {error}", resolved_path.display()))?,
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("read {}: {error}", resolved_path.display())),
        };
    let Some(resolved) = resolved else {
        // The run stopped before it resolved a scenario. Say so plainly and
        // report whatever terminal state it did record, because a bundle from
        // a run that died is the one worth reading.
        println!("scenario\tunresolved: the run stopped before resolving a scenario");
        return report_terminal(&run);
    };

    resolved.validate().map_err(|error| error.to_string())?;
    let scenario = &resolved.scenario;
    println!("scenario\t{}", scenario.name);
    println!("fixture\t{}", scenario.fixture);
    println!("schema\t{}", scenario.schema);
    println!("scenario_input_identity\t{}", resolved.replay_identity);
    println!("scenario_version\t{}", scenario.scenario_version);
    println!("seed\t{}", scenario.seed);
    println!("requested_seed\t{}", scenario.requested_seed);
    println!("steps\t{}", scenario.step_count);

    report_terminal(&run)
}

/// Report whatever terminal state a run recorded, including none.
pub(super) fn report_terminal(run: &Path) -> Result<(), String> {
    let teardown_path = run.join("teardown-complete.json");
    match std::fs::read_to_string(&teardown_path) {
        Ok(text) => {
            let teardown: serde_json::Value = serde_json::from_str(&text)
                .map_err(|error| format!("parse {}: {error}", teardown_path.display()))?;
            println!("terminal\t{}", teardown["terminal"].as_str().unwrap_or("?"));
            // An interrupted run records why it stopped; a completed one does
            // not carry these, so they are printed when present rather than
            // demanded.
            for field in ["signal", "phase", "detail"] {
                match teardown.get(field) {
                    Some(serde_json::Value::String(text)) => println!("{field}\t{text}"),
                    Some(serde_json::Value::Number(number)) => println!("{field}\t{number}"),
                    _ => {}
                }
            }
        }
        // A bundle without teardown is the signature of a run that died, which
        // is worth reporting plainly rather than failing to summarise.
        Err(_) => println!("terminal\tabsent: the run did not reach teardown"),
    }
    Ok(())
}
