//! Linked only into the instrumented target binary, never the production build.
//! A default MistyVibe run re-execs itself under Landlock. LLVM must write to
//! these already-open test-owned descriptors, not reopen a restricted path.
#![no_std]
use core::ffi::{c_char, c_int, c_void};

unsafe extern "C" {
    fn getenv(name: *const c_char) -> *mut c_char;
    fn atoi(value: *const c_char) -> c_int;
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    fn fdopen(fd: c_int, mode: *const c_char) -> *mut c_void;
    fn setenv(name: *const c_char, value: *const c_char, overwrite: c_int) -> c_int;
    fn unsetenv(name: *const c_char) -> c_int;
    fn __llvm_profile_set_file_object(file: *mut c_void, merge: c_int) -> c_int;
}

#[used]
#[unsafe(link_section = ".init_array")]
static INIT: extern "C" fn() = connect;

extern "C" fn connect() {
    unsafe {
        let parent = getenv(c"MISTY_TEST_PROFILE_PARENT_FD".as_ptr());
        let child = getenv(c"MISTY_TEST_PROFILE_CHILD_FD".as_ptr());
        if parent.is_null() || child.is_null() {
            return;
        }
        let reexec = !getenv(c"MISTY_TEST_PROFILE_REEXEC".as_ptr()).is_null();
        let fd = atoi(if reexec { child } else { parent });
        // Linux F_SETFD=2, FD_CLOEXEC=1. The target's own commands must not
        // inherit the descriptor assigned to the restricted MistyVibe process.
        if fcntl(fd, 2, 1) < 0 {
            return;
        }
        let file = fdopen(fd, c"wb".as_ptr());
        if file.is_null() || __llvm_profile_set_file_object(file, 0) != 0 {
            return;
        }
        if reexec {
            unsetenv(c"MISTY_TEST_PROFILE_PARENT_FD".as_ptr());
            unsetenv(c"MISTY_TEST_PROFILE_CHILD_FD".as_ptr());
            unsetenv(c"MISTY_TEST_PROFILE_REEXEC".as_ptr());
        } else {
            setenv(c"MISTY_TEST_PROFILE_REEXEC".as_ptr(), c"1".as_ptr(), 1);
        }
    }
}
