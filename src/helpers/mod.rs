//! General-purpose reusable functionality.

mod inspect;
pub use inspect::inspect;

mod safeguard;
pub use safeguard::safeguard;

use std::io::{self, BufRead, BufReader, Read};

pub fn viewport(stream: impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut reader = BufReader::new(stream);
    let mut current = Vec::new();
    let mut last_line = Vec::new();

    loop {
        current.clear();

        if reader.read_until(b'\n', &mut current)? == 0 {
            break;
        }

        if current.last() == Some(&b'\n') {
            current.pop();
        }

        if !current.is_empty() {
            std::mem::swap(&mut current, &mut last_line);
        }
    }

    if last_line.is_empty() {
        Ok(None)
    } else {
        Ok(Some(last_line))
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod observation;
