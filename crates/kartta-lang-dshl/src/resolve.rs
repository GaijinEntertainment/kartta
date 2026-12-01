use kartta_lang::path::{base, dir, join, shared_segments};
use kartta_lang::{Extraction, ImportRef, IncludeRef, RawExtraction, Repository, Resolver};

/// The form of a DSHL `include`.
pub(crate) const INCLUDE: u32 = 0;
/// The form of an HLSL `#include`, of an HLSL file or of an `hlsl { }` block.
pub(crate) const HLSL_INCLUDE: u32 = 1;

pub(crate) struct DshlResolver;

impl Resolver for DshlResolver {
    fn resolve(&self, raw: RawExtraction, path: &str, repository: &dyn Repository) -> Extraction {
        Includes { repository }.resolve(raw, path)
    }
}

struct Includes<'r> {
    repository: &'r dyn Repository,
}

impl Includes<'_> {
    // constraint: the shader compiler looks an include up under the include paths of the build configuration that
    // compiles the file, which the repository does not tie to a file, so a spelling is matched against the paths
    // that end in it, and of several the one nearest the including file wins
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

        let mut nearest: Option<(usize, String)> = None;
        let mut tied = false;
        let candidates = self
            .repository
            .files_named(base(spec))
            .filter(|candidate| ends_at_segment(candidate, spec));
        for candidate in candidates {
            let nearness = shared_segments(dir(&candidate), dir(path));
            match &nearest {
                Some((best, _)) if nearness < *best => {}
                Some((best, _)) if nearness == *best => tied = true,
                _ => {
                    nearest = Some((nearness, candidate));
                    tied = false;
                }
            }
        }
        nearest.filter(|_| !tied).map(|(_, winner)| winner)
    }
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
