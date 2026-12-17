//! Dumps every caller-callee pair of one language family's graph, a definition's call of itself included, one per
//! line, with the confidence of the tier that bound it. Each definition is selected by its file and its line, so two
//! definitions of one name in one file, as C++ overloads or a template and its specialization, each answer for their
//! own calls.
//!
//! usage: edges <root> <out.tsv> [language[,language...]=rust]
//! The languages of one family, as `typescript,tsx,javascript`, build that family's graph from all of them.
//! out.tsv: caller_file \t caller_qn \t caller_line \t callee_file \t callee_qn \t callee_line \t confidence \t line
//! \t kind
//! kind is the callee's kind as answers label it: func, method, class, field, alias and the rest.
//! stderr: build time, resolution summary.

use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources, Limits, Selector};
use rayon::prelude::*;

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("usage: edges <root> <out.tsv> [language]");
    let out_path = args.next().expect("usage: edges <root> <out.tsv> [language]");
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

    let language = engine
        .languages()
        .find(|&(name, _)| name == names[0])
        .map_or(names[0].to_owned(), |(_, family)| family.to_owned());
    let Some((_, graph)) = engine.graphs().find(|(family, _)| *family == language) else {
        eprintln!("no {language} graph");
        return;
    };
    let resolved = Instant::now();
    let resolution = graph.resolution(0);
    eprintln!(
        "resolution in {:.3}s: sites={} edges={} bound={:?} misses={:?}",
        resolved.elapsed().as_secs_f64(),
        resolution.sites,
        resolution.edges,
        resolution.bound,
        resolution.misses
    );

    let paths: Vec<String> = engine
        .index()
        .entries()
        .map(|entry| entry.path().to_owned())
        .filter(|path| engine.graph_of(path).is_some_and(|(family, _)| family == language))
        .collect();
    let per_file: Vec<(Vec<String>, Vec<(String, u32, String)>, usize)> = paths
        .par_iter()
        .map(|path| {
            let mut lines = Vec::new();
            let mut roots = Vec::new();
            let mut unresolved = 0;
            let mut seen = HashSet::new();
            for definition in graph.outline(path).unwrap_or_default() {
                let selector = Selector::new(definition.qualified_name, Some(path)).with_line(Some(definition.line));
                let Some(walk) = graph.callees(selector, Limits::new(1)) else {
                    continue;
                };
                let root = walk.root;
                if !seen.insert((root.file.to_owned(), root.line, root.qualified_name.to_owned())) {
                    continue;
                }
                roots.push((root.file.to_owned(), root.line, root.qualified_name.to_owned()));
                unresolved += walk.unresolved;
                for reached in &walk.reached {
                    let callee = reached.symbol;
                    lines.push(format!(
                        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        root.file,
                        root.qualified_name,
                        root.line,
                        callee.file,
                        callee.qualified_name,
                        callee.line,
                        reached.confidence,
                        reached.line,
                        callee.kind.label()
                    ));
                }
                if let Some(itself) = walk.self_call {
                    lines.push(format!(
                        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        root.file,
                        root.qualified_name,
                        root.line,
                        root.file,
                        root.qualified_name,
                        root.line,
                        itself.confidence,
                        itself.line,
                        root.kind.label()
                    ));
                }
            }
            (lines, roots, unresolved)
        })
        .collect();

    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    let mut all_roots = HashSet::new();
    let (mut pairs, mut unresolved) = (0usize, 0usize);
    for (lines, roots, file_unresolved) in per_file {
        all_roots.extend(roots);
        unresolved += file_unresolved;
        for line in lines {
            pairs += 1;
            writeln!(out, "{line}").expect("the output file");
        }
    }
    out.flush().expect("the output file");
    eprintln!("pairs={pairs} unresolved={unresolved} roots={}", all_roots.len());
}
