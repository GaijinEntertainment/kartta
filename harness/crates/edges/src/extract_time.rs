//! Times extraction alone for the languages named: every file they claim is read into memory first, then each round
//! extracts every file on one thread, so the figure holds no walk, no read and no graph build.
//!
//! usage: extract-time <root> [rounds=3] [language[,language...]=all]
//! stdout: per language the files and bytes, then per round and language the seconds and the encoded bytes.

use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};

fn main() {
    let usage = "usage: extract-time <root> [rounds=3] [language[,language...]=all]";
    let mut args = std::env::args().skip(1);
    let root = args.next().expect(usage);
    if root == "--help" || root == "-h" {
        println!("{usage}");
        return;
    }
    let rounds: usize = args.next().map_or(3, |rounds| rounds.parse().expect("a round count"));
    let languages = match args.next() {
        Some(names) => kartta_languages::select(names.split(',')).expect("known languages"),
        None => kartta_languages::all(),
    };

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let outcome = Engine::build(std::path::Path::new(&root), &options, Vec::new(), None).expect("build");
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    let index = outcome.engine;
    let paths: Vec<String> = index
        .index()
        .entries()
        .filter(|entry| entry.kind() == kartta::EntryKind::File)
        .map(|entry| entry.path().to_owned())
        .collect();
    let sources: Vec<Vec<Vec<u8>>> = languages
        .iter()
        .map(|language| {
            paths
                .iter()
                .filter(|path| language.claims(path))
                .map(|path| {
                    std::fs::read(std::path::Path::new(&root).join(path))
                        .unwrap_or_else(|error| panic!("{path}: {error}"))
                })
                .collect()
        })
        .collect();
    for (language, files) in languages.iter().zip(&sources) {
        let bytes: usize = files.iter().map(Vec::len).sum();
        println!("{} files {} bytes {bytes}", language.name(), files.len());
    }
    let mut buffer = Vec::new();
    for round in 1..=rounds {
        for (language, files) in languages.iter().zip(&sources) {
            let started = Instant::now();
            let mut encoded = 0usize;
            for source in files {
                buffer.clear();
                language.extract(source).encode(&mut buffer);
                encoded += buffer.len();
            }
            let seconds = started.elapsed().as_secs_f64();
            println!("round {round} {} secs {seconds:.3} encoded {encoded}", language.name());
        }
    }
}
