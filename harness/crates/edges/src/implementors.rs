//! Dumps every direct implementor pair of one language family's graph: each type `implementations` answers for at
//! depth 1, selected by its file and line, with each type that names it as a parent. The columns follow `edges`, so
//! `edges/tools/delta.py` compares two dumps: the implementor stands as the caller, the type as the callee.
//!
//! usage: implementors <root> <out.tsv> [language[,language...]=typescript,tsx,javascript]
//! out.tsv: impl_file \t impl_qn \t impl_line \t type_file \t type_qn \t type_line \t 0 \t impl_line
//! stderr: build time, pair and type counts.
//! A tab, line feed or carriage return inside a path is written as `\t`, `\n` or `\r`, so each row keeps its field
//! count; a backslash is written as it is, so a reader that takes a path field as written reads every other path.

use std::borrow::Cow;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources, Selector, is_parent};
use rayon::prelude::*;

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = "usage: implementors <root> <out.tsv> [language,...]";
    let root = args.next().expect(usage);
    let out_path = args.next().expect(usage);
    let names = args.next().unwrap_or_else(|| "typescript,tsx,javascript".to_owned());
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
    let queried = Instant::now();
    let per_file: Vec<(Vec<String>, usize)> = paths
        .par_iter()
        .map(|path| {
            let mut lines = Vec::new();
            let mut types = 0;
            for definition in graph.outline(path).unwrap_or_default() {
                if !is_parent(definition.kind) {
                    continue;
                }
                let selector = Selector::new(definition.qualified_name, Some(path)).with_line(Some(definition.line));
                let Some(answer) = graph.implementations(selector, 1, usize::MAX) else {
                    continue;
                };
                let ty = answer.root;
                if (ty.file, ty.line, ty.qualified_name)
                    != (definition.file, definition.line, definition.qualified_name)
                {
                    continue;
                }
                types += 1;
                let type_file = escaped(ty.file);
                for implementor in &answer.found {
                    let symbol = implementor.symbol;
                    lines.push(format!(
                        "{}\t{}\t{}\t{}\t{}\t{}\t0\t{}",
                        escaped(symbol.file),
                        symbol.qualified_name,
                        symbol.line,
                        type_file,
                        ty.qualified_name,
                        ty.line,
                        symbol.line
                    ));
                }
            }
            (lines, types)
        })
        .collect();
    eprintln!("queried in {:.2}s", queried.elapsed().as_secs_f64());

    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    let (mut pairs, mut types) = (0usize, 0usize);
    for (lines, file_types) in per_file {
        types += file_types;
        for line in lines {
            pairs += 1;
            writeln!(out, "{line}").expect("the output file");
        }
    }
    out.flush().expect("the output file");
    eprintln!("pairs={pairs} types={types}");
}

fn escaped(text: &str) -> Cow<'_, str> {
    if !text.contains(['\t', '\n', '\r']) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r"))
}
