use std::ops::Range;

/// The modifiers the grammar reads as no name, where Kotlin reads each as one.
const MODIFIERS_ALONE: [&[u8]; 17] = [
    b"abstract",
    b"crossinline",
    b"external",
    b"final",
    b"infix",
    b"inline",
    b"internal",
    b"lateinit",
    b"noinline",
    b"open",
    b"override",
    b"private",
    b"protected",
    b"public",
    b"suspend",
    b"tailrec",
    b"vararg",
];

/// The modifiers the grammar reads as names too.
const NAMED_MODIFIERS: [&[u8]; 9] = [
    b"actual",
    b"annotation",
    b"const",
    b"data",
    b"enum",
    b"expect",
    b"inner",
    b"operator",
    b"value",
];

/// The other words the grammar's scanner takes for a keyword at the start of a line, with a digit or a `_` after them
/// too, where the compiler reads one identifier (compiler Kotlin.flex:96-98).
const LINE_KEYWORDS: [&[u8]; 9] = [
    b"as",
    b"by",
    b"constructor",
    b"else",
    b"get",
    b"in",
    b"instanceof",
    b"set",
    b"where",
];

const DECLARATIONS: [&[u8]; 7] = [
    b"class",
    b"fun",
    b"interface",
    b"object",
    b"typealias",
    b"val",
    b"var",
];

/// A source with each shape the grammar misreads written as one it reads, every other byte, every line break and so
/// every position the source's.
pub(super) struct Repaired {
    pub(super) text: Vec<u8>,
    /// Where the source names a type in a shape the text leaves out, in source order.
    pub(super) types: Vec<Range<usize>>,
}

/// The copy of `source` to parse; `None` where it holds no shape the grammar misreads.
pub(super) fn for_parse(source: &[u8]) -> Option<Repaired> {
    let scan = Scan::of(source);
    let mut repair = Repair {
        source,
        tokens: scan.tokens,
        copy: None,
        types: Vec::new(),
        prefix: 0..0,
    };
    for range in scan.unread {
        repair.spaces(range);
    }
    for at in 0..repair.tokens.len() {
        if repair.is_blank(at) {
            continue;
        }
        match repair.text(at) {
            b"[" | b"(" => repair.destructuring(at),
            b"{" => repair.lambda_parameters(at),
            b"@" => repair.annotation(at),
            // constraint: a list of type parameters or of type arguments may end in a comma (compiler
            // KotlinParsing.java:2095-2100 and :2505-2510)
            b"," if repair.text(at + 1) == b">" => repair.blank(at, at),
            b"is" => repair.guard(at),
            b"context" => repair.context_parameters(at),
            // constraint: a constructor takes any modifier, `actual` among them (compiler KotlinParsing.java:1060-1077)
            b"actual" if repair.text(at + 1) == b"constructor" => {
                repair.write(at, b"public");
            }
            _ if repair.is_misread_name(at) => repair.write(at, b"_"),
            _ => {}
        }
    }
    let types = repair.types;
    repair.copy.map(|text| Repaired { text, types })
}

struct Token {
    range: Range<usize>,
    // constraint: a line break inside a comment ends no line for the parser (compiler
    // SemanticWhitespaceAwarePsiBuilderImpl.java:72-104)
    /// Whether a line break stands between it and the token before it.
    first: bool,
    /// For an opening bracket, the token that closes it.
    close: Option<usize>,
}

struct Repair<'s> {
    source: &'s [u8],
    tokens: Vec<Token>,
    copy: Option<Vec<u8>>,
    types: Vec<Range<usize>>,
    /// The tokens that [`Self::past_prefix`] last read, so that a chain of them is read once.
    prefix: Range<usize>,
}

