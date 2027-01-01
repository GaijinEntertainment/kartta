//! Parsing and walking a tree-sitter tree, for a language that extracts through tree-sitter.

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::ops::Range;

use tree_sitter::{Language, Node, Parser, Tree};

use crate::fingerprint::{OFFSET, fnv};
use crate::{HeldSymbol, RawExtraction, Symbol, SymbolId, SymbolKind};

/// The tree of `source` in `grammar`, or `None` when this tree-sitter cannot load the grammar.
///
/// The parse runs on the parser this thread keeps for the grammar, which the thread makes the first time it parses
/// with it.
#[must_use]
pub fn parse(grammar: &Language, source: &[u8]) -> Option<Tree> {
    thread_local! {
        static PARSERS: RefCell<Vec<Parser>> = const { RefCell::new(Vec::new()) };
    }

    PARSERS.with_borrow_mut(|parsers| {
        let kept = parsers.iter().position(|parser| {
            parser
                .language()
                .is_some_and(|language| *language == *grammar)
        });
        let at = if let Some(at) = kept {
            at
        } else {
            let mut parser = Parser::new();
            parser.set_language(grammar).ok()?;
            parsers.push(parser);
            parsers.len() - 1
        };
        parsers[at].parse(source, None)
    })
}

/// What `walk` extracts from the tree of `source` in `grammar`, with what [holds](hold) its definitions, or nothing
/// when this tree-sitter cannot load the grammar.
pub fn extract(
    grammar: &Language,
    source: &[u8],
    walk: impl FnOnce(&Tree, &[u8]) -> RawExtraction,
) -> RawExtraction {
    parse(grammar, source).map_or_else(RawExtraction::default, |tree| {
        let mut raw = walk(&tree, source);
        hold(&mut raw, &tree);
        raw
    })
}

/// Records in `raw` what holds each definition of `tree` whose lines do not say it
/// ([`Extraction::held_symbols`](crate::Extraction::held_symbols)), and takes the [bytes](Symbol::bytes) it reads that
/// from.
pub fn hold(raw: &mut RawExtraction, tree: &Tree) {
    let mut placed: Vec<Placed> = (raw.symbols.iter_mut().zip(0..))
        .map(|(symbol, id)| (std::mem::take(&mut symbol.bytes), SymbolId(id)))
        .filter(|(bytes, _)| !bytes.is_empty())
        .collect();
    placed.sort_by_key(|(bytes, _)| (bytes.start, Reverse(bytes.end)));

    let mut open: Vec<&Placed> = Vec::new();
    let mut unheld = Vec::new();
    for definition in &placed {
        while (open.pop_if(|(outer, _)| outer.end <= definition.0.start)).is_some() {}
        match past_lines(&raw.symbols, &open, definition) {
            Some(held) if held.holder.is_some() => raw.held_symbols.push(held),
            Some(_) => unheld.push(definition),
            None => {}
        }
        open.push(definition);
    }
    hold_in_nameless(&unheld, tree, &mut raw.held_symbols);
    (raw.held_symbols).sort_unstable_by_key(|held| held.symbol);
}

type Placed = (Range<u32>, SymbolId);

/// The innermost function of `open` around `definition`, or none, where `definition` has no owner and the lines do not
/// say what holds it.
fn past_lines(symbols: &[Symbol], open: &[&Placed], (bytes, id): &Placed) -> Option<HeldSymbol> {
    let symbol = &symbols[id.0 as usize];
    if symbol.owner.is_some() {
        return None;
    }
    let mut around = (open.iter().rev())
        .filter(|(outer, _)| outer.end >= bytes.end)
        .map(|&&(_, outer)| (outer, &symbols[outer.0 as usize]));
    let function = (around.clone()).find(|(_, outer)| is_function(outer.kind));
    let said = function.map_or_else(
        || around.any(|(_, outer)| lines_hold(outer, symbol)),
        |(_, outer)| lines_hold(outer, symbol),
    );
    (!said).then(|| HeldSymbol::new(*id, function.map(|(holder, _)| holder)))
}

