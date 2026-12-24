use super::*;

pub(super) fn validate_trace_and_captures(
    root: &Path,
    require_success: bool,
) -> Result<(), String> {
    let trace_path = root.join("run/trace.jsonl");
    let records = parse_trace(&trace_path)?;
    if records.first().map(|record| &record.kind) != Some(&RecordKind::RunStart)
        || records.last().map(|record| &record.kind) != Some(&RecordKind::RunEnd)
    {
        return Err("trace does not start with run_start and end with run_end".into());
    }
    let mut present_count = 0_usize;
    let mut semantic_count = 0_usize;
    let mut traced_captures = BTreeSet::new();
    let mut ordered_capture_labels: Vec<String> = Vec::new();
    for (sequence, record) in records.iter().enumerate() {
        if !record.has_valid_schema() || record.run != 1 || record.sequence != sequence as u64 {
            return Err("trace sequence/schema/run is not monotonic and exact".into());
        }
        if record.kind == RecordKind::Presentation {
            validate_presentation(record)?;
            present_count += 1;
        }
        if record.kind == RecordKind::SemanticAssertion {
            validate_semantic_assertion(record, require_success)?;
            semantic_count += 1;
        }
        if record.kind == RecordKind::Capture {
            validate_presentation(record)?;
            let label = capture_base(record)?;
            traced_captures.insert(format!("run/captures/{label}.png"));
            ordered_capture_labels.push(label);
        }
    }
    if require_success && (present_count == 0 || semantic_count == 0 || traced_captures.is_empty())
    {
        return Err("trace lacks present, semantic assertion, or capture evidence".into());
    }
    let actual_captures = collect_capture_paths(root)?;
    if traced_captures != actual_captures {
        return Err("capture trace records do not correlate exactly with PNG artifacts".into());
    }
    if require_success {
        validate_captures_differ(root, &ordered_capture_labels)?;
    }
    Ok(())
}

/// Reject a passing run where a capture marked `expect_change` is identical to
/// the one before it.
///
/// A frozen screen still completes captures and still records presentations, so
/// without this a proof passes while the player sees the previous frame. Only
/// captures the script marks are checked, because a legitimately static screen
/// sampled twice produces identical pixels.
pub(super) fn validate_captures_differ(
    root: &Path,
    ordered_labels: &[String],
) -> Result<(), String> {
    let script: serde_json::Value = read_json_value(&root.join("snapshots/script.json"))?;
    let expecting: BTreeSet<&str> = script
        .get("steps")
        .and_then(serde_json::Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .filter(|step| {
                    step.get("expect_change")
                        .and_then(serde_json::Value::as_bool)
                        == Some(true)
                })
                .filter_map(|step| step.get("label").and_then(serde_json::Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    if expecting.is_empty() {
        return Ok(());
    }

    let mut previous: Option<(String, String)> = None;
    for label in ordered_labels {
        let relative = format!("run/captures/{label}.png");
        let digest = hash_file(&root.join(&relative))?;
        if expecting.contains(label.as_str()) {
            if let Some((previous_label, previous_digest)) = &previous {
                if *previous_digest == digest {
                    return Err(format!(
                        "capture {label} is byte-identical to {previous_label}, so the screen \
                         never changed across a transition the script expected to be visible; \
                         the run presented no new frame"
                    ));
                }
            }
        }
        previous = Some((label.clone(), digest));
    }
    Ok(())
}

pub(super) fn validate_trace_failure(path: &Path) -> Result<(), String> {
    let records = parse_trace(path)?;
    if records.is_empty() {
        return Err("failure trace is empty".into());
    }
    for (sequence, record) in records.iter().enumerate() {
        if record.sequence != sequence as u64 || !record.has_valid_schema() {
            return Err("failure trace sequence is malformed".into());
        }
    }
    if records.last().map(|record| &record.kind) != Some(&RecordKind::RunEnd) {
        return Err("semantic failure trace lacks terminal run_end".into());
    }
    Ok(())
}

pub(super) fn parse_trace(path: &Path) -> Result<Vec<TraceRecord>, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("read trace {}: {error}", path.display()))?;
    if text.is_empty() || !text.ends_with('\n') {
        return Err("trace is empty or lacks a final newline".into());
    }
    text.lines()
        .map(|line| TraceRecord::from_jsonl(line).map_err(|error| error.to_string()))
        .collect()
}

pub(super) fn validate_presentation(record: &TraceRecord) -> Result<(), String> {
    let presentation = record
        .presentation
        .as_ref()
        .ok_or_else(|| "present/capture record lacks actual presentation evidence".to_string())?;
    if presentation.count == 0
        || presentation.count != record.present_seen
        || presentation.width == 0
        || presentation.height == 0
    {
        return Err("present/capture evidence is inconsistent".into());
    }
    Ok(())
}

pub(super) fn validate_semantic_assertion(
    record: &TraceRecord,
    require_success: bool,
) -> Result<(), String> {
    if let Some(activity) = &record.activity {
        if activity.word & activity.mask != activity.equals || !activity.passed {
            return Err("activity semantic assertion failed".into());
        }
        return Ok(());
    }
    let label = record
        .label
        .as_deref()
        .ok_or_else(|| "semantic assertion lacks typed evidence or a label".to_string())?;
    if require_success
        && ["failed", "mismatch", "error"]
            .iter()
            .any(|word| label.contains(word))
    {
        return Err("semantic assertion label reports failure".into());
    }
    Ok(())
}

pub(super) fn capture_base(record: &TraceRecord) -> Result<String, String> {
    let label = record
        .label
        .as_deref()
        .ok_or_else(|| "capture trace lacks label".to_string())?;
    let (base, generation) = label
        .rsplit_once("_gen")
        .ok_or_else(|| "capture trace label lacks generation".to_string())?;
    if base.is_empty()
        || generation
            .parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .is_none()
    {
        return Err("capture trace label has invalid generation".into());
    }
    Ok(base.into())
}
