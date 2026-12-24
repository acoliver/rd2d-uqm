//! macOS-only OS services: the window list, kqueue registration and directory
//! change watches.

use std::ffi::c_void;
use std::io;
use std::os::fd::{AsRawFd as _, BorrowedFd};

pub mod critical_timer;
mod directory_watch;
pub mod sandbox;
#[cfg(all(feature = "debug-process", target_os = "macos"))]
pub(crate) mod window_number;

pub use directory_watch::DirectoryWatch;

/// Darwin uptime in the same time domain as CoreMedia's host clock.
pub fn uptime_raw_ns() -> Option<u64> {
    let mut stamp = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes one timespec to this live, aligned pointer.
    if unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut stamp) } != 0 {
        return None;
    }
    let seconds = u64::try_from(stamp.tv_sec).ok()?;
    let nanos = u64::try_from(stamp.tv_nsec).ok()?;
    seconds.checked_mul(1_000_000_000)?.checked_add(nanos)
}

type CfArrayRef = *const c_void;
type CfDictionaryRef = *const c_void;
type CfTypeRef = *const c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: CfArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CfArrayRef, index: isize) -> *const c_void;
    fn CFDictionaryGetValue(dictionary: CfDictionaryRef, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: CfTypeRef, number_type: i32, value: *mut c_void) -> u8;
    fn CFBooleanGetValue(boolean: CfTypeRef) -> u8;
    fn CFRelease(value: CfTypeRef);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGWindowOwnerPID: *const c_void;
    static kCGWindowNumber: *const c_void;
    static kCGWindowBounds: *const c_void;
    static kCGWindowIsOnscreen: *const c_void;
    static kCGWindowLayer: *const c_void;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CfArrayRef;
    fn CGRectMakeWithDictionaryRepresentation(
        dictionary: CfDictionaryRef,
        bounds: *mut CGRect,
    ) -> u8;
}

const CF_NUMBER_I64: i32 = 4;

/// One window as the window server reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub owner_pid: i64,
    pub layer: i64,
    pub id: i64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub on_screen: bool,
}

impl Window {
    /// A layer-0 window of `pid` with a positive ID and a bounds rectangle of
    /// at least one point in each direction.
    fn is_content_window_of(&self, pid: u32) -> bool {
        self.owner_pid == i64::from(pid)
            && self.layer == 0
            && self.id > 0
            && self.width >= 1.0
            && self.height >= 1.0
    }
}

/// The layer-0 windows owned by `pid` that have a positive ID and a bounds
/// rectangle of at least one point in each direction.
///
/// # Errors
///
/// Returns an error when the window server returns no list.
pub fn observe(pid: u32) -> io::Result<Vec<Window>> {
    Ok(list_windows()?
        .into_iter()
        .filter(|window| window.is_content_window_of(pid))
        .collect())
}

fn list_windows() -> io::Result<Vec<Window>> {
    // SAFETY: CoreGraphics returns an owned immutable CFArray, or null.
    let windows = unsafe { CGWindowListCopyWindowInfo(0, 0) };
    if windows.is_null() {
        return Err(io::Error::other("CGWindowListCopyWindowInfo returned null"));
    }
    let mut listed = Vec::new();
    // SAFETY: windows is a live CFArray.
    let count = unsafe { CFArrayGetCount(windows) };
    for index in 0..count {
        // SAFETY: index is in range; the dictionary is borrowed from windows and
        // stays valid until the matching CFRelease below.
        let dictionary = unsafe { CFArrayGetValueAtIndex(windows, index) };
        if let Some(window) = read_window(dictionary) {
            listed.push(window);
        }
    }
    // SAFETY: windows is owned by this call and released exactly once.
    unsafe { CFRelease(windows) };
    Ok(listed)
}

/// A window whose owner, layer and number are present; a missing or malformed
/// bounds entry reads as an empty rectangle, which no filter accepts.
fn read_window(dictionary: CfDictionaryRef) -> Option<Window> {
    // SAFETY: dictionary is a live CGWindow dictionary and the keys are the
    // CFString constants CoreGraphics exports.
    let (owner_pid, layer, id) = unsafe {
        (
            dictionary_i64(dictionary, kCGWindowOwnerPID)?,
            dictionary_i64(dictionary, kCGWindowLayer)?,
            dictionary_i64(dictionary, kCGWindowNumber)?,
        )
    };
    let mut bounds = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: 0.0,
            height: 0.0,
        },
    };
    // SAFETY: the dictionary is live, the keys are exported by CoreGraphics and
    // bounds is writable CGRect storage.
    let on_screen = unsafe {
        let bounds_value = CFDictionaryGetValue(dictionary, kCGWindowBounds);
        if bounds_value.is_null()
            || CGRectMakeWithDictionaryRepresentation(bounds_value, &raw mut bounds) == 0
        {
            bounds.size = CGSize {
                width: 0.0,
                height: 0.0,
            };
        }
        let on_screen = CFDictionaryGetValue(dictionary, kCGWindowIsOnscreen);
        !on_screen.is_null() && CFBooleanGetValue(on_screen) != 0
    };
    Some(Window {
        owner_pid,
        layer,
        id,
        x: bounds.origin.x,
        y: bounds.origin.y,
        width: bounds.size.width,
        height: bounds.size.height,
        on_screen,
    })
}

