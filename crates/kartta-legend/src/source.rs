use std::borrow::Cow;
use std::iter;
use std::ops::Range;

use kartta::DocComments;
use kartta_graph::words;

use crate::terms::term;

/// How many words of a text are kept: what a text documents, its first sentences say.
const WORDS: usize = 30;

const DECLARATIONS: [&[u8]; 3] = [b"def ", b"async def ", b"class "];
const QUOTES: [&[u8]; 4] = [b"\"\"\"", b"'''", b"\"", b"'"];

/// What a license or another notice says, and a description seldom does. A paragraph that holds one in whole words
/// describes nothing, and a line that starts with one starts a paragraph.
const NOTICES: [&str; 24] = [
    "copyright",
    "(c)",
    "©",
    "all rights reserved",
    "author:",
    "authors:",
    "author(s)",
    "contributors:",
    "contact information",
    "file is part of",
    "this is part of",
    "license",
    "spdx-",
    "gpl",
    "general public",
    "permission is",
    "redistribution",
    "redistributions",
    "this software",
    "use of this source code",
    "warranty",
    "no longer accurately reflects",
    "$id",
    "-*-",
];

/// A file's text, and where in it the documentation stands, each text as a range of lines counted from zero.
pub(crate) struct Source<'s> {
    file_name: String,
    lines: Vec<&'s [u8]>,
    comments: DocComments,
}

impl<'s> Source<'s> {
    pub(crate) fn new(path: &str, bytes: &'s [u8], comments: DocComments) -> Self {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let mut lines = Vec::new();
        let mut start = 0;
        for end in memchr::memchr_iter(b'\n', bytes) {
            lines.push(&bytes[start..end]);
            start = end + 1;
        }
        lines.push(&bytes[start..]);
        Self {
            file_name: path.rsplit('/').next().unwrap_or(path).to_lowercase(),
            lines,
            comments,
        }
    }

    pub(crate) const fn whole(&self) -> Range<usize> {
        0..self.lines.len()
    }

    /// What documents the definition that starts on the one-based `line`: its docstring, or the comment above it.
    pub(crate) fn documentation(&self, line: u32) -> Option<Range<usize>> {
        self.docstring(zero_based(line))
            .or_else(|| self.comment_of(line))
    }

    /// The comment above the definition on the one-based `line`, without the lines that document what holds both, and
    /// only its description where the file opens with it.
    fn comment_of(&self, line: u32) -> Option<Range<usize>> {
        let above = self.comment_above(line)?;
        let inner = |&at: &usize| self.comments.is_inner(self.lines[at]);
        let start = above.clone().rfind(inner).map_or(above.start, |at| at + 1);
        let opens_file = self.lines[..above.start]
            .iter()
            .all(|line| is_preamble(line));
        let comment = start..above.end;
        if opens_file {
            self.description(comment)
        } else {
            (!comment.is_empty()).then_some(comment)
        }
    }

    /// What documents the package the file declares.
    pub(crate) fn package(&self) -> Option<Range<usize>> {
        let clause = (self.lines.iter()).position(|line| line.starts_with(b"package "))?;
        self.description(self.comment_above(one_based(clause))?)
    }

    /// What the file says of itself: the first paragraph that describes something in the docstring or in the comments
    /// it opens with, above its first definition, which starts on the one-based `definition`.
    pub(crate) fn opening(&self, definition: Option<u32>) -> Option<Range<usize>> {
        let docstring = self.module_docstring();
        if let Some(described) = docstring.and_then(|text| self.first_paragraph(text)) {
            return Some(described);
        }
        let mut line = definition.map_or_else(
            || one_based(self.lines.len()),
            |line| {
                let comment = self.comment_of(line);
                comment.map_or(line, |comment| one_based(comment.start))
            },
        );
        let mut comments = Vec::new();
        while line > 1 {
            let comment = self.comment_above(line);
            line = (comment.as_ref()).map_or(line - 1, |comment| one_based(comment.start));
            match comment {
                Some(comment) => comments.push(comment),
                None if is_preamble(self.lines[zero_based(line)]) => {}
                None => comments.clear(),
            }
        }
        (comments.into_iter().rev()).find_map(|comment| self.first_paragraph(comment))
    }

    /// The terms of the first [`WORDS`] words of `text`.
    pub(crate) fn terms(&self, text: Range<usize>) -> Vec<u32> {
        let mut terms = Vec::new();
        let mut word = String::new();
        for (_, line) in self.documenting(text) {
            words(&line, &mut word, &mut |word| terms.push(term(word)));
            if terms.len() >= WORDS {
                break;
            }
        }
        terms.truncate(WORDS);
        terms
    }

