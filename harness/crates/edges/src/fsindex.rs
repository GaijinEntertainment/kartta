//! Times builds of the repository file index alone over a tree, with a content index in memory and a content cache:
//! the first build fills an empty cache directory, the rest read it. A directory an earlier run filled serves the first
//! build too, as its cache figures show; that is how several runs over several trees fill one cache with several
//! packs. No language runs, so the figures are kartta-fs's own, as a consumer of that crate alone pays them. `none` as
//! the cache directory builds with no cache, every build scanning every file. `--skip-merge` leaves each build's merge
//! of the cache to another build, so a build's time holds no merge; the `merge` bin times one alone.
//!
//! usage: fsindex <root> <cache-dir|none> <runs> [--skip-merge]
//! stdout: per build its seconds, entries, what the content index holds and what the cache did for it; then
//! the fastest and the median of the builds after the first.

use std::time::Instant;

use kartta_fs::{BuildOptions, ContentIndexStorage, IgnoreSources, Index};

fn main() {
    let usage = "usage: fsindex <root> <cache-dir|none> <runs> [--skip-merge]";
    let mut args = std::env::args().skip(1);
    let root = args.next().expect(usage);
    let cache = args.next().expect(usage);
    let runs: usize = args.next().expect(usage).parse().expect("a count");
    let skip_merge = match args.next().as_deref() {
        None => false,
        Some("--skip-merge") => true,
        Some(_) => panic!("{usage}"),
    };

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    options.content_index = Some(ContentIndexStorage::Memory);
    options.content_cache = (cache != "none").then(|| cache.into());
    options.content_cache_skip_merge = skip_merge;
    let mut later = Vec::new();
    for run in 0..=runs {
        let started = Instant::now();
        let outcome = Index::build(&root, &options).expect("build");
        let secs = started.elapsed().as_secs_f64();
        assert!(
            outcome.errors.is_empty(),
            "{} build errors, the first {:?}",
            outcome.errors.len(),
            outcome.errors.first()
        );
        let index = &outcome.index;
        println!(
            "build {run}: {secs:.3}s entries={} content_index={:?} cache={:?}",
            index.len(),
            index.content_index_stats(),
            index.content_cache_stats()
        );
        drop(outcome);
        if run > 0 {
            later.push(secs);
        }
    }
    later.sort_by(f64::total_cmp);
    if let Some(best) = later.first() {
        println!("later best {best:.3}s median {:.3}s", later[later.len() / 2]);
    }
}
