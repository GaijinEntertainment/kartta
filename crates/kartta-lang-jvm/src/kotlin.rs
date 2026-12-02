use kartta_lang::path::has_extension;
use kartta_lang::tree::{parse, preorder};
use kartta_lang::{Conventions, DocComments, Language, RawExtraction, Repository, Resolver};
use tree_sitter::Tree;

use crate::resolve::Packages;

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
        let Some(mut tree) = parse(&grammar, source) else {
            return RawExtraction::default();
        };
        let mut renamed: Option<Vec<u8>> = None;
        let mut skipped = skipped::Skipped::default();
        loop {
            if let Some(at) = unread_suspend(&tree) {
                renamed.get_or_insert_with(|| source.to_vec())[at] = b'_';
            } else if !skipped.grow(&tree, renamed.as_deref().unwrap_or(source)) {
                break;
            }
            let Some(again) = skipped.parse(&grammar, renamed.as_deref().unwrap_or(source)) else {
                break;
            };
            tree = again;
        }
        walk::raw_walk(&tree, source)
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Packages)
    }
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_kotlin_ng::LANGUAGE.into()
}

// constraint: Kotlin reads the soft keyword `suspend` as a name too (specification KotlinParser.g4:922, compiler
// KtTokens.java:366), where tree-sitter-kotlin-ng 1.1.0 reads it only as a modifier and parses nothing past such a name
/// The start of the last `suspend` keyword the parse `tree` left in an error, which the walk reads as a name.
fn unread_suspend(tree: &Tree) -> Option<usize> {
    let root = tree.root_node();
    if !root.has_error() {
        return None;
    }
    let mut last = None;
    preorder(root, |node| {
        if node.kind() == "suspend"
            && node.parent().is_some_and(|parent| {
                parent.is_error()
                    || (parent.kind() == "type_modifiers"
                        && parent.parent().is_some_and(|outer| outer.is_error()))
            })
        {
            last = Some(node.start_byte());
        }
        node.has_error() || node.kind() == "type_modifiers"
    });
    last
}
