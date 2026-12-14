//! Lossless JSON Lines records written to the inherited stdout.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;

use serde_json::{Value, json};

use super::template::Row;
use crate::helpers::observation::{Capture, Observation};

/// JSON strings for UTF-8 data; otherwise a lossless hex object.
/// Shell escaping is not used as a representation of argv.
pub(super) fn bytes(data: &[u8]) -> Value {
    match std::str::from_utf8(data) {
        Ok(text) => json!(text),
        Err(_) => {
            let mut hex = String::with_capacity(data.len() * 2);
            const DIGITS: &[u8] = b"0123456789abcdef";
            for &b in data {
                hex.push(DIGITS[(b >> 4) as usize] as char);
                hex.push(DIGITS[(b & 15) as usize] as char);
            }
            json!({"hex": hex})
        }
    }
}

pub(super) fn argv(program: &OsString, args: &[OsString]) -> Vec<Value> {
    std::iter::once(program)
        .chain(args)
        .map(|s| bytes(s.as_os_str().as_bytes()))
        .collect()
}

fn capture(capture: &Capture) -> Value {
    json!({
        "data": bytes(&capture.bytes),
        "truncated": capture.truncated,
        "eof": capture.eof
    })
}

pub(super) fn case(
    id: usize,
    origin: &str,
    names: &[String],
    row: &Row,
    argv: Vec<Value>,
    observation: Observation,
) -> io::Result<Value> {
    let variables: serde_json::Map<String, Value> = names
        .iter()
        .cloned()
        .zip(row.iter().map(|value| bytes(value)))
        .collect();
    let error = observation.error.as_ref().map(|err| {
        json!({
            "kind": format!("{:?}", err.kind()),
            "message": err.to_string(),
            "os_error": err.raw_os_error()
        })
    });
    // Reuse MistyVibe's existing viewport contract for complete stdout.
    // A clipped stream cannot establish which line was truly the last.
    let viewport = if observation.stdout.eof && !observation.stdout.truncated {
        crate::helpers::viewport(observation.stdout.bytes.as_slice())?.map(|line| bytes(&line))
    } else {
        None
    };
    Ok(json!({
        "type": "case",
        "id": id,
        "origin": origin,
        "variables": variables,
        "argv": argv,
        "stdout": capture(&observation.stdout),
        "viewport": viewport,
        "stderr": capture(&observation.stderr),
        "spawned": observation.spawned,
        "exit_code": observation.status.and_then(|status| status.code()),
        "signal": observation.status.and_then(|status| status.signal()),
        "timed_out": observation.timed_out,
        "error": error,
        "coverage": null
    }))
}

pub(super) fn write(output: &mut impl Write, record: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *output, record).map_err(io::Error::other)?;
    writeln!(output)?;
    output.flush()
}
