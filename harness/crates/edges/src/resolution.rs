//! Times resolving every call site of one language: builds the engine once, then resolves the whole graph `runs` times
//! and prints the fastest and the median.
//!
//! usage: resolution <root> <language> <runs>

use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("usage: resolution <root> <language> <runs>");
    let language = args.next().expect("usage: resolution <root> <language> <runs>");
    let runs: usize = args.next().map_or(21, |runs| runs.parse().expect("a count"));

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let languages = kartta_languages::select([language.as_str()]).expect("a known language");
    let outcome = Engine::build(std::path::Path::new(&root), &options, languages, None).expect("build");
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    let engine = outcome.engine;
    let (_, graph) = engine
        .graphs()
        .find(|(family, _)| *family == language)
        .expect("the language's graph");

    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            let resolution = graph.resolution(0);
            std::hint::black_box(resolution.edges);
            started.elapsed().as_secs_f64()
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "sites resolved: best {:.4}s median {:.4}s over {runs} runs",
        times[0],
        times[runs / 2]
    );
}
