use super::inspector;
use std::io::{self, BufRead, Write};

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

        let output = inspector::shell(command);
        if let Some(error) = output.error {
            writeln!(report, "--- execution error: {} ---", error)?;
        } else {
            writeln!(report, "--- stdout ---")?;
            report.write_all(&output.stdout.bytes)?;
            writeln!(report, "\n--- stderr ---")?;
            report.write_all(&output.stderr.bytes)?;
            writeln!(
                report,
                "\n--- {} ---",
                output.status.expect("successful observation has a status")
            )?;
        }
        writeln!(report)?;
    }
    Ok(())
}
