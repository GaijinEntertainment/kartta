//! Dumps every use of one language family's definitions outside a call, one line per site and way of touching the
//! symbol, with the confidence of the tier that bound it. Calls are the `edges` dump's. Each definition is selected by
//! its file and its line, as `edges` selects it.
//!
//! usage: sites <root> <out.tsv> [language[,language...]=rust] [ms.tsv]
//! out.tsv: site_file \t site_qn \t site_line \t target_file \t target_qn \t target_line \t confidence \t line
//! \t access \t kind
//! site_line is the line the using definition starts on; line is the line of the use; access is read, write, update
//! or type; kind is the target's kind as answers label it: func, method, class, field, alias and the rest.
//! `harness edges delta` keys these rows by the use's line and access, so each site compares on its own.
//! ms.tsv, when given: path \t ms, the milliseconds each file of the family took to list its definitions' uses, in the
//! index's order, for a dump that runs long.
//! stderr: build time, resolution summary, and the sum over definitions of the uses no definition took.
//! A tab, line feed or carriage return inside a path is written as `\t`, `\n` or `\r`, so each row keeps its field
//! count; a backslash is written as it is, so a reader that takes a path field as written reads every other path.

use std::borrow::Cow;
use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources, Selector, SiteQuery};
use rayon::prelude::*;

fn main() {
    let usage = "usage: sites <root> <out.tsv> [language,...] [ms.tsv]";
    let mut args = std::env::args().skip(1);
    let root = args.next().expect(usage);
    let out_path = args.next().expect(usage);
    let names = args.next().unwrap_or_else(|| "rust".to_owned());
    let ms_path = args.next();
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
    let resolution = graph.resolution(0);
    eprintln!(
        "sites={} edges={} bound={:?} misses={:?}",
        resolution.sites, resolution.edges, resolution.bound, resolution.misses
    );

    let paths: Vec<String> = engine
        .index()
        .entries()
        .map(|entry| entry.path().to_owned())
        .filter(|path| engine.graph_of(path).is_some_and(|(name, _)| name == family))
        .collect();
    let timed = ms_path.is_some();
    let per_file: Vec<_> = paths
        .par_iter()
        .map(|path| {
            let started = timed.then(Instant::now);
            let mut uses = Vec::new();
            let mut ambiguous = 0;
            let mut seen = HashSet::new();
            for definition in graph.outline(path).unwrap_or_default() {
                if !seen.insert((definition.line, definition.qualified_name)) {
                    continue;
                }
                let selector = Selector::new(definition.qualified_name, Some(path)).with_line(Some(definition.line));
                let Some(references) = graph.references(selector, SiteQuery::new(usize::MAX)) else {
                    continue;
                };
                let target = references.symbol;
                if target.file != path.as_str() || target.line != definition.line {
                    continue;
                }
                ambiguous += references.ambiguous;
                let target_file = escaped(target.file);
                for reference in references.sites.iter().filter(|reference| !reference.call) {
                    let user = reference.site_of;
                    uses.push(format!(
                        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        escaped(user.file),
                        user.qualified_name,
                        user.line,
                        target_file,
                        target.qualified_name,
                        target.line,
                        reference.confidence,
                        reference.line,
                        reference.access.label(),
                        target.kind.label()
                    ));
                }
            }
            (uses, ambiguous, started.map(|started| started.elapsed()))
        })
        .collect();

    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    let mut times = ms_path.map(|path| BufWriter::new(std::fs::File::create(path).expect("the ms file")));
    let (mut uses, mut ambiguous) = (0usize, 0usize);
    for (path, (lines, file_ambiguous, took)) in paths.iter().zip(per_file) {
        if let (Some(times), Some(took)) = (&mut times, took) {
            writeln!(times, "{}\t{:.3}", escaped(path), took.as_secs_f64() * 1e3).expect("the ms file");
        }
        ambiguous += file_ambiguous;
        for line in lines {
            uses += 1;
            writeln!(out, "{line}").expect("the output file");
        }
    }
    out.flush().expect("the output file");
    if let Some(mut times) = times {
        times.flush().expect("the ms file");
    }
    eprintln!("uses={uses} ambiguous_per_symbol_sum={ambiguous}");
}

fn escaped(text: &str) -> Cow<'_, str> {
    if !text.contains(['\t', '\n', '\r']) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r"))
}
