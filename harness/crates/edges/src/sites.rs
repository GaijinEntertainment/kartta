//! Dumps every use of one language family's definitions outside a call, one line per site and way of touching the
//! symbol, with the confidence of the tier that bound it. Calls are the `edges` dump's. Each definition is selected by
//! its file and its line, as `edges` selects it.
//!
//! usage: sites <root> <out.tsv> <language[,language...]> [ms.tsv]
//! out.tsv: site_file \t site_qn \t site_line \t target_file \t target_qn \t target_line \t confidence \t line
//! \t access \t kind
//! site_line is the line the using definition starts on; line is the line of the use; access is read, write, update
//! or type; kind is the target's kind as answers label it: func, method, class, field, alias and the rest.
//! `harness edges delta` keys these rows by the use's line and access, so each site compares on its own.
//! ms.tsv, when given: path \t ms, the milliseconds each file of the family took to list its definitions' uses, in the
//! index's order, for a dump that runs long.
//! stderr: build time, resolution summary, and the sum over definitions of the uses no definition took.
//! `family.rs` states the arguments, the progress and the escapes that the dumps share.

use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{Selector, SiteQuery};

use crate::family::{Family, each_file, escaped};

mod family;

fn main() {
    let (family, mut out, ms_path) =
        Family::from_args("usage: sites <root> <out.tsv> <language[,language...]> [ms.tsv]");
    let graph = family.graph();
    let resolution = graph.resolution(0);
    eprintln!(
        "sites={} edges={} bound={:?} misses={:?}",
        resolution.sites, resolution.edges, resolution.bound, resolution.misses
    );

    let timed = ms_path.is_some();
    let mut times = ms_path.map(|path| BufWriter::new(std::fs::File::create(path).expect("the ms file")));
    let (mut uses, mut ambiguous) = (0usize, 0usize);
    let read = |path: &str| {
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
            if target.file != path || target.line != definition.line {
                continue;
            }
            ambiguous += references.ambiguous;
            let (target_file, target_name) = (escaped(target.file), escaped(target.qualified_name));
            for reference in references.sites.iter().filter(|reference| !reference.call) {
                let user = reference.site_of;
                uses.push(format!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    escaped(user.file),
                    escaped(user.qualified_name),
                    user.line,
                    target_file,
                    target_name,
                    target.line,
                    reference.confidence,
                    reference.line,
                    reference.access.label(),
                    target.kind.label()
                ));
            }
        }
        (uses, ambiguous, started.map(|started| started.elapsed()))
    };
    each_file(&family.files(), read, |path, (lines, file_ambiguous, took)| {
        if let (Some(times), Some(took)) = (&mut times, took) {
            writeln!(times, "{}\t{:.3}", escaped(path), took.as_secs_f64() * 1e3).expect("the ms file");
        }
        ambiguous += file_ambiguous;
        for line in lines {
            uses += 1;
            writeln!(out, "{line}").expect("the output file");
        }
    });
    out.flush().expect("the output file");
    if let Some(mut times) = times {
        times.flush().expect("the ms file");
    }
    eprintln!("uses={uses} ambiguous_per_symbol_sum={ambiguous}");
}
