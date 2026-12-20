# MistyVibe 0.3.0

Run `mistyvibe < batch.sh` to record a batch. One child shell now runs
the whole batch, so `cd`, `export`, and `unset` carry to later lines.
MistyVibe still reports each command’s stdout, stderr, and status separately.

On Linux, Inspector uses the verified launcher shell when it recognizes it.
Otherwise it warns on stderr and uses `/bin/sh`. Use `--shell /absolute/path`
to choose the interpreter or `--no-session` to run each line in a fresh shell.

If the Landlock ABI query returns `ENOSYS`, Inspector warns on stderr
before running without its filesystem restriction. Other setup failures
stop execution. Fuzzer policy and JSON Lines output are unchanged.

Remove the old `inspect` subcommand from scripts. Earlier ChatGPT skill
examples and the legacy external test harness can still assume the old CLI.
