//! Times builds of every language over a tree from a content cache: the first build fills the cache, the rest read it.
//!
//! usage: warm <root> <cache-dir> <runs>
//! stdout: each build's seconds, then the fastest of the warm ones.

use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("usage: warm <root> <cache-dir> <runs>");
    let cache = args.next().expect("usage: warm <root> <cache-dir> <runs>");
    let runs: usize = args.next().map_or(5, |runs| runs.parse().expect("a count"));

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    options.content_cache = Some(cache.into());
    let mut warm = Vec::new();
    for run in 0..=runs {
        let started = Instant::now();
        let outcome =
            Engine::build(std::path::Path::new(&root), &options, kartta_languages::all(), None).expect("build");
        let secs = started.elapsed().as_secs_f64();
        assert!(
            outcome.errors.is_empty(),
            "{} build errors, the first {:?}",
            outcome.errors.len(),
            outcome.errors.first()
        );
        std::hint::black_box(outcome.engine.index().len());
        drop(outcome);
        println!("build {run}: {secs:.3}s");
        if run > 0 {
            warm.push(secs);
        }
    }
    warm.sort_by(f64::total_cmp);
    println!("warm best {:.3}s median {:.3}s", warm[0], warm[warm.len() / 2]);
}
