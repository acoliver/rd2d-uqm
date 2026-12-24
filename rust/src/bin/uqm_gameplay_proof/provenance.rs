use super::*;

pub(super) fn validate_production(
    manifest: &ProductionManifest,
    require_host: bool,
) -> Result<(), String> {
    if !is_hex(&manifest.git_head, 40)
        || manifest.profile != "release"
        || manifest.features != PRODUCTION_FEATURES
        || !supported_target(&manifest.target)
        || !is_hex(&manifest.executable.sha256, 64)
    {
        return Err("production artifact manifest is not exact canonical production".into());
    }
    validate_relative_path(&manifest.executable.path)?;
    if require_host && manifest.target != host_target()? {
        return Err(format!(
            "production target {} does not match native host {}",
            manifest.target,
            host_target()?
        ));
    }
    Ok(())
}

pub(super) fn parse_production(value: &serde_json::Value) -> Result<ProductionManifest, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "production manifest root is not an object".to_string())?;
    if object.get("schema").and_then(|value| value.as_str()) != Some(PRODUCTION_SCHEMA)
        || object.get("dirty").and_then(|value| value.as_bool()) != Some(false)
    {
        return Err("production manifest schema/cleanliness is invalid".into());
    }
    let git_head = required_string(object, "git_head")?;
    let target = required_string(object, "target")?;
    let profile = required_string(object, "profile")?;
    let features = object
        .get("features")
        .and_then(|value| value.as_array())
        .ok_or_else(|| "production features are absent".to_string())?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "production feature is not a string".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let artifacts = object
        .get("artifacts")
        .and_then(|value| value.as_array())
        .ok_or_else(|| "production artifacts are absent".to_string())?;
    let mut executable = artifacts.iter().filter(|artifact| {
        artifact.get("role").and_then(|value| value.as_str()) == Some("executable")
    });
    let artifact = executable
        .next()
        .ok_or_else(|| "production manifest lacks executable".to_string())?;
    if executable.next().is_some() {
        return Err("production manifest has duplicate executable artifacts".into());
    }
    Ok(ProductionManifest {
        git_head,
        target,
        profile,
        features,
        executable: ProductionArtifact {
            path: artifact
                .get("path")
                .and_then(|value| value.as_str())
                .ok_or_else(|| "production executable path is absent".to_string())?
                .into(),
            sha256: artifact
                .get("sha256")
                .and_then(|value| value.as_str())
                .ok_or_else(|| "production executable digest is absent".to_string())?
                .into(),
        },
    })
}

pub(super) fn required_string(
    object: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<String, String> {
    object
        .get(field)
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("production field {field} is absent or malformed"))
}

pub(super) fn verify_source_binding(repo_root: &Path, expected_head: &str) -> Result<(), String> {
    let top = git_output(
        repo_root,
        &["rev-parse", "--show-toplevel"],
        "repository root",
    )?;
    let canonical_top =
        fs::canonicalize(top.trim()).map_err(|error| format!("canonicalize git root: {error}"))?;
    if canonical_top != repo_root {
        return Err("repository path is not the canonical git root".into());
    }
    let head = git_output(repo_root, &["rev-parse", "HEAD"], "HEAD")?;
    if head.trim() != expected_head {
        return Err("current repository HEAD differs from production manifest".into());
    }
    let status = git_command(repo_root)
        .args(["status", "--porcelain=v1", "--untracked-files=all", "-z"])
        .output()
        .map_err(|error| format!("run git source cleanliness check: {error}"))?;
    if !status.status.success() || !status.stdout.is_empty() {
        return Err("gameplay proof requires a clean source tree including untracked files".into());
    }
    Ok(())
}

pub(super) fn git_command(root: &Path) -> Command {
    let mut safe_directory = std::ffi::OsString::from("safe.directory=");
    safe_directory.push(root.as_os_str());
    let mut command = Command::new("git");
    command.arg("-c").arg(safe_directory).current_dir(root);
    command
}

pub(super) fn git_output(root: &Path, args: &[&str], label: &str) -> Result<String, String> {
    let output = git_command(root)
        .args(args)
        .output()
        .map_err(|error| format!("run git for {label}: {error}"))?;
    if !output.status.success() {
        return Err(format!("git failed to provide {label}"));
    }
    String::from_utf8(output.stdout).map_err(|error| format!("git {label} is not UTF-8: {error}"))
}

pub(super) fn host_target() -> Result<String, String> {
    let output = Command::new("rustc")
        .arg("-vV")
        .output()
        .map_err(|error| format!("run rustc -vV: {error}"))?;
    String::from_utf8(output.stdout)
        .map_err(|error| format!("rustc output is not UTF-8: {error}"))?
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_string))
        .ok_or_else(|| "rustc did not report a host target".into())
}

pub(super) fn supported_target(target: &str) -> bool {
    matches!(
        target,
        "aarch64-apple-darwin"
            | "x86_64-apple-darwin"
            | "aarch64-unknown-linux-gnu"
            | "x86_64-unknown-linux-gnu"
    )
}
