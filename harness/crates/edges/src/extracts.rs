//! Hashes every claimed file's raw extraction, whole and per top-level field, for a comparison between two builds of
//! the languages. The fields are read from the extraction's `Debug` text, so a field a change adds gets its own
//! column with no edit here, and `tools/extracts.py` tells which fields moved in which files.
//!
//! usage: extracts <root> <out.tsv>
//! out.tsv: path \t language \t hash of the whole extraction \t field=hash,field=hash,...

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufWriter, Write};

use kartta::{BuildOptions, Engine, IgnoreSources};
use rayon::prelude::*;

fn digest(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The `name: value` parts of a derived `Debug` struct text, split at the commas outside brackets and strings.
fn fields(debug: &str) -> Vec<&str> {
    let body = debug
        .split_once(" { ")
        .and_then(|(_, rest)| rest.strip_suffix(" }"))
        .unwrap_or("");
    let mut parts = Vec::new();
    let (mut depth, mut in_string, mut escaped, mut start) = (0usize, false, false, 0);
    for (at, byte) in body.bytes().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            _ if in_string => {}
            b'[' | b'{' | b'(' => depth += 1,
            b']' | b'}' | b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(body[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    if start < body.len() {
        parts.push(body[start..].trim());
    }
    parts
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("usage: extracts <root> <out.tsv>");
    let out_path = args.next().expect("usage: extracts <root> <out.tsv>");

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let outcome = Engine::build(std::path::Path::new(&root), &options, Vec::new(), None).expect("build");
    assert!(
        outcome.errors.is_empty(),
        "{} build errors, the first {:?}",
        outcome.errors.len(),
        outcome.errors.first()
    );
    let index = outcome.engine;
    let languages = kartta_languages::all();
    let paths: Vec<String> = index
        .index()
        .entries()
        .filter(|entry| entry.kind() == kartta::EntryKind::File)
        .map(|entry| entry.path().to_owned())
        .collect();
    let lines: Vec<String> = paths
        .par_iter()
        .filter_map(|path| {
            let language = languages.iter().find(|language| language.claims(path))?;
            let bytes =
                std::fs::read(std::path::Path::new(&root).join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
            let debug = format!("{:?}", language.extract(&bytes));
            let per_field: Vec<String> = fields(&debug)
                .into_iter()
                .filter_map(|field| {
                    let (name, value) = field.split_once(": ")?;
                    Some(format!("{name}={:x}", digest(value)))
                })
                .collect();
            Some(format!(
                "{path}\t{}\t{:x}\t{}",
                language.name(),
                digest(&debug),
                per_field.join(",")
            ))
        })
        .collect();
    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    for line in &lines {
        writeln!(out, "{line}").expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!("files={} extracted={}", paths.len(), lines.len());
}
