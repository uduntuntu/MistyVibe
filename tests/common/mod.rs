/// Independent native probe, not the executable's diagnostic or implementation.
pub fn landlock_query_is_enosys() -> bool {
    #[cfg(target_os = "linux")]
    {
        let rc = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<u8>(),
                0usize,
                1u32,
            )
        };
        rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS)
    }
    #[cfg(not(target_os = "linux"))]
    false
}
