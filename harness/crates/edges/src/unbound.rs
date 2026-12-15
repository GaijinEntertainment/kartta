//! Lists every call site of one language family's graph that bound nothing, one per line: reason, file, line, caller,
//! callee and receiver, sorted, so two sides diff with `comm` and the lines that differ are the sites whose reason
//! moved. The languages of one family, as `java,kotlin`, build that family's graph from all of them; a family with no
//! file in the tree lists nothing. A backslash, tab, line feed or carriage return inside the file, caller, callee or
//! receiver is written as `\\`, `\t`, `\n` or `\r`, so each site is one row of five tab-separated fields and each
//! field reads back exactly.
//!
//! usage: unbound <root> <language[,language...]> <out.tsv>

use std::borrow::Cow;
use std::path::Path;

use kartta::{BuildOptions, Engine, IgnoreSources};

fn main() {
    let usage = "usage: unbound <root> <language[,language...]> <out.tsv>";
    let mut args = std::env::args().skip(1);
    let root = args.next().expect(usage);
    if root == "--help" || root == "-h" {
        println!("{usage}");
        return;
    }
    let names = args.next().expect(usage);
    let names: Vec<&str> = names.split(',').collect();

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let languages = kartta_languages::select(&names).expect("known languages");
    let outcome = Engine::build(Path::new(&root), &options, languages, None).expect("build");
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    let engine = outcome.engine;
    let family = engine
        .languages()
        .find(|&(name, _)| name == names[0])
        .map_or(names[0], |(_, family)| family);
    let mut rows: Vec<String> = engine
        .graphs()
        .find(|(name, _)| *name == family)
        .map(|(_, graph)| {
            graph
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
                .collect()
        })
        .unwrap_or_default();
    rows.sort_unstable();
    let out = args.next().expect(usage);
    std::fs::write(&out, rows.join("\n") + "\n").expect("the output file");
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