impl Repair<'_> {
    /// The text of the token `at`, empty past the last one.
    fn text(&self, at: usize) -> &[u8] {
        self.tokens
            .get(at)
            .and_then(|token| self.source.get(token.range.clone()))
            .unwrap_or_default()
    }

    fn before(&self, at: usize) -> &[u8] {
        at.checked_sub(1).map_or(&[], |before| self.text(before))
    }

    fn is_first(&self, at: usize) -> bool {
        self.tokens.get(at).is_none_or(|token| token.first)
    }

    fn is_word(&self, at: usize) -> bool {
        (self.text(at).first()).is_some_and(|byte| is_word_byte(*byte) || *byte == b'`')
    }

    /// The token that closes the bracket `at`.
    fn close(&self, at: usize) -> Option<usize> {
        self.tokens.get(at)?.close
    }

    /// Whether a rule blanked the token `at`.
    fn is_blank(&self, at: usize) -> bool {
        let copy = self.copy.as_deref().unwrap_or(self.source);
        self.tokens
            .get(at)
            .is_some_and(|token| copy.get(token.range.start) == Some(&b' '))
    }

    /// Whether a space or a tab follows the token `at`.
    fn is_spaced(&self, at: usize) -> bool {
        self.tokens
            .get(at)
            .and_then(|token| self.source.get(token.range.end))
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    }

    /// Writes `text` over the bytes from the start of the token `at`.
    fn write(&mut self, at: usize, text: &[u8]) {
        if let Some(start) = self.tokens.get(at).map(|token| token.range.start) {
            self.write_at(start, text);
        }
    }

    fn write_at(&mut self, start: usize, text: &[u8]) {
        let copy = self.copy.get_or_insert_with(|| self.source.to_vec());
        if let Some(over) = copy.get_mut(start..start + text.len()) {
            over.copy_from_slice(text);
        }
    }

    /// Writes a space over every byte from the token `first` through the token `last` but the line breaks.
    fn blank(&mut self, first: usize, last: usize) {
        let (Some(first), Some(last)) = (self.tokens.get(first), self.tokens.get(last)) else {
            return;
        };
        self.spaces(first.range.start..last.range.end);
    }

    /// Writes the tokens `first` through `last` as a `final`, a modifier no symbol reads, so that what they belong to
    /// still starts at them, and as blanks where a line break stands in its place. Shorter tokens take in the blanks
    /// before them.
    fn leave_final(&mut self, first: usize, last: usize) {
        self.blank(first, last);
        let (Some(from), Some(to)) = (self.tokens.get(first), self.tokens.get(last)) else {
            return;
        };
        let start = from.range.start.min(to.range.end.saturating_sub(5));
        let before = self.source.get(start..from.range.start);
        let place = self.source.get(start..start + 5).unwrap_or_default();
        if before.is_some_and(|before| before.iter().all(|byte| matches!(byte, b' ' | b'\t')))
            && !place.contains(&b'\n')
        {
            self.write_at(start, b"final");
        }
    }

    fn spaces(&mut self, range: Range<usize>) {
        let copy = self.copy.get_or_insert_with(|| self.source.to_vec());
        for byte in copy.get_mut(range).unwrap_or_default() {
            if !matches!(byte, b'\n' | b'\r') {
                *byte = b' ';
            }
        }
    }

    // constraint: Kotlin destructures by position in brackets, `val [a, b] = pair`, and by name with a keyword on each
    // entry, `(val a, val b = name) = pair` (compiler KotlinParsing.java:1617-1624), in a declaration (:1500), a `for`
    // (KotlinExpressionParsing.java:1434) and a lambda's parameters (:1203)
    /// Writes the destructuring declaration that the bracket `at` opens in a declaration or a `for` as `(a, b)` after
    /// a `val`, the first entry's where none stands before the bracket.
    fn destructuring(&mut self, at: usize) {
        let Some(close) = self.close(at) else {
            return;
        };
        let keyed = matches!(self.text(at + 1), b"val" | b"var");
        let bracket = self.text(at) == b"[";
        if keyed && self.text(close + 1) == b"=" {
            if self.is_spaced(at + 1) {
                self.entries(at, close, b" ");
                self.write(at + 1, b"val(");
            }
        } else if bracket && matches!(self.before(at), b"val" | b"var")
            || (bracket || keyed) && self.before(at) == b"(" && self.text(close + 1) == b"in"
        {
            self.entries(at, close, b"(");
        }
    }

    /// Writes the destructuring declarations among the parameters of the lambda `at` as `(a, b)`.
    fn lambda_parameters(&mut self, at: usize) {
        for (open, close) in self.parenthesized_parameters(at) {
            let positional = self.text(open) == b"[" && matches!(self.before(open), b"{" | b",");
            if positional || matches!(self.text(open + 1), b"val" | b"var") {
                self.entries(open, close, b"(");
            }
        }
    }

    /// The brackets among the parameters of the lambda `at`.
    fn parenthesized_parameters(&self, at: usize) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        let mut next = at + 1;
        let mut typed = false;
        let mut angles = 0_usize;
        loop {
            match self.text(next) {
                // constraint: a type goes on past an arrow after parentheses (compiler KotlinParsing.java:2278), as in
                // the parameter `f: (Int) -> Int`
                b"-" if self.text(next + 1) == b">" && typed && self.before(next) == b")" => {
                    next += 1;
                }
                b"-" if self.text(next + 1) == b">" => return found,
                b":" => typed = true,
                b"<" => angles += 1,
                b">" => angles = angles.saturating_sub(1),
                b"," if angles == 0 => typed = false,
                b"(" | b"[" => match self.close(next) {
                    Some(close) => {
                        found.push((next, close));
                        next = close;
                    }
                    None => return Vec::new(),
                },
                b"," | b"." | b"?" | b"*" => {}
                _ if self.is_word(next) => {}
                _ => return Vec::new(),
            }
            next += 1;
        }
    }

    /// Writes the entries from the bracket `at` through `close` as names alone in parentheses, `open` over the bracket.
    fn entries(&mut self, at: usize, close: usize, open: &[u8]) {
        let mut entry = at + 1;
        while entry < close {
            match self.text(entry) {
                b"val" | b"var" => self.blank(entry, entry),
                b"=" => self.blank(entry, entry + 1),
                _ => {}
            }
            entry = self.close(entry).unwrap_or(entry) + 1;
        }
        self.write(at, open);
        self.write(close, b")");
    }

    // constraint: an accessor takes modifiers, annotations among them, before its `get` or `set` (compiler
    // KotlinParsing.java:1700-1722), and an annotation takes the target `all` (:66)
    /// Writes the target `all` of the annotation `at` as `set`, and leaves the annotation out where an accessor follows
    /// it, past other annotations and modifiers where it has brackets or spans lines, which the grammar misreads there
    /// too.
    fn annotation(&mut self, at: usize) {
        if self.text(at + 1) == b"all" && self.text(at + 2) == b":" {
            self.write(at + 1, b"set");
        }
        let Some(end) = self.annotation_end(at) else {
            return;
        };
        let accessor = self.past_prefix(end + 1);
        if !self.is_accessor(accessor) {
            return;
        }
        if accessor > end + 1
            && !(at + 1..=end).any(|token| self.is_first(token) || self.text(token) == b"[")
        {
            return;
        }
        self.leave_types(at + 1, end);
        // constraint: tree-sitter-kotlin-ng 1.1.0 reads no accessor with a comment or an annotation right after a
        // modifier of it
        if self.text(end + 1) == b"@" || !self.adjoins(end) {
            self.blank(at, end);
        } else {
            self.leave_final(at, end);
        }
    }

    /// Whether no comment stands between the token `at` and the next one.
    fn adjoins(&self, at: usize) -> bool {
        self.tokens.get(at..at + 2).is_some_and(|pair| {
            (self.source.get(pair[0].range.end..pair[1].range.start))
                .is_some_and(|between| between.trim_ascii().is_empty())
        })
    }

    /// The last token of the annotation `at`.
    fn annotation_end(&self, at: usize) -> Option<usize> {
        let mut last = at + 1;
        while matches!(self.text(last + 1), b"." | b":") {
            last += 2;
        }
        if self.text(last) == b"[" {
            return self.close(last);
        }
        if self.text(last + 1) == b"(" {
            return self.close(last + 1);
        }
        Some(last)
    }

    // constraint: an accessor with parentheses has a body, after its type where it names one (compiler
    // KotlinParsing.java:1779-1787 and :1958-1969), and a call of a function named `get` before a `{` has the same
    // tokens
    /// Whether the word `at` reads as a property's accessor: `get` or `set` alone, or with a body or a type after `()`
    /// or after one name with its annotations and its type.
    fn is_accessor(&self, at: usize) -> bool {
        let word = self.text(at);
        if !matches!(word, b"get" | b"set") {
            return false;
        }
        if self.is_first(at + 1) {
            return true;
        }
        let Some(close) = self.close(at + 1).filter(|_| self.text(at + 1) == b"(") else {
            return false;
        };
        let has_a_body = match self.text(close + 1) {
            b"{" => true,
            next => matches!(next, b"=" | b":") && self.text(close + 2) != next,
        };
        if !has_a_body {
            return false;
        }
        let mut name = at + 2;
        if word == b"get" {
            return self.text(name) == b")";
        }
        while self.text(name) == b"@"
            && let Some(end) = self.annotation_end(name)
        {
            name = end + 1;
        }
        self.is_word(name) && matches!(self.text(name + 1), b")" | b":")
    }

    // constraint: a condition of a `when` entry may end in a guard, `is Foo if ready ->` (compiler
    // KotlinExpressionParsing.java:857-871 and :935-956)
    /// Writes the guard after the type test `at` that starts a condition of a `when` entry as one more condition.
    fn guard(&mut self, at: usize) {
        let test = at - usize::from(self.before(at) == b"!");
        if !self.is_first(test) && !matches!(self.before(test), b"{" | b"," | b";") {
            return;
        }
        let mut next = at + 1;
        while !self.is_first(next) {
            match self.text(next) {
                b"if" => return self.write(next, b", "),
                b"-" | b"is" => return,
                _ => next += 1,
            }
        }
    }

    // constraint: `context` before a `(` opens a list of context parameters where a declaration or a function type may
    // start (compiler KotlinParsing.java:610-620 and :2252-2259)
    /// Blanks the context parameters `at` opens in a function type, and writes those of a declaration as a `final`, a
    /// modifier no symbol reads, so that the declaration still starts at them.
    fn context_parameters(&mut self, at: usize) {
        if self.text(at + 1) != b"(" {
            return;
        }
        let Some(close) = self.close(at + 1) else {
            return;
        };
        let is_in_a_type = match self.before(at) {
            b":" | b"=" | b"(" | b"," | b"<" | b"suspend" => true,
            // constraint: past the `->` of a `when` entry a line break ends the call `context(x)`
            b">" => !self.is_first(close + 1),
            _ => false,
        };
        if is_in_a_type {
            if self.starts_function_type(close + 1) {
                self.leave_types(at + 2, close);
                self.blank(at, close);
            }
        } else if self.lists_contexts(at + 2)
            && let declared = self.past_prefix(close + 1)
            && DECLARATIONS.contains(&self.text(declared))
        {
            self.leave_types(at + 2, close);
            self.leave_final(at, close);
        }
    }

    // constraint: before a declaration in a body of code a list whose entries are not all `name: Type` is a call of a
    // function named `context` (compiler KotlinParsing.java:612-617 and :711-739), where a member may still list types
    // alone, the deprecated form
    /// Whether the entry `at` reads as one of a list of contexts: `name: Type`, or a name in upper case after any `.`,
    /// which the argument of such a call may be too.
    fn lists_contexts(&self, at: usize) -> bool {
        let mut last = at;
        while self.text(last + 1) == b"." {
            last += 2;
        }
        match self.text(last + 1) {
            b":" => self.text(last + 2) != b":",
            b"," | b")" | b"<" | b"?" => std::str::from_utf8(self.text(last))
                .is_ok_and(|name| name.starts_with(char::is_uppercase)),
            _ => false,
        }
    }

    /// The first token from `at` on that is past the context parameters, the annotations and the modifiers of a
    /// declaration.
    fn past_prefix(&mut self, at: usize) -> usize {
        if self.prefix.contains(&at) {
            return self.prefix.end;
        }
        let mut next = at;
        while let Some(last) = match self.text(next) {
            b"context" if self.text(next + 1) == b"(" => self.close(next + 1),
            b"@" => self.annotation_end(next),
            word => is_modifier(word).then_some(next),
        } {
            next = last + 1;
        }
        self.prefix = at..next;
        next
    }

    /// Keeps the types that the tokens `first` through `last`, which the copy leaves out, name, of the arguments of
    /// an annotation those of a class literal alone.
    fn leave_types(&mut self, first: usize, last: usize) {
        let (mut at, mut arguments_end) = (first, first);
        while at <= last {
            let mut end = at;
            while self.is_word(end) && self.text(end + 1) == b"." && self.is_word(end + 2) {
                end += 2;
            }
            let is_literal = self.text(end + 1) == b":" && self.text(end + 2) == b":";
            // constraint: a soft keyword is a name wherever the parser expects one (compiler
            // AbstractKotlinParsing.java:198-202 and :234-236), as the type `suspend` is before a comma
            let is_modifier = matches!(self.text(at), b"context" | b"in" | b"out" | b"suspend")
                && self.before(at) != b"@"
                && (self.is_word(at + 1) || matches!(self.text(at + 1), b"(" | b"@"));
            let names_a_type = self.is_word(at)
                && !is_modifier
                && (is_literal || at >= arguments_end && self.text(end + 1) != b":");
            if names_a_type
                && let (Some(from), Some(to)) = (self.tokens.get(at), self.tokens.get(end))
            {
                self.types.push(from.range.start..to.range.end);
            }
            if names_a_type && self.text(end + 1) == b"(" {
                arguments_end = self.close(end + 1).unwrap_or(end);
            }
            at = end + 1;
        }
    }

    // constraint: every modifier, `get`, `set`, `by` and `where` is a soft keyword, a name wherever the parser expects
    // one (compiler AbstractKotlinParsing.java:198-202 and :234-236)
    /// Whether the word `at` is a name the grammar reads as a keyword.
    fn is_misread_name(&self, at: usize) -> bool {
        let word = self.text(at);
        if !self.is_word(at) || self.before(at) == b"@" {
            return false;
        }
        let next = self.text(at + 1);
        let word_follows = self.is_word(at + 1) || matches!(next.first(), Some(b'"' | b'@'));
        match word {
            b"get" | b"set" if word_follows => !self.is_first(at + 1),
            b"get" | b"set" => !self.is_accessor(at),
            b"by" | b"where" => matches!(next, b"." | b"=" | b"?"),
            b"suspend" if next == b"(" => !self.is_function_type(at + 1),
            _ if MODIFIERS_ALONE.contains(&word) => !word_follows && !next.is_empty(),
            _ => opens_with_a_line_keyword(word),
        }
    }

    /// Whether a function type starts at the token `at`, with the name of its receiver or with a parenthesis.
    fn starts_function_type(&self, at: usize) -> bool {
        let mut next = at;
        while self.is_word(next) || matches!(self.text(next), b"." | b"<" | b">" | b"," | b"?") {
            next += 1;
        }
        self.text(next) == b"(" && self.is_function_type(next)
    }

    /// Whether the parenthesis `at` opens the parameters or the receiver of a function type.
    fn is_function_type(&self, at: usize) -> bool {
        self.close(at).is_some_and(|close| {
            matches!(
                (self.text(close + 1), self.text(close + 2)),
                (b"-", b">") | (b".", b"(")
            )
        })
    }
}

