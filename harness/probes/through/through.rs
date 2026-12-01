//! Probe for #929, placed as `crates/kartta-ffi/examples/through.rs` of a scratch worktree at the unit's tip.
//! usage: through <root> <out.tsv> <threads> [language,...=all]
//! Asks `callers` one hop deep of every method each graph outlines and writes each caller reached through a parent's
//! method.
//! out.tsv: graph \t method_file \t method_qn \t method_line \t caller_file \t caller_qn \t caller_line \t confidence
//!          \t call_line \t through_file \t through_qn \t through_line
//! stderr: build time, then per graph: methods asked, methods with a caller through a parent, rows, direct callers,
//! and the seconds the queries took.

use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources, Limits, Selector, SymbolKind};

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = "usage: through <root> <out.tsv> <threads> [language,...]";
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
    let engine = Engine::build(std::path::Path::new(&root), &options, languages, None)
        .expect("build")
        .engine;
    eprintln!("built in {:.2}s", started.elapsed().as_secs_f64());
    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    for (name, graph) in engine.graphs() {
        let paths: Vec<String> = engine
            .index()
            .entries()
            .map(|entry| entry.path().to_owned())
            .filter(|path| engine.graph_of(path).is_some_and(|(family, _)| family == name))
            .collect();
        let asked = Instant::now();
        let chunk = paths.len().div_ceil(threads.max(1)).max(1);
        let results: Vec<(Vec<String>, usize, usize, usize)> = std::thread::scope(|scope| {
            let handles: Vec<_> = paths
                .chunks(chunk)
                .map(|paths| {
                    scope.spawn(move || {
                        let (mut rows, mut methods, mut with, mut direct) = (Vec::new(), 0, 0, 0);
                        for path in paths {
                            for definition in graph.outline(path).unwrap_or_default() {
                                if definition.kind != SymbolKind::Method {
                                    continue;
                                }
                                let selector = Selector::new(definition.qualified_name, Some(path))
                                    .with_line(Some(definition.line));
                                let Some(walk) = graph.callers(selector, Limits::new(1)) else {
                                    continue;
                                };
                                let root = walk.root;
                                if root.file != path || root.line != definition.line {
                                    continue;
                                }
                                methods += 1;
                                let mut any = false;
                                for reached in &walk.reached {
                                    let Some(parent) = reached.through else {
                                        direct += 1;
                                        continue;
                                    };
                                    any = true;
                                    rows.push(format!(
                                        "{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                                        root.file,
                                        root.qualified_name,
                                        root.line,
                                        reached.symbol.file,
                                        reached.symbol.qualified_name,
                                        reached.symbol.line,
                                        reached.confidence,
                                        reached.line,
                                        parent.file,
                                        parent.qualified_name,
                                        parent.line
                                    ));
                                }
                                with += usize::from(any);
                            }
                        }
                        (rows, methods, with, direct)
                    })
                })
                .collect();
            handles.into_iter().map(|handle| handle.join().expect("a worker")).collect()
        });
        let (mut methods, mut with, mut rows, mut direct) = (0, 0, 0, 0);
        for (lines, asked_methods, with_through, direct_callers) in results {
            methods += asked_methods;
            with += with_through;
            direct += direct_callers;
            rows += lines.len();
            for line in lines {
                writeln!(out, "{line}").expect("the output file");
            }
        }
        eprintln!(
            "{name}: methods={methods} with_through={with} through_rows={rows} direct_rows={direct} secs={:.2}",
            asked.elapsed().as_secs_f64()
        );
    }
    out.flush().expect("the output file");
}
