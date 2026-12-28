use std::iter;
use std::num::NonZeroU32;

use kartta::ContentId;

/// The position the record of a whole file goes by, or of its directory, where no definition has one.
pub(crate) const WHOLE: u32 = u32::MAX;

const RECORD_HEADER: usize = 2;

/// The records of one file, kept together as numbers: its id and how many numbers follow, then a record for each
/// documented definition, in the order of their positions, and last the one of the whole file. A record holds the
/// [position](kartta::Definition::position), how many terms it has, and the terms.
#[derive(Debug)]
pub(crate) struct Records {
    numbers: Vec<u32>,
}

/// The record of one definition's documentation, of a file's or of a directory's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Record<'s> {
    numbers: &'s [[u8; 4]],
}

/// The records of one file as they were read back.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FileRecords<'s> {
    pub(crate) id: ContentId,
    /// The numbers of the file as they are stored, its header included.
    pub(crate) numbers: &'s [[u8; 4]],
}

impl Records {
    pub(crate) fn new(id: ContentId) -> Self {
        Self {
            numbers: vec![NonZeroU32::from(id).get(), 0],
        }
    }

    /// Adds the record of the definition at `position`, unless it has no term.
    pub(crate) fn push(&mut self, position: u32, terms: &[u32]) {
        if terms.is_empty() {
            return;
        }
        let count = u32::try_from(terms.len()).unwrap_or(u32::MAX);
        self.numbers.extend([position, count]);
        self.numbers.extend(terms);
    }

    pub(crate) fn numbers(mut self) -> Vec<u32> {
        self.numbers[1] = u32::try_from(self.numbers.len() - 2).unwrap_or(u32::MAX);
        self.numbers
    }
}

impl<'s> FileRecords<'s> {
    pub(crate) fn records(self) -> impl Iterator<Item = Record<'s>> {
        let mut rest = &self.numbers[2..];
        iter::from_fn(move || {
            let count = usize::try_from(number(rest, 1)?).ok()?;
            let numbers = rest.split_off(..RECORD_HEADER + count)?;
            Some(Record { numbers })
        })
    }
}

impl<'s> Record<'s> {
    pub(crate) fn position(self) -> u32 {
        number(self.numbers, 0).unwrap_or(WHOLE)
    }

    pub(crate) fn terms(self) -> impl Iterator<Item = u32> + 's {
        self.numbers[RECORD_HEADER..]
            .iter()
            .map(|&term| u32::from_le_bytes(term))
    }
}

/// The files recorded in `segment`.
pub(crate) fn files(segment: &[u8]) -> impl Iterator<Item = FileRecords<'_>> {
    let (mut rest, _) = segment.as_chunks::<4>();
    iter::from_fn(move || {
        let id = ContentId::from(NonZeroU32::new(number(rest, 0)?)?);
        let length = usize::try_from(number(rest, 1)?).ok()?;
        let numbers = rest.split_off(..2 + length)?;
        Some(FileRecords { id, numbers })
    })
}

fn number(numbers: &[[u8; 4]], at: usize) -> Option<u32> {
    numbers.get(at).map(|&number| u32::from_le_bytes(number))
}
