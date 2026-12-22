//! What the test programs share: the functions of Windows and a way to report the result.

#![allow(dead_code)]

use core::ffi::c_void;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    pub fn CloseHandle(object: u32) -> i32;
    pub fn CreateDirectoryA(path: *const i8, security: u32) -> i32;
    pub fn CreateEventA(security: u32, stays_set: i32, is_set: i32, name: u32) -> u32;
    pub fn CreateFileMappingA(file: u32, security: u32, protection: u32, high: u32, low: u32, name: u32) -> u32;
    pub fn CreateFileA(
        path: *const i8,
        access: u32,
        share: u32,
        security: u32,
        disposition: u32,
        flags: u32,
        template: u32,
    ) -> u32;
    pub fn CreateThread(
        security: u32,
        stack: u32,
        function: extern "stdcall" fn(u32) -> u32,
        argument: u32,
        flags: u32,
        id: *mut u32,
    ) -> u32;
    pub fn DeleteCriticalSection(section: *mut [u32; 6]);
    pub fn DeleteFileA(path: *const i8) -> i32;
    pub fn DisableThreadLibraryCalls(module: u32) -> i32;
    pub fn EnterCriticalSection(section: *mut [u32; 6]);
    pub fn ExitProcess(code: u32) -> !;
    pub fn ExitThread(code: u32) -> !;
    pub fn FindClose(search: u32) -> i32;
    pub fn FindFirstFileA(path: *const i8, data: *mut u8) -> u32;
    pub fn FindNextFileA(search: u32, data: *mut u8) -> i32;
    pub fn FreeLibrary(module: u32) -> i32;
    pub fn GetCommandLineA() -> *const i8;
    pub fn GetCurrentDirectoryA(size: u32, buffer: *mut u8) -> u32;
    pub fn GetCurrentThreadId() -> u32;
    pub fn GetExitCodeThread(thread: u32, code: *mut u32) -> i32;
    pub fn GetFileAttributesA(path: *const i8) -> u32;
    pub fn SetFileAttributesA(path: *const i8, attributes: u32) -> i32;
    pub fn GetFileSize(file: u32, high: *mut u32) -> u32;
    pub fn GetLastError() -> u32;
    pub fn GetModuleFileNameA(module: u32, buffer: *mut u8, size: u32) -> u32;
    pub fn GetModuleHandleA(name: *const i8) -> u32;
    pub fn GetProcAddress(module: u32, name: *const i8) -> u32;
    pub fn GetProcessHeap() -> u32;
    pub fn GetStdHandle(id: i32) -> u32;
    pub fn HeapAlloc(heap: u32, flags: u32, size: u32) -> u32;
    pub fn HeapCreate(flags: u32, initial: u32, maximum: u32) -> u32;
    pub fn HeapDestroy(heap: u32) -> i32;
    pub fn HeapFree(heap: u32, flags: u32, block: u32) -> i32;
    pub fn HeapReAlloc(heap: u32, flags: u32, block: u32, size: u32) -> u32;
    pub fn HeapSize(heap: u32, flags: u32, block: u32) -> u32;
    pub fn InitializeCriticalSection(section: *mut [u32; 6]);
    pub fn LeaveCriticalSection(section: *mut [u32; 6]);
    pub fn LoadLibraryA(name: *const i8) -> u32;
    pub fn MapViewOfFile(mapping: u32, access: u32, high: u32, low: u32, size: u32) -> u32;
    pub fn RaiseException(code: u32, flags: u32, count: u32, parameters: *const u32);
    pub fn ReadFile(file: u32, data: *mut u8, size: u32, count: *mut u32, overlapped: u32) -> i32;
    pub fn ResetEvent(event: u32) -> i32;
    pub fn RtlUnwind(frame: u32, address: u32, record: *mut u32, result: u32) -> u32;
    pub fn SetCurrentDirectoryA(path: *const i8) -> i32;
    pub fn SetEvent(event: u32) -> i32;
    pub fn SetFilePointer(file: u32, distance: i32, high: *mut i32, method: u32) -> u32;
    pub fn SetLastError(code: u32);
    pub fn SetUnhandledExceptionFilter(filter: Option<extern "stdcall" fn(*const [*mut u32; 2]) -> i32>) -> u32;
    pub fn Sleep(milliseconds: u32);
    pub fn TlsAlloc() -> u32;
    pub fn TlsFree(index: u32) -> i32;
    pub fn TlsGetValue(index: u32) -> u32;
    pub fn TlsSetValue(index: u32, value: u32) -> i32;
    pub fn UnmapViewOfFile(base: u32) -> i32;
    pub fn VirtualAlloc(address: u32, size: u32, kind: u32, protection: u32) -> u32;
    pub fn VirtualFree(address: u32, size: u32, kind: u32) -> i32;
    pub fn VirtualQuery(address: u32, to: *mut [u32; 7], size: u32) -> u32;
    pub fn WaitForSingleObject(object: u32, milliseconds: u32) -> u32;
    pub fn WriteFile(file: u32, data: *const u8, size: u32, count: *mut u32, overlapped: u32) -> i32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    pub fn CreateWindowExA(
        extended_style: u32,
        class: *const i8,
        title: *const i8,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: u32,
        menu: u32,
        module: u32,
        parameter: u32,
    ) -> u32;
    pub fn DefWindowProcA(window: u32, number: u32, first: u32, second: u32) -> u32;
    pub fn DestroyWindow(window: u32) -> i32;
    pub fn DispatchMessageA(message: *const [u32; 7]) -> u32;
    pub fn GetClientRect(window: u32, rect: *mut [i32; 4]) -> i32;
    pub fn ClientToScreen(window: u32, point: *mut [i32; 2]) -> i32;
    pub fn GetMessageA(message: *mut [u32; 7], window: u32, first: u32, last: u32) -> i32;
    pub fn GetWindowLongA(window: u32, index: i32) -> u32;
    pub fn PeekMessageA(message: *mut [u32; 7], window: u32, first: u32, last: u32, flags: u32) -> i32;
    pub fn PostMessageA(window: u32, number: u32, first: u32, second: u32) -> i32;
    pub fn PostQuitMessage(code: i32);
    pub fn RegisterClassA(class: *const [u32; 10]) -> u16;
    pub fn SendMessageA(window: u32, number: u32, first: u32, second: u32) -> u32;
    pub fn SetWindowLongA(window: u32, index: i32, value: u32) -> u32;
    pub fn ShowWindow(window: u32, command: u32) -> i32;
    pub fn TranslateMessage(message: *const [u32; 7]) -> i32;
    pub fn UpdateWindow(window: u32) -> i32;
}

