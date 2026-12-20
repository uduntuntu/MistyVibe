//! Integration tests through the actual executable. No network or external fixtures.
mod common;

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
            "mistyvibe-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn run(&self, args: &[&str], input: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mistyvibe"))
            .args(args)
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A fail-closed startup may exit before reading the batch.
        match child.stdin.take().unwrap().write_all(input) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
            Err(error) => panic!("write Inspector fixture input: {error}"),
        }
        child.wait_with_output().unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn inspect_batch_reports_streams_and_child_status() {
    let f = Fixture::new();
    let result = f.run(
        &["-f", "--no-session"],
        b"# skip\n\nprintf out; printf err >&2; exit 7\nprintf next\n",
    );
    assert!(result.status.success());
    assert_eq!(
        result.stdout,
        b"=== printf out; printf err >&2; exit 7 ===\n--- stdout ---\nout\n--- stderr ---\nerr\n--- exit status: 7 ---\n\n=== printf next ===\n--- stdout ---\nnext\n--- stderr ---\n\n--- exit status: 0 ---\n\n"
    );
}

#[test]
fn explicit_inspect_accepts_unterminated_line() {
    let f = Fixture::new();
    let result = f.run(&["--force"], b"printf yes");
    assert!(result.status.success());
    assert!(result.stdout.ends_with(b"--- exit status: 0 ---\n\n"));
    assert!(result.stdout.windows(3).any(|s| s == b"yes"));
}

#[test]
fn removed_direct_is_usage_error() {
    let f = Fixture::new();
    for args in [
        ["/bin/sh", "-c", "printf spawned > marker"].as_slice(),
        &["-f", "/bin/sh", "-c", "printf spawned > marker"],
    ] {
        let result = f.run(args, b"");
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("usage: mistyvibe"));
        assert!(!f.0.join("marker").exists());
    }
}

#[test]
fn inspect_does_not_feed_batch_to_child_stdin() {
    let f = Fixture::new();
    let result = f.run(&["-f"], b"cat\nprintf next\n");
    assert!(result.status.success());
    assert!(
        result
            .stdout
            .starts_with(b"=== cat ===\n--- stdout ---\n\n--- stderr ---")
    );
    assert!(result.stdout.windows(4).any(|s| s == b"next"));
}

#[test]
fn force_can_write_fixture() {
    let f = Fixture::new();
    let result = f.run(&["-f"], b"printf created > fixture\n");
    assert!(result.status.success());
    assert_eq!(fs::read(f.0.join("fixture")).unwrap(), b"created");
}

#[test]
fn default_policy_requires_guard_or_native_enosys_with_warning() {
    let f = Fixture::new();
    let fixture = f.0.join("fixture");
    let new = f.0.join("new");
    fs::write(&fixture, b"original").unwrap();
    let batch = b"printf changed > fixture\nprintf created > new\n";
    let result = f.run(&["--shell", "/bin/sh"], batch);
    if common::landlock_query_is_enosys() {
        assert!(result.status.success());
        let err = String::from_utf8_lossy(&result.stderr);
        assert!(err.starts_with("WARNING: Landlock is unavailable"), "{err}");
        assert!(err.contains("filesystem restrictions are inactive"), "{err}");
        assert_eq!(fs::read(&fixture).unwrap(), b"changed");
        assert_eq!(fs::read(&new).unwrap(), b"created");

        // Restore the exact set of fixture names and contents, in the same directory.
        fs::write(&fixture, b"original").unwrap();
        fs::remove_file(&new).unwrap();
        let explicit = f.run(&["-f", "--shell", "/bin/sh"], batch);
        assert!(explicit.status.success());
        assert!(explicit.stderr.is_empty());
        assert_eq!(explicit.stdout, result.stdout);
        assert_eq!(fs::read(&fixture).unwrap(), b"changed");
        assert_eq!(fs::read(&new).unwrap(), b"created");
    } else {
        assert_eq!(fs::read(&fixture).unwrap(), b"original");
        assert!(!new.exists());
        if result.status.success() {
            assert!(result.stderr.is_empty());
            let output = String::from_utf8_lossy(&result.stdout);
            assert!(output.contains("exit status: 2"), "{output}");
            assert_eq!(output.matches("===\n--- stdout ---").count(), 2);
        } else {
            // Gate failure establishes no execution, not live write denial.
            assert!(result.stdout.is_empty());
            assert!(!result.stderr.is_empty());
        }
    }
}

#[test]
fn invalid_utf8_is_reported() {
    let f = Fixture::new();
    let result = f.run(&["-f"], b"printf before\n\xff\nprintf after\n");
    assert!(!result.status.success());
    assert!(result.stdout.starts_with(b"=== printf before ==="));
    assert!(!result.stdout.windows(12).any(|s| s == b"printf after"));
    assert!(!result.stderr.is_empty());
}

#[test]
fn unknown_mode_is_rejected_before_batch_execution() {
    let f = Fixture::new();
    for unknown in ["inspect", "unrecognized"] {
        let output = f.run(&["--session", unknown, "-f"], b"printf bad > fixture\n");
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("usage: mistyvibe"));
        assert!(!f.0.join("fixture").exists());
    }
}

#[test]
fn inspector_options_work_with_force_on_either_side() {
    let f = Fixture::new();
    let batch = b"export MV_PREVIEW3=ok\nprintf '%s' \"$MV_PREVIEW3\"\n";
    let before = f.run(&["-f", "--session", "--shell", "/bin/sh"], batch);
    let after = f.run(&["--shell", "/bin/sh", "--session", "--force"], batch);
    assert!(before.status.success() && after.status.success());
    assert_eq!(before.stdout, after.stdout);
    assert!(String::from_utf8_lossy(&after.stdout).contains("--- stdout ---\nok"));
}

#[test]
fn session_options_do_not_dispatch_fuzzer() {
    let f = Fixture::new();
    for option in ["--session", "--no-session"] {
        let o = f.run(&["-f", option, "fuzzer"], b"printf bad > fixture\n");
        assert!(!o.status.success());
        assert!(o.stdout.is_empty());
        assert!(String::from_utf8_lossy(&o.stderr).contains("usage: mistyvibe"));
        assert!(!f.0.join("fixture").exists());
    }
}
