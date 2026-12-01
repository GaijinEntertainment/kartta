//! Times the Rust resolver alone over a tree: extracts every `.rs` file once, then builds the resolver and resolves
//! every file `runs` times on one thread, from a fresh copy of the raw extractions each run.
//!
//! usage: resolver <root> <runs>
//! stdout: files, manifests, the fastest and median resolver build and resolution of all files, bindings kept.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::time::Instant;

use kartta_lang::path::{base, dir};
use kartta_lang::{Language, RawExtraction, Repository};
use kartta_lang_rust::Rust;
use rayon::prelude::*;

struct Tree {
    root: std::path::PathBuf,
    paths: HashSet<String>,
    named: HashMap<String, Vec<String>>,
    by_dir: HashMap<String, Vec<String>>,
    manifests: HashSet<String>,
}

impl Repository for Tree {
    fn contains(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    fn files_in_dir<'a>(&'a self, in_dir: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        Box::new(self.by_dir.get(in_dir).into_iter().flatten().cloned())
    }

    fn files_named<'a>(&'a self, name: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        Box::new(self.named.get(name).into_iter().flatten().cloned())
    }

    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        if !self.manifests.contains(path) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        std::fs::read(self.root.join(path))
    }
}

fn walk(root: &Path, at: &Path, into: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(at) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if !matches!(entry.file_name().to_str(), Some(".git" | "target" | "node_modules")) {
                walk(root, &path, into);
            }
        } else if kind.is_file() {
            into.push(
                path.strip_prefix(root)
                    .expect("under the root")
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("usage: resolver <root> <runs>");
    let runs: usize = args.next().map_or(11, |runs| runs.parse().expect("a count"));
    let root = Path::new(&root);

    let mut paths = Vec::new();
    walk(root, root, &mut paths);
    paths.sort();
    let mut tree = Tree {
        root: root.to_path_buf(),
        paths: HashSet::new(),
        named: HashMap::new(),
        by_dir: HashMap::new(),
        manifests: HashSet::new(),
    };
    for path in &paths {
        tree.named.entry(base(path).to_owned()).or_default().push(path.clone());
        tree.by_dir.entry(dir(path).to_owned()).or_default().push(path.clone());
        if base(path) == "Cargo.toml" {
            tree.manifests.insert(path.clone());
        }
        tree.paths.insert(path.clone());
    }
    let rust = Rust::new();
    let sources: Vec<&String> = paths.iter().filter(|path| path.ends_with(".rs")).collect();
    let raws: Vec<(String, RawExtraction)> = sources
        .par_iter()
        .map(|path| {
            let bytes = std::fs::read(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
            ((*path).clone(), rust.extract(&bytes))
        })
        .collect();

    let mut builds = Vec::new();
    let mut resolutions = Vec::new();
    let mut bindings = 0;
    for _ in 0..runs {
        let copies = raws.clone();
        let started = Instant::now();
        let resolver = rust.resolver(&tree);
        builds.push(started.elapsed().as_secs_f64());
        let started = Instant::now();
        bindings = copies
            .into_iter()
            .map(|(path, raw)| resolver.resolve(raw, &path, &tree).bindings.len())
            .sum::<usize>();
        resolutions.push(started.elapsed().as_secs_f64());
    }
    builds.sort_by(f64::total_cmp);
    resolutions.sort_by(f64::total_cmp);
    println!(
        "files={} manifests={} resolver build best {:.4}s median {:.4}s, resolution best {:.4}s median {:.4}s, \
         bindings={bindings}",
        raws.len(),
        tree.manifests.len(),
        builds[0],
        builds[runs / 2],
        resolutions[0],
        resolutions[runs / 2]
    );
}
