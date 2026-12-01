//! The tokens of a `.proto` file, read as protoc's tokenizer reads them (`io/tokenizer.cc`): identifiers, numbers,
//! string literals and single symbols, with `//` and `/* */` comments and whitespace between them.

/// One token: what it is, the bytes it spans and the one-based line it starts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) kind: Kind,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A letter or `_`, then letters, digits and `_`.
    Ident,
    /// A literal in `"` or `'`, its quotes included; one left open ends with its line.
    Str,
    /// A literal that starts with a digit, read up to the next byte no number holds.
    Number,
    /// Any other byte.
    Symbol(u8),
}

/// The tokens of `source`, in order.
pub(crate) fn tokens(source: &[u8]) -> Vec<Token> {
    let mut lexer = Lexer {
        source,
        at: 0,
        line: 1,
    };
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_token() {
        tokens.push(token);
    }
    tokens
}

struct Lexer<'s> {
    source: &'s [u8],
    at: usize,
    line: u32,
}

impl Lexer<'_> {
    fn next_token(&mut self) -> Option<Token> {
        self.skip_blanks();
        let start = self.at;
        let line = self.line;
        let byte = *self.source.get(start)?;
        let kind = if byte.is_ascii_alphabetic() || byte == b'_' {
            self.take_while(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            Kind::Ident
        } else if byte.is_ascii_digit() {
            self.number();
            Kind::Number
        } else if byte == b'"' || byte == b'\'' {
            self.string(byte);
            Kind::Str
        } else {
            self.at += 1;
            Kind::Symbol(byte)
        };
        Some(Token {
            kind,
            start,
            end: self.at,
            line,
        })
    }

    fn skip_blanks(&mut self) {
        loop {
            match self.source.get(self.at..) {
                Some([b'\n', ..]) => {
                    self.line += 1;
                    self.at += 1;
                }
                Some([byte, ..]) if byte.is_ascii_whitespace() => self.at += 1,
                Some([b'/', b'/', ..]) => self.take_while(|byte| byte != b'\n'),
                Some([b'/', b'*', ..]) => self.block_comment(),
                _ => return,
            }
        }
    }

    fn block_comment(&mut self) {
        self.at += 2;
        while self.at < self.source.len() {
            if self.source[self.at..].starts_with(b"*/") {
                self.at += 2;
                return;
            }
            if self.source[self.at] == b'\n' {
                self.line += 1;
            }
            self.at += 1;
        }
    }

    // constraint: a decimal float's exponent carries a sign, `1e-5` (`textformat-spec.md`, float literals), and in a
    // hex literal `e` is a digit
    fn number(&mut self) {
        let hex = matches!(self.source.get(self.at..), Some([b'0', b'x' | b'X', ..]));
        while let Some(&byte) = self.source.get(self.at) {
            let signed_exponent = !hex
                && matches!(byte, b'+' | b'-')
                && matches!(self.source.get(self.at - 1), Some(b'e' | b'E'));
            if !(byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.' || signed_exponent) {
                return;
            }
            self.at += 1;
        }
    }

    fn string(&mut self, quote: u8) {
        self.at += 1;
        while let Some(&byte) = self.source.get(self.at) {
            match byte {
                b'\\' => self.at += 2,
                b'\n' => return,
                _ if byte == quote => {
                    self.at += 1;
                    return;
                }
                _ => self.at += 1,
            }
        }
        self.at = self.at.min(self.source.len());
    }

    fn take_while(&mut self, keep: impl Fn(u8) -> bool) {
        while self.source.get(self.at).is_some_and(|&byte| keep(byte)) {
            self.at += 1;
        }
    }
}