    /// The first line of `text` that says something, without what marks it as documentation.
    pub(crate) fn first_sentence(&self, text: Range<usize>) -> Option<String> {
        self.documenting(text)
            .find_map(|(_, line)| sentence(&line).map(str::to_owned))
    }

    fn comment_above(&self, line: u32) -> Option<Range<usize>> {
        let first = self.comments.first_line(&self.lines, line);
        (first < line).then(|| zero_based(first)..zero_based(line))
    }

    fn module_docstring(&self) -> Option<Range<usize>> {
        if !self.comments.docstrings() {
            return None;
        }
        let first = self.lines.iter().position(|line| is_python(line))?;
        Some(first..self.string_end(first)?)
    }

    /// The docstring of the declaration at `start`, below its decorators where it has some.
    fn docstring(&self, start: usize) -> Option<Range<usize>> {
        if !self.comments.docstrings() {
            return None;
        }
        let is_declaration = |line: &&[u8]| {
            let line = line.trim_ascii_start();
            DECLARATIONS.iter().any(|opener| line.starts_with(opener))
        };
        let below = self.lines.get(start..)?;
        let is_decorated = below.first()?.trim_ascii_start().starts_with(b"@");
        let declared = if is_decorated {
            start + below.iter().position(is_declaration)?
        } else {
            below.first().filter(|line| is_declaration(line))?;
            start
        };
        let body = self.body(declared)?;
        Some(body..self.string_end(body)?)
    }

    /// The first line of the body of the declaration that starts at `declared`.
    fn body(&self, declared: usize) -> Option<usize> {
        let mut depth = 0_i32;
        for (at, line) in self.lines.iter().enumerate().skip(declared) {
            let (code, opened) = python_code(line);
            depth += opened;
            if depth <= 0 {
                code.trim_ascii_end().ends_with(b":").then_some(())?;
                let below = self.lines.get(at + 1..)?;
                let first = below.iter().position(|line| is_python(line))?;
                return Some(at + 1 + first);
            }
        }
        None
    }

    /// The line past the string that starts at `start`.
    fn string_end(&self, start: usize) -> Option<usize> {
        let (quotes, rest) = string_opening(self.lines.get(start)?)?;
        if memchr::memmem::find(rest, quotes).is_some() {
            return Some(start + 1);
        }
        if quotes.len() == 1 {
            return None;
        }
        let below = self.lines.get(start + 1..)?;
        let last = below
            .iter()
            .position(|line| memchr::memmem::find(line, quotes).is_some())?;
        Some(start + 1 + last + 1)
    }

    /// The first paragraph of `text` that describes something.
    fn first_paragraph(&self, text: Range<usize>) -> Option<Range<usize>> {
        let mut paragraphs = self.paragraphs(text);
        let first = paragraphs.find(|paragraph| self.describes(paragraph))?;
        Some(first.lines)
    }

    /// The first paragraphs of `text` that describe something, up to one that does not.
    fn description(&self, text: Range<usize>) -> Option<Range<usize>> {
        let mut paragraphs = self.paragraphs(text);
        let first = paragraphs.find(|paragraph| self.describes(paragraph))?;
        let last = paragraphs
            .take_while(|paragraph| self.describes(paragraph))
            .last();
        Some(first.lines.start..last.unwrap_or(first).lines.end)
    }

