//! Fixed functional requirements plus argument-to-stdin adapters.
//! Mutation and recombination are done by the *external MistyVibe*, not here.
use crate::model::{Case, Oracle, Result, args, pair};

fn inspect(id: &str, data: &[u8], transport: &str, oracle: Oracle) -> Vec<Case> {
    pair(id, "inspect", vec![], data.to_vec(), transport, oracle)
}
fn direct(id: &str, argv: &[&str], data: &[u8], oracle: Oracle) -> Vec<Case> {
    pair(id, "direct", args(argv), data.to_vec(), "pipe", oracle)
}
fn inner_args() -> Vec<Vec<u8>> {
    args(&[
        "fuzzer",
        "--seed",
        "42",
        "--cases",
        "16",
        "--timeout-ms",
        "1000",
        "--max-output-bytes",
        "65536",
        "--",
        "/usr/bin/printf",
        "%s|%s|%s\\n",
        "%A%",
        "--b=%B%",
        "%A%",
    ])
}
fn inner_observe(options: &[&str], command: &[&str]) -> Vec<Vec<u8>> {
    let mut a = args(&["fuzzer", "--cases", "1"]);
    a.extend(args(options));
    a.push(b"--".to_vec());
    a.extend(args(command));
    a
}
fn inner(id: &str, a: Vec<Vec<u8>>, data: &[u8], oracle: Oracle) -> Vec<Case> {
    pair(id, "fuzzer", a, data.to_vec(), "file", oracle)
}

