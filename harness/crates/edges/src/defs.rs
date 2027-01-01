//! Dumps every definition of one language family's graph, one per line, in each file's outline order: the file, the
//! qualified name, the kind, and the lines it starts and ends on. Two definitions of one name on one line, as a
//! minified bundle holds, are each a row, where `edges` and `sites` select them as one; the file, qualified name and
//! start line are the key those dumps name a definition by, so a reader joins this dump to them on it. `family.rs`
//! states the arguments and the escapes that the dumps share.
//!
//! usage: defs <root> <out.tsv> <language[,language...]>
//! out.tsv: file \t qn \t kind \t line \t end_line
//! kind is the label answers print for it, as `func`, `method` or `variant`.
//! stderr: build time, definition and file counts.

use std::io::Write;

use rayon::prelude::*;

use crate::family::{Family, escaped};

mod family;

fn main() {
    let (family, mut out, _) = Family::from_args("usage: defs <root> <out.tsv> <language[,language...]>");
    let graph = family.graph();
    let paths = family.files();
    let lines: Vec<String> = paths
        .par_iter()
        .flat_map_iter(|path| {
            graph
                .outline(path)
                .unwrap_or_default()
                .into_iter()
                .map(|definition| {
                    format!(
                        "{}\t{}\t{}\t{}\t{}",
                        escaped(definition.file),
                        escaped(definition.qualified_name),
                        definition.kind,
                        definition.line,
                        definition.end_line
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();

    for line in &lines {
        writeln!(out, "{line}").expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!("definitions={} files={}", lines.len(), paths.len());
}
