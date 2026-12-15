# MistyVibe

Functionality-driven software testing.

## Overview

MistyVibe is an experimental software testing project intended to explore reproducible, resource-driven and privacy-conscious testing methodologies.

The project focuses on evaluating actual software functionality rather than specific implementation details, programming languages or command-line interfaces.

MistyVibe is intended to be implemented in Rust.

## Engineering principles

- **Functionality first:** Evaluate software behaviour and independently verify outcomes.
- **Resource-driven testing:** Establish resources required by operations instead of collecting unnecessary system information.
- **Explicit prerequisites:** Execute dependent operations only when their requirements are satisfied.
- **Data minimisation:** Collect and retain only information necessary for the intended operation.
- **Privacy by design:** Handle sensitive runtime data and diagnostic output through explicit policies.
- **Reproducibility:** Make test conditions, executed operations and results traceable.
- **Controlled comparisons:** Evaluate different software implementations or builds under equivalent conditions.
- **Minimal side effects:** Avoid unnecessary changes to the tested environment.
- **Incremental development:** Establish requirements through practical experimentation before introducing abstractions.

## Development objectives

The project will explore:

- Resource discovery and selection.
- Testing multiple executable variants.
- Functional test scenarios.
- Explicit prerequisite and failure handling.
- Independent result verification.
- Sensitive runtime state management.
- Privacy-conscious diagnostic reporting.

## Inspector

Run the Inspector by supplying commands on stdin, with or without the explicit
`inspect` argument:

```sh
mistyvibe inspect < batch.sh
printf '%s\n' 'uname -a' | mistyvibe
```

Each nonblank, noncomment line is executed separately by `/bin/sh -c`; the
child receives EOF on stdin. The report retains stdout, stderr and the native
exit status, without a fuzzer deadline or output limit. An unrecognized mode
is a usage error. Use leading `-f` or
`--force` to explicitly bypass MistyVibe's default filesystem restrictions.

## Command-line fuzzer (Linux MVP)

The fuzzer runs an executable with literal argument vectors built from TSV
seed rows. It does not interpret the template or the values as shell commands.
The target can be implemented in any language.

```sh
mistyvibe fuzzer --seed 42 --cases 20 curl -X '%METHOD%' -o /dev/null '%URL%' < inputs.tsv
```

```tsv
METHOD	URL
GET	http://localhost:8080/
POST	http://localhost:8080/
GET	invalid-url
```

The first row contains unique case-sensitive variable names
(`[A-Za-z_][A-Za-z0-9_]*`). All subsequent rows must have the same number
of tab-separated values, including empty fields. LF and CRLF are accepted;
TSV quoting is not interpreted. The complete input and template are validated
before any target starts. Every header variable must occur in the template.
Placeholders may occupy a whole argument or part of one (e.g. `--url=%URL%`),
and may be repeated. `%%` emits a literal percent; for example `%%s%%s`
passes `%s%s` to printf. The executable itself is fixed.

Options precede the executable; `--` ends fuzzer option processing.

| Option | Default | Meaning |
| --- | ---: | --- |
| `--seed N` | 0 | Seed for LibAFL's deterministic random generator |
| `--cases N` | 100 | Maximum total executions, including every TSV row |
| `--timeout-ms N` | 5000 | Deadline per target execution |
| `--max-output-bytes N` | 1048576 | Retained bytes per stdout/stderr stream |

Use `--cases` equal to the number of seed rows to run only the seed corpus.
A smaller limit is rejected before any target runs. Mutations select and
recombine TSV cells, exercise empty, long and unusual arguments, and use
LibAFL bit flip, random byte, deletion and insertion mutators. The generator
does not alter argument boundaries. Linux argv cannot contain NUL; seed
values containing it are rejected and generated NUL bytes are removed.
Other bytes are preserved. The per-value bound is 65536 bytes.
Repeated seed rows are executed; duplicate generated rows are skipped.
A bounded number of mutation attempts may yield fewer distinct cases than
the requested limit. The same seed, TSV, limits and locked MistyVibe build
generate the same argument vectors independently of target outcomes.

One JSON Lines stream is written to stdout: an initial run record, a case
record for every attempt to execute a target, and a final summary. Case
records include the exact variables and argv, stdout/stderr bytes, exit code
or signal, timeout and spawn/observation diagnostics. UTF-8 data is emitted
as JSON strings; non-UTF-8 data uses an object with a `hex` field. Output
streams are drained concurrently, with explicit truncation and EOF indicators.
A complete, untruncated stdout also yields its last nonempty line, using
the same byte-line indexing as the public `viewport()` helper. The Inspector
indexes that line during capture and borrows it from the retained bytes.
An empty or incomplete viewport is null. A failed target
does not abort the campaign; its status remains an observation. A missing
coverage backend is represented by `coverage: null`.

The target receives EOF on stdin; the TSV belongs to the fuzzer. Each command
has its own Linux process group and ordinary descendants are killed when the
deadline is reached. Detached processes and uninterruptible kernel operations
are not guaranteed to be stopped by that deadline.

MistyVibe's existing Landlock policy applies to the fuzzer and its target
processes. It is not a general isolation sandbox. The existing leading
`-f` / `--force` override is explicit, never automatically selected:

```sh
mistyvibe -f fuzzer --cases 20 curl -X '%METHOD%' -o /dev/null '%URL%' < inputs.tsv
```

Run only against authorised targets and disposable resources. The target's own
option parsing and network behaviour are not disabled by argument separation.
The fuzzer creates no output files by itself; redirect its JSON Lines output
if desired. This gives the caller control of retention and potentially
sensitive output. Coverage feedback and function scoring remain a separate
implementation step; this MVP records no invented coverage measurements.

The Linux implementation uses LibAFL 0.16.1's standalone mutators with
default features disabled. LibAFL requires Rust 1.93.1 or later (transitive
locked dependencies may require newer versions). The Inspector executes both
batch shell commands and the fuzzer's literal argument vectors. On Linux,
both modes share process handling and concurrent pipe observation; their
execution limits and report formats remain distinct. The Fuzzer controls
test data, mutation and JSON Lines reporting.

See [TESTING.md](TESTING.md) for regression testing, replay and coverage scoring.

## Development status

MistyVibe is currently in its initial design phase.

Architecture, interfaces and implementation details will evolve through practical testing and demonstrated requirements.

## AI-assisted development

MistyVibe is developed using AI-assisted engineering.

ChatGPT (OpenAI) contributes to architectural discussions,
implementation proposals, code generation, documentation
and technical analysis.

The project maintainer defines the requirements, makes
architectural decisions, reviews generated code and
validates functionality through practical testing.

AI-generated contributions are subject to the same
review and verification requirements as human-written code.

## Name

MistyVibe is inspired by the Finnish word *uduntuntu*, meaning the sensation of the mist, and the concept of vibetesting.

## License

MIT License. See [LICENSE](LICENSE) for details.
