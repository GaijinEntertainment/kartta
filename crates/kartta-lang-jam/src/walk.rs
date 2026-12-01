use std::collections::HashSet;

use kartta_lang::{RawDirective, RawExtraction, Symbol, SymbolId, SymbolKind};

use crate::lex::{Lexer, Mode, Word};

const INCLUDE_FORM: u32 = 0;

// constraint: the modifiers `jam_src/jamgram.yy:283-297` lets an `actions` statement carry before its name
const ACTION_FLAGS: [&[u8]; 6] = [
    b"updated",
    b"together",
    b"ignore",
    b"quietly",
    b"piecemeal",
    b"existing",
];

pub(crate) fn raw_walk(source: &[u8]) -> RawExtraction {
    let mut reader = Reader {
        source,
        lexer: Lexer::new(source),
        frames: Vec::new(),
        locals: Vec::new(),
        assigned: HashSet::new(),
        raw: RawExtraction::default(),
    };
    while let Some(word) = reader.lexer.next() {
        reader.statement(word);
    }
    let last = reader.lexer.line();
    for frame in reader.frames.drain(..) {
        if let Frame::Rule { id, .. } = frame {
            close_symbol(&mut reader.raw, id, last);
        }
    }
    reader.raw
}

/// A block the reader is inside of, a rule's body or any other `{ ... }`, with the count of the names declared local
/// before it: a `local` holds to the end of its block (jam_src/jamgram.yy:105-108).
enum Frame {
    Block { locals: usize },
    Rule { id: SymbolId, locals: usize },
}

/// What a bracketed call `[ ... ]` expects next (`jam_src/jamgram.yy:255-270`).
#[derive(Clone, Copy)]
enum Head {
    Name,
    OnTarget,
    NameOrReturn,
    Arguments,
}

impl Head {
    const fn past_argument(self) -> Self {
        match self {
            Self::OnTarget => Self::NameOrReturn,
            Self::Name | Self::NameOrReturn | Self::Arguments => Self::Arguments,
        }
    }
}

struct Reader<'s> {
    source: &'s [u8],
    lexer: Lexer<'s>,
    frames: Vec<Frame>,
    locals: Vec<String>,
    assigned: HashSet<String>,
    raw: RawExtraction,
}

