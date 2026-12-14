//! LibAFL mutates the selected value; TSV structure remains intact.

use std::io;
use std::num::NonZeroUsize;

use libafl::inputs::BytesInput;
use libafl::mutators::{
    BitFlipMutator, ByteRandMutator, BytesDeleteMutator, BytesRandInsertMutator, Mutator,
};
use libafl::state::{HasMaxSize, HasRand};
use libafl_bolts::rands::{Rand, StdRand};

use super::template::{MAX_VALUE_BYTES, Row};

pub(super) struct Generator {
    rng: StdRand,
    max_size: usize,
}

impl HasRand for Generator {
    type Rand = StdRand;
    fn rand(&self) -> &StdRand {
        &self.rng
    }
    fn rand_mut(&mut self) -> &mut StdRand {
        &mut self.rng
    }
}

impl HasMaxSize for Generator {
    fn max_size(&self) -> usize {
        self.max_size
    }
    fn set_max_size(&mut self, max_size: usize) {
        self.max_size = max_size;
    }
}

impl Generator {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: StdRand::with_seed(seed),
            max_size: MAX_VALUE_BYTES,
        }
    }

    fn index(&mut self, len: usize) -> usize {
        self.rng
            .below(NonZeroUsize::new(len).expect("nonempty corpus/row"))
    }

    /// The fixed strategy order ensures boundary cases are tried even when the
    /// requested mutation budget is small. The selected rows/columns use the seed.
    pub fn next(&mut self, seeds: &[Row], attempt: usize) -> io::Result<(Row, &'static str)> {
        let mut row = seeds[self.index(seeds.len())].clone();
        let column = self.index(row.len());

        let operation = match attempt % 7 {
            0 => {
                row[column].clear();
                "empty"
            }
            1 => {
                // A long but bounded single argument, built from the seed.
                let source = if row[column].is_empty() {
                    b"A".as_slice()
                } else {
                    row[column].as_slice()
                };
                row[column] = source.iter().copied().cycle().take(4096).collect();
                "long"
            }
            2 => {
                for (column, field) in row.iter_mut().enumerate() {
                    *field = seeds[self.index(seeds.len())][column].clone();
                }
                "recombine"
            }
            3 => {
                row[column] = b" \t\r\n;\"'\\$%\x7f".to_vec();
                "special"
            }
            _ => {
                let mut value = BytesInput::from(row[column].as_slice());
                let (result, name) = match attempt % 4 {
                    0 => (
                        BitFlipMutator::new().mutate(self, &mut value),
                        "libafl-bitflip",
                    ),
                    1 => (
                        ByteRandMutator::new().mutate(self, &mut value),
                        "libafl-byte-random",
                    ),
                    2 => (
                        BytesDeleteMutator::new().mutate(self, &mut value),
                        "libafl-delete",
                    ),
                    _ => (
                        BytesRandInsertMutator::new().mutate(self, &mut value),
                        "libafl-insert",
                    ),
                };
                result.map_err(io::Error::other)?;
                let mut bytes = Vec::<u8>::from(value);
                // execve cannot represent NUL inside argv; other bytes are preserved.
                bytes.retain(|b| *b != 0);
                row[column] = bytes;
                name
            }
        };
        Ok((row, operation))
    }
}
