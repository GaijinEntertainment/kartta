//! Dumps every direct implementor pair of one language family's graph: each type `implementations` answers for at
//! depth 1, selected by its file and line, with each type that names it as a parent. The columns follow `edges`, so
//! `harness edges delta` compares two dumps: the implementor stands as the caller, the type as the callee.
//!
//! usage: implementors <root> <out.tsv> <language[,language...]>
//! out.tsv: impl_file \t impl_qn \t impl_line \t type_file \t type_qn \t type_line \t 0 \t impl_line
//! stderr: build time, pair and type counts.
//! `family.rs` states the arguments and the escapes that the dumps share.

use std::io::Write;
use std::time::Instant;

use kartta::{Selector, is_parent};
use rayon::prelude::*;

use crate::family::{Family, escaped};

mod family;

fn main() {
    let (family, mut out, _) = Family::from_args("usage: implementors <root> <out.tsv> <language[,language...]>");
    let graph = family.graph();
    let paths = family.files();
    let queried = Instant::now();
    let per_file: Vec<(Vec<String>, usize)> = paths
        .par_iter()
        .map(|path| {
            let mut lines = Vec::new();
            let mut types = 0;
            for definition in graph.outline(path).unwrap_or_default() {
                if !is_parent(definition.kind) {
                    continue;
                }
                let selector = Selector::new(definition.qualified_name, Some(path)).with_line(Some(definition.line));
                let Some(answer) = graph.implementations(selector, 1, usize::MAX) else {
                    continue;
                };
                let ty = answer.root;
                if (ty.file, ty.line, ty.qualified_name)
                    != (definition.file, definition.line, definition.qualified_name)
                {
                    continue;
                }
                types += 1;
                let (type_file, type_name) = (escaped(ty.file), escaped(ty.qualified_name));
                for implementor in &answer.found {
                    let symbol = implementor.symbol;
                    lines.push(format!(
                        "{}\t{}\t{}\t{}\t{}\t{}\t0\t{}",
                        escaped(symbol.file),
                        escaped(symbol.qualified_name),
                        symbol.line,
                        type_file,
                        type_name,
                        ty.line,
                        symbol.line
                    ));
                }
            }
            (lines, types)
        })
        .collect();
    eprintln!("queried in {:.2}s", queried.elapsed().as_secs_f64());

    let (mut pairs, mut types) = (0usize, 0usize);
    for (lines, file_types) in per_file {
        types += file_types;
        for line in lines {
            pairs += 1;
            writeln!(out, "{line}").expect("the output file");
        }
    }
    out.flush().expect("the output file");
    eprintln!("pairs={pairs} types={types}");
}
