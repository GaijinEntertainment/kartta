use std::ops::Range;

use kartta_lang::tree::{child_nodes, parse, preorder};
use tree_sitter::{Language, Node, Parser, Point, Tree};

/// The bytes of a Kotlin file its parse leaves out, so the grammar reads shapes Kotlin accepts and it does not.
#[derive(Debug, Default)]
pub(super) struct Skipped {
    /// Sorted by start; a run of `$` in a line comment that a gap leaves out lies inside the gap's range.
    ranges: Vec<Range<usize>>,
    /// The gaps before a primary constructor the last parse left out.
    unchecked: Vec<Gap>,
    /// The start of each gap that left its class without a primary constructor, never left out again.
    refused: Vec<usize>,
    dollars: bool,
}

/// The bytes one shape leaves out, and the start of the class whose primary constructor they open, if they open one.
#[derive(Debug)]
struct Gap {
    class: Option<usize>,
    ranges: Vec<Range<usize>>,
}

impl Skipped {
    /// Leaves out more of `text` where its parse `tree` shows a shape the grammar misreads, or takes back a gap that
    /// gave its class no primary constructor; whether anything changed.
    pub(super) fn grow(&mut self, tree: &Tree, text: &[u8]) -> bool {
        let root = tree.root_node();
        let mut grown = self.refuse_unread(root);
        let error = root.has_error();
        if error && !self.dollars && text.windows(3).any(|window| window == b"$$\"") {
            self.dollars = true;
            self.skip_dollar_prefixes(text);
            grown = true;
        }
        if !error && !self.dollars {
            return grown;
        }
        let mut gaps = Vec::new();
        preorder(root, |node| {
            match node.kind() {
                "class_declaration" if error => gaps.extend(constructor_gap(node, text)),
                "string_literal" | "multiline_string_literal" if self.dollars => {
                    gaps.extend(unread_interpolations(node, text));
                }
                _ => {}
            }
            true
        });
        for gap in gaps {
            let Some(first) = gap.ranges.first() else {
                continue;
            };
            if self.refused.contains(&first.start) || self.ranges.contains(first) {
                continue;
            }
            for range in &gap.ranges {
                self.insert(range.clone());
            }
            if gap.class.is_some() {
                self.unchecked.push(gap);
            }
            grown = true;
        }
        grown
    }

    /// The tree of `text` without the bytes left out.
    pub(super) fn parse(&self, grammar: &Language, text: &[u8]) -> Option<Tree> {
        if self.ranges.is_empty() {
            return parse(grammar, text);
        }
        let mut parser = Parser::new();
        parser.set_language(grammar).ok()?;
        parser.set_included_ranges(&self.included(text)).ok()?;
        parser.parse(text, None)
    }

    fn refuse_unread(&mut self, root: Node<'_>) -> bool {
        let mut refused = false;
        for gap in std::mem::take(&mut self.unchecked) {
            if gap
                .class
                .is_some_and(|class| !has_primary_constructor(root, class))
            {
                self.ranges.retain(|range| !gap.ranges.contains(range));
                self.refused
                    .extend(gap.ranges.first().map(|first| first.start));
                refused = true;
            }
        }
        refused
    }

    // constraint: Kotlin opens a string with any run of `$` before its quote, and a run of fewer `$` than that in it
    // is text (compiler Kotlin.flex:137-142 and :166-206), where tree-sitter-kotlin-ng 1.1.0 takes no `$` before quotes
    fn skip_dollar_prefixes(&mut self, text: &[u8]) {
        for (at, _) in text.iter().enumerate().filter(|(_, byte)| **byte == b'"') {
            let run = dollars_before(text, at);
            if run >= 2 {
                self.insert(at - run..at);
            }
        }
    }

    fn insert(&mut self, range: Range<usize>) {
        let at = self.ranges.partition_point(|kept| kept.start < range.start);
        self.ranges.insert(at, range);
    }

    fn included(&self, text: &[u8]) -> Vec<tree_sitter::Range> {
        let mut included = Vec::with_capacity(self.ranges.len() + 1);
        let (mut at, mut point) = (0, Point::new(0, 0));
        for skip in self
            .ranges
            .iter()
            .cloned()
            .chain(std::iter::once(text.len()..text.len()))
        {
            let (start, end) = (skip.start.max(at), skip.end.max(at));
            let end_point = advance(point, text.get(at..start).unwrap_or_default());
            if start > at {
                included.push(tree_sitter::Range {
                    start_byte: at,
                    end_byte: start,
                    start_point: point,
                    end_point,
                });
            }
            point = advance(end_point, text.get(start..end).unwrap_or_default());
            at = end;
        }
        included
    }
}

