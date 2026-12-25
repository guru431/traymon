#![windows_subsystem = "windows"]
mod app;
mod atomic_file;
mod config;
mod engine;
mod gpu;
mod hardware;
mod log;
mod menu;
mod model;
mod panel;
mod perf;
mod provider;
#[cfg(test)]
mod tests;
mod theme;
mod tray;
mod ups;

use std::{
    io::Write,
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::OnceLock,
};
use windows_sys::Win32::{
    System::{Console::*, SystemInformation::*, Time::*},
    UI::Shell::*,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn executable_folder(exe: std::io::Result<PathBuf>) -> Option<PathBuf> {
    let mut path = exe.ok()?;
    (path.is_absolute() && path.pop()).then_some(path)
}
fn folder() -> &'static Path {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| {
        // The provider, settings and log all use this directory with the app's
        // token. The working directory is never a safe substitute.
        if let Some(path) = executable_folder(std::env::current_exe()) {
            return path;
        }
        let error = engine::Redactor::FOLDER_ERROR;
        if std::env::args_os().skip(1).any(|arg| {
            matches!(
                arg.to_string_lossy().to_ascii_lowercase().as_str(),
                "--once" | "--measure" | "--setup"
            )
        }) {
            output(error);
        } else {
            menu::info(null_mut(), error);
        }
        std::process::exit(1)
    })
}
fn program_files() -> Option<PathBuf> {
    let mut buf = [0; 260];
    if unsafe {
        SHGetFolderPathW(
            null_mut(),
            CSIDL_PROGRAM_FILES as i32,
            null_mut(),
            0,
            buf.as_mut_ptr(),
        )
    } != 0
    {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(
        &buf[..buf.iter().position(|v| *v == 0)?],
    )))
}
fn system_path(name: &str) -> Option<PathBuf> {
    let mut buf = [0; 260];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), 260) } as usize;
    if n == 0 || n >= 260 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])).join(name))
}
fn now() -> u64 {
    unsafe { GetTickCount64() }
}
fn elevated() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}
fn stamp() -> String {
    let mut time = Default::default();
    let mut zone = TIME_ZONE_INFORMATION::default();
    unsafe {
        GetLocalTime(&mut time);
    }
    let active = unsafe { GetTimeZoneInformation(&mut zone) };
    let offset = -(zone.Bias
        + match active {
            2 => zone.DaylightBias,
            1 => zone.StandardBias,
            _ => 0,
        });
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}{}{:02}:{:02}",
        time.wYear,
        time.wMonth,
        time.wDay,
        time.wHour,
        time.wMinute,
        time.wSecond,
        if offset < 0 { '-' } else { '+' },
        offset.abs() / 60,
        offset.abs() % 60
    )
}
fn output(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
}
fn main() {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
    };
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } == 0 {
        std::process::exit(1);
    }
    let mut raw_args = std::env::args_os().skip(1).peekable();
    if raw_args.next_if_eq("--setup").is_some() {
        std::process::exit(provider::setup(raw_args));
    }
    let args: Vec<_> = raw_args
        .map(|a| a.to_string_lossy().to_ascii_lowercase())
        .collect();
    let has = |k: &str| args.iter().any(|a| a == k);
    let ticks = args
        .windows(2)
        .find(|p| p[0] == "--ticks")
        .and_then(|p| p[1].parse::<i32>().ok())
        .map(|v| v.clamp(1, 100) as u64);
    if has("--once") || has("--measure") || has("--help") {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    if has("--help") {
        output("TrayMonR.exe [--once [--icons] [--ticks N] [--report]] [--measure [--ticks N]]\n");
        return;
    }
    if has("--once") {
        std::process::exit(engine::once(
            has("--icons"),
            ticks.unwrap_or(1),
            has("--report"),
        ));
    }
    std::process::exit(app::run(has("--measure"), ticks));
}