/// Adds to `held` each of `definitions`, in source order, that a function or a block without a name holds.
fn hold_in_nameless(definitions: &[&Placed], tree: &Tree, held: &mut Vec<HeldSymbol>) {
    let mut waiting = definitions.iter().peekable();
    if waiting.peek().is_none() {
        return;
    }
    preorder(tree.root_node(), |node| {
        let around = bytes(node);
        while let Some((inner, symbol)) = waiting.peek() {
            if inner.start >= around.end {
                return false;
            }
            let holds = around != *inner && around.start <= inner.start && inner.end <= around.end;
            if holds && !is_nameless(node) {
                return true;
            }
            if holds {
                held.push(HeldSymbol::new(*symbol, None));
            }
            waiting.next();
        }
        false
    });
}

const fn is_function(kind: SymbolKind) -> bool {
    matches!(kind, SymbolKind::Function | SymbolKind::Method)
}

/// Whether the lines of `outer`, whose bytes hold `inner`, say that it does, as an outline reads them: `inner` starts
/// strictly inside them, or is a field or a method in the signature of a function.
const fn lines_hold(outer: &Symbol, inner: &Symbol) -> bool {
    let line = inner.line;
    (outer.line < line && line < outer.end_line)
        || (is_function(outer.kind) && matches!(inner.kind, SymbolKind::Field | SymbolKind::Method))
}

/// Whether `node` is a function or a block without a name, in the grammars of the languages that give
/// [`Symbol::bytes`].
fn is_nameless(node: Node<'_>) -> bool {
    match node.kind() {
        "anonymous_function"
        | "arrow_function"
        | "do_block"
        | "function_expression"
        | "function_literal"
        | "generator_function"
        | "lambda_expression" => true,
        // constraint: a `block` with a body is Ruby's `{ }`; in the other grammars it is the body of a function or of
        // a statement, and has no field
        "block" => node.child_by_field_name("body").is_some(),
        // constraint: Lua's grammar names a function without a name so, and C++'s every function, whose node is wider
        // than the bytes of its symbol, which start at the declarator
        "function_definition" => node.child_by_field_name("declarator").is_none(),
        _ => false,
    }
}

/// The [fingerprint](crate::Language::fingerprint) of the calling language crate, built once per process.
///
/// It is [`tree::fingerprint`](crate::tree::fingerprint) over the crate's `SOURCE_ID`, the grammar `$grammar` and the
/// [digest](crate::tree::node_types_digest) of the node types `$node_types`, a constant expression the digest is
/// computed from at compile time. The crate's build script sets `SOURCE_ID` through
/// [`set_source_id`](crate::fingerprint::set_source_id).
///
/// Node types of about a megabyte or more outlast the step limit of rustc's `long_running_const_eval` lint, which then
/// needs allowing on the item that calls the macro.
#[macro_export]
macro_rules! tree_sitter_fingerprint {
    ($grammar:expr, $node_types:expr) => {{
        const NODE_TYPES: u64 = $crate::tree::node_types_digest($node_types);
        static FINGERPRINT: ::std::sync::OnceLock<::std::vec::Vec<u8>> =
            ::std::sync::OnceLock::new();
        FINGERPRINT
            .get_or_init(|| $crate::tree::fingerprint(env!("SOURCE_ID"), &$grammar, NODE_TYPES))
    }};
}

/// The [fingerprint](crate::Language::fingerprint) of a language that extracts through `grammar`.
///
/// It holds `source_id`, the identity of the language crate's code and dependency versions that
/// [`set_source_id`](crate::fingerprint::set_source_id) hands its build, then the grammar's version, `node_types`,
/// which is the [digest](node_types_digest) of its node types and not the node types themselves, and its counts of ABI
/// version, node kinds, parse states and fields. `source_id` follows the versions of the grammar crate and of
/// tree-sitter that the build's `Cargo.lock` resolves, so an update of either changes it. A build that finds no lock
/// follows only the manifest's version requirements, and the rest covers a later release it resolves as far as that
/// release changes its version metadata, node types or counts: many grammars of ABI 14 carry no version metadata.
#[must_use]
pub fn fingerprint(source_id: &str, grammar: &Language, node_types: u64) -> Vec<u8> {
    let version = grammar.metadata().map_or([0; 3], |version| {
        [
            version.major_version,
            version.minor_version,
            version.patch_version,
        ]
    });
    let counts = [
        grammar.abi_version(),
        grammar.node_kind_count(),
        grammar.parse_state_count(),
        grammar.field_count(),
    ];

    let mut fingerprint = source_id.as_bytes().to_vec();
    fingerprint.extend_from_slice(&version);
    fingerprint.extend_from_slice(&node_types.to_le_bytes());
    for count in counts {
        fingerprint.extend_from_slice(&u64::try_from(count).unwrap_or(u64::MAX).to_le_bytes());
    }
    fingerprint
}

