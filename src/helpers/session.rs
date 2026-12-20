//! One non-interactive shell session for trusted, foreground Inspector commands.
use super::inspect::{heading, result};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};

const SCRIPT: &str = r#"
exec 3<&0 8>&1 9>&2
exec </dev/null
__mv_frame=$1
shift
command printf '\n%s:0\n' "$__mv_frame" >&8 || exit 125
command printf '\n%s\n' "$__mv_frame" >&9 || exit 125
while IFS= read -r __mv_line <&3; do
    { eval "$__mv_line"; } >&8 2>&9 3<&- 8>&- 9>&-
    __mv_status=$?
    command printf '\n%s:%s\n' "$__mv_frame" "$__mv_status" >&8 || exit 125
    command printf '\n%s\n' "$__mv_frame" >&9 || exit 125
done
"#;

struct Shell(Child);
impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Frame {
    bytes: Vec<u8>,
    end: Option<u8>,
}

fn frames(stream: impl Read + Send + 'static, marker: String, status: bool) -> Receiver<io::Result<Frame>> {
    let (send, receive) = mpsc::sync_channel(0);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut line = Vec::new();
        let mut bytes = Vec::new();
        loop {
            line.clear();
            let at_end = match reader.read_until(b'\n', &mut line) {
                Ok(n) => n == 0,
                Err(error) => { let _ = send.send(Err(error)); break; }
            };
            let end = if status {
                line.strip_prefix(marker.as_bytes())
                    .and_then(|suffix| suffix.strip_prefix(b":"))
                    .and_then(|suffix| suffix.strip_suffix(b"\n"))
                    .and_then(|suffix| std::str::from_utf8(suffix).ok())
                    .and_then(|value| value.parse::<u8>().ok())
            } else {
                line.strip_suffix(b"\n").filter(|prefix| *prefix == marker.as_bytes()).map(|_| 0)
            };
            if end.is_some() || at_end {
                if end.is_some() && bytes.last() == Some(&b'\n') {
                    // The shell appended exactly one frame separator.
                    bytes.pop();
                }
                if send.send(Ok(Frame { bytes: std::mem::take(&mut bytes), end })).is_err() || at_end {
                    break;
                }
            } else {
                bytes.extend_from_slice(&line);
            }
        }
    });
    receive
}

fn next(receiver: &Receiver<io::Result<Frame>>) -> io::Result<Frame> {
    receiver.recv().map_err(|_| io::Error::other("Inspector session stream closed unexpectedly"))?
}

pub(super) fn run(shell: &OsStr, startup: &[&str], input: impl BufRead, report: &mut impl Write) -> io::Result<()> {
    // Random framing separates arbitrary ordinary output from bookkeeping.
    // It is not a boundary against intentionally hostile commands run in the shell.
    let mut random = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let marker = format!("__mistyvibe_frame_{:032x}", u128::from_ne_bytes(random));
    let mut child = Shell(Command::new(shell)
        .args(startup)
        .args(["-c", SCRIPT, "mistyvibe-inspector", &marker])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| io::Error::new(error.kind(), format!("cannot start requested Inspector shell: {error}")))?);
    let mut writer = child.0.stdin.take().expect("piped session input");
    let stdout = frames(child.0.stdout.take().expect("piped stdout"), marker.clone(), true);
    let stderr = frames(child.0.stderr.take().expect("piped stderr"), marker, false);
    let ready_out = next(&stdout)?;
    let ready_err = next(&stderr)?;
    if ready_out.end != Some(0) || ready_err.end.is_none()
        || !ready_out.bytes.is_empty() || !ready_err.bytes.is_empty()
    {
        if ready_out.end.is_none() || ready_err.end.is_none() {
            result(report, &ready_out.bytes, &ready_err.bytes, child.0.wait()?)?;
        } else {
            result(report, &ready_out.bytes, &ready_err.bytes, "shell startup diagnostics")?;
        }
        return Err(io::Error::other("Inspector session could not start cleanly; no batch command ran"));
    }
    for line in input.lines() {
        let line = line?;
        let command = line.trim();
        if command.is_empty() || command.starts_with('#') { continue; }
        heading(report, command)?;
        if command.as_bytes().contains(&0) || command.bytes().rev().take_while(|value| *value == b'\\').count() % 2 != 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "incomplete Inspector session command (NUL or trailing continuation); batch stopped"));
        }
        if let Err(error) = writeln!(writer, "{command}")
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            return Err(error);
        }
        let out = next(&stdout)?;
        let err = next(&stderr)?;
        match (out.end, err.end) {
            (Some(code), Some(_)) => result(report, &out.bytes, &err.bytes, format_args!("exit status: {code}"))?,
            _ => {
                let status = child.0.wait()?;
                result(report, &out.bytes, &err.bytes, status)?;
                writeln!(report, "--- Inspector session terminated; remaining commands were not run ---")?;
                return Err(io::Error::other(format!("Inspector session terminated: {status}")));
            }
        }
    }
    drop(writer);
    let out = next(&stdout)?;
    let err = next(&stderr)?;
    let status = child.0.wait()?;
    if !status.success() || !out.bytes.is_empty() || !err.bytes.is_empty() {
        result(report, &out.bytes, &err.bytes, status)?;
        return Err(io::Error::other("Inspector session produced output outside a foreground command or terminated unexpectedly"));
    }
    Ok(())
}
