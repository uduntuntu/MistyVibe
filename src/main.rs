use mistyvibe::helpers::{inspect, safeguard};
use std::env;
use std::ffi::OsString;
use std::io;
use std::process::Command;

fn usage() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "usage: mistyvibe [-f|--force] [inspect | fuzzer ...]",
    )
}

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    if args
        .peek()
        .is_some_and(|arg| arg == "-f" || arg == "--force")
    {
        args.next();
        return execute(args);
    }

    if args
        .peek()
        .is_some_and(|arg| arg != "inspect" && arg != "fuzzer")
    {
        return Err(usage());
    }

    // Re-enter the existing execution layer in a restricted child.
    // The internal -f skips policy setup; it cannot undo inherited Landlock.
    let mut command = Command::new(env::current_exe()?);
    command.arg("-f").args(args);
    safeguard(&mut command)?;
    let status = command.status()?;
    if !status.success() {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            std::process::exit(
                status
                    .code()
                    .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)),
            );
        }
        #[cfg(not(unix))]
        std::process::exit(status.code().unwrap_or(1));
    }
    Ok(())
}

fn execute(mut args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let Some(mode) = args.next() else {
        return inspect();
    };
    if mode == "inspect" {
        return inspect();
    }
    if mode == "fuzzer" {
        #[cfg(target_os = "linux")]
        return mistyvibe::fuzzer::run(args);
        #[cfg(not(target_os = "linux"))]
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "fuzzer MVP requires Linux",
        ));
    }

    Err(usage())
}
