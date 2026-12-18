//! Dumps every definition of one language family's graph, one per line, in each file's outline order: the file, the
//! qualified name, the kind, and the lines it starts and ends on. Two definitions of one name on one line, as a
//! minified bundle holds, are each a row, where `edges` and `sites` select them as one; the file, qualified name and
//! start line are the key those dumps name a definition by, so a reader joins this dump to them on it. A backslash,
//! tab, line feed or carriage return inside a file or a qn is written as `\\`, `\t`, `\n` or `\r`, as the `unbound`
//! bin writes them, so each definition is one row of five fields; a reader unescapes both before it joins them to
//! `edges` and `sites`, which escape only a tab, line feed or carriage return in a path and write a qn raw.
//!
//! usage: defs <root> <out.tsv> [language[,language...]=rust]
//! out.tsv: file \t qn \t kind \t line \t end_line
//! kind is the label answers print for it, as `func`, `method` or `variant`.
//! stderr: build time, definition and file counts.

use std::borrow::Cow;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};
use rayon::prelude::*;

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = "usage: defs <root> <out.tsv> [language,...]";
    let root = args.next().expect(usage);
    let out_path = args.next().expect(usage);
    let names = args.next().unwrap_or_else(|| "rust".to_owned());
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

    let family = engine
        .languages()
        .find(|&(name, _)| name == names[0])
        .map_or(names[0].to_owned(), |(_, family)| family.to_owned());
    let Some((_, graph)) = engine.graphs().find(|(name, _)| *name == family) else {
        eprintln!("no {family} graph");
        return;
    };
    let index = engine.index();
    let mut reader = index.paths();
    let paths: Vec<String> = (0..index.len())
        .filter_map(|at| {
            let path = reader.get(at);
            engine
                .graph_of(path)
                .is_some_and(|(name, _)| name == family)
                .then(|| path.to_owned())
        })
        .collect();
    let lines: Vec<String> = paths
        .par_iter()
        .flat_map_iter(|path| {
            graph
                .outline(path)
                .unwrap_or_default()
                .into_iter()
                .map(|definition| {
                    format!(
                        "{}\t{}\t{}\t{}\t{}",
                        escaped(definition.file),
                        escaped(definition.qualified_name),
                        definition.kind,
                        definition.line,
                        definition.end_line
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();

    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    for line in &lines {
        writeln!(out, "{line}").expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!("definitions={} files={}", lines.len(), paths.len());
}

fn escaped(text: &str) -> Cow<'_, str> {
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
