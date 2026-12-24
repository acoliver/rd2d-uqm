use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ImageOrigin {
    OsWindowOriginal,
    DerivedClient,
    RendererReadback,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GalleryImage {
    pub(super) scenario: usize,
    pub(super) origin: ImageOrigin,
    pub(super) artifact: uqm_rust::automation::NativeRetainedInput,
}

pub(super) fn gallery_images(
    manifest: &SuiteManifest,
    files: &[uqm_rust::automation::NativeRetainedInput],
) -> Vec<GalleryImage> {
    let mut images = Vec::new();
    for (scenario, row) in manifest.scenarios.iter().enumerate() {
        let native = format!("{}/screenshots/", row.directory);
        let renderer = format!("{}/automation/captures/", row.directory);
        for artifact in files
            .iter()
            .filter(|file| file.relative_path.ends_with(".png"))
        {
            let origin = if artifact.relative_path.starts_with(&native) {
                if artifact.relative_path.ends_with(".os.png") {
                    ImageOrigin::OsWindowOriginal
                } else {
                    ImageOrigin::DerivedClient
                }
            } else if artifact.relative_path.starts_with(&renderer) {
                ImageOrigin::RendererReadback
            } else {
                continue;
            };
            images.push(GalleryImage {
                scenario,
                origin,
                artifact: artifact.clone(),
            });
        }
    }
    images
}

pub(super) fn gallery_html(
    manifest: &SuiteManifest,
    images: &[GalleryImage],
) -> Result<Vec<u8>, String> {
    use std::fmt::Write as _;
    let mut html = String::from("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Native autoplay suite</title><h1>Native autoplay suite</h1><p>Original OS images, derived client crops and supplementary renderer readbacks are identified separately. An image in a failed suite is diagnostic evidence, not an accepted checkpoint.</p><ol>");
    for (index, row) in manifest.scenarios.iter().enumerate() {
        let state = match row.state {
            ScenarioState::NotRun => "not run",
            ScenarioState::Attempted => "attempted",
            ScenarioState::Completed { .. } => "completed",
            ScenarioState::Failed { .. } => "failed",
        };
        write!(
            html,
            "<li>{}: {} ({} ms)",
            html_escape(&row.script.path),
            state,
            row.elapsed_ms
        )
        .map_err(|error| error.to_string())?;
        for image in images.iter().filter(|image| image.scenario == index) {
            let path = html_escape(&image.artifact.relative_path);
            write!(html, "<figure><a href=\"{path}\"><img loading=\"lazy\" width=\"640\" src=\"{path}\" alt=\"{path}\"></a><figcaption>{:?}: {} bytes; SHA-256 {}</figcaption></figure>", image.origin, image.artifact.byte_length, image.artifact.sha256).map_err(|error| error.to_string())?;
        }
        html.push_str("</li>");
    }
    html.push_str("</ol></html>\n");
    Ok(html.into_bytes())
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
