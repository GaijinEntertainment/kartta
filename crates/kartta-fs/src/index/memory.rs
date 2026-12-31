use std::path::Path;

use crate::content_index::ContentIndexStorage;
use crate::entry::EntryKind;
use crate::index::{Block, Index};
use crate::stamp::Stamp;
use crate::tracked::Tracked;
use crate::worktree::Checkout;

/// The bytes an index holds, as [`Index::memory`] sums them when asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub struct IndexMemory {
    /// The bytes the index allocated for its entries and what it knows of them, the content index apart: their
    /// paths, kinds, sizes, binary verdicts, stamps and content ids, the rules it was built with, and the list of the
    /// files git tracks, about five bytes a file beside its path.
    pub allocated: usize,
    /// The bytes the content index allocated: the whole index where it is kept in memory, and wherever it is kept, the
    /// records that find each segment's lists and the text files it holds nothing of.
    pub content_index_allocated: usize,
    /// The bytes of the content index mapped from its scratch file, where it is kept mapped. The system keeps resident
    /// only the pages searches read and gives them back under pressure, so this bounds what they cost.
    pub content_index_mapped: usize,
}

impl Index {
    /// The bytes this index holds, summed over its structures when asked, each block at the size the index asked for
    /// rather than what the allocator rounded it up to. The threads the index runs on are not counted: the system maps
    /// their stacks, and their queues are the thread pool's own. Nothing is kept between calls, and the cost is one
    /// pass over the symlinks, the worktrees, the ignored directories held for a tracked file and the content index's
    /// segments.
    #[must_use]
    pub fn memory(&self) -> IndexMemory {
        // constraint: every field named, so a field added to the index is counted or named here as holding no heap
        let Self {
            root,
            suffixes,
            blocks,
            offsets,
            shared,
            overflow,
            kinds,
            symlink_targets,
            inspection,
            ignore_sources: _,
            pruned_names,
            binary_extensions,
            first_content_id: _,
            next_content_id: _,
            content_positions,
            content_stamps,
            content_storage,
            content_failure,
            content_cache,
            content_cache_ttl: _,
            content_cache_skip_merge: _,
            cache_stats: _,
            content,
            pool: _,
            checkout:
                Checkout {
                    worktrees,
                    ignored_dirs,
                    tracked,
                },
        } = self;
        let path_bytes = |path: &Path| path.as_os_str().len();
        let symlinks: usize = symlink_targets.iter().map(|(_, target)| target.len()).sum();
        let named_dirs = |dirs: &Vec<Box<str>>| {
            dirs.capacity() * size_of::<Box<str>>()
                + dirs.iter().map(|dir| dir.len()).sum::<usize>()
        };
        let (content_index_allocated, content_index_mapped) = content.memory();
        IndexMemory {
            allocated: path_bytes(root)
                + suffixes.len()
                + blocks.capacity() * size_of::<Block>()
                + offsets.capacity() * size_of::<u16>()
                + shared.capacity()
                + (overflow.offsets.capacity() + overflow.shared.capacity())
                    * size_of::<(usize, usize)>()
                + kinds.capacity() * size_of::<EntryKind>()
                + symlink_targets.capacity() * size_of::<(usize, Box<str>)>()
                + symlinks
                + inspection.allocated_bytes()
                + pruned_names.allocated_bytes()
                + binary_extensions.allocated_bytes()
                + size_of_val(&**content_positions)
                + content_stamps.as_deref().map_or(0, size_of_val::<[Stamp]>)
                + content_storage
                    .as_ref()
                    .and_then(ContentIndexStorage::dir)
                    .map_or(0, path_bytes)
                + content_failure.as_deref().map_or(0, str::len)
                + content_cache.as_deref().map_or(0, path_bytes)
                + named_dirs(worktrees)
                + named_dirs(ignored_dirs)
                + tracked.as_deref().map_or(0, Tracked::allocated_bytes),
            content_index_allocated,
            content_index_mapped,
        }
    }
}
