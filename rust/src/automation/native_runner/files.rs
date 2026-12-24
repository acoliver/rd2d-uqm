use super::*;

pub(super) fn open_directory_path_nofollow(path: &Path) -> Result<std::os::fd::OwnedFd, String> {
    let resolved;
    let path = if path.is_absolute() {
        let parent = path
            .parent()
            .ok_or_else(|| format!("content root has no parent directory: {}", path.display()))?;
        let name = path
            .file_name()
            .ok_or_else(|| format!("content root has no directory name: {}", path.display()))?;
        resolved = fs::canonicalize(parent)
            .map_err(|error| format!("resolve content-root parent {}: {error}", parent.display()))?
            .join(name);
        resolved.as_path()
    } else {
        path
    };
    let mut current = if path.is_absolute() {
        open_directory_raw(c"/", Path::new("/"))?
    } else {
        open_directory_raw(c".", Path::new("."))?
    };
    for component in path.components() {
        match component {
            std::path::Component::RootDir | std::path::Component::CurDir => continue,
            std::path::Component::Normal(name) => {
                current = open_directory_at(&current, &component_cstring(name)?, path)?;
            }
            _ => return Err(format!("unsafe content root path: {}", path.display())),
        }
    }
    Ok(current)
}

pub(super) fn open_relative_parent(
    root: &std::os::fd::OwnedFd,
    relative: &Path,
) -> Result<(std::os::fd::OwnedFd, std::ffi::CString), String> {
    let mut current = duplicate_fd(root)?;
    let parent = relative.parent().unwrap_or_else(|| Path::new(""));
    for component in parent.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(format!("unsafe materialized path: {}", relative.display()));
        };
        current = open_directory_at(&current, &component_cstring(name)?, parent)?;
    }
    let filename = relative
        .file_name()
        .ok_or_else(|| format!("materialized path has no filename: {}", relative.display()))?;
    Ok((current, component_cstring(filename)?))
}

pub(super) fn open_directory_raw(
    path: &std::ffi::CStr,
    display: &Path,
) -> Result<std::os::fd::OwnedFd, String> {
    sys::fd::open(
        path,
        sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC | sys::O_NOFOLLOW,
    )
    .map_err(|error| format!("open content directory {}: {error}", display.display()))
}

pub(super) fn open_directory_at(
    parent: &std::os::fd::OwnedFd,
    name: &std::ffi::CStr,
    display: &Path,
) -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::AsFd as _;

    sys::fd::open_at(
        parent.as_fd(),
        name,
        sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC | sys::O_NOFOLLOW,
        0,
    )
    .map_err(|error| format!("open content directory {}: {error}", display.display()))
}

pub(super) fn create_file_at(
    parent: &std::os::fd::OwnedFd,
    name: &std::ffi::CStr,
    display: &Path,
) -> Result<fs::File, String> {
    use std::os::fd::AsFd as _;

    sys::fd::open_at(
        parent.as_fd(),
        name,
        sys::O_WRONLY | sys::O_CREAT | sys::O_EXCL | sys::O_CLOEXEC | sys::O_NOFOLLOW,
        0o600,
    )
    .map(fs::File::from)
    .map_err(|error| format!("create content entry {}: {error}", display.display()))
}

pub(super) fn duplicate_fd(fd: &std::os::fd::OwnedFd) -> Result<std::os::fd::OwnedFd, String> {
    use std::os::fd::AsFd as _;

    sys::fd::duplicate_close_on_exec(fd.as_fd())
        .map_err(|error| format!("duplicate content directory descriptor: {error}"))
}

pub(super) fn component_cstring(value: &std::ffi::OsStr) -> Result<std::ffi::CString, String> {
    use std::os::unix::ffi::OsStrExt as _;

    std::ffi::CString::new(value.as_bytes())
        .map_err(|_| "content path component contains a NUL byte".to_string())
}

pub(super) fn copy_executable_bounded(
    source: &Path,
    destination: &Path,
    limit: u64,
) -> Result<(), String> {
    copy_regular_bounded(source, destination, limit)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

        let mut options = fs::OpenOptions::new();
        options
            .read(true)
            .custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW);
        let file = match options.open(destination) {
            Ok(file) => file,
            Err(error) => {
                return copy_failure_cleanup(
                    destination,
                    format!(
                        "open retained executable {} for mode binding: {error}",
                        destination.display()
                    ),
                );
            }
        };
        if let Err(error) = file.set_permissions(fs::Permissions::from_mode(0o550)) {
            drop(file);
            return copy_failure_cleanup(
                destination,
                format!(
                    "set retained executable mode on {}: {error}",
                    destination.display()
                ),
            );
        }
        let metadata = match file.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                drop(file);
                return copy_failure_cleanup(
                    destination,
                    format!(
                        "inspect retained executable {} after mode binding: {error}",
                        destination.display()
                    ),
                );
            }
        };
        if !metadata.is_file() || metadata.permissions().mode() & 0o7777 != 0o550 {
            drop(file);
            return copy_failure_cleanup(
                destination,
                format!(
                    "retained executable {} does not have exact mode 0550",
                    destination.display()
                ),
            );
        }
    }
    Ok(())
}

