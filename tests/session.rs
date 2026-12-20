#![cfg(target_os = "linux")]
// Fixed local fixtures only. No external targets, secrets or user directories.
mod common;

use std::ffi::OsString;
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn run(args: &[&str], input: &[u8], dir: &Path) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mistyvibe"))
        .args(args)
        .current_dir(dir)
        .env("MV_MARKER", "launch with spaces")
        .env("MV_EMPTY", "")
        .env("MV_NATIVE", OsString::from_vec(vec![b'n', 0xff]))
        .env_remove("MV_MISSING")
        .env("SHELL", "/bin/bash")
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

const CHECK_LAUNCH: &str = r#"printf 'START=<%s>|<%s>|<%s>\n' "$MV_MARKER" "${MV_EMPTY-unset}" "${MV_MISSING-unset}"; /bin/sh -c 'printf "NESTED=<%s>\n" "$MV_MARKER"'"#;
const CHECK_NATIVE: &[u8] = b"printf '%s' \"$MV_NATIVE\"\n";
const EXPECT_LAUNCH: &str = "START=<launch with spaces>|<>|<unset>\nNESTED=<launch with spaces>";

#[test]
fn legacy_lines_and_sessions_preserve_launch_data_and_child_stdin() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    let batch = format!("{CHECK_LAUNCH}\nprintf out; printf err >&2; if read -r line; then printf wrong; else printf eof; fi; (exit 7)\nprintf continue\n");
    for args in [
        &["--force", "--no-session"][..],
        &["--force", "--session"],
    ] {
        let o = run(args, batch.as_bytes(), base);
        assert!(o.status.success(), "{:?}", o.stderr);
        let s = String::from_utf8_lossy(&o.stdout);
        assert!(s.contains(EXPECT_LAUNCH), "{s}");
        assert!(s.contains("--- stdout ---\nouteof\n--- stderr ---\nerr\n--- exit status: 7"), "{s}");
        assert!(s.contains("--- stdout ---\ncontinue\n"), "{s}");
        let o = run(args, CHECK_NATIVE, base);
        assert!(o.stdout.windows(2).any(|w| w == [b'n', 0xff]));
    }
}

#[test]
fn shell_choice_ignores_shell_preference() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    let batch = b"printf 'ZSH=<%s> BASH=<%s>' \"${ZSH_VERSION:+yes}\" \"${BASH_VERSION:+yes}\"\n";
    for (shell, expect) in [
        ("/bin/sh", "ZSH=<> BASH=<>"),
        ("/bin/bash", "ZSH=<> BASH=<yes>"),
        ("/bin/zsh", "ZSH=<yes> BASH=<>"),
    ] {
        if !Path::new(shell).exists() {
            eprintln!("optional shell missing: {shell}");
            continue;
        }
        for args in [
            &["--force", "--shell", shell][..],
            &["--force", "--shell", shell, "--session"],
        ] {
            let o = run(args, batch, base);
            assert!(o.status.success(), "{shell}: {:?}", o.stderr);
            assert!(String::from_utf8_lossy(&o.stdout).contains(expect));
        }
    }
    let missing = run(&["--force", "--shell", "/not-installed/misty/sh"], batch, base);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("requested shell"));
}

#[test]
fn cwd_exports_unset_and_failure_are_batch_local() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    let batch = b"export MV_MARKER='changed marker'; cd src\nprintf 'STATE=<%s>|<%s>' \"$MV_MARKER\" \"${PWD##*/}\"\nunset MV_MARKER\nfalse\nprintf 'UNSET=<%s>' \"${MV_MARKER-missing}\"\n";
    let independent = run(&["--force", "--no-session"], batch, base);
    let s = String::from_utf8_lossy(&independent.stdout);
    assert!(s.contains(&format!("--- stdout ---\nSTATE=<launch with spaces>|<{}>", base.file_name().unwrap().to_string_lossy())), "{s}");
    assert!(s.contains("--- stdout ---\nUNSET=<launch with spaces>"), "{s}");
    let session = run(&["--force", "--session"], batch, base);
    let s = String::from_utf8_lossy(&session.stdout);
    assert!(session.status.success());
    assert!(s.contains("--- stdout ---\nSTATE=<changed marker>|<src>"), "{s}");
    assert!(s.contains("=== false ===\n--- stdout ---\n\n--- stderr ---\n\n--- exit status: 1"), "{s}");
    assert!(s.contains("--- stdout ---\nUNSET=<missing>"), "{s}");
    let check = b"cd src\nsha256sum ../Cargo.toml\n";
    let independent = run(&["--force", "--no-session"], check, base);
    let s = String::from_utf8_lossy(&independent.stdout);
    assert!(s.contains("No such file or directory"), "{s}");
    let session = run(&["--force", "--session"], check, base);
    let s = String::from_utf8_lossy(&session.stdout);
    assert!(s.contains("  ../Cargo.toml\n"), "{s}");
    let fresh = run(&["--force", "--session"], CHECK_LAUNCH.as_bytes(), base);
    assert!(String::from_utf8_lossy(&fresh.stdout).contains(EXPECT_LAUNCH));
}

