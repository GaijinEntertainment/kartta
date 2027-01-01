//! Dumps what `find_usages` reads for each type of one language family that others can name as a parent: the
//! implementors it lists, how many there are, how many implement the type by their method set alone, and the blanket
//! impls that give the type to types the answer cannot list, which its note counts and `find_implementations` places.
//! Each type is selected by its file and its line, as `edges` selects a definition, and asked as kartta-mcp asks: to
//! any depth, listing at most `LISTED`. A type with no implementor and no blanket impl has no row, so a missing row
//! reads as 0.
//!
//! usage: implementations <root> <out.tsv> <language[,language...]>
//! out.tsv: file \t qn \t line \t kind \t listed \t total \t by_method_set [\t blanket:file:line]...
//! listed is at most `LISTED`; total counts every implementor within the depth; by_method_set counts the listed ones
//! that name the type nowhere. Each blanket impl is one column, in path order.
//! stderr: build time, the rows, and the sums of listed, total and blanket impls.
//! `family.rs` states the arguments and the escapes that the dumps share.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::Write;

use kartta::{Definition, Graph, Selector, is_parent};
use rayon::prelude::*;

use crate::family::{Family, escaped};

mod family;

/// The implementors kartta-mcp's `find_usages` reads per type, its `IMPLEMENTORS`.
const LISTED: usize = 500;

fn main() {
    let (family, mut out, _) = Family::from_args("usage: implementations <root> <out.tsv> <language[,language...]>");
    let graph = family.graph();
    let paths = family.files();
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
        escaped(ty.qualified_name),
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
