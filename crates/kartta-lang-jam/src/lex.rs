use std::borrow::Cow;

// constraint: the keyword table of jam_src/jamgramtab.h, which jam_src/scan.c:360 consults only for a word that starts
// with no `$` and holds no `"` or `\`
const KEYWORDS: [&[u8]; 45] = [
    b"!",
    b"!=",
    b"&",
    b"&&",
    b"(",
    b")",
    b"+=",
    b":",
    b";",
    b"<",
    b"<=",
    b"=",
    b">",
    b">=",
    b"?=",
    b"[",
    b"]",
    b"actions",
    b"bind",
    b"break",
    b"case",
    b"continue",
    b"default",
    b"else",
    b"existing",
    b"for",
    b"if",
    b"ignore",
    b"in",
    b"include",
    b"local",
    b"maxline",
    b"on",
    b"piecemeal",
    b"quietly",
    b"return",
    b"rule",
    b"switch",
    b"together",
    b"updated",
    b"while",
    b"{",
    b"|",
    b"||",
    b"}",
];

/// Where a word is read, which decides whether a word spelled as a keyword is one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// At the head of a statement, where every keyword is one.
    Normal,
    /// Inside a list, where an alphabetic keyword is an argument and only punctuation ends the list
    /// (`jam_src/scan.c:360`, `jam_src/jamgram.yy:247`).
    List,
}

/// One whitespace-delimited word of a Jam file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Word {
    /// The offset of the word's first byte.
    pub(crate) start: usize,
    end: usize,
    /// The one-based line the word starts on.
    pub(crate) line: u32,
    plain: bool,
}

impl Word {
    /// The keyword the word is read as in `mode`, if any.
    pub(crate) fn keyword(self, source: &[u8], mode: Mode) -> Option<&[u8]> {
        let bytes = source.get(self.start..self.end)?;
        if !self.plain || (mode == Mode::List && bytes.first().is_some_and(u8::is_ascii_alphabetic))
        {
            return None;
        }
        KEYWORDS.contains(&bytes).then_some(bytes)
    }

    /// Whether the word is read as `keyword` in `mode`.
    pub(crate) fn is(self, source: &[u8], mode: Mode, keyword: &[u8]) -> bool {
        self.keyword(source, mode) == Some(keyword)
    }

    /// The word as Jam reads it: its quotes dropped and each escaped character kept as written
    /// (`jam_src/scan.c:303-332`).
    pub(crate) fn text(self, source: &[u8]) -> Cow<'_, str> {
        let bytes = source.get(self.start..self.end).unwrap_or_default();
        if self.plain {
            return String::from_utf8_lossy(bytes);
        }
        let mut text = Vec::with_capacity(bytes.len());
        let mut escaped = false;
        for &byte in bytes {
            match byte {
                _ if escaped => {
                    text.push(byte);
                    escaped = false;
                }
                b'\\' => escaped = true,
                b'"' => {}
                _ => text.push(byte),
            }
        }
        Cow::Owned(String::from_utf8_lossy(&text).into_owned())
    }
}

/// The words of one Jam file, read as `jam_src/scan.c` reads them.
pub(crate) struct Lexer<'s> {
    source: &'s [u8],
    at: usize,
    line: u32,
    peeked: Option<Word>,
}

impl<'s> Lexer<'s> {
    pub(crate) const fn new(source: &'s [u8]) -> Self {
        Self {
            source,
            at: 0,
            line: 1,
            peeked: None,
        }
    }

    /// The next word, which the following [`Lexer::next`] returns.
    pub(crate) fn peek(&mut self) -> Option<Word> {
        if self.peeked.is_none() {
            self.peeked = self.scan();
        }
        self.peeked
    }

    /// The next word, past the whitespace and the comments before it.
    pub(crate) fn next(&mut self) -> Option<Word> {
        self.peeked.take().or_else(|| self.scan())
    }