#[test]
fn session_termination_and_incomplete_line_are_not_silent() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    let args = ["--force", "--session"];
    let result = run(&args, b"printf before; exit 7\nprintf should-not-run\n", base);
    let s = String::from_utf8_lossy(&result.stdout);
    assert!(!result.status.success());
    assert!(s.contains("--- stdout ---\nbefore"));
    assert!(s.contains("exit status: 7"));
    assert!(!s.contains("should-not-run"));
    let result = run(&args, b"kill -TERM \"$$\"\nprintf should-not-run\n", base);
    let s = String::from_utf8_lossy(&result.stdout);
    assert!(!result.status.success());
    assert!(s.contains("signal: 15") && !s.contains("should-not-run"), "{s}");
    let result = run(&args, b"printf 'unfinished", base);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("session terminated"));
    let result = run(&args, b"printf unfinished \\", base);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("trailing continuation"));
}

#[test]
fn default_session_keeps_liveness_and_only_warns_on_native_enosys() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(base).unwrap();
    let dir = base.join(format!("local-session-restriction-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let batch = format!("{CHECK_LAUNCH}\nprintf made > fixture\nprintf continued\n");
    let o = run(&["--shell", "/bin/sh"], batch.as_bytes(), &dir);
    if common::landlock_query_is_enosys() {
        assert!(o.status.success());
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.starts_with("WARNING: Landlock is unavailable"), "{err}");
        assert!(err.contains("filesystem restrictions are inactive"), "{err}");
        assert_eq!(std::fs::read(dir.join("fixture")).unwrap(), b"made");
        std::fs::remove_file(dir.join("fixture")).unwrap();
        let reference = run(&["-f", "--shell", "/bin/sh"], batch.as_bytes(), &dir);
        assert!(reference.status.success());
        assert!(reference.stderr.is_empty());
        assert_eq!(o.stdout, reference.stdout);
        assert_eq!(std::fs::read(dir.join("fixture")).unwrap(), b"made");
        std::fs::remove_file(dir.join("fixture")).unwrap();
    } else {
        assert!(!dir.join("fixture").exists());
        if o.status.success() {
            let s = String::from_utf8_lossy(&o.stdout);
            assert!(s.contains("Permission denied"), "{s}");
            assert!(o.stderr.is_empty());
        } else {
            assert!(o.stdout.is_empty(), "unexpected failure after executing fixture");
            assert!(!o.stderr.is_empty(), "expected native diagnostics");
        }
    }
    if o.status.success() {
        let s = String::from_utf8_lossy(&o.stdout);
        assert!(s.contains(EXPECT_LAUNCH), "{s}");
        assert!(s.contains("--- stdout ---\ncontinued"), "{s}");
    }
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn default_persists_and_fallback_stays_off_report() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let batch = b"export MV_DEFAULT=kept\nprintf '%s' \"${MV_DEFAULT-missing}\"\n";
    let out = run(&["-f"], batch, dir);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("--- stdout ---\nkept"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("using /bin/sh"));
    let separate = run(&["-f", "--no-session"], batch, dir);
    assert!(separate.status.success());
    assert!(String::from_utf8_lossy(&separate.stdout).contains("--- stdout ---\nmissing"));
    let override_ = run(&["-f", "--shell", "/bin/sh"], batch, dir);
    assert_eq!(out.stdout, override_.stdout);
    assert!(override_.stderr.is_empty());
}

#[test]
fn verified_bash_launcher_direct_and_piped() {
    let bash = "/bin/bash";
    if !Path::new(bash).exists() { return; }
    for script in [
        r#""$1" -f <<< 'printf "SHELL_IN_CHILD=%s" "${BASH_VERSION:+bash}"'; exit $?"#,
        r#"printf '%s\n' 'printf "SHELL_IN_CHILD=%s" "${BASH_VERSION:+bash}"' | "$1" -f; exit $?"#,
    ] {
        let o = Command::new(bash).args(["--noprofile", "--norc", "-c", script,
             "test-parent", env!("CARGO_BIN_EXE_mistyvibe")])
            .env("SHELL", "/not-the-launching-shell").output().unwrap();
        assert!(o.status.success(), "{:?}", o.stderr);
        assert!(o.stderr.is_empty(), "{:?}", o.stderr);
        assert!(String::from_utf8_lossy(&o.stdout).contains("--- stdout ---\nSHELL_IN_CHILD=bash"));
    }
}
