//! Dumps every resolved include of one language family's graph: each file `dependents` answers for at depth 1, with
//! the file that includes it. The columns follow `edges`, so `edges/tools/delta.py` compares two dumps: the including
//! file stands as the caller, the included file as the callee.
//!
//! usage: includes <root> <out.tsv> [language[,language...]=php]
//! out.tsv: includer_file \t includes \t 0 \t included_file \t file \t 0 \t 0 \t 0
//! stderr: build time, include and file counts.
//! A tab, line feed or carriage return inside a path is written as `\t`, `\n` or `\r`, so each row keeps its field
//! count; a backslash is written as it is, so a reader that takes a path field as written reads every other path.

use std::borrow::Cow;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};
use rayon::prelude::*;

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = "usage: includes <root> <out.tsv> [language,...]";
    let root = args.next().expect(usage);
    let out_path = args.next().expect(usage);
    let names = args.next().unwrap_or_else(|| "php".to_owned());
    let names: Vec<&str> = names.split(',').collect();

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let started = Instant::now();
    let languages = kartta_languages::select(&names).expect("known languages");
    let outcome = Engine::build(std::path::Path::new(&root), &options, languages, None).expect("build");
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    let engine = outcome.engine;
    eprintln!("built in {:.2}s", started.elapsed().as_secs_f64());

    let language = engine
        .languages()
        .find(|&(name, _)| name == names[0])
        .map_or(names[0].to_owned(), |(_, family)| family.to_owned());
    let Some((_, graph)) = engine.graphs().find(|(family, _)| *family == language) else {
        eprintln!("no {language} graph");
        return;
    };
    let paths: Vec<String> = engine
        .index()
        .entries()
        .map(|entry| entry.path().to_owned())
        .filter(|path| engine.graph_of(path).is_some_and(|(family, _)| family == language))
        .collect();
    let lines: Vec<String> = paths
        .par_iter()
        .flat_map_iter(|path| {
            let found = graph.dependents(path, 1, 0).map(|answer| answer.found).unwrap_or_default();
            let included = escaped(path);
            found
                .into_iter()
                .map(|includer| format!("{}\tincludes\t0\t{included}\tfile\t0\t0\t0", escaped(includer.file)))
                .collect::<Vec<_>>()
        })
        .collect();

    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    for line in &lines {
        writeln!(out, "{line}").expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!("includes={} files={}", lines.len(), paths.len());
}

fn escaped(text: &str) -> Cow<'_, str> {
    if !text.contains(['\t', '\n', '\r']) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r"))
}