pub const INVALID: u32 = u32::MAX;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    finish(99)
}

pub fn print(text: &[u8]) {
    let mut count = 0;
    // SAFETY: the pointers are valid for the size given and only used during the call.
    unsafe { WriteFile(GetStdHandle(-11), text.as_ptr(), text.len() as u32, &mut count, 0) };
}

pub fn finish(code: u32) -> ! {
    // SAFETY: the function has no requirements.
    unsafe { ExitProcess(code) }
}

/// Ends the program with code 1 and the name of the first check that fails.
pub fn check(name: &str, passed: bool) {
    if !passed {
        print(name.as_bytes());
        finish(1);
    }
}

/// Checks that a function failed with the given `GetLastError`.
pub fn check_error(name: &str, failed: bool, code: u32) {
    // SAFETY: the function has no requirements.
    let found = unsafe { GetLastError() };
    check(name, failed && found == code);
}

/// The text up to its first zero.
pub fn text(buffer: &[u8]) -> &[u8] {
    let end = buffer.iter().position(|&byte| byte == 0);
    end.and_then(|end| buffer.get(..end)).unwrap_or(b"no end")
}

// The compiler calls these by itself, and there is no C library to bring them. The accesses are volatile, or the
// loops would become calls to the very functions.

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn memset(to: *mut c_void, value: i32, size: usize) -> *mut c_void {
    for index in 0..size {
        // SAFETY: the caller gives `size` bytes.
        unsafe { to.cast::<u8>().add(index).write_volatile(value as u8) };
    }
    to
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn memcpy(to: *mut c_void, from: *const c_void, size: usize) -> *mut c_void {
    for index in 0..size {
        // SAFETY: the caller gives `size` bytes in both places.
        unsafe { to.cast::<u8>().add(index).write_volatile(from.cast::<u8>().add(index).read()) };
    }
    to
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, size: usize) -> i32 {
    for index in 0..size {
        // SAFETY: the caller gives `size` bytes in both places.
        let (a, b) = unsafe { (a.cast::<u8>().add(index).read_volatile(), b.cast::<u8>().add(index).read_volatile()) };
        if a != b {
            return i32::from(a) - i32::from(b);
        }
    }
    0
}
