use kartta_lang::path::has_extension;
use kartta_lang::{Conventions, DocComments, Language, RawExtraction, Repository, Resolver};

use crate::resolve::Packages;

mod walk;

/// The Kotlin language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Kotlin;

impl Kotlin {
    /// The Kotlin language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Language for Kotlin {
    fn name(&self) -> &'static str {
        "kotlin"
    }

    fn family(&self) -> &'static str {
        "jvm"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["kt", "kts"])
    }

    fn fingerprint(&self) -> &[u8] {
        kartta_lang::tree_sitter_fingerprint!(grammar(), tree_sitter_kotlin_ng::NODE_TYPES)
    }

    // constraint: the first language of a family gives the family's graph its conventions and its resolver, ADR 3.122,
    // so Kotlin answers Java's
    fn conventions(&self) -> Conventions {
        crate::CONVENTIONS
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::C_LIKE
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        kartta_lang::tree::extract(&grammar(), source, walk::raw_walk)
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Packages)
    }
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_kotlin_ng::LANGUAGE.into()
}
