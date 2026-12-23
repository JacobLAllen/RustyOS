#![no_main]
#![no_std]

use core::ffi::c_void;
use core::ptr::{null, null_mut};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

type Handle = *mut c_void;
type Bool = i32;

const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ_WRITE: u32 = 0x0000_0003;
const OPEN_EXISTING: u32 = 3;
const CREATE_ALWAYS: u32 = 2;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x02;
const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;

#[repr(C)]
struct FileTime {
    low: u32,
    high: u32,
}

#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    security_descriptor: *mut c_void,
    inherit_handle: Bool,
}

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_chars: u32,
    y_chars: u32,
    fill_attribute: u32,
    flags: u32,
    show_window: u16,
    reserved2: u16,
    reserved_ptr: *mut u8,
    std_input: Handle,
    std_output: Handle,
    std_error: Handle,
}

#[repr(C)]
struct ProcessInformation {
    process: Handle,
    thread: Handle,
    process_id: u32,
    thread_id: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetStdHandle(std_handle: u32) -> Handle;
    fn WriteFile(
        file: Handle,
        buffer: *const u8,
        bytes_to_write: u32,
        bytes_written: *mut u32,
        overlapped: *mut c_void,
    ) -> Bool;
    fn ExitProcess(code: u32) -> !;
    fn GetLastError() -> u32;
    fn GetTempPathW(length: u32, buffer: *mut u16) -> u32;
    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *mut SecurityAttributes,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: Handle,
    ) -> Handle;
    fn SetFileTime(
        file: Handle,
        creation_time: *const FileTime,
        last_access_time: *const FileTime,
        last_write_time: *const FileTime,
    ) -> Bool;
    fn CloseHandle(object: Handle) -> Bool;
    fn SetFileAttributesW(file_name: *const u16, attributes: u32) -> Bool;
    fn DeleteFileW(file_name: *const u16) -> Bool;
    fn GetModuleFileNameW(module: Handle, file_name: *mut u16, size: u32) -> u32;
    fn CreateProcessW(
        application_name: *const u16,
        command_line: *mut u16,
        process_attributes: *mut c_void,
        thread_attributes: *mut c_void,
        inherit_handles: Bool,
        creation_flags: u32,
        environment: *mut c_void,
        current_directory: *const u16,
        startup_info: *mut StartupInfoW,
        process_information: *mut ProcessInformation,
    ) -> Bool;
    fn TerminateProcess(process: Handle, exit_code: u32) -> Bool;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(process: Handle, exit_code: *mut u32) -> Bool;
    fn GetCommandLineW() -> *const u16;
    fn Sleep(milliseconds: u32);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset(dest: *mut c_void, value: i32, count: usize) -> *mut c_void {
    let bytes = dest.cast::<u8>();
    let mut index = 0usize;
    while index < count {
        unsafe {
            core::ptr::write_volatile(bytes.add(index), value as u8);
        }
        index += 1;
    }
    dest
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcpy(
    dest: *mut c_void,
    src: *const c_void,
    count: usize,
) -> *mut c_void {
    let out = dest.cast::<u8>();
    let input = src.cast::<u8>();
    let mut index = 0usize;
    while index < count {
        unsafe {
            core::ptr::write_volatile(out.add(index), core::ptr::read_volatile(input.add(index)));
        }
        index += 1;
    }
    dest
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(
    a: *const c_void,
    b: *const c_void,
    count: usize,
) -> i32 {
    let left = a.cast::<u8>();
    let right = b.cast::<u8>();
    let mut index = 0usize;
    while index < count {
        let l = unsafe { core::ptr::read_volatile(left.add(index)) };
        let r = unsafe { core::ptr::read_volatile(right.add(index)) };
        if l != r {
            return i32::from(l) - i32::from(r);
        }
        index += 1;
    }
    0
}

// Rust's core references this MSVC exception handler symbol even with
// panic=abort; Wine never invokes it for this no_std probe.
#[unsafe(no_mangle)]
pub extern "system" fn __CxxFrameHandler3() -> i32 {
    0
}

fn write_bytes(bytes: &[u8]) {
    let mut written = 0u32;
    unsafe {
        WriteFile(
            GetStdHandle(STD_OUTPUT_HANDLE),
            bytes.as_ptr(),
            bytes.len() as u32,
            &mut written,
            null_mut(),
        );
    }
}

fn write_str(text: &str) {
    write_bytes(text.as_bytes());
}

fn write_u32(mut value: u32) {
    let mut digits = [0u8; 10];
    let mut index = digits.len();
    loop {
        index -= 1;
        digits[index] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    write_bytes(&digits[index..]);
}

fn is_child() -> bool {
    let command = unsafe { GetCommandLineW() };
    if command.is_null() {
        return false;
    }
    let needle = *b"--sleep";
    let mut matched = 0usize;
    let mut index = 0usize;
    while index < 4096 {
        let ch = unsafe { *command.add(index) };
        if ch == 0 {
            return false;
        }
        if ch == u16::from(needle[matched]) {
            matched += 1;
            if matched == needle.len() {
                return true;
            }
        } else {
            matched = usize::from(ch == u16::from(needle[0]));
        }
        index += 1;
    }
    false
}

fn test_file() {
    let mut temp = [0u16; 260];
    let temp_len = unsafe { GetTempPathW(temp.len() as u32, temp.as_mut_ptr()) };
    if temp_len == 0 || temp_len as usize >= temp.len() {
        write_str("filetime=create-fail\n");
        write_str("attr=create-fail\n");
        return;
    }
    let mut path = [0u16; 512];
    let mut len = temp_len as usize;
    while len > 0 && temp[len - 1] == 0 {
        len -= 1;
    }
    for index in 0..len {
        path[index] = temp[index];
    }
    for byte in b"wine-api-probe.tmp" {
        path[len] = u16::from(*byte);
        len += 1;
    }
    path[len] = 0;

    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            null_mut(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        let error = unsafe { GetLastError() };
        write_str("filetime=create-fail:err=");
        write_u32(error);
        write_str("\nattr=create-fail\n");
        return;
    }
    let data = b"probe";
    let mut written = 0u32;
    unsafe {
        WriteFile(
            handle,
            data.as_ptr(),
            data.len() as u32,
            &mut written,
            null_mut(),
        );
    }
    let timestamp = FileTime {
        low: 0x1234_5678,
        high: 0x01DA_0000,
    };
    let time_ok = unsafe { SetFileTime(handle, null(), null(), &timestamp) };
    let time_error = unsafe { GetLastError() };
    unsafe {
        CloseHandle(handle);
    }
    if time_ok != 0 {
        write_str("filetime=ok\n");
    } else {
        write_str("filetime=fail:err=");
        write_u32(time_error);
        write_str("\n");
    }

    let attr_ok = unsafe { SetFileAttributesW(path.as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
    let attr_error = unsafe { GetLastError() };
    if attr_ok != 0 {
        write_str("attr=ok\n");
    } else {
        write_str("attr=fail:err=");
        write_u32(attr_error);
        write_str("\n");
    }
    unsafe {
        DeleteFileW(path.as_ptr());
    }
}

fn test_signal() {
    let mut module = [0u16; 512];
    let module_len = unsafe { GetModuleFileNameW(null_mut(), module.as_mut_ptr(), module.len() as u32) };
    if module_len == 0 || module_len as usize >= module.len() {
        write_str("signal=path-fail\n");
        return;
    }
    let mut command = [0u16; 1024];
    let mut pos = 0usize;
    command[pos] = u16::from(b'"');
    pos += 1;
    for index in 0..module_len as usize {
        command[pos] = module[index];
        pos += 1;
    }
    for byte in b"\" --sleep" {
        command[pos] = u16::from(*byte);
        pos += 1;
    }
    command[pos] = 0;

    let mut attributes = SecurityAttributes {
        n_length: core::mem::size_of::<SecurityAttributes>() as u32,
        security_descriptor: null_mut(),
        inherit_handle: 1,
    };
    let nul_name: [u16; 4] = [u16::from(b'N'), u16::from(b'U'), u16::from(b'L'), 0];
    let nul = unsafe {
        CreateFileW(
            nul_name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ_WRITE,
            &mut attributes,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    let nul_valid = nul != INVALID_HANDLE_VALUE && !nul.is_null();
    let mut startup: StartupInfoW = unsafe { core::mem::zeroed() };
    startup.cb = core::mem::size_of::<StartupInfoW>() as u32;
    if nul_valid {
        startup.flags = STARTF_USESTDHANDLES;
        startup.std_input = nul;
        startup.std_output = nul;
        startup.std_error = nul;
    }
    let mut process: ProcessInformation = unsafe { core::mem::zeroed() };
    let spawned = unsafe {
        CreateProcessW(
            module.as_ptr(),
            command.as_mut_ptr(),
            null_mut(),
            null_mut(),
            Bool::from(nul_valid),
            0,
            null_mut(),
            null_mut(),
            &mut startup,
            &mut process,
        )
    };
    let spawn_error = unsafe { GetLastError() };
    if nul_valid {
        unsafe {
            CloseHandle(nul);
        }
    }
    if spawned == 0 {
        write_str("signal=spawn-fail err=");
        write_u32(spawn_error);
        write_str("\n");
        return;
    }
    // The child sleeps 1.2 s, so this wait must time out while it is alive.
    let pre_wait = unsafe { WaitForSingleObject(process.process, 100) };
    let terminate_ok = unsafe { TerminateProcess(process.process, 7) };
    let terminate_error = unsafe { GetLastError() };
    // If termination was denied, the child exits after its 1.2 s sleep.
    let wait_state = unsafe { WaitForSingleObject(process.process, 2500) };
    let mut exit_code = u32::MAX;
    let exit_ok = unsafe { GetExitCodeProcess(process.process, &mut exit_code) };
    unsafe {
        CloseHandle(process.thread);
        CloseHandle(process.process);
    }
    let exit_code = if exit_ok != 0 { exit_code } else { u32::MAX };
    if terminate_ok != 0
        && pre_wait == WAIT_TIMEOUT
        && wait_state == WAIT_OBJECT_0
        && exit_ok != 0
        && exit_code == 7
    {
        write_str("signal=terminate-ok:pre=258:wait=0:exit=7\n");
    } else if terminate_ok == 0 {
        write_str("signal=terminate-fail:err=");
        write_u32(terminate_error);
        write_str(":pre=");
        write_u32(pre_wait);
        write_str(":wait=");
        write_u32(wait_state);
        write_str(":exit=");
        write_u32(exit_code);
        write_str("\n");
    } else {
        write_str("signal=terminate-check:pre=");
        write_u32(pre_wait);
        write_str(":wait=");
        write_u32(wait_state);
        write_str(":exit=");
        write_u32(exit_code);
        write_str("\n");
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn mainCRTStartup() -> ! {
    if is_child() {
        unsafe {
            Sleep(1200);
            ExitProcess(0)
        }
    }
    test_file();
    test_signal();
    write_str("wine-api-probe=done\n");
    unsafe { ExitProcess(0) }
}
