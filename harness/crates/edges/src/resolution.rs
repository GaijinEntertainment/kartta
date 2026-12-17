//! Times resolving every call site of one language family's graph: builds the engine once, then resolves the whole
//! graph `runs` times and prints the call sites it resolved, the fastest and the median. The languages of one family,
//! as `java,kotlin`, build that family's graph from all of them.
//!
//! usage: resolution <root> <language[,language...]> <runs>

use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = "usage: resolution <root> <language[,language...]> <runs>";
    let root = args.next().expect(usage);
    let names = args.next().expect(usage);
    let names: Vec<&str> = names.split(',').collect();
    let runs: usize = args.next().map_or(21, |runs| runs.parse().expect("a count"));

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let languages = kartta_languages::select(&names).expect("known languages");
    let outcome = Engine::build(std::path::Path::new(&root), &options, languages, None).expect("build");
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    let engine = outcome.engine;
    let family = engine
        .languages()
        .find(|&(name, _)| name == names[0])
        .map_or(names[0], |(_, family)| family);
    let (_, graph) = engine
        .graphs()
        .find(|(name, _)| *name == family)
        .expect("a graph of the family: the tree holds none of its files otherwise");

    let mut sites = 0;
    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            sites = std::hint::black_box(graph.resolution(0).sites);
            started.elapsed().as_secs_f64()
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "{sites} call sites resolved: best {:.4}s median {:.4}s over {runs} runs",
        times[0],
        times[runs / 2]
    );
}
