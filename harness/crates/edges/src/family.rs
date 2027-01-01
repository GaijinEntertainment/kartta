//! What the bins that dump one language family share: their arguments, the family's files and graph, the progress of a
//! long dump and the form of a cell.
//!
//! Each takes `<root> <out.tsv> <language[,language...]>`, then the arguments of its own. The languages of one family,
//! as `typescript,tsx,javascript`, build that family's graph from all of them; of a list over two families the first
//! one's is dumped. A family with no file in the tree dumps no row.
//! Each row is one line of cells with a tab between them. A backslash, tab, line feed or carriage return inside a path,
//! a name or a receiver is written as `\\`, `\t`, `\n` or `\r`, so each row keeps its cells and each cell reads back
//! exactly.

#![allow(dead_code, reason = "each bin takes the parts that it needs")]

use std::borrow::Cow;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::process::exit;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use kartta::{BuildOptions, Engine, Graph, IgnoreSources};
use rayon::prelude::*;

const BATCH: usize = 4096;
/// How often a dump that runs on reports the files it has read.
const REPORT_EVERY: Duration = Duration::from_secs(10);

pub struct Family {
    engine: Engine,
    name: String,
}

impl Family {
    /// The family that the bin's arguments name, built, with the output file and the argument after the shared ones.
    /// Prints `usage` and exits for `--help`, and with status 2 where a shared argument is missing or a name is no
    /// language's.
    pub fn from_args(usage: &str) -> (Self, BufWriter<File>, Option<String>) {
        let mut args = std::env::args().skip(1);
        let root = args.next();
        if matches!(root.as_deref(), Some("--help" | "-h")) {
            println!("{usage}");
            exit(0);
        }
        let (Some(root), Some(out), Some(names)) = (root, args.next(), args.next()) else {
            eprintln!("{usage}");
            exit(2);
        };
        let names: Vec<&str> = names.split(',').collect();
        let languages = kartta_languages::select(&names).unwrap_or_else(|error| {
            eprintln!("{error}\n{usage}");
            exit(2);
        });
        let out = BufWriter::new(File::create(&out).unwrap_or_else(|error| panic!("{out}: {error}")));

        let mut options = BuildOptions::default();
        options.ignore_sources = IgnoreSources::InTree;
        let started = Instant::now();
        let outcome = Engine::build(Path::new(&root), &options, languages, None).expect("build");
        assert!(
            outcome.errors.is_empty(),
            "{} build errors, the first {:?}",
            outcome.errors.len(),
            outcome.errors.first()
        );
        let engine = outcome.engine;
        eprintln!("built in {:.2}s", started.elapsed().as_secs_f64());
        let name = engine
            .languages()
            .find(|&(language, _)| language == names[0])
            .map(|(_, family)| family.to_owned())
            .expect("the engine holds each language it was built from");
        (Self { engine, name }, out, args.next())
    }

    pub fn graph(&self) -> &Graph {
        let (_, graph) = self
            .engine
            .graphs()
            .find(|&(family, _)| family == self.name)
            .expect("the engine holds a graph per family");
        graph
    }

    /// The family's files, in the index's order.
    pub fn files(&self) -> Vec<String> {
        self.engine
            .index()
            .entries()
            .map(|entry| entry.path().to_owned())
            .filter(|path| {
                self.engine
                    .graph_of(path)
                    .is_some_and(|(family, _)| family == self.name)
            })
            .collect()
    }
}

/// Hands `write` what `read` gives for each file, in their order, and reports the files read on stderr every
/// [`REPORT_EVERY`]. Reads a batch of files in parallel and holds no more than its answers.
pub fn each_file<T: Send>(files: &[String], read: impl Fn(&str) -> T + Sync, mut write: impl FnMut(&str, T)) {
    let started = Instant::now();
    let (done, reported) = (AtomicUsize::new(0), Mutex::new(started));
    let read = |path: &String| {
        let answer = read(path);
        let done = done.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut reported) = reported.try_lock()
            && reported.elapsed() >= REPORT_EVERY
        {
            *reported = Instant::now();
            eprintln!(
                "read {done} of {} files in {:.0}s",
                files.len(),
                started.elapsed().as_secs_f64()
            );
        }
        answer
    };
    for batch in files.chunks(BATCH) {
        let answers: Vec<T> = batch.par_iter().map(read).collect();
        for (path, answer) in batch.iter().zip(answers) {
            write(path, answer);
        }
    }
}

pub fn escaped(text: &str) -> Cow<'_, str> {
    if !text.contains(['\\', '\t', '\n', '\r']) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.replace('\\', "\\\\")
            .replace('\t', "\\t")
            .replace('\n', "\\n")
            .replace('\r', "\\r"),
    )
}
