use std::ops::Range;

use kartta_lang::path::has_extension;
use kartta_lang::tree::parse;
use kartta_lang::{Conventions, DocComments, Language, RawExtraction, Repository, Resolver};
use tree_sitter::Tree;

use crate::resolve::Packages;

mod repair;
mod skipped;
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
        let grammar = grammar();
        parse(&grammar, source).map_or_else(RawExtraction::default, |tree| {
            let (tree, types) = if tree.root_node().has_error() {
                repaired(&grammar, source, tree)
            } else {
                (tree, Vec::new())
            };
            walk::raw_walk(&tree, source, types)
        })
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Packages)
    }
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_kotlin_ng::LANGUAGE.into()
}

/// The tree of `source` with the shapes the grammar misreads repaired, where its parse `tree` holds an error, and where
/// `source` names a type the tree leaves out.
fn repaired(
    grammar: &tree_sitter::Language,
    source: &[u8],
    mut tree: Tree,
) -> (Tree, Vec<Range<usize>>) {
    let copy = repair::for_parse(source);
    let text = copy.as_ref().map_or(source, |copy| &copy.text);
    if copy.is_some()
        && let Some(again) = parse(grammar, text)
    {
        tree = again;
    }
    let mut skipped = skipped::Skipped::default();
    while skipped.grow(&tree, text) {
        let Some(again) = skipped.parse(grammar, text) else {
            break;
        };
        tree = again;
    }
    (tree, copy.map_or_else(Vec::new, |copy| copy.types))
}
