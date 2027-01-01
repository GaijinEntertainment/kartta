//! Walks the callers and the callees of every definition of one language family's graph to a given depth, and lists the
//! definitions that no call and no use reaches: what `find_callers`, `find_callees` and `find_unused` answer past the
//! one call that the `edges` and `calls` dumps hold. Each definition is selected by its file and its line, as `edges`
//! selects it, and asked as kartta-mcp asks: at any confidence, and for at most `MAX_SYMBOLS` symbols a walk, the
//! definition itself among them. A declaration linked to a definition has no row of its own.
//!
//! usage: walks <root> <out.tsv> <language[,language...]> <depth>
//! out.tsv: relation \t root_file \t root_qn \t root_line \t file \t qn \t line \t hops \t confidence \t call_line
//! \t through_file \t through_qn \t through_line, `-` in a cell that the relation does not hold:
//!   caller      file, qn and line name a definition that reaches the root, hops calls away
//!   callee      file, qn and line name a definition that the root reaches, hops calls away
//!   file_scope  file names a file whose top level calls or uses the root, or a caller of it at one hop less
//!   unused      the root alone, which `dead_code` finds reached by nothing
//! call_line is the line of the call farthest from the root, in its caller's file. A root that calls itself is its own
//! caller and callee at one hop. The through cells name the parent's member that the call binds where it reaches the
//! definition only through that member; a type outside the tree fills through_qn alone.
//! A root with `MAX_SYMBOLS` - 1 callers, or callees, is one whose walk may have stopped there.
//! The roots are in the index's path order and in each file's outline order, then the unused ones.
//! stderr: build time; the definitions walked; the walks that `MAX_SYMBOLS` stopped and the symbols they turned away;
//! the unused definitions and those judged and found reached.
//! `family.rs` states the arguments, the progress and the escapes that the dumps share.

use std::fmt::Write as _;
use std::io::Write;

use kartta::{Definition, Limits, Selector, Walk};

use crate::family::{Family, each_file, escaped};

mod family;

/// The symbols at which kartta-mcp stops a walk, its `CALLERS_MAX_SYMBOLS`.
const MAX_SYMBOLS: usize = 500;
/// The three cells of a definition that a row does not hold.
const NONE: &str = "-\t-\t-";

fn main() {
    let usage = "usage: walks <root> <out.tsv> <language[,language...]> <depth>";
    let (family, mut out, depth) = Family::from_args(usage);
    let limits = Limits::new(depth.and_then(|depth| depth.parse().ok()).expect(usage)).with_max_symbols(MAX_SYMBOLS);
    let graph = family.graph();
    let (mut roots, mut capped, mut turned_away) = (0usize, 0usize, 0usize);
    let read = |path: &str| {
        let (mut lines, mut roots, mut capped) = (String::new(), 0, Vec::new());
        for definition in graph.outline(path).unwrap_or_default() {
            let selector = Selector::new(definition.qualified_name, Some(path))
                .with_line(Some(definition.line))
                .with_candidate_limit(0);
            let walks = [
                ("caller", graph.callers(selector, limits)),
                ("callee", graph.callees(selector, limits)),
            ];
            for (relation, walk) in walks {
                let Some(walk) = walk.filter(|walk| walk.root == definition) else {
                    continue;
                };
                roots += usize::from(relation == "caller");
                if walk.truncated {
                    capped.push(walk.turned_away);
                }
                rows(&mut lines, relation, &walk);
            }
        }
        (lines, roots, capped)
    };
    each_file(&family.files(), read, |_, (lines, file_roots, file_capped)| {
        roots += file_roots;
        capped += file_capped.len();
        turned_away += file_capped.iter().sum::<usize>();
        out.write_all(lines.as_bytes()).expect("the output file");
    });
    let unused = graph.dead_code(&[], None, usize::MAX);
    for dead in &unused.found {
        writeln!(out, "unused\t{}\t{NONE}\t{NONE}\t{NONE}", named(&dead.definition)).expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!(
        "roots={roots} capped={capped} turned_away={turned_away} unused={} live={}",
        unused.total, unused.live
    );
}

fn rows(lines: &mut String, relation: &str, walk: &Walk<'_>) {
    let root = named(&walk.root);
    for reached in &walk.reached {
        let through = match (&reached.through, reached.through_outside) {
            (Some(member), _) => named(member),
            (None, Some(outside)) => format!("-\t{}\t-", escaped(outside)),
            (None, None) => NONE.to_owned(),
        };
        writeln!(
            lines,
            "{relation}\t{root}\t{}\t{}\t{}\t{}\t{through}",
            named(&reached.symbol),
            reached.depth,
            reached.confidence,
            reached.line
        )
        .expect("a String takes every write");
    }
    if let Some(itself) = walk.self_call {
        let (confidence, line) = (itself.confidence, itself.line);
        writeln!(lines, "{relation}\t{root}\t{root}\t1\t{confidence}\t{line}\t{NONE}")
            .expect("a String takes every write");
    }
    for scope in &walk.file_scope {
        let (file, hops, confidence, line) = (escaped(scope.file), scope.depth, scope.confidence, scope.line);
        writeln!(
            lines,
            "file_scope\t{root}\t{file}\t-\t-\t{hops}\t{confidence}\t{line}\t{NONE}"
        )
        .expect("a String takes every write");
    }
}

/// The file, the qualified name and the line that name a definition in a row.
fn named(definition: &Definition<'_>) -> String {
    format!(
        "{}\t{}\t{}",
        escaped(definition.file),
        escaped(definition.qualified_name),
        definition.line
    )
}