pub(super) fn copy_regular_bounded(
    source: &Path,
    destination: &Path,
    limit: u64,
) -> Result<(), String> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut input_options = fs::OpenOptions::new();
    input_options.read(true);
    #[cfg(unix)]
    input_options.custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW);
    let input = input_options
        .open(source)
        .map_err(|error| format!("open linked-build input {}: {error}", source.display()))?;
    let metadata = input
        .metadata()
        .map_err(|error| format!("inspect linked-build input {}: {error}", source.display()))?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(format!(
            "linked-build input is not a bounded regular file: {}",
            source.display()
        ));
    }
    copy_bounded_reader(input, source, destination, metadata.len(), limit)
}

pub(super) fn copy_bounded_reader<R: io::Read>(
    input: R,
    source: &Path,
    destination: &Path,
    expected_length: u64,
    limit: u64,
) -> Result<(), String> {
    if expected_length > limit {
        return Err("copy exceeds member bound".into());
    }
    crate::automation::native_budget::reserve(destination, expected_length)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| {
            format!(
                "create linked-build input {}: {error}",
                destination.display()
            )
        })?;
    let mut input = input;
    let copied = match io::copy(&mut input.by_ref().take(expected_length), &mut output) {
        Ok(copied) => copied,
        Err(error) => {
            drop(output);
            return copy_failure_cleanup(
                destination,
                format!("copy linked-build input {}: {error}", source.display()),
            );
        }
    };
    let mut extra = [0_u8; 1];
    if copied > limit || copied != expected_length || !matches!(input.read(&mut extra), Ok(0)) {
        drop(output);
        return copy_failure_cleanup(
            destination,
            format!(
                "linked-build input {} changed length or exceeded its limit",
                source.display()
            ),
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Err(error) = output.set_permissions(fs::Permissions::from_mode(0o640)) {
            drop(output);
            return copy_failure_cleanup(
                destination,
                format!(
                    "publish linked-build input {}: {error}",
                    destination.display()
                ),
            );
        }
    }
    if let Err(error) = output.sync_all() {
        drop(output);
        return copy_failure_cleanup(
            destination,
            format!("sync linked-build input {}: {error}", destination.display()),
        );
    }
    Ok(())
}

pub(super) fn copy_failure_cleanup(destination: &Path, failure: String) -> Result<(), String> {
    match fs::remove_file(destination) {
        Ok(()) => Err(failure),
        Err(error) => Err(format!(
            "{failure}; remove partial linked-build input {}: {error}",
            destination.display()
        )),
    }
}

pub(super) fn read_regular_file_nofollow_bounded(
    path: &Path,
    limit: u64,
) -> Result<Vec<u8>, String> {
    crate::automation::native_window::read_regular_nofollow_bounded(path, limit)
        .map_err(|error| format!("read regular file {}: {error}", path.display()))
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn regular_file_identity(path: &Path) -> Result<(u64, String), String> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW);
    let mut file = options
        .open(path)
        .map_err(|error| format!("open regular file {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("inspect opened file {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("path is not a regular file: {}", path.display()));
    }
    let mut digest = Sha256::new();
    let mut byte_length = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("read regular file {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        byte_length = byte_length
            .checked_add(count as u64)
            .ok_or_else(|| format!("regular file length overflow: {}", path.display()))?;
        digest.update(&buffer[..count]);
    }
    if byte_length != metadata.len() {
        return Err(format!(
            "regular file changed while reading: {}",
            path.display()
        ));
    }
    Ok((byte_length, format!("{:x}", digest.finalize())))
}

pub(super) fn retained_input(root: &Path, path: &Path) -> Result<NativeRetainedInput, String> {
    let (byte_length, sha256) = relative_regular_file_identity(path)?;
    let relative = path
        .strip_prefix(root)
        .map_err(|_| format!("retained input escaped evidence root: {}", path.display()))?;
    Ok(NativeRetainedInput {
        relative_path: relative.to_string_lossy().into_owned(),
        byte_length,
        sha256,
    })
}

