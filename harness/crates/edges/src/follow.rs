//! Times what a followed engine pays when one manifest's content changes: builds an engine with stamps over every
//! language, then, each round, appends a comment to the manifest, refreshes that path, restores the bytes and
//! refreshes again.
//!
//! usage: follow <root> <manifest, root-relative> <rounds>
//! stdout: one line per refresh: round, edit|restore, seconds, extracted, resolved again, reconfigured languages.

use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};

struct Restore {
    path: std::path::PathBuf,
    original: Vec<u8>,
}

impl Drop for Restore {
    fn drop(&mut self) {
        std::fs::write(&self.path, &self.original).expect("the manifest is restored");
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("usage: follow <root> <manifest> <rounds>");
    let manifest = args.next().expect("usage: follow <root> <manifest> <rounds>");
    let rounds: usize = args.next().map_or(3, |rounds| rounds.parse().expect("a count"));

    let path = std::path::Path::new(&root).join(&manifest);
    // a second run on the tree would take this run's edit for the original and write it back
    let lock = std::fs::File::open(&path).expect("the manifest is opened");
    lock.lock().expect("the manifest is locked");

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    options.stamps = true;
    let started = Instant::now();
    let outcome = Engine::build(std::path::Path::new(&root), &options, kartta_languages::all(), None).expect("build");
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    let mut engine = outcome.engine;
    println!("built in {:.2}s", started.elapsed().as_secs_f64());

    let restore = Restore {
        original: std::fs::read(&path).expect("the manifest is read"),
        path,
    };
    for round in 0..rounds {
        for (step, content) in [
            (
                "edit",
                [restore.original.as_slice(), format!("\n# round {round}\n").as_bytes()].concat(),
            ),
            ("restore", restore.original.clone()),
        ] {
            std::thread::sleep(std::time::Duration::from_millis(1100));
            std::fs::write(&restore.path, content).expect("the manifest is written");
            let refreshing = Instant::now();
            let refresh = engine.refresh_paths([manifest.as_str()], None).expect("refresh");
            println!(
                "round={round} {step} {:.3}s extracted={} resolved_again={} reconfigured={:?}",
                refreshing.elapsed().as_secs_f64(),
                refresh.extracted,
                refresh.resolved_again,
                refresh.reconfigured
            );
        }
    }
}
