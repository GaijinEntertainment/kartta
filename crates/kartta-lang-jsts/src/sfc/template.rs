use std::collections::HashSet;
use std::ops::Range;

use kartta_lang::{CallRef, FILE_SCOPE, RawExtraction, Receiver, UseRef};

use super::{ends_tag_name, find, open_tag};

/// Records, at file scope, each name of `names` that the template written in `template` spells in an expression, as a
/// call where a `(` follows it and as a use otherwise, and each component tag that names one as a call of it.
///
/// An expression is the text of a `{{ }}` interpolation and the value of a directive, `v-`, `:` or `@`; a slot's value,
/// `v-slot` or `#`, and the aliases before a `v-for`'s `in` or `of` declare names rather than use them. A name
/// written after a `.` is a member, a key of an object literal names a property, and one inside a string is text. A
/// `v-for` alias or a slot's parameter that shadows one of the names counts as that name.
pub(super) fn record(
    raw: &mut RawExtraction,
    source: &[u8],
    template: Range<usize>,
    names: &HashSet<&[u8]>,
) {
    let mut spelled = Spelled {
        source,
        names,
        lines: Lines { at: 0, line: 1 },
        called: HashSet::new(),
        used: HashSet::new(),
        raw,
    };
    let end = template.end;
    let mut at = template.start;
    while let Some(open) = (source[at..end].iter())
        .position(|&byte| byte == b'<' || byte == b'{')
        .map(|offset| at + offset)
    {
        let rest = &source[open + 1..end];
        at = if source[open] == b'{' && rest.first() == Some(&b'{') {
            let close = find(source, open + 2, b"}}").map_or(end, |close| close.min(end));
            spelled.expression(open + 2..close);
            close + 2
        } else if source[open] == b'<' && rest.starts_with(b"!--") {
            find(source, open + 4, b"-->").map_or(end, |close| close + 3)
        } else if source[open] == b'<' && rest.first().is_some_and(u8::is_ascii_alphabetic) {
            spelled.element(open + 1)
        } else {
            open + 1
        }
        .min(end);
    }
}

struct Spelled<'s, 'r> {
    source: &'s [u8],
    names: &'r HashSet<&'s [u8]>,
    lines: Lines,
    called: HashSet<&'s [u8]>,
    used: HashSet<&'s [u8]>,
    raw: &'r mut RawExtraction,
}

impl<'s> Spelled<'s, '_> {
    /// Reads the open tag whose name starts at `name_start`, and answers where it ends.
    fn element(&mut self, name_start: usize) -> usize {
        let rest = &self.source[name_start..];
        let name_end = name_start
            + rest
                .iter()
                .position(|&byte| ends_tag_name(byte))
                .unwrap_or(rest.len());
        self.component(name_start..name_end);
        let source = self.source;
        let tag = open_tag(source, name_end, &mut |name, value| {
            if let Some(value) = value {
                self.directive(name, value);
            }
        });
        tag.end
    }

    // constraint: Vue reads a directive's value as an expression, a `v-for`'s after the first `in` or `of` that
    // whitespace surrounds (`compiler-core/src/utils.ts:605`), and a slot's as the parameters of a function
    // (`parser.ts:362-363`)
    fn directive(&mut self, name: &[u8], value: Range<usize>) {
        if name.starts_with(b"v-for") {
            let text = &self.source[value.clone()];
            let iterated = (1..text.len().saturating_sub(3)).find(|&at| {
                text[at - 1].is_ascii_whitespace()
                    && matches!(&text[at..at + 2], b"in" | b"of")
                    && text[at + 2].is_ascii_whitespace()
            });
            if let Some(at) = iterated {
                self.expression(value.start + at + 2..value.end);
            }
        } else if !name.starts_with(b"v-slot")
            && (name.starts_with(b"v-") || name.starts_with(b":") || name.starts_with(b"@"))
        {
            self.expression(value);
        }
    }

    // constraint: Vue resolves a tag against the script's bindings as written, camelized and capitalized
    // (`compiler-core/src/transforms/transformElement.ts:332-339`), and a lowercase tag with no `-` is an HTML element
    fn component(&mut self, tag: Range<usize>) {
        let written = &self.source[tag.clone()];
        let name = if written.first().is_some_and(u8::is_ascii_uppercase) {
            self.names.get(written).copied()
        } else if written.contains(&b'-') {
            let mut camel = camelized(written);
            self.names.get(camel.as_slice()).copied().or_else(|| {
                camel.first_mut().map(u8::make_ascii_uppercase);
                self.names.get(camel.as_slice()).copied()
            })
        } else {
            None
        };
        if let Some(name) = name {
            self.record(tag.start, name, true);
        }
    }

    fn expression(&mut self, range: Range<usize>) {
        let source = self.source;
        let mut braces = Braces::default();
        let mut literal = false;
        let mut at = range.start;
        while at < range.end {
            if literal {
                let (next, substitution) = literal_end(source, at, range.end);
                braces.open_substitution(substitution);
                (at, literal) = (next, false);
                continue;
            }
            at = match source[at] {
                quote @ (b'\'' | b'"') => string_end(source, at, range.end, quote),
                b'`' => {
                    literal = true;
                    at + 1
                }
                b'{' => {
                    braces.depth += 1;
                    at + 1
                }
                b'}' => {
                    literal = braces.close();
                    at + 1
                }
                byte if starts_identifier(byte) => self.identifier(range.start, at, range.end),
                byte if byte.is_ascii_digit() => word_end(source, at, range.end),
                _ => at + 1,
            };
        }
    }

    /// Records the identifier at `at` of an expression from `start` to `end` when it is one of the names and no member,
    /// and answers where it ends.
    fn identifier(&mut self, start: usize, at: usize, end: usize) -> usize {
        let source = self.source;
        let after = word_end(source, at, end);
        let name = &source[at..after];
        let before = source[start..at].trim_ascii_end();
        let next = source[after..end].trim_ascii_start();
        let member = before.ends_with(b".") && !before.ends_with(b"...");
        let key = matches!(before.last(), Some(b'{' | b',')) && next.first() == Some(&b':');
        if self.names.contains(name) && !member && !key {
            self.record(at, name, next.first() == Some(&b'('));
        }
        after
    }

    fn record(&mut self, at: usize, name: &'s [u8], called: bool) {
        let first = if called {
            self.called.insert(name)
        } else {
            self.used.insert(name)
        };
        if !first {
            return;
        }
        let line = self.lines.of(self.source, at);
        let name = String::from_utf8_lossy(name).into_owned();
        if called {
            self.raw
                .calls
                .push(CallRef::new(FILE_SCOPE, name, None, line));
        } else {
            self.raw
                .uses
                .push(UseRef::new(FILE_SCOPE, name, Receiver::Bare, line));
        }
    }
}

