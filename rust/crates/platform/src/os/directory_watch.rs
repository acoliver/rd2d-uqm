//! Linux wake for files atomically renamed into a directory.

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd as _, BorrowedFd, FromRawFd as _, OwnedFd};
use std::time::Duration;

#[derive(Debug)]
pub struct DirectoryWatch {
    queue: OwnedFd,
}

impl DirectoryWatch {
    /// Subscribe to renames into the directory underlying this descriptor.
    /// The watch follows the directory inode even if its path is replaced.
    ///
    /// # Errors
    /// Returns an OS error if the inotify queue or watch cannot be created.
    pub fn new(directory: BorrowedFd<'_>) -> io::Result<Self> {
        // SAFETY: inotify_init1 has no pointer arguments and returns a new fd.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fd is newly allocated and ownership has not been transferred.
        let queue = unsafe { OwnedFd::from_raw_fd(fd) };
        let path = CString::new(format!("/proc/self/fd/{}", directory.as_raw_fd()))
            .expect("decimal descriptors contain no NUL");
        // SAFETY: path is NUL-terminated; the queue and target are live here.
        let watch = unsafe {
            libc::inotify_add_watch(
                queue.as_raw_fd(),
                path.as_ptr(),
                libc::IN_MOVED_TO | libc::IN_ONLYDIR,
            )
        };
        if watch == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { queue })
    }

    /// Wait for a publication or a deadline. Any queued event requests a new
    /// read; it cannot authorize an acknowledgement by itself.
    ///
    /// # Errors
    /// Returns an OS error if the wait or event read fails.
    pub fn wait(&self, timeout: Duration) -> io::Result<bool> {
        let timeout = libc::timespec {
            tv_sec: timeout.as_secs().try_into().unwrap_or(libc::time_t::MAX),
            tv_nsec: timeout.subsec_nanos().into(),
        };
        let mut fd = libc::pollfd {
            fd: self.queue.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: fd points to a writable pollfd and timeout is initialized.
        let ready = unsafe { libc::ppoll(&mut fd, 1, &timeout, std::ptr::null()) };
        if ready == 0 {
            return Ok(false);
        }
        if ready == -1 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::Interrupted => Ok(false),
                _ => Err(error),
            };
        }
        if fd.revents & libc::POLLIN == 0 {
            return Err(io::Error::other("inotify queue is not readable"));
        }
        let mut events = [0_u8; 4096];
        // SAFETY: events is writable for its full length and the fd is live.
        let count = unsafe {
            libc::read(
                self.queue.as_raw_fd(),
                events.as_mut_ptr().cast(),
                events.len(),
            )
        };
        if count == -1 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock => Ok(false),
                _ => Err(error),
            };
        }
        Ok(count > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::fd::AsFd as _;

    fn publish(dir: &std::path::Path) {
        fs::write(dir.join("staged"), b"state").unwrap();
        fs::rename(dir.join("staged"), dir.join("published")).unwrap();
    }

    #[test]
    fn queued_atomic_rename_is_consumed_once() {
        let root = tempfile::tempdir().unwrap();
        let dir = fs::File::open(root.path()).unwrap();
        let watch = DirectoryWatch::new(dir.as_fd()).unwrap();
        fs::write(root.path().join("unpublished"), b"scratch").unwrap();
        assert!(!watch.wait(Duration::from_millis(5)).unwrap());
        publish(root.path());
        assert!(watch.wait(Duration::from_secs(1)).unwrap());
        assert!(!watch.wait(Duration::ZERO).unwrap());
    }

    #[test]
    fn path_replacement_does_not_redirect_the_watch() {
        let root = tempfile::tempdir().unwrap();
        let active = root.path().join("active");
        let retained = root.path().join("retained");
        fs::create_dir(&active).unwrap();
        let dir = fs::File::open(&active).unwrap();
        fs::rename(&active, &retained).unwrap();
        fs::create_dir(&active).unwrap();
        let watch = DirectoryWatch::new(dir.as_fd()).unwrap();
        publish(&active);
        assert!(!watch.wait(Duration::from_millis(5)).unwrap());
        publish(&retained);
        assert!(watch.wait(Duration::from_secs(1)).unwrap());
    }
}
