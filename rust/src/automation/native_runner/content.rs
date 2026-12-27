use super::*;

pub(super) const MAX_CONTENT_ARCHIVE_ENTRIES: usize = 100_000;

pub(super) const MAX_CONTENT_ARCHIVE_NAME_BYTES: u64 = 8 * 1024 * 1024;

pub(super) const MAX_CONTENT_ARCHIVE_ENTRY_NAME_BYTES: usize = 4096;

pub(super) fn find_content_package(content: &Path) -> Result<PathBuf, String> {
    let mut packages = Vec::new();
    for entry in fs::read_dir(content)
        .map_err(|error| format!("read content directory {}: {error}", content.display()))?
    {
        let entry = entry.map_err(|error| format!("read content entry: {error}"))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("inspect content entry {}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(format!(
                "content directory contains a non-regular entry: {}",
                path.display()
            ));
        }
        if path.extension().and_then(|value| value.to_str()) == Some("uqm") {
            packages.push(path);
        }
    }
    if packages.len() != 1 {
        return Err(format!(
            "content directory must contain exactly one .uqm package, found {}",
            packages.len()
        ));
    }
    Ok(packages.remove(0))
}

pub(super) fn content_version_from_filename(filename: &std::ffi::OsStr) -> Result<&str, String> {
    let filename = filename
        .to_str()
        .ok_or_else(|| "content package filename is not UTF-8".to_string())?;
    let version = filename
        .strip_prefix("uqm-")
        .and_then(|value| value.strip_suffix("-content.uqm"))
        .ok_or_else(|| "content package filename does not encode its version".to_string())?;
    if version.is_empty()
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return Err("content package filename has an invalid version".to_string());
    }
    Ok(version)
}

#[derive(Clone, Copy)]
pub(super) enum MaterializedEntryKind {
    File,
    Directory,
}

pub(super) struct MaterializedEntry {
    pub(super) relative_path: PathBuf,
    pub(super) kind: MaterializedEntryKind,
}

pub(super) struct MaterializedContent {
    pub(super) root: std::os::fd::OwnedFd,
    pub(super) entries: Vec<MaterializedEntry>,
    pub(super) top_level: std::collections::BTreeSet<std::ffi::OsString>,
}

impl MaterializedContent {
    pub(super) fn cleanup(&mut self) -> Result<(), String> {
        use std::os::fd::AsFd as _;

        while let Some(entry) = self.entries.pop() {
            let removal = (|| -> Result<(), String> {
                let (parent, filename) = open_relative_parent(&self.root, &entry.relative_path)?;
                let flags = match entry.kind {
                    MaterializedEntryKind::File => 0,
                    MaterializedEntryKind::Directory => sys::AT_REMOVEDIR,
                };
                sys::fs::unlink_at(parent.as_fd(), &filename, flags).map_err(|error| {
                    format!(
                        "remove materialized content {}: {error}",
                        entry.relative_path.display()
                    )
                })
            })();
            if let Err(error) = removal {
                self.entries.push(entry);
                return Err(error);
            }
        }
        Ok(())
    }

