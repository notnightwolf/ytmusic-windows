//! Only one instance per data directory.
//!
//! Windows: a named mutex detects a running instance. A second instance then sets a
//! named event ("show yourself") and exits; the first one brings its window to the
//! front, also from the tray. The name depends on the data directory, so a test
//! instance with its own `YTMW_DATA_DIR` can still run in parallel.
//! Other systems: no lock.

use std::path::Path;

pub enum Instance {
    /// This instance is the first one and keeps running.
    Primary(Guard),
    /// One is already running and has been notified. This instance should exit.
    Secondary,
}

/// Name base derived from the data directory (case-insensitive, like Windows paths).
fn name_base(dir: &Path) -> String {
    let path = dir.to_string_lossy().to_lowercase();
    let path = path.trim_end_matches(['\\', '/']);
    let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    format!("Local\\ytmusic-windows-{hash:016x}")
}

#[cfg(not(target_os = "windows"))]
pub struct Guard;

#[cfg(not(target_os = "windows"))]
impl Guard {
    pub fn on_activate(&self, _f: impl Fn() + Send + 'static) {}
}

#[cfg(not(target_os = "windows"))]
pub fn acquire(_dir: &Path) -> Instance {
    let _ = name_base;
    Instance::Primary(Guard)
}

#[cfg(target_os = "windows")]
pub use win::{acquire, Guard};

#[cfg(target_os = "windows")]
mod win {
    use super::{name_base, Instance};
    use std::{ffi::c_void, path::Path};

    type Handle = *mut c_void;
    const ERROR_ALREADY_EXISTS: u32 = 183;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const WAIT_OBJECT_0: u32 = 0;
    const ASFW_ANY: u32 = 0xFFFF_FFFF;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attrs: *mut c_void, initial_owner: i32, name: *const u16) -> Handle;
        fn CreateEventW(attrs: *mut c_void, manual_reset: i32, initial_state: i32, name: *const u16) -> Handle;
        fn SetEvent(event: Handle) -> i32;
        fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
        fn GetLastError() -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(pid: u32) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Keeps the mutex and event until the process ends (Windows closes the handles then).
    pub struct Guard {
        event: usize,
    }

    impl Guard {
        /// `f` is called on its own thread whenever another instance starts.
        pub fn on_activate(&self, f: impl Fn() + Send + 'static) {
            let event = self.event;
            std::thread::Builder::new()
                .name("single-instance".into())
                // SAFETY: the event handle stays open until the process ends.
                .spawn(move || {
                    while unsafe { WaitForSingleObject(event as Handle, INFINITE) } == WAIT_OBJECT_0 {
                        f();
                    }
                })
                .ok();
        }
    }

    pub fn acquire(dir: &Path) -> Instance {
        let base = name_base(dir);
        let (mutex_name, event_name) = (wide(&format!("{base}-lock")), wide(&format!("{base}-show")));
        // SAFETY: plain Win32 calls; handles are checked.
        unsafe {
            // Event first, and "create or open" on both sides: if the second instance starts
            // before the first one waits, the (auto-reset) signal simply stays set.
            let event = CreateEventW(std::ptr::null_mut(), 0, 0, event_name.as_ptr());
            let mutex = CreateMutexW(std::ptr::null_mut(), 0, mutex_name.as_ptr());
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            if mutex.is_null() || event.is_null() {
                // Lock not possible: better start normally than not at all.
                eprintln!("[instance] Lock unavailable");
                return Instance::Primary(Guard { event: event as usize });
            }
            if exists {
                // Allow the running instance to bring its window to the foreground
                // (the process the user just started currently holds that right).
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(event);
                CloseHandle(event);
                CloseHandle(mutex);
                return Instance::Secondary;
            }
            Instance::Primary(Guard { event: event as usize })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_depends_on_dir_not_case() {
        let a = name_base(Path::new(r"C:\Users\x\AppData\Local\ytmw\data\webview"));
        let b = name_base(Path::new(r"c:\users\X\AppData\Local\YTMW\data\webview\"));
        let c = name_base(Path::new(r"C:\test\webview"));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("Local\\ytmusic-windows-"));
    }
}
