//! The files git tracks, read from the index file of the checkout the root is in (`gitformat-index(5)`).

use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bstr::ByteSlice;

use crate::build::BuildError;
use crate::entry::EntryKind;
use crate::open::{Symlinks, open_regular};
use crate::stamp::FileStamp;
use crate::worktree::git_dir;

const SHA1: usize = 20;
const SHA256: usize = 32;
const STAT: usize = 40;
const EXTENDED: u16 = 0x4000;
const NAME_LENGTH: u16 = 0x0fff;

// constraint: git on macOS and Windows keeps a file under the name it was added by where the filesystem finds it by
// another letter case, folding ASCII alone (git v2.98.0 `name-hash.c:660-746`)
const FOLDS_CASE: bool = cfg!(any(target_os = "macos", windows));

/// The files git tracks in the checkout a root is in, at the root or below it.
#[derive(Debug)]
pub(crate) struct Tracked {
    top: PathBuf,
    below_top: Vec<u8>,
    stamp: Option<FileStamp>,
    names: Names,
}

/// Names from the top of the checkout, each ended by a NUL, and where each starts, in the order [`order`] gives.
#[derive(Debug, Default)]
struct Names {
    bytes: Vec<u8>,
    starts: Vec<u32>,
}

impl Tracked {
    /// The files the checkout whose `.git` is `dot_git` tracks below `root`, canonical like `dot_git`: `held` while
    /// the index file is as it was when `held` was read, by one `stat`. `None` where the checkout has no index file.
    pub(crate) fn read(
        dot_git: &Path,
        root: &Path,
        held: Option<&Arc<Self>>,
    ) -> Result<Option<Arc<Self>>, BuildError> {
        let Some((top, git_dir)) = dot_git.parent().zip(git_dir(dot_git)) else {
            return Ok(None);
        };
        let native_path = git_dir.join("index");
        let stamp = FileStamp::of(&native_path);
        if let Some(held) = held
            && stamp.is_some()
            && held.stamp == stamp
            && held.top == top
        {
            return Ok(Some(Arc::clone(held)));
        }

        let mut below_top = Vec::new();
        for name in root.strip_prefix(top).into_iter().flatten() {
            below_top.extend(name.as_encoded_bytes());
            below_top.push(b'/');
        }
        match Names::read(&native_path, &below_top) {
            Ok(names) => Ok(Some(Arc::new(Self {
                top: top.to_path_buf(),
                below_top,
                stamp,
                names,
            }))),
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(BuildError::Tracked {
                native_path,
                source,
            }),
        }
    }

    /// Whether the entry of this kind at the root-relative `path` is a file git tracks, or a directory with such a file
    /// on disk below it, or with a tracked path below it that a missing permission hides from this process.
    // constraint: the list also names symlinks and submodules, which are no regular file on disk
    pub(crate) fn holds(&self, path: &str, kind: EntryKind) -> bool {
        let end = match kind {
            EntryKind::File => 0,
            EntryKind::Dir => b'/',
            EntryKind::Symlink | EntryKind::Other => return false,
        };
        let asked = [&self.below_top, path.as_bytes(), &[end]].concat();

        self.names.starting_with(&asked).any(|name| {
            let same =
                name.starts_with(&asked) || self.names_one_entry(&name[..asked.len()], &asked);
            same && (kind == EntryKind::File || self.may_be_a_file(name))
        })
    }

    // constraint: a directory left out for want of a permission would be missing without a failure that says so
    fn may_be_a_file(&self, name: &[u8]) -> bool {
        self.native_path(name)
            .is_some_and(|native_path| match fs::symlink_metadata(native_path) {
                Ok(metadata) => metadata.is_file(),
                Err(source) => source.kind() == io::ErrorKind::PermissionDenied,
            })
    }

    // constraint: a volume may tell letter case apart, and then two spellings are two entries
    fn names_one_entry(&self, left: &[u8], right: &[u8]) -> bool {
        let on_disk = |name| fs::canonicalize(self.native_path(name)?).ok();
        on_disk(left).is_some_and(|left| on_disk(right) == Some(left))
    }

    fn native_path(&self, ended_name: &[u8]) -> Option<PathBuf> {
        let (_, name) = ended_name.split_last()?;
        Some(self.top.join(name.to_path().ok()?))
    }

    pub(crate) fn allocated_bytes(&self) -> usize {
        self.top.as_os_str().len()
            + self.below_top.capacity()
            + self.names.bytes.capacity()
            + self.names.starts.capacity() * size_of::<u32>()
    }
}

impl Names {
    fn read(native_path: &Path, below_top: &[u8]) -> io::Result<Self> {
        let (file, metadata) = open_regular(native_path, Symlinks::Follow)?;
        // constraint: the file does not say which hash its object names are, and only the repository's configuration
        // does; an entry read at the wrong length fails the check of its name's length
        Self::parse(&file, metadata.len(), SHA1, below_top)
            .or_else(|_| Self::parse(&file, metadata.len(), SHA256, below_top))
            .map_err(|error| match error.kind() {
                io::ErrorKind::UnexpectedEof => unreadable(),
                _ => error,
            })
    }

