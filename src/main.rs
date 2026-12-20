use mistyvibe::helpers::{SafeguardStartup, inspect_args, prepare_safeguard, safeguard};
use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::process::Command;

fn usage() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "usage: mistyvibe [-f|--force] [--shell ABSOLUTE_PATH] [--session|--no-session] | mistyvibe [-f|--force] fuzzer ...",
    )
}

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|arg| arg == "--version") {
        args.next();
        if args.next().is_some() {
            return Err(usage());
        }
        println!("mistyvibe {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut force = false;
    let mut inspector = Vec::new();
    let mut session = None;
    let mut shell = false;
    let fuzzer = loop {
        let Some(arg) = args.next() else { break None };
        if (arg == "-f" || arg == "--force") && !force {
            force = true;
        } else if arg == "fuzzer" && inspector.is_empty() && session.is_none() {
            break Some(args);
        } else if (arg == "--session" || arg == "--no-session") && session.is_none() {
            session = Some(arg == "--session");
        } else if arg == "--shell" && !shell {
            shell = true;
            let path = args.next().ok_or_else(usage)?;
            if !std::path::Path::new(&path).is_absolute() {
                return Err(usage());
            }
            inspector.extend([arg, path]);
        } else {
            return Err(usage());
        }
    };

    if fuzzer.is_none() {
        if session.unwrap_or(true) {
            inspector.push("--session".into());
        } else {
            // Carry the negative choice across protected re-entry too.
            inspector.push("--no-session".into());
        }
        if !shell {
            let verified = launcher_shell();
            if verified.is_none() {
                let mut diagnostics = io::stderr().lock();
                writeln!(diagnostics, "WARNING: Immediate launcher shell could not be verified; using /bin/sh. Set --shell to choose explicitly.")?;
                diagnostics.flush()?;
            }
            let path = verified.unwrap_or_else(|| std::path::PathBuf::from("/bin/sh"));
            inspector.extend(["--shell".into(), path.into_os_string()]);
        }
    }

    if force {
        return match fuzzer {
            Some(args) => run_fuzzer(args),
            None => inspect_args(inspector.into_iter()),
        };
    }
    let mut command = Command::new(env::current_exe()?);
    if let Some(args) = fuzzer {
        safeguard(&mut command)?;
        command.args(["-f", "fuzzer"]).args(args);
    } else {
        if let SafeguardStartup::LandlockProbeUnavailable(cause) = prepare_safeguard(&mut command)? {
            let mut diagnostics = io::stderr().lock();
            writeln!(
                diagnostics,
                "WARNING: Landlock is unavailable ({cause}); MistyVibe filesystem restrictions are inactive. Running Inspector as with explicit -f."
            )?;
            diagnostics.flush()?;
            drop(diagnostics);
            return inspect_args(inspector.into_iter());
        }
        command.arg("-f").args(inspector);
    }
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

fn run_fuzzer(args: impl Iterator<Item = OsString>) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    return mistyvibe::fuzzer::run(args);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = args;
        Err(io::Error::new(io::ErrorKind::Unsupported, "fuzzer MVP requires Linux"))
    }
}


// Only recognize the currently running immediate parent by executable
// identity, never by its argv, the ambient PATH, or the user's login shell.
fn launcher_shell() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use std::{fs, os::unix::fs::MetadataExt, path::Path};
        let pid = unsafe { libc::getppid() };
        if pid <= 1 { return None; }
        let proc_exe = format!("/proc/{pid}/exe");
        let target = fs::read_link(&proc_exe).ok()?;
        let name = target.file_name()?.to_str()?;
        if !matches!(name, "bash" | "zsh" | "dash" | "sh") { return None; }
        let observed = fs::metadata(&proc_exe).ok()?;
        for dir in ["/usr/bin", "/bin"] {
            let candidate = Path::new(dir).join(name);
            if let Ok(allowed) = fs::metadata(&candidate)
                && allowed.is_file() && allowed.dev() == observed.dev() && allowed.ino() == observed.ino()
                && unsafe { libc::getppid() } == pid
                && fs::read_link(&proc_exe).ok().as_ref() == Some(&target)
            {
                return Some(candidate);
            }
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    None
}
