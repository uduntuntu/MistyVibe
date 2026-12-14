use std::io::{self, BufRead, Write};
use std::process::{Command, Stdio};

pub fn inspect() -> io::Result<()> {
    let stdin = io::stdin();
    let mut report = io::stdout().lock();

    for line in stdin.lock().lines() {
        let line = line?;
        let command = line.trim();

        if command.is_empty() || command.starts_with('#') {
            continue;
        }

        writeln!(report, "=== {} ===", command)?;
        report.flush()?;

        match Command::new("/bin/sh")
            .args(["-c", command])
            .stdin(Stdio::null())
            .output()
        {
            Ok(output) => {
                writeln!(report, "--- stdout ---")?;
                report.write_all(&output.stdout)?;
                writeln!(report, "\n--- stderr ---")?;
                report.write_all(&output.stderr)?;
                writeln!(report, "\n--- {} ---", output.status)?;
            }
            Err(error) => {
                writeln!(report, "--- execution error: {} ---", error)?;
            }
        }
        writeln!(report)?;
    }
    Ok(())
}