/// # Safety
///
/// `dictionary` must be a live CGWindow dictionary and `key` one of its
/// exported CFString keys.
unsafe fn dictionary_i64(dictionary: CfDictionaryRef, key: *const c_void) -> Option<i64> {
    // SAFETY: guaranteed by the caller.
    let value = unsafe { CFDictionaryGetValue(dictionary, key) };
    if value.is_null() {
        return None;
    }
    let mut number = 0_i64;
    // SAFETY: number is correctly aligned and sized for kCFNumberSInt64Type.
    (unsafe { CFNumberGetValue(value, CF_NUMBER_I64, (&raw mut number).cast()) } != 0)
        .then_some(number)
}

/// Why a client geometry did not select exactly one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindError {
    /// No visible content window of the process has that client geometry.
    NotFound,
    /// More than one does; the proof must not guess between them.
    Ambiguous(usize),
}

impl std::fmt::Display for BindError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => {
                formatter.write_str("no window of the process has the client geometry")
            }
            Self::Ambiguous(count) => write!(
                formatter,
                "{count} windows of the process have the client geometry"
            ),
        }
    }
}

impl std::error::Error for BindError {}

/// The one on-screen content window of `pid` whose bounds equal `client`
/// `(x, y, width, height)` to within one unit of window-server rounding.
///
/// # Errors
///
/// `NotFound` for no match and `Ambiguous` for several; neither is resolved
/// by picking one.
pub fn bind_window(
    windows: &[Window],
    pid: u32,
    client: (i32, i32, u32, u32),
) -> Result<Window, BindError> {
    let near = |actual: f64, expected: f64| (actual - expected).abs() <= 1.0;
    let mut matches = windows.iter().filter(|window| {
        window.is_content_window_of(pid)
            && window.on_screen
            && near(window.x, f64::from(client.0))
            && near(window.y, f64::from(client.1))
            && near(window.width, f64::from(client.2))
            && near(window.height, f64::from(client.3))
    });
    let first = matches.next().copied().ok_or(BindError::NotFound)?;
    // The window server lists a window once; a repeated number is the same
    // window, not a second candidate.
    let others = matches.filter(|window| window.id != first.id).count();
    if others == 0 {
        Ok(first)
    } else {
        Err(BindError::Ambiguous(others + 1))
    }
}

/// Bind the window server number of the window `pid` owns at `client`.
///
/// # Errors
///
/// Returns an error when the window list is unavailable or the geometry does
/// not select exactly one window.
pub fn window_number_at(pid: u32, client: (i32, i32, u32, u32)) -> io::Result<u32> {
    let windows = list_windows()?;
    let window = bind_window(&windows, pid, client)
        .map_err(|error| io::Error::new(io::ErrorKind::NotFound, error))?;
    u32::try_from(window.id).map_err(|_| io::Error::other("window number out of range"))
}

