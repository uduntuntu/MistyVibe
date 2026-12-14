use crate::model::{Case, Oracle, Result, bytes, unbytes, write_json};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub fn landlock() -> Value {
    // x86_64/aarch64 use generic syscall 444. Use libc's platform constant.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<u8>(),
            0usize,
            1u32,
        )
    };
    json!({"abi":abi,"available":abi>=3,"errno":if abi<0 {io::Error::last_os_error().raw_os_error()} else {None}})
}

pub struct Execution {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timeout: bool,
}
impl Execution {
    pub fn success(&self) -> bool {
        self.status.success() && !self.timeout
    }
}

fn clean_env(command: &mut Command, work: &Path) -> Result<()> {
    let home = work.join("home");
    let tmp = work.join("tmp");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&tmp)?;
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("HOME", home)
        .env("TMPDIR", tmp);
    Ok(())
}

/// Test-owned pre-opened profile files only. The special coverage build
/// consumes them without changing Landlock's allowed paths.
pub fn profile(command: &mut Command, dir: &Path, use_sink: bool) -> Result<Vec<File>> {
    if !use_sink {
        command.env("LLVM_PROFILE_FILE", dir.join("%p.profraw"));
        return Ok(vec![]);
    }
    let a = File::create(dir.join("parent.profraw"))?;
    let b = File::create(dir.join("self-reexec.profraw"))?;
    let fds = [a.as_raw_fd(), b.as_raw_fd()];
    command
        .env("LLVM_PROFILE_FILE", "/dev/null")
        .env("MISTY_TEST_PROFILE_PARENT_FD", fds[0].to_string())
        .env("MISTY_TEST_PROFILE_CHILD_FD", fds[1].to_string());
    unsafe {
        command.pre_exec(move || {
            for fd in fds {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    Ok(vec![a, b])
}

pub fn capture(
    command: &mut Command,
    dir: &Path,
    name: &str,
    data: &[u8],
    transport: &str,
    timeout: Duration,
) -> Result<Execution> {
    fs::create_dir_all(dir)?;
    let stdout = dir.join(format!("{name}.stdout"));
    let stderr = dir.join(format!("{name}.stderr"));
    let argv: Vec<Value> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|s| bytes(std::os::unix::ffi::OsStrExt::as_bytes(s)))
        .collect();
    write_json(&dir.join(format!("{name}.argv.json")), &argv)?;
    command
        .stderr(Stdio::from(File::create(&stderr)?))
        .process_group(0);
    if transport == "closed" {
        File::create(&stdout)?;
        let mut fds = [0; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
        unsafe {
            libc::close(fds[0]);
        }
        command.stdout(Stdio::from(unsafe { OwnedFd::from_raw_fd(fds[1]) }));
    } else {
        command.stdout(Stdio::from(File::create(&stdout)?));
    }
    if transport == "file" {
        let path = dir.join(format!("{name}.stdin.bin"));
        fs::write(&path, data)?;
        command.stdin(Stdio::from(File::open(path)?));
    } else if transport == "here" {
        command.stdin(Stdio::null());
    } else {
        command.stdin(Stdio::piped());
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            write_json(
                &dir.join(format!("{name}.spawn-error.json")),
                &json!({"error":e.to_string(),"errno":e.raw_os_error()}),
            )?;
            return Err(e.into());
        }
    };
    let writer = child.stdin.take().map(|mut stdin| {
        let data = data.to_vec();
        thread::spawn(move || stdin.write_all(&data))
    });
    let started = Instant::now();
    let mut timed = false;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if started.elapsed() >= timeout {
            timed = true;
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            break child.wait()?;
        }
        thread::sleep(Duration::from_millis(5));
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    write_json(
        &dir.join(format!("{name}.status.json")),
        &json!({"code":status.code(),"signal":status.signal(),"timeout":timed}),
    )?;
    Ok(Execution {
        status,
        stdout: fs::read(stdout)?,
        stderr: fs::read(stderr)?,
        timeout: timed,
    })
}

fn fixture(path: &Path) -> Result<()> {
    fs::create_dir_all(path.join("nested"))?;
    fs::create_dir_all(path.join("empty-dir"))?;
    fs::write(path.join("original"), b"original\n")?;
    Ok(())
}
fn snapshot(path: &Path) -> Result<BTreeMap<String, Value>> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    fn walk(base: &Path, dir: &Path, result: &mut BTreeMap<String, Value>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let m = fs::symlink_metadata(&path)?;
            let t = m.file_type();
            let key = path.strip_prefix(base)?.to_string_lossy().to_string();
            let v = if t.is_symlink() {
                json!({"type":"symlink","target":fs::read_link(&path)?})
            } else if t.is_dir() {
                walk(base, &path, result)?;
                json!({"type":"directory"})
            } else if t.is_file() {
                json!({"type":"file","data":bytes(&fs::read(&path)?),"links":m.nlink()})
            } else if t.is_fifo() {
                json!({"type":"fifo"})
            } else if t.is_socket() {
                json!({"type":"socket"})
            } else {
                json!({"type":"other"})
            };
            result.insert(key, v);
        }
        Ok(())
    }
    let mut result = BTreeMap::new();
    walk(path, path, &mut result)?;
    Ok(result)
}

fn reference(
    dir: &Path,
    work: &Path,
    argv: &[Vec<u8>],
    data: &[u8],
    name: &str,
) -> Result<Execution> {
    let (program, args) = argv.split_first().ok_or("no reference command")?;
    let mut cmd = Command::new(OsStr::from_bytes(program));
    use std::os::unix::ffi::OsStrExt;
    cmd.args(args.iter().map(|a| OsStr::from_bytes(a)))
        .current_dir(work);
    clean_env(&mut cmd, &dir.join("reference-env"))?;
    capture(&mut cmd, dir, name, data, "pipe", Duration::from_secs(3))
}
fn inspect_reference(case: &Case, dir: &Path, work: &Path) -> Result<(Vec<u8>, bool)> {
    let mut expected = vec![];
    for (i, line) in case.actual_input().split(|b| *b == b'\n').enumerate() {
        let Ok(line) = std::str::from_utf8(line) else {
            return Ok((expected, false));
        };
        let cmd = line.trim();
        if cmd.is_empty() || cmd.starts_with('#') {
            continue;
        }
        expected.extend(format!("=== {cmd} ===\n").as_bytes());
        if cmd.as_bytes().contains(&0) {
            expected
                .extend_from_slice(b"--- execution error: nul byte found in provided data ---\n\n");
            continue;
        }
        let a = vec![b"/bin/sh".to_vec(), b"-c".to_vec(), cmd.as_bytes().to_vec()];
        let r = reference(dir, work, &a, b"", &format!("oracle-{i}"))?;
        if r.timeout {
            return Err("reference timed out".into());
        }
        expected.extend_from_slice(b"--- stdout ---\n");
        expected.extend(&r.stdout);
        expected.extend_from_slice(b"\n--- stderr ---\n");
        expected.extend(&r.stderr);
        expected.extend(format!("\n--- {} ---\n\n", r.status).as_bytes());
    }
    Ok((expected, true))
}

fn last_line(input: &[u8]) -> Option<&[u8]> {
    input.rsplit(|b| *b == b'\n').find(|s| !s.is_empty())
}

fn check_direct(case: &Case, dir: &Path, work: &Path, actual: &Execution) -> Result<bool> {
    match reference(dir, work, &case.argv, &case.actual_input(), "oracle") {
        Ok(r) => {
            if r.timeout {
                return Err("reference timed out".into());
            }
            let want = last_line(&r.stdout)
                .map(|s| {
                    format!(
                        "{}: (stdout) {}\n",
                        if r.status.success() {
                            "Success"
                        } else {
                            "Failure"
                        },
                        String::from_utf8_lossy(s)
                    )
                    .into_bytes()
                })
                .unwrap_or_default();
            fs::write(dir.join("expected.stdout"), &want)?;
            Ok(actual.success() && actual.stdout == want && actual.stderr.is_empty())
        }
        Err(e) => {
            // Expected ENOENT/EACCES for named fixed spawn-failure cases.
            let expected = matches!(
                e.downcast_ref::<io::Error>()
                    .and_then(io::Error::raw_os_error),
                Some(libc::ENOENT | libc::EACCES)
            );
            Ok(expected
                && !actual.success()
                && actual.stdout.is_empty()
                && !actual.stderr.is_empty())
        }
    }
}

fn frames(output: &[u8]) -> Vec<i32> {
    String::from_utf8_lossy(output)
        .lines()
        .filter_map(|s| {
            s.strip_prefix("--- exit status: ")?
                .strip_suffix(" ---")?
                .parse()
                .ok()
        })
        .collect()
}
fn json_lines(actual: &Execution) -> Result<Vec<Value>> {
    if !actual.success() || !actual.stderr.is_empty() {
        return Err("fuzzer wrapper failed or emitted unexpected stderr".into());
    }
    let records = std::str::from_utf8(&actual.stdout)?
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<Vec<Value>, _>>()?;
    if records
        .first()
        .and_then(|v| v.get("type"))
        .and_then(Value::as_str)
        != Some("run")
        || records
            .last()
            .and_then(|v| v.get("type"))
            .and_then(Value::as_str)
            != Some("end")
    {
        return Err("missing campaign frame".into());
    }
    Ok(records)
}

/// Independent, constrained TSV oracle for the A/B campaigns. It uses no
/// target crate code. A malformed row is invalid even after a valid prefix.
fn expected_rows(data: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
    let mut rows = vec![];
    let mut lines = data.split(|b| *b == b'\n').peekable();
    let header = lines.next()?;
    if header.strip_suffix(b"\r").unwrap_or(header) != b"A\tB" {
        return None;
    }
    while let Some(line) = lines.next() {
        if line.is_empty() && lines.peek().is_none() && data.ends_with(b"\n") {
            break;
        }
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let fields: Vec<_> = line.split(|b| *b == b'\t').collect();
        if fields.len() != 2
            || fields.iter().any(|f| f.contains(&0) || f.len() > 65536)
            || rows.len() == 16
        {
            return None;
        }
        rows.push((fields[0].to_vec(), fields[1].to_vec()));
    }
    (!rows.is_empty()).then_some(rows)
}
fn fuzzer_printf(case: &Case, actual: &Execution) -> Result<bool> {
    let Some(rows) = expected_rows(&case.actual_input()) else {
        return Ok(!actual.success() && actual.stdout.is_empty() && !actual.stderr.is_empty());
    };
    let records = json_lines(actual)?;
    let middle = &records[1..records.len() - 1];
    if middle.len() < rows.len()
        || middle.len() > 16
        || records.last().unwrap()["cases_executed"] != middle.len()
    {
        return Ok(false);
    }
    let mut seen = HashSet::new();
    for (i, c) in middle.iter().enumerate() {
        let a = unbytes(&c["variables"]["A"])?;
        let b = unbytes(&c["variables"]["B"])?;
        if i < rows.len() {
            if (a.clone(), b.clone()) != rows[i] || c["origin"] != "seed" {
                return Ok(false);
            }
        } else if c["origin"] == "seed" || seen.contains(&(a.clone(), b.clone())) {
            return Ok(false);
        }
        seen.insert((a.clone(), b.clone()));
        let mut out = a.clone();
        out.extend_from_slice(b"|--b=");
        out.extend(&b);
        out.push(b'|');
        out.extend(&a);
        out.push(b'\n');
        let mut b_arg = b"--b=".to_vec();
        b_arg.extend(&b);
        let expected_argv = json!([
            "/usr/bin/printf",
            "%s|%s|%s\\n",
            bytes(&a),
            bytes(&b_arg),
            bytes(&a)
        ]);
        let viewport = last_line(&out).map(bytes).unwrap_or(Value::Null);
        if c["type"] != "case"
            || c["id"] != i + 1
            || c["argv"] != expected_argv
            || c["exit_code"] != 0
            || c["signal"] != Value::Null
            || c["timed_out"] != false
            || !c["error"].is_null()
            || c["stdout"]["data"] != bytes(&out)
            || c["stdout"]["truncated"] != false
            || c["stdout"]["eof"] != true
            || c["stderr"]["data"] != ""
            || c["viewport"] != viewport
        {
            return Ok(false);
        }
    }
    Ok(true)
}
fn fuzzer_observation(kind: &str, actual: &Execution, case: &Case) -> Result<bool> {
    let v = json_lines(actual)?;
    if v.len() != 3 || v[2]["cases_executed"] != 1 {
        return Ok(false);
    }
    let c = &v[1];
    let yes = match kind {
        "streams" => {
            c["exit_code"] == 7
                && c["stdout"]["data"] == "first\nlast\n"
                && c["stderr"]["data"] == "err"
                && c["viewport"] == "last"
        }
        "truncated" => {
            c["exit_code"] == 0
                && c["stdout"]["data"] == "x".repeat(64)
                && c["stderr"]["data"] == "y".repeat(64)
                && c["stdout"]["truncated"] == true
                && c["stderr"]["truncated"] == true
                && c["viewport"].is_null()
        }
        "timeout" => c["timed_out"] == true && c["signal"] == 9 && c["stdout"]["data"] == "begin",
        "spawn-error" => c["spawned"] == false && c["exit_code"].is_null() && !c["error"].is_null(),
        "signal" => c["signal"] == 15 && c["stdout"]["data"] == "before",
        "literal-percent" => c["exit_code"] == 0 && c["stdout"]["data"] == "xx",
        "policy" => {
            if case.is_default() {
                c["exit_code"].as_i64().is_some_and(|x| x != 0) && c["stderr"]["data"] != ""
            } else {
                c["exit_code"] == 0
            }
        }
        _ => false,
    };
    Ok(yes)
}

pub fn execute_case(target: &Path, out: &Path, case: &Case, abi: bool) -> Result<Value> {
    if case.id.is_empty()
        || !case
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err("invalid case id".into());
    }
    let dir = out.join("external").join(&case.id);
    fs::create_dir(&dir)?;
    write_json(&dir.join("case.json"), case)?;
    fs::write(dir.join("input.bin"), &case.stdin)?;
    fs::write(dir.join("effective-stdin.bin"), case.actual_input())?;
    let work = dir.join("fixture");
    let reference_work = dir.join("reference-fixture");
    fixture(&work)?;
    fixture(&reference_work)?;
    let initial = snapshot(&work)?;
    let mut cmd = if case.transport == "here" {
        let mut cmd = Command::new("/bin/bash");
        cmd.args(["-c", r#"exec "$@" <<< "$MISTY_INPUT""#, "suite"])
            .arg(target)
            .args(case.args());
        clean_env(&mut cmd, &dir.join("target-env"))?;
        cmd.env("MISTY_INPUT", OsString::from_vec(case.stdin.clone()));
        cmd
    } else {
        let mut cmd = Command::new(target);
        cmd.args(case.args());
        clean_env(&mut cmd, &dir.join("target-env"))?;
        cmd
    };
    cmd.current_dir(&work);
    let profiles = profile(&mut cmd, &dir, case.is_default())?;
    let actual = capture(
        &mut cmd,
        &dir,
        "actual",
        &case.stdin,
        &case.transport,
        Duration::from_secs(5),
    )?;
    drop(profiles);
    let state = snapshot(&work)?;
    write_json(&dir.join("actual-state.json"), &state)?;
    let blocked = case.is_default() && !abi;
    let verdict: Result<bool> = if blocked {
        Ok(!actual.success()
            && !actual.timeout
            && actual.stdout.is_empty()
            && !actual.stderr.is_empty()
            && state == initial)
    } else {
        match &case.oracle {
            Oracle::Inspect => inspect_reference(case, &dir, &reference_work)
                .map(|(expected, success)| {
                    let _ = fs::write(dir.join("expected.stdout"), &expected);
                    actual.stdout == expected
                        && actual.success() == success
                        && (if success {
                            actual.stderr.is_empty()
                        } else {
                            !actual.stderr.is_empty()
                        })
                })
                .and_then(|ok| Ok(ok && state == snapshot(&reference_work)?)),
            Oracle::DirectPolicy if case.is_default() => Ok(actual.success()
                && actual.stdout == b"Success: (stdout) marker\n"
                && state == initial),
            Oracle::Direct | Oracle::DirectPolicy => {
                check_direct(case, &dir, &reference_work, &actual)
                    .and_then(|ok| Ok(ok && state == snapshot(&reference_work)?))
            }
            Oracle::Policy if case.is_default() => {
                let expected = if case.id.starts_with("write-read") {
                    vec![false, false, true]
                } else {
                    vec![false]
                };
                Ok(actual.success()
                    && state == initial
                    && (!case.id.starts_with("write-read")
                        || actual
                            .stdout
                            .windows(b"=== cat original ===\n--- stdout ---\noriginal\n".len())
                            .any(|w| w == b"=== cat original ===\n--- stdout ---\noriginal\n"))
                    && frames(&actual.stdout)
                        .iter()
                        .map(|n| *n == 0)
                        .collect::<Vec<_>>()
                        == expected)
            }
            Oracle::Policy => {
                inspect_reference(case, &dir, &reference_work).and_then(|(expected, success)| {
                    fs::write(dir.join("expected.stdout"), &expected)?;
                    Ok(actual.stdout == expected
                        && actual.success() == success
                        && state == snapshot(&reference_work)?)
                })
            }
            Oracle::Reject => Ok(!actual.success()
                && actual.stdout.is_empty()
                && !actual.stderr.is_empty()
                && state == initial),
            Oracle::FuzzerPrintf => fuzzer_printf(case, &actual).map(|ok| ok && state == initial),
            Oracle::FuzzerObservation(kind) => fuzzer_observation(kind, &actual, case).map(|ok| {
                ok && if kind == "policy" && !case.is_default() {
                    let mut expected = initial.clone();
                    if let Some(original) = expected.get_mut("original") {
                        original["data"] = json!("changed");
                    }
                    state == expected
                } else {
                    state == initial
                }
            }),
            Oracle::ClosedOutput => {
                Ok(!actual.success() && !actual.stderr.is_empty() && state == initial)
            }
            Oracle::SelfSignal => Ok(state == initial
                && actual.stdout.starts_with(b"=== case ")
                && (actual.status.signal() == Some(15) && !case.is_default()
                    || actual.status.code() == Some(143) && case.is_default())),
        }
    };
    write_json(
        &dir.join("reference-state.json"),
        &snapshot(&reference_work)?,
    )?;
    let result = json!({"id":case.id,"operation":case.operation,"mode":case.mode,
        "outcome":match &verdict {Ok(true) if blocked=>"blocked",Ok(true)=>"pass",_=>"fail"},
        "oracle_error":verdict.err().map(|e|e.to_string()),
        "expected_profiles":if case.is_default()&&abi {2}else{1},
        "timed_out":actual.timeout});
    write_json(&dir.join("result.json"), &result)?;
    Ok(result)
}
