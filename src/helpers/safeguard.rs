//! Child-process filesystem restrictions. Not a complete isolation sandbox.

use std::io;
use std::process::Command;

/// Result of preparing Landlock; actual enforcement is installed in pre_exec.
pub enum SafeguardStartup {
    Configured,
    LandlockProbeUnavailable(io::Error),
}

/// Existing fail-closed entry point for callers that require the safeguard.
pub fn safeguard(command: &mut Command) -> io::Result<()> {
    match prepare_safeguard(command)? {
        SafeguardStartup::Configured => Ok(()),
        SafeguardStartup::LandlockProbeUnavailable(cause) => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("Landlock is unavailable in this environment; no commands were run ({cause})"),
        )),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn prepare_safeguard(_: &mut Command) -> io::Result<SafeguardStartup> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Read-only execution requires Linux Landlock",
    ))
}

#[cfg(target_os = "linux")]
pub fn prepare_safeguard(command: &mut Command) -> io::Result<SafeguardStartup> {
    use std::os::unix::process::CommandExt;

    // Require ABI 3 for truncation protection, in addition to creation,
    // removal, writes and cross-directory rename/link restrictions.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<u8>(),
            0usize,
            1u32, // LANDLOCK_CREATE_RULESET_VERSION
        )
    };
    if abi < 0 {
        let cause = io::Error::last_os_error();
        if cause.raw_os_error() == Some(libc::ENOSYS) {
            return Ok(SafeguardStartup::LandlockProbeUnavailable(cause));
        }
        return Err(cause);
    }
    if abi < 3 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Read-only execution requires Landlock ABI 3 or newer",
        ));
    }

    // Handle WRITE_FILE and all mutation rights from REMOVE_DIR to TRUNCATE.
    // Reads and execution are not handled. Only /dev/null is writable.
    let handled_access_fs: u64 = (1 << 1) | (((1 << 15) - 1) & !((1 << 4) - 1));

    // Landlock's path-beneath attribute is packed in the Linux UAPI.
    #[repr(C, packed)]
    struct PathBeneathAttr {
        allowed_access: u64,
        parent_fd: libc::c_int,
    }

    // Only raw system calls and errno handling in the post-fork child.
    unsafe {
        command.pre_exec(move || {
            let fd = libc::syscall(
                libc::SYS_landlock_create_ruleset,
                &handled_access_fs as *const u64,
                std::mem::size_of::<u64>(),
                0u32,
            );
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = fd as libc::c_int;
            let null_fd = libc::open(c"/dev/null".as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            if null_fd < 0 {
                let error = io::Error::last_os_error();
                libc::close(fd);
                return Err(error);
            }
            let rule = PathBeneathAttr {
                allowed_access: (1 << 1) | (1 << 14), // WRITE_FILE | TRUNCATE
                parent_fd: null_fd,
            };
            let result = libc::syscall(
                libc::SYS_landlock_add_rule,
                fd,
                1u32, // LANDLOCK_RULE_PATH_BENEATH
                &rule as *const PathBeneathAttr,
                0u32,
            );
            if result < 0 {
                let error = io::Error::last_os_error();
                libc::close(null_fd);
                libc::close(fd);
                return Err(error);
            }
            libc::close(null_fd);
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                let error = io::Error::last_os_error();
                libc::close(fd);
                return Err(error);
            }
            if libc::syscall(libc::SYS_landlock_restrict_self, fd, 0u32) < 0 {
                let error = io::Error::last_os_error();
                libc::close(fd);
                return Err(error);
            }
            libc::close(fd);
            Ok(())
        });
    }
    Ok(SafeguardStartup::Configured)
}
