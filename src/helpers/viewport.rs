//! Incremental byte-line indexing for observed and streamed output.

use std::io::{self, Read};
use std::ops::Range;

/// Offsets into the bytes supplied so far. A trailing unfinished line counts
/// as the last line at EOF; empty lines never replace a nonempty one.
#[derive(Default)]
pub(crate) struct ViewportIndex {
    end: usize,
    line_start: usize,
    last_complete: Option<Range<usize>>,
}

impl ViewportIndex {
    pub(crate) fn push(&mut self, data: &[u8]) {
        for (offset, &byte) in data.iter().enumerate() {
            if byte == b'\n' {
                let end = self.end + offset;
                if self.line_start != end {
                    self.last_complete = Some(self.line_start..end);
                }
                self.line_start = end + 1;
            }
        }
        self.end += data.len();
    }

    pub(crate) fn range(&self) -> Option<Range<usize>> {
        if self.line_start < self.end {
            Some(self.line_start..self.end)
        } else {
            self.last_complete.clone()
        }
    }
}

/// Return the last nonempty line, preserving every byte except its LF delimiter.
/// Keep only the unfinished line and the last completed nonempty line.
pub fn viewport(mut stream: impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut buffer = [0; 8192];
    let mut current = Vec::new();
    let mut last = Vec::new();

    loop {
        let n = match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let chunk = &buffer[..n];

        // Rebase the index to the unfinished line each read; the public
        // streaming API need not retain completed lines or global offsets.
        let offset = current.len();
        let mut index = ViewportIndex {
            end: offset,
            ..ViewportIndex::default()
        };
        index.push(chunk);
        if let Some(range) = &index.last_complete {
            if range.start < offset {
                // The latest completed line spans reads. Reuse its prefix
                // without copying a potentially long line.
                std::mem::swap(&mut current, &mut last);
            } else {
                last.clear();
            }
            last.extend_from_slice(&chunk[range.start.saturating_sub(offset)..range.end - offset]);
        }

        if index.line_start == 0 {
            current.extend_from_slice(chunk);
        } else {
            current.clear();
            current.extend_from_slice(&chunk[index.line_start - offset..]);
        }
    }

    let line = if current.is_empty() { last } else { current };
    Ok((!line.is_empty()).then_some(line))
}
