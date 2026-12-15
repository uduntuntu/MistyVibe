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
fn last_nonempty_line_across_short_reads() {
    struct ShortReads<'a>(&'a [u8]);
    impl Read for ShortReads<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let len = buf.len().min(2);
            self.0.read(&mut buf[..len])
        }
    }
    for (input, last) in [
        (b"a\nb\n\n".as_slice(), b"b".as_slice()),
        (b"first\n\x00\xff\r\n\n", b"\x00\xff\r"),
        (b"first\nunterminated", b"unterminated"),
    ] {
        assert_eq!(viewport(ShortReads(input)).unwrap().as_deref(), Some(last));
    }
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
