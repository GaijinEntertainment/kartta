//! Builds the engine for the languages named once, with no query, and exits without dropping it, so a run under
//! `tools/timeab.py` counts the build's instructions and footprint alone.
//!
//! usage: build-time <root> [language[,language...]=rust]
//! stdout: the build's seconds and the errors it reported.

use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};

fn main() {
    let usage = "usage: build-time <root> [language[,language...]=rust]";
    let mut args = std::env::args().skip(1);
    let root = args.next().expect(usage);
    if root == "--help" || root == "-h" {
        println!("{usage}");
        return;
    }
    let names = args.next().unwrap_or_else(|| "rust".to_owned());
    let languages = kartta_languages::select(names.split(',')).expect("known languages");

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let started = Instant::now();
    let outcome = Engine::build(std::path::Path::new(&root), &options, languages, None).expect("build");
    println!("built in {:.3}s, {} errors", started.elapsed().as_secs_f64(), outcome.errors.len());
    std::process::exit(0);
}