/// The digest of a grammar's node types, its `node-types.json`, that [`fingerprint`] holds.
///
/// A constant that holds it computes it at compile time, so the node types never reach the binary.
#[must_use]
pub const fn node_types_digest(node_types: &str) -> u64 {
    fnv(OFFSET, node_types.as_bytes())
}

/// Calls `visit` with `node` and every node under it in pre-order, and descends into a node's children only when
/// `visit` returns `true` for it.
///
/// A cursor yields nodes already in pre-order, which is the order a walk that keeps a stack of enclosing scopes
/// needs: a scope is open while the nodes visited start before its end. A node lives as long as the tree, so such a
/// stack can hold the enclosing nodes themselves.
pub fn preorder<'t>(node: Node<'t>, mut visit: impl FnMut(Node<'t>) -> bool) {
    let mut cursor = node.walk();

    loop {
        if visit(cursor.node()) && cursor.goto_first_child() {
            continue;
        }

        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// The one-based line of `row`, a zero-based row of a tree-sitter point, and `u32::MAX` for a row past it.
#[must_use]
pub fn line(row: usize) -> u32 {
    u32::try_from(row).map_or(u32::MAX, |row| row.saturating_add(1))
}

/// The bytes `node` spans, as [`Symbol::bytes`] holds them.
#[must_use]
pub fn bytes(node: Node<'_>) -> Range<u32> {
    let at = |byte| u32::try_from(byte).unwrap_or(u32::MAX);
    at(node.start_byte())..at(node.end_byte())
}

/// The text of `node` in `source`, decoded lossily where it is not UTF-8, so a name with a stray byte keeps its
/// symbol rather than losing it.
#[must_use]
pub fn text(node: Node<'_>, source: &[u8]) -> String {
    String::from_utf8_lossy(&source[node.byte_range()]).into_owned()
}

/// The declaration's text up to its `body` field, or to its end without one, its comments and a trailing `;`
/// dropped: the signature of a symbol. `None` when nothing is left.
#[must_use]
pub fn signature(node: Node<'_>, source: &[u8]) -> Option<String> {
    signature_from(node.start_byte(), node, source)
}

/// [`signature`] starting at the byte `start` rather than at `node`, while `node`'s body still ends it: the signature
/// of a function bound to a name, which starts at the name rather than at the anonymous function.
#[must_use]
pub fn signature_from(start: usize, node: Node<'_>, source: &[u8]) -> Option<String> {
    let end = node
        .child_by_field_name("body")
        .map_or_else(|| node.end_byte(), |body| body.start_byte());
    let text = uncommented(node, start..end, source);
    let text = text.trim_end().trim_end_matches(';').trim_end();

    (!text.is_empty()).then(|| text.to_owned())
}

/// The text of `source[range]`, decoded lossily, without the comments the tree holds in it up to `node`'s end.
///
/// The spaces and tabs before a comment go with it, and a space stays where it parted two words, so `float /*dt*/)`
/// keeps `float)` and `int/*w*/x` keeps `int x`. A comment is an extra node, which the grammar lets stand between any
/// two tokens, whose kind ends in `comment`; another extra, such as a heredoc body, stays.
#[must_use]
pub fn uncommented<'s>(node: Node<'_>, range: Range<usize>, source: &'s [u8]) -> Cow<'s, str> {
    // constraint: the walk below costs 1.2% of a whole tree's extraction, and every shipped grammar's comment token
    // starts with `//`, `/*`, `#`, `--` (Lua, and JavaScript's `<!--` and `-->`) or `=begin` (Ruby), so text that holds
    // none of them holds no comment; a language whose comments open otherwise adds its opener here
    let bytes = &source[range.clone()];
    if !bytes.contains(&b'#')
        && !bytes
            .windows(2)
            .any(|pair| matches!(pair, b"//" | b"/*" | b"--" | b"=b"))
    {
        return String::from_utf8_lossy(bytes);
    }
    let mut covering = node;
    while covering.start_byte() > range.start {
        let Some(parent) = covering.parent() else {
            break;
        };
        covering = parent;
    }

    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii();
    let mut kept: Option<String> = None;
    let mut at = range.start;
    preorder(covering, |inner| {
        if inner.end_byte() <= range.start || inner.start_byte() >= range.end {
            return false;
        }
        let comment = inner.is_extra() && inner.kind().ends_with("comment");
        if comment {
            let text = kept.get_or_insert_with(|| String::with_capacity(range.len()));
            text.push_str(&String::from_utf8_lossy(
                &source[at..inner.start_byte().max(at)],
            ));
            text.truncate(text.trim_end_matches([' ', '\t']).len());
            at = inner.end_byte().min(range.end);
            if text.bytes().next_back().is_some_and(word)
                && source[at..range.end]
                    .first()
                    .is_some_and(|&byte| word(byte))
            {
                text.push(' ');
            }
        }
        !comment
    });
    let Some(mut text) = kept else {
        return String::from_utf8_lossy(&source[range]);
    };
    text.push_str(&String::from_utf8_lossy(&source[at..range.end]));
    Cow::Owned(text)
}

/// `node`'s children, in order.
pub fn child_nodes(node: Node<'_>) -> impl DoubleEndedIterator<Item = Node<'_>> {
    let count = node.child_count();
    let (indexed, listed) = if count > INDEXED_WIDTH {
        (0..0, node.children(&mut node.walk()).collect())
    } else {
        (0..count, Vec::new())
    };
    indexed
        .filter_map(move |index| node.child(index))
        .chain(listed)
}

/// `node`'s named children, in order.
#[expect(
    clippy::cast_possible_truncation,
    reason = "tree-sitter counts a node's children in a uint32_t, which the binding only widens to usize"
)]
pub fn named_child_nodes(node: Node<'_>) -> impl DoubleEndedIterator<Item = Node<'_>> {
    let count = node.named_child_count() as u32;
    let (indexed, listed) = if count > INDEXED_WIDTH {
        (0..0, node.named_children(&mut node.walk()).collect())
    } else {
        (0..count, Vec::new())
    };
    indexed
        .filter_map(move |index| node.named_child(index))
        .chain(listed)
}

// constraint: `ts_node_child` restarts from the first child on each index, and a cursor allocates a stack per call
const INDEXED_WIDTH: u32 = 16;

/// The closures open around a walk's position: the function literals, lambdas and closures it entered and has not
/// passed, each by its byte span, innermost last.
///
/// A walk opens each closure as it enters it and asks, of a call it records, whether a closure inside the code that
/// holds the call is open there, which is what [`CallRef::in_closure`](crate::CallRef::in_closure) marks.
///
/// Each call of [`open`](Self::open), [`hold`](Self::hold) and [`hold_any`](Self::hold_any) drops the closures that
/// end at or before the position it names, so a walk names positions in source order and never one before the last.
#[derive(Debug, Default)]
pub struct Closures(Vec<Range<usize>>);

impl Closures {
    /// Opens `closure`, the node of a function literal, a lambda or a closure the walk enters.
    pub fn open(&mut self, closure: Node<'_>) {
        self.close(closure.start_byte());
        self.0.push(closure.byte_range());
    }

    /// Whether a closure that starts past `holder_start`, inside the code of the definition that starts there, is
    /// open at `at`. A closure that starts at or before it holds the definition, or is the definition's own body,
    /// and holds none of the definition's calls.
    pub fn hold(&mut self, at: usize, holder_start: usize) -> bool {
        self.close(at);
        self.0
            .last()
            .is_some_and(|closure| closure.start > holder_start)
    }

    /// Whether any closure is open at `at`, as one holds a call at file scope, which no definition holds.
    pub fn hold_any(&mut self, at: usize) -> bool {
        self.close(at);
        !self.0.is_empty()
    }

    fn close(&mut self, at: usize) {
        while self.0.pop_if(|closure| closure.end <= at).is_some() {}
    }
}
