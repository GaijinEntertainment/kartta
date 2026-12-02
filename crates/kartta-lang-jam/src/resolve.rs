use kartta_lang::path::{base, dir, join, sole};
use kartta_lang::{Extraction, IncludeRef, RawExtraction, Repository, Resolver};

use crate::walk::{LOCATION_FORM, SOURCE_FORM};

pub(crate) struct Includes;

impl Resolver for Includes {
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        let (mut extraction, directives) = raw.into_extraction(path);
        let mut location = None;
        for directive in directives {
            let target = match directive.form {
                LOCATION_FORM => {
                    location = Some(directive.spec).filter(|spec| !spec.is_empty());
                    continue;
                }
                SOURCE_FORM => source(&directive.spec, location.as_deref(), path, repository),
                _ => included(&directive.spec, path, repository),
            };
            if let Some(target) = target {
                extraction.includes.push(IncludeRef::new(target));
            }
        }
        extraction
    }
}

// constraint: Jam opens an included path from the directory it runs in, which is the top jamfile's, and most includes
// name the file below a variable that holds the tree's root, as `$(Root)/prog/rules.jam`; so a path that starts with
// expansions names its literal tail from the root, or else the one file whose path ends in it at a segment, and a
// literal path names a file beside the including one, or else one from the root; an expansion past the literal part
// names nothing, since the extraction cannot spell what it holds
fn included(spec: &str, path: &str, repository: &dyn Repository) -> Option<String> {
    let mut segments = spec.split('/');
    let mut tail = spec;
    let mut expanded = false;
    while let Some(segment) = segments.next().filter(|segment| expansions_alone(segment)) {
        expanded = true;
        tail = tail.get(segment.len()..)?.trim_start_matches('/');
    }
    if tail.is_empty() || tail.contains("$(") || tail.starts_with('/') {
        return None;
    }
    let found = |candidate: String| repository.contains(&candidate).then_some(candidate);
    if !expanded && let Some(beside) = join(dir(path), tail).and_then(found) {
        return Some(beside);
    }
    let tail = join("", tail)?;
    if repository.contains(&tail) {
        return Some(tail);
    }
    if !expanded {
        return None;
    }
    let ending = repository.files_named(base(&tail)).filter(|file| {
        file.strip_suffix(tail.as_str())
            .is_some_and(|parent| parent.ends_with('/'))
    });
    sole(ending)
}

// constraint: the build rules compile a source below the directory the last `Location` names, which is the jamfile's
// own on nearly every jamfile, and nowhere else; where the file assigns none the extraction can spell, the jamfile's
// directory stands for it
fn source(
    word: &str,
    location: Option<&str>,
    path: &str,
    repository: &dyn Repository,
) -> Option<String> {
    let candidate = join(location.unwrap_or_else(|| dir(path)), word)?;
    repository.contains(&candidate).then_some(candidate)
}

// constraint: a segment names its expansions' values alone only where it holds nothing else, as `$(Root)` or
// `$(A)$(B)` do; `x$(A)` or `$(A)x` spells a literal part beside them
fn expansions_alone(segment: &str) -> bool {
    let mut rest = segment;
    while let Some(inside) = rest.strip_prefix("$(") {
        let mut depth = 1_usize;
        let Some(close) = inside.bytes().position(|byte| {
            match byte {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            depth == 0
        }) else {
            return false;
        };
        rest = inside.get(close + 1..).unwrap_or_default();
    }
    rest.is_empty() && segment.starts_with("$(")
}