impl Reader<'_> {
    fn statement(&mut self, word: Word) {
        match word.keyword(self.source, Mode::Normal) {
            Some(b"{") => self.frames.push(Frame::Block {
                locals: self.locals.len(),
            }),
            Some(b"}") => self.close(word),
            Some(b"rule") => self.rule(word),
            Some(b"actions") => self.actions(word),
            Some(b"local") => self.local(),
            Some(b"for") => self.for_loop(),
            Some(b"if" | b"while") => self.condition(),
            Some(b"include") => self.include(word),
            Some(b"switch" | b"return" | b"break" | b"continue") => self.list(),
            Some(b"case") => self.case(),
            Some(b"on") => self.argument(),
            Some(b"[") => {
                self.bracket();
                self.after_head(None);
            }
            Some(_) => {}
            None => self.after_head(Some(word)),
        }
    }

    fn in_rule(&self) -> bool {
        self.frames
            .iter()
            .any(|frame| matches!(frame, Frame::Rule { .. }))
    }

    fn close(&mut self, word: Word) {
        match self.frames.pop() {
            Some(Frame::Rule { id, locals }) => {
                close_symbol(&mut self.raw, id, word.line);
                self.locals.truncate(locals);
            }
            Some(Frame::Block { locals }) => self.locals.truncate(locals),
            None => {}
        }
    }

    // constraint: `rule NAME params { block }` (jam_src/jamgram.yy:137); a rule invoked as a statement or in brackets
    // runs the procedure the last `rule` of its name saved (jam_src/compile.c:736-742)
    fn rule(&mut self, keyword: Word) {
        let Some(name) = self.lexer.next() else {
            return;
        };
        let locals = self.locals.len();
        while let Some(word) = self.lexer.peek() {
            match word.keyword(self.source, Mode::Normal) {
                Some(b":") => {}
                Some(_) => break,
                None => self.locals.push(word.text(self.source).into_owned()),
            }
            self.lexer.next();
        }
        let Some(open) = self
            .lexer
            .peek()
            .filter(|word| word.is(self.source, Mode::Normal, b"{"))
        else {
            self.locals.truncate(locals);
            return;
        };
        self.lexer.next();
        let symbol = self.symbol(name, SymbolKind::Function, (keyword, open));
        let id = self.raw.push_symbol(symbol);
        self.frames.push(Frame::Rule { id, locals });
    }

    // constraint: `actions eflags NAME bindlist { STRING }` (jam_src/jamgram.yy:141); the body is shell text, which the
    // reader skips
    fn actions(&mut self, keyword: Word) {
        let name = loop {
            let word = self.lexer.next();
            match word.and_then(|word| word.keyword(self.source, Mode::Normal)) {
                Some(flag) if ACTION_FLAGS.contains(&flag) => {}
                Some(b"maxline") => {
                    self.lexer.next();
                }
                _ => break word,
            }
        };
        let Some(name) = name else {
            return;
        };
        if self
            .lexer
            .peek()
            .is_some_and(|word| word.is(self.source, Mode::Normal, b"bind"))
        {
            self.lexer.next();
            self.list();
        }
        let Some(open) = self
            .lexer
            .peek()
            .filter(|word| word.is(self.source, Mode::Normal, b"{"))
        else {
            return;
        };
        self.lexer.next();
        self.lexer.skip_action_body();
        let close = self
            .lexer
            .next()
            .map_or_else(|| self.lexer.line(), |word| word.line);
        let mut symbol = self.symbol(name, SymbolKind::Function, (keyword, open));
        symbol.end_line = close;
        self.raw.push_symbol(symbol);
    }

    fn symbol(&self, name: Word, kind: SymbolKind, (head, open): (Word, Word)) -> Symbol {
        let mut symbol = Symbol::new(name.text(self.source), kind, head.line, open.line);
        symbol.exported = true;
        symbol.signature = self.source.get(head.start..open.start).map(|written| {
            String::from_utf8_lossy(written)
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        });
        symbol
    }

    // constraint: `include` reads the first file its list names and no other (jam_src/compile.c:320-342)
    fn include(&mut self, keyword: Word) {
        if let Some(first) = self
            .lexer
            .peek()
            .filter(|word| word.keyword(self.source, Mode::List).is_none())
        {
            let spec = first.text(self.source).into_owned();
            (self.raw.directives).push(RawDirective::new(INCLUDE_FORM, spec, keyword.line));
        }
        self.list();
    }

    // constraint: `local list ;` and `local list = list ;` (jam_src/jamgram.yy:105-108) set no global, and neither
    // does a `for` loop's variable, which the loop resets for each value (jam_src/compile.c:271)
    fn local(&mut self) {
        while let Some(word) = self.lexer.peek() {
            match word.keyword(self.source, Mode::List) {
                Some(b"[") => {
                    self.lexer.next();
                    self.bracket();
                }
                Some(_) => break,
                None => {
                    self.lexer.next();
                    self.locals.push(word.text(self.source).into_owned());
                }
            }
        }
        if self
            .lexer
            .peek()
            .is_some_and(|word| word.is(self.source, Mode::Normal, b"="))
        {
            self.lexer.next();
            self.list();
        }
    }

    fn for_loop(&mut self) {
        let locals = self.locals.len();
        if let Some(variable) = self.lexer.next() {
            self.locals.push(variable.text(self.source).into_owned());
        }
        if (self.lexer.peek()).is_some_and(|word| word.is(self.source, Mode::Normal, b"in")) {
            self.lexer.next();
        }
        self.list();
        if (self.lexer.peek()).is_some_and(|word| word.is(self.source, Mode::Normal, b"{")) {
            self.lexer.next();
            self.frames.push(Frame::Block { locals });
        } else {
            self.locals.truncate(locals);
        }
    }

    fn case(&mut self) {
        self.lexer.next();
        if self
            .lexer
            .peek()
            .is_some_and(|word| word.is(self.source, Mode::Normal, b":"))
        {
            self.lexer.next();
        }
    }

    fn condition(&mut self) {
        let mut depth = 0_usize;
        while let Some(word) = self.lexer.peek() {
            match word.keyword(self.source, Mode::Normal) {
                Some(b"{" | b";" | b"}") if depth == 0 => return,
                Some(b"(") => depth += 1,
                Some(b")") => depth = depth.saturating_sub(1),
                Some(b"[") => {
                    self.lexer.next();
                    self.bracket();
                    continue;
                }
                _ => {}
            }
            self.lexer.next();
        }
    }

    // constraint: after a statement's first argument, `=`, `+=`, `?=` or `default =` assign the variable it names,
    // `on` a variable on targets, and anything else invokes the rule it names (jam_src/jamgram.yy:115-120)
    fn after_head(&mut self, head: Option<Word>) {
        let Some(next) = self.lexer.peek() else {
            return;
        };
        match next.keyword(self.source, Mode::Normal) {
            Some(b"=" | b"+=" | b"?=") => {
                self.lexer.next();
                self.assignment(head);
            }
            Some(b"default") => {
                self.lexer.next();
                if self
                    .lexer
                    .peek()
                    .is_some_and(|word| word.is(self.source, Mode::Normal, b"="))
                {
                    self.lexer.next();
                }
                self.assignment(head);
            }
            Some(b"on") => {
                self.lexer.next();
                self.list();
                self.lexer.next();
                self.list();
            }
            _ => self.lists(),
        }
    }

    // constraint: an assignment outside every rule's body sets a global, which the file's first such assignment of a
    // name defines; one in a body runs only with the rule, and a name the file declared `local` stays local
    fn assignment(&mut self, head: Option<Word>) {
        self.list();
        let Some(name) = head.filter(|_| !self.in_rule()) else {
            return;
        };
        let text = name.text(self.source);
        let local = self.locals.iter().any(|local| *local == text);
        if local || text.contains("$(") || self.assigned.contains(text.as_ref()) {
            return;
        }
        let end = self
            .lexer
            .peek()
            .filter(|word| word.is(self.source, Mode::Normal, b";"))
            .map_or(name.line, |word| word.line);
        let mut symbol = Symbol::new(text.as_ref(), SymbolKind::Variable, name.line, end);
        symbol.exported = true;
        self.assigned.insert(text.into_owned());
        self.raw.push_symbol(symbol);
    }

    fn lists(&mut self) {
        loop {
            self.list();
            if !self
                .lexer
                .peek()
                .is_some_and(|word| word.is(self.source, Mode::List, b":"))
            {
                return;
            }
            self.lexer.next();
        }
    }

    fn list(&mut self) {
        while let Some(word) = self.lexer.peek() {
            match word.keyword(self.source, Mode::List) {
                Some(b"[") => {
                    self.lexer.next();
                    self.bracket();
                }
                Some(_) => return,
                None => {
                    self.lexer.next();
                }
            }
        }
    }

    fn argument(&mut self) {
        match self.lexer.next() {
            Some(word) if word.is(self.source, Mode::Normal, b"[") => self.bracket(),
            _ => {}
        }
    }

    // constraint: brackets nest without bound, so their heads sit on the heap rather than on the call stack
    fn bracket(&mut self) {
        let mut heads = vec![Head::Name];
        while let Some(word) = self.lexer.peek() {
            let Some(&head) = heads.last() else {
                return;
            };
            let mode = match head {
                Head::Arguments => Mode::List,
                Head::Name | Head::OnTarget | Head::NameOrReturn => Mode::Normal,
            };
            match word.keyword(self.source, mode) {
                Some(b"[") => heads.push(Head::Name),
                Some(b"]") => {
                    heads.pop();
                    let past = heads.last().map(|outer| outer.past_argument());
                    replace_last(&mut heads, past);
                }
                Some(b"on") if matches!(head, Head::Name) => {
                    replace_last(&mut heads, Some(Head::OnTarget));
                }
                Some(b"return") if matches!(head, Head::NameOrReturn) => {
                    replace_last(&mut heads, Some(Head::Arguments));
                }
                Some(b":") if matches!(head, Head::Arguments) => {}
                Some(_) => return,
                None => replace_last(&mut heads, Some(head.past_argument())),
            }
            self.lexer.next();
            if heads.is_empty() {
                return;
            }
        }
    }
}

const fn replace_last(heads: &mut [Head], head: Option<Head>) {
    if let (Some(last), Some(head)) = (heads.last_mut(), head) {
        *last = head;
    }
}

fn close_symbol(raw: &mut RawExtraction, id: SymbolId, line: u32) {
    if let Some(symbol) = usize::try_from(id.0)
        .ok()
        .and_then(|at| raw.symbols.get_mut(at))
    {
        symbol.end_line = line;
    }
}
