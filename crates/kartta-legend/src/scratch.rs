use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::{iter, mem};

use kartta::ContentId;

use crate::record::files;

const SEGMENT_BYTES: usize = 1 << 18;

/// How many bytes the file may hold after a build or a refresh, past twice the records of the files as they stood when
/// it was last rewritten.
const SLACK_BYTES: u64 = 1 << 20;

/// A segment starts with its length.
const HEADER_BYTES: usize = 8;

/// Records kept on disk, in a file that no name reaches and that goes when the process does, however it ends. Memory
/// holds what no segment is full of yet.
#[derive(Debug)]
pub(crate) struct Scratch(Mutex<Segments>);

#[derive(Debug)]
struct Segments {
    file: File,
    written: u64,
    /// How much was written once the file was last settled.
    settled: u64,
    /// How much was written once every record was last gone through.
    rewritten: u64,
    pending: Vec<u8>,
    failure: Option<io::Error>,
}

impl Scratch {
    pub(crate) fn new(directory: &Path) -> io::Result<Self> {
        Ok(Self(Mutex::new(Segments {
            file: tempfile::tempfile_in(directory)?,
            written: 0,
            settled: 0,
            rewritten: 0,
            pending: Vec::new(),
            failure: None,
        })))
    }

    /// Adds the records of one file. A failure to write them is what every later [`Scratch::segments`] answers.
    pub(crate) fn append(&self, numbers: &[u32]) {
        let mut segments = self.lock();
        if segments.failure.is_some() {
            return;
        }
        segments
            .pending
            .extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
        if segments.pending.len() >= SEGMENT_BYTES {
            segments.failure = segments.write_pending().err();
        }
    }

    /// Writes what memory holds, and of the records added since the last call keeps those of the files that `is_held`
    /// admits. Once files recorded again may have left behind more than they replaced, it does so with every record.
    pub(crate) fn settle(&self, is_held: impl FnMut(ContentId) -> bool) {
        let mut segments = self.lock();
        if segments.failure.is_none() {
            segments.failure = segments.settle(is_held).err();
        }
    }

    /// The segments the records were written in, each read when it is asked for.
    pub(crate) fn segments(
        &self,
    ) -> io::Result<impl Iterator<Item = io::Result<Vec<u8>>> + Send + '_> {
        let mut segments = self.lock();
        if segments.failure.is_none() {
            segments.failure = segments.write_pending().err();
        }
        if let Some(failure) = &segments.failure {
            return Err(io::Error::new(failure.kind(), failure.to_string()));
        }
        let end = segments.written;
        drop(segments);

