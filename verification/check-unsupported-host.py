#!/usr/bin/env python3
"""HQ fixture runner. Run only on an approved ENOSYS host with a verified binary."""

import hashlib
import pathlib
import select
import subprocess
import sys
import tempfile
import time
import os

BATCH = b"touch file\necho alpha > file\necho beta >> file\necho gamma > file\n"
CWD_BATCH = b"cd inner\npwd -P\nsha256sum probe.txt\n"
WARN = b"WARNING: Landlock is unavailable"


def prove_report(output, batch):
    commands = batch.decode("ascii").splitlines()
    headings = [ln for ln in output.splitlines() if ln.startswith(b"=== ")]
    assert headings == [f"=== {cmd} ===".encode() for cmd in commands], output
    statuses = [ln for ln in output.splitlines() if ln.startswith(b"--- exit status:")]
    assert statuses == [b"--- exit status: 0 ---"] * len(commands), output


def run_warned(exe, directory):
    # Withhold the batch until the warning appears. This also establishes
    # warning-before-input independently of timestamp ordering across streams.
    with subprocess.Popen([exe, "--shell", "/bin/sh"], cwd=directory, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        warning = b""
        deadline = time.monotonic() + 10
        try:
            while b"\n" not in warning and len(warning) < 4096:
                remaining = deadline - time.monotonic()
                assert remaining > 0 and select.select([proc.stderr], [], [], remaining)[0], warning
                part = os.read(proc.stderr.fileno(), 4096)
                assert part, warning
                warning += part
            assert warning.startswith(WARN) and b"filesystem restrictions are inactive" in warning, warning
            assert b"os error 38" in warning, warning
            stdout, stderr = proc.communicate(BATCH, timeout=15)
        except BaseException:
            proc.kill()
            proc.communicate()
            raise
        return subprocess.CompletedProcess([exe], proc.returncode, stdout, warning + stderr)


def run(exe, flags, batch, directory):
    return subprocess.run([exe, *flags], input=batch, cwd=directory, capture_output=True, timeout=15)


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python3 verification/check-unsupported-host.py /path/to/verified/mistyvibe")
    exe = pathlib.Path(sys.argv[1]).resolve(strict=True)
    identity = subprocess.run([exe, "--version"], check=True, capture_output=True, timeout=15)
    assert identity.stdout == b"mistyvibe 0.3.0-preview4\n", identity.stdout
    print(identity.stdout.decode().strip())
    print("binary sha256:", hashlib.sha256(exe.read_bytes()).hexdigest())
    parent = pathlib.Path.cwd()
    with tempfile.TemporaryDirectory(prefix="mistyvibe-hq-fixture-") as directory:
        root = pathlib.Path(directory).resolve()
        target = root / "file"
        assert not target.exists()
        default = run_warned(exe, root)
        assert default.returncode == 0, default
        prove_report(default.stdout, BATCH)
        default_bytes = target.read_bytes()
        assert default_bytes == b"gamma\n", default_bytes
        target.unlink()
        assert not target.exists()

        explicit = run(exe, ["-f", "--shell", "/bin/sh"], BATCH, root)
        assert explicit.returncode == 0 and explicit.stderr == b"", explicit
        prove_report(explicit.stdout, BATCH)
        explicit_bytes = target.read_bytes()
        assert explicit_bytes == b"gamma\n", explicit_bytes
        assert default.stdout == explicit.stdout
        print("warning arrived before input:", default.stderr.decode().strip())
        print("default process status:", default.returncode)
        print("explicit -f process status:", explicit.returncode)
        print("the two stdout reports match byte for byte:")
        print(default.stdout.decode(), end="")
        print("final bytes in both runs:", default_bytes.hex())
        target.unlink()

        inner = root / "inner"
        inner.mkdir()
        (root / "probe.txt").write_bytes(b"outer\n")
        (inner / "probe.txt").write_bytes(b"inner\n")
        for flags, location, content in (
            (["-f", "--no-session", "--shell", "/bin/sh"], root, b"outer\n"),
            (["-f", "--shell", "/bin/sh"], inner, b"inner\n"),
        ):
            done = run(exe, flags, CWD_BATCH, root)
            assert done.returncode == 0 and not done.stderr, done
            prove_report(done.stdout, CWD_BATCH)
            assert os.fsencode(location) + b"\n" in done.stdout, done
            assert hashlib.sha256(content).hexdigest().encode() + b"  probe.txt\n" in done.stdout, done
            print("cwd comparison:", " ".join(flags), "process status", done.returncode)
            print(done.stdout.decode(), end="")
            assert pathlib.Path.cwd() == parent
        print("invoking process cwd unchanged after both batches:", parent)
    print("Landlock-capable kernel enforcement: not evaluated by this runner")


if __name__ == "__main__":
    main()
