//! Lists every call site of one language that bound nothing, one per line: reason, file, line, caller, callee and
//! receiver, sorted, so two sides diff with `comm` and the lines that differ are the sites whose reason moved.
//!
//! usage: unbound <root> <language> <out.tsv>

use std::path::Path;

use kartta::{BuildOptions, Engine, IgnoreSources};

fn main() {
    let usage = "usage: unbound <root> <language> <out.tsv>";
    let mut args = std::env::args().skip(1);
    let root = args.next().expect(usage);
    if root == "--help" || root == "-h" {
        println!("{usage}");
        return;
    }
    let language = args.next().expect(usage);

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let languages = kartta_languages::select([language.as_str()]).expect("a known language");
    let outcome = Engine::build(Path::new(&root), &options, languages, None).expect("build");
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    let engine = outcome.engine;
    let (_, graph) = engine
        .graphs()
        .find(|(family, _)| *family == language)
        .expect("the language's graph");

    let resolution = graph.resolution(usize::MAX);
    let mut rows: Vec<String> = resolution
        .unbound
        .iter()
        .map(|site| {
            format!(
                "{:?}\t{}:{}\t{}\t{}\t{}",
                site.miss,
                site.caller.file,
                site.line,
                site.caller.qualified_name,
                site.callee,
                site.receiver.unwrap_or("<none>"),
            )
        })
        .collect();
    rows.sort_unstable();
    let out = args.next().expect(usage);
    std::fs::write(&out, rows.join("\n") + "\n").expect("the output file");
}