        let mut start = 0;
        Ok(iter::from_fn(move || {
            (start < end).then(|| {
                let segment = self.lock().read(start)?;
                start += (HEADER_BYTES + segment.len()) as u64;
                Ok(segment)
            })
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Segments> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Segments {
    fn settle(&mut self, is_held: impl FnMut(ContentId) -> bool) -> io::Result<()> {
        self.write_pending()?;
        let is_outgrown = self.written > 2 * self.rewritten + SLACK_BYTES;
        let start = if is_outgrown { 0 } else { self.settled };
        self.keep(start, is_held)?;
        if start == 0 {
            self.rewritten = self.written;
        }
        self.settled = self.written;
        Ok(())
    }

    /// Writes the records past `start` of the files that `is_held` admits over all that are there.
    // constraint: each segment read makes room for the one written, as it is at least as long, so the file is rewritten
    // in place
    fn keep(
        &mut self,
        mut start: u64,
        mut is_held: impl FnMut(ContentId) -> bool,
    ) -> io::Result<()> {
        let end = mem::replace(&mut self.written, start);
        while start < end {
            let segment = self.read(start)?;
            start += (HEADER_BYTES + segment.len()) as u64;
            for file in files(&segment).filter(|file| is_held(file.id)) {
                self.pending.extend(file.numbers.as_flattened());
            }
            if self.pending.len() >= SEGMENT_BYTES {
                self.write_pending()?;
            }
        }
        self.write_pending()?;
        self.file.set_len(self.written)
    }

    fn write_pending(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let segment = mem::take(&mut self.pending);
        self.file.seek(SeekFrom::Start(self.written))?;
        self.file.write_all(&(segment.len() as u64).to_le_bytes())?;
        self.file.write_all(&segment)?;
        self.written += (HEADER_BYTES + segment.len()) as u64;
        Ok(())
    }

    fn read(&mut self, start: u64) -> io::Result<Vec<u8>> {
        let mut header = [0; HEADER_BYTES];
        self.file.seek(SeekFrom::Start(start))?;
        self.file.read_exact(&mut header)?;
        let length = usize::try_from(u64::from_le_bytes(header)).map_err(io::Error::other)?;
        let mut segment = vec![0; length];
        self.file.read_exact(&mut segment)?;
        Ok(segment)
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;
    use crate::record::Records;

    fn read(scratch: &Scratch) -> Vec<Vec<u8>> {
        let segments = scratch.segments().unwrap();
        segments.map(Result::unwrap).collect()
    }

    #[test]
    fn records_come_back_in_the_segments_they_filled() {
        let scratch = Scratch::new(&std::env::temp_dir()).unwrap();
        assert_eq!(read(&scratch).len(), 0);

        let long = vec![7; SEGMENT_BYTES / 4];
        for record in [&[1, 2][..], &long, &[3]] {
            scratch.append(record);
        }

        let segments = read(&scratch);
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].len(), 4 * (2 + long.len()));
        assert_eq!(segments[1], [3, 0, 0, 0]);
        assert_eq!(read(&scratch), segments);
        scratch.append(&[4]);
        assert_eq!(read(&scratch).len(), 3);
    }

    #[test]
    fn files_recorded_again_and_again_take_no_more_than_twice_their_records() {
        let scratch = Scratch::new(&std::env::temp_dir()).unwrap();
        let recorded = |number| {
            let mut records = Records::new(NonZeroU32::new(number).unwrap().into());
            records.push(0, &vec![number; 5000]);
            records.numbers()
        };
        let bytes_of = |numbers: &[u32]| 4 * numbers.len() as u64;
        scratch.append(&recorded(1));
        scratch.append(&recorded(2));
        scratch.settle(|_| true);

        let bound = 2 * 2 * bytes_of(&recorded(1)) + SLACK_BYTES;
        for latest in 3..=200 {
            scratch.append(&recorded(latest));
            let is_held = |id| [1, latest].contains(&NonZeroU32::from(id).get());
            scratch.settle(is_held);

            let size = scratch.lock().file.metadata().unwrap().len();
            assert!(size <= bound + 100, "{size} bytes after file {latest}");
            let held: Vec<u32> = read(&scratch)
                .iter()
                .flat_map(|segment| files(segment))
                .filter(|file| is_held(file.id))
                .flat_map(|file| {
                    file.numbers
                        .iter()
                        .map(|&number| u32::from_le_bytes(number))
                })
                .collect();
            assert_eq!(held, [recorded(1), recorded(latest)].concat());
        }
    }

    #[test]
    fn a_record_that_was_not_written_fails_every_later_read() {
        let scratch = Scratch::new(&std::env::temp_dir()).unwrap();
        scratch.lock().failure = Some(io::Error::other("no space left"));
        scratch.append(&[1]);

        for _ in 0..2 {
            let error = scratch.segments().err().unwrap();
            assert_eq!(error.to_string(), "no space left");
        }
    }

    #[test]
    fn a_write_that_fails_in_a_read_fails_every_later_read() {
        let scratch = Scratch::new(&std::env::temp_dir()).unwrap();
        let read_only = File::open(std::env::current_exe().unwrap()).unwrap();
        scratch.lock().file = read_only;
        scratch.append(&[1]);

        for _ in 0..2 {
            assert!(scratch.segments().is_err());
        }
    }
}
