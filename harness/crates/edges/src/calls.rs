//! Lists every call record of one language family's graph, one per line: each call a definition's body makes, with
//! its receiver, whether it is bare, and the definition it binds or why it binds none, so a count of one call shape is
//! one filter. The `edges` dump holds a caller and callee pair once, at one of its calls' lines; this dump holds every
//! call. A call made at file scope has no record to list: the graph keeps only the names a file's top level spells.
//! The languages of one family, as `java,kotlin`, build that family's graph from all of them; a family with no file in
//! the tree lists nothing. A backslash, tab, line feed or carriage return inside a path, a name or a receiver is
//! written as `\\`, `\t`, `\n` or `\r`, so each field reads back exactly.
//!
//! usage: calls <root> <out.tsv> [language[,language...]=rust]
//! out.tsv: caller_file \t caller_qn \t caller_line \t line \t callee \t receiver \t bare \t callee_file \t callee_qn
//! \t callee_line \t confidence, in the index's path order and within a file, its calls by name before its local calls.
//! callee is the callee as the call writes it, receiver the receiver as the extraction spells it
//! (`CallSite::receiver`), `<none>` for a bare call, and bare `true` or `false`. The last four fields name the
//! definition the call binds and the confidence of the tier that bound it, a declaration read as the definition it
//! links to; for a call that bound none, they are `-` thrice and the reason, its `Miss::label`, such as `undefined`.
//! stderr: build time; the rows, those bound and the resolution's own count of sites, which the rows equal.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use kartta::{BuildOptions, CallSite, Engine, IgnoreSources};
use rayon::prelude::*;

const BATCH: usize = 4096;

fn main() {
    let usage = "usage: calls <root> <out.tsv> [language,...]";
    let mut args = std::env::args().skip(1);
    let root = args.next().expect(usage);
    if root == "--help" || root == "-h" {
        println!("{usage}");
        return;
    }
    let out_path = args.next().expect(usage);
    let names = args.next().unwrap_or_else(|| "rust".to_owned());
    let names: Vec<&str> = names.split(',').collect();

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let started = Instant::now();
    let languages = kartta_languages::select(&names).expect("known languages");
    let outcome = Engine::build(Path::new(&root), &options, languages, None).expect("build");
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
        .map_or(names[0], |(_, family)| family);
    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    let Some((_, graph)) = engine.graphs().find(|(name, _)| *name == family) else {
        out.flush().expect("the output file");
        eprintln!("no {family} graph");
        return;
    };
    let index = engine.index();
    let mut reader = index.paths();
    let (mut rows, mut bound) = (0usize, 0usize);
    let mut flush = |batch: &mut Vec<String>| {
        let per_file: Vec<(String, usize, usize)> = batch
            .par_iter()
            .map(|path| {
                let sites = graph.call_sites(path).unwrap_or_default();
                let mut lines = String::new();
                for site in &sites {
                    row(&mut lines, site);
                }
                let bound = sites.iter().filter(|site| site.binding.is_ok()).count();
                (lines, sites.len(), bound)
            })
            .collect();
        for (lines, file_rows, file_bound) in per_file {
            rows += file_rows;
            bound += file_bound;
            out.write_all(lines.as_bytes()).expect("the output file");
        }
        batch.clear();
    };
    let mut batch = Vec::with_capacity(BATCH);
    for at in 0..index.len() {
        let path = reader.get(at);
        if engine.graph_of(path).is_some_and(|(name, _)| name == family) {
            batch.push(path.to_owned());
            if batch.len() == BATCH {
                flush(&mut batch);
            }
        }
    }
    flush(&mut batch);
    out.flush().expect("the output file");
    let sites = graph.resolution(0).sites;
    eprintln!("rows={rows} bound={bound} unbound={} sites={sites}", rows - bound);
}

fn row(lines: &mut String, site: &CallSite<'_>) {
    let caller = site.caller;
    let (receiver, bare) = site
        .receiver
        .map_or((Cow::Borrowed("<none>"), true), |receiver| (escaped(receiver), false));
    write!(
        lines,
        "{}\t{}\t{}\t{}\t{}\t{receiver}\t{bare}\t",
        escaped(caller.file),
        escaped(caller.qualified_name),
        caller.line,
        site.line,
        escaped(site.callee),
    )
    .expect("a String takes every write");
    match site.binding {
        Ok((callee, confidence)) => writeln!(
            lines,
            "{}\t{}\t{}\t{confidence}",
            escaped(callee.file),
            escaped(callee.qualified_name),
            callee.line
        ),
        Err(miss) => writeln!(lines, "-\t-\t-\t{}", miss.label()),
    }
    .expect("a String takes every write");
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
