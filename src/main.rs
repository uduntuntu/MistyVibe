use mistyvibe::helpers::{inspect, safeguard, viewport};
use std::env;
use std::ffi::OsString;
use std::io;
use std::process::{Command, Stdio};

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    if args
        .peek()
        .is_some_and(|arg| arg == "-f" || arg == "--force")
    {
        args.next();
        return execute(args);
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
    let Some(executable) = args.next() else {
        return inspect();
    };
    if executable == "inspect" {
        return inspect();
    }
    if executable == "fuzzer" {
        #[cfg(target_os = "linux")]
        return mistyvibe::fuzzer::run(args);
        #[cfg(not(target_os = "linux"))]
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "fuzzer MVP requires Linux",
        ));
    }

    let mut child = Command::new(executable)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    let stdout = viewport(child.stdout.take().unwrap());
    let status = child.wait()?;

    let result = if status.success() {
        "Success"
    } else {
        "Failure"
    };

    if let Some(line) = stdout? {
        println!(
            "{}: ({}) {}",
            result,
            stringify!(stdout),
            String::from_utf8_lossy(&line)
        );
    }

    Ok(())
}