    pub(super) fn is_removed(&self) -> Result<bool, String> {
        use std::os::fd::AsFd as _;
        use std::os::unix::ffi::OsStrExt as _;

        for name in &self.top_level {
            let name = std::ffi::CString::new(name.as_bytes())
                .map_err(|_| "materialized top-level name contains a NUL byte".to_string())?;
            let present =
                sys::fs::exists_at_no_follow(self.root.as_fd(), &name).map_err(|error| {
                    format!(
                        "inspect materialized content {}: {error}",
                        name.to_string_lossy()
                    )
                })?;
            if present {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl Drop for MaterializedContent {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

pub(super) fn materialize_content_package(
    package: &Path,
    content_root: &Path,
    budget_bytes: u64,
    expected: Option<&NativeRetainedInput>,
) -> Result<MaterializedContent, String> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW);
    let mut package_file = options
        .open(package)
        .map_err(|error| format!("open content package {}: {error}", package.display()))?;
    let metadata = package_file
        .metadata()
        .map_err(|error| format!("inspect content package {}: {error}", package.display()))?;
    if !metadata.is_file() {
        return Err(format!(
            "content package is not a regular file: {}",
            package.display()
        ));
    }
    if let Some(expected) = expected {
        let mut digest = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let read = package_file
                .read(&mut buffer)
                .map_err(|error| format!("hash content package {}: {error}", package.display()))?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
        }
        if metadata.len() != expected.byte_length
            || format!("{:x}", digest.finalize()) != expected.sha256
        {
            return Err("retained content package changed before archive parsing".to_string());
        }
        package_file
            .rewind()
            .map_err(|error| format!("rewind content package {}: {error}", package.display()))?;
    }
    let mut archive = zip::ZipArchive::new(package_file)
        .map_err(|error| format!("parse content package {}: {error}", package.display()))?;
    let root = open_directory_path_nofollow(content_root)?;
    let mut materialized = MaterializedContent {
        root,
        entries: Vec::new(),
        top_level: std::collections::BTreeSet::new(),
    };
    let extraction = extract_archive(&mut archive, &mut materialized, budget_bytes);
    if let Err(error) = extraction {
        return match materialized.cleanup() {
            Ok(()) => Err(error),
            Err(cleanup) => Err(format!(
                "{error}; partial content cleanup failed: {cleanup}"
            )),
        };
    }
    Ok(materialized)
}

pub(super) fn extract_archive(
    archive: &mut zip::ZipArchive<fs::File>,
    materialized: &mut MaterializedContent,
    budget_bytes: u64,
) -> Result<(), String> {
    if archive.len() > MAX_CONTENT_ARCHIVE_ENTRIES {
        return Err(format!(
            "content package contains more than {MAX_CONTENT_ARCHIVE_ENTRIES} entries"
        ));
    }
    let mut declared_expanded = 0_u64;
    let mut written_expanded = 0_u64;
    let mut name_bytes = 0_u64;
    let mut seen = std::collections::BTreeSet::new();
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("read content package entry {index}: {error}"))?;
        let entry_name_bytes = entry.name_raw().len();
        if entry_name_bytes > MAX_CONTENT_ARCHIVE_ENTRY_NAME_BYTES {
            return Err(format!(
                "content package entry {index} has an overlong name"
            ));
        }
        name_bytes = name_bytes
            .checked_add(entry_name_bytes as u64)
            .ok_or_else(|| "content package entry-name length overflowed".to_string())?;
        if name_bytes > MAX_CONTENT_ARCHIVE_NAME_BYTES {
            return Err(format!(
                "content package entry names exceed {MAX_CONTENT_ARCHIVE_NAME_BYTES} bytes"
            ));
        }
        let relative = validate_archive_entry(index, &entry)?;
        if !seen.insert(relative.clone()) {
            return Err(format!(
                "content package entry {index} duplicates an earlier path"
            ));
        }
        declared_expanded = declared_expanded
            .checked_add(entry.size())
            .ok_or_else(|| "content package expanded length overflowed".to_string())?;
        if declared_expanded > budget_bytes {
            return Err(format!(
                "content package exceeds expansion budget {budget_bytes}"
            ));
        }
        let first = relative
            .components()
            .next()
            .ok_or_else(|| format!("content package entry {index} has an empty path"))?;
        materialized
            .top_level
            .insert(first.as_os_str().to_os_string());
        if entry.is_dir() {
            ensure_directories(materialized, &relative)?;
        } else {
            let expected = entry.size();
            extract_archive_file(
                materialized,
                &relative,
                &mut entry,
                expected,
                &mut written_expanded,
                budget_bytes,
            )?;
        }
    }
    Ok(())
}

