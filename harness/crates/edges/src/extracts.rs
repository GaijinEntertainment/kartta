//! Hashes every claimed file's raw extraction, whole and per top-level field, for a comparison between two builds of
//! the languages. The fields are read from the extraction's `Debug` text, so a field a change adds gets its own
//! column with no edit here, and `tools/extracts.py` tells which fields moved in which files. One field more,
//! `exports_only=true|false`, hashed into the whole too, is the file's extraction as its family's resolver completes
//! it, so a JS/TS row with `exports_only=false` is a file the extraction reads as a script or a declaration file
//! (`.d.ts`, `.d.mts`, `.d.cts`), whose top-level names every other such file shares.
//!
//! usage: extracts <root> <out.tsv>
//! out.tsv: path \t language \t hash of the whole extraction \t field=hash,field=hash,...,exports_only=true|false

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use kartta::{BuildOptions, Engine, EntryKind, IgnoreSources, Index};
use kartta_lang::Repository;
use kartta_lang::path::{base, dir};
use rayon::prelude::*;

/// The built index's files, as a resolver asks for them: whether one is a file from the index, and the files of a name
/// or a directory borrowed from the list of them.
struct Tree<'p> {
    index: &'p Index,
    named: HashMap<&'p str, Vec<&'p str>>,
    by_dir: HashMap<&'p str, Vec<&'p str>>,
}

impl Repository for Tree<'_> {
    fn contains(&self, path: &str) -> bool {
        self.index
            .entry(path)
            .is_some_and(|entry| entry.kind() == EntryKind::File)
    }

    fn files_in_dir<'a>(&'a self, in_dir: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        let in_dir = if in_dir.is_empty() { "." } else { in_dir };
        Box::new(
            self.by_dir
                .get(in_dir)
                .into_iter()
                .flatten()
                .map(|path| (*path).to_owned()),
        )
    }

    fn files_named<'a>(&'a self, name: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        Box::new(
            self.named
                .get(name)
                .into_iter()
                .flatten()
                .map(|path| (*path).to_owned()),
        )
    }

    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        std::fs::read(self.index.root().join(path))
    }
}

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
    let outcome = Engine::build(Path::new(&root), &options, Vec::new(), None).expect("build");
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
        .filter(|entry| entry.kind() == EntryKind::File)
        .map(|entry| entry.path().to_owned())
        .collect();
    let mut tree = Tree {
        index: index.index(),
        named: HashMap::new(),
        by_dir: HashMap::new(),
    };
    for path in &paths {
        tree.named.entry(base(path)).or_default().push(path);
        tree.by_dir.entry(dir(path)).or_default().push(path);
    }
    let claimed: Vec<_> = paths
        .iter()
        .filter_map(|path| Some((path, languages.iter().find(|language| language.claims(path))?)))
        .collect();
    let families: HashSet<&str> = claimed.iter().map(|(_, language)| language.family()).collect();
    let mut resolvers = HashMap::new();
    for language in languages.iter().filter(|language| families.contains(language.family())) {
        resolvers
            .entry(language.family())
            .or_insert_with(|| language.resolver(&tree));
    }
    let lines: Vec<String> = claimed
        .par_iter()
        .map(|(path, language)| {
            let bytes = std::fs::read(tree.index.root().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
            let raw = language.extract(&bytes);
            let mut debug = format!("{raw:?}");
            let mut per_field: Vec<String> = fields(&debug)
                .into_iter()
                .filter_map(|field| {
                    let (name, value) = field.split_once(": ")?;
                    Some(format!("{name}={:x}", digest(value)))
                })
                .collect();
            let resolved = resolvers[language.family()].resolve(raw, path, &tree);
            let exports_only = format!("exports_only={}", resolved.exports_only);
            debug.push_str(&exports_only);
            per_field.push(exports_only);
            format!(
                "{path}\t{}\t{:x}\t{}",
                language.name(),
                digest(&debug),
                per_field.join(",")
            )
        })
        .collect();
    let mut out = BufWriter::new(std::fs::File::create(&out_path).expect("the output file"));
    for line in &lines {
        writeln!(out, "{line}").expect("the output file");
    }
    out.flush().expect("the output file");
    eprintln!("files={} extracted={}", paths.len(), lines.len());
}