    fn parse(mut file: &File, len: u64, hash: usize, below_top: &[u8]) -> io::Result<Self> {
        file.rewind()?;
        let content = len.checked_sub(hash as u64).ok_or_else(unreadable)?;
        let mut input = BufReader::with_capacity(1 << 16, file).take(content);
        let mut header = [0; 8];
        input.read_exact(&mut header)?;
        let [b'D', b'I', b'R', b'C', 0, 0, 0, version @ 2..=4] = header else {
            return Err(unreadable());
        };
        let mut count = [0; 4];
        input.read_exact(&mut count)?;

        let mut names = Self::default();
        let mut fixed = vec![0; STAT + hash + 2];
        let mut name = Vec::new();
        for _ in 0..u32::from_be_bytes(count) {
            input.read_exact(&mut fixed)?;
            read_name(&mut input, version, &fixed, &mut name)?;
            if order(name.get(..below_top.len()).unwrap_or(&name), below_top).is_eq() {
                names.push(&name)?;
            }
        }
        skip_extensions(&mut input)?;
        if FOLDS_CASE {
            let bytes = &names.bytes;
            names
                .starts
                .sort_unstable_by(|&left, &right| order(from(bytes, left), from(bytes, right)));
        }
        names.bytes.shrink_to_fit();
        names.starts.shrink_to_fit();

        Ok(names)
    }

    fn push(&mut self, name: &[u8]) -> io::Result<()> {
        let start = u32::try_from(self.bytes.len()).map_err(io::Error::other)?;
        self.starts.push(start);
        self.bytes.extend(name);
        self.bytes.push(0);
        Ok(())
    }

    /// Each name that starts with `asked` as [`order`] compares them, its NUL included.
    fn starting_with(&self, asked: &[u8]) -> impl Iterator<Item = &[u8]> {
        let first = self
            .starts
            .partition_point(|&start| order(from(&self.bytes, start), asked).is_lt());

        self.starts[first..]
            .iter()
            .map(|&start| from(&self.bytes, start))
            .take_while(|rest| {
                rest.get(..asked.len())
                    .is_some_and(|start| order(start, asked).is_eq())
            })
            .filter_map(|rest| rest.get(..=rest.find_byte(0)?))
    }
}

fn from(bytes: &[u8], start: u32) -> &[u8] {
    &bytes[start as usize..]
}

fn order(left: &[u8], right: &[u8]) -> Ordering {
    if FOLDS_CASE {
        (left.iter().map(u8::to_ascii_lowercase)).cmp(right.iter().map(u8::to_ascii_lowercase))
    } else {
        left.cmp(right)
    }
}

/// Reads the name of the entry whose fields before it are `fixed` into `name`, which holds the name of the entry
/// before, and leaves `input` at the next entry.
fn read_name(
    input: &mut impl BufRead,
    version: u8,
    fixed: &[u8],
    name: &mut Vec<u8>,
) -> io::Result<()> {
    let flags = fixed
        .last_chunk()
        .map_or(0, |flags| u16::from_be_bytes(*flags));
    let extended = flags & EXTENDED != 0;
    if extended {
        input.read_exact(&mut [0; 2])?;
    }
    let shared = if version == 4 {
        let dropped = read_offset(input)?;
        name.len().checked_sub(dropped).ok_or_else(unreadable)?
    } else {
        0
    };
    name.truncate(shared);
    input.read_until(0, name)?;
    let ended = name.pop() == Some(0);
    let len = u16::try_from(name.len()).unwrap_or(NAME_LENGTH);
    if !ended || len.min(NAME_LENGTH) != flags & NAME_LENGTH {
        return Err(unreadable());
    }
    if version < 4 {
        let entry = fixed.len() + usize::from(extended) * 2 + name.len();
        let more_nuls = 7 - entry % 8;
        input.read_exact(&mut [0; 7][..more_nuls])?;
    }
    Ok(())
}

// constraint: git's variable-width encoding, seven bits a byte from the highest, adds one at each byte that follows
// (git v2.98.0 `varint.c:4-18`)
fn read_offset(input: &mut impl Read) -> io::Result<usize> {
    let mut offset = 0_usize;
    loop {
        let mut byte = [0];
        input.read_exact(&mut byte)?;
        offset |= usize::from(byte[0] & 0x7f);
        if byte[0] & 0x80 == 0 {
            return Ok(offset);
        }
        offset = (offset + 1).checked_mul(0x80).ok_or_else(unreadable)?;
    }
}

// constraint: git refuses an extension it does not know whose name starts with no capital letter, because the entries
// alone are then not what the repository tracks, as in a split index (`link`) and a sparse one (`sdir`)
fn skip_extensions(input: &mut io::Take<impl Read>) -> io::Result<()> {
    while input.limit() > 0 {
        let mut name = [0; 4];
        input.read_exact(&mut name)?;
        let mut size = [0; 4];
        input.read_exact(&mut size)?;
        let size = u64::from(u32::from_be_bytes(size));
        let skipped = io::copy(&mut input.by_ref().take(size), &mut io::sink())?;
        if !name[0].is_ascii_uppercase() || skipped != size {
            return Err(unreadable());
        }
    }
    Ok(())
}

fn unreadable() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "a split index, a sparse index, or no whole index of version 2, 3 or 4",
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_index_file_is_read_again_only_once_it_changed() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let dot_git = dir.path().join(".git");
        let native_path = dot_git.join("index");
        let empty = [b"DIRC\0\0\0\x02\0\0\0\0".as_slice(), &[0; SHA1]].concat();
        fs::create_dir(&dot_git).expect("make the git directory");
        fs::write(&native_path, &empty).expect("write the index");
        // constraint: a stamp is trusted only once its file has not changed for two seconds
        std::thread::sleep(Duration::from_millis(2100));
        let read = |held| {
            Tracked::read(&dot_git, dir.path(), held)
                .expect("a whole index")
                .expect("an index file")
        };

        let first = read(None);
        let unchanged = read(Some(&first));
        fs::write(&native_path, &empty).expect("write the index again");
        let changed = read(Some(&first));

        assert!(Arc::ptr_eq(&first, &unchanged));
        assert!(!Arc::ptr_eq(&first, &changed));
    }
}
