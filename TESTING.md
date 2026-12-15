# MistyVibe functionality-driven tests

This suite exercises the Inspector, Fuzzer and public viewport API. The
standalone Rust harness uses a separate MistyVibe installation for fuzzing.
The target needs no source changes for coverage instrumentation.

## Prerequisites

- A Linux development environment, preferably with Landlock ABI >= 3.
- Rust/Cargo and the Rust toolchain's matching LLVM tools:
  `rustup component add llvm-tools-preview`.
- A **separate, normal (non-coverage) MistyVibe installation** containing
  the Fuzzer MVP. The executable must not be the instrumented build being tested.
- Unpack the supplied `fuzzer-inputs.zip` outside the target checkout (or keep it
  in an explicitly chosen fixture directory). Five TSV seed files are used:
  inspect, fuzzer, inspect-feedback, fuzzer-feedback and options-feedback.
  No Python or shell mutation generator is required.

## Run

From the target repository:

```sh
cargo test --locked

# First build the standalone Rust harness (not the target).
cargo build --locked --release --manifest-path tests/external/Cargo.toml

# Resolve the separate installation before starting the coverage build.
FUZZER="$(command -v mistyvibe)"
INPUTS="/absolute/path/to/unpacked/fuzzer-inputs"
SUITE="$PWD/tests/external/target/release/mistyvibe-external-suite"

"$SUITE" run "$PWD" "$FUZZER" "$INPUTS" "$PWD/target/suite-baseline"
```

All output directories must be new. The harness builds the target with
`-C instrument-coverage` under `target/mv-suite-coverage`, separately from
the external fuzzer installation and ordinary builds. The suite does not
install or modify that external fuzzer. Cargo dependencies are locked.

The external driver invokes the real command:
```sh
"$FUZZER" -f fuzzer --seed 42 --cases 12 --timeout-ms 30000 -- \
    "$SUITE" adapter ... '%VALUE%' < inspect.tsv
```
(The adapter's fixed arguments and absolute paths are supplied by the Rust
harness; inspect the saved campaign argv. The adapter is not another fuzzer.)
The outer MistyVibe must use explicit force mode so the adapter can create
case-local measurement files and so the target's own default mode can apply
its own policy. Target default and target force are **separate** executions.
The adapter receives only data; it maps these data values to fixed safe
command, stdin and TSV templates. Inspect data is safely represented using
octal escapes. Generated values never become arbitrary shell fragments.
The actual mutation and recombination engine is the installed MistyVibe.

## Cases and independent verification

- Inspector: implicit and explicit inspect, all three stdin
  transports, comments, whitespace, EOF/no trailing newline, invalid UTF-8,
  NUL, binary streams, child status and signals, failed spawn, null child
  stdin and closed output. `/bin/sh` is used as an independent reference,
  with its own fixture directory.
- The removed Direct CLI is rejected without spawning the named command.
  The public viewport API is tested independently, including short reads,
  binary data, trailing blank lines, long lines and read errors.
- Policy: reads, /dev/null, creation/truncation/append/removal, directories,
  links, FIFO, cross-directory changes, actual fixture contents. No
  production data or privileged device-node/network tests.
- Fuzzer: two-variable templates, embedded/repeated substitutions,
  validation before execution, missing/duplicate/unused variables, TSV line
  width, empty values, CRLF, raw bytes, options, exact argv and result JSON,
  all seed rows, duplicate generated inputs, deterministic campaigns,
  separate stdout/stderr, exact child exit or signal, spawn errors,
  output limits, viewport and timeout. The independent A/B oracle predicts
  byte output from the reported argument vector and separately validates
  the original seed rows and argument construction; it does not call
  MistyVibe's parser, renderer, mutator or viewport to predict expected data.
- The standalone runner also executes each discoverable unit and integration
  test separately; the new `tests/fuzzer.rs` tests are ordinary Cargo
  integration tests. No existing unit tests are presumed to exist.
- Coverage feedback: after the fixed cases and two external fuzzer
  campaigns, the measured union is examined for unhit source regions in
  inspect, mutation and fuzzer dispatch/config code. If gaps exist, the
  matching feedback TSV is sent to the **external MistyVibe** with a
  different seed. Option feedback mutates numeric options with deliberately
  invalid target TSV so even very large valid bounds cannot cause an inner
  execution; a separate case tests an absent option value. An explicit,
  process-name-guarded self-signal test targets outer reexec status handling,
  if main has unhit regions. This is finite heuristic feedback, not a fully
  integrated coverage-guided LibAFL stage.

