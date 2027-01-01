//! Lists every call site of one language family's graph that bound nothing, one per line: reason, file, line, caller,
//! callee and receiver, sorted, so two sides diff with `comm` and the lines that differ are the sites whose reason
//! moved. `family.rs` states the arguments and the escapes that the dumps share.
//!
//! usage: unbound <root> <out.tsv> <language[,language...]>
//! out.tsv: reason \t file:line \t caller \t callee \t receiver, `<none>` for a bare call.

use std::io::Write;

use crate::family::{Family, escaped};

mod family;

fn main() {
    let (family, mut out, _) = Family::from_args("usage: unbound <root> <out.tsv> <language[,language...]>");
    let mut rows: Vec<String> = family
        .graph()
        .resolution(usize::MAX)
        .unbound
        .iter()
        .map(|site| {
            format!(
                "{:?}\t{}:{}\t{}\t{}\t{}",
                site.miss,
                escaped(site.caller.file),
                site.line,
                escaped(site.caller.qualified_name),
                escaped(site.callee),
                escaped(site.receiver.unwrap_or("<none>")),
            )
        })
        .collect();
    rows.sort_unstable();
    for row in &rows {
        writeln!(out, "{row}").expect("the output file");
    }
    out.flush().expect("the output file");
}