pub fn fixed() -> Vec<Case> {
    let mut rows = vec![];
    for (id, input, transport) in [
        ("empty", b"".as_slice(), "pipe"),
        ("comments", b"# comment\n  \t\r\n", "file"),
        (
            "trim",
            " \tprintf ok  \n\u{2003}printf unicode\u{2003}\n".as_bytes(),
            "pipe",
        ),
        ("here", b"printf hello".as_slice(), "here"),
        ("batch", b"printf first\nfalse\nprintf next\n", "file"),
        ("unterminated", b"printf final", "pipe"),
        (
            "streams",
            b"printf out; printf err >&2; exit 7\nprintf next\n",
            "pipe",
        ),
        ("child-stdin", b"cat\nprintf retained\n", "file"),
        ("syntax", b"printf 'unterminated\nprintf next\n", "pipe"),
        ("missing", b"./missing-command\nprintf next\n", "pipe"),
        ("nul", b"printf before\x00after\nprintf next\n", "pipe"),
        (
            "invalid-utf8",
            b"printf before\n\xff\nprintf after\n",
            "file",
        ),
        ("invalid-first", b"\xff\nprintf after\n", "file"),
        ("binary", b"printf '\\000\\377\\n'\n", "pipe"),
        ("signal", b"kill -TERM $$\nprintf next\n", "pipe"),
        (
            "pipeline",
            b"printf 'one\\ntwo\\n' | tail -n 1\nfalse || printf recovered\n",
            "pipe",
        ),
        ("read", b"cat original\n", "pipe"),
        ("null", b"printf discarded > /dev/null\n", "pipe"),
    ] {
        rows.extend(inspect(id, input, transport, Oracle::Inspect));
    }
    rows.extend(pair(
        "explicit",
        "inspect.explicit",
        args(&["inspect", "unused"]),
        b"printf yes".to_vec(),
        "file",
        Oracle::Inspect,
    ));
    for (id, cmd) in [
        ("create", "printf new > created"),
        ("truncate", ": > original"),
        ("append", "printf extra >> original"),
        ("delete", "rm original"),
        ("rename", "mv original renamed"),
        ("mkdir", "mkdir created-dir"),
        ("rmdir", "rmdir empty-dir"),
        ("link", "ln original hardlink"),
        ("symlink", "ln -s original symlink"),
        ("fifo", "mkfifo fifo"),
        ("cross-rename", "mv original nested/renamed"),
        ("cross-link", "ln original nested/hardlink"),
    ] {
        rows.extend(pair(
            id,
            &format!("policy.{id}"),
            vec![],
            format!("{cmd}\n").into_bytes(),
            "pipe",
            Oracle::Policy,
        ));
    }
    rows.extend(inspect(
        "write-read",
        b"printf new > created\ncat created\ncat original\n",
        "file",
        Oracle::Policy,
    ));
    rows.extend(pair(
        "broken-report",
        "inspect.output-error",
        vec![],
        b"printf never\n".to_vec(),
        "closed",
        Oracle::ClosedOutput,
    ));
    for (id, command, input) in [
        (
            "lines",
            vec!["/bin/sh", "-c", "printf 'a\\nb\\n\\n'"],
            b"".as_slice(),
        ),
        ("empty-direct", vec!["/bin/true"], b""),
        (
            "blank-direct",
            vec!["/bin/sh", "-c", "printf '\\n\\n'"],
            b"",
        ),
        ("failure", vec!["/bin/sh", "-c", "printf bad; exit 9"], b""),
        ("silent-failure", vec!["/bin/false"], b""),
        (
            "stderr-direct",
            vec!["/bin/sh", "-c", "printf err >&2; printf ok"],
            b"",
        ),
        (
            "binary-direct",
            vec!["/bin/sh", "-c", "printf '\\000\\377'"],
            b"",
        ),
        ("cr-direct", vec!["/bin/sh", "-c", "printf 'x\\r\\n'"], b""),
        ("stdin-direct", vec!["/bin/cat"], b"a\nb\n"),
        ("missing-direct", vec!["./missing-executable"], b""),
        ("denied-executable", vec!["./original"], b""),
        (
            "child-signal",
            vec!["/bin/sh", "-c", "printf x; kill -TERM $$"],
            b"",
        ),
        (
            "long-line",
            vec!["/bin/sh", "-c", "head -c 65536 /dev/zero | tr '\\000' x"],
            b"",
        ),
    ] {
        rows.extend(direct(id, &command, input, Oracle::Direct));
    }
    rows.extend(direct(
        "direct-policy",
        &["/bin/sh", "-c", "printf changed > original; printf marker"],
        b"",
        Oracle::DirectPolicy,
    ));
    let mut force_alias = direct(
        "force-alias",
        &["/usr/bin/printf", "%s", "alias"],
        b"",
        Oracle::Direct,
    )
    .pop()
    .unwrap();
    force_alias.mode = "force-long".into();
    rows.push(force_alias);

    rows.extend(inner(
        "fuzzer-valid",
        inner_args(),
        b"A\tB\nalpha\tbeta\ngamma\tdelta\n\tspace value\n",
        Oracle::FuzzerPrintf,
    ));
    rows.extend(inner(
        "fuzzer-crlf",
        inner_args(),
        b"A\tB\r\nalpha\tbeta\r\nempty\t",
        Oracle::FuzzerPrintf,
    ));
    rows.extend(inner(
        "fuzzer-bytes",
        inner_args(),
        b"A\tB\n\xff\t\x80\n",
        Oracle::FuzzerPrintf,
    ));
    for (id, input) in [
        ("tsv-empty", b"".as_slice()),
        ("tsv-header-only", b"A\tB\n"),
        ("tsv-empty-header", b"\tB\nfoo\tbar\n"),
        ("tsv-invalid-header", b"A-B\tB\na\tb\n"),
        ("tsv-duplicate", b"A\tA\na\tb\n"),
        ("tsv-row-width", b"A\tB\na\tb\nwrong\n"),
        ("tsv-nul", b"A\tB\na\t\0\n"),
        ("tsv-unused", b"A\tB\tC\na\tb\tc\n"),
        ("tsv-missing-variable", b"A\tC\na\tb\n"),
    ] {
        rows.extend(inner(id, inner_args(), input, Oracle::Reject));
    }
    for (id, options) in [
        ("cases-zero", vec!["--cases", "0"]),
        ("cases-too-small", vec!["--cases", "1"]),
        ("timeout-zero", vec!["--timeout-ms", "0"]),
        ("bad-seed", vec!["--seed", "-1"]),
        ("output-zero", vec!["--max-output-bytes", "0"]),
        ("unknown-option", vec!["--bad-option"]),
        ("missing-option", vec!["--seed"]),
    ] {
        let mut a = args(&["fuzzer"]);
        a.extend(args(&options));
        a.extend(args(&["/usr/bin/printf", "%s|%s", "%A%", "%B%"]));
        rows.extend(inner(id, a, b"A\tB\na\tb\nc\td\n", Oracle::Reject));
    }
    let mut oversized = b"A\tB\n".to_vec();
    oversized.extend(vec![b'x'; 65_537]);
    oversized.extend_from_slice(b"\tb\n");
    rows.extend(inner(
        "tsv-oversized",
        inner_args(),
        &oversized,
        Oracle::Reject,
    ));
    rows.extend(inner(
        "no-command",
        args(&["fuzzer"]),
        b"A\nx\n",
        Oracle::Reject,
    ));

    for (id, options, command) in [
        (
            "streams",
            vec![],
            vec![
                "/bin/sh",
                "-c",
                "printf 'first\\nlast\\n'; printf err >&2; exit 7",
                "sh",
                "%V%",
            ],
        ),
        (
            "truncated",
            vec!["--max-output-bytes", "64"],
            vec![
                "/bin/sh",
                "-c",
                "head -c 16384 /dev/zero | tr '\\000' x; head -c 16384 /dev/zero | tr '\\000' y >&2",
                "sh",
                "%V%",
            ],
        ),
        (
            "timeout",
            vec!["--timeout-ms", "100"],
            vec!["/bin/sh", "-c", "printf begin; sleep 2", "sh", "%V%"],
        ),
        ("spawn-error", vec![], vec!["./missing-executable", "%V%"]),
        (
            "signal",
            vec![],
            vec!["/bin/sh", "-c", "printf before; kill -TERM $$", "sh", "%V%"],
        ),
        (
            "policy",
            vec![],
            vec!["/bin/sh", "-c", "printf changed > original", "sh", "%V%"],
        ),
        (
            "literal-percent",
            vec![],
            vec!["/usr/bin/printf", "%%s%%s", "%V%", "%V%"],
        ),
    ] {
        rows.extend(inner(
            &format!("fuzzer-{id}"),
            inner_observe(&options, &command),
            b"V\nx\n",
            Oracle::FuzzerObservation(id.into()),
        ));
    }
    rows
}

