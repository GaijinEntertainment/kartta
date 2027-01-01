//! Dumps every caller-callee pair of one language family's graph, a definition's call of itself included, one per
//! line, with the confidence of the tier that bound it. Each definition is selected by its file and its line, so two
//! definitions of one name in one file, as C++ overloads or a template and its specialization, each answer for their
//! own calls.
//!
//! usage: edges <root> <out.tsv> <language[,language...]> [ms.tsv]
//! out.tsv: caller_file \t caller_qn \t caller_line \t callee_file \t callee_qn \t callee_line \t confidence \t line
//! \t kind
//! kind is the callee's kind as answers label it: func, method, class, field, alias and the rest.
//! ms.tsv, when given: path \t ms, the milliseconds each file of the family took to walk its definitions' callees, in
//! the index's order, for a dump that runs long.
//! stderr: build time, resolution summary, the pairs, the unresolved calls and the definitions walked.
//! `family.rs` states the arguments, the progress and the escapes that the dumps share.

use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{Limits, Selector};

use crate::family::{Family, each_file, escaped};

mod family;

fn main() {
    let (family, mut out, ms_path) =
        Family::from_args("usage: edges <root> <out.tsv> <language[,language...]> [ms.tsv]");
    let graph = family.graph();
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

    let timed = ms_path.is_some();
    let mut times = ms_path.map(|path| BufWriter::new(std::fs::File::create(path).expect("the ms file")));
    let mut all_roots = HashSet::new();
    let (mut pairs, mut unresolved) = (0usize, 0usize);
    let read = |path: &str| {
        let started = timed.then(Instant::now);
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
            let (root_file, root_name) = (escaped(root.file), escaped(root.qualified_name));
            unresolved += walk.unresolved;
            for reached in &walk.reached {
                let callee = reached.symbol;
                lines.push(format!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    root_file,
                    root_name,
                    root.line,
                    escaped(callee.file),
                    escaped(callee.qualified_name),
                    callee.line,
                    reached.confidence,
                    reached.line,
                    callee.kind.label()
                ));
            }
            if let Some(itself) = walk.self_call {
                lines.push(format!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    root_file,
                    root_name,
                    root.line,
                    root_file,
                    root_name,
                    root.line,
                    itself.confidence,
                    itself.line,
                    root.kind.label()
                ));
            }
        }
        (lines, roots, unresolved, started.map(|started| started.elapsed()))
    };
    each_file(&family.files(), read, |path, (lines, roots, file_unresolved, took)| {
        if let (Some(times), Some(took)) = (&mut times, took) {
            writeln!(times, "{}\t{:.3}", escaped(path), took.as_secs_f64() * 1e3).expect("the ms file");
        }
        all_roots.extend(roots);
        unresolved += file_unresolved;
        for line in lines {
            pairs += 1;
            writeln!(out, "{line}").expect("the output file");
        }
    });
    out.flush().expect("the output file");
    if let Some(mut times) = times {
        times.flush().expect("the ms file");
    }
    eprintln!("pairs={pairs} unresolved={unresolved} roots={}", all_roots.len());
}
