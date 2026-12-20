//! Probe for #1041's outside-graph listing. It builds as an example of `kartta-ffi` in a scratch worktree with
//! `census.sub` and `example.sub` applied: `cargo build --release --locked -p kartta-ffi --example outside`.
//! usage: outside <root> <out.tsv> [language,...=all]
//! Asks, as find_implementations would, every distinct parent and asserted interface the graphs write, as written and
//! by its last segment, across every graph at once; for each ask that selects no type and names no type of a parent
//! kind, writes each implementor `implementations_outside` lists with the written parent that spelled it.
//! out.tsv: ask \t form(written|bare) \t graph \t impl_file \t impl_qn \t impl_line \t written \t writing_file \t
//!          longer(1 when the ask has more segments than the written parent) \t miss kind (none|one_edit|other_kind)
//! stderr: build time; asks, asks answered outside, rows, and the slowest ask's microseconds over the whole check; then
//! the time `implementations_outside` alone takes per ask that reaches it, summed over the graphs: max, p99, median.

use std::io::{BufWriter, Write};
use std::time::Instant;

use kartta::{BuildOptions, Engine, IgnoreSources, Selector, UnmatchedKind, ask_reading, is_parent, unmatched};

fn segments(name: &str) -> usize {
    name.split(['.', ':', '\\', '#', '/'])
        .filter(|segment| !segment.is_empty())
        .count()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = "usage: outside <root> <out.tsv> [language,...]";
    let root = args.next().expect(usage);
    let out_path = args.next().expect(usage);
    let languages = match args.next() {
        Some(names) => kartta_languages::select(names.split(',')).expect("known languages"),
        None => kartta_languages::all(),
    };
    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    options.threads = std::num::NonZeroUsize::new(2);
    let started = Instant::now();
    let engine = Engine::build(std::path::Path::new(&root), &options, languages, None)
        .expect("build")
        .engine;
    eprintln!("built in {:.2}s", started.elapsed().as_secs_f64());
    let graphs: Vec<_> = engine.graphs().collect();
    let mut asks: Vec<(String, &str)> = Vec::new();
    for (_, graph) in &graphs {
        for spelled in graph.census_spellings() {
            let bare = spelled
                .rsplit(['.', ':', '\\', '#', '/'])
                .find(|segment| !segment.is_empty())
                .unwrap_or(&spelled)
                .to_owned();
            if bare != spelled {
                asks.push((bare, "bare"));
            }
            asks.push((spelled, "written"));
        }
    }
    asks.sort();
    asks.dedup_by(|a, b| a.0 == b.0);
    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    let (mut answered, mut rows, mut slowest) = (0usize, 0usize, (0u128, String::new()));
    let mut scans: Vec<(u128, String)> = Vec::new();
    for (ask, form) in &asks {
        let timed = Instant::now();
        let selector = Selector::new(ask, None);
        let (found, _) = ask_reading(graphs.iter().copied(), [selector], is_parent, |(_, graph), [named]| {
            graph.implementations(named, 1, 1)
        });
        if !found.is_empty() {
            continue;
        }
        let instead = unmatched(graphs.iter().copied(), selector, is_parent, 5);
        if !instead
            .as_ref()
            .is_none_or(|instead| matches!(instead.kind, UnmatchedKind::OneEdit | UnmatchedKind::OtherKind))
        {
            continue;
        }
        let scan = Instant::now();
        for (_, graph) in &graphs {
            std::hint::black_box(graph.implementations_outside(ask, 500));
        }
        scans.push((scan.elapsed().as_micros(), ask.replace(['\n', '\t'], " ")));
        let kind = instead.as_ref().map_or("none", |instead| instead.kind.label());
        let mut any = false;
        for (family, graph) in &graphs {
            for (definition, written, writing) in graph.census_outside(ask) {
                any = true;
                rows += 1;
                let longer = u8::from(segments(ask) > segments(&written));
                let flat = |text: &str| text.replace(['\n', '\t'], " ");
                writeln!(
                    out,
                    "{}\t{form}\t{family}\t{}\t{}\t{}\t{}\t{writing}\t{longer}\t{kind}",
                    flat(ask),
                    definition.file,
                    flat(definition.qualified_name),
                    definition.line,
                    flat(&written)
                )
                .expect("write");
            }
        }
        answered += usize::from(any);
        let micros = timed.elapsed().as_micros();
        if micros > slowest.0 {
            slowest = (micros, ask.clone());
        }
    }
    eprintln!(
        "asks={} answered_outside={answered} rows={rows} slowest_us={} ({})",
        asks.len(),
        slowest.0,
        slowest.1.replace(['\n', '\t'], " ")
    );
    scans.sort();
    if let Some(max) = scans.last() {
        let at = |share: f64| scans[((scans.len() - 1) as f64 * share) as usize].0;
        eprintln!(
            "scans={} max_us={} ({}) p99_us={} median_us={}",
            scans.len(),
            max.0,
            max.1,
            at(0.99),
            at(0.5)
        );
    }
}
