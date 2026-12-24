use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub(super) fn collect_paths(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    collect_files(root, root, &mut paths)?;
    paths.sort();
    Ok(paths)
}

fn collect_files(root: &Path, current: &Path, paths: &mut Vec<PathBuf>) -> Result<(), String> {
    if !fs::symlink_metadata(current)
        .map_err(|error| format!("inspect directory: {error}"))?
        .is_dir()
    {
        return Err(format!(
            "snapshot directory is not a real directory: {}",
            current.display()
        ));
    }
    for entry in fs::read_dir(current)
        .map_err(|error| format!("read directory {}: {error}", current.display()))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        if file_type.is_dir() {
            collect_files(root, &path, paths)?;
        } else if file_type.is_file() {
            paths.push(path);
        } else {
            return Err(format!(
                "unsupported filesystem entry under {}",
                root.display()
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.contains('\\') || path.starts_with('/') || path.ends_with('/') {
        return Err(format!(
            "artifact path is not normalized relative UTF-8: {path:?}"
        ));
    }
    if Path::new(path)
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!(
            "artifact path contains traversal/non-normal components: {path}"
        ));
    }
    let normalized = Path::new(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    if normalized != path {
        return Err(format!("artifact path is not normalized: {path}"));
    }
    Ok(())
}

pub(super) fn hash_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(super) fn relative_path(root: &Path, path: &Path) -> Result<String, String> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| format!("{} is outside {}", path.display(), root.display()))?;
    let value = relative
        .to_str()
        .ok_or_else(|| format!("path is not UTF-8: {}", relative.display()))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    validate_relative_path(&value)?;
    Ok(value)
}

pub(super) fn copy_new(source: &Path, destination: &Path) -> Result<(), String> {
    let mut input = fs::File::open(source)
        .map_err(|error| format!("open snapshot source {}: {error}", source.display()))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| format!("create snapshot {}: {error}", destination.display()))?;
    std::io::copy(&mut input, &mut output)
        .map_err(|error| format!("copy snapshot {}: {error}", destination.display()))?;
    fs::set_permissions(
        destination,
        fs::metadata(source)
            .map_err(|error| format!("read snapshot permissions {}: {error}", source.display()))?
            .permissions(),
    )
    .map_err(|error| {
        format!(
            "preserve snapshot permissions {}: {error}",
            destination.display()
        )
    })?;
    output
        .sync_all()
        .map_err(|error| format!("sync snapshot {}: {error}", destination.display()))
}

pub(super) fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let bytes = fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("parse {}: {error}", path.display()))
}

pub(super) fn read_json_value(path: &Path) -> Result<serde_json::Value, String> {
    read_json(path)
}

pub(super) fn write_new_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    write_new(path, &bytes)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("create {}: {error}", path.display()))?;
    file.write_all(bytes).map_err(|error| error.to_string())?;
    file.flush().map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())
}

pub(super) fn write_atomic_new_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "manifest has no parent".to_string())?;
    let temp = parent.join(format!(
        ".{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| "manifest name is not UTF-8".to_string())?
    ));
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    write_new(&temp, &bytes)?;
    if path.exists() {
        let _ = fs::remove_file(&temp);
        return Err(format!("refusing to replace existing {}", path.display()));
    }
    fs::rename(&temp, path).map_err(|error| format!("publish {}: {error}", path.display()))?;
    fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("sync manifest directory {}: {error}", parent.display()))
}
