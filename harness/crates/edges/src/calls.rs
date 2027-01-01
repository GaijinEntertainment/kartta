//! Lists every call record of one language family's graph, one per line: each call a definition's body makes, with
//! its receiver, whether it is bare, and the definition it binds or why it binds none, so a count of one call shape is
//! one filter. The `edges` dump holds a caller and callee pair once, at one of its calls' lines; this dump holds every
//! call. A call made at file scope has no record to list: the graph keeps only the names a file's top level spells.
//! `family.rs` states the arguments, the progress and the escapes that the dumps share.
//!
//! usage: calls <root> <out.tsv> <language[,language...]>
//! out.tsv: caller_file \t caller_qn \t caller_line \t line \t callee \t receiver \t bare \t callee_file \t callee_qn
//! \t callee_line \t confidence, in the index's path order and within a file, its calls by name before its local calls.
//! callee is the callee as the call writes it, receiver the receiver as the extraction spells it
//! (`CallSite::receiver`), `<none>` for a bare call, and bare `true` or `false`. The last four fields name the
//! definition the call binds and the confidence of the tier that bound it, a declaration read as the definition it
//! links to; for a call that bound none, they are `-` thrice and the reason, its `Miss::label`, such as `undefined`.
//! stderr: build time; the rows, those bound and the resolution's own count of sites, which the rows equal.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::Write;

use kartta::CallSite;

use crate::family::{Family, each_file, escaped};

mod family;

fn main() {
    let (family, mut out, _) = Family::from_args("usage: calls <root> <out.tsv> <language[,language...]>");
    let graph = family.graph();
    let (mut rows, mut bound) = (0usize, 0usize);
    let read = |path: &str| {
        let sites = graph.call_sites(path).unwrap_or_default();
        let mut lines = String::new();
        for site in &sites {
            row(&mut lines, site);
        }
        let bound = sites.iter().filter(|site| site.binding.is_ok()).count();
        (lines, sites.len(), bound)
    };
    each_file(&family.files(), read, |_, (lines, file_rows, file_bound)| {
        rows += file_rows;
        bound += file_bound;
        out.write_all(lines.as_bytes()).expect("the output file");
    });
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
