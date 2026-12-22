//! Small helpers around the Windows API.

use crate::lang::Lang;
use crate::recorder::LocalTime;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, SYSTEMTIME};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::SystemInformation::{
    GetLocalTime, GetSystemTimeAsFileTime, GetWindowsDirectoryW,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::System::Time::SystemTimeToFileTime;
use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Zero-terminated UTF-16.
pub fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain([0]).collect()
}

/// Text up to the first zero.
pub fn from_wide(units: &[u16]) -> String {
    let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

/// # Safety
/// `p` must be null or point to a zero-terminated UTF-16 string.
pub unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

pub fn filetime_u64(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

pub fn system_language() -> Lang {
    const UKRAINIAN: u16 = 0x22;
    let primary = unsafe { GetUserDefaultUILanguage() } & 0x3FF;
    if primary == UKRAINIAN {
        Lang::Uk
    } else {
        Lang::En
    }
}

pub fn local_time() -> LocalTime {
    unsafe {
        let mut utc = FILETIME::default();
        let mut local = SYSTEMTIME::default();
        let mut local_ft = FILETIME::default();
        GetSystemTimeAsFileTime(&mut utc);
        GetLocalTime(&mut local);
        SystemTimeToFileTime(&local, &mut local_ft);
        let diff = filetime_u64(local_ft) as i64 - filetime_u64(utc) as i64;
        LocalTime {
            year: local.wYear,
            month: local.wMonth,
            day: local.wDay,
            hour: local.wHour,
            minute: local.wMinute,
            second: local.wSecond,
            utc_offset_minutes: (diff as f64 / 600_000_000.0).round() as i32,
        }
    }
}

/// Whether plux-bench runs with administrator rights.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut info = TOKEN_ELEVATION::default();
        let mut len = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut info).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        CloseHandle(token);
        ok != 0 && info.TokenIsElevated != 0
    }
}

/// The user's Documents folder.
pub fn documents_dir() -> Option<PathBuf> {
    unsafe {
        let mut p = null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_Documents, 0, null_mut(), &mut p);
        let s = from_wide_ptr(p);
        CoTaskMemFree(p.cast());
        (hr >= 0 && !s.is_empty()).then(|| PathBuf::from(s))
    }
}

/// `Documents\plux-bench`: where the window puts its reports.
pub fn default_report_dir() -> PathBuf {
    documents_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("plux-bench")
}

/// The current folder; but a console opened as administrator starts in the
/// Windows folder, where reports do not belong.
pub fn console_report_dir() -> PathBuf {
    // By whole folder names: `C:\WindowsTools` is a normal folder.
    let lower = |d: &Path| PathBuf::from(d.to_string_lossy().to_lowercase());
    match std::env::current_dir() {
        Ok(d) if !lower(&d).starts_with(lower(&windows_dir())) => d,
        _ => default_report_dir(),
    }
}

/// Where the files go if `dir` fails.
pub fn spare_report_dir(dir: &Path) -> PathBuf {
    Some(default_report_dir())
        .filter(|d| d != dir)
        .unwrap_or_else(|| std::env::temp_dir().join("plux-bench"))
}

fn windows_dir() -> PathBuf {
    let mut buf = [0u16; 260];
    let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    from_wide(&buf[..(n as usize).min(buf.len())]).into()
}

/// Opens a file or folder with its default program.
pub fn open_path(path: &Path) -> bool {
    // Explorer understands neither `/` nor relative paths.
    let path = &std::path::absolute(path).unwrap_or(path.into());
    // An elevated browser would be a needless risk (and some refuse to start),
    // while Explorer hands the file over to the normal desktop session.
    if is_elevated() {
        let quoted = format!("\"{}\"", path.display());
        shell_execute("open", windows_dir().join("explorer.exe"), &quoted)
    } else {
        shell_execute("open", path, "")
    }
}

/// Starts plux-bench again with administrator rights (Windows asks the user).
/// Returns `false` if the user refused.
pub fn restart_elevated(args: &str) -> bool {
    std::env::current_exe().is_ok_and(|exe| shell_execute("runas", exe, args))
}

fn shell_execute(verb: &str, file: impl AsRef<std::ffi::OsStr>, args: &str) -> bool {
    let (verb, file, params) = (wide(verb), wide(file), wide(args));
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            if args.is_empty() {
                null()
            } else {
                params.as_ptr()
            },
            null(),
            SW_SHOWNORMAL,
        )
    };
    result as usize > 32
}
