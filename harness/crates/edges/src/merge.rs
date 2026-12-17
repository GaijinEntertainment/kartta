//! Times `kartta_cache::Store::merge` alone over a copy of a content cache directory, so every round merges the same
//! packs and the directory itself is left as it was. Each round copies the files directly in the directory into
//! `<cache-dir>.merge-copy`, with the modification times that decide what the merge removes as an orphan or an
//! unreadable pack, opens a store there, times one merge, and removes the copy; only the merge is timed. A pack's
//! entries carry the time they were published, so a copy expires what the directory would. Every round reads the
//! directory again, so run it on a cache no build writes meanwhile: a merge there can remove a pack mid-copy.
//!
//! usage: merge <cache-dir> <rounds> [ttl-seconds=a week]
//! stdout: the packs and entries the store opened with, then per round the merge's milliseconds and what it did; then
//! the fastest and the median.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use kartta_cache::{DEFAULT_TTL, Store};

fn main() {
    let usage = "usage: merge <cache-dir> <rounds> [ttl-seconds]";
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect(usage);
    let rounds: usize = args.next().expect(usage).parse().expect("a count");
    let ttl = args
        .next()
        .map_or(DEFAULT_TTL, |secs| Duration::from_secs(secs.parse().expect("seconds")));
    let copy = format!("{dir}.merge-copy");

    let mut times = Vec::new();
    for round in 0..rounds {
        copy_files(Path::new(&dir), Path::new(&copy));
        let store = Store::open(&copy).expect("the copy opens");
        if round == 0 {
            let stats = store.stats();
            println!("packs={} entries={}", stats.packs, stats.entries);
        }
        let started = Instant::now();
        let merged = store.merge(ttl);
        let ms = started.elapsed().as_secs_f64() * 1e3;
        drop(store);
        fs::remove_dir_all(&copy).expect("the copy goes");
        let merged = merged.expect("the merge");
        println!("round {round}: {ms:.2}ms {merged:?}");
        times.push(ms);
    }
    times.sort_by(f64::total_cmp);
    if let Some(best) = times.first() {
        println!("best {best:.2}ms median {:.2}ms", times[times.len() / 2]);
    }
}

/// Copies each file directly in `from` into a new `to`, with its modification time.
fn copy_files(from: &Path, to: &Path) {
    fs::create_dir(to).expect("the copy's directory, which must not exist yet");
    for entry in fs::read_dir(from).expect("the cache directory") {
        let entry = entry.expect("a directory entry");
        if !entry.file_type().expect("its type").is_file() {
            continue;
        }
        let target = to.join(entry.file_name());
        fs::copy(entry.path(), &target).expect("a copied file");
        let modified = entry.metadata().expect("its metadata").modified().expect("its time");
        fs::File::options()
            .write(true)
            .open(&target)
            .and_then(|file| file.set_modified(modified))
            .expect("the copy's time");
    }
}