/// Flush a finished regular file to stable storage without following links.
pub(super) fn sync_regular_file(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(sys::O_NOFOLLOW | sys::O_NONBLOCK)
        .open(path)
        .map_err(|error| format!("open {} for sync: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("inspect {} for sync: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    file.sync_all()
        .map_err(|error| format!("sync {}: {error}", path.display()))
}

#[cfg(unix)]
pub(super) fn opened_parent(
    path: &Path,
) -> Result<(std::os::fd::OwnedFd, std::ffi::CString), String> {
    use std::os::unix::ffi::OsStrExt as _;

    let parent = path
        .parent()
        .ok_or_else(|| format!("path has no parent: {}", path.display()))?;
    let filename = path
        .file_name()
        .ok_or_else(|| format!("path has no filename: {}", path.display()))?;
    let parent = std::ffi::CString::new(parent.as_os_str().as_bytes())
        .map_err(|_| format!("path parent contains NUL: {}", path.display()))?;
    let filename = std::ffi::CString::new(filename.as_bytes())
        .map_err(|_| format!("path filename contains NUL: {}", path.display()))?;
    let descriptor = sys::fd::open(
        &parent,
        sys::O_RDONLY | sys::O_DIRECTORY | sys::O_CLOEXEC | sys::O_NOFOLLOW,
    )
    .map_err(|error| format!("open parent directory {}: {error}", path.display()))?;
    Ok((descriptor, filename))
}

#[cfg(unix)]
pub(super) fn relative_regular_file_identity(path: &Path) -> Result<(u64, String), String> {
    use std::os::fd::AsFd as _;

    let (parent, filename) = opened_parent(path)?;
    let descriptor = sys::fd::open_at(
        parent.as_fd(),
        &filename,
        sys::O_RDONLY | sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK,
        0,
    )
    .map_err(|error| format!("open retained input {}: {error}", path.display()))?;
    let mut file = fs::File::from(descriptor);
    let metadata = file
        .metadata()
        .map_err(|error| format!("inspect retained input {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("retained input is not regular: {}", path.display()));
    }
    let mut digest = Sha256::new();
    let mut byte_length = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("read retained input {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        byte_length = byte_length
            .checked_add(count as u64)
            .ok_or_else(|| format!("retained input length overflow: {}", path.display()))?;
        digest.update(&buffer[..count]);
    }
    if byte_length != metadata.len() {
        return Err(format!(
            "retained input changed while reading: {}",
            path.display()
        ));
    }
    Ok((byte_length, format!("{:x}", digest.finalize())))
}

#[cfg(not(unix))]
pub(super) fn relative_regular_file_identity(path: &Path) -> Result<(u64, String), String> {
    regular_file_identity(path)
}

#[cfg(unix)]
pub(in crate::automation) fn write_bytes_atomic_noclobber(
    path: &Path,
    bytes: &[u8],
) -> Result<(), String> {
    crate::automation::native_budget::reserve(path, bytes.len() as u64)?;
    use std::os::fd::AsFd as _;
    use std::os::unix::ffi::OsStringExt as _;
    use std::os::unix::fs::PermissionsExt as _;

    let (parent, filename) = opened_parent(path)?;
    let temporary_name = path
        .file_name()
        .ok_or_else(|| format!("path has no filename: {}", path.display()))?
        .to_os_string();
    let mut temporary_name = temporary_name.into_vec();
    temporary_name.extend_from_slice(b".tmp");
    let temporary_name = std::ffi::CString::new(temporary_name)
        .map_err(|_| format!("temporary path contains NUL: {}", path.display()))?;
    let descriptor = sys::fd::open_at(
        parent.as_fd(),
        &temporary_name,
        sys::O_WRONLY | sys::O_CREAT | sys::O_EXCL | sys::O_CLOEXEC | sys::O_NOFOLLOW,
        0o600,
    )
    .map_err(|error| format!("create temporary for {}: {error}", path.display()))?;
    let mut file = fs::File::from(descriptor);
    use std::io::Write as _;
    if let Err(error) = file
        .write_all(bytes)
        .and_then(|()| file.set_permissions(fs::Permissions::from_mode(0o640)))
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = sys::fs::unlink_at(parent.as_fd(), &temporary_name, 0);
        return Err(format!("write temporary for {}: {error}", path.display()));
    }
    drop(file);
    if let Err(error) = sys::fs::link_at(parent.as_fd(), &temporary_name, parent.as_fd(), &filename)
    {
        let _ = sys::fs::unlink_at(parent.as_fd(), &temporary_name, 0);
        return Err(format!("publish {}: {error}", path.display()));
    }
    sys::fs::unlink_at(parent.as_fd(), &temporary_name, 0)
        .map_err(|error| format!("remove temporary for {}: {error}", path.display()))?;
    sys::fs::sync(parent.as_fd())
        .map_err(|error| format!("sync parent for {}: {error}", path.display()))?;
    Ok(())
}

#[cfg(not(unix))]
pub(in crate::automation) fn write_bytes_atomic_noclobber(
    path: &Path,
    bytes: &[u8],
) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|error| format!("create {}: {error}", path.display()))?;
    use std::io::Write as _;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("write {}: {error}", path.display()))
}

pub(super) fn write_json_atomic(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|error| format!("serialize {}: {error}", path.display()))?;
    bytes.push(b'\n');
    write_bytes_atomic_noclobber(path, &bytes)
}
