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

// constraint: a class body sees the instance of the class around it where it is an `inner` one, and the object around
// it always, Kotlin specification `declarations.md`:957-961 ("Classifier declaration scopes") at `0f762a23`
/// Whether the code of the nested type that the signature `nested` declares has an instance in scope of the type around
/// it, declared by `around`: `nested` is an inner class, or `around` an object.
pub(crate) fn has_the_outer_instance(nested: &str, around: &str) -> bool {
    let is_a_kind = |word: &&str| matches!(*word, "class" | "interface" | "object");
    (nested.split_whitespace())
        .take_while(|word| !is_a_kind(word))
        .any(|word| word == "inner")
        || around.split_whitespace().find(is_a_kind) == Some("object")
}

/// Whether the definition that `signature` declares is marked `private`.
pub(crate) fn is_private(signature: &str) -> bool {
    (signature.split_whitespace())
        .take_while(|word| {
            !matches!(
                *word,
                "fun" | "val" | "var" | "class" | "interface" | "object" | "typealias"
            )
        })
        .any(|word| word == "private")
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
