use std::ops::AddAssign;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::store::Merged;

/// What a [`Store`](crate::Store), the writers it handed out and its merges did since it opened.
///
/// Each count only grows for the life of the store, so a caller that reads them now and again derives rates from the
/// differences. Counts of several stores add up with `+=`, as when a caller opens a store for each build and keeps one
/// total across them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub struct Counts {
    /// Lookups a sound entry answered.
    pub hits: u64,
    /// Payload bytes those lookups lent.
    pub hit_bytes: u64,
    /// Lookups no mapped pack holds an entry for. A changed byte in an entry's key makes the entry look absent, so its
    /// lookups count here.
    pub misses: u64,
    /// Lookups whose key only entries hold whose payload lies outside their pack or fails its check, answered as
    /// misses.
    pub damaged: u64,
    /// Entries the writers published: the distinct keys of each pack a writer published, or found already in place.
    pub published: u64,
    /// Payload bytes of those entries.
    pub published_bytes: u64,
    /// Entries a writer was given and did not publish: each insert that returned an error, and each entry a writer held
    /// when its publish failed or it was dropped before publishing. A key inserted again counts here when that insert
    /// fails, though the copy its first insert gave the writer is published.
    pub unpublished: u64,
    /// Packs the merges merged, as [`Merged::packs`] counts them.
    pub merged: u64,
    /// Entries past their time to live the merges removed, as [`Merged::expired`] counts them.
    pub expired: u64,
    /// Temporary files of writers that never published that the merges removed, as [`Merged::orphans`] counts them.
    pub orphans: u64,
    /// Files with the pack extension the store did not map that the merges removed, as [`Merged::unreadable`] counts
    /// them.
    pub unreadable: u64,
    /// Files the merges meant to remove and could not, which stay in the directory: merged packs, temporary files and
    /// unmapped packs, as [`Merged::left_in_place`], [`Merged::orphans_left`] and [`Merged::unreadable_left`] count
    /// them.
    pub unremoved: u64,
}

impl AddAssign for Counts {
    fn add_assign(&mut self, other: Self) {
        let Self {
            hits,
            hit_bytes,
            misses,
            damaged,
            published,
            published_bytes,
            unpublished,
            merged,
            expired,
            orphans,
            unreadable,
            unremoved,
        } = other;
        self.hits += hits;
        self.hit_bytes += hit_bytes;
        self.misses += misses;
        self.damaged += damaged;
        self.published += published;
        self.published_bytes += published_bytes;
        self.unpublished += unpublished;
        self.merged += merged;
        self.expired += expired;
        self.orphans += orphans;
        self.unreadable += unreadable;
        self.unremoved += unremoved;
    }
}

#[derive(Debug, Default)]
pub(crate) struct Tally {
    hits: AtomicU64,
    hit_bytes: AtomicU64,
    misses: AtomicU64,
    damaged: AtomicU64,
    published: AtomicU64,
    published_bytes: AtomicU64,
    unpublished: AtomicU64,
    merged: AtomicU64,
    expired: AtomicU64,
    orphans: AtomicU64,
    unreadable: AtomicU64,
    unremoved: AtomicU64,
}

impl Tally {
    pub(crate) fn hit(&self, bytes: usize) {
        add(&self.hits, 1);
        add(&self.hit_bytes, wide(bytes));
    }

    pub(crate) fn miss(&self, damaged: bool) {
        add(if damaged { &self.damaged } else { &self.misses }, 1);
    }

    pub(crate) fn published(&self, entries: usize, bytes: u64) {
        add(&self.published, wide(entries));
        add(&self.published_bytes, bytes);
    }

    pub(crate) fn unpublished(&self, entries: usize) {
        add(&self.unpublished, wide(entries));
    }

    pub(crate) fn swept(&self, swept: &Merged) {
        add(&self.orphans, swept.orphans);
        add(&self.unreadable, swept.unreadable);
        add(&self.unremoved, swept.orphans_left + swept.unreadable_left);
    }

    pub(crate) fn merged(&self, merged: &Merged) {
        add(&self.merged, merged.packs);
        add(&self.expired, merged.expired);
        add(&self.unremoved, merged.left_in_place);
    }

    pub(crate) fn counts(&self) -> Counts {
        Counts {
            hits: read(&self.hits),
            hit_bytes: read(&self.hit_bytes),
            misses: read(&self.misses),
            damaged: read(&self.damaged),
            published: read(&self.published),
            published_bytes: read(&self.published_bytes),
            unpublished: read(&self.unpublished),
            merged: read(&self.merged),
            expired: read(&self.expired),
            orphans: read(&self.orphans),
            unreadable: read(&self.unreadable),
            unremoved: read(&self.unremoved),
        }
    }
}

fn add(count: &AtomicU64, by: u64) {
    if by > 0 {
        count.fetch_add(by, Ordering::Relaxed);
    }
}

fn read(count: &AtomicU64) -> u64 {
    count.load(Ordering::Relaxed)
}

fn wide(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}
