# MistyVibe

MistyVibe runs command batches and records stdout, stderr, and status for
each command. People and agents can compare or relay the transcript without
merging the streams.

## Inspector

Give MistyVibe one complete foreground command per physical line. It skips
blank lines and comments. Run it without a subcommand:

```sh
printf '%s\n' 'export BUILD_LABEL=fixture' 'printf "%s\n" "$BUILD_LABEL"' | mistyvibe
```

One noninteractive child shell runs the whole batch. It inherits the
starting directory and exported variables. Changes from `cd`, `export`,
and `unset` carry to later lines without changing your terminal.
Use `--no-session` for one fresh shell per line. Those lines still run
in order. `--session` explicitly selects the default.

On Linux, MistyVibe uses the immediate parent’s interpreter when it can
verify a supported system shell: sh, dash, Bash, or Zsh. Otherwise it warns
on process stderr and uses `/bin/sh`. Use `--shell /absolute/path` to
choose explicitly. It doesn’t use `$SHELL` or search `PATH` to choose.

The child doesn’t copy live aliases, functions, key bindings, or history.
Bash starts with `-p`, which suppresses its `BASH_ENV` hook. Zsh starts
with `-f`, which skips user startup files but can still read system zshenv.
The shell may adjust variables such as `PWD` and `SHLVL`.

Inspector writes each command’s output, errors, and status in separate
sections on stdout. Its own warnings go to process stderr. Commands see
EOF on stdin. A nonzero command status is recorded; premature shell
termination stops the remaining batch and makes Inspector exit nonzero.

Keep status-dependent commands on the same line. At the start of a new
line, `$?` may reflect the reporting machinery instead of the previous
command. Avoid background jobs, multiline constructs, and changes to
the session’s control descriptors (3, 8, 9) or `__mv_` variables. Keep
secrets out of commands and transcripts.

### Filesystem restrictions

On a capable Linux host (Landlock ABI 3 or newer), MistyVibe installs its
filesystem restriction before executing default Inspector commands. A native
`ENOSYS` from the ABI query is the only automatic exception: Inspector first
warns on process stderr that MistyVibe's restriction is inactive, then runs the
batch. Other probe or setup failures stop the default run. This does not
change any restrictions imposed by the enclosing environment.

Explicit `-f` or `--force` opts out of MistyVibe's filesystem restriction
without an automatic Landlock warning. It does not change session mode
or make it safe to run untrusted commands. The fuzzer never selects this mode automatically.

See [CONTRIBUTING.md](CONTRIBUTING.md) to build and test from source.

## Command-line fuzzer (Linux MVP)

The fuzzer runs an executable with literal argument vectors built from TSV
seed rows. It does not interpret the template or the values as shell commands.

```sh
mistyvibe fuzzer --seed 42 --cases 2 -- /usr/bin/printf '%%s\n' '%LABEL%' < inputs.tsv
```

```tsv
LABEL
alpha
beta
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

The fuzzer writes JSON Lines to stdout: a run record, a record for each
attempted target execution, and a final summary. Case
records include the exact variables and argv, stdout/stderr bytes, exit code
or signal, timeout and spawn/observation diagnostics. UTF-8 data is emitted
as JSON strings; non-UTF-8 data uses an object with a `hex` field. Output
streams are drained concurrently, with explicit truncation and EOF indicators.
The viewport contains the last nonempty line of complete, untruncated
stdout, or null if there is none. A failed target does not stop the
campaign. Without a coverage backend, the report uses `coverage: null`.

The target receives EOF on stdin; the TSV belongs to the fuzzer. Each command
has its own Linux process group and ordinary descendants are killed when the
deadline is reached. Detached processes and uninterruptible kernel operations
are not guaranteed to be stopped by that deadline.

The fuzzer and its target run under MistyVibe’s Landlock restriction by
default. On a host without Landlock, the default fuzzer stops. To run the
local `printf` fixture there, opt out with `-f` before `fuzzer`:

```sh
mistyvibe -f fuzzer --seed 42 --cases 2 -- /usr/bin/printf '%%s\n' '%LABEL%' < inputs.tsv
```

Run only against authorised targets and disposable resources. The target's own
option parsing and network behaviour are not disabled by argument separation.
Redirect stdout to save the JSON Lines report. The report can contain
sensitive arguments and command output.

The Linux fuzzer uses LibAFL 0.16.1 with default features disabled.

See [TESTING.md](TESTING.md) for regression testing, replay and coverage scoring.

## AI-assisted development

Utu Hopiavuori defines the requirements, reviews changes, and tests releases.
ChatGPT (OpenAI) assisted with design, code, tests, and documentation.

## Name

MistyVibe is inspired by the Finnish word *uduntuntu*, meaning the sensation of the mist, and the concept of vibetesting.

## License

MIT License. See [LICENSE](LICENSE) for details.
