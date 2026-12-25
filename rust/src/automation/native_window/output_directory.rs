//! The directory a proof run publishes into, bound by descriptor so a replaced
//! path cannot redirect it.

#[cfg(not(unix))]
use super::files::read_regular_nofollow_bounded;
use std::fs;
use std::path::Path;
#[cfg(not(unix))]
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use uqm_platform::macos::DirectoryWatch;
#[cfg(unix)]
use uqm_platform::os as sys;
#[cfg(target_os = "linux")]
use uqm_platform::os::directory_watch::DirectoryWatch;

#[derive(Debug)]
pub(super) struct BoundOutputDirectory {
    #[cfg(unix)]
    directory: fs::File,
    #[cfg(not(unix))]
    path: PathBuf,
}

impl BoundOutputDirectory {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            let directory = fs::OpenOptions::new()
                .read(true)
                .custom_flags(sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_DIRECTORY)
                .open(path)
                .map_err(|error| format!("open native-window output directory: {error}"))?;
            if !directory
                .metadata()
                .map_err(|error| format!("inspect native-window output directory: {error}"))?
                .is_dir()
            {
                return Err("native-window output root is not a directory".to_string());
            }
            Ok(Self { directory })
        }
        #[cfg(not(unix))]
        {
            let metadata = fs::symlink_metadata(path)
                .map_err(|error| format!("inspect native-window output directory: {error}"))?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err("native-window output root is not a real directory".to_string());
            }
            Ok(Self {
                path: path.to_path_buf(),
            })
        }
    }

    /// Replace `name` atomically by rename.
    ///
    /// These files are the live handshake between the game and its observer
    /// on one machine, written once per presentation. Rename makes each whole
    /// document visible to the other process at once; a flush to stable
    /// storage adds nothing for a reader on the same host and a full sync per
    /// presentation was a large share of each frame. The controller syncs the
    /// final state and acknowledgement once before it hashes them.
    #[cfg(unix)]
    pub(super) fn publish(
        &self,
        name: &std::ffi::OsStr,
        bytes: &[u8],
        label: &str,
    ) -> Result<(), String> {
        use std::ffi::CString;
        use std::io::Write as _;
        use std::os::fd::AsFd as _;
        use std::os::unix::ffi::OsStrExt as _;

        let name = CString::new(name.as_bytes())
            .map_err(|_| format!("native-window {label} filename contains NUL"))?;
        let temporary = CString::new(format!(".{}.tmp", name.to_string_lossy()))
            .map_err(|_| format!("native-window {label} temporary filename contains NUL"))?;
        let directory = self.directory.as_fd();
        let descriptor = sys::fd::open_at(
            directory,
            &temporary,
            sys::O_WRONLY | sys::O_CREAT | sys::O_EXCL | sys::O_CLOEXEC | sys::O_NOFOLLOW,
            0o600,
        )
        .map_err(|error| format!("create native-window {label} temporary: {error}"))?;
        let mut file = fs::File::from(descriptor);
        if let Err(error) = file.write_all(bytes).and_then(|()| file.write_all(b"\n")) {
            drop(file);
            let _ = sys::fs::unlink_at(directory, &temporary, 0);
            return Err(format!("write native-window {label}: {error}"));
        }
        drop(file);
        if let Err(error) = sys::fs::rename_at(directory, &temporary, directory, &name) {
            let _ = sys::fs::unlink_at(directory, &temporary, 0);
            return Err(format!("publish native-window {label}: {error}"));
        }
        Ok(())
    }

    #[cfg(not(unix))]
    pub(super) fn publish(
        &self,
        name: &std::ffi::OsStr,
        bytes: &[u8],
        label: &str,
    ) -> Result<(), String> {
        use std::io::Write as _;

        let destination = self.path.join(name);
        let temporary = destination.with_extension("json.tmp");
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .map_err(|error| format!("create native-window {label} temporary: {error}"))?;
        if let Err(error) = file.write_all(bytes).and_then(|()| file.write_all(b"\n")) {
            drop(file);
            let _ = fs::remove_file(&temporary);
            return Err(format!("write native-window {label}: {error}"));
        }
        drop(file);
        if let Err(error) = fs::rename(&temporary, &destination) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("publish native-window {label}: {error}"));
        }
        Ok(())
    }

    #[cfg(unix)]
    pub(super) fn read(
        &self,
        name: &std::ffi::OsStr,
        byte_limit: u64,
        label: &str,
    ) -> Result<Vec<u8>, String> {
        use std::ffi::CString;
        use std::io::Read as _;
        use std::os::fd::AsFd as _;
        use std::os::unix::ffi::OsStrExt as _;

        let name = CString::new(name.as_bytes())
            .map_err(|_| format!("native-window {label} filename contains NUL"))?;
        let descriptor = sys::fd::open_at(
            self.directory.as_fd(),
            &name,
            sys::O_RDONLY | sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK,
            0,
        )
        .map_err(|error| format!("open native-window {label}: {error}"))?;
        let mut file = fs::File::from(descriptor);
        if !file
            .metadata()
            .map_err(|error| format!("inspect native-window {label}: {error}"))?
            .is_file()
        {
            return Err(format!("native-window {label} is not a regular file"));
        }
        let mut bytes = Vec::new();
        file.by_ref()
            .take(byte_limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| format!("read native-window {label}: {error}"))?;
        if bytes.len() as u64 > byte_limit {
            return Err(format!("native-window {label} exceeds its byte budget"));
        }
        Ok(bytes)
    }

    #[cfg(not(unix))]
    pub(super) fn read(
        &self,
        name: &std::ffi::OsStr,
        byte_limit: u64,
        label: &str,
    ) -> Result<Vec<u8>, String> {
        let bytes = read_regular_nofollow_bounded(&self.path.join(name), byte_limit)
            .map_err(|error| format!("read native-window {label}: {error}"))?;
        if bytes.len() as u64 > byte_limit {
            return Err(format!("native-window {label} exceeds its byte budget"));
        }
        Ok(bytes)
    }
}

