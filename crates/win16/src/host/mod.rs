//! The Linux side: the windows (X11 or Wayland), sound, files and crash reports.

pub mod audio;
pub mod crash;
pub mod files;
mod keys;
pub mod png;
pub mod pulse;
pub mod ring;
pub mod wayland;
mod window;
pub mod x11;

use std::sync::OnceLock;

static NAME: OnceLock<&str> = OnceLock::new();

/// The name of the program that uses this crate.
pub fn set_name(name: &'static str) {
    let _ = NAME.set(name);
}

pub fn name() -> &'static str {
    NAME.get().unwrap_or(&"win16")
}

/// How far the clock of the place where the computer is goes ahead of UTC.
pub fn seconds_from_utc(at: i64) -> i64 {
    const GMTOFF: usize = 9;
    unsafe extern "C" {
        fn localtime_r(t: *const i64, tm: *mut [i32; 16]) -> *mut std::ffi::c_void;
    }
    let mut tm = [0; 16];
    // SAFETY: a `struct tm` of musl has eleven words, and `time_t` is of 64 bits.
    unsafe { localtime_r(&at, &mut tm) };
    tm[GMTOFF] as i64
}

static AT_END: OnceLock<fn(u32)> = OnceLock::new();

pub fn set_end(at_end: Option<fn(u32)>) {
    if let Some(at_end) = at_end {
        let _ = AT_END.set(at_end);
    }
}

/// Tells who uses this crate that the program ended.
pub fn tell_end(code: u32) {
    if let Some(at_end) = AT_END.get() {
        // the process may become another program, which would get the alarm of the report
        crash::finished();
        crash::unblock_signals();
        at_end(code);
    }
}

/// Ends the whole process, as when the program's last task exits.
pub fn exit(code: u32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    if crate::gui::user::shot_mode() {
        crate::program::exec::wait();
    }
    tell_end(code);
    std::process::exit(code as i32)
}
