use std::sync::OnceLock;

use kartta_lang::RawExtraction;
use kartta_lang::path::base;
use kartta_lang::tree::{hold, node_types_digest, parse};
use tree_sitter::Language;

use crate::generated::is_generated_source;
use crate::syntax::is_module;
use crate::walk;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavor {
    TypeScript,
    Tsx,
    JavaScript,
}

impl Flavor {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::JavaScript => "javascript",
        }
    }

    const fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::TypeScript => &["ts", "mts", "cts"],
            Self::Tsx => &["tsx"],
            Self::JavaScript => &["js", "jsx", "mjs", "cjs"],
        }
    }

    pub(crate) fn claims(self, path: &str) -> bool {
        base(path).rsplit_once('.').is_some_and(|(_, extension)| {
            (self.extensions().iter()).any(|own| extension.eq_ignore_ascii_case(own))
        })
    }

    pub(crate) fn extract(self, source: &[u8]) -> RawExtraction {
        parse(&self.grammar(), source).map_or_else(RawExtraction::default, |tree| {
            let (mut raw, commonjs) = walk::walk(&tree, source, is_generated_source(source), self);
            // constraint: TypeScript reads what marks a CommonJS module in a JavaScript file alone
            // (`binder.ts:3021-3023`; `utilities.ts` getAssignmentDeclarationKind)
            if is_module(tree.root_node()) || (commonjs && self == Self::JavaScript) {
                walk::mark_module(&mut raw);
            }
            hold(&mut raw, &tree);
            raw
        })
    }

    /// Whether a call of the flavor's code passes a count of arguments its callee's parameters take, as the compiler
    /// checks it.
    // constraint: JavaScript binds a parameter no argument fills to `undefined` (ecma262 spec.html:10123) and keeps
    // every argument in `arguments` (spec.html:14240), and TypeScript reads an untyped JavaScript signature as
    // requiring none (checker.ts:38587-38589), so a JavaScript call of any count may be meant
    pub(crate) const fn counts_arguments(self) -> bool {
        !matches!(self, Self::JavaScript)
    }

    pub(crate) fn fingerprint(self) -> &'static [u8] {
        static FINGERPRINTS: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];

        FINGERPRINTS[self as usize].get_or_init(|| {
            kartta_lang::tree::fingerprint(env!("SOURCE_ID"), &self.grammar(), self.node_types())
        })
    }

    pub(crate) fn grammar(self) -> Language {
        match self {
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        }
    }

    const fn node_types(self) -> u64 {
        const TYPESCRIPT: u64 = node_types_digest(tree_sitter_typescript::TYPESCRIPT_NODE_TYPES);
        const TSX: u64 = node_types_digest(tree_sitter_typescript::TSX_NODE_TYPES);
        const JAVASCRIPT: u64 = node_types_digest(tree_sitter_javascript::NODE_TYPES);

        match self {
            Self::TypeScript => TYPESCRIPT,
            Self::Tsx => TSX,
            Self::JavaScript => JAVASCRIPT,
        }
    }
}