## Evidence and scores

Each target execution has a unique directory in `OUT/external/`: the frozen
case description (raw byte arrays), exact stdin, argv, native stdout, stderr,
return code/signal/timeout, independent reference outputs, fixture snapshots,
oracle verdict, individual raw LLVM profiles, merged profile and project-source LLVM
JSON export (raw profiles and argv preserve reconstructibility of the full export). Campaign outputs include the outer fuzzer's JSON Lines and the
mapping of outer cases to paired target executions. Output directories may
contain FIFO/symlink fixtures; archive regular evidence files only.

The coverage build additionally links a tiny **Rust** profile-file adapter
(`tests/external/profile_sink.rs`). It passes two already-open, test-owned
profile descriptors for the target parent and its Landlock self-reexec.
It neither edits application source nor alters Landlock rules. The
restricted process marks its descriptor close-on-exec before launching
external commands. This is necessary because a restricted MistyVibe
normally cannot open a new LLVM profile file at exit. A missing profile
placeholder is never scored as a measured zero. Unexpected profile counts,
LLVM warnings and failed exports are retained and labelled incomplete.
The test-only adapter must be verified on a Landlock-capable kernel.
Unit/integration binaries are measured separately; the default CLI
integration tests use the same two target-profile descriptors. Exact
instrumented executables and test objects are copied into
`OUT/build/objects/` before subsequent builds can replace them.

- `function-scores.json` and `function-scores.tsv`: one observed function
  entry = one external point; source definition extents group
  monomorphizations, closures retain separate records. The test case
  count and distinct functional operation count accompany each score.
  Unit and integration counts are distinct. Blank/JSON null is missing
  measurement; counts with incomplete cases are lower bounds.
- `quality.json`: oracle verdict, new observed regions and function/operation
  contexts in the recorded execution order; novelty is not by itself quality.
- `region-counts.json`: measured external internal-region counts.
- `external-aggregate/report.stdout`: LLVM coverage summary over measured
  external cases only. All production src files are selected, not the
  unrelated instrumented dependency sources.
- Exact duplicate logical cases in a campaign are retained but are not scored
  again. No technically repeated discovery/replay runs contribute to the
  baseline external score.

Landlock ABI unavailable => default cases must fail closed; this is reported
as BLOCKED, never as success of restricted command execution. A successful
probe with later policy failure is a test failure. A deliberately signalled
process may die before emitting profiling data; its measurement is recorded
as partial or missing.
Actual test failures take exit code 1; environment blocks or unexpected
incomplete profiles take exit code 2; 0 means the observed test suite
completed with no unexpected incompleteness.
Ordinary CLI fuzzing cannot reliably exercise every kernel/IO fault path on
one kernel. Non-Linux conditional implementations are not part of this
Linux campaign.

## Refactor verification

To migrate the original corpus from revision `fb81e61`, retain the original
file unchanged and filter only the two removed Direct oracle variants, in
their original order (one-time migration using jq):

```sh
jq 'map(select(.oracle != "Direct" and .oracle != "DirectPolicy"))' \
  original-corpus.json > stage1-corpus.json
```

Replay `stage1-corpus.json` on the Stage 1 revision first, and retain the
result directory as the baseline. This migration removes the Direct policy
and generated cases as well as the fixed Direct cases; it leaves the
Inspector, Fuzzer, policy and self-signal cases unchanged. The Direct seed
file is no longer used. Keep the remaining seed TSVs, case definitions,
oracles and scoring implementation unchanged for later comparisons.

Run the exact same frozen corpus, independent of future fuzzer changes:

```sh
"$SUITE" replay "$PWD" "$PWD/target/suite-baseline/corpus.json" "$PWD/target/suite-after"
"$SUITE" compare "$PWD/target/suite-baseline" "$PWD/target/suite-after" "$PWD/target/suite-compare.json"
```

Retain both output directories. Only replay trusted corpora: they contain
executable argument vectors and command data. The comparator checks
identical corpus/environment and raw behavioural outputs, and reports
observed function call deltas where source file/definition labels match
uniquely. This matching is heuristic across refactors; inspect moved,
renamed, split and merged functions manually. A high invocation count is
not itself a refactoring recommendation.
