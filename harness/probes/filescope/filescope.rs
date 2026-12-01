//! Probe for #544, placed as `crates/kartta-ffi/examples/filescope.rs` of a scratch worktree with `census.sub` applied.
//! usage: filescope <root> <out.tsv> <threads> [language,...=all]
//! out.tsv: graph \t kind \t call_target \t member \t def_file \t def_qn \t def_line \t user_file \t confidence
//! stderr: build time, then per graph and kind: definitions listed, rows, and the most files one definition lists.

use std::collections::BTreeMap;
use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources};

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = "usage: filescope <root> <out.tsv> <threads> [language,...]";
    let root = args.next().expect(usage);
    let out_path = args.next().expect(usage);
    let threads: usize = args.next().expect(usage).parse().expect("threads");
    let names = args.next();
    let languages = match &names {
        Some(names) => kartta_languages::select(names.split(',')).expect("known languages"),
        None => kartta_languages::all(),
    };
    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    options.threads = std::num::NonZeroUsize::new(threads);
    let started = Instant::now();
    let engine = Engine::build(std::path::Path::new(&root), &options, languages, None).expect("build").engine;
    eprintln!("built in {:.2}s", started.elapsed().as_secs_f64());
    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    let mut tally: BTreeMap<(String, String, bool), (usize, usize, usize)> = BTreeMap::new();
    for (name, graph) in engine.graphs() {
        let mut per_def: BTreeMap<(String, String, u32, String, bool), usize> = BTreeMap::new();
        for (definition, target, user, confidence) in graph.file_scope_census() {
            let kind = definition.kind.label().to_owned();
            writeln!(
                out,
                "{name}\t{kind}\t{target}\t{}\t{}\t{}\t{}\t{user}\t{confidence}",
                definition.owner.is_some(),
                definition.file,
                definition.qualified_name,
                definition.line
            )
            .expect("the output file");
            *per_def
                .entry((
                    definition.file.to_owned(),
                    definition.qualified_name.to_owned(),
                    definition.line,
                    kind,
                    target,
                ))
                .or_default() += 1;
        }
        for ((_, _, _, kind, target), files) in per_def {
            let entry = tally.entry((name.to_owned(), kind, target)).or_default();
            entry.0 += 1;
            entry.1 += files;
            entry.2 = entry.2.max(files);
        }
    }
    out.flush().expect("the output file");
    for ((graph, kind, target), (definitions, rows, most)) in tally {
        eprintln!("{graph}\t{kind}\tcall_target={target}\tdefinitions={definitions}\trows={rows}\tmost={most}");
    }
}
