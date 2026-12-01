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
/// The file `spec` names from the file at `importing`, `None` where no file of the repository ends with it, or
/// several do and none shares more leading directories with `importing` than the others.
fn imported(spec: &str, importing: &str, repository: &dyn Repository) -> Option<String> {
    let mut nearest: (usize, Option<String>) = (0, None);
    let mut tied = false;
    let from = dir(importing);
    let named = repository.files_named(base(spec)).filter(|candidate| {
        candidate
            .strip_suffix(spec)
            .is_some_and(|root| root.is_empty() || root.ends_with('/'))
    });
    for candidate in named {
        let shared = shared_segments(dir(&candidate), from);
        if nearest.1.is_none() || shared > nearest.0 {
            nearest = (shared, Some(candidate));
            tied = false;
        } else if shared == nearest.0 {
            tied = true;
        }
    }
    if tied { None } else { nearest.1 }
}
