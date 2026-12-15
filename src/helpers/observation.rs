//! Compatibility entry point while the Fuzzer migrates to the Inspector.
use super::inspector::{self, Limits};
use std::ffi::OsString;
use std::time::Duration;

pub(crate) use super::inspector::{Capture, Observation};

pub(crate) fn execute(
    program: &OsString,
    argv: &[OsString],
    timeout: Duration,
    limit: usize,
) -> Observation {
    inspector::execute(
        program,
        argv,
        Limits::Bounded {
            timeout,
            output_bytes: limit,
        },
    )
}