// constraint: Kotlin reads a primary constructor past line breaks and comments after the class name or type parameters
// (specification KotlinParser.g4:61-63, compiler KotlinParsing.java:1058-1081), where tree-sitter-kotlin-ng 1.1.0 ends
// the class at the line break and parses nothing of the file past the constructor
/// The whitespace between a class's name or type parameters and its primary constructor on a later line, which the
/// grammar ends the class before where Kotlin does not: a `(`, an annotation, or modifiers and `constructor`. The
/// line comments between go too, the block comments stay, and so does a space before the constructor where one parts
/// two words.
fn constructor_gap(class: Node<'_>, text: &[u8]) -> Option<Gap> {
    let last = class.child(class.child_count().checked_sub(1)?)?;
    if !matches!(last.kind(), "identifier" | "type_parameters") {
        return None;
    }
    let (mut ranges, next) = blanks(text, class.end_byte())?;
    let opens = match text.get(next)? {
        b'(' | b'@' => true,
        byte if byte.is_ascii_alphabetic() => opens_constructor(text.get(next..)?),
        _ => false,
    };
    if !opens || !text.get(class.end_byte()..next)?.contains(&b'\n') {
        return None;
    }
    if let Some(last) = ranges.last_mut().filter(|last| last.end == next) {
        match text.get(next - 1) {
            Some(b' ' | b'\t') => last.end -= 1,
            _ if text.get(next).is_some_and(u8::is_ascii_alphabetic) => return None,
            _ => {}
        }
    }
    ranges.retain(|range| !range.is_empty());
    Some(Gap {
        class: Some(class.start_byte()),
        ranges,
    })
}

/// The runs of whitespace and line comments from `at` to the next token past them and the block comments among them,
/// and where that token starts; `None` for a block comment that does not end.
fn blanks(text: &[u8], mut at: usize) -> Option<(Vec<Range<usize>>, usize)> {
    let mut runs = Vec::new();
    loop {
        let rest = text.get(at..)?;
        let spaces = rest
            .iter()
            .take_while(|byte| byte.is_ascii_whitespace())
            .count();
        if spaces > 0 {
            runs.push(at..at + spaces);
            at += spaces;
        } else if rest.starts_with(b"//") {
            let line = rest.iter().position(|byte| *byte == b'\n')? + 1;
            runs.push(at..at + line);
            at += line;
        } else if rest.starts_with(b"/*") {
            at += rest.windows(2).position(|pair| pair == b"*/")? + 2;
        } else {
            return Some((runs, at));
        }
    }
}

/// Whether `text` opens with words and `constructor` before a `(`: the modifiers of a primary constructor.
fn opens_constructor(text: &[u8]) -> bool {
    let words = text
        .iter()
        .position(|byte| !(byte.is_ascii_alphabetic() || byte.is_ascii_whitespace()))
        .unwrap_or(text.len());
    text.get(words) == Some(&b'(')
        && text
            .get(..words)
            .unwrap_or_default()
            .split(u8::is_ascii_whitespace)
            .rfind(|word| !word.is_empty())
            == Some(b"constructor".as_slice())
}

/// The `$` of each interpolation in a string `literal` opened by more `$` than the interpolation's own run of them,
/// which Kotlin reads as text.
fn unread_interpolations(literal: Node<'_>, text: &[u8]) -> Vec<Gap> {
    let prefix = dollars_before(text, literal.start_byte());
    if prefix < 2 {
        return Vec::new();
    }
    child_nodes(literal)
        .filter(|child| child.kind() == "interpolation")
        .map(|child| child.start_byte())
        .filter(|&at| dollars_before(text, at) + 1 < prefix)
        .map(|at| Gap {
            class: None,
            ranges: std::iter::once(at..at + 1).collect(),
        })
        .collect()
}

fn dollars_before(text: &[u8], at: usize) -> usize {
    text.get(..at)
        .unwrap_or_default()
        .iter()
        .rev()
        .take_while(|byte| **byte == b'$')
        .count()
}

fn has_primary_constructor(root: Node<'_>, class: usize) -> bool {
    let mut node = root.descendant_for_byte_range(class, class);
    while let Some(at) = node.filter(|node| node.start_byte() == class) {
        if at.kind() == "class_declaration" {
            return child_nodes(at).any(|child| child.kind() == "primary_constructor");
        }
        node = at.parent();
    }
    false
}

fn advance(point: Point, bytes: &[u8]) -> Point {
    bytes.iter().fold(point, |point, byte| {
        if *byte == b'\n' {
            Point::new(point.row + 1, 0)
        } else {
            Point::new(point.row, point.column + 1)
        }
    })
}