    /// The line the lexer stands on.
    pub(crate) const fn line(&self) -> u32 {
        self.line
    }

    // constraint: an action's body is the raw text up to the `}` that balances the `{` before it, which stays for the
    // next word to read (jam_src/scan.c:221-264); it starts right past that `{`, which the caller read with no word
    // peeked past it
    pub(crate) fn action_body(&mut self) -> (&'s [u8], u32) {
        let (start, line) = (self.at, self.line);
        let mut depth = 1_usize;
        while let Some(&byte) = self.source.get(self.at) {
            match byte {
                b'{' => depth += 1,
                b'}' if depth == 1 => break,
                b'}' => depth -= 1,
                b'\n' => self.line += 1,
                _ => {}
            }
            self.at += 1;
        }
        (self.source.get(start..self.at).unwrap_or_default(), line)
    }

    fn scan(&mut self) -> Option<Word> {
        self.skip_blank();
        let start = self.at;
        let line = self.line;
        let first = *self.source.get(start)?;
        let mut plain = first != b'$';
        let mut quoted = false;
        while let Some(&byte) = self.source.get(self.at) {
            if !quoted && byte.is_ascii_whitespace() {
                break;
            }
            match byte {
                b'"' => {
                    quoted = !quoted;
                    plain = false;
                }
                b'\\' => {
                    plain = false;
                    self.at += 1;
                    self.count_line();
                }
                _ => self.count_line(),
            }
            self.at += 1;
        }
        let end = self.at.min(self.source.len());
        Some(Word {
            start,
            end,
            line,
            plain,
        })
    }

    fn count_line(&mut self) {
        if self.source.get(self.at) == Some(&b'\n') {
            self.line += 1;
        }
    }

    // constraint: a `#` starts a comment only where a word would start (jam_src/scan.c:274-287)
    fn skip_blank(&mut self) {
        while let Some(&byte) = self.source.get(self.at) {
            if byte == b'#' {
                let rest = self.source.get(self.at..).unwrap_or_default();
                self.at += rest
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .unwrap_or(rest.len());
            } else if byte.is_ascii_whitespace() {
                self.count_line();
                self.at += 1;
            } else {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Lexer, Mode};

    fn words(source: &str) -> Vec<String> {
        let mut lexer = Lexer::new(source.as_bytes());
        std::iter::from_fn(|| lexer.next())
            .map(|word| word.text(source.as_bytes()).into_owned())
            .collect()
    }

    #[test]
    fn words_split_at_whitespace_and_a_comment_starts_only_where_a_word_would() {
        assert_eq!(
            words("a#b c # d e\nf \"g h\" i\\ j"),
            ["a#b", "c", "f", "g h", "i j"]
        );
    }

    #[test]
    fn an_alphabetic_keyword_is_an_argument_inside_a_list_and_a_quoted_one_is_never_a_keyword() {
        let source = b"rule \"rule\" ;";
        let mut lexer = Lexer::new(source);
        let rule = lexer.next().unwrap();
        let quoted = lexer.next().unwrap();
        let semicolon = lexer.next().unwrap();

        assert!(rule.is(source, Mode::Normal, b"rule"));
        assert!(!rule.is(source, Mode::List, b"rule"));
        assert!(quoted.keyword(source, Mode::Normal).is_none());
        assert!(semicolon.is(source, Mode::List, b";"));
    }

    #[test]
    fn an_action_body_ends_at_its_balancing_brace_and_counts_its_lines() {
        let source = b"{\n  echo { $(<) }\n}\nnext";
        let mut lexer = Lexer::new(source);
        lexer.next();
        let (body, line) = lexer.action_body();
        let close = lexer.next().unwrap();
        let next = lexer.next().unwrap();

        assert_eq!((body, line), (&b"\n  echo { $(<) }\n"[..], 1));
        assert!(close.is(source, Mode::Normal, b"}"));
        assert_eq!((close.line, next.line), (3, 4));
    }
}
