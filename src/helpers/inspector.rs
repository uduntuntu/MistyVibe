//! Execute shell commands or literal argv and observe their native results.

use super::viewport::ViewportIndex;
use std::ffi::{OsStr, OsString};
use std::io;
use std::process::{Command, ExitStatus, Stdio};

#[cfg(target_os = "linux")]
use std::io::Read;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, RawFd};
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
#[cfg(target_os = "linux")]
use std::process::Child;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

/// Inspector batches are unbounded. Fuzzer cases have a deadline and a
/// retained-byte limit per stream, and run in their own process group.
#[derive(Clone, Copy)]
pub(crate) enum Limits {
    Unbounded,
    #[cfg(target_os = "linux")]
    Bounded {
        timeout: Duration,
        output_bytes: usize,
    },
}

#[derive(Default)]
pub(crate) struct Capture {
    pub bytes: Vec<u8>,
    pub truncated: bool,
    pub eof: bool,
    viewport: Option<ViewportIndex>,
}

impl Capture {
    fn stdout() -> Self {
        Self {
            viewport: Some(ViewportIndex::default()),
            ..Self::default()
        }
    }

    #[cfg(target_os = "linux")]
    fn read(&mut self, stream: &mut impl Read, limit: Option<usize>) -> io::Result<()> {
        let mut buffer = [0; 8192];
        match stream.read(&mut buffer) {
            Ok(0) => self.eof = true,
            Ok(n) => {
                let kept = match limit {
                    Some(limit) => n.min(limit.saturating_sub(self.bytes.len())),
                    None => n,
                };
                if kept != n {
                    self.truncated = true;
                    // A clipped stream cannot establish which line is last.
                    // Stop indexing it, including bytes discarded by the cap.
                    self.viewport = None;
                } else if let Some(index) = &mut self.viewport {
                    index.push(&buffer[..kept]);
                }
                self.bytes.extend_from_slice(&buffer[..kept]);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// Borrow the viewport of a complete, untruncated stdout capture.
    #[cfg(target_os = "linux")]
    pub(crate) fn viewport(&self) -> Option<&[u8]> {
        if !self.eof || self.truncated {
            return None;
        }
        self.viewport
            .as_ref()?
            .range()
            .map(|range| &self.bytes[range])
    }
}

pub(crate) struct Observation {
    pub stdout: Capture,
    pub stderr: Capture,
    pub status: Option<ExitStatus>,
    pub timed_out: bool,
    pub error: Option<io::Error>,
    pub spawned: bool,
}

impl Observation {
    fn new() -> Self {
        Self {
            stdout: Capture::stdout(),
            stderr: Capture::default(),
            status: None,
            timed_out: false,
            error: None,
            spawned: false,
        }
    }
}

/// Shell interpretation is confined to the batch-command entry point.
pub(crate) fn shell(program: &OsStr, startup: &[&str], command: &str) -> Observation {
    let mut argv: Vec<OsString> = startup.iter().map(OsString::from).collect();
    argv.extend([OsString::from("-c"), OsString::from(command)]);
    execute(program, &argv, Limits::Unbounded)
}

/// Literal program and argv; never reconstruct a shell command from arguments.
pub(crate) fn execute(program: &OsStr, argv: &[OsString], limits: Limits) -> Observation {
    let mut result = Observation::new();
    let mut command = Command::new(program);
    command
        .args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "linux")]
    if matches!(limits, Limits::Bounded { .. }) {
        command.process_group(0);
    }

    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            result.error = Some(error);
            return result;
        }
    };
    result.spawned = true;

    #[cfg(target_os = "linux")]
    {
        let mut child = child;
        if let Err(error) = observe(&mut child, &mut result, limits) {
            result.error = Some(error);
            // Preserve the bounded executor's group cleanup. An unbounded
            // batch command does not create or signal a new process group.
            if matches!(limits, Limits::Bounded { .. }) {
                stop_group(&mut child);
                if result.status.is_none() {
                    result.status = child.wait().ok();
                }
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        // The Fuzzer is Linux-only. Preserve the existing portable Inspector
        // behaviour using std's concurrent, unbounded pipe collection.
        let Limits::Unbounded = limits;
        match child.wait_with_output() {
            Ok(output) => {
                if let Some(index) = &mut result.stdout.viewport {
                    index.push(&output.stdout);
                }
                result.stdout.bytes = output.stdout;
                result.stdout.eof = true;
                result.stderr.bytes = output.stderr;
                result.stderr.eof = true;
                result.status = Some(output.status);
            }
            Err(error) => result.error = Some(error),
        }
    }
    result
}

#[cfg(target_os = "linux")]
fn nonblocking(fd: RawFd) -> io::Result<()> {
    // The fd belongs to one of this child's two owned pipe ends.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn stop_group(child: &mut Child) {
    // process_group(0) created a new group whose ID is the spawned child's PID.
    // The negative ID addresses that group, not other user processes.
    unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
    let _ = child.kill();
}

#[cfg(target_os = "linux")]
fn observe(child: &mut Child, result: &mut Observation, limits: Limits) -> io::Result<()> {
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    nonblocking(stdout.as_raw_fd())?;
    nonblocking(stderr.as_raw_fd())?;
    let (timeout, limit) = match limits {
        Limits::Unbounded => (None, None),
        Limits::Bounded {
            timeout,
            output_bytes,
        } => (Some(timeout), Some(output_bytes)),
    };
    let started = Instant::now();

    loop {
        if result.status.is_none() {
            result.status = child.try_wait()?;
        }
        if result.status.is_some() && result.stdout.eof && result.stderr.eof {
            return Ok(());
        }
        let wait_ms = if let Some(timeout) = timeout {
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                result.timed_out = true;
                stop_group(child);
                if result.status.is_none() {
                    result.status = Some(child.wait()?);
                }
                // A killed target need not close every pipe (e.g. a detached
                // descendant). Keep the bytes already observed and never block here.
                return Ok(());
            }
            // Wake frequently enough to check exit status and the common deadline.
            remaining.as_millis().clamp(1, 20) as libc::c_int
        } else if result.stdout.eof && result.stderr.eof {
            // No deadline in batch mode. Once both pipes close, waiting is safe.
            result.status = Some(child.wait()?);
            return Ok(());
        } else {
            // Batch commands can run for arbitrarily long periods. Only pipe
            // readiness matters until EOF; no fuzzer deadline is applied.
            -1
        };

        let fd = |capture: &Capture, raw: RawFd| libc::pollfd {
            fd: if capture.eof { -1 } else { raw },
            events: libc::POLLIN,
            revents: 0,
        };
        let mut fds = [
            fd(&result.stdout, stdout.as_raw_fd()),
            fd(&result.stderr, stderr.as_raw_fd()),
        ];
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait_ms) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if fds[0].revents != 0 {
            result.stdout.read(&mut stdout, limit)?;
        }
        if fds[1].revents != 0 {
            result.stderr.read(&mut stderr, limit)?;
        }
    }
}