    fn paragraphs(&self, text: Range<usize>) -> impl Iterator<Item = Paragraph> {
        let said = |(at, line): (usize, Cow<'_, str>)| Some((at, sentence(&line)?.to_lowercase()));
        let mut lines = self.documenting(text).filter_map(said).peekable();
        iter::from_fn(move || {
            let (first, said) = lines.next()?;
            let mut paragraph = Paragraph {
                lines: first..first + 1,
                said,
            };
            while let Some((_, line)) = lines.next_if(|(at, line)| {
                *at == paragraph.lines.end
                    && !opens_notice(line)
                    && !self.starts_anew(*at, &paragraph)
            }) {
                paragraph.lines.end += 1;
                paragraph.said.push(' ');
                paragraph.said.push_str(&line);
            }
            Some(paragraph)
        })
    }

    /// Whether the line at `at`, directly below a notice, starts a text of its own.
    fn starts_anew(&self, at: usize, notice: &Paragraph) -> bool {
        const OPENERS: [&[u8]; 3] = [b"/*", b"///", b"//!"];
        let line = self.lines[at].trim_ascii_start();
        notice.said.starts_with("spdx-")
            || notice.said.starts_with("copyright")
                && OPENERS.iter().any(|opener| line.starts_with(opener))
    }

    /// Whether `paragraph` is more than a notice, the name of the file or that of the project.
    fn describes(&self, paragraph: &Paragraph) -> bool {
        let said = &paragraph.said;
        let names_file = said.trim_end_matches(['.', ':']).ends_with(&self.file_name)
            && said.split_whitespace().count() <= 4;
        !names_file && !is_notice(said) && !self.names_project(paragraph)
    }

    /// Whether `paragraph` is a title alone on the first line of the file, directly above a copyright, which names the
    /// project far more often than the file.
    fn names_project(&self, paragraph: &Paragraph) -> bool {
        let Range { start, end } = paragraph.lines;
        let is_title = end - start == 1
            && !paragraph.said.ends_with('.')
            && !paragraph.said.contains(&self.file_name);
        let below = end..self.lines.len().min(end + 1);
        is_title
            && self.paragraphs(0..start).next().is_none()
            && (self.paragraphs(below).next()).is_some_and(|below| below.said.contains("copyright"))
    }

    /// The lines of `text` that document something, unlike an attribute or an order to a tool: of a docstring, what is
    /// between its quotes.
    fn documenting(&self, text: Range<usize>) -> impl Iterator<Item = (usize, Cow<'s, str>)> {
        const DIRECTIVES: [&[u8]; 4] = [b"//go:", b"// +build", b"//nolint", b"#!"];
        let start = text.start;
        let string = (self.lines.get(start))
            .filter(|_| self.comments.docstrings())
            .and_then(|line| string_opening(line));
        text.filter_map(move |at| {
            let line = string.filter(|_| at == start);
            let line = line.map_or(self.lines[at], |(_, opening)| opening);
            let closing = string.and_then(|(quotes, _)| memchr::memmem::rfind(line, quotes));
            let line = line[..closing.unwrap_or(line.len())].trim_ascii();
            let documents = !self.comments.is_carried(line)
                && !DIRECTIVES.iter().any(|prefix| line.starts_with(prefix));
            documents.then(|| (at, String::from_utf8_lossy(line)))
        })
    }
}

/// A run of lines that say something, and what they say, in lower case on one line.
struct Paragraph {
    lines: Range<usize>,
    said: String,
}

fn opens_notice(line: &str) -> bool {
    let is_first = |mark: &&str| line.starts_with(mark) && is_whole(line, 0, mark);
    NOTICES.iter().any(is_first) || holds_address(line)
}

fn is_notice(said: &str) -> bool {
    let is_held = |mark: &&str| {
        let mut found = said.match_indices(mark);
        found.any(|(at, _)| is_whole(said, at, mark))
    };
    NOTICES.iter().any(is_held) || holds_address(said)
}

/// Whether the `mark` that stands at `at` in `said` is no part of a longer word.
fn is_whole(said: &str, at: usize, mark: &str) -> bool {
    let is_word = |next: char| next.is_alphanumeric() || next == '_';
    let after = &said[at + mark.len()..];
    !(said[..at].ends_with(is_word) || mark.ends_with(is_word) && after.starts_with(is_word))
}

/// Whether `said` holds an e-mail address.
fn holds_address(said: &str) -> bool {
    said.split_whitespace().any(|word| {
        word.split_once('@').is_some_and(|(name, host)| {
            !name.is_empty() && !name.contains('/') && host.contains('.')
        })
    })
}

/// The quotes that open the Python string `line` starts with, and the rest of the line.
fn string_opening(line: &[u8]) -> Option<(&'static [u8], &[u8])> {
    let line = line.trim_ascii_start();
    let line = match line {
        [b'r' | b'R' | b'u' | b'U', string @ ..] => string,
        _ => line,
    };
    QUOTES
        .iter()
        .find_map(|quotes| Some((*quotes, line.strip_prefix(*quotes)?)))
}

/// The Python code of `line`, without its comment, and how many more brackets it opens than it closes, those in its
/// strings aside.
fn python_code(line: &[u8]) -> (&[u8], i32) {
    let mut opened = 0;
    let mut quote = None;
    let mut bytes = line.iter().enumerate();
    while let Some((at, byte)) = bytes.next() {
        match byte {
            b'\\' => drop(bytes.next()),
            b'"' | b'\'' if quote.is_none() => quote = Some(byte),
            _ if quote == Some(byte) => quote = None,
            _ if quote.is_some() => {}
            b'#' => return (&line[..at], opened),
            b'(' | b'[' | b'{' => opened += 1,
            b')' | b']' | b'}' => opened -= 1,
            _ => {}
        }
    }
    (line, opened)
}

/// Whether `line` holds Python code, and not a comment alone.
fn is_python(line: &[u8]) -> bool {
    let line = line.trim_ascii_start();
    !line.is_empty() && !line.starts_with(b"#")
}

/// Whether `line` may stand above the comment a file opens with.
fn is_preamble(line: &[u8]) -> bool {
    const STARTS: [&[u8]; 7] = [
        b"#!",
        b"<?php",
        b"#pragma once",
        b"#ifndef",
        b"#define",
        b"'use strict'",
        b"\"use strict\"",
    ];
    let line = line.trim_ascii();
    line.is_empty() || STARTS.iter().any(|start| line.starts_with(start))
}

/// What a line of documentation says, without what marks it as a comment and the tags around it; `None` for a line
/// that says nothing.
fn sentence(line: &str) -> Option<&str> {
    let mut text = line.trim_start_matches(|mark: char| "/*!#-; \t".contains(mark));
    while let Some(tag) = text.strip_prefix('<') {
        text = tag.split_once('>')?.1.trim_start();
    }
    let text = text
        .trim_end_matches("*/")
        .trim_end_matches("</summary>")
        .trim_end();
    text.contains(char::is_alphanumeric).then_some(text)
}

fn one_based(at: usize) -> u32 {
    u32::try_from(at + 1).unwrap_or(u32::MAX)
}

fn zero_based(line: u32) -> usize {
    usize::try_from(line).map_or(usize::MAX, |line| line.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PYTHON: DocComments = DocComments::lines(&["#"]).with_docstrings();

    fn documentation(text: &str, comments: DocComments, line: u32) -> Option<String> {
        let source = Source::new("pan.py", text.as_bytes(), comments);
        let lines: Vec<&str> = text.lines().collect();
        Some(lines[source.documentation(line)?].join("\n"))
    }

    #[test]
    fn a_comment_documents_the_definition_below_it() {
        let text =
            "package a\n\n/* Parse reads.\n * It copies. */\nfunc Parse() {}\n\nfunc Print() {}\n";
        assert_eq!(
            documentation(text, DocComments::C_LIKE, 5).as_deref(),
            Some("/* Parse reads.\n * It copies. */")
        );
        assert_eq!(documentation(text, DocComments::C_LIKE, 7), None);
    }

    #[test]
    fn a_docstring_documents_the_declaration_it_opens() {
        let text = "\"\"\"Tools.\"\"\"\n\nclass Pan:\n    r'''Holds oil.\n\n    Or not.'''\n";
        assert_eq!(
            documentation(text, PYTHON, 3).as_deref(),
            Some("    r'''Holds oil.\n\n    Or not.'''")
        );
    }

    #[test]
    fn a_decorated_declaration_is_documented_at_its_first_decorator() {
        let text = "x = 1\n\n@cached\n@named(\n    'fry',\n)\nasync def fry(\n    oil: dict = {},  # hot\n) \
                    -> int:\n\n    \"\"\"Fries.\"\"\"\n";
        assert_eq!(
            documentation(text, PYTHON, 3).as_deref(),
            Some("    \"\"\"Fries.\"\"\"")
        );
    }

    #[test]
    fn what_a_string_in_a_header_holds_opens_and_closes_nothing() {
        for value in [r#""(""#, r#"'"', b=")""#, r#""\"(""#, r#"" # (""#] {
            let text = format!("def parse(a={value}):  # it's (\n    \"\"\"Parses.\"\"\"\n");
            assert_eq!(
                documentation(&text, PYTHON, 1).as_deref(),
                Some("    \"\"\"Parses.\"\"\""),
                "{value}"
            );
        }
    }

    #[test]
    fn a_body_without_a_docstring_documents_nothing() {
        let text = "def one(): return 1\ndef two():\n    return \"\"\"text\"\"\"\ndef open():\n    \"\"\"never \
                    closed\n";
        for line in [1, 2, 4] {
            assert_eq!(documentation(text, PYTHON, line), None, "{line}");
        }
    }
}