fn is_modifier(word: &[u8]) -> bool {
    MODIFIERS_ALONE.contains(&word) || NAMED_MODIFIERS.contains(&word)
}

/// Whether `word` is one of the scanner's line keywords and then a digit or a `_`.
fn opens_with_a_line_keyword(word: &[u8]) -> bool {
    word.iter()
        .position(|byte| byte.is_ascii_digit() || *byte == b'_')
        .and_then(|end| word.get(..end))
        .is_some_and(|letters| LINE_KEYWORDS.contains(&letters))
}

/// The length of the run of the byte `of` in `text` from `at`.
fn run(text: &[u8], at: usize, of: u8) -> usize {
    text.get(at..)
        .unwrap_or_default()
        .iter()
        .take_while(|byte| **byte == of)
        .count()
}

const fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}

fn is_comment(source: &[u8], at: usize) -> bool {
    source
        .get(at..)
        .is_some_and(|rest| rest.starts_with(b"//") || rest.starts_with(b"/*"))
}

/// Where the comment, or the token that is no string, that starts at `at` ends.
fn token_end(source: &[u8], at: usize) -> usize {
    let rest = source.get(at..).unwrap_or_default();
    let past = |length: Option<usize>| length.map_or(source.len(), |length| at + length);
    match rest {
        [b'/', b'/', ..] => past(rest.iter().position(|byte| *byte == b'\n')),
        [b'/', b'*', ..] => past(block_comment(rest)),
        [b'\'', b'\\', _, tail @ ..] => past(
            tail.iter()
                .position(|byte| *byte == b'\'')
                .map(|end| end + 4),
        ),
        [b'\'', _, tail @ ..] => past(
            tail.iter()
                .position(|byte| *byte == b'\'')
                .map(|end| end + 3),
        ),
        [b'`', tail @ ..] => past(
            tail.iter()
                .position(|byte| *byte == b'`')
                .map(|end| end + 2),
        ),
        [byte, ..] if is_word_byte(*byte) => {
            past(rest.iter().position(|byte| !is_word_byte(*byte)))
        }
        _ => at + 1,
    }
}