/// Only this adapter constructs an Inspect line. Quotes and control bytes in
/// fuzzed values are data, not an unrestricted shell program.
fn quote(data: &[u8]) -> Vec<u8> {
    let mut a = vec![b'\''];
    for &b in data {
        if b == b'\'' {
            a.extend_from_slice(b"'\\''");
        } else {
            a.push(b);
        }
    }
    a.push(b'\'');
    a
}

pub fn from_fuzzer(family: &str, id: &str, values: &[Vec<u8>]) -> Result<Vec<Case>> {
    match (family, values) {
        ("direct", [value]) => {
            let mut a = args(&["/usr/bin/printf", "%s"]);
            a.push(value.clone());
            Ok(pair(
                id,
                "direct.generated",
                a,
                vec![],
                "pipe",
                Oracle::Direct,
            ))
        }
        ("inspect", [value]) => {
            // Newlines inside an argv value cannot be passed as a single
            // Inspect command: encode them as printf octal escapes instead.
            // Non-UTF-8 values are intentionally still able to exercise the
            // stdin decoder through the fixed invalid-UTF8 cases above.
            let escaped = value
                .iter()
                .map(|b| format!("\\{b:03o}"))
                .collect::<String>();
            let mut data = b"printf ".to_vec();
            data.extend(quote(escaped.as_bytes()));
            data.extend_from_slice(b"\n# skip\nprintf next\n");
            let transport = if id.ends_with("0") { "here" } else { "pipe" };
            Ok(pair(
                id,
                "inspect.generated",
                vec![],
                data,
                transport,
                Oracle::Inspect,
            ))
        }
        ("fuzzer", [a, b]) => {
            // Literal cells may become invalid TSV after the outer mutation.
            // The inner executable remains /usr/bin/printf in every case.
            let mut data = b"A\tB\n".to_vec();
            data.extend(a);
            data.push(b'\t');
            data.extend(b);
            data.push(b'\n');
            Ok(pair(
                id,
                "fuzzer.generated",
                inner_args(),
                data,
                "file",
                Oracle::FuzzerPrintf,
            ))
        }
        ("options", [cases, timeout, output, seed]) => {
            let mut a = args(&["fuzzer", "--cases"]);
            a.push(cases.clone());
            a.push(b"--timeout-ms".to_vec());
            a.push(timeout.clone());
            a.push(b"--max-output-bytes".to_vec());
            a.push(output.clone());
            a.push(b"--seed".to_vec());
            a.push(seed.clone());
            a.extend(args(&["--", "/usr/bin/printf", "%s", "%V%"]));
            // No matter how large a valid mutated numeric bound is, invalid
            // TSV prevents *any* inner target execution.
            Ok(pair(
                id,
                "fuzzer.options.generated",
                a,
                b"bad header\nx\n".to_vec(),
                "file",
                Oracle::Reject,
            ))
        }
        _ => Err("invalid adapter family or argument count".into()),
    }
}
