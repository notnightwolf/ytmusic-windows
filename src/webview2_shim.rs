//! Makes the Windows .exe (GNU toolchain) self-contained.
//!
//! With the GNU target, `webview2-com-sys` links dynamically against
//! `WebView2Loader.dll`, which would then have to sit next to the .exe. Instead,
//! this module provides the loader functions itself (including the `__imp_`
//! pointers the linker refers to them by), so the DLL no longer appears in the
//! import table.
//!
//! The real DLL is embedded in the .exe. On the first call it is extracted to the
//! app's data directory, loaded, and the call is forwarded.
//! (The MSVC target links statically anyway.)
#![allow(non_snake_case, non_upper_case_globals, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;

static LOADER_DLL: &[u8] = include_bytes!("../assets/windows/WebView2Loader.dll");

type HRESULT = i32;
type PCWSTR = *const u16;
type PWSTR = *mut u16;
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: PCWSTR) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

/// Short content hash (FNV-1a), so a new DLL version gets a new file.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

fn extract() -> Option<PathBuf> {
    let base = directories::ProjectDirs::from("dev", "ytmusic-windows", "ytmusic-windows")
        .map(|d| d.data_local_dir().to_path_buf())
        .unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&base).ok()?;
    let path = base.join(format!("WebView2Loader-{:016x}.dll", fnv1a(LOADER_DLL)));
    let up_to_date = std::fs::metadata(&path)
        .map(|m| m.len() == LOADER_DLL.len() as u64)
        .unwrap_or(false);
    if !up_to_date {
        // Write to a temporary file first, then rename (atomic).
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&tmp, LOADER_DLL).ok()?;
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            // A second instance may have just written the file.
            std::fs::metadata(&path).ok()?;
        }
    }
    Some(path)
}

fn module() -> Option<usize> {
    static MODULE: OnceLock<Option<usize>> = OnceLock::new();
    *MODULE.get_or_init(|| {
        use std::os::windows::ffi::OsStrExt;
        let path = extract()?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
        (!handle.is_null()).then_some(handle as usize)
    })
}

/// Looks up a function in the loaded DLL. `name` must be NUL-terminated.
fn proc(name: &[u8]) -> Option<*mut c_void> {
    let module = module()?;
    let f = unsafe { GetProcAddress(module as *mut c_void, name.as_ptr()) };
    (!f.is_null()).then_some(f)
}

macro_rules! forward {
    ($name:ident ( $($arg:ident : $ty:ty),* ) ; $imp:ident) => {
        #[no_mangle]
        pub unsafe extern "system" fn $name($($arg: $ty),*) -> HRESULT {
            match proc(concat!(stringify!($name), "\0").as_bytes()) {
                Some(f) => {
                    let f: unsafe extern "system" fn($($ty),*) -> HRESULT = std::mem::transmute(f);
                    f($($arg),*)
                }
                None => E_FAIL,
            }
        }

        #[no_mangle]
        #[used]
        pub static $imp: unsafe extern "system" fn($($ty),*) -> HRESULT = $name;
    };
}

forward!(CompareBrowserVersions(v1: PCWSTR, v2: PCWSTR, result: *mut i32);
    __imp_CompareBrowserVersions);
forward!(CreateCoreWebView2Environment(handler: *mut c_void);
    __imp_CreateCoreWebView2Environment);
forward!(CreateCoreWebView2EnvironmentWithOptions(
        browser_folder: PCWSTR, user_data_folder: PCWSTR, options: *mut c_void, handler: *mut c_void);
    __imp_CreateCoreWebView2EnvironmentWithOptions);
forward!(GetAvailableCoreWebView2BrowserVersionString(browser_folder: PCWSTR, version: *mut PWSTR);
    __imp_GetAvailableCoreWebView2BrowserVersionString);
forward!(GetAvailableCoreWebView2BrowserVersionStringWithOptions(
        browser_folder: PCWSTR, options: *mut c_void, version: *mut PWSTR);
    __imp_GetAvailableCoreWebView2BrowserVersionStringWithOptions);
