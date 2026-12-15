//! Integration tests through the actual executable. No network or external fixtures.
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
        child.stdin.take().unwrap().write_all(input).unwrap();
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
        &["-f"],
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
    let result = f.run(&["--force", "inspect"], b"printf yes");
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
fn default_policy_denies_mutation_or_fails_closed() {
    let f = Fixture::new();
    fs::write(f.0.join("fixture"), b"original").unwrap();
    let result = f.run(&[], b"printf changed > fixture\nprintf created > new\n");
    assert_eq!(fs::read(f.0.join("fixture")).unwrap(), b"original");
    assert!(!f.0.join("new").exists());
    if result.status.success() {
        let output = String::from_utf8_lossy(&result.stdout);
        assert!(output.contains("exit status: 2"), "{output}");
        assert_eq!(output.matches("===\n--- stdout ---").count(), 2);
    } else {
        // This verifies fail-closed behaviour, not successful Landlock operation.
        assert!(result.stdout.is_empty());
        assert!(!result.stderr.is_empty());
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
