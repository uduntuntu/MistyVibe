use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, BufRead};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use super::invalid;

/// Flat TSV: one header followed by one complete argument vector per row.
/// Values are bytes, not shell words, and may be empty or non-UTF-8.
pub(super) type Row = Vec<Vec<u8>>;

pub(super) const MAX_VALUE_BYTES: usize = 65_536;

pub(super) struct Corpus {
    pub names: Vec<String>,
    pub rows: Vec<Row>,
}

fn valid_name(name: &[u8]) -> bool {
    name.first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn strip_cr(line: &mut Vec<u8>) {
    if line.last() == Some(&b'\r') {
        line.pop();
    }
}

impl Corpus {
    pub fn read(input: impl BufRead, max_cases: usize) -> io::Result<Self> {
        let mut lines = input.split(b'\n');
        let mut header = lines
            .next()
            .transpose()?
            .ok_or_else(|| invalid("missing TSV header"))?;
        strip_cr(&mut header);

        let mut names = Vec::new();
        let mut seen = HashSet::new();
        for field in header.split(|b| *b == b'\t') {
            if !valid_name(field) {
                return Err(invalid("TSV names must match [A-Za-z_][A-Za-z0-9_]*"));
            }
            // valid_name accepts only ASCII.
            let name = String::from_utf8(field.to_vec()).expect("validated ASCII");
            if !seen.insert(name.clone()) {
                return Err(invalid(format!("duplicate TSV variable {name}")));
            }
            names.push(name);
        }

        let mut rows = Vec::new();
        for (index, line) in lines.enumerate() {
            let mut line = line?;
            strip_cr(&mut line);
            let fields: Row = line.split(|b| *b == b'\t').map(<[u8]>::to_vec).collect();
            if fields.len() != names.len() {
                return Err(invalid(format!(
                    "TSV line {}: expected {} columns, got {}",
                    index + 2,
                    names.len(),
                    fields.len()
                )));
            }
            for field in &fields {
                if field.contains(&0) || field.len() > MAX_VALUE_BYTES {
                    return Err(invalid(format!(
                        "TSV line {}: NUL or value larger than {MAX_VALUE_BYTES} bytes",
                        index + 2
                    )));
                }
            }
            if rows.len() == max_cases {
                return Err(invalid("TSV has more seed rows than --cases"));
            }
            rows.push(fields);
        }

        if rows.is_empty() {
            return Err(invalid("TSV requires at least one seed row"));
        }
        Ok(Self { names, rows })
    }
}

enum Part {
    Literal(Vec<u8>),
    Variable(usize),
}

pub(super) struct Template {
    pub program: OsString,
    args: Vec<Vec<Part>>,
}

impl Template {
    pub fn compile(program: OsString, argv: &[OsString], names: &[String]) -> io::Result<Self> {
        let mut used = vec![false; names.len()];
        let mut args = Vec::new();

        for arg in argv {
            let bytes = arg.as_os_str().as_bytes();
            let mut parts = Vec::new();
            let mut cursor = 0;
            let mut literal_start = 0;

            while cursor < bytes.len() {
                if bytes[cursor] == b'%'
                    && let Some(offset) = bytes[cursor + 1..].iter().position(|b| *b == b'%')
                {
                    let end = cursor + 1 + offset;
                    let name = &bytes[cursor + 1..end];
                    if name.is_empty() {
                        parts.push(Part::Literal(bytes[literal_start..cursor + 1].to_vec()));
                        cursor = end + 1;
                        literal_start = cursor;
                        continue;
                    }
                    if valid_name(name) {
                        let index =
                            names
                                .iter()
                                .position(|n| n.as_bytes() == name)
                                .ok_or_else(|| {
                                    invalid(format!(
                                        "unknown template variable %{}%",
                                        String::from_utf8_lossy(name)
                                    ))
                                })?;

                        parts.push(Part::Literal(bytes[literal_start..cursor].to_vec()));
                        parts.push(Part::Variable(index));
                        used[index] = true;
                        cursor = end + 1;
                        literal_start = cursor;
                        continue;
                    }
                    // A lone percent is literal; %% escapes a percent when needed.
                }
                cursor += 1;
            }

            parts.push(Part::Literal(bytes[literal_start..].to_vec()));
            args.push(parts);
        }

        for (name, used) in names.iter().zip(used) {
            if !used {
                return Err(invalid(format!("unused TSV variable {name}")));
            }
        }

        Ok(Self { program, args })
    }

    pub fn render(&self, row: &Row) -> Vec<OsString> {
        self.args
            .iter()
            .map(|parts| {
                let mut bytes = Vec::new();
                for part in parts {
                    match part {
                        Part::Literal(value) => bytes.extend_from_slice(value),
                        Part::Variable(index) => bytes.extend_from_slice(&row[*index]),
                    }
                }
                OsString::from_vec(bytes)
            })
            .collect()
    }
}