/// The length of the block comment `text` opens with, the comments nested in it included.
fn block_comment(text: &[u8]) -> Option<usize> {
    let (mut at, mut depth) = (0, 0_usize);
    loop {
        match text.get(at..at + 2)? {
            b"/*" => {
                depth += 1;
                at += 2;
            }
            b"*/" => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => at += 1,
        }
    }
}

/// The tokens of a source that are no comment: a word or a number, the quotes that open a string with the `$` before
/// them, a character literal, and each other byte alone. The text of a string is no token, and the code of its
/// `${}` templates is.
struct Scan<'s> {
    source: &'s [u8],
    at: usize,
    first: bool,
    tokens: Vec<Token>,
    open: Vec<Open>,
    /// The bytes of the strings that the grammar does not read as Kotlin does.
    unread: Vec<Range<usize>>,
}

#[derive(Clone, Copy)]
enum Open {
    /// The token that opens a bracket.
    Bracket(usize),
    String {
        dollars: usize,
        quotes: usize,
    },
}

impl<'s> Scan<'s> {
    fn of(source: &'s [u8]) -> Self {
        let mut scan = Self {
            source,
            at: 0,
            first: true,
            tokens: Vec::new(),
            open: Vec::new(),
            unread: Vec::new(),
        };
        while let Some(&byte) = source.get(scan.at) {
            match scan.open.last() {
                Some(&Open::String { dollars, quotes }) => scan.string(byte, dollars, quotes),
                _ => scan.code(byte),
            }
        }
        scan
    }

