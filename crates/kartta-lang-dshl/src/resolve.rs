use std::any::Any;
use std::collections::{BTreeSet, HashMap, HashSet};

use kartta_lang::path::{base, dir, join, shared_segments};
use kartta_lang::{Extraction, ImportRef, IncludeRef, RawExtraction, Repository, Resolver};

use crate::configurations::sources_by_searched_dirs;
use crate::walk;

/// The form of a DSHL `include`.
pub(crate) const INCLUDE: u32 = 0;
/// The form of an HLSL `#include`, of an HLSL file or of an `hlsl { }` block.
pub(crate) const HLSL_INCLUDE: u32 = 1;

#[derive(PartialEq)]
pub(crate) struct DshlResolver {
    /// The directories each configuration searches, in the order it searches them.
    configurations: Vec<Vec<String>>,
    /// By each file that a configuration compiles, and by each spelling that it includes and several files end in, the
    /// files that the configurations compiling it take.
    taken: HashMap<String, HashMap<String, BTreeSet<String>>>,
}

impl DshlResolver {
    pub(crate) fn new(repository: &dyn Repository) -> Self {
        let mut resolver = Self {
            configurations: Vec::new(),
            taken: HashMap::new(),
        };
        let mut included = HashMap::new();
        for (searched, sources) in sources_by_searched_dirs(repository) {
            let sources = (sources.iter())
                .filter_map(|source| {
                    (searched.iter().filter_map(|dir| join(dir, source)))
                        .find(|path| repository.contains(path))
                })
                .collect();
            resolver.compile(repository, (searched, sources), &mut included);
        }
        resolver
    }

    // constraint: the shader compiler reads each file that the `source` block of its configuration lists
    // (`prog/tools/ShaderCompiler2/main.cpp:1710-1726`), from its working directory or else through the configuration's
    // search (`shlexterm.cpp:215-236`), and pastes what the files it reads include
    /// Adds the configuration that searches `searched` and what it takes for the includes of `unread`, and of each file
    /// that they include in turn, with the includes of each file read once in `included`.
    fn compile(
        &mut self,
        repository: &dyn Repository,
        (searched, mut unread): (Vec<String>, Vec<String>),
        included: &mut HashMap<String, Vec<Lookup>>,
    ) {
        let mut compiled = HashSet::new();
        while let Some(path) = unread.pop() {
            if !compiled.insert(path.clone()) {
                continue;
            }
            let lookups = (included.entry(path.clone()))
                .or_insert_with(|| Lookup::of_includes(repository, &path));
            unread.extend(self.take(&searched, &path, lookups));
        }
        self.configurations.push(searched);
    }

    /// The files that a configuration searching `searched` takes for the includes of `path`, each of several candidates
    /// added to `taken`.
    fn take(&mut self, searched: &[String], path: &str, lookups: &[Lookup]) -> Vec<String> {
        let mut files = Vec::new();
        for lookup in lookups {
            let found = lookup.found_by(searched, path).cloned();
            if let Lookup::Searched { spec, candidates } = lookup
                && candidates.len() > 1
            {
                let taken = self.taken.entry(path.to_owned()).or_default();
                (taken.entry(spec.clone()).or_default()).extend(found.clone());
            }
            files.extend(found);
        }
        files
    }
}

impl Resolver for DshlResolver {
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        Includes {
            repository,
            resolver: self,
        }
        .resolve(raw, path)
    }

    fn resolves_as(&self, kept: &dyn Resolver) -> bool {
        (kept as &dyn Any).downcast_ref::<Self>() == Some(self)
    }
}

/// The files an include can name, before any configuration has a say.
enum Lookup {
    /// The file of the spelling that the directory of the including file holds, the only one looked for.
    Beside(Option<String>),
    /// The files whose path ends in `spec`.
    Searched {
        spec: String,
        candidates: Vec<String>,
    },
}

impl Lookup {
    /// The lookup of each include that the text of the file at `path` writes.
    fn of_includes(repository: &dyn Repository, path: &str) -> Vec<Self> {
        let source = repository.read(path).unwrap_or_default();
        (walk::includes(&source).iter())
            .map(|(spec, form)| Self::new(repository, spec, *form, path))
            .collect()
    }