/// Apply `changes` to the kqueue `queue` without waiting for any event.
///
/// # Errors
///
/// Returns the OS error from `kevent`, for example `EBADF`.
pub(crate) fn register_events(queue: BorrowedFd<'_>, changes: &[libc::kevent]) -> io::Result<()> {
    let count = libc::c_int::try_from(changes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many kevent changes"))?;
    // SAFETY: changes is a valid slice of change records, no event list is
    // requested and no timeout is used.
    let registered = unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            changes.as_ptr(),
            count,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if registered != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd as _;

    fn window(owner_pid: i64, layer: i64, id: i64, width: f64, height: f64) -> Window {
        Window {
            owner_pid,
            layer,
            id,
            x: 0.0,
            y: 0.0,
            width,
            height,
            on_screen: true,
        }
    }

    #[test]
    fn only_a_sized_layer_zero_window_of_the_process_is_content() {
        assert!(window(7, 0, 3, 1.0, 1.0).is_content_window_of(7));
        assert!(!window(8, 0, 3, 100.0, 100.0).is_content_window_of(7));
        assert!(!window(7, 25, 3, 100.0, 100.0).is_content_window_of(7));
        assert!(!window(7, 0, 0, 100.0, 100.0).is_content_window_of(7));
        assert!(!window(7, 0, -4, 100.0, 100.0).is_content_window_of(7));
        assert!(!window(7, 0, 3, 0.5, 100.0).is_content_window_of(7));
        assert!(!window(7, 0, 3, 100.0, 0.0).is_content_window_of(7));
    }

    fn at(id: i64, x: f64, y: f64, width: f64, height: f64) -> Window {
        Window {
            x,
            y,
            ..window(7, 0, id, width, height)
        }
    }

    #[test]
    fn binding_selects_the_one_window_at_the_expected_client_geometry() {
        let windows = [
            at(10, 0.0, 0.0, 1280.0, 960.0),
            at(11, 80.0, 48.0, 640.0, 480.0),
            Window {
                owner_pid: 9,
                ..at(12, 80.0, 48.0, 640.0, 480.0)
            },
        ];
        let bound = bind_window(&windows, 7, (80, 48, 640, 480)).unwrap();
        assert_eq!(bound.id, 11);
    }

    #[test]
    fn binding_tolerates_one_unit_of_rounding_but_not_a_different_window() {
        let windows = [at(11, 80.4, 47.6, 640.0, 480.0)];
        assert_eq!(bind_window(&windows, 7, (80, 48, 640, 480)).unwrap().id, 11);
        assert_eq!(
            bind_window(&windows, 7, (80, 48, 641, 480)).unwrap().id,
            11,
            "one unit of size rounding is the tolerance"
        );
        assert_eq!(
            bind_window(&windows, 7, (80, 48, 643, 480)),
            Err(BindError::NotFound)
        );
    }

    #[test]
    fn binding_rejects_ambiguous_missing_and_hidden_windows() {
        let twin = [
            at(11, 80.0, 48.0, 640.0, 480.0),
            at(12, 80.0, 48.0, 640.0, 480.0),
        ];
        assert_eq!(
            bind_window(&twin, 7, (80, 48, 640, 480)),
            Err(BindError::Ambiguous(2))
        );
        let listed_twice = [twin[0], twin[0]];
        assert_eq!(
            bind_window(&listed_twice, 7, (80, 48, 640, 480))
                .unwrap()
                .id,
            11
        );
        assert_eq!(
            bind_window(&[], 7, (80, 48, 640, 480)),
            Err(BindError::NotFound)
        );
        let hidden = [Window {
            on_screen: false,
            ..twin[0]
        }];
        assert_eq!(
            bind_window(&hidden, 7, (80, 48, 640, 480)),
            Err(BindError::NotFound)
        );
        let other_process = [Window {
            owner_pid: 8,
            ..twin[0]
        }];
        assert_eq!(
            bind_window(&other_process, 7, (80, 48, 640, 480)),
            Err(BindError::NotFound)
        );
    }

    #[test]
    fn the_window_server_list_is_readable_and_a_process_without_windows_lists_none() {
        // A host without a window server answers with an error instead of a list.
        match list_windows() {
            Ok(_) => assert!(observe(u32::MAX).unwrap().is_empty()),
            Err(error) => assert!(error.to_string().contains("CGWindowListCopyWindowInfo")),
        }
    }

    #[test]
    fn registering_changes_on_something_that_is_not_a_queue_fails() {
        let (reader, _writer) = std::io::pipe().unwrap();
        let change = libc::kevent {
            ident: 0,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD,
            fflags: libc::NOTE_WRITE,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let error = register_events(reader.as_fd(), &[change]).unwrap_err();
        assert!(matches!(
            error.raw_os_error(),
            Some(libc::EBADF) | Some(libc::ENOTTY) | Some(libc::EINVAL)
        ));
    }

    #[test]
    fn a_directory_watch_registers_and_fires_on_a_write() {
        use crate::macos::critical_timer::{create_queue, timer_change, wait_for_event};
        let root = tempfile::tempdir().unwrap();
        let directory = std::fs::File::open(root.path()).unwrap();
        let queue = create_queue().unwrap();
        let watch = libc::kevent {
            ident: directory.as_raw_fd() as libc::uintptr_t,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_ENABLE | libc::EV_CLEAR,
            fflags: libc::NOTE_WRITE | libc::NOTE_EXTEND,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        register_events(queue.as_fd(), &[watch]).unwrap();
        std::fs::write(root.path().join("created"), b"x").unwrap();
        let event = wait_for_event(
            queue.as_fd(),
            &[timer_change(7, std::time::Duration::from_secs(5))],
        )
        .unwrap();
        assert_eq!(event, Some(libc::EVFILT_VNODE));
    }
}
