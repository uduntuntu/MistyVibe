//! Public CLI integration tests for the Fuzzer MVP.
#![cfg(target_os = "linux")]
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        fs::create_dir_all(&root).unwrap();
        let path = root.join(format!(
            "fuzzer-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn run(&self, args: &[&str], input: &[u8]) -> Output {
        self.run_with_startup_policy(args, input, false)
    }

    fn run_with_startup_policy(&self, args: &[&str], input: &[u8], allow_early_exit: bool) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mistyvibe"))
            .args(args)
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let written = child.stdin.take().unwrap().write_all(input);
        let output = child.wait_with_output().unwrap();
        if let Err(error) = written {
            assert!(allow_early_exit && !output.status.success()
                && error.kind() == std::io::ErrorKind::BrokenPipe,
                "write fuzzer fixture input: {error}");
        }
        output
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn records(output: &Output) -> Vec<Value> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let records: Vec<Value> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records.first().unwrap()["type"], "run");
    assert_eq!(records.last().unwrap()["type"], "end");
    records
}

#[test]
fn literal_repeated_and_embedded_arguments() {
    let fixture = Fixture::new();
    let output = fixture.run(
        &[
            "-f",
            "fuzzer",
            "--cases",
            "2",
            "/usr/bin/printf",
            "%s|%s|%s\\n",
            "%A%",
            "--b=%B%",
            "%A%",
        ],
        b"A\tB\n$(touch no-file)\tvalue\n\tsecond\n",
    );
    let r = records(&output);
    assert_eq!(
        r[1]["stdout"]["data"],
        "$(touch no-file)|--b=value|$(touch no-file)\n"
    );
    assert_eq!(
        r[1]["viewport"],
        "$(touch no-file)|--b=value|$(touch no-file)"
    );
    assert_eq!(r[2]["variables"]["A"], "");
    assert!(!fixture.0.join("no-file").exists());
}

#[test]
fn incompatible_tsv_is_rejected_before_target_runs() {
    let fixture = Fixture::new();
    let output = fixture.run(
        &[
            "-f",
            "fuzzer",
            "--cases",
            "2",
            "/bin/sh",
            "-c",
            "printf touched > fixture",
            "sh",
            "%V%",
        ],
        b"V\nok\nwrong\tfield\n",
    );
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
    assert!(!fixture.0.join("fixture").exists());
}

#[test]
fn raw_streams_and_child_status() {
    let fixture = Fixture::new();
    let output = fixture.run(
        &[
            "-f",
            "fuzzer",
            "--cases",
            "1",
            "/bin/sh",
            "-c",
            "printf 'first\\nlast\\n'; printf err >&2; exit 7",
            "sh",
            "%V%",
        ],
        b"V\na\n",
    );
    let r = records(&output);
    assert_eq!(r[1]["exit_code"], 7);
    assert_eq!(r[1]["stdout"]["data"], "first\nlast\n");
    assert_eq!(r[1]["stderr"]["data"], "err");
    assert_eq!(r[1]["viewport"], "last");
}

#[test]
fn binary_values_remain_lossless() {
    let fixture = Fixture::new();
    let output = fixture.run(
        &[
            "-f",
            "fuzzer",
            "--cases",
            "1",
            "/usr/bin/printf",
            "%s",
            "%V%",
        ],
        b"V\n\xff\n",
    );
    let r = records(&output);
    assert_eq!(r[1]["variables"]["V"]["hex"], "ff");
    assert_eq!(r[1]["stdout"]["data"]["hex"], "ff");
    assert_eq!(r[1]["viewport"]["hex"], "ff");
}

#[test]
fn both_large_pipes_are_drained_and_truncation_is_explicit() {
    let fixture = Fixture::new();
    let output = fixture.run(
        &[
            "-f",
            "fuzzer",
            "--cases",
            "1",
            "--max-output-bytes",
            "64",
            "/bin/sh",
            "-c",
            "head -c 100000 /dev/zero | tr '\\000' x; head -c 100000 /dev/zero | tr '\\000' y >&2",
            "sh",
            "%V%",
        ],
        b"V\na\n",
    );
    let r = records(&output);
    assert_eq!(r[1]["exit_code"], 0);
    assert_eq!(r[1]["stdout"]["data"], "x".repeat(64));
    assert_eq!(r[1]["stderr"]["data"], "y".repeat(64));
    assert_eq!(r[1]["stdout"]["truncated"], true);
    assert_eq!(r[1]["stderr"]["truncated"], true);
    assert!(r[1]["viewport"].is_null());
}

#[test]
fn timeout_is_an_observation_not_a_campaign_failure() {
    let fixture = Fixture::new();
    let output = fixture.run(
        &[
            "-f",
            "fuzzer",
            "--cases",
            "1",
            "--timeout-ms",
            "150",
            "/bin/sh",
            "-c",
            "printf begin; sleep 2",
            "sh",
            "%V%",
        ],
        b"V\na\n",
    );
    let r = records(&output);
    assert_eq!(r[1]["timed_out"], true);
    assert_eq!(r[1]["signal"], 9);
    assert_eq!(r[1]["stdout"]["data"], "begin");
}

#[test]
fn missing_executable_does_not_invent_an_exit_code() {
    let fixture = Fixture::new();
    let output = fixture.run(
        &["-f", "fuzzer", "--cases", "2", "./missing", "%V%"],
        b"V\na\nb\n",
    );
    let r = records(&output);
    for case in &r[1..3] {
        assert_eq!(case["spawned"], false);
        assert!(case["error"].is_object());
        assert!(case["exit_code"].is_null());
    }
}

#[test]
fn mutation_campaign_is_reproducible() {
    let fixture = Fixture::new();
    let args = [
        "-f",
        "fuzzer",
        "--seed",
        "42",
        "--cases",
        "20",
        "/usr/bin/printf",
        "%s|%s",
        "%A%",
        "%B%",
    ];
    let tsv = b"A\tB\nalpha\tbeta\ngamma\tdelta\n";
    let a = records(&fixture.run(&args, tsv));
    let b = records(&fixture.run(&args, tsv));
    assert_eq!(a, b);
    assert!(a.iter().any(|r| {
        r["origin"]
            .as_str()
            .is_some_and(|s| s.starts_with("libafl-"))
    }));
}

#[test]
fn default_policy_does_not_change_fixture() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("original"), b"original").unwrap();
    let output = fixture.run_with_startup_policy(
        &[
            "fuzzer",
            "--cases",
            "1",
            "/bin/sh",
            "-c",
            "printf changed > original",
            "sh",
            "%V%",
        ],
        b"V\nx\n",
        true,
    );
    assert_eq!(fs::read(fixture.0.join("original")).unwrap(), b"original");
    if output.status.success() {
        let r = records(&output);
        assert!(r[1]["exit_code"].as_i64().is_some_and(|n| n != 0));
    } else {
        assert!(output.stdout.is_empty() && !output.stderr.is_empty());
        // Fail closed on a kernel with no usable Landlock. The external
        // suite records the distinction as BLOCKED, not a policy pass.
    }
}
