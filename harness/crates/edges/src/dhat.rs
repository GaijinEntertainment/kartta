//! Profiles the heap of one whole build of a tree, every language, with dhat as the global allocator.
//!
//! usage: [DHAT_OUT=<profile.json>] dhat <root> [cache-dir]
//! A cache dir is filled by one build first, so the profiled build is warm. stdout: peak, end and total heap bytes.
//! DHAT_OUT writes the full profile, which `tools/dhatdiff.py` compares by the bytes live at the peak. dhat sees the
//! Rust heap only: tree-sitter's C allocations need the footprint from `parity.py perf` beside it.

use kartta::{BuildOptions, Engine, IgnoreSources};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("usage: dhat <root> [cache-dir]");
    let cache = args.next();
    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    options.content_cache = cache.map(Into::into);
    if options.content_cache.is_some() {
        let warming = Engine::build(std::path::Path::new(&root), &options, kartta_languages::all(), None);
        drop(warming.expect("build"));
    }
    let profiler = match std::env::var_os("DHAT_OUT") {
        Some(out) => dhat::Profiler::builder().file_name(out).build(),
        None => dhat::Profiler::builder().testing().build(),
    };
    let outcome = Engine::build(std::path::Path::new(&root), &options, kartta_languages::all(), None).expect("build");
    let stats = dhat::HeapStats::get();
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    println!(
        "peak_bytes={} peak_blocks={} end_bytes={} end_blocks={} total_bytes={}",
        stats.max_bytes, stats.max_blocks, stats.curr_bytes, stats.curr_blocks, stats.total_bytes
    );
    drop(outcome);
    drop(profiler);
}
