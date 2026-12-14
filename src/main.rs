use mistyvibe::helpers::{inspect, viewport};
use std::env;
use std::io;
use std::process::{Command, Stdio};

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);

    let executable = args
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "No executable specified"))?;

    if executable == "inspect" {
        return inspect();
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
