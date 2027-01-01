//! Dumps every resolved include of one language family's graph: each file `dependents` answers for at depth 1, with
//! the file that includes it. The columns follow `edges`, so `harness edges delta` compares two dumps: the including
//! file stands as the caller, the included file as the callee.
//!
//! usage: includes <root> <out.tsv> <language[,language...]>
//! out.tsv: includer_file \t includes \t 0 \t included_file \t file \t 0 \t 0 \t 0
//! stderr: build time, include and file counts.
//! `family.rs` states the arguments and the escapes that the dumps share.

use std::io::Write;

use rayon::prelude::*;

use crate::family::{Family, escaped};

mod family;

fn main() {
    let (family, mut out, _) = Family::from_args("usage: includes <root> <out.tsv> <language[,language...]>");
    let graph = family.graph();
    let paths = family.files();
    let lines: Vec<String> = paths
        .par_iter()
        .flat_map_iter(|path| {
            let found = graph.dependents(path, 1, 0).map(|answer| answer.found).unwrap_or_default();
            let included = escaped(path);
            found
                .into_iter()
                .map(|includer| format!("{}\tincludes\t0\t{included}\tfile\t0\t0\t0", escaped(includer.file)))
                .collect::<Vec<_>>()
        })
        .collect();

    for line in &lines {
        writeln!(out, "{line}").expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!("includes={} files={}", lines.len(), paths.len());
}