    fn code(&mut self, byte: u8) {
        if byte == b'\n' {
            self.first = true;
        }
        if byte.is_ascii_whitespace() {
            self.at += 1;
            return;
        }
        if is_comment(self.source, self.at) {
            self.at = token_end(self.source, self.at);
            return;
        }
        let dollars = run(self.source, self.at, b'$');
        let quotes = run(self.source, self.at + dollars, b'"');
        if quotes > 0 {
            return self.open_string(dollars, if quotes < 3 { 1 } else { 3 });
        }
        match byte {
            b'(' | b'[' | b'{' => self.open.push(Open::Bracket(self.tokens.len())),
            b')' | b']' | b'}' => {
                let closing = self.tokens.len();
                if let Some(Open::Bracket(at)) = self.open.pop()
                    && let Some(token) = self.tokens.get_mut(at)
                {
                    token.close = Some(closing);
                }
            }
            _ => {}
        }
        self.token(if dollars > 0 {
            self.at + dollars
        } else {
            token_end(self.source, self.at)
        });
    }

    fn token(&mut self, end: usize) {
        self.tokens.push(Token {
            range: self.at..end,
            first: std::mem::take(&mut self.first),
            close: None,
        });
        self.at = end;
    }

    // constraint: Kotlin opens a string with any run of `$` before its quotes, a run of fewer `$` than that in it is
    // text (compiler Kotlin.flex:137-142 and :166-206), and a raw string ends at the last three of a run of quotes
    // (:148-158); tree-sitter-kotlin-ng 1.1.0 takes no `$` before quotes and ends a raw string at the fourth quote
    fn open_string(&mut self, dollars: usize, quotes: usize) {
        if dollars > 1 {
            self.unread.push(self.at..self.at + dollars);
        }
        self.open.push(Open::String { dollars, quotes });
        self.token(self.at + dollars + quotes);
    }

    /// Reads on from the `byte` of a string that `dollars` and `quotes` opened.
    fn string(&mut self, byte: u8, dollars: usize, quotes: usize) {
        match byte {
            b'\\' if quotes == 1 => self.at += 2,
            b'"' => {
                let closing = match quotes {
                    1 => 1,
                    _ => run(self.source, self.at, b'"'),
                };
                if closing > 4 {
                    self.unread.push(self.at..self.at + closing - 3);
                }
                if closing >= quotes {
                    self.open.pop();
                }
                self.at += closing;
            }
            b'$' => {
                let length = run(self.source, self.at, b'$');
                let interpolates = length >= dollars;
                if dollars > 1 {
                    self.unread
                        .push(self.at..self.at + length - usize::from(interpolates));
                }
                self.at += length;
                if interpolates && self.source.get(self.at) == Some(&b'{') {
                    self.code(b'{');
                }
            }
            _ => self.at += 1,
        }
    }
}