/// Wakes a waiter when something is published into a [`BoundOutputDirectory`].
///
/// Every publish renames a new file over the target, which replaces the file
/// inode, so the directory is watched rather than either file. The kernel
/// remembers a change that happened before [`Self::wait`] was called, so a
/// publish racing the waiter is not lost. A wake only means "look again":
/// callers still read and validate the files themselves and keep their own
/// deadlines.
#[derive(Debug)]
pub struct DirectoryChangeWake {
    changed: std::sync::atomic::AtomicBool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    watch: DirectoryWatch,
}

impl BoundOutputDirectory {
    /// Watch this directory through the descriptor it is already bound to, so
    /// replacing the directory path afterwards cannot redirect the watch.
    pub(crate) fn change_wake(&self) -> Result<DirectoryChangeWake, String> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let watch = {
            use std::os::fd::AsFd as _;

            DirectoryWatch::new(self.directory.as_fd())
                .map_err(|error| format!("create native-window change wake: {error}"))?
        };
        Ok(DirectoryChangeWake {
            changed: std::sync::atomic::AtomicBool::new(true),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            watch,
        })
    }
}

impl DirectoryChangeWake {
    /// Consume a directory notification without rereading unchanged state on
    /// supervisor timer ticks. The initial state must always be inspected.
    pub fn take_changed(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.changed
                .swap(false, std::sync::atomic::Ordering::AcqRel)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            self.changed.load(std::sync::atomic::Ordering::Acquire)
        }
    }

    /// Return when the directory changed or after `timeout`, whichever is
    /// first. An interrupted wait counts as a wake.
    pub fn wait(&self, timeout: std::time::Duration) -> std::io::Result<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            if timeout.is_zero() {
                return Ok(());
            }
            if self.watch.wait(timeout)? {
                self.changed
                    .store(true, std::sync::atomic::Ordering::Release);
            }
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            std::thread::sleep(timeout);
            Ok(())
        }
    }
}

impl super::super::child_session::ChangeWait for DirectoryChangeWake {
    fn poll_interval(&self) -> std::time::Duration {
        std::time::Duration::from_millis(100)
    }

    fn wait(&self, timeout: std::time::Duration) -> std::io::Result<()> {
        DirectoryChangeWake::wait(self, timeout)
    }
}

impl BoundOutputDirectory {
    #[cfg(unix)]
    pub(super) fn contains(&self, name: &std::ffi::OsStr) -> Result<bool, String> {
        use std::ffi::CString;
        use std::os::fd::AsFd as _;
        use std::os::unix::ffi::OsStrExt as _;

        let name = CString::new(name.as_bytes())
            .map_err(|_| "native-window output filename contains NUL".to_string())?;
        sys::fs::exists_at_no_follow(self.directory.as_fd(), &name)
            .map_err(|error| format!("inspect native-window output: {error}"))
    }

    #[cfg(not(unix))]
    pub(super) fn contains(&self, name: &std::ffi::OsStr) -> Result<bool, String> {
        match fs::symlink_metadata(self.path.join(name)) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("inspect native-window output: {error}")),
        }
    }
}