    fn new(repository: &dyn Repository, spec: &str, form: u32, path: &str) -> Self {
        let spec = spec.trim_start_matches("./");
        let climbs = spec.split('/').any(|component| component == "..");
        // constraint: the shader compiler looks an HLSL `#include` up beside the including file first, either
        // delimiter (`prog/tools/ShaderCompiler2/codeBlocks.cpp:746`), and DXC a quoted one
        // (`Lex/HeaderSearch.cpp:629`)
        if climbs || form == HLSL_INCLUDE {
            let beside = join(dir(path), spec).filter(|joined| repository.contains(joined));
            if climbs || beside.is_some() {
                return Self::Beside(beside);
            }
        }

        Self::Searched {
            spec: spec.to_owned(),
            candidates: (repository.files_named(base(spec)))
                .filter(|candidate| ends_at_segment(candidate, spec))
                .collect(),
        }
    }

    // constraint: the shader compiler takes an include from the first directory its configuration has it search that
    // holds the spelling (`main.cpp:839-867`), else from the directory of the file that writes it
    // (`parser/bparser.cpp:215-223`)
    /// The file that a configuration searching `searched` takes for the include, which `path` writes.
    fn found_by(&self, searched: &[String], path: &str) -> Option<&String> {
        match self {
            Self::Beside(found) => found.as_ref(),
            Self::Searched { spec, candidates } => {
                let including = path.rsplit_once('/').map_or("", |(dir, _)| dir);
                (searched.iter().map(String::as_str))
                    .chain([including])
                    .find_map(|dir| candidates.iter().find(|path| spelled_from(path, dir, spec)))
            }
        }
    }
}

struct Includes<'r> {
    repository: &'r dyn Repository,
    resolver: &'r DshlResolver,
}

impl Includes<'_> {
    fn include(&self, spec: &str, form: u32, path: &str) -> Option<String> {
        let lookup = Lookup::new(self.repository, spec, form, path);
        let (spec, candidates) = match &lookup {
            Lookup::Beside(found) => return found.clone(),
            Lookup::Searched { spec, candidates } => (spec, candidates),
        };
        let nearest = nearest(candidates, path);
        if candidates.len() < 2 {
            return nearest.cloned();
        }

        let by_those_compiling =
            (self.resolver.taken.get(path)).and_then(|included| included.get(spec));
        let taken: BTreeSet<&String> = by_those_compiling.map_or_else(
            || {
                (self.resolver.configurations.iter())
                    .filter(|searched| searched.iter().any(|dir| lies_below(path, dir)))
                    .filter_map(|searched| lookup.found_by(searched, path))
                    .collect()
            },
            |taken| taken.iter().collect(),
        );
        match taken.first() {
            Some(first) if !nearest.is_some_and(|nearest| taken.contains(nearest)) => {
                (taken.len() == 1).then(|| (*first).clone())
            }
            _ => nearest.cloned(),
        }
    }
}

/// The candidate that shares the most leading directories with `path`, unless two share as many.
fn nearest<'c>(candidates: &'c [String], path: &str) -> Option<&'c String> {
    let mut nearest: Option<(usize, &String)> = None;
    let mut tied = false;
    for candidate in candidates {
        let nearness = shared_segments(dir(candidate), dir(path));
        match nearest {
            Some((best, _)) if nearness < best => {}
            Some((best, _)) if nearness == best => tied = true,
            _ => {
                nearest = Some((nearness, candidate));
                tied = false;
            }
        }
    }
    nearest.filter(|_| !tied).map(|(_, winner)| winner)
}

fn spelled_from(path: &str, dir: &str, spec: &str) -> bool {
    path.strip_suffix(spec)
        .is_some_and(|head| head.trim_end_matches('/') == dir)
}

fn lies_below(path: &str, dir: &str) -> bool {
    dir.is_empty()
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl Includes<'_> {
    fn resolve(&self, raw: RawExtraction, path: &str) -> Extraction {
        let (mut extraction, directives) = raw.into_extraction(path);

        for directive in directives {
            match self.include(&directive.spec, directive.form, path) {
                Some(target) if target != path => extraction.includes.push(IncludeRef::new(target)),
                Some(_) => {}
                None => extraction.imports.push(ImportRef::new(
                    directive.spec,
                    Vec::new(),
                    directive.line,
                )),
            }
        }

        extraction
    }
}

fn ends_at_segment(path: &str, spec: &str) -> bool {
    path == spec
        || path
            .strip_suffix(spec)
            .is_some_and(|head| head.ends_with('/'))
}
