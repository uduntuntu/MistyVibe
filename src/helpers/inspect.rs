use super::inspector;
use std::ffi::OsString;
use std::io::{self, BufRead, Write};
use std::path::Path;

pub fn inspect() -> io::Result<()> {
    inspect_args(std::iter::empty())
}

pub fn inspect_args(mut args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let mut selected = None;
    let mut session = None;
    while let Some(arg) = args.next() {
        if arg == "--shell" && selected.is_none() {
            selected = Some(args.next().ok_or_else(|| invalid("--shell requires an absolute shell path"))?);
        } else if (arg == "--session" || arg == "--no-session") && session.is_none() {
            session = Some(arg == "--session");
        } else {
            return Err(invalid("usage: mistyvibe [--shell ABSOLUTE_PATH] [--session|--no-session]"));
        }
    }
    let startup: &[&str] = if let Some(ref shell) = selected {
        let path = Path::new(shell);
        if !path.is_absolute() {
            return Err(invalid("--shell requires an absolute shell path"));
        }
        let name = path.file_name().and_then(|n| n.to_str());
        let opts: &[&str] = match name {
            Some("bash") => &["-p"],
            Some("zsh") => &["-f"],
            Some("sh" | "dash") => &[],
            _ => return Err(invalid("--shell requires a supported sh, bash, or zsh executable")),
        };
        let metadata = std::fs::metadata(path).map_err(|e| io::Error::new(e.kind(), format!("requested shell {} is unavailable: {e}", path.display())))?;
        if !metadata.is_file() {
            return Err(invalid("requested shell is not a regular file"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                return Err(invalid("requested shell is not executable"));
            }
        }
        opts
    } else {
        &[]
    };
    let shell = selected.unwrap_or_else(|| OsString::from("/bin/sh"));
    let stdin = io::stdin();
    let mut report = io::stdout().lock();

    if session.unwrap_or(false) {
        #[cfg(unix)]
        return super::session::run(&shell, startup, stdin.lock(), &mut report);
        #[cfg(not(unix))]
        return Err(io::Error::new(io::ErrorKind::Unsupported, "Inspector session requires Unix"));
    }
    for line in stdin.lock().lines() {
        let line = line?;
        let command = line.trim();
        if command.is_empty() || command.starts_with('#') {
            continue;
        }
        heading(&mut report, command)?;
        let output = inspector::shell(&shell, startup, command);
        if let Some(error) = output.error {
            writeln!(report, "--- execution error: {} ---\n", error)?;
        } else {
            result(
                &mut report,
                &output.stdout.bytes,
                &output.stderr.bytes,
                output.status.expect("successful observation has a status"),
            )?;
        }
    }
    Ok(())
}

pub(super) fn heading(report: &mut impl Write, command: &str) -> io::Result<()> {
    writeln!(report, "=== {} ===", command)?;
    report.flush()
}

pub(super) fn result(report: &mut impl Write, stdout: &[u8], stderr: &[u8], status: impl std::fmt::Display) -> io::Result<()> {
    writeln!(report, "--- stdout ---")?;
    report.write_all(stdout)?;
    writeln!(report, "\n--- stderr ---")?;
    report.write_all(stderr)?;
    writeln!(report, "\n--- {} ---\n", status)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
