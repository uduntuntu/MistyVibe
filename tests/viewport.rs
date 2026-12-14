//! Integration tests of the public viewport library contract.
use mistyvibe::helpers::viewport;
use std::io::{self, Read};

#[test]
fn empty_and_blank_streams() {
    for input in [b"".as_slice(), b"\n", b"\n\n"] {
        assert_eq!(viewport(input).unwrap(), None);
    }
}

#[test]
fn final_nonempty_line() {
    assert_eq!(
        viewport(b"first\nlast\n\n".as_slice()).unwrap(),
        Some(b"last".to_vec())
    );
}

#[test]
fn unterminated_and_binary_lines() {
    assert_eq!(
        viewport(b"first\n\x00\xff".as_slice()).unwrap(),
        Some(vec![0, 255])
    );
}

#[test]
fn preserves_whitespace_and_carriage_return() {
    assert_eq!(
        viewport(b"first\n \r\n\n".as_slice()).unwrap(),
        Some(b" \r".to_vec())
    );
}

#[test]
fn handles_a_line_larger_than_the_read_buffer() {
    let line = vec![b'x'; 65_536];
    assert_eq!(viewport(line.as_slice()).unwrap(), Some(line));
}

#[test]
fn propagates_read_error_after_valid_data() {
    struct FailingReader(bool);
    impl Read for FailingReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::Error::other("injected read error"));
            }
            self.0 = true;
            buf[..2].copy_from_slice(b"x\n");
            Ok(2)
        }
    }
    let error = viewport(FailingReader(false)).unwrap_err();
    assert_eq!(error.to_string(), "injected read error");
}
