use std::any::Any;
use std::collections::BTreeSet;

use kartta_lang::path::{base, dir, join, shared_segments};
use kartta_lang::{Extraction, ImportRef, IncludeRef, RawExtraction, Repository, Resolver};

use crate::configurations::searched_dirs;

/// The form of a DSHL `include`.
pub(crate) const INCLUDE: u32 = 0;
/// The form of an HLSL `#include`, of an HLSL file or of an `hlsl { }` block.
pub(crate) const HLSL_INCLUDE: u32 = 1;

#[derive(PartialEq)]
pub(crate) struct DshlResolver {
    configurations: BTreeSet<Vec<String>>,
}

impl DshlResolver {
    pub(crate) fn new(repository: &dyn Repository) -> Self {
        Self {
            configurations: searched_dirs(repository),
        }
    }
}

impl Resolver for DshlResolver {
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        Includes {
            repository,
            configurations: &self.configurations,
        }
        .resolve(raw, path)
    }

    fn resolves_as(&self, kept: &dyn Resolver) -> bool {
        (kept as &dyn Any).downcast_ref::<Self>() == Some(self)
    }
}

struct Includes<'r> {
    repository: &'r dyn Repository,
    configurations: &'r BTreeSet<Vec<String>>,
}

impl Includes<'_> {
    fn include(&self, spec: &str, form: u32, path: &str) -> Option<String> {
        let spec = spec.trim_start_matches("./");
        let beside = || join(dir(path), spec).filter(|joined| self.repository.contains(joined));
        if spec.split('/').any(|component| component == "..") {
            return beside();
        }
        // constraint: the shader compiler looks an HLSL `#include` up beside the including file first, either
        // delimiter (`prog/tools/ShaderCompiler2/codeBlocks.cpp:746`), and DXC a quoted one
        // (`Lex/HeaderSearch.cpp:629`)
        if let Some(found) = (form == HLSL_INCLUDE).then(beside).flatten() {
            return Some(found);
        }

        let candidates: Vec<String> = self
            .repository
            .files_named(base(spec))
            .filter(|candidate| ends_at_segment(candidate, spec))
            .collect();
        let nearest = nearest(&candidates, path);
        if candidates.len() < 2 {
            return nearest.cloned();
        }

        let taken = self.taken_by_configurations(&candidates, spec, path);
        match taken.split_first() {
            Some((first, others)) if !nearest.is_some_and(|nearest| taken.contains(&nearest)) => {
                (others.iter().all(|other| other == first)).then(|| (*first).clone())
            }
            _ => nearest.cloned(),
        }
    }

    // constraint: the shader compiler takes an include from the first directory its configuration has it search that
    // holds the spelling (`main.cpp:839-867`), else from the directory of the file that writes it
    // (`parser/bparser.cpp:215-223`); which configurations compile a file is written nowhere, so each that searches a
    // directory above it is asked
    fn taken_by_configurations<'c>(
        &self,
        candidates: &'c [String],
        spec: &str,
        path: &str,
    ) -> Vec<&'c String> {
        let including = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        (self.configurations.iter())
            .filter(|searched| searched.iter().any(|dir| lies_below(path, dir)))
            .filter_map(|searched| {
                (searched.iter().map(String::as_str))
                    .chain([including])
                    .find_map(|dir| candidates.iter().find(|path| spelled_from(path, dir, spec)))
            })
            .collect()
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