pub(super) fn validate_archive_entry(
    index: usize,
    entry: &zip::read::ZipFile<'_, fs::File>,
) -> Result<PathBuf, String> {
    let relative = entry
        .enclosed_name()
        .ok_or_else(|| format!("content package entry {index} has an unsafe path"))?
        .to_path_buf();
    let Some(std::path::Component::Normal(first)) = relative.components().next() else {
        return Err(format!(
            "content package entry {index} has an empty or unsafe path"
        ));
    };
    if first == "version" || first == "packages" {
        return Err(format!(
            "content package entry {index} conflicts with retained input layout"
        ));
    }
    if let Some(mode) = entry.unix_mode() {
        let kind = u64::from(mode) & u64::from(sys::S_IFMT);
        let expected = if entry.is_dir() {
            u64::from(sys::S_IFDIR)
        } else {
            u64::from(sys::S_IFREG)
        };
        if kind != 0 && kind != expected {
            return Err(format!(
                "content package entry {index} has an unsupported or contradictory Unix file type"
            ));
        }
    }
    Ok(relative)
}

pub(super) fn extract_archive_file<R: io::Read>(
    materialized: &mut MaterializedContent,
    relative: &Path,
    input: &mut R,
    expected: u64,
    written_expanded: &mut u64,
    budget_bytes: u64,
) -> Result<(), String> {
    let (parent, filename) = ensure_parent_directories(materialized, relative)?;
    let mut output = create_file_at(&parent, &filename, relative)?;
    materialized.entries.push(MaterializedEntry {
        relative_path: relative.to_path_buf(),
        kind: MaterializedEntryKind::File,
    });
    let mut buffer = [0_u8; 64 * 1024];
    let mut written = 0_u64;
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|error| format!("extract content entry {}: {error}", relative.display()))?;
        if read == 0 {
            break;
        }
        written = written
            .checked_add(read as u64)
            .ok_or_else(|| "content entry written length overflowed".to_string())?;
        *written_expanded = written_expanded
            .checked_add(read as u64)
            .ok_or_else(|| "content package written length overflowed".to_string())?;
        if written > expected || *written_expanded > budget_bytes {
            return Err(format!(
                "content entry {} exceeds the authority expansion budget",
                relative.display()
            ));
        }
        output
            .write_all(&buffer[..read])
            .map_err(|error| format!("extract content entry {}: {error}", relative.display()))?;
    }
    if written != expected {
        return Err(format!(
            "content entry {} length changed during extraction",
            relative.display()
        ));
    }
    use std::os::unix::fs::PermissionsExt as _;
    // Not synced: this copy is deleted after the run, and a sync per file can
    // use up the run's whole time limit on a slow disk.
    output
        .set_permissions(fs::Permissions::from_mode(0o640))
        .map_err(|error| format!("publish content entry {}: {error}", relative.display()))
}

pub(super) fn ensure_parent_directories(
    materialized: &mut MaterializedContent,
    relative: &Path,
) -> Result<(std::os::fd::OwnedFd, std::ffi::CString), String> {
    let parent = relative
        .parent()
        .ok_or_else(|| format!("content entry has no parent: {}", relative.display()))?;
    let directory = ensure_directories(materialized, parent)?;
    let filename = relative
        .file_name()
        .ok_or_else(|| format!("content entry has no filename: {}", relative.display()))?;
    Ok((directory, component_cstring(filename)?))
}

pub(super) fn ensure_directories(
    materialized: &mut MaterializedContent,
    relative: &Path,
) -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::AsFd as _;

    let mut current = duplicate_fd(&materialized.root)?;
    let mut traversed = PathBuf::new();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(format!("unsafe content directory {}", relative.display()));
        };
        let name_c = component_cstring(name)?;
        traversed.push(name);
        let created = match sys::fs::make_directory_at(current.as_fd(), &name_c, 0o700) {
            Ok(()) => {
                materialized.entries.push(MaterializedEntry {
                    relative_path: traversed.clone(),
                    kind: MaterializedEntryKind::Directory,
                });
                true
            }
            Err(error) if error.raw_os_error() == Some(sys::EEXIST) => false,
            Err(error) => {
                return Err(format!(
                    "create content directory {}: {error}",
                    traversed.display()
                ));
            }
        };
        current = open_directory_at(&current, &name_c, &traversed)?;
        if created {
            sys::fs::change_mode(current.as_fd(), 0o750).map_err(|error| {
                format!("publish content directory {}: {error}", traversed.display())
            })?;
        }
    }
    Ok(current)
}
