use super::*;

/// Validate exact selection, durable transitions and the complete bounded offline index.
/// A valid failed suite remains failed; this function does not convert diagnostics to proof.
pub fn validate_accounting(root: &Path, selected: &[Scenario]) -> Result<SuiteManifest, String> {
    if selected.is_empty()
        || selected
            .iter()
            .map(|script| &script.path)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != selected.len()
    {
        return Err("native suite expected selection must be nonempty and unique".into());
    }
    let snapshot =
        crate::evidence::EvidenceReader::open_native(root).map_err(|error| error.to_string())?;
    {
        let read = |path: &str| snapshot.read(path).map_err(|error| error.to_string());
        let manifest: SuiteManifest = serde_json::from_slice(&read("suite-manifest.json")?)
            .map_err(|error| error.to_string())?;
        let index: SuiteIndex = serde_json::from_slice(&read("suite-index.json")?)
            .map_err(|error| error.to_string())?;
        let request = read("suite-request.json")?;
        if !describes_selection(&snapshot, &manifest, &index, &request, selected)? {
            return Err("native suite selection, schema or complete inventory mismatch".into());
        }
        validate_outcome(&manifest)?;
        validate_gallery(&snapshot, &manifest, &index)?;
        validate_teardown(&snapshot, &manifest)?;
        validate_retained_journal(&snapshot, &manifest, &index)?;
        validate_retained_scenarios(root, &snapshot, &manifest)?;
        Ok(manifest)
    }
}

/// Whether the bundle is a finished run of exactly `selected` with a complete index.
fn describes_selection(
    snapshot: &crate::evidence::EvidenceReader,
    manifest: &SuiteManifest,
    index: &SuiteIndex,
    request: &[u8],
    selected: &[Scenario],
) -> Result<bool, String> {
    let expected_request =
        serde_json::to_vec_pretty(selected).map_err(|error| error.to_string())?;
    Ok(manifest.schema == "uqm-native-suite-v1"
        && index.schema == "uqm-native-suite-index-v1"
        && manifest.finalized
        && request == expected_request
        && manifest.request == crate::retained_identity("suite-request.json", request)
        && manifest
            .scenarios
            .iter()
            .map(|row| &row.script)
            .eq(selected)
        && index.passed == manifest.passed
        && index.files.iter().eq(snapshot
            .files()
            .iter()
            .filter(|file| file.relative_path != "suite-index.json")))
}

fn validate_gallery(
    snapshot: &crate::evidence::EvidenceReader,
    manifest: &SuiteManifest,
    index: &SuiteIndex,
) -> Result<(), String> {
    let read = |path: &str| snapshot.read(path).map_err(|error| error.to_string());
    let images = gallery_images(manifest, &index.files);
    if read("suite-gallery.json")?
        != serde_json::to_vec_pretty(&images).map_err(|error| error.to_string())?
        || read("suite-gallery.html")? != gallery_html(manifest, &images)?
    {
        return Err("native suite gallery disagrees with indexed image origins or outcomes".into());
    }
    Ok(())
}
