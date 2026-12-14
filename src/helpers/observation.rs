//! Execute a literal argv, retaining both output streams and the exact status.
//! A separate process group allows ordinary descendant processes to be stopped
//! with their target when the per-case deadline is reached.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Capture {
    pub bytes: Vec<u8>,
    pub truncated: bool,
    pub eof: bool,
}

impl Capture {
    fn read(&mut self, stream: &mut impl Read, limit: usize) -> io::Result<()> {
        let mut buffer = [0; 8192];
        match stream.read(&mut buffer) {
            Ok(0) => self.eof = true,
            Ok(n) => {
                let kept = n.min(limit.saturating_sub(self.bytes.len()));
                self.bytes.extend_from_slice(&buffer[..kept]);
                self.truncated |= kept != n;
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
        Ok(())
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

fn nonblocking(fd: RawFd) -> io::Result<()> {
    // The fd belongs to one of this child's two owned pipe ends.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn stop_group(child: &mut Child) {
    // process_group(0) created a new group whose ID is the spawned child's PID.
    // The negative ID addresses that group, not other user processes.
    unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
    let _ = child.kill();
}

pub(crate) fn execute(
    program: &OsString,
    argv: &[OsString],
    timeout: Duration,
    limit: usize,
) -> Observation {
    let mut result = Observation {
        stdout: Capture::default(),
        stderr: Capture::default(),
        status: None,
        timed_out: false,
        error: None,
        spawned: false,
    };

    let mut child = match Command::new(program)
        .args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            result.error = Some(error);
            return result;
        }
    };
    result.spawned = true;

    if let Err(error) = observe(&mut child, &mut result, timeout, limit) {
        result.error = Some(error);
        stop_group(&mut child);
        if result.status.is_none() {
            result.status = child.wait().ok();
        }
    }
    result
}

fn observe(
    child: &mut Child,
    result: &mut Observation,
    timeout: Duration,
    limit: usize,
) -> io::Result<()> {
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    nonblocking(stdout.as_raw_fd())?;
    nonblocking(stderr.as_raw_fd())?;
    let started = Instant::now();

    loop {
        if result.status.is_none() {
            result.status = child.try_wait()?;
        }
        if result.status.is_some() && result.stdout.eof && result.stderr.eof {
            return Ok(());
        }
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

        let fd = |capture: &Capture, raw: RawFd| libc::pollfd {
            fd: if capture.eof { -1 } else { raw },
            events: libc::POLLIN,
            revents: 0,
        };
        let mut fds = [
            fd(&result.stdout, stdout.as_raw_fd()),
            fd(&result.stderr, stderr.as_raw_fd()),
        ];
        // Wake frequently enough to check exit status and the common deadline,
        // even if neither pipe has output.
        let wait_ms = remaining.as_millis().clamp(1, 20) as libc::c_int;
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
