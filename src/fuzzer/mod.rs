//! Functionality-driven command-line fuzzing for Linux.

mod mutation;
mod report;
mod template;

use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::time::Duration;

use serde_json::json;

use crate::helpers::inspector::{self, Limits};
use mutation::Generator;
use template::{Corpus, Template};

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

struct Config {
    seed: u64,
    cases: usize,
    timeout: Duration,
    output_limit: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            seed: 0,
            cases: 100,
            timeout: Duration::from_secs(5),
            output_limit: 1024 * 1024,
        }
    }
}

impl Config {
    fn parse(args: impl Iterator<Item = OsString>) -> io::Result<(Self, OsString, Vec<OsString>)> {
        let mut config = Self::default();
        let mut args = args.peekable();
        while let Some(arg) = args.peek() {
            if arg == "--" {
                args.next();
                break;
            }
            let option = match arg.to_str() {
                Some(name @ ("--seed" | "--cases" | "--timeout-ms" | "--max-output-bytes")) => {
                    name.to_owned()
                }
                Some(name) if name.starts_with("--") => {
                    return Err(invalid(format!(
                        "unknown fuzzer option {name}; use -- before the executable if needed"
                    )));
                }
                _ => break,
            };
            args.next();
            let value = args
                .next()
                .and_then(|value| value.into_string().ok())
                .ok_or_else(|| invalid(format!("{option} requires an integer")))?;
            let error = || invalid(format!("invalid value for {option}: {value}"));
            match option.as_str() {
                "--seed" => config.seed = value.parse().map_err(|_| error())?,
                "--cases" => config.cases = value.parse().map_err(|_| error())?,
                "--timeout-ms" => {
                    config.timeout = Duration::from_millis(value.parse().map_err(|_| error())?)
                }
                "--max-output-bytes" => config.output_limit = value.parse().map_err(|_| error())?,
                _ => unreachable!(),
            }
        }

        if config.cases == 0 || config.timeout.is_zero() || config.output_limit == 0 {
            return Err(invalid(
                "case count, timeout and output limit must be positive",
            ));
        }
        let program = args.next().ok_or_else(|| invalid(
            "usage: mistyvibe [-f] fuzzer [--seed N] [--cases N] [--timeout-ms N] [--max-output-bytes N] [--] <command> < inputs.tsv"
        ))?;
        Ok((config, program, args.collect()))
    }
}

/// All TSV and template validation happens before launching any target.
/// The existing top-level safeguard controls this process and its descendants.
pub fn run(args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let (config, program, raw_args) = Config::parse(args)?;
    let corpus = Corpus::read(io::stdin().lock(), config.cases)?;
    let template = Template::compile(program, &raw_args, &corpus.names)?;
    let mut output = io::stdout().lock();
    report::write(
        &mut output,
        &json!({
            "type": "run",
            "format": "mistyvibe-fuzzer-v1",
            "seed": config.seed,
            "case_limit": config.cases,
            "timeout_ms": config.timeout.as_millis(),
            "max_output_bytes_per_stream": config.output_limit,
            "variables": corpus.names,
            "template": report::argv(&template.program, &raw_args)
        }),
    )?;

    let mut seen = HashSet::new();
    let mut id = 0;
    let mut execute = |row: &template::Row, origin: &str| -> io::Result<()> {
        let argv = template.render(row);
        let observation = inspector::execute(
            &template.program,
            &argv,
            Limits::Bounded {
                timeout: config.timeout,
                output_bytes: config.output_limit,
            },
        );
        id += 1;
        report::write(
            &mut output,
            &report::case(
                id,
                origin,
                &corpus.names,
                row,
                report::argv(&template.program, &argv),
                observation,
            ),
        )
    };

    // Preserve all supplied rows, including deliberately repeated seeds.
    for row in &corpus.rows {
        seen.insert(row.clone());
        execute(row, "seed")?;
    }

    // No target-result-dependent mutation decisions in this MVP. Given the same
    // corpus, seed and limits, generated argv values are identical across targets.
    let mut generator = Generator::new(config.seed);
    let mut attempts = 0;
    let mut generated = 0;
    let remaining = config.cases - corpus.rows.len();
    while generated < remaining && attempts < remaining.saturating_mul(32) {
        let (row, origin) = generator.next(&corpus.rows, attempts)?;
        attempts += 1;
        if seen.insert(row.clone()) {
            execute(&row, origin)?;
            generated += 1;
        }
    }
    report::write(
        &mut output,
        &json!({
            "type": "end",
            "cases_executed": id,
            "mutation_attempts": attempts,
            "mutation_space_exhausted": generated < remaining
        }),
    )
}