/// The braces open in an expression, and the depth of each template literal's substitution it is inside.
#[derive(Default)]
struct Braces {
    depth: usize,
    outer: Vec<usize>,
}

impl Braces {
    fn open_substitution(&mut self, opened: bool) {
        if opened {
            self.outer.push(self.depth);
            self.depth = 0;
        }
    }

    /// Closes a brace, and answers whether it closes a substitution, so the template literal around it goes on.
    fn close(&mut self) -> bool {
        if self.depth > 0 {
            self.depth -= 1;
            return false;
        }
        self.outer.pop().is_some_and(|depth| {
            self.depth = depth;
            true
        })
    }
}

/// The one-based line of an offset, counted on from the last offset asked: the template's walk only moves forward.
struct Lines {
    at: usize,
    line: u32,
}

impl Lines {
    fn of(&mut self, source: &[u8], offset: usize) -> u32 {
        let newlines = source[self.at..offset]
            .iter()
            .filter(|&&byte| byte == b'\n');
        self.line = (self.line).saturating_add(u32::try_from(newlines.count()).unwrap_or(u32::MAX));
        self.at = offset;
        self.line
    }
}

/// `kebab` with each `-` dropped and the byte after it upper-cased, as Vue's `camelize` writes `list-item` as
/// `listItem`.
fn camelized(kebab: &[u8]) -> Vec<u8> {
    let mut upper = false;
    (kebab.iter())
        .filter_map(|&byte| {
            let dash = byte == b'-';
            let kept = (!dash).then(|| {
                if upper {
                    byte.to_ascii_uppercase()
                } else {
                    byte
                }
            });
            upper = dash;
            kept
        })
        .collect()
}

/// Where the text of a template literal that goes on at `at` ends: past its closing backtick, or past a `${` that
/// opens a substitution, which the second value tells.
fn literal_end(source: &[u8], mut at: usize, end: usize) -> (usize, bool) {
    while at < end {
        match source[at] {
            b'\\' => at += 2,
            b'`' => return (at + 1, false),
            b'$' if source.get(at + 1) == Some(&b'{') => return (at + 2, true),
            _ => at += 1,
        }
    }
    (end, false)
}

/// Where the string that opens with `quote` at `at` ends, past its closing quote.
fn string_end(source: &[u8], mut at: usize, end: usize, quote: u8) -> usize {
    at += 1;
    while at < end && source[at] != quote {
        at += if source[at] == b'\\' { 2 } else { 1 };
    }
    (at + 1).min(end)
}

fn word_end(source: &[u8], at: usize, end: usize) -> usize {
    (source[at..end].iter())
        .position(|&byte| !continues_identifier(byte))
        .map_or(end, |length| at + length)
}

const fn starts_identifier(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$' || !byte.is_ascii()
}

const fn continues_identifier(byte: u8) -> bool {
    starts_identifier(byte) || byte.is_ascii_digit()
}
