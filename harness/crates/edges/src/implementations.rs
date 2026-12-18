//! Dumps what `find_usages` reads for each type of one language family that others can name as a parent: the
//! implementors it lists, how many there are, how many implement the type by their method set alone, and the blanket
//! impls that give the type to types the answer cannot list, which its note counts and `find_implementations` places.
//! Each type is selected by its file and its line, as `edges` selects a definition, and asked as kartta-mcp asks: to
//! any depth, listing at most `LISTED`. A type with no implementor and no blanket impl has no row, so a missing row
//! reads as 0.
//!
//! usage: implementations <root> <out.tsv> [language[,language...]=rust]
//! out.tsv: file \t qn \t line \t kind \t listed \t total \t by_method_set [\t blanket:file:line]...
//! listed is at most `LISTED`; total counts every implementor within the depth; by_method_set counts the listed ones
//! that name the type nowhere. Each blanket impl is one column, in path order.
//! stderr: build time, the rows, and the sums of listed, total and blanket impls.
//! A tab, line feed or carriage return inside a path is written as `\t`, `\n` or `\r`, so each row keeps its field
//! count; a backslash is written as it is, so a reader that takes a path field as written reads every other path.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Definition, Engine, Graph, IgnoreSources, Selector, is_parent};
use rayon::prelude::*;

/// The implementors kartta-mcp's `find_usages` reads per type, its `IMPLEMENTORS`.
const LISTED: usize = 500;

fn main() {
    let usage = "usage: implementations <root> <out.tsv> [language,...]";
    let mut args = std::env::args().skip(1);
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
    let per_file: Vec<Vec<(String, [usize; 3])>> = paths
        .par_iter()
        .map(|path| {
            let mut rows = Vec::new();
            let mut seen = HashSet::new();
            for definition in graph.outline(path).unwrap_or_default() {
                if is_parent(definition.kind) && seen.insert((definition.line, definition.qualified_name)) {
                    rows.extend(row(graph, &definition));
                }
            }
            rows
        })
        .collect();

    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    let (mut rows, mut sums) = (0usize, [0usize; 3]);
    for (row, counts) in per_file.into_iter().flatten() {
        rows += 1;
        for (sum, count) in sums.iter_mut().zip(counts) {
            *sum += count;
        }
        writeln!(out, "{row}").expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!(
        "rows={rows} listed={} total={} blanket_impls={}",
        sums[0], sums[1], sums[2]
    );
}

/// The row of `definition`, with its listed, total and blanket impl counts, or `None` where the selector reaches
/// another type or the answer holds no implementor and no blanket impl.
fn row(graph: &Graph, definition: &Definition<'_>) -> Option<(String, [usize; 3])> {
    let selector = Selector::new(definition.qualified_name, Some(definition.file))
        .with_line(Some(definition.line))
        .with_candidate_limit(0);
    let answer = graph.implementations(selector, u32::MAX, LISTED)?;
    let ty = answer.root;
    if (ty.file, ty.line, ty.qualified_name) != (definition.file, definition.line, definition.qualified_name)
        || (answer.total == 0 && answer.blanket_impls.is_empty())
    {
        return None;
    }
    let by_method_set = answer
        .found
        .iter()
        .filter(|implementor| implementor.by_method_set)
        .count();
    let mut row = format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{by_method_set}",
        escaped(ty.file),
        ty.qualified_name,
        ty.line,
        ty.kind,
        answer.found.len(),
        answer.total
    );
    for blanket in &answer.blanket_impls {
        write!(row, "\tblanket:{}:{}", escaped(blanket.file), blanket.line).expect("a String");
    }
    Some((row, [answer.found.len(), answer.total, answer.blanket_impls.len()]))
}

fn escaped(text: &str) -> Cow<'_, str> {
    if !text.contains(['\t', '\n', '\r']) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r"))
}
