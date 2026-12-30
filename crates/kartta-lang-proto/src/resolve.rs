use kartta_lang::path::{base, dir, shared_segments};
use kartta_lang::{Extraction, ImportRef, IncludeRef, RawExtraction, Repository, Resolver};

pub(crate) struct Imports;

impl Resolver for Imports {
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        let (mut extraction, directives) = raw.into_extraction(path);
        for directive in directives {
            match imported(&directive.spec, path, repository) {
                Some(target) => extraction.includes.push(IncludeRef::new(target)),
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

// constraint: protoc opens an import below each `--proto_path` root in turn (`importer.cc`,
// `DiskSourceTree::OpenVirtualFile`), and a build file or a `buf.yaml` names the roots, not the tree, so any directory
// is a root an import may be below
/// The file `spec` names from the file at `importing`: one whose path ends with it, else one whose path does without
/// one Go major-version directory. Of several, it is the one that shares the most leading directories with
/// `importing`, `None` on a tie.
fn imported(spec: &str, importing: &str, repository: &dyn Repository) -> Option<String> {
    let mut nearest: ((bool, usize), Option<String>) = ((false, 0), None);
    let mut tied = false;
    let from = dir(importing);
    for candidate in repository.files_named(base(spec)) {
        let as_written = is_below_a_root(&candidate, spec);
        if !as_written && !is_below_a_go_major_version(&candidate, spec) {
            continue;
        }
        let rank = (as_written, shared_segments(dir(&candidate), from));
        if nearest.1.is_none() || rank > nearest.0 {
            nearest = (rank, Some(candidate));
            tied = false;
        } else if rank == nearest.0 {
            tied = true;
        }
    }
    if tied { None } else { nearest.1 }
}

fn is_below_a_root(path: &str, spec: &str) -> bool {
    path.strip_suffix(spec)
        .is_some_and(|root| root.is_empty() || root.ends_with('/'))
}

/// Whether `path` without one of its Go major-version directories ends with `spec`, that directory among the ones
/// `spec` names.
fn is_below_a_go_major_version(path: &str, spec: &str) -> bool {
    path.match_indices("/v").any(|(slash, _)| {
        let (above, below) = path.split_at(slash + 1);
        below.split_once('/').is_some_and(|(directory, rest)| {
            is_go_major_version(directory)
                && spec
                    .strip_suffix(rest)
                    .is_some_and(|start| is_below_a_root(above, start))
        })
    })
}

// constraint: a Go module path ends in a major version from `v2` up, written without a leading zero
// (`golang.org/x/mod/module`, `SplitPathVersion`), so `v1` is a directory as any other
fn is_go_major_version(directory: &str) -> bool {
    directory.strip_prefix('v').is_some_and(|number| {
        !matches!(number, "" | "1")
            && !number.starts_with('0')
            && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}
