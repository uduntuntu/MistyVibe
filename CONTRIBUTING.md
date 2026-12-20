# Contributing to MistyVibe

Use the repository root and keep `Cargo.lock` with the source. These steps were tested on Linux AMD64 with Rust and Cargo 1.93.1.

```sh
cargo test --locked
cargo build --release --locked
target/release/mistyvibe --version
```

Check the binary you built, rather than whichever `mistyvibe` is on your PATH:

```sh
printf '%s\n' 'export BUILD_LABEL=fixture' 'printf "%s\n" "$BUILD_LABEL"' |
  target/release/mistyvibe --shell /bin/sh
```

The second command’s stdout should contain `fixture`. The report should show status 0 for both commands. If the Landlock ABI query returns `ENOSYS`, Inspector warns on process stderr before it runs; that outcome does not prove filesystem enforcement.

Use disposable fixtures and synthetic values in tests. For a regression report, include the exact MistyVibe version, invocation, expected result, and observed stdout, stderr, and status. See [TESTING.md](TESTING.md) for what the tests cover and which checks need a Landlock-capable host.
