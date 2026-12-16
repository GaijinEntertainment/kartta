//! Dumps each definition of one language family whose name has calls or uses that bound no definition because several
//! may be meant: the `ambiguous=` count `find_references` prints on it, split into the calls, the count
//! `find_callers`, `impact_of_edit` and `impact_of_change` print, and the uses on a value. Each definition is
//! selected by its file and its line, as `edges` selects it; a definition whose count is 0 has no row, so a missing row
//! reads as 0. It asks `find_references`' query per definition, as `sites` does, so it costs what a `sites` dump
//! costs.
//!
//! usage: ambiguous <root> <out.tsv> [language[,language...]=rust]
//! out.tsv: file \t qn \t line \t ambiguous \t calls \t uses [\t site]...
//! Each site is `kind:file:line`, kind `call` or a use's access (read, write, update, type), the first 20 the answer
//! lists in its order, as kartta-mcp's `AMBIGUOUS_LISTED` caps them. A backslash, tab, line feed or carriage return
//! inside a file or a qn is written as `\\`, `\t`, `\n` or `\r`, as the `unbound` bin writes them.
//! stderr: build time, the rows, the sums of the three counts, and `unsplit=`, the rows whose calls and uses do not add
//! up to the count.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Definition, Engine, Graph, IgnoreSources, Selector, SiteQuery};
use rayon::prelude::*;

const LISTED: usize = 20;

fn main() {
    let usage = "usage: ambiguous <root> <out.tsv> [language,...]";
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

    let paths: Vec<String> = engine
        .index()
        .entries()
        .map(|entry| entry.path().to_owned())
        .filter(|path| engine.graph_of(path).is_some_and(|(name, _)| name == family))
        .collect();
    let per_file: Vec<Vec<(String, [usize; 3])>> = paths
        .par_iter()
        .map(|path| {
            let mut rows = Vec::new();
            let mut seen = HashSet::new();
            for definition in graph.outline(path).unwrap_or_default() {
                if seen.insert((definition.line, definition.qualified_name)) {
                    rows.extend(row(graph, path, &definition));
                }
            }
            rows
        })
        .collect();

    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    let (mut rows, mut sums, mut unsplit) = (0usize, [0usize; 3], 0usize);
    for (row, [ambiguous, calls, uses]) in per_file.into_iter().flatten() {
        rows += 1;
        sums[0] += ambiguous;
        sums[1] += calls;
        sums[2] += uses;
        unsplit += usize::from(calls + uses != ambiguous);
        writeln!(out, "{row}").expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!(
        "rows={rows} ambiguous={} calls={} uses={} unsplit={unsplit}",
        sums[0], sums[1], sums[2]
    );
}

/// The row of `definition`, the one of its name in `path` that starts on its line, with its count, its calls and its
/// uses, or `None` where the selector reaches another definition or the count is 0.
fn row(graph: &Graph, path: &str, definition: &Definition<'_>) -> Option<(String, [usize; 3])> {
    let selector = Selector::new(definition.qualified_name, Some(path)).with_line(Some(definition.line));
    let references = graph.references(selector, SiteQuery::new(usize::MAX))?;
    let target = references.symbol;
    if references.ambiguous == 0 || target.file != path || target.line != definition.line {
        return None;
    }
    let calls = references.ambiguous_sites.iter().filter(|site| site.call).count();
    let uses = references.ambiguous_sites.len() - calls;
    let mut row = format!(
        "{}\t{}\t{}\t{}\t{calls}\t{uses}",
        escaped(target.file),
        escaped(target.qualified_name),
        target.line,
        references.ambiguous
    );
    for site in references.ambiguous_sites.iter().take(LISTED) {
        let kind = if site.call { "call" } else { site.access.label() };
        write!(row, "\t{kind}:{}:{}", escaped(site.site_of.file), site.line).expect("a String");
    }
    Some((row, [references.ambiguous, calls, uses]))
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
